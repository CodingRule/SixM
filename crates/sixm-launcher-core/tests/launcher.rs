//! The launcher without its window, against a real master list and a real game server.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sixm_launcher_core::{Effect, Event, Launcher, Level, SessionState, Status};
use sixm_master::registry::Limits;
use sixm_master::server::{Master, MasterOptions};
use sixm_server::app::{App, AppOptions};
use sixm_server::logger::Logger;

fn run<F: Future<Output = ()>>(body: F) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, body);
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Everything the launcher told its window.
#[derive(Default)]
struct Seen {
    lines: Mutex<Vec<(Level, String)>>,
    states: Mutex<Vec<SessionState>>,
}

impl Seen {
    fn has(&self, needle: &str) -> bool {
        self.lines
            .lock()
            .unwrap()
            .iter()
            .any(|(_, l)| l.contains(needle))
    }

    fn level_of(&self, needle: &str) -> Option<Level> {
        let lines = self.lines.lock().unwrap();
        lines
            .iter()
            .find(|(_, l)| l.contains(needle))
            .map(|(level, _)| *level)
    }

    fn status(&self) -> Status {
        self.states
            .lock()
            .unwrap()
            .last()
            .map_or(Status::Idle, |s| s.status)
    }
}

async fn until(what: &str, check: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

struct World {
    dir: PathBuf,
    master_url: String,
    _master: Master,
    game: App,
    address: String,
    seen: Arc<Seen>,
    launcher: Launcher,
}

impl World {
    async fn start(tag: &str) -> World {
        let dir = std::env::temp_dir().join(format!("sixm-launcher-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let master = Master::start(MasterOptions {
            host: "127.0.0.1".to_string(),
            port: 0,
            limits: Limits {
                min_interval: Duration::from_millis(0),
                ..Limits::default()
            },
            ..MasterOptions::default()
        })
        .await
        .unwrap();
        let master_url = format!("http://127.0.0.1:{}", master.port());

        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources");
        copy_dir(&bundled, &dir.join("resources"));
        let config = dir.join("server.cfg");
        std::fs::write(
            &config,
            format!(
                "sv_hostname \"Launcher Test\"\nsv_maxclients 8\nsv_tickrate 60\n\
                 endpoint_add_tcp \"127.0.0.1:0\"\nsets tags \"test\"\nsv_master \"{master_url}\"\n\
                 ensure chat\nensure welcome\nensure hello\n"
            ),
        )
        .unwrap();
        let (logger, _log) = Logger::capture();
        let game = App::start(AppOptions {
            config_path: Some(config),
            resources_dir: dir.join("resources"),
            port: None,
            logger,
        })
        .await
        .unwrap();
        let address = format!("127.0.0.1:{}", game.server.port());

        // Start from a launcher with no master list, so no test reads the public one.
        std::fs::create_dir_all(dir.join("launcher")).unwrap();
        std::fs::write(dir.join("launcher/settings.json"), r#"{"masters":[]}"#).unwrap();

        let seen = Arc::new(Seen::default());
        let sink = seen.clone();
        let launcher = Launcher::new(
            dir.join("launcher/settings.json"),
            Arc::new(move |event| match event {
                Event::Log { level, text } => sink.lines.lock().unwrap().push((level, text)),
                Event::State { state } => sink.states.lock().unwrap().push(state),
            }),
        );
        World {
            dir,
            master_url,
            _master: master,
            game,
            address,
            seen,
            launcher,
        }
    }

    async fn stop(self) {
        drop(self.launcher);
        self.game.stop("Test over.").await;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn the_browser_shows_listed_servers_favourites_and_dead_ones() {
    run(async {
        let w = World::start("browser").await;

        // Nothing configured: an empty list, no errors.
        let empty = w.launcher.refresh().await;
        assert_eq!((empty.servers.len(), empty.masters), (0, 0));

        assert_eq!(
            w.launcher
                .exec(&format!("master add {}", w.master_url))
                .await,
            Effect::Refresh
        );
        assert_eq!(
            w.launcher.exec("master add 127.0.0.1:1").await,
            Effect::Refresh
        );
        w.launcher.set_favorite("127.0.0.1:2", true).unwrap();
        w.launcher.set_favorite(&w.address, true).unwrap();

        // The game server announces itself on start; wait for the master to have it.
        let deadline = Instant::now() + Duration::from_secs(5);
        let listing = loop {
            let listing = w.launcher.refresh().await;
            if listing
                .servers
                .iter()
                .any(|s| s.address == w.address && s.online)
            {
                break listing;
            }
            assert!(
                Instant::now() < deadline,
                "the server was never listed: {listing:?}"
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        };
        assert_eq!(listing.masters, 2);
        assert_eq!(listing.errors.len(), 1, "{:?}", listing.errors);
        assert!(listing.errors[0].starts_with("http://127.0.0.1:1: "));

        let live = listing
            .servers
            .iter()
            .find(|s| s.address == w.address)
            .unwrap();
        assert_eq!(live.name, "Launcher Test");
        assert_eq!((live.clients, live.max_clients), (0, 8));
        assert!(live.favorite && live.compatible && live.online);
        assert_eq!(live.tags, ["test"]);
        assert!(live.resources.contains(&"chat".to_string()));

        // A favourite nobody answers for is shown as offline, not dropped.
        let dead = listing
            .servers
            .iter()
            .find(|s| s.address == "127.0.0.1:2")
            .unwrap();
        assert!(!dead.online && dead.favorite);
        assert_eq!(dead.name, "127.0.0.1:2");

        let details = w.launcher.details(&w.address, false).await.unwrap();
        assert_eq!(details.server.name, "Launcher Test");
        assert!(details.server.ping.is_some());
        assert!(details.players.is_empty());
        assert!(w.launcher.details("127.0.0.1:2", false).await.is_err());
        assert!(w.launcher.details("not an address", false).await.is_err());

        let pings = w
            .launcher
            .pings(&[
                (w.address.clone(), false),
                ("127.0.0.1:2".to_string(), false),
            ])
            .await;
        assert!(pings[0].is_some());
        assert_eq!(pings[1], None);

        assert_eq!(w.launcher.exec("servers").await, Effect::Refresh);
        assert!(w.seen.has("Launcher Test"));
        assert!(w.seen.has("offline"));
        w.stop().await;
    });
}

/// Serve one fixed JSON document to whoever connects, like a file on a static host.
async fn static_file(body: String) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let body = body.clone();
            tokio::spawn(async move {
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request).await;
                let response = format!(
                    "HTTP/1.1 200 OK
content-type: application/json
content-length: {}
connection: close

{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    format!("http://127.0.0.1:{port}/community/servers.json")
}

#[test]
fn a_static_list_of_addresses_is_filled_in_by_asking_each_server() {
    run(async {
        let w = World::start("static").await;
        // What a list published from a repository looks like: addresses, nothing else.
        let url = static_file(format!(
            r#"{{"servers":[{{"address":"{}"}},{{"address":"127.0.0.1:2","secure":false}},{{"address":"not an address"}},{{"nothing":1}}]}}"#,
            w.address
        ))
        .await;
        assert_eq!(
            w.launcher.exec(&format!("master add {url}")).await,
            Effect::Refresh
        );
        assert_eq!(w.launcher.settings().masters, std::slice::from_ref(&url));

        let listing = w.launcher.refresh().await;
        assert!(listing.errors.is_empty(), "{:?}", listing.errors);
        assert_eq!(listing.servers.len(), 2, "{:?}", listing.servers);

        // The live one was asked directly: its name, players and ping are its own.
        let live = listing
            .servers
            .iter()
            .find(|s| s.address == w.address)
            .unwrap();
        assert!(live.online);
        assert_eq!(live.name, "Launcher Test");
        assert_eq!((live.clients, live.max_clients), (0, 8));
        assert!(live.ping.is_some());
        // The one that did not answer is shown as it is: offline, by its address, with no numbers made up.
        let dead = listing
            .servers
            .iter()
            .find(|s| s.address == "127.0.0.1:2")
            .unwrap();
        assert!(!dead.online);
        assert_eq!(dead.name, "127.0.0.1:2");
        assert_eq!((dead.clients, dead.max_clients, dead.ping), (0, 0, None));
        w.stop().await;
    });
}

#[test]
fn the_console_joins_a_server_talks_to_it_and_leaves() {
    run(async {
        let w = World::start("console").await;
        assert_eq!(w.launcher.exec("name Tester").await, Effect::Settings);

        assert_eq!(w.launcher.exec("say too early").await, Effect::None);
        until("the not-connected hint", || w.seen.has("Not connected")).await;

        assert_eq!(
            w.launcher.exec(&format!("connect {}", w.address)).await,
            Effect::None
        );
        until("the connection", || w.seen.status() == Status::Connected).await;
        assert!(w.seen.has(&format!("Connecting to {}", w.address)));
        assert!(w.seen.has("Joined \"Launcher Test\" as Tester"));
        // The server's own resources greet the player through client-side Lua.
        until("the welcome message", || w.seen.has("Welcome to SixM")).await;
        assert_eq!(w.seen.level_of("Welcome to SixM"), Some(Level::Script));

        let state = w.launcher.state();
        assert_eq!(state.server_name, "Launcher Test");
        assert_eq!(state.player_name, "Tester");
        assert_eq!(state.address, w.address);
        assert!(!state.game_attached);
        assert!(state.players.iter().any(|p| p.you && p.name == "Tester"));

        // Joining put the server in the history.
        let history = w.launcher.settings().history;
        assert_eq!(history.len(), 1);
        assert_eq!(
            (history[0].address.as_str(), history[0].name.as_str()),
            (w.address.as_str(), "Launcher Test")
        );
        assert!(history[0].joined_at > 0);

        // A line the launcher does not know goes to the server's resources.
        w.launcher.exec("say hello from the launcher").await;
        until("the chat echo", || {
            w.seen.has("<Tester> hello from the launcher")
        })
        .await;
        w.launcher.exec("status").await;
        assert!(w.seen.has("Connected to \"Launcher Test\""));
        assert!(w
            .seen
            .has("No game is attached, so scripts cannot call natives."));
        w.launcher.exec("players").await;
        assert!(w.seen.has("Tester (you)"));

        w.launcher.exec("disconnect").await;
        until("the disconnect", || w.seen.status() == Status::Idle).await;
        assert!(w.seen.has("Disconnected: Quit."));
        w.launcher.exec("disconnect").await;
        until("the second answer", || {
            w.seen
                .lines
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, l)| l == "Not connected.")
                .count()
                >= 1
        })
        .await;
        w.stop().await;
    });
}

#[test]
fn a_failed_connection_says_why_and_the_launcher_stays_usable() {
    run(async {
        let w = World::start("failure").await;
        let free = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        w.launcher.exec(&format!("connect 127.0.0.1:{free}")).await;
        until("the failure", || w.seen.has("Could not join")).await;
        assert_eq!(w.seen.level_of("Could not join"), Some(Level::Error));
        until("idle again", || w.seen.status() == Status::Idle).await;
        assert!(w.launcher.settings().history.is_empty());

        // And it can still join a real one afterwards.
        w.launcher.connect(&w.address, false).unwrap();
        until("the connection", || w.seen.status() == Status::Connected).await;
        assert!(w.launcher.connect("not an address", false).is_err());
        w.stop().await;
    });
}

#[test]
fn the_console_answers_its_own_commands_without_a_server() {
    run(async {
        let w = World::start("local").await;
        assert_eq!(w.launcher.exec("").await, Effect::None);
        assert_eq!(w.launcher.exec("clear").await, Effect::Clear);
        assert_eq!(w.launcher.exec("quit").await, Effect::Quit);

        w.launcher.exec("help").await;
        assert!(w.seen.has("connect <address>"));
        w.launcher.exec("connect").await;
        assert_eq!(w.seen.level_of("usage: connect"), Some(Level::Warn));
        w.launcher.exec("status").await;
        assert!(w.seen.has("Not connected."));

        // The launcher has no table of natives: those words are just lines for a server.
        w.launcher.exec("native SOMETHING").await;
        until("the forwarded line's answer", || {
            w.seen.has("Not connected, so there is no server")
        })
        .await;

        assert_eq!(
            w.launcher.exec("favorite add Play.Example.com").await,
            Effect::Settings
        );
        w.launcher.exec("favorite list").await;
        assert!(w.seen.has("play.example.com:30120"));
        w.launcher.exec("favorite add not an address").await;
        assert!(w.seen.has("is not a server address"));
        w.launcher.exec("master list").await;
        assert!(w.seen.has("No master list is set"));

        // Every line that was typed is echoed, so the console reads as a transcript.
        assert_eq!(w.seen.level_of("native SOMETHING"), Some(Level::Input));

        // Settings survive a restart of the launcher.
        let saved = w
            .launcher
            .save_settings("  Carol  ", vec!["list.example.com:30110".into()]);
        assert_eq!(saved.player_name, "Carol");
        assert_eq!(saved.masters, ["http://list.example.com:30110"]);
        let again = Launcher::new(w.dir.join("launcher/settings.json"), Arc::new(|_| {}));
        assert_eq!(again.settings().player_name, "Carol");
        assert_eq!(again.settings().favorites, ["play.example.com:30120"]);
        drop(again);
        w.stop().await;
    });
}
