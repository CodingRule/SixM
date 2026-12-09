//! The runtime adapter, end to end, against a stand-in program
//! (`tests/support/stand_in_runtime.rs`). No real runtime and no game are involved.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sixm_launcher_core::runtime::larp::{GIMZZY_MARK, PROGRAM, TITLE_EXE};
use sixm_launcher_core::{Effect, Event, Launcher, Level};

/// The stand-in, built by cargo for these tests.
fn stand_in() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_sixm-stand-in-runtime"))
}

struct World {
    dir: PathBuf,
    root: PathBuf,
    game: PathBuf,
    launcher: Launcher,
    lines: Arc<Mutex<Vec<(Level, String)>>>,
}

impl World {
    fn new(tag: &str) -> World {
        let dir = std::env::temp_dir().join(format!("sixm-runtime-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (root, game) = (dir.join("Larp package"), dir.join("my game"));
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::create_dir_all(&game).unwrap();
        std::fs::copy(stand_in(), root.join("bin").join(PROGRAM)).unwrap();
        std::fs::write(root.join("BUILD.txt"), "v1.3.0\n").unwrap();
        // An empty file of the test's own with the name the runtime looks for.
        std::fs::write(game.join(TITLE_EXE), b"").unwrap();
        // No master list: these tests never touch the network.
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(dir.join("config/settings.json"), r#"{"masters":[]}"#).unwrap();

        let lines = Arc::new(Mutex::new(Vec::new()));
        let seen = lines.clone();
        let launcher = Launcher::new(
            dir.join("config/settings.json"),
            Arc::new(move |event: Event| {
                if let Event::Log { level, text } = event {
                    seen.lock().unwrap().push((level, text));
                }
            }),
        );
        World {
            dir,
            root,
            game,
            launcher,
            lines,
        }
    }

    fn level_of(&self, needle: &str) -> Option<Level> {
        let lines = self.lines.lock().unwrap();
        lines
            .iter()
            .rev()
            .find(|(_, text)| text.contains(needle))
            .map(|(level, _)| *level)
    }

    fn has(&self, needle: &str) -> bool {
        self.level_of(needle).is_some()
    }

    fn all(&self) -> String {
        let lines = self.lines.lock().unwrap();
        lines
            .iter()
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    async fn until(&self, what: &str, check: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !check() {
            assert!(
                Instant::now() < deadline,
                "never happened: {what}\n{}",
                self.all()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn set_up(&self) {
        assert_eq!(
            self.launcher.exec("runtime use larp").await,
            Effect::Settings
        );
        self.launcher
            .exec(&format!("runtime path {}", self.root.display()))
            .await;
        self.launcher
            .exec(&format!("runtime game {}", self.game.display()))
            .await;
    }

    fn logs(&self) -> Vec<PathBuf> {
        let mut logs: Vec<_> = std::fs::read_dir(self.dir.join("config/logs"))
            .map(|entries| entries.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        logs.sort();
        logs
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.launcher.stop_runtime();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn run<F: std::future::Future<Output = ()>>(body: F) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(body);
}

fn orders(root: &Path, text: &str) {
    std::fs::write(root.join("stand-in.txt"), text).unwrap();
}

#[test]
fn no_runtime_is_used_until_one_is_chosen() {
    run(async {
        let world = World::new("none");
        world.launcher.exec("runtime").await;
        assert!(world.has("No runtime is chosen; SixM works without one."));
        world.launcher.exec("runtime start").await;
        assert_eq!(
            world.level_of("No runtime is chosen. Choose one"),
            Some(Level::Warn)
        );
        world.launcher.exec("runtime use steam").await;
        assert!(world.has("steam is not a runtime this launcher knows. Known: larp, gimzzy"));
        world.launcher.exec("runtime profile series-x").await;
        assert!(world.has("Choose a runtime first"));
        world.launcher.exec("runtime help").await;
        assert!(world.has("runtime use larp|gimzzy|none"));
        assert!(!world.launcher.runtime_running());
    });
}

#[test]
fn a_runtime_is_found_checked_started_and_logged() {
    run(async {
        let world = World::new("start");
        world.set_up().await;
        orders(&world.root, "exit=3\n");
        world.launcher.exec("runtime profile series-s").await;
        world.launcher.exec("runtime mods off").await;
        // What was chosen is in the settings file, for the next run.
        let saved = world.launcher.settings().runtime;
        assert_eq!(
            (saved.kind.as_str(), saved.profile.as_str(), saved.no_mods),
            ("larp", "series-s", true)
        );

        world.launcher.exec("runtime").await;
        assert!(world.has("(version v1.3.0)"), "{}", world.all());
        assert_eq!(
            world.level_of("Ready. Start it with: runtime start"),
            Some(Level::Info)
        );

        world.launcher.exec("runtime start").await;
        assert!(world.has("Started LARP:"), "{}", world.all());
        world
            .until("the runtime ends", || world.has("[LARP] ended with code 3"))
            .await;
        assert_eq!(
            world.level_of("[LARP] ended with code 3"),
            Some(Level::Warn)
        );
        let exe = world.game.join(TITLE_EXE).display().to_string();
        assert!(
            world.has(&format!(
                "[LARP] stand-in: started with: run {exe} --console series-s --execute"
            )),
            "{}",
            world.all()
        );
        assert!(world.has(&format!(
            "[LARP] stand-in: game folder {}",
            world.game.display()
        )));
        assert!(world.has("[LARP] stand-in: mods off"));
        assert!(world.has("[LARP] stand-in: a line on the error stream"));
        world
            .until("the launcher forgets it", || {
                !world.launcher.runtime_running()
            })
            .await;

        // The window is given the same facts.
        let summary = world.launcher.runtime_summary();
        assert_eq!(
            (
                summary.name.as_str(),
                summary.found,
                summary.ready,
                summary.running
            ),
            ("LARP", true, true, false)
        );
        assert_eq!(summary.version, "v1.3.0");
        assert_eq!(
            summary.known.iter().map(|k| k.id).collect::<Vec<_>>(),
            ["larp", "gimzzy"]
        );
        let mut changed = summary.settings.clone();
        changed.game_dir = world.dir.join("nowhere").display().to_string();
        let summary = world.launcher.save_runtime(changed);
        assert!(!summary.ready && summary.blocks.len() == 1, "{summary:?}");
        assert_eq!(
            world.launcher.settings().runtime.game_dir,
            summary.settings.game_dir
        );

        // Everything it printed is in a log file of the launcher's own, with how it was started.
        let logs = world.logs();
        assert_eq!(logs.len(), 1, "{logs:?}");
        let log = std::fs::read_to_string(&logs[0]).unwrap();
        assert!(log.starts_with("# started by the SixM launcher:"), "{log}");
        assert!(log.contains("# LARP_NO_MODS=1"));
        assert!(log.contains("stand-in: a line on the error stream"));
        // The runtime's own folders were made; nothing was written to the game folder.
        assert!(world.root.join("cache").is_dir() && world.root.join("data").is_dir());
        let in_game: Vec<_> = std::fs::read_dir(&world.game).unwrap().flatten().collect();
        assert_eq!(in_game.len(), 1);
    });
}

#[test]
fn a_running_runtime_is_not_started_twice_and_can_be_stopped() {
    run(async {
        let world = World::new("stop");
        world.set_up().await;
        orders(&world.root, "hold\n");
        world.launcher.exec("runtime start").await;
        world
            .until("it prints", || world.has("[LARP] stand-in: mods on"))
            .await;
        assert!(world.launcher.runtime_running());
        world.launcher.exec("runtime start").await;
        assert!(world.has("LARP is already running."));
        world.launcher.exec("runtime").await;
        assert!(world.has("It is running."));
        world.launcher.exec("runtime stop").await;
        assert!(world.has("The runtime was stopped."));
        world.until("it ends", || world.has("[LARP] ended")).await;
        assert!(!world.launcher.runtime_running());
        world.launcher.exec("runtime stop").await;
        assert!(world.has("No runtime is running."));

        // Quitting the launcher takes a runtime it started with it.
        world.launcher.exec("runtime start").await;
        world
            .until("it runs again", || world.launcher.runtime_running())
            .await;
        assert_eq!(world.launcher.exec("quit").await, Effect::Quit);
        assert!(!world.launcher.runtime_running());
    });
}

#[test]
fn what_is_wrong_is_said_and_nothing_is_started() {
    run(async {
        let world = World::new("wrong");
        world.set_up().await;

        std::fs::remove_file(world.game.join(TITLE_EXE)).unwrap();
        world.launcher.exec("runtime start").await;
        assert_eq!(
            world.level_of(&format!("does not hold {TITLE_EXE}")),
            Some(Level::Warn)
        );
        assert!(world.has("Not ready."));
        assert!(world.logs().is_empty());
        std::fs::write(world.game.join(TITLE_EXE), b"").unwrap();

        // A release from a line nobody read, and the other build's mark: warnings.
        std::fs::write(world.root.join("BUILD.txt"), "v9.0.0").unwrap();
        std::fs::write(world.root.join(GIMZZY_MARK), b"").unwrap();
        world.launcher.exec("runtime").await;
        assert!(
            world.has("warning: this is release v9.0.0"),
            "{}",
            world.all()
        );
        assert!(world.has("runtime use gimzzy"));
        world.launcher.exec("runtime use gimzzy").await;
        std::fs::write(world.root.join("BUILD.txt"), "4.0.0").unwrap();
        world.launcher.exec("runtime").await;
        assert!(world.has("GIMZZY larp: found at"), "{}", world.all());
        assert!(world.has("has no mod loader"));

        world
            .launcher
            .exec(&format!(
                "runtime path {}",
                world.dir.join("nowhere").display()
            ))
            .await;
        world.launcher.exec("runtime start").await;
        assert!(
            world.has(&format!("there is no {PROGRAM} at")),
            "{}",
            world.all()
        );
        assert!(!world.launcher.runtime_running());

        // Development mode still joins the server when the runtime cannot start.
        world.launcher.exec("dev 127.0.0.1:9").await;
        assert!(world.has("Joining 127.0.0.1:9 without a runtime."));
        assert!(world.has("Development mode: the launcher's own client joins 127.0.0.1:9"));
        world.launcher.exec("disconnect").await;
    });
}
