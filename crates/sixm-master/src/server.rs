//! The master's HTTP front: `POST /announce`, `GET /servers.json`.

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::registry::{Limits, Registry};
use crate::{client, join_address, split_address, Announce, AnnounceReply, ServerList};

/// Most bytes of an announcement.
const MAX_ANNOUNCE_BODY: usize = 4096;

type Log = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Clone)]
pub struct MasterOptions {
    pub host: String,
    /// 0 picks a free port.
    pub port: u16,
    pub limits: Limits,
    /// Reverse proxies whose `X-Forwarded-For` is believed. Without this a
    /// master behind a proxy would see every server as the proxy.
    pub trusted_proxies: Vec<IpAddr>,
    pub log: Log,
}

impl Default for MasterOptions {
    fn default() -> Self {
        MasterOptions {
            host: "0.0.0.0".to_string(),
            port: crate::DEFAULT_MASTER_PORT,
            limits: Limits::default(),
            trusted_proxies: Vec::new(),
            log: Arc::new(|_| {}),
        }
    }
}

struct Shared {
    registry: Mutex<Registry>,
    trusted_proxies: Vec<IpAddr>,
    log: Log,
}

/// A running master. Dropping it stops it.
pub struct Master {
    port: u16,
    shared: Arc<Shared>,
    stop: Option<oneshot::Sender<()>>,
}

impl Master {
    /// Bind and start serving on the current tokio runtime.
    pub async fn start(options: MasterOptions) -> std::io::Result<Master> {
        let listener = TcpListener::bind((options.host.as_str(), options.port)).await?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Shared {
            registry: Mutex::new(Registry::new(options.limits)),
            trusted_proxies: options.trusted_proxies,
            log: options.log,
        });
        let (stop, mut stopped) = oneshot::channel();
        let accepting = shared.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stopped => break,
                    accepted = listener.accept() => match accepted {
                        Ok((stream, remote)) => {
                            let shared = accepting.clone();
                            tokio::spawn(async move {
                                let service = service_fn(move |request| {
                                    let shared = shared.clone();
                                    async move { Ok::<_, Infallible>(handle(shared, request, remote).await) }
                                });
                                let _ = http1::Builder::new()
                                    .timer(TokioTimer::new())
                                    .header_read_timeout(std::time::Duration::from_secs(10))
                                    .keep_alive(false)
                                    .serve_connection(TokioIo::new(stream), service)
                                    .await;
                            });
                        }
                        // Usually out of file descriptors: back off instead of spinning.
                        Err(_) => tokio::time::sleep(std::time::Duration::from_millis(50)).await,
                    },
                }
            }
        });
        Ok(Master {
            port,
            shared,
            stop: Some(stop),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// How many servers are listed right now.
    pub fn len(&self) -> usize {
        let mut registry = self
            .shared
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        registry.list(Instant::now()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Drop for Master {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

fn respond(status: StatusCode, content_type: &'static str, body: Vec<u8>) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from(body)));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

fn json<T: serde::Serialize>(status: StatusCode, value: &T) -> Response<Full<Bytes>> {
    respond(
        status,
        "application/json; charset=utf-8",
        serde_json::to_vec(value).unwrap_or_default(),
    )
}

fn refuse(status: StatusCode, error: impl Into<String>) -> Response<Full<Bytes>> {
    json(
        status,
        &AnnounceReply {
            ok: false,
            address: String::new(),
            error: error.into(),
        },
    )
}

/// The address the request really came from: the peer, or what a trusted proxy says.
fn client_ip(shared: &Shared, request: &Request<Incoming>, remote: SocketAddr) -> IpAddr {
    let peer = remote.ip().to_canonical();
    if !shared.trusted_proxies.contains(&peer) {
        return peer;
    }
    request
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        // The last entry is the one the trusted proxy added.
        .and_then(|v| v.rsplit(',').next())
        .and_then(|v| v.trim().parse::<IpAddr>().ok())
        .map(|ip| ip.to_canonical())
        .unwrap_or(peer)
}

async fn handle(
    shared: Arc<Shared>,
    request: Request<Incoming>,
    remote: SocketAddr,
) -> Response<Full<Bytes>> {
    match (request.method(), request.uri().path()) {
        (&Method::GET, "/servers.json") => {
            let servers = {
                let mut registry = shared.registry.lock().unwrap_or_else(|e| e.into_inner());
                registry.list(Instant::now())
            };
            json(StatusCode::OK, &ServerList { servers })
        }
        (&Method::GET, "/") => {
            let count = {
                let mut registry = shared.registry.lock().unwrap_or_else(|e| e.into_inner());
                registry.list(Instant::now()).len()
            };
            respond(
                StatusCode::OK,
                "text/plain; charset=utf-8",
                format!("SixM master list: {count} server(s). The list is at /servers.json\n")
                    .into_bytes(),
            )
        }
        (&Method::POST, "/announce") => announce(shared, request, remote).await,
        (_, "/servers.json" | "/" | "/announce") => {
            refuse(StatusCode::METHOD_NOT_ALLOWED, "method not allowed")
        }
        _ => refuse(StatusCode::NOT_FOUND, "not found"),
    }
}

async fn announce(
    shared: Arc<Shared>,
    request: Request<Incoming>,
    remote: SocketAddr,
) -> Response<Full<Bytes>> {
    let owner = client_ip(&shared, &request, remote);
    let Ok(collected) = Limited::new(request.into_body(), MAX_ANNOUNCE_BODY)
        .collect()
        .await
    else {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "announcement too large");
    };
    let Ok(announcement) = serde_json::from_slice::<Announce>(&collected.to_bytes()) else {
        return refuse(StatusCode::BAD_REQUEST, "expected {\"port\": <number>}");
    };
    if announcement.port == 0 {
        return refuse(StatusCode::BAD_REQUEST, "port must not be 0");
    }

    // Where the master will look, and what the list will show. Either way the
    // connection goes to the address the announcement came from.
    let (host, port, pin) = match announcement.address.as_deref() {
        None => (owner.to_string(), announcement.port, None),
        Some(address) => {
            let Some((host, port)) = split_address(address, announcement.port) else {
                return refuse(StatusCode::BAD_REQUEST, "address must be host:port");
            };
            let resolved = tokio::net::lookup_host((host.as_str(), port)).await;
            let pin = resolved
                .ok()
                .and_then(|mut all| all.find(|a| a.ip().to_canonical() == owner));
            match pin {
                Some(pin) => (host, port, Some(SocketAddr::new(owner, pin.port()))),
                None => {
                    return refuse(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        format!(
                            "{host} does not resolve to {owner}, where this announcement came from"
                        ),
                    )
                }
            }
        }
    };
    let address = join_address(&host, port);

    let admitted = {
        let mut registry = shared.registry.lock().unwrap_or_else(|e| e.into_inner());
        registry.admit(owner, &address, Instant::now())
    };
    if let Err(refusal) = admitted {
        return refuse(StatusCode::TOO_MANY_REQUESTS, refusal.message());
    }

    match client::probe(&host, port, announcement.secure, pin).await {
        Ok(probe) => {
            let server = probe.into_listed(address.clone(), announcement.secure);
            let is_new = {
                let mut registry = shared.registry.lock().unwrap_or_else(|e| e.into_inner());
                let before = registry.len();
                registry.insert(owner, server.clone(), Instant::now());
                registry.len() > before
            };
            if is_new {
                (shared.log)(&format!("listed {address} \"{}\"", server.name));
            }
            json(
                StatusCode::OK,
                &AnnounceReply {
                    ok: true,
                    address,
                    error: String::new(),
                },
            )
        }
        Err(reason) => refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("could not reach your server at {address} from here: {reason}"),
        ),
    }
}
