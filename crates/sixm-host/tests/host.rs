//! The host driven frame by frame against a real server on another thread,
//! with a stand-in for the game: a world that records the characters made
//! in it and serves two native ids of its own.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use sixm_host::{ClientOptions, EntityState, Game, Host, Status};
use sixm_server::app::{App, AppOptions};
use sixm_server::logger::Logger;

const CLIENT_LUA: &str = r#"
-- 0x10 is an id the stand-in understands; SixM gives it no meaning.
AddEventHandler('probe', function()
  print('native', InvokeNative(0x10, { returns = 'int32' }))
  print('refused', pcall(InvokeNative, 0x11, { returns = 'int32' }))
end)
"#;

/// A server on its own thread. Dropping it stops the server.
struct Server {
    port: u16,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
    dir: PathBuf,
}

impl Server {
    fn start(tag: &str) -> Server {
        let dir = std::env::temp_dir().join(format!("sixm-host-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let probe = dir.join("resources/probe");
        std::fs::create_dir_all(&probe).unwrap();
        std::fs::write(
            probe.join("manifest.lua"),
            "name 'probe'\nclient_script 'client.lua'\n",
        )
        .unwrap();
        std::fs::write(probe.join("client.lua"), CLIENT_LUA).unwrap();
        let config = dir.join("server.cfg");
        std::fs::write(
            &config,
            "sv_hostname \"Host Test\"\nsv_maxclients 8\nsv_tickrate 60\nsv_streamdistance 100\n\
             endpoint_add_tcp \"127.0.0.1:0\"\nensure probe\n",
        )
        .unwrap();

        let (port_tx, port_rx) = mpsc::channel();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let resources = dir.join("resources");
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            tokio::task::LocalSet::new().block_on(&runtime, async move {
                let (logger, _log) = Logger::capture();
                let app = App::start(AppOptions {
                    config_path: Some(config),
                    resources_dir: resources,
                    port: None,
                    logger,
                })
                .await
                .unwrap();
                port_tx.send(app.server.port()).unwrap();
                let _ = stopped.await;
                app.stop("Test over.").await;
            });
        });
        let port = port_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        Server {
            port,
            stop: Some(stop),
            thread: Some(thread),
            dir,
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The stand-in for the game.
#[derive(Default)]
struct World {
    me: Cell<Option<EntityState>>,
    next: Cell<u32>,
    /// Characters made for other players: model and where they were last put.
    characters: RefCell<BTreeMap<u32, (u64, Option<EntityState>)>>,
    removed: Cell<usize>,
    lines: RefCell<Vec<String>>,
}

impl Game for World {
    type Character = u32;

    fn local_player(&self) -> Option<EntityState> {
        self.me.get()
    }

    fn create_character(&self, model: u64) -> Option<u32> {
        // An unknown model: wait for the real one.
        if model == 0 {
            return None;
        }
        let handle = self.next.get() + 1;
        self.next.set(handle);
        self.characters.borrow_mut().insert(handle, (model, None));
        Some(handle)
    }

    fn place_character(&self, character: &u32, state: &EntityState) {
        if let Some(entry) = self.characters.borrow_mut().get_mut(character) {
            entry.1 = Some(*state);
        }
    }

    fn remove_character(&self, character: u32) {
        assert!(self.characters.borrow_mut().remove(&character).is_some());
        self.removed.set(self.removed.get() + 1);
    }

    fn native_exists(&self, id: u64) -> bool {
        id == 0x10
    }

    fn invoke_native(&self, id: u64, _args: &[u64], ret: &mut [u64]) -> Result<(), String> {
        if id != 0x10 {
            return Err("unknown to this host".to_string());
        }
        ret[0] = 7;
        Ok(())
    }

    fn log(&self, line: &str) {
        self.lines.borrow_mut().push(line.to_string());
    }
}

impl World {
    /// The one character in this world, if there is exactly one.
    fn only_character(&self) -> Option<(u64, EntityState)> {
        let characters = self.characters.borrow();
        match characters.values().collect::<Vec<_>>().as_slice() {
            [(model, Some(state))] => Some((*model, *state)),
            _ => None,
        }
    }

    /// Whether the one character here is `model` and stands at `(x, y, z)`.
    fn shows(&self, model: u64, x: f32, y: f32, z: f32) -> bool {
        self.only_character()
            .is_some_and(|(m, s)| m == model && s.x == x && s.y == y && s.z == z)
    }
}

fn player(x: f32, y: f32, z: f32, model: u64) -> EntityState {
    EntityState {
        x,
        y,
        z,
        heading: 90.0,
        model,
        ..EntityState::default()
    }
}

fn host(server: &Server, name: &str, me: EntityState) -> Host<World> {
    let world = World::default();
    world.me.set(Some(me));
    let options = ClientOptions {
        port: server.port,
        name: name.to_string(),
        allow_natives: true,
        ..ClientOptions::default()
    };
    Host::start(options, world).unwrap()
}

/// Run frames on every host until `done` holds, about one frame every 2 ms.
fn frames_until(
    hosts: &mut [&mut Host<World>],
    what: &str,
    mut done: impl FnMut(&[&mut Host<World>]) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        for host in hosts.iter_mut() {
            host.frame();
        }
        if done(hosts) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn two_hosts_in_one_place_each_see_a_character_where_the_other_stands() {
    let server = Server::start("meet");
    let mut alice = host(&server, "Alice", player(10.0, 20.0, 30.0, 1));
    let mut bob = host(&server, "Bob", player(12.0, 20.0, 30.0, 2));

    frames_until(&mut [&mut alice, &mut bob], "each to see the other", |h| {
        h[0].game().shows(2, 12.0, 20.0, 30.0) && h[1].game().shows(1, 10.0, 20.0, 30.0)
    });
    assert_eq!(alice.status(), Status::Connected);
    assert_eq!(alice.game().only_character().unwrap().1.heading, 90.0);

    // Bob walks on: Alice's character for him follows, and is not made again.
    bob.game().me.set(Some(player(40.0, 25.0, 30.0, 2)));
    frames_until(
        &mut [&mut alice, &mut bob],
        "Bob's character to follow him",
        |h| h[0].game().shows(2, 40.0, 25.0, 30.0),
    );
    assert_eq!(alice.game().removed.get(), 0);
}

#[test]
fn a_new_model_replaces_the_character() {
    let server = Server::start("model");
    let mut alice = host(&server, "Alice", player(0.0, 0.0, 10.0, 1));
    let mut bob = host(&server, "Bob", player(3.0, 0.0, 10.0, 2));
    frames_until(&mut [&mut alice, &mut bob], "Alice to see Bob", |h| {
        h[0].game().shows(2, 3.0, 0.0, 10.0)
    });

    bob.game().me.set(Some(player(3.0, 0.0, 10.0, 5)));
    frames_until(&mut [&mut alice, &mut bob], "Bob's new model", |h| {
        h[0].game().shows(5, 3.0, 0.0, 10.0)
    });
    assert_eq!(alice.game().removed.get(), 1);
}

#[test]
fn a_character_goes_when_its_player_leaves_range_or_the_server() {
    let server = Server::start("leave");
    let mut alice = host(&server, "Alice", player(0.0, 0.0, 10.0, 1));
    let mut bob = host(&server, "Bob", player(5.0, 0.0, 10.0, 2));
    frames_until(&mut [&mut alice, &mut bob], "Alice to see Bob", |h| {
        h[0].game().shows(2, 5.0, 0.0, 10.0)
    });

    // The server streams within 100 m.
    bob.game().me.set(Some(player(500.0, 0.0, 10.0, 2)));
    frames_until(
        &mut [&mut alice, &mut bob],
        "Bob to leave Alice's range",
        |h| h[0].game().characters.borrow().is_empty(),
    );

    bob.game().me.set(Some(player(5.0, 0.0, 10.0, 2)));
    frames_until(&mut [&mut alice, &mut bob], "Bob to come back", |h| {
        h[0].game().shows(2, 5.0, 0.0, 10.0)
    });

    // Bob's host removes what it made in his game when it goes.
    frames_until(&mut [&mut alice, &mut bob], "Bob to see Alice", |h| {
        h[1].game().shows(1, 0.0, 0.0, 10.0)
    });
    drop(bob);
    frames_until(&mut [&mut alice], "Bob to leave the server", |h| {
        h[0].game().characters.borrow().is_empty()
    });
    assert_eq!(alice.game().removed.get(), 2);
}

#[test]
fn scripts_call_natives_through_the_game_and_its_refusals_reach_them() {
    let server = Server::start("natives");
    let mut alice = host(&server, "Alice", player(0.0, 0.0, 10.0, 1));
    frames_until(&mut [&mut alice], "the probe to run", |h| {
        if let Some(client) = h[0].client() {
            client.trigger_event("probe", &[], 0, false);
        }
        h[0].game()
            .lines
            .borrow()
            .iter()
            .any(|l| l.contains("refused"))
    });
    let lines = alice.game().lines.borrow();
    assert!(lines.iter().any(|l| l == "[probe] native\t7"), "{lines:?}");
    assert!(
        lines
            .iter()
            .any(|l| l.contains("refused\tfalse") && l.contains("unknown to this host")),
        "{lines:?}"
    );
}

#[test]
fn a_failed_connection_says_why_and_makes_no_characters() {
    // Nothing listens on this port once the listener is dropped.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let options = ClientOptions {
        port,
        ..ClientOptions::default()
    };
    let mut host = Host::start(options, World::default()).unwrap();
    frames_until(&mut [&mut host], "the connection to fail", |h| {
        matches!(h[0].status(), Status::Failed(_))
    });
    let Status::Failed(reason) = host.status() else {
        unreachable!()
    };
    assert!(!reason.is_empty());
    assert!(host.client().is_none());
    assert!(host.game().characters.borrow().is_empty());
}
