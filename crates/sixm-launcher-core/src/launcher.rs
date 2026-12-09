//! The launcher behind one handle: settings, browser, console and session.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::browser::{self, Details, Listing};
use crate::console::{self, Command, ListEdit};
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

struct Inner {
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    sink: Sink,
    /// The session's latest state, for `status` and `players`.
    state: Mutex<SessionState>,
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
    /// Every log line and state change is passed to `sink`.
    pub fn new(settings_path: PathBuf, sink: Sink) -> Launcher {
        let inner = Arc::new(Inner {
            settings: Mutex::new(Settings::load(&settings_path)),
            settings_path,
            sink,
            state: Mutex::new(SessionState::default()),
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
            session: Arc::new(Session::spawn(session_sink)),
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
            Command::Forward(raw) => self.session.line(&raw),
        }
        Effect::None
    }
}
