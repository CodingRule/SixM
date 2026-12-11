//! The launcher behind one handle: settings, browser, console and session.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::browser::{self, Details, Listing};
use crate::console::{self, Command, ListEdit, RuntimeCommand};
use crate::runtime::{self, process::Running, GameRuntime, Report, RuntimeSettings, Severity};
use crate::session::{Event, Level, Session, SessionState, Sink, Status};
use crate::settings::{canonical_address, Settings};

/// What the window has to do after a console line, beyond printing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    None,
    /// Empty the console.
    Clear,
    /// Close the launcher.
    Quit,
    /// The settings changed (name, favourites, masters): show them again.
    Settings,
    /// Refresh the server list.
    Refresh,
}

/// A runtime the player can choose.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeChoice {
    pub id: &'static str,
    pub name: &'static str,
    pub profiles: &'static [&'static str],
}

/// Everything the window shows about the runtime: what is chosen, what was found, what is wrong.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSummary {
    pub settings: RuntimeSettings,
    pub known: Vec<RuntimeChoice>,
    /// The chosen runtime's name; empty when none is chosen.
    pub name: String,
    pub found: bool,
    pub ready: bool,
    pub running: bool,
    pub root: String,
    pub version: String,
    pub game_dir: String,
    /// What stops it from starting.
    pub blocks: Vec<String>,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
}

struct Inner {
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    sink: Sink,
    /// The session's latest state, for `status` and `players`.
    state: Mutex<SessionState>,
    /// Where the launcher keeps the logs of runtimes it started.
    logs: PathBuf,
    /// The runtime this launcher started, while it runs.
    runtime: Arc<Mutex<Option<Running>>>,
}

impl Inner {
    fn log(&self, level: Level, text: impl Into<String>) {
        (self.sink)(Event::Log {
            level,
            text: text.into(),
        });
    }

    /// Change the settings and write them to disk.
    fn update<T>(&self, change: impl FnOnce(&mut Settings) -> T) -> T {
        let mut settings = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        let result = change(&mut settings);
        settings.tidy();
        if let Err(e) = settings.save(&self.settings_path) {
            self.log(Level::Warn, format!("Could not save the settings: {e}"));
        }
        result
    }

    fn settings(&self) -> Settings {
        self.settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// The launcher. Cheap to clone; clones share everything.
#[derive(Clone)]
pub struct Launcher {
    inner: Arc<Inner>,
    session: Arc<Session>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Launcher {
    /// Load the settings from `settings_path` and start the session thread.
    /// Every log line and state change is passed to `sink`. The player key
    /// is kept beside the settings, in `player.key`.
    pub fn new(settings_path: PathBuf, sink: Sink) -> Launcher {
        // Beside the settings: the player key, the same for every server.
        let key_file = settings_path.with_file_name("player.key");
        let inner = Arc::new(Inner {
            settings: Mutex::new(Settings::load(&settings_path)),
            logs: settings_path
                .parent()
                .map_or_else(|| PathBuf::from("logs"), |folder| folder.join("logs")),
            settings_path,
            sink,
            state: Mutex::new(SessionState::default()),
            runtime: Arc::new(Mutex::new(None)),
        });
        // Between the session and the window: note each new state, and add a
        // server to the history the moment it is joined.
        let watcher = inner.clone();
        let session_sink: Sink = Arc::new(move |event: Event| {
            if let Event::State { state } = &event {
                let joined = {
                    let mut last = watcher.state.lock().unwrap_or_else(|e| e.into_inner());
                    let joined =
                        state.status == Status::Connected && last.status != Status::Connected;
                    *last = state.clone();
                    joined
                };
                if joined {
                    watcher.update(|s| {
                        s.remember(&state.address, state.secure, &state.server_name, now())
                    });
                }
            }
            (watcher.sink)(event);
        });
        Launcher {
            inner,
            session: Arc::new(Session::spawn(session_sink, Some(key_file))),
        }
    }

    pub fn settings(&self) -> Settings {
        self.inner.settings()
    }

    pub fn state(&self) -> SessionState {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Replace the name and the master lists (the Settings page).
    pub fn save_settings(&self, player_name: &str, masters: Vec<String>) -> Settings {
        self.inner.update(|s| {
            s.player_name = player_name.to_string();
            s.masters = masters;
        });
        self.settings()
    }

    /// Returns whether the server is a favourite now.
    pub fn set_favorite(&self, address: &str, favorite: bool) -> Result<bool, String> {
        self.inner
            .update(|s| s.set_favorite(address, favorite))
            .ok_or_else(|| format!("{address} is not a server address"))
    }

    pub fn forget_history(&self) {
        self.inner.update(|s| s.history.clear());
    }

    pub fn connect(&self, address: &str, secure: bool) -> Result<(), String> {
        let address = canonical_address(address)
            .ok_or_else(|| format!("{address} is not a server address"))?;
        self.session
            .connect(&address, secure, &self.settings().player_name);
        Ok(())
    }

    pub fn disconnect(&self) {
        self.session.disconnect();
    }

    /// The runtime the player chose and what looking for it found. `None` when none is chosen.
    pub fn runtime_report(&self) -> Option<(&'static dyn GameRuntime, Report)> {
        let settings = self.settings().runtime;
        let chosen = runtime::find(&settings.kind)?;
        Some((chosen, chosen.inspect(&settings)))
    }

    /// The runtime as the window shows it.
    pub fn runtime_summary(&self) -> RuntimeSummary {
        let mut summary = RuntimeSummary {
            settings: self.settings().runtime,
            known: runtime::known()
                .iter()
                .map(|r| RuntimeChoice {
                    id: r.id(),
                    name: r.name(),
                    profiles: r.profiles(),
                })
                .collect(),
            name: String::new(),
            found: false,
            ready: false,
            running: self.runtime_running(),
            root: String::new(),
            version: String::new(),
            game_dir: String::new(),
            blocks: Vec::new(),
            warnings: Vec::new(),
            notes: Vec::new(),
        };
        if let Some((chosen, report)) = self.runtime_report() {
            summary.name = chosen.name().to_string();
            summary.ready = report.ready();
            if let Some(install) = &report.install {
                summary.found = true;
                summary.root = install.root.display().to_string();
                summary.version = install.version.clone().unwrap_or_default();
                summary.game_dir = install
                    .game_dir
                    .as_ref()
                    .map(|dir| dir.display().to_string())
                    .unwrap_or_default();
            }
            for problem in report.problems {
                match problem.severity {
                    Severity::Blocks => summary.blocks.push(problem.text),
                    Severity::Warns => summary.warnings.push(problem.text),
                }
            }
            summary.notes = report.notes;
        }
        summary
    }

    /// Replace what the player chose about the runtime (the Runtime page).
    pub fn save_runtime(&self, settings: RuntimeSettings) -> RuntimeSummary {
        self.inner.update(|s| s.runtime = settings);
        self.runtime_summary()
    }

    /// Whether a runtime this launcher started is still running.
    pub fn runtime_running(&self) -> bool {
        let slot = self.inner.runtime.lock().unwrap_or_else(|e| e.into_inner());
        slot.as_ref().is_some_and(Running::is_running)
    }

    /// Start the chosen runtime. `Ok` says what happened; `Err` says why it was not started.
    pub fn start_runtime(&self) -> Result<String, String> {
        let Some((chosen, report)) = self.runtime_report() else {
            return Err("No runtime is chosen. Choose one with: runtime use larp".to_string());
        };
        let mut slot = self.inner.runtime.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(running) = slot.as_ref().filter(|running| running.is_running()) {
            return Ok(format!("{} is already running.", running.label));
        }
        if !report.ready() {
            return Err(report.describe());
        }
        let install = report
            .install
            .as_ref()
            .expect("a ready report has an install");
        let plan = chosen.plan(install, &self.settings().runtime)?;
        // When it ends, forget it, so the next start is a fresh one.
        let holder = Arc::downgrade(&self.inner.runtime);
        let running = runtime::process::start(
            &plan,
            chosen.name(),
            &self.inner.logs,
            now(),
            self.inner.sink.clone(),
            move |_code| {
                if let Some(holder) = holder.upgrade() {
                    let mut slot = holder.lock().unwrap_or_else(|e| e.into_inner());
                    if slot.as_ref().is_some_and(|running| !running.is_running()) {
                        *slot = None;
                    }
                }
            },
        )?;
        let text = format!(
            "Started {}: {}\nIts output is kept in {}",
            chosen.name(),
            plan.command_line(),
            running.log.display()
        );
        *slot = Some(running);
        Ok(text)
    }

    /// Stop the runtime this launcher started. Returns whether one was running.
    pub fn stop_runtime(&self) -> bool {
        let running = self
            .inner
            .runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        match running {
            Some(running) => {
                let was = running.is_running();
                running.stop();
                was
            }
            None => false,
        }
    }

    pub async fn refresh(&self) -> Listing {
        browser::refresh(&self.settings()).await
    }

    pub async fn details(&self, address: &str, secure: bool) -> Result<Details, String> {
        browser::details(address, secure, &self.settings()).await
    }

    pub async fn pings(&self, servers: &[(String, bool)]) -> Vec<Option<u32>> {
        browser::pings(servers).await
    }

    /// Run one console line. What it prints goes to the sink.
    pub async fn exec(&self, line: &str) -> Effect {
        let inner = &self.inner;
        let command = console::parse(line);
        if command != Command::Empty {
            inner.log(Level::Input, line.trim());
        }
        match command {
            Command::Empty => {}
            Command::Usage(usage) => inner.log(Level::Warn, usage),
            Command::Help => inner.log(Level::Info, console::HELP),
            Command::Clear => return Effect::Clear,
            Command::Quit => {
                self.session.disconnect();
                self.stop_runtime();
                return Effect::Quit;
            }
            Command::Connect { address, secure } => {
                self.session
                    .connect(&address, secure, &self.settings().player_name);
            }
            Command::Disconnect => self.session.disconnect(),
            Command::Status => {
                let state = self.state();
                let text = match state.status {
                    Status::Idle => "Not connected.".to_string(),
                    Status::Connecting => format!("Connecting to {}...", state.address),
                    Status::Connected => format!(
                        "Connected to \"{}\" ({}) as {} (#{}), ping {} ms, {} player(s). {}",
                        state.server_name,
                        state.address,
                        state.player_name,
                        state.player_id,
                        state.ping,
                        state.players.len(),
                        if state.game_attached {
                            "A game is attached."
                        } else {
                            "No game is attached, so scripts cannot call natives."
                        }
                    ),
                };
                inner.log(Level::Info, text);
            }
            Command::Players => {
                let state = self.state();
                if state.status != Status::Connected {
                    inner.log(Level::Info, "Not connected.");
                } else {
                    let mut text = format!("{} player(s):", state.players.len());
                    for p in &state.players {
                        text.push_str(&format!(
                            "\n  #{} {}{}",
                            p.id,
                            p.name,
                            if p.you {
                                " (you)"
                            } else if p.streamed {
                                ""
                            } else {
                                " (out of range)"
                            }
                        ));
                    }
                    inner.log(Level::Info, text);
                }
            }
            Command::Name(None) => inner.log(
                Level::Info,
                format!("Your name is {}.", self.settings().player_name),
            ),
            Command::Name(Some(name)) => {
                let name = inner.update(|s| {
                    s.player_name = name;
                    s.tidy();
                    s.player_name.clone()
                });
                inner.log(
                    Level::Info,
                    format!("Your name is now {name}. It is used the next time you join a server."),
                );
                return Effect::Settings;
            }
            Command::Servers => {
                let listing = self.refresh().await;
                for error in &listing.errors {
                    inner.log(Level::Warn, error.clone());
                }
                if listing.masters == 0 && listing.servers.is_empty() {
                    inner.log(
                        Level::Info,
                        "No master list is set. Add one with: master add <address>",
                    );
                } else {
                    let mut text = format!("{} server(s):", listing.servers.len());
                    for s in listing.servers.iter().take(50) {
                        text.push_str(&if s.online {
                            format!(
                                "\n  {:<24} {:>3}/{:<3} {}",
                                s.address, s.clients, s.max_clients, s.name
                            )
                        } else {
                            format!("\n  {:<24} offline {}", s.address, s.name)
                        });
                    }
                    if listing.servers.len() > 50 {
                        text.push_str("\n  ...");
                    }
                    inner.log(Level::Info, text);
                }
                return Effect::Refresh;
            }
            Command::Favorite(ListEdit::List) => {
                let favorites = self.settings().favorites;
                inner.log(
                    Level::Info,
                    if favorites.is_empty() {
                        "No favourites yet. Add one with: favourite add <address>".to_string()
                    } else {
                        format!("Favourites:\n  {}", favorites.join("\n  "))
                    },
                );
            }
            Command::Favorite(edit) => {
                let (address, add) = match &edit {
                    ListEdit::Add(a) => (a, true),
                    ListEdit::Remove(a) => (a, false),
                    ListEdit::List => unreachable!("handled above"),
                };
                match self.set_favorite(address, add) {
                    Ok(true) => inner.log(Level::Info, format!("Added {address} to favourites.")),
                    Ok(false) => {
                        inner.log(Level::Info, format!("Removed {address} from favourites."))
                    }
                    Err(e) => inner.log(Level::Warn, e),
                }
                return Effect::Settings;
            }
            Command::Master(ListEdit::List) => {
                let masters = self.settings().masters;
                inner.log(
                    Level::Info,
                    if masters.is_empty() {
                        "No master list is set. Add one with: master add <address>".to_string()
                    } else {
                        format!("Master lists:\n  {}", masters.join("\n  "))
                    },
                );
            }
            Command::Master(edit) => {
                let (address, add) = match &edit {
                    ListEdit::Add(a) => (a, true),
                    ListEdit::Remove(a) => (a, false),
                    ListEdit::List => unreachable!("handled above"),
                };
                match sixm_master::client::normalize_url(address) {
                    Ok(url) => {
                        inner.update(|s| {
                            s.masters.retain(|m| *m != url);
                            if add {
                                s.masters.push(url.clone());
                            }
                        });
                        inner.log(
                            Level::Info,
                            if add {
                                format!("Added master list {url}.")
                            } else {
                                format!("Removed master list {url}.")
                            },
                        );
                        return Effect::Refresh;
                    }
                    Err(e) => inner.log(Level::Warn, e),
                }
            }
            Command::Runtime(RuntimeCommand::Help) => inner.log(Level::Info, console::RUNTIME_HELP),
            Command::Runtime(RuntimeCommand::Status) => match self.runtime_report() {
                None => inner.log(
                    Level::Info,
                    format!(
                        "No runtime is chosen; SixM works without one. Known: {}. Choose one with: runtime use <name>",
                        runtime::known()
                            .iter()
                            .map(|r| r.id())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ),
                Some((_, report)) => {
                    let mut text = report.describe();
                    if self.runtime_running() {
                        text.push_str("\n  It is running.");
                    }
                    inner.log(
                        if report.ready() {
                            Level::Info
                        } else {
                            Level::Warn
                        },
                        text,
                    );
                }
            },
            Command::Runtime(RuntimeCommand::Start) => match self.start_runtime() {
                Ok(text) => inner.log(Level::Info, text),
                Err(why) => inner.log(Level::Warn, why),
            },
            Command::Runtime(RuntimeCommand::Stop) => inner.log(
                Level::Info,
                if self.stop_runtime() {
                    "The runtime was stopped."
                } else {
                    "No runtime is running."
                },
            ),
            Command::Runtime(change) => {
                let said = inner.update(|s| {
                    let r = &mut s.runtime;
                    match change {
                        RuntimeCommand::Use(id) if id.is_empty() => {
                            r.kind.clear();
                            Ok("No runtime is used now.".to_string())
                        }
                        RuntimeCommand::Use(id) => match runtime::find(&id) {
                            Some(chosen) => {
                                r.kind = id;
                                Ok(format!(
                                    "{} is chosen. It is a separate program that SixM does not contain. See: runtime",
                                    chosen.name()
                                ))
                            }
                            None => Err(format!(
                                "{id} is not a runtime this launcher knows. Known: {}",
                                runtime::known()
                                    .iter()
                                    .map(|r| r.id())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )),
                        },
                        RuntimeCommand::Path(path) => {
                            r.path = path;
                            Ok("The runtime's folder is set. See: runtime".to_string())
                        }
                        RuntimeCommand::Game(path) => {
                            r.game_dir = path;
                            Ok("The game folder is set. SixM only passes it to the runtime. See: runtime".to_string())
                        }
                        RuntimeCommand::Profile(profile) => {
                            let allowed = runtime::find(&r.kind).map_or(&[][..], |c| c.profiles());
                            if profile.is_empty() || allowed.contains(&profile.as_str()) {
                                r.profile = profile;
                                Ok("The profile is set.".to_string())
                            } else if allowed.is_empty() {
                                Err("Choose a runtime first: runtime use <name>".to_string())
                            } else {
                                Err(format!("The profiles are: {}", allowed.join(", ")))
                            }
                        }
                        RuntimeCommand::Mods(allowed) => {
                            r.no_mods = !allowed;
                            Ok(if allowed {
                                "The runtime may load the mods in its own folders.".to_string()
                            } else {
                                "The runtime is asked not to load mods.".to_string()
                            })
                        }
                        RuntimeCommand::Status
                        | RuntimeCommand::Help
                        | RuntimeCommand::Start
                        | RuntimeCommand::Stop => unreachable!("handled above"),
                    }
                });
                match said {
                    Ok(text) => inner.log(Level::Info, text),
                    Err(why) => inner.log(Level::Warn, why),
                }
                return Effect::Settings;
            }
            Command::Dev(address) => {
                match self.start_runtime() {
                    Ok(text) => inner.log(Level::Info, text),
                    Err(why) => inner.log(
                        Level::Warn,
                        format!("{why}\nJoining {address} without a runtime."),
                    ),
                }
                inner.log(
                    Level::Info,
                    format!(
                        "Development mode: the launcher's own client joins {address}. It runs beside the game, not inside it: the server's client scripts run here and cannot call natives."
                    ),
                );
                self.session
                    .connect(&address, false, &self.settings().player_name);
            }
            Command::Forward(raw) => self.session.line(&raw),
        }
        Effect::None
    }
}
