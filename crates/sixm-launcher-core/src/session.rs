//! One connection to a game server.
//!
//! The SixM client is single-threaded and lives on a thread of its own here.
//! The rest of the launcher talks to it with messages and hears back through
//! [`Event`]s, so nothing in the window ever waits for the network.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use sixm_client::{Client, ClientListener, ClientOptions};
use sixm_master::split_address;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// How often the session looks for changes to report (ping, players in range).
const REPORT_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Warn,
    Error,
    /// Output of the server's scripts.
    Script,
    /// A line the player typed, echoed back.
    Input,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Idle,
    Connecting,
    Connected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPlayer {
    pub id: u16,
    pub name: String,
    /// In streaming range: the server is sending this player's state.
    pub streamed: bool,
    pub you: bool,
}

/// Everything the window shows about the connection.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionState {
    pub status: Status,
    /// The server being joined or joined, as `host:port`.
    pub address: String,
    pub secure: bool,
    pub server_name: String,
    pub player_id: u16,
    pub player_name: String,
    /// Milliseconds, or -1 before the first measurement.
    pub ping: i32,
    pub players: Vec<SessionPlayer>,
    /// A game is attached, so scripts can call natives. Always false today:
    /// the launcher's own client has no game behind it.
    pub game_attached: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Log { level: Level, text: String },
    State { state: SessionState },
}

/// Where a session's events go. Called from the session's thread.
pub type Sink = Arc<dyn Fn(Event) + Send + Sync>;

enum Request {
    Connect {
        address: String,
        secure: bool,
        name: String,
    },
    Disconnect,
    Line(String),
    Shutdown,
}

/// Handle to the session thread. Dropping it disconnects and ends the thread.
pub struct Session {
    requests: mpsc::UnboundedSender<Request>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Session {
    /// `key_file` holds the player key, created on the first join; `None`
    /// joins without one.
    pub fn spawn(sink: Sink, key_file: Option<PathBuf>) -> Session {
        let (requests, inbox) = mpsc::unbounded_channel();
        let thread = std::thread::Builder::new()
            .name("sixm-session".to_string())
            .spawn(move || run(inbox, sink, key_file))
            .expect("the session thread starts");
        Session {
            requests,
            thread: Some(thread),
        }
    }

    /// Join a server, leaving the current one first.
    pub fn connect(&self, address: &str, secure: bool, name: &str) {
        let _ = self.requests.send(Request::Connect {
            address: address.to_string(),
            secure,
            name: name.to_string(),
        });
    }

    pub fn disconnect(&self) {
        let _ = self.requests.send(Request::Disconnect);
    }

    /// Run a command line on the server's resources, as if typed in the game.
    pub fn line(&self, line: &str) {
        let _ = self.requests.send(Request::Line(line.to_string()));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// What the session thread shares between its tasks.
struct Shared {
    sink: Sink,
    client: RefCell<Option<Client>>,
    /// The connection attempt in progress.
    attempt: RefCell<Option<JoinHandle<()>>>,
    /// The last state reported, so only changes are sent.
    reported: RefCell<SessionState>,
    /// What is being joined or is joined.
    target: RefCell<(String, bool)>,
    /// Where the player key is kept; `None`: join without one.
    key_file: Option<PathBuf>,
}

impl Shared {
    fn log(&self, level: Level, text: impl Into<String>) {
        (self.sink)(Event::Log {
            level,
            text: text.into(),
        });
    }

    fn snapshot(&self) -> SessionState {
        let (address, secure) = self.target.borrow().clone();
        let client = self.client.borrow().clone();
        match client.filter(Client::is_connected) {
            Some(client) => {
                let mut players: Vec<SessionPlayer> = client
                    .players()
                    .into_iter()
                    .map(|p| SessionPlayer {
                        id: p.id,
                        name: p.name,
                        streamed: p.state.is_some(),
                        you: false,
                    })
                    .collect();
                players.push(SessionPlayer {
                    id: client.id(),
                    name: client.name(),
                    streamed: true,
                    you: true,
                });
                players.sort_by_key(|p| p.id);
                SessionState {
                    status: Status::Connected,
                    address,
                    secure,
                    server_name: client.server_name(),
                    player_id: client.id(),
                    player_name: client.name(),
                    ping: client.ping(),
                    players,
                    game_attached: client.has_game(),
                }
            }
            None if self.attempt.borrow().is_some() => SessionState {
                status: Status::Connecting,
                address,
                secure,
                ping: -1,
                ..SessionState::default()
            },
            None => SessionState {
                ping: -1,
                ..SessionState::default()
            },
        }
    }

    /// Send the state if it differs from the last one sent.
    fn report(&self) {
        let state = self.snapshot();
        if *self.reported.borrow() != state {
            *self.reported.borrow_mut() = state.clone();
            (self.sink)(Event::State { state });
        }
    }

    /// Leave the server, or give up joining one.
    fn leave(&self, reason: &str) {
        if let Some(attempt) = self.attempt.borrow_mut().take() {
            attempt.abort();
            self.log(Level::Info, "Stopped connecting.");
        }
        let client = self.client.borrow().clone();
        if let Some(client) = client.filter(Client::is_connected) {
            client.disconnect(reason);
        }
    }
}

/// What the client tells the session.
struct Listener {
    shared: std::rc::Weak<Shared>,
}

impl ClientListener for Listener {
    fn print(&self, line: &str) {
        if let Some(shared) = self.shared.upgrade() {
            let level = if line.contains("script error in") {
                Level::Error
            } else {
                Level::Script
            };
            shared.log(level, line);
        }
    }

    fn player_joined(&self, id: u16, name: &str) {
        if let Some(shared) = self.shared.upgrade() {
            shared.log(Level::Info, format!("{name} (#{id}) joined"));
            shared.report();
        }
    }

    fn player_left(&self, id: u16, name: &str, reason: &str) {
        if let Some(shared) = self.shared.upgrade() {
            let text = if reason.is_empty() {
                format!("{name} (#{id}) left")
            } else {
                format!("{name} (#{id}) left: {reason}")
            };
            shared.log(Level::Info, text);
            shared.report();
        }
    }

    fn disconnected(&self, reason: &str) {
        if let Some(shared) = self.shared.upgrade() {
            // The client is being torn down: let go of it before reporting.
            let _ = shared.client.try_borrow_mut().map(|mut c| c.take());
            shared.log(Level::Warn, format!("Disconnected: {reason}"));
            shared.report();
        }
    }
}

async fn connect(shared: Rc<Shared>, address: String, secure: bool, name: String) {
    let Some((host, port)) = split_address(&address, crate::DEFAULT_GAME_PORT) else {
        shared.log(Level::Error, format!("{address} is not a server address."));
        return;
    };
    // The same key for every server, so each one knows this player again.
    let identity = shared.key_file.as_deref().and_then(|path| {
        sixm_client::key_file::load_or_create(path)
            .map_err(|e| shared.log(Level::Warn, format!("Joining without a player key: {e}")))
            .ok()
    });
    shared.log(Level::Info, format!("Connecting to {address}..."));
    let options = ClientOptions {
        host,
        port,
        name,
        build: format!("sixm-launcher/{}", sixm_client::VERSION),
        secure,
        run_scripts: true,
        allow_natives: false,
        identity,
    };
    let listener = Rc::new(Listener {
        shared: Rc::downgrade(&shared),
    });
    let result = Client::connect(options, listener).await;
    shared.attempt.borrow_mut().take();
    match result {
        Ok(client) => {
            shared.log(
                Level::Info,
                format!(
                    "Joined \"{}\" as {} (#{}), {} other player(s) online.",
                    client.server_name(),
                    client.name(),
                    client.id(),
                    client.players().len()
                ),
            );
            *shared.client.borrow_mut() = Some(client);
        }
        Err(reason) => shared.log(Level::Error, format!("Could not join {address}: {reason}")),
    }
    shared.report();
}

fn run(mut inbox: mpsc::UnboundedReceiver<Request>, sink: Sink, key_file: Option<PathBuf>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            sink(Event::Log {
                level: Level::Error,
                text: format!("The session could not start: {e}"),
            });
            return;
        }
    };
    let local = tokio::task::LocalSet::new();
    local.block_on(&runtime, async move {
        let shared = Rc::new(Shared {
            sink,
            client: RefCell::new(None),
            attempt: RefCell::new(None),
            reported: RefCell::new(SessionState {
                ping: -1,
                ..SessionState::default()
            }),
            target: RefCell::new((String::new(), false)),
            key_file,
        });
        let mut ticker = tokio::time::interval(REPORT_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                request = inbox.recv() => match request {
                    Some(Request::Connect { address, secure, name }) => {
                        shared.leave("Joining another server.");
                        *shared.client.borrow_mut() = None;
                        *shared.target.borrow_mut() = (address.clone(), secure);
                        let attempt = tokio::task::spawn_local(connect(shared.clone(), address, secure, name));
                        *shared.attempt.borrow_mut() = Some(attempt);
                        shared.report();
                    }
                    Some(Request::Disconnect) => {
                        let busy = shared.attempt.borrow().is_some()
                            || shared.client.borrow().as_ref().is_some_and(Client::is_connected);
                        if busy {
                            shared.leave("Quit.");
                        } else {
                            shared.log(Level::Info, "Not connected.");
                        }
                        shared.report();
                    }
                    Some(Request::Line(line)) => {
                        let client = shared.client.borrow().clone();
                        match client.filter(Client::is_connected) {
                            Some(client) => client.execute_command(&line),
                            None => shared.log(
                                Level::Warn,
                                "Not connected, so there is no server to send that to. Type help for the launcher's own commands.",
                            ),
                        }
                    }
                    Some(Request::Shutdown) | None => {
                        shared.leave("Quit.");
                        // Let the close frame leave before the runtime goes away.
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        break;
                    }
                },
                _ = ticker.tick() => shared.report(),
            }
        }
    });
}
