//! The UDP side channel (docs/transport.md) between a real server and real
//! clients, directly and through a proxy that loses, duplicates and reorders
//! datagrams.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::rc::Rc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sixm_client::{Client, ClientListener, ClientOptions};
use sixm_protocol::udp::{bind, bind_ack, data};
use sixm_protocol::{encode_state, EntityState, PROTOCOL_VERSION};
use sixm_server::{Logger, Server, ServerOptions};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::{sleep, timeout, Instant};
use tokio_tungstenite::tungstenite::Message;

// --------------------------------------------------------------------- harness

fn run(test: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let local = tokio::task::LocalSet::new();
    local.block_on(&runtime, async {
        timeout(Duration::from_secs(30), test)
            .await
            .expect("test timed out");
    });
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Poll until `probe` holds; panics after five seconds.
async fn until(what: &str, mut probe: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !probe() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        sleep(ms(5)).await;
    }
}

async fn start(udp: bool) -> (Server, u16) {
    let server = Server::new(ServerOptions {
        port: 0,
        host: "127.0.0.1".to_string(),
        logger: Logger::silent(),
        udp,
        ..ServerOptions::default()
    })
    .unwrap();
    let port = server.start().await.unwrap();
    (server, port)
}

struct Quiet;
impl ClientListener for Quiet {}

async fn player(port: u16, name: &str) -> Client {
    let options = ClientOptions {
        port,
        name: name.to_string(),
        ..ClientOptions::default()
    };
    Client::connect(options, Rc::new(Quiet)).await.unwrap()
}

/// Where `client` sees player `id`, once in range.
fn x_of(client: &Client, id: u16) -> Option<f32> {
    client.player(id)?.state.map(|s| s.x)
}

/// A raw WebSocket player: joins and keeps the socket open, for tests that
/// send their own datagrams with the key from its welcome.
struct Raw {
    welcome: Value,
    _task: tokio::task::JoinHandle<()>,
}

impl Raw {
    async fn join(port: u16, name: &str) -> Raw {
        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (mut ws, _) =
            tokio_tungstenite::client_async(format!("ws://127.0.0.1:{port}/"), stream)
                .await
                .unwrap();
        let hello = json!({ "t": "hello", "proto": PROTOCOL_VERSION, "name": name });
        ws.send(Message::text(hello.to_string())).await.unwrap();
        let welcome = loop {
            if let Some(Ok(Message::Text(text))) = ws.next().await {
                let msg: Value = serde_json::from_str(&text).unwrap();
                if msg["t"] == "welcome" {
                    break msg;
                }
            }
        };
        let task = tokio::task::spawn_local(async move { while ws.next().await.is_some() {} });
        Raw {
            welcome,
            _task: task,
        }
    }

    fn id(&self) -> u16 {
        self.welcome["id"].as_u64().unwrap() as u16
    }

    fn key(&self) -> u64 {
        u64::from_str_radix(self.welcome["udp"]["key"].as_str().unwrap(), 16).unwrap()
    }
}

/// The next datagram on `socket` within `wait`, if any.
async fn answer(socket: &UdpSocket, wait: u64) -> Option<Vec<u8>> {
    let mut buf = [0u8; 2048];
    match timeout(ms(wait), socket.recv(&mut buf)).await {
        Ok(Ok(n)) => Some(buf[..n].to_vec()),
        _ => None,
    }
}

async fn udp_to(port: u16) -> UdpSocket {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    socket.connect(("127.0.0.1", port)).await.unwrap();
    socket
}

// ----------------------------------------------------------- a lossy network

/// What happens to datagrams in one direction: dropped, sent twice, or held
/// back and sent after the next one. Decided by a fixed pseudo-random
/// sequence, so a run is reproducible.
struct Chaos {
    seed: Cell<u64>,
    drop: f64,
    twice: f64,
    hold: f64,
    held: RefCell<Option<Vec<u8>>>,
}

impl Chaos {
    fn new(seed: u64, drop: f64, twice: f64, hold: f64) -> Rc<Chaos> {
        Rc::new(Chaos {
            seed: Cell::new(seed),
            drop,
            twice,
            hold,
            held: RefCell::new(None),
        })
    }

    fn roll(&self) -> f64 {
        // xorshift64
        let mut x = self.seed.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed.set(x);
        (x >> 11) as f64 / (1u64 << 53) as f64
    }

    /// The datagrams to send now for `datagram`.
    fn pass(&self, datagram: Vec<u8>) -> Vec<Vec<u8>> {
        if self.roll() < self.drop {
            return Vec::new();
        }
        let mut out = Vec::new();
        if self.roll() < self.hold && self.held.borrow().is_none() {
            *self.held.borrow_mut() = Some(datagram);
            return out;
        }
        if self.roll() < self.twice {
            out.push(datagram.clone());
        }
        out.push(datagram);
        out.extend(self.held.borrow_mut().take()); // the held one comes after: reordered
        out
    }
}

/// A proxy in front of the server: the WebSocket passes untouched, datagrams
/// go through `up` (to the server) and `down` (to the client). It takes TCP and
/// UDP on one port number, like the server, so a client needs no setting.
async fn proxy(server_port: u16, up: Rc<Chaos>, down: Rc<Chaos>) -> u16 {
    let (listener, front) = loop {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        if let Ok(front) = UdpSocket::bind(("127.0.0.1", port)).await {
            break (listener, Rc::new(front));
        }
    };
    let port = listener.local_addr().unwrap().port();
    tokio::task::spawn_local(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            tokio::task::spawn_local(async move {
                let mut server = TcpStream::connect(("127.0.0.1", server_port))
                    .await
                    .unwrap();
                let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
            });
        }
    });
    tokio::task::spawn_local(async move {
        // One upstream socket per client, so the server sees each at its own address.
        let mut upstream: HashMap<SocketAddr, Rc<UdpSocket>> = HashMap::new();
        let mut buf = [0u8; 2048];
        loop {
            let Ok((n, from)) = front.recv_from(&mut buf).await else {
                continue;
            };
            let socket = upstream
                .entry(from)
                .or_insert_with(|| {
                    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
                    socket.connect(("127.0.0.1", server_port)).unwrap();
                    socket.set_nonblocking(true).unwrap();
                    let socket = Rc::new(UdpSocket::from_std(socket).unwrap());
                    let (back, front, down) = (socket.clone(), front.clone(), down.clone());
                    tokio::task::spawn_local(async move {
                        let mut buf = [0u8; 2048];
                        loop {
                            let Ok(n) = back.recv(&mut buf).await else {
                                continue;
                            };
                            for d in down.pass(buf[..n].to_vec()) {
                                let _ = front.send_to(&d, from).await;
                            }
                        }
                    });
                    socket
                })
                .clone();
            for d in up.pass(buf[..n].to_vec()) {
                let _ = socket.send(&d).await;
            }
        }
    });
    port
}

// ----------------------------------------------------------------------- tests

#[test]
fn two_players_switch_to_udp_and_see_each_other_through_it() {
    run(async {
        let (server, port) = start(true).await;
        let (a, b) = (player(port, "Alice").await, player(port, "Bob").await);
        until("both on UDP", || {
            a.uses_udp() && b.uses_udp() && server.uses_udp(a.id()) && server.uses_udp(b.id())
        })
        .await;
        for x in [1.0, 2.0, 3.0] {
            a.set_coords(x, 0.0, 0.0);
            until("Bob to see Alice move", || x_of(&b, a.id()) == Some(x)).await;
        }
        b.set_coords(5.0, 0.0, 0.0);
        until("Alice to see Bob", || x_of(&a, b.id()) == Some(5.0)).await;
    });
}

#[test]
fn through_loss_duplicates_and_reordering_the_latest_position_gets_through() {
    run(async {
        let (server, port) = start(true).await;
        let front = proxy(
            port,
            Chaos::new(0x5EED_0001, 0.3, 0.1, 0.2),
            Chaos::new(0x5EED_0002, 0.3, 0.1, 0.2),
        )
        .await;
        let (a, b) = (player(front, "Alice").await, player(front, "Bob").await);
        until("both on UDP", || a.uses_udp() && b.uses_udp()).await;
        // Alice walks; many of the datagrams carrying her and her snapshots are lost.
        for step in 1..=40 {
            a.set_coords(step as f32, 0.0, 0.0);
            sleep(ms(25)).await;
        }
        until("Bob to see where Alice stopped", || {
            x_of(&b, a.id()) == Some(40.0)
        })
        .await;
        b.set_coords(-7.0, 0.0, 0.0);
        until("Alice to see Bob", || x_of(&a, b.id()) == Some(-7.0)).await;
        assert!(server.uses_udp(a.id()) && server.uses_udp(b.id()));
    });
}

#[test]
fn a_client_that_cannot_reach_the_udp_port_stays_on_the_websocket() {
    run(async {
        let (server, port) = start(true).await;
        // Every datagram is lost: binds never get an answer.
        let front = proxy(
            port,
            Chaos::new(1, 1.0, 0.0, 0.0),
            Chaos::new(2, 1.0, 0.0, 0.0),
        )
        .await;
        let (a, b) = (player(front, "Alice").await, player(front, "Bob").await);
        sleep(ms(3500)).await;
        assert!(!a.uses_udp() && !b.uses_udp());
        assert!(!server.uses_udp(a.id()) && !server.uses_udp(b.id()));
        a.set_coords(4.0, 0.0, 0.0);
        until("Bob to see Alice over the WebSocket", || {
            x_of(&b, a.id()) == Some(4.0)
        })
        .await;
    });
}

#[test]
fn a_server_without_udp_offers_none_and_its_players_still_play() {
    run(async {
        let (server, port) = start(false).await;
        let raw = Raw::join(port, "Raw").await;
        assert!(raw.welcome.get("udp").is_none());
        let (a, b) = (player(port, "Alice").await, player(port, "Bob").await);
        a.set_coords(2.0, 0.0, 0.0);
        until("Bob to see Alice", || x_of(&b, a.id()) == Some(2.0)).await;
        assert!(!a.uses_udp() && !server.uses_udp(a.id()));
    });
}

#[test]
fn datagrams_without_the_key_or_from_another_address_get_nothing() {
    run(async {
        let (server, port) = start(true).await;
        let raw = Raw::join(port, "Raw").await;
        let (id, key) = (raw.id(), raw.key());
        let socket = udp_to(port).await;

        // A wrong key, a short datagram, a bind of the wrong size: no answer at all.
        socket.send(&bind(key ^ 1)).await.unwrap();
        socket.send(&[1, 2, 3]).await.unwrap();
        socket.send(&bind(key)[..32]).await.unwrap();
        assert_eq!(answer(&socket, 300).await, None);

        // The right key: bound, with a smaller answer.
        socket.send(&bind(key)).await.unwrap();
        assert_eq!(answer(&socket, 1000).await, Some(bind_ack(key)));
        // Binding again at once is dropped.
        socket.send(&bind(key)).await.unwrap();
        assert_eq!(answer(&socket, 50).await, None);

        let state = |x: f32| {
            encode_state(
                1,
                &EntityState {
                    x,
                    ..EntityState::default()
                },
            )
        };
        // The key from another address: dropped.
        let elsewhere = udp_to(port).await;
        elsewhere.send(&data(key, 1, 0, &state(5.0))).await.unwrap();
        sleep(ms(200)).await;
        assert!(!server.player(id).unwrap().has_state);

        // From the bound address: taken.
        socket.send(&data(key, 1, 0, &state(7.0))).await.unwrap();
        until("the state to arrive", || {
            server.player(id).is_some_and(|p| p.state.x == 7.0)
        })
        .await;
        // The same datagram sequence number again: a duplicate, dropped.
        socket.send(&data(key, 1, 0, &state(9.0))).await.unwrap();
        sleep(ms(200)).await;
        assert_eq!(server.player(id).unwrap().state.x, 7.0);
        // Not switched to UDP: the client never said binding worked.
        assert!(!server.uses_udp(id));
    });
}

#[test]
fn a_snapshot_too_large_for_one_datagram_arrives_in_pieces() {
    run(async {
        let (server, port) = start(true).await;
        let a = player(port, "Alice").await;
        a.set_coords(0.0, 0.0, 0.0);
        until("Alice on UDP", || a.uses_udp()).await;
        // 150 cars in full take about 9.5 KB: eight pieces.
        for i in 0..150u16 {
            let at = [f32::from(i % 15), f32::from(i / 15), 0.0];
            server.create_entity("test", 7, at, 0.0).unwrap();
        }
        until("all 150 cars", || a.entities().len() == 150).await;
        assert!(a.uses_udp() && server.uses_udp(a.id()));
    });
}

#[test]
fn a_server_whose_udp_port_is_taken_starts_without_udp() {
    run(async {
        // Something else holds the UDP number; the TCP one is free.
        let holder = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = holder.local_addr().unwrap().port();
        let server = Server::new(ServerOptions {
            port,
            host: "127.0.0.1".to_string(),
            logger: Logger::silent(),
            ..ServerOptions::default()
        })
        .unwrap();
        assert_eq!(server.start().await.unwrap(), port);
        let raw = Raw::join(port, "Raw").await;
        assert!(raw.welcome.get("udp").is_none());
        let (a, b) = (player(port, "Alice").await, player(port, "Bob").await);
        a.set_coords(3.0, 0.0, 0.0);
        until("Bob to see Alice", || x_of(&b, a.id()) == Some(3.0)).await;
        assert!(!a.uses_udp());
    });
}
