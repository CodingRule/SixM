//! End-to-end: a real server with the bundled resources, and real clients
//! running the client-side Lua the server hands them.

use std::cell::RefCell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use sixm_client::{flags, Client, ClientListener, ClientOptions, EntityState, GameBridge};
use sixm_server::app::{App, AppOptions};
use sixm_server::logger::Logger;

/// Run a test body on the single-threaded runtime the server and clients need.
fn run<F: Future<Output = ()>>(body: F) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, body);
}

/// Poll until `check` returns something.
async fn until<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn pause(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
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

/// What one client printed.
#[derive(Default)]
struct Lines(RefCell<Vec<String>>);

impl Lines {
    fn any(&self, test: impl Fn(&str) -> bool) -> Option<()> {
        self.0.borrow().iter().any(|l| test(l)).then_some(())
    }

    fn contains(&self, needle: &str) -> Option<()> {
        self.any(|l| l.contains(needle))
    }

    fn len(&self) -> usize {
        self.0.borrow().len()
    }
}

impl ClientListener for Lines {
    fn print(&self, line: &str) {
        self.0.borrow_mut().push(line.to_string());
    }
}

struct Harness {
    app: App,
    dir: PathBuf,
    server_log: Rc<RefCell<Vec<String>>>,
    clients: RefCell<Vec<Client>>,
}

impl Harness {
    async fn boot() -> Harness {
        Harness::boot_with("").await
    }

    /// As [`boot`](Self::boot), with `extra` added at the end of the server's configuration.
    async fn boot_with(extra: &str) -> Harness {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("sixm-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources");
        copy_dir(&bundled, &dir.join("resources"));
        // A resource whose handler is local only: clients must not be able to trigger it.
        let probe = dir.join("resources/probe");
        std::fs::create_dir_all(&probe).unwrap();
        std::fs::write(
            probe.join("manifest.lua"),
            "name 'probe'\nserver_script 'server.lua'\nclient_script 'client.lua'\n",
        )
        .unwrap();
        // `serverstate <id>` and `clientstate <id>` print what each side's scripts read of a player's state.
        let describe = r#"
local function describe(id)
  local v = GetPlayerVelocity(id)
  local f = GetPlayerFlags(id)
  return ('model=%x v=%.2f,%.2f,%.2f flags=%d vehicle=%s aiming=%s'):format(
    GetPlayerModel(id), v.x, v.y, v.z, f, f & PlayerFlags.IN_VEHICLE ~= 0, f & PlayerFlags.AIMING ~= 0)
end
"#;
        std::fs::write(
            probe.join("server.lua"),
            format!(
                "AddEventHandler('secret:local', function() TriggerClientEvent('chat:message', -1, 'x', 'leaked') end)\n\
                 {describe}\n\
                 RegisterCommand('serverstate', function(source, args)\n\
                 TriggerClientEvent('chat:message', source, 'server', describe(args[1]))\n\
                 end, false)\n"
            ),
        )
        .unwrap();
        std::fs::write(
            probe.join("client.lua"),
            format!(
                "{describe}\n\
                 RegisterCommand('clientstate', function(_, args) print(describe(args[1])) end, false)\n"
            ),
        )
        .unwrap();

        let config = dir.join("server.cfg");
        std::fs::write(
            &config,
            format!(
                "sv_hostname \"Test Server\"\nsv_maxclients 8\nsv_tickrate 60\nsv_streamdistance 100\n\
                 endpoint_add_tcp \"127.0.0.1:0\"\nset welcome_message \"hi there\"\n\
                 ensure chat\nensure welcome\nensure hello\nensure probe\n{extra}"
            ),
        )
        .unwrap();

        let (logger, server_log) = Logger::capture();
        let app = App::start(AppOptions {
            config_path: Some(config),
            resources_dir: dir.join("resources"),
            port: None,
            logger,
        })
        .await
        .unwrap();
        Harness {
            app,
            dir,
            server_log,
            clients: RefCell::new(Vec::new()),
        }
    }

    async fn try_join(&self, name: &str) -> Result<(Client, Rc<Lines>), String> {
        let lines = Rc::new(Lines::default());
        let options = ClientOptions {
            port: self.app.server.port(),
            name: name.to_string(),
            ..ClientOptions::default()
        };
        let client = Client::connect(options, lines.clone()).await?;
        self.clients.borrow_mut().push(client.clone());
        Ok((client, lines))
    }

    async fn join(&self, name: &str) -> (Client, Rc<Lines>) {
        self.try_join(name).await.unwrap()
    }

    /// Join as a client that runs inside a game.
    async fn join_in_game(
        &self,
        name: &str,
        game: Rc<dyn GameBridge>,
        allow_natives: bool,
    ) -> (Client, Rc<Lines>) {
        let lines = Rc::new(Lines::default());
        let options = ClientOptions {
            port: self.app.server.port(),
            name: name.to_string(),
            allow_natives,
            ..ClientOptions::default()
        };
        let client = Client::connect_with_game(options, lines.clone(), Some(game))
            .await
            .unwrap();
        self.clients.borrow_mut().push(client.clone());
        (client, lines)
    }

    async fn shutdown(self) {
        for client in self.clients.borrow().iter() {
            client.disconnect("Test over.");
        }
        self.app.stop("Test over.").await;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn bundled_resources_start_without_script_errors() {
    run(async {
        let h = Harness::boot().await;
        assert_eq!(
            h.app.resources.running(),
            ["chat", "welcome", "hello", "probe"]
        );
        let errors: Vec<String> = h
            .server_log
            .borrow()
            .iter()
            .filter(|l| l.contains("ERROR"))
            .cloned()
            .collect();
        assert!(errors.is_empty(), "{errors:?}");
        h.shutdown().await;
    });
}

/// A game that answers two ids. SixM gives the numbers no meaning.
#[derive(Default)]
struct StubGame {
    calls: RefCell<Vec<(u64, usize)>>,
}

impl GameBridge for StubGame {
    fn native_exists(&self, id: u64) -> bool {
        id == 0x21 || id == 0x22
    }

    fn invoke_native(&self, id: u64, args: &[u64], ret: &mut [u64]) -> Result<(), String> {
        self.calls.borrow_mut().push((id, args.len()));
        let float = |value: f32| u64::from(value.to_bits());
        match id {
            0x21 => ret[0] = 9,
            0x22 => ret.copy_from_slice(&[float(7.5) | float(8.5) << 32, float(9.5)]),
            other => return Err(format!("{other:#x} is not in this stub")),
        }
        Ok(())
    }
}

/// A resource whose client script calls natives only when a game is attached.
const GAME_RESOURCE: &str = r#"
RegisterCommand('gamehour', function()
  if not IsGameAttached() then
    print('no game is attached to this client')
    return
  end
  print(('hour %d, exists %s'):format(InvokeNative(0x21, { returns = 'int32' }), tostring(DoesNativeExist(0x21))))
  local pos = InvokeNative(0x22, { args = { 'int32' }, returns = 'vector3' }, 0)
  print(('game: %.1f, %.1f, %.1f'):format(pos.x, pos.y, pos.z))
  print('unknown', pcall(InvokeNative, 0x99, {}))
end, false)
"#;

#[test]
fn a_resource_calls_natives_in_a_game_and_degrades_without_one() {
    run(async {
        let h = Harness::boot().await;
        let folder = h.dir.join("resources/gamecalls");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("manifest.lua"),
            "name 'gamecalls'\nclient_script 'client.lua'\n",
        )
        .unwrap();
        std::fs::write(folder.join("client.lua"), GAME_RESOURCE).unwrap();
        h.app.resources.scan();
        assert!(h.app.resources.start("gamecalls"));

        // Headless: the script sees there is no game and says so.
        let (alice, alice_lines) = h.join("Alice").await;
        assert!(!alice.has_game());
        alice.execute_command("gamehour");
        assert!(alice_lines
            .contains("no game is attached to this client")
            .is_some());

        // In a game whose host allowed natives: the same resource calls through the bridge.
        let game = Rc::new(StubGame::default());
        let (bob, bob_lines) = h.join_in_game("Bob", game.clone(), true).await;
        assert!(bob.has_game());
        bob.execute_command("gamehour");
        assert!(bob_lines.contains("hour 9, exists true").is_some());
        assert!(bob_lines.contains("game: 7.5, 8.5, 9.5").is_some());
        assert!(bob_lines
            .any(|l| l.contains("unknown\tfalse") && l.contains("is not in this stub"))
            .is_some());
        assert!(bob_lines.any(|l| l.contains("script error")).is_none());
        assert_eq!(*game.calls.borrow(), [(0x21, 0), (0x22, 1), (0x99, 0)]);

        // In a game whose host did not allow natives: calls are refused before the game sees them.
        let strict = Rc::new(StubGame::default());
        let (carol, carol_lines) = h.join_in_game("Carol", strict.clone(), false).await;
        carol.execute_command("gamehour");
        assert!(carol_lines
            .any(|l| l.contains("script error") && l.contains("turned off"))
            .is_some());
        assert!(strict.calls.borrow().is_empty());
        h.shutdown().await;
    });
}

#[test]
fn a_joining_player_is_welcomed_and_announced() {
    run(async {
        let h = Harness::boot().await;
        let (alice, alice_lines) = h.join("Alice").await;
        until("the welcome message", || {
            alice_lines.contains("<server> hi there")
        })
        .await;
        let (bob, _) = h.join("Bob").await;
        until("the join announcement", || {
            alice_lines.contains("Bob joined (2 online)")
        })
        .await;
        assert_eq!(alice.player(bob.id()).unwrap().name, "Bob");
        assert_eq!(bob.player(alice.id()).unwrap().name, "Alice");
        h.shutdown().await;
    });
}

#[test]
fn chat_goes_from_a_client_through_server_lua_to_every_client() {
    run(async {
        let h = Harness::boot().await;
        let (alice, alice_lines) = h.join("Alice").await;
        let (_bob, bob_lines) = h.join("Bob").await;
        alice.execute_command("say hello \"big world\"");
        until("chat at Bob", || {
            bob_lines.contains("<Alice> hello big world")
        })
        .await;
        until("chat echoed to Alice", || {
            alice_lines.contains("<Alice> hello big world")
        })
        .await;
        h.shutdown().await;
    });
}

#[test]
fn net_event_round_trip() {
    run(async {
        let h = Harness::boot().await;
        let (alice, lines) = h.join("Alice").await;
        alice.execute_command("/hello");
        until("the pong", || {
            lines.any(|l| l.contains("pong: round trip") && l.contains("1 player(s) online"))
        })
        .await;
        h.shutdown().await;
    });
}

#[test]
fn a_command_the_client_does_not_own_runs_on_the_server_for_that_player() {
    run(async {
        let h = Harness::boot().await;
        let (alice, lines) = h.join("Alice").await;
        alice.set_coords(1.0, 2.0, 3.0);
        until("the server to know the position", || {
            h.app.server.player(alice.id()).filter(|p| p.state.z == 3.0)
        })
        .await;
        alice.execute_command("players");
        until("the player list", || {
            lines.any(|l| l.contains("#1 Alice") && l.contains("(1.0, 2.0, 3.0)"))
        })
        .await;
        h.shutdown().await;
    });
}

#[test]
fn players_cannot_run_restricted_commands_or_unregistered_net_events() {
    run(async {
        let h = Harness::boot().await;
        let (alice, _) = h.join("Alice").await;
        let (_bob, bob_lines) = h.join("Bob").await;
        // `say` on the server is console-only; sent raw it must not be broadcast as "console".
        alice.emit_net(
            "__sixm:command",
            vec!["say impersonating the console".into()],
        );
        // An event no resource registered as a net event must be ignored.
        alice.emit_net("secret:local", vec![]);
        alice.execute_command("say marker");
        until("the marker line", || bob_lines.contains("<Alice> marker")).await;
        assert!(
            bob_lines.contains("impersonating").is_none(),
            "a restricted command ran for a player"
        );
        assert!(
            bob_lines.contains("leaked").is_none(),
            "an unregistered net event was delivered"
        );
        // The same event does reach the handler when the server itself triggers it.
        h.app.resources.trigger_event("secret:local", &[], 0, false);
        until("the local event", || bob_lines.contains("leaked")).await;
        h.shutdown().await;
    });
}

#[test]
fn positions_sync_and_respect_the_stream_distance() {
    run(async {
        let h = Harness::boot().await;
        let (alice, _) = h.join("Alice").await;
        let (bob, _) = h.join("Bob").await;
        alice.set_coords(10.0, 20.0, 30.0);
        alice.set_heading(90.0);
        bob.set_coords(12.0, 20.0, 30.0);
        // Alice's first tick may already have sent her starting position; wait for the new one.
        let seen = until("Alice streamed to Bob", || {
            bob.player(alice.id())
                .and_then(|p| p.state)
                .filter(|s| s.heading == 90.0)
        })
        .await;
        assert_eq!(
            (seen.x, seen.y, seen.z, seen.heading),
            (10.0, 20.0, 30.0, 90.0)
        );
        until("Bob streamed to Alice", || {
            alice
                .player(bob.id())
                .and_then(|p| p.state)
                .filter(|s| s.x == 12.0)
        })
        .await;

        bob.set_coords(5000.0, 0.0, 0.0); // well past sv_streamdistance 100
        until("Bob to leave Alice's range", || {
            alice.player(bob.id()).filter(|p| p.state.is_none())
        })
        .await;
        until("Alice to leave Bob's range", || {
            bob.player(alice.id()).filter(|p| p.state.is_none())
        })
        .await;

        bob.set_coords(11.0, 20.0, 30.0);
        until("Bob back in range", || {
            alice
                .player(bob.id())
                .and_then(|p| p.state)
                .filter(|s| s.x == 11.0)
        })
        .await;
        h.shutdown().await;
    });
}

#[test]
fn scripts_read_model_velocity_and_flags_on_both_sides() {
    run(async {
        let h = Harness::boot().await;
        let (alice, alice_lines) = h.join("Alice").await;
        let (bob, bob_lines) = h.join("Bob").await;
        bob.set_coords(12.0, 20.0, 30.0);
        alice.set_state(EntityState {
            x: 10.0,
            y: 20.0,
            z: 30.0,
            vx: 1.5,
            vy: -2.0,
            vz: 0.25,
            // Above 2^63: scripts get a negative integer with the same bits, which `%x` prints back.
            model: 0xDEAD_BEEF_CAFE_F00D,
            flags: flags::IN_VEHICLE | flags::DEAD,
            ..EntityState::default()
        });
        let expected = "model=deadbeefcafef00d v=1.50,-2.00,0.25 flags=9 vehicle=true aiming=false";

        until("the server to know Alice's state", || {
            h.app
                .server
                .player(alice.id())
                .filter(|p| p.state.flags != 0)
        })
        .await;
        bob.execute_command(&format!("serverstate {}", alice.id()));
        until("the server's reading", || {
            bob_lines.contains(&format!("<server> {expected}"))
        })
        .await;

        // Client scripts read the smoothed state, whose velocity reaches the new value two ticks after the snapshot.
        until("Alice streamed to Bob", || {
            bob.smoothed_state(alice.id())
                .filter(|s| s.flags != 0 && s.vx == 1.5 && s.vy == -2.0 && s.vz == 0.25)
        })
        .await;
        bob.execute_command(&format!("clientstate {}", alice.id()));
        until("Bob's client reading", || {
            bob_lines.contains(&format!("[probe] {expected}"))
        })
        .await;
        // A client reads its own player the same way.
        alice.execute_command(&format!("clientstate {}", alice.id()));
        until("Alice's own reading", || {
            alice_lines.contains(&format!("[probe] {expected}"))
        })
        .await;
        h.shutdown().await;
    });
}

#[test]
fn a_remote_player_is_drawn_smoothly_and_settles_where_they_stopped() {
    run(async {
        let h = Harness::boot().await;
        let (alice, _) = h.join("Alice").await;
        let (bob, _) = h.join("Bob").await;
        bob.set_coords(0.0, 0.0, 0.0);
        // Alice walks along x, one step per tick at the test's 60 Hz, then stops at 20.
        let mut shown = Vec::new();
        for step in 1..=20 {
            alice.set_coords(step as f32, 0.0, 0.0);
            pause(17).await;
            if let Some(s) = bob.smoothed_state(alice.id()) {
                shown.push(s.x);
            }
        }
        until("Alice to settle where she stopped", || {
            bob.smoothed_state(alice.id()).filter(|s| s.x == 20.0)
        })
        .await;
        // Drawn two ticks behind, she only ever moves forward.
        assert!(!shown.is_empty());
        for pair in shown.windows(2) {
            assert!(pair[1] >= pair[0], "moved backwards: {shown:?}");
        }
        // Out of range, there is nothing to draw.
        alice.set_coords(5000.0, 0.0, 0.0);
        until("Alice to leave Bob's range", || {
            bob.player(alice.id()).filter(|p| p.state.is_none())
        })
        .await;
        assert!(bob.smoothed_state(alice.id()).is_none());
        h.shutdown().await;
    });
}

#[test]
fn a_resource_can_refuse_a_connection_in_player_connecting() {
    run(async {
        let h = Harness::boot().await;
        let refused = h
            .try_join("X")
            .await
            .err()
            .expect("a one-letter name is refused");
        assert!(refused.contains("at least 2 characters"), "{refused}");
        assert_eq!(h.app.server.player_count(), 0);
        h.shutdown().await;
    });
}

#[test]
fn leaving_is_announced_and_stopping_a_resource_removes_its_handlers() {
    run(async {
        let h = Harness::boot().await;
        let (alice, lines) = h.join("Alice").await;
        let (bob, _) = h.join("Bob").await;
        let bob_id = bob.id();
        bob.disconnect("Quit.");
        until("the leave announcement", || lines.contains("Bob left")).await;
        assert!(alice.player(bob_id).is_none());

        assert!(h.app.resources.stop("hello"));
        let before = lines.len();
        alice.execute_command("hello"); // the client side still sends the ping; nobody answers
        pause(150).await;
        assert!(!lines.0.borrow()[before..]
            .iter()
            .any(|l| l.contains("pong")));
        h.shutdown().await;
    });
}

#[test]
fn a_script_that_never_yields_does_not_stop_the_server() {
    run(async {
        let h = Harness::boot().await;
        let (alice, lines) = h.join("Alice").await;
        let spin = h.dir.join("resources/spin");
        std::fs::create_dir_all(&spin).unwrap();
        std::fs::write(
            spin.join("manifest.lua"),
            "name 'spin'\nserver_script 'server.lua'\n",
        )
        .unwrap();
        std::fs::write(
            spin.join("server.lua"),
            "CreateThread(function() Wait(0) while true do end end)\n",
        )
        .unwrap();
        h.app.console_line("refresh");
        h.app.console_line("start spin");
        // The runaway thread is killed and reported, and the server keeps serving.
        until("the watchdog report", || {
            h.server_log
                .borrow()
                .iter()
                .any(|l| l.contains("[spin]") && l.contains("instruction limit"))
                .then_some(())
        })
        .await;
        alice.execute_command("/hello");
        until("the pong after the runaway script", || {
            lines.contains("pong: round trip")
        })
        .await;
        h.shutdown().await;
    });
}

#[test]
fn console_commands_work() {
    run(async {
        let h = Harness::boot().await;
        let (_alice, lines) = h.join("Alice").await;
        let (bob, _) = h.join("Bob").await;
        h.app.console_line("say from the console");
        until("the console chat line", || {
            lines.contains("<console> from the console")
        })
        .await;
        h.app
            .console_line(&format!("kick {} being a test", bob.id()));
        until("the kick", || (!bob.is_connected()).then_some(())).await;
        until("the kick announcement", || {
            lines.contains("Bob left (being a test)")
        })
        .await;
        h.app.console_line("nonsense");
        assert!(h
            .server_log
            .borrow()
            .iter()
            .any(|l| l.contains("unknown command: nonsense")));
        h.shutdown().await;
    });
}

#[test]
fn bans_from_the_console_and_from_scripts_are_kept_beside_the_configuration() {
    run(async {
        let h = Harness::boot().await;
        let banner = h.dir.join("resources/banner");
        std::fs::create_dir_all(&banner).unwrap();
        std::fs::write(
            banner.join("manifest.lua"),
            "name 'banner'\nserver_script 'server.lua'\n",
        )
        .unwrap();
        std::fs::write(
            banner.join("server.lua"),
            "RegisterCommand('bantest', function()\n\
               local ok = BanIdentifier('ip:198.51.100.9', 'from a script')\n\
               local ban = GetBan('ip:198.51.100.9')\n\
               print(('banned %s %s %d'):format(tostring(ok), ban.reason, #GetBans()))\n\
               print(('lifted %s %s'):format(tostring(UnbanIdentifier('ip:198.51.100.9')), tostring(GetBan('ip:198.51.100.9'))))\n\
               print(('no player %s'):format(tostring(BanPlayer(999, 'x'))))\n\
             end, true)\n",
        )
        .unwrap();
        h.app.console_line("refresh");
        h.app.console_line("start banner");
        h.app.console_line("bantest");
        let log = h.server_log.clone();
        let logged = |needle: &str| {
            let (needle, log) = (needle.to_string(), log.clone());
            move || {
                log.borrow()
                    .iter()
                    .any(|l| l.contains(&needle))
                    .then_some(())
            }
        };
        until("the script's ban", logged("banned true from a script 1")).await;
        until("the script's unban", logged("lifted true nil")).await;
        until("no ban for no player", logged("no player false")).await;

        let (bob, _) = h.join("Bob").await;
        h.app.console_line(&format!("ban {} spamming", bob.id()));
        until("Bob's ban", logged("banned player")).await;
        until("Bob to leave", || {
            (h.app.server.player_count() == 0).then_some(())
        })
        .await;
        let file = std::fs::read_to_string(h.dir.join("bans.json")).unwrap();
        assert!(
            file.contains("ip:127.0.0.1") && file.contains("spamming"),
            "{file}"
        );
        let refused = h.try_join("Bob").await.err().expect("Bob is banned");
        assert!(refused.contains("banned: spamming"), "{refused}");
        h.app.console_line("banlist");
        until("the list", logged("ip:127.0.0.1  spamming")).await;
        h.app.console_line("unban ip:127.0.0.1");
        until("the unban", logged("unbanned ip:127.0.0.1")).await;
        let _back = h.join("Bob").await;
        h.shutdown().await;
    });
}

#[test]
fn a_vehicle_made_by_a_resource_is_seen_by_client_scripts_and_goes_with_its_resource() {
    run(async {
        let h = Harness::boot().await;
        let garage = h.dir.join("resources/garage");
        std::fs::create_dir_all(&garage).unwrap();
        std::fs::write(
            garage.join("manifest.lua"),
            "name 'garage'\nserver_script 'server.lua'\nclient_script 'client.lua'\n",
        )
        .unwrap();
        std::fs::write(
            garage.join("server.lua"),
            "local car = CreateVehicle('0x00000000ABCD0001', 5.0, 0.0, 0.0, 90.0)\n\
             RegisterCommand('servercars', function()\n\
               local c = GetEntityCoords(car)\n\
               print(('server sees %d at %.1f model %x owner %d, %d in all'):format(\n\
                 car, c.x, GetEntityModel(car), GetEntityOwner(car), #GetAllVehicles()))\n\
               print(('no vehicle 999: %s %s'):format(tostring(DoesEntityExist(999)), tostring(GetEntityCoords(999))))\n\
             end, true)\n",
        )
        .unwrap();
        std::fs::write(
            garage.join("client.lua"),
            "RegisterCommand('clientcars', function()\n\
               for _, id in ipairs(GetAllVehicles()) do\n\
                 local c = GetEntityCoords(id)\n\
                 print(('client sees %d at %.1f heading %.0f model %x'):format(id, c.x, GetEntityHeading(id), GetEntityModel(id)))\n\
               end\n\
             end, false)\n",
        )
        .unwrap();
        h.app.console_line("refresh");
        h.app.console_line("start garage");
        let log = h.server_log.clone();
        let logged = |needle: &str| {
            let (needle, log) = (needle.to_string(), log.clone());
            move || {
                log.borrow()
                    .iter()
                    .any(|l| l.contains(&needle))
                    .then_some(())
            }
        };
        h.app.console_line("servercars");
        until(
            "the server's view",
            logged("server sees 1 at 5.0 model abcd0001 owner 0, 1 in all"),
        )
        .await;
        until("no such vehicle", logged("no vehicle 999: false nil")).await;

        let (alice, lines) = h.join("Alice").await;
        until("the car to reach the client", || {
            (!alice.entities().is_empty()).then_some(())
        })
        .await;
        alice.execute_command("clientcars");
        until("the client script's view", || {
            lines.contains("client sees 1 at 5.0 heading 90 model abcd0001")
        })
        .await;

        // Stopping the resource takes its vehicle away, for the server and the client.
        assert!(h.app.resources.stop("garage"));
        assert!(h.app.server.entity_ids().is_empty());
        until("the car to leave the client", || {
            alice.entities().is_empty().then_some(())
        })
        .await;
        h.shutdown().await;
    });
}

#[test]
fn the_owner_of_a_vehicle_drives_it_from_a_client_script_and_everyone_sees_it() {
    run(async {
        let h = Harness::boot().await;
        let garage = h.dir.join("resources/garage");
        std::fs::create_dir_all(&garage).unwrap();
        std::fs::write(
            garage.join("manifest.lua"),
            "name 'garage'\nserver_script 'server.lua'\nclient_script 'client.lua'\n",
        )
        .unwrap();
        std::fs::write(
            garage.join("server.lua"),
            "CreateVehicle(42, 2.0, 0.0, 0.0, 0.0)\n\
             AddEventHandler('entityOwnerChanged', function(id, from, to)\n\
               print(('owner of %d: %d -> %d'):format(id, from, to))\n\
             end)\n",
        )
        .unwrap();
        std::fs::write(
            garage.join("client.lua"),
            "RegisterCommand('drive', function()\n\
               for _, id in ipairs(GetAllVehicles()) do\n\
                 print(('control %s, moved %s'):format(tostring(NetworkHasControlOfEntity(id)),\n\
                   tostring(SetEntityCoords(id, 9.0, 0.0, 0.0))))\n\
               end\n\
             end, false)\n",
        )
        .unwrap();
        h.app.console_line("refresh");
        h.app.console_line("start garage");

        let (driver, lines) = h.join("Driver").await;
        driver.set_coords(1.0, 0.0, 0.0);
        until("the car to be the driver's", || {
            (driver.owns(1) && driver.entity(1).is_some()).then_some(())
        })
        .await;
        let log = h.server_log.clone();
        until("the owner event", || {
            log.borrow()
                .iter()
                .any(|l| l.contains(&format!("owner of 1: 0 -> {}", driver.id())))
                .then_some(())
        })
        .await;

        let (watcher, _) = h.join("Watcher").await;
        watcher.set_coords(30.0, 0.0, 0.0);
        driver.execute_command("drive");
        until("the script's answer", || {
            lines.contains("control true, moved true")
        })
        .await;
        until("the server to see the move", || {
            (h.app.server.entity(1).map(|e| e.x) == Some(9.0)).then_some(())
        })
        .await;
        until("the watcher to see it", || {
            (watcher.entity(1).map(|e| e.x) == Some(9.0)).then_some(())
        })
        .await;
        assert!(!watcher.owns(1));
        h.shutdown().await;
    });
}

#[test]
fn players_get_in_and_out_of_vehicles_from_scripts_on_both_sides() {
    run(async {
        let h = Harness::boot().await;
        let garage = h.dir.join("resources/garage");
        std::fs::create_dir_all(&garage).unwrap();
        std::fs::write(
            garage.join("manifest.lua"),
            "name 'garage'\nserver_script 'server.lua'\nclient_script 'client.lua'\n",
        )
        .unwrap();
        std::fs::write(
            garage.join("server.lua"),
            "car = CreateVehicle(42, 2.0, 0.0, 0.0, 0.0)\n\
             AddEventHandler('playerEnteredVehicle', function(player, id, seat)\n\
               local occupants = GetVehicleOccupants(id)\n\
               print(('in: %d sits in %d seat %d (occupant %s, vehicle %s)'):format(player, id, seat,\n\
                 tostring(occupants[seat]), tostring(GetVehiclePlayerIsIn(player))))\n\
             end)\n\
             AddEventHandler('playerLeftVehicle', function(player, id, seat)\n\
               print(('out: %d left %d seat %d'):format(player, id, seat))\n\
             end)\n\
             RegisterCommand('seatme', function(_, args)\n\
               local ok, why = SetPlayerIntoVehicle(tonumber(args[1]), car, 2)\n\
               print(('forced %s %s'):format(tostring(ok), tostring(why)))\n\
               print(('removed %s'):format(tostring(RemovePlayerFromVehicle(tonumber(args[1])))))\n\
             end, true)\n",
        )
        .unwrap();
        std::fs::write(
            garage.join("client.lua"),
            "RegisterCommand('getin', function() EnterVehicle(GetAllVehicles()[1], 0) end, false)\n\
             RegisterCommand('getout', function() LeaveVehicle() end, false)\n\
             AddEventHandler('enteredVehicle', function(id, seat)\n\
               print(('entered %d seat %d, in %s'):format(id, seat, tostring(GetVehiclePlayerIsIn(GetLocalPlayerId()))))\n\
             end)\n\
             AddEventHandler('leftVehicle', function(id) print(('left %d'):format(id)) end)\n\
             AddEventHandler('seatRefused', function(id, seat, why) print('refused: ' .. why) end)\n",
        )
        .unwrap();
        h.app.console_line("refresh");
        h.app.console_line("start garage");
        let log = h.server_log.clone();
        let logged = |needle: String| {
            let log = log.clone();
            move || {
                log.borrow()
                    .iter()
                    .any(|l| l.contains(&needle))
                    .then_some(())
            }
        };

        let (alice, lines) = h.join("Alice").await;
        alice.set_coords(3.0, 0.0, 0.0);
        until("the car to reach Alice", || alice.entity(1).map(|_| ())).await;
        let id = alice.id();
        alice.execute_command("getin");
        until("Alice's script to hear it", || {
            lines.contains("entered 1 seat 0, in 1")
        })
        .await;
        until(
            "the server event",
            logged(format!(
                "in: {id} sits in 1 seat 0 (occupant {id}, vehicle 1)"
            )),
        )
        .await;
        assert_eq!(alice.seat(), Some((1, 0)));
        until("the wheel to give Alice the car", || {
            alice.owns(1).then_some(())
        })
        .await;

        alice.execute_command("getout");
        until("the client event", || lines.contains("left 1")).await;
        until("the server's", logged(format!("out: {id} left 1 seat 0"))).await;

        h.app.console_line(&format!("seatme {id}"));
        until("the forced seat", logged("forced true nil".to_string())).await;
        until("removed", logged("removed true".to_string())).await;

        // Too far now: refused, and the script hears why.
        alice.set_coords(50.0, 0.0, 0.0);
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        alice.execute_command("getin");
        until("the refusal", || lines.contains("refused: too far")).await;
        h.shutdown().await;
    });
}

#[test]
fn a_server_password_lets_in_who_sends_it_and_drops_who_does_not() {
    run(async {
        let h =
            Harness::boot_with("set password secret\nset password_seconds 1\nensure password\n")
                .await;

        let (alice, _) = h.join("Alice").await;
        alice.execute_command("login secret");
        let (bob, _) = h.join("Bob").await;
        bob.execute_command("login guess");
        let (carol, _) = h.join("Carol").await;

        until("the wrong password and the silent player dropped", || {
            (!bob.is_connected() && !carol.is_connected()).then_some(())
        })
        .await;
        pause(500).await;
        assert!(alice.is_connected());
        {
            let log = h.server_log.borrow();
            assert!(log
                .iter()
                .any(|l| l.contains("Alice") && l.contains("logged in")));
            assert!(log.iter().any(|l| l.contains("wrong password from Bob")));
            assert!(log
                .iter()
                .any(|l| l.contains("Carol") && l.contains("no password in time")));
        }
        h.shutdown().await;
    });
}

#[test]
fn every_client_gets_the_servers_world_clock_weather_and_profile() {
    run(async {
        let h = Harness::boot_with(
            "set world_time 21:30\nset world_frozen 1\nset world_weather rain\n\
             set world_profile peds=10,traffic=20\nensure world\n",
        )
        .await;

        let (alice, lines) = h.join("Alice").await;
        until("the world state at Alice", || {
            alice.execute_command("world");
            lines.contains("world: 21:30:00, 2000 ms a game minute (frozen), weather \"rain\", profile \"peds=10,traffic=20\"")
        })
        .await;
        h.app.console_line("worldtime 06:15");
        until("the new time at Alice", || {
            alice.execute_command("world");
            lines.contains("world: 06:15:00")
        })
        .await;
        h.shutdown().await;
    });
}
