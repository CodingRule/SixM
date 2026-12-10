//! A real master and real game servers on this machine.

use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sixm_master::registry::Limits;
use sixm_master::server::{Master, MasterOptions};
use sixm_master::{client, Announce};
use sixm_server::app::{App, AppOptions};
use sixm_server::logger::Logger;

fn run<F: Future<Output = ()>>(body: F) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, body);
}

/// Read the list until it holds a server.
async fn first_listed(url: &str) -> sixm_master::ListedServer {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(server) = client::list(url).await.unwrap().into_iter().next() {
            return server;
        }
        assert!(Instant::now() < deadline, "the server was never listed");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn master(limits: Limits) -> (Master, String, Arc<Mutex<Vec<String>>>) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink = lines.clone();
    let master = Master::start(MasterOptions {
        host: "127.0.0.1".to_string(),
        port: 0,
        limits,
        trusted_proxies: vec![],
        log: Arc::new(move |line| sink.lock().unwrap().push(line.to_string())),
    })
    .await
    .unwrap();
    let url = format!("http://127.0.0.1:{}", master.port());
    (master, url, lines)
}

fn fast() -> Limits {
    Limits {
        min_interval: Duration::from_millis(0),
        ..Limits::default()
    }
}

struct Game {
    app: App,
    dir: PathBuf,
    log: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
}

impl Game {
    /// A game server with `extra` appended to its configuration.
    async fn start(tag: &str, extra: &str) -> Game {
        let dir = std::env::temp_dir().join(format!("sixm-master-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("resources/one")).unwrap();
        std::fs::write(dir.join("resources/one/manifest.lua"), "name 'one'\n").unwrap();
        let config = dir.join("server.cfg");
        std::fs::write(
            &config,
            format!(
                "sv_hostname \"Listed {tag}\"\nsv_maxclients 12\nendpoint_add_tcp \"127.0.0.1:0\"\n\
                 sets tags \"rp, test\"\nsets gametype \"freeroam\"\nensure one\n{extra}\n"
            ),
        )
        .unwrap();
        let (logger, log) = Logger::capture();
        let app = App::start(AppOptions {
            config_path: Some(config),
            resources_dir: dir.join("resources"),
            port: None,
            logger,
        })
        .await
        .unwrap();
        Game { app, dir, log }
    }

    fn port(&self) -> u16 {
        self.app.server.port()
    }

    async fn stop(self) {
        self.app.stop("Test over.").await;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_server_lists_itself_and_a_launcher_reads_the_list() {
    run(async {
        let (master, url, lines) = master(fast()).await;
        let game = Game::start("auto", &format!("sv_master \"{url}\"")).await;

        let listed = first_listed(&url).await;
        assert_eq!(listed.address, format!("127.0.0.1:{}", game.port()));
        assert_eq!(listed.name, "Listed auto");
        assert_eq!((listed.clients, listed.max_clients), (0, 12));
        assert_eq!(listed.protocol, 6);
        assert_eq!(listed.tags, ["rp", "test"]);
        assert_eq!(
            listed.vars.get("gametype").map(String::as_str),
            Some("freeroam")
        );
        assert_eq!(listed.resources, ["one"]);
        assert!(!listed.secure);
        assert_eq!(master.len(), 1);

        // Both sides say so, once.
        let wanted = format!("listed on {url} as 127.0.0.1:{}", game.port());
        assert!(
            game.log.borrow().iter().any(|l| l.contains(&wanted)),
            "{:?}",
            game.log.borrow()
        );
        assert!(lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("\"Listed auto\"")));

        // A launcher can also look at the server directly.
        let probe = client::probe("127.0.0.1", game.port(), false, None)
            .await
            .unwrap();
        assert_eq!(probe.name, "Listed auto");
        assert_eq!(
            client::players("127.0.0.1", game.port(), false)
                .await
                .unwrap(),
            vec![]
        );
        game.stop().await;
    });
}

#[test]
fn only_a_reachable_sixm_server_at_the_announcing_address_is_listed() {
    run(async {
        let (master, url, _) = master(fast()).await;

        // Nothing listens on this port.
        let free = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let reply = client::announce(
            &url,
            &Announce {
                port: free,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!reply.ok);
        assert!(
            reply.error.contains("could not reach your server"),
            "{reply:?}"
        );

        // Something listens, but it is not a SixM game server (it is the master itself).
        let reply = client::announce(
            &url,
            &Announce {
                port: master.port(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!reply.ok, "{reply:?}");

        // A name that points somewhere else cannot be listed from here: the master
        // never connects anywhere but the address the announcement came from.
        let game = Game::start("spoof", "").await;
        let reply = client::announce(
            &url,
            &Announce {
                port: game.port(),
                address: Some(format!("192.0.2.1:{}", game.port())),
                secure: false,
            },
        )
        .await
        .unwrap();
        assert!(!reply.ok);
        assert!(reply.error.contains("does not resolve to"), "{reply:?}");

        // A name that does point here is accepted and is what the list shows.
        let reply = client::announce(
            &url,
            &Announce {
                port: game.port(),
                address: Some(format!("localhost:{}", game.port())),
                secure: false,
            },
        )
        .await
        .unwrap();
        assert!(reply.ok, "{reply:?}");
        assert_eq!(reply.address, format!("localhost:{}", game.port()));
        assert_eq!(client::list(&url).await.unwrap().len(), 1);

        // Malformed announcements.
        for body in [
            "{}",
            "not json",
            r#"{"port":0}"#,
            r#"{"port":1,"address":"a b"}"#,
        ] {
            let response = reqwest::Client::new()
                .post(format!("{url}/announce"))
                .body(body)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), 400, "{body}");
        }
        game.stop().await;
    });
}

#[test]
fn announcing_is_rate_limited_and_entries_expire() {
    run(async {
        let (_master, url, _) = master(Limits {
            ttl: Duration::from_millis(400),
            min_interval: Duration::from_millis(250),
            ..Limits::default()
        })
        .await;
        let game = Game::start("expire", "").await;
        let announcement = Announce {
            port: game.port(),
            ..Default::default()
        };

        assert!(client::announce(&url, &announcement).await.unwrap().ok);
        let again = client::announce(&url, &announcement).await.unwrap();
        assert!(!again.ok);
        assert!(again.error.contains("too often"), "{again:?}");
        assert_eq!(client::list(&url).await.unwrap().len(), 1);

        tokio::time::sleep(Duration::from_millis(450)).await;
        assert_eq!(client::list(&url).await.unwrap(), vec![]);
        game.stop().await;
    });
}

#[test]
fn the_master_answers_plain_requests_sensibly() {
    run(async {
        let (_master, url, _) = master(fast()).await;
        let http = reqwest::Client::new();
        let home = http.get(&url).send().await.unwrap();
        assert_eq!(home.status().as_u16(), 200);
        assert!(home.text().await.unwrap().contains("0 server(s)"));

        let list = http
            .get(format!("{url}/servers.json"))
            .send()
            .await
            .unwrap();
        assert_eq!(list.headers()["access-control-allow-origin"], "*");
        assert_eq!(list.text().await.unwrap(), r#"{"servers":[]}"#);

        assert_eq!(
            http.get(format!("{url}/announce"))
                .send()
                .await
                .unwrap()
                .status()
                .as_u16(),
            405
        );
        assert_eq!(
            http.get(format!("{url}/nope"))
                .send()
                .await
                .unwrap()
                .status()
                .as_u16(),
            404
        );
        // Something that is not a master at all.
        let free = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert!(client::list(&format!("127.0.0.1:{free}")).await.is_err());
    });
}
