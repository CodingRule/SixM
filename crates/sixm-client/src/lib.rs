//! SixM client core. It is headless: it speaks the protocol, tracks the other
//! players, and runs the client side of the server's resources. A game
//! integration feeds it the local player's state, reads remote players from
//! it, and gives it a [`GameBridge`] so scripts can call game natives; without
//! one, the state is set by scripts or by the caller.
//!
//! Everything here is single-threaded and must run inside a tokio `LocalSet`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use serde_json::Value as Json;
use sixm_lua::mlua::{self, Lua, Value, Variadic};
use sixm_lua::{lua_to_json, Host, LuaRuntime, Side};
use sixm_protocol::command::split_command;
use sixm_protocol::udp::{self, FromServer, Reassembler};
use sixm_protocol::{
    decode_snapshot, encode_entity_state, encode_state, newer, sanitize_name, snapshot_ticks,
    Baseline, ClientResource, History, Msg, COMMAND_EVENT,
};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::smooth::{Timeline, Track};

pub mod game;
mod smooth;

pub use game::GameBridge;
pub use sixm_protocol::{flags, EntityState, SharedEntity, DEFAULT_PORT, PROTOCOL_VERSION};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const PING_INTERVAL: Duration = Duration::from_secs(2);
const MAX_COMMAND_LENGTH: usize = 512;
/// A bind is sent again this often until the server answers...
const BIND_RETRY: Duration = Duration::from_millis(250);
/// ...for at most this long; then the client stays on the WebSocket.
const BIND_TIMEOUT: Duration = Duration::from_secs(3);
/// While bound, the client binds again this often: it keeps the NAT mapping
/// open and follows an address change.
const REBIND_EVERY: Duration = Duration::from_secs(5);
/// Over UDP a lost state is not sent again by anyone, so a state that changed
/// goes out every tick for this long after the change...
const UDP_REPEAT_FOR: Duration = Duration::from_millis(500);
/// ...and an unchanged one this often, like owned entities.
const UDP_RESEND_EVERY: Duration = Duration::from_secs(1);

#[derive(Clone, Debug)]
pub struct ClientOptions {
    pub host: String,
    pub port: u16,
    pub name: String,
    pub build: String,
    /// Connect with TLS (`wss://`), for servers behind a TLS reverse proxy.
    pub secure: bool,
    /// Run the server's client-side Lua.
    pub run_scripts: bool,
    /// Let the server's scripts call game natives (`InvokeNative`). Off by
    /// default: a script names a native by id and writes its signature itself,
    /// and a wrong one can crash the game.
    pub allow_natives: bool,
    /// Try the server's UDP side channel after joining (docs/transport.md).
    /// Without an answer the client stays on the WebSocket.
    pub udp: bool,
}

impl Default for ClientOptions {
    fn default() -> Self {
        ClientOptions {
            host: "127.0.0.1".to_string(),
            port: DEFAULT_PORT,
            name: "Player".to_string(),
            build: format!("sixm-client/{VERSION}"),
            secure: false,
            run_scripts: true,
            allow_natives: false,
            udp: true,
        }
    }
}

/// What the embedder is told. Every method has a default no-op.
pub trait ClientListener {
    /// Script output and script errors, already prefixed with the resource name.
    fn print(&self, _line: &str) {}
    fn player_joined(&self, _id: u16, _name: &str) {}
    fn player_left(&self, _id: u16, _name: &str, _reason: &str) {}
    /// Called once per client tick, before the local state is sent.
    fn tick(&self, _client: &Client) {}
    /// The connection ended, for whatever reason.
    fn disconnected(&self, _reason: &str) {}
    /// One frame of another player's voice, as that player's client encoded
    /// it. The server sends it only while the speaker is within voice range.
    /// `seq` counts the speaker's frames and wraps; a gap is a lost frame.
    fn voice(&self, _from: u16, _seq: u16, _audio: &[u8]) {}
    /// The server made this client the owner of shared entity `id`: from now
    /// on it simulates it and reports it with [`Client::set_entity_state`].
    fn entity_owned(&self, _id: u16) {}
    /// This client no longer owns shared entity `id`.
    fn entity_disowned(&self, _id: u16) {}
    /// The server put this player in `seat` of `vehicle`, or out of any
    /// vehicle (`vehicle` 0).
    fn seated(&self, _vehicle: u16, _seat: u8) {}
    /// A request for a seat was refused, with why.
    fn seat_refused(&self, _vehicle: u16, _seat: u8, _reason: &str) {}
}

/// A shared entity this client owns.
struct Owned {
    /// The epoch the server gave with `own`; every report carries it.
    epoch: u16,
    /// Its state as this client simulates it; `None` until the next snapshot
    /// gives the one to start from.
    state: Option<SharedEntity>,
    /// Changed since the last report.
    dirty: bool,
    /// When it last changed.
    changed: Option<Instant>,
    /// When it was last reported.
    sent: Option<Instant>,
}

/// An owned entity that has not changed is still reported this often, so the
/// server knows its owner is there.
const OWNED_REPORT_EVERY: Duration = Duration::from_secs(1);

/// Another player, as this client knows them.
#[derive(Clone, Debug, PartialEq)]
pub struct RemotePlayer {
    pub id: u16,
    pub name: String,
    /// The latest snapshot, as received. `None` while the player is out of
    /// streaming range. To draw the player, use [`Client::smoothed_state`].
    pub state: Option<EntityState>,
}

struct Inner {
    options: ClientOptions,
    listener: Rc<dyn ClientListener>,
    game: Option<Rc<dyn GameBridge>>,
    id: Cell<u16>,
    name: RefCell<String>,
    server_name: RefCell<String>,
    tick_rate: Cell<u32>,
    /// From the welcome: how far voices carry, `None` when the server relays none.
    voice_range: Cell<Option<f32>>,
    voice_seq: Cell<u16>,
    ping: Cell<i32>,
    /// Bytes of snapshot frames received since the connection opened.
    snapshot_bytes: Cell<u64>,
    /// The last snapshots applied: a new one names the one it is written against.
    history: RefCell<History>,
    /// The tick of the newest snapshot applied.
    applied: Cell<Option<u32>>,
    /// The UDP side channel, once the server answered a bind.
    udp: RefCell<Option<Rc<UdpLink>>>,
    /// Shared entities (vehicles) in streaming range, by entity id.
    entities: RefCell<BTreeMap<u16, SharedEntity>>,
    /// The shared entities this client owns, by entity id.
    owned: RefCell<BTreeMap<u16, Owned>>,
    /// The vehicle and seat the server gave this player; vehicle 0: none.
    seat: Cell<(u16, u8)>,
    state: Cell<EntityState>,
    dirty: Cell<bool>,
    /// When the local state last changed, and when it was last sent.
    state_changed: Cell<Option<Instant>>,
    state_sent: Cell<Option<Instant>>,
    seq: Cell<u32>,
    connected: Cell<bool>,
    torn_down: Cell<bool>,
    kick_reason: RefCell<Option<String>>,
    players: RefCell<BTreeMap<u16, RemotePlayer>>,
    timeline: RefCell<Timeline>,
    /// Recent snapshots of each streamed remote player, for smoothing.
    tracks: RefCell<BTreeMap<u16, Track>>,
    runtimes: RefCell<Vec<(String, Rc<LuaRuntime>)>>,
    convars: RefCell<BTreeMap<String, String>>,
    outgoing: mpsc::UnboundedSender<Message>,
    started_at: Instant,
}

/// This client's end of the UDP side channel.
struct UdpLink {
    socket: UdpSocket,
    key: u64,
    seq: Cell<u32>,
    /// The acknowledgement last sent.
    sent_ack: Cell<u32>,
}

impl UdpLink {
    /// One datagram: `frame` (or nothing) and the newest snapshot applied.
    /// A full socket buffer drops it, like the network would.
    fn send(&self, frame: &[u8], ack: u32) {
        let seq = self.seq.get().wrapping_add(1);
        self.seq.set(seq);
        self.sent_ack.set(ack);
        let _ = self.socket.try_send(&udp::data(self.key, seq, ack, frame));
    }
}

/// Cheap handle; clones share one connection.
#[derive(Clone)]
pub struct Client {
    inner: Rc<Inner>,
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

impl Client {
    /// Connect and finish the handshake. Fails with the server's reason when refused.
    /// No game is attached: scripts that call natives get an error saying so.
    pub async fn connect(
        options: ClientOptions,
        listener: Rc<dyn ClientListener>,
    ) -> Result<Client, String> {
        Client::connect_with_game(options, listener, None).await
    }

    /// Like [`Client::connect`], for a client that runs inside the game:
    /// scripts call natives through `game`.
    pub async fn connect_with_game(
        options: ClientOptions,
        listener: Rc<dyn ClientListener>,
        game: Option<Rc<dyn GameBridge>>,
    ) -> Result<Client, String> {
        let name = sanitize_name(&options.name);
        let name = if name.is_empty() {
            "Player".to_string()
        } else {
            name
        };
        let scheme = if options.secure { "wss" } else { "ws" };
        let url = format!("{scheme}://{}:{}/ws", options.host, options.port);

        let handshake = async {
            let (socket, _) = tokio_tungstenite::connect_async(url.as_str())
                .await
                .map_err(|e| e.to_string())?;
            let (mut sink, mut stream) = socket.split();
            let hello = Msg::Hello {
                proto: PROTOCOL_VERSION,
                name: name.clone(),
                build: Some(options.build.clone()),
                token: None,
            };
            sink.send(Message::text(hello.encode()))
                .await
                .map_err(|e| e.to_string())?;
            loop {
                match stream.next().await {
                    Some(Ok(Message::Text(text))) => match Msg::decode(text.as_str()) {
                        Some(welcome @ Msg::Welcome { .. }) => return Ok((sink, stream, welcome)),
                        Some(Msg::Reject { reason }) => return Err(reason),
                        _ => {}
                    },
                    Some(Ok(Message::Close(_))) | None => {
                        return Err("Connection closed before the server answered.".to_string())
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return Err(e.to_string()),
                }
            }
        };
        let (mut sink, mut stream, welcome) = tokio::time::timeout(CONNECT_TIMEOUT, handshake)
            .await
            .map_err(|_| "The server did not answer in time.".to_string())??;

        let (outgoing, mut queue) = mpsc::unbounded_channel::<Message>();
        let inner = Rc::new(Inner {
            options,
            listener,
            game,
            id: Cell::new(0),
            name: RefCell::new(name),
            server_name: RefCell::new(String::new()),
            tick_rate: Cell::new(20),
            voice_range: Cell::new(None),
            voice_seq: Cell::new(0),
            ping: Cell::new(-1),
            snapshot_bytes: Cell::new(0),
            history: RefCell::new(History::default()),
            applied: Cell::new(None),
            udp: RefCell::new(None),
            entities: RefCell::new(BTreeMap::new()),
            owned: RefCell::new(BTreeMap::new()),
            seat: Cell::new((0, 0)),
            state: Cell::new(EntityState::default()),
            dirty: Cell::new(true),
            state_changed: Cell::new(None),
            state_sent: Cell::new(None),
            seq: Cell::new(0),
            connected: Cell::new(true),
            torn_down: Cell::new(false),
            kick_reason: RefCell::new(None),
            players: RefCell::new(BTreeMap::new()),
            timeline: RefCell::new(Timeline::default()),
            tracks: RefCell::new(BTreeMap::new()),
            runtimes: RefCell::new(Vec::new()),
            convars: RefCell::new(BTreeMap::new()),
            outgoing,
            started_at: Instant::now(),
        });
        let client = Client { inner };

        // Writer: everything the client sends goes through one queue.
        tokio::task::spawn_local(async move {
            while let Some(message) = queue.recv().await {
                let closing = matches!(message, Message::Close(_));
                if sink.send(message).await.is_err() || closing {
                    break;
                }
            }
            let _ = sink.close().await;
        });

        let udp_key = match &welcome {
            Msg::Welcome {
                udp: Some(offer), ..
            } => offer.key(),
            _ => None,
        };
        client.on_welcome(welcome);
        if let (true, Some(key)) = (client.inner.options.udp, udp_key) {
            tokio::task::spawn_local(client.clone().run_udp(key));
        }

        // Reader.
        let reader = client.clone();
        tokio::task::spawn_local(async move {
            while let Some(frame) = stream.next().await {
                match frame {
                    Ok(Message::Text(text)) => {
                        if let Some(msg) = Msg::decode(text.as_str()) {
                            reader.on_message(msg);
                        }
                    }
                    Ok(Message::Binary(data)) => reader.on_binary(&data),
                    Ok(Message::Close(_)) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            let reason = reader
                .inner
                .kick_reason
                .borrow_mut()
                .take()
                .unwrap_or_else(|| "Connection lost.".to_string());
            reader.teardown(&reason);
        });

        // Tick: run scripts and send the local state when it changed.
        let ticker = client.clone();
        tokio::task::spawn_local(async move {
            let mut interval = tokio::time::interval(Duration::from_secs_f64(
                1.0 / f64::from(ticker.inner.tick_rate.get()),
            ));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last_ping = Instant::now();
            while ticker.inner.connected.get() {
                interval.tick().await;
                if !ticker.inner.connected.get() {
                    break;
                }
                ticker.tick();
                if last_ping.elapsed() >= PING_INTERVAL {
                    last_ping = Instant::now();
                    ticker.send(&Msg::Ping { ts: now_ms() });
                }
            }
        });

        client.trigger_event("onClientReady", &[Json::from(client.id())], 0, false);
        Ok(client)
    }

    /// Leave the server.
    /// Whether snapshots and states go over UDP now.
    pub fn uses_udp(&self) -> bool {
        self.inner.udp.borrow().is_some()
    }

    pub fn disconnect(&self, reason: &str) {
        self.inner
            .kick_reason
            .borrow_mut()
            .get_or_insert_with(|| reason.to_string());
        if self.inner.outgoing.send(Message::Close(None)).is_err() {
            self.teardown(reason);
        }
    }

    // ---- what the embedder reads ---------------------------------------

    pub fn id(&self) -> u16 {
        self.inner.id.get()
    }

    pub fn name(&self) -> String {
        self.inner.name.borrow().clone()
    }

    pub fn server_name(&self) -> String {
        self.inner.server_name.borrow().clone()
    }

    pub fn is_connected(&self) -> bool {
        self.inner.connected.get()
    }

    /// Round trip to the server in milliseconds, or -1 before the first measurement.
    pub fn ping(&self) -> i32 {
        self.inner.ping.get()
    }

    /// Bytes of snapshot frames received so far: what streaming the other
    /// players costs this client.
    pub fn snapshot_bytes(&self) -> u64 {
        self.inner.snapshot_bytes.get()
    }

    /// The shared entities (vehicles) in streaming range, by entity id.
    pub fn entities(&self) -> Vec<(u16, SharedEntity)> {
        self.inner
            .entities
            .borrow()
            .iter()
            .map(|(id, e)| (*id, *e))
            .collect()
    }

    /// One shared entity in streaming range.
    pub fn entity(&self, id: u16) -> Option<SharedEntity> {
        self.inner.entities.borrow().get(&id).copied()
    }

    /// Asks the server for `seat` of `vehicle` (0 is the driver's). The answer
    /// comes as [`ClientListener::seated`] or [`ClientListener::seat_refused`].
    pub fn enter_vehicle(&self, vehicle: u16, seat: u8) {
        if vehicle != 0 {
            let msg = Msg::Seat { vehicle, seat };
            let _ = self.inner.outgoing.send(Message::text(msg.encode()));
        }
    }

    /// Asks the server to get this player out of their vehicle.
    pub fn leave_vehicle(&self) {
        let msg = Msg::Seat {
            vehicle: 0,
            seat: 0,
        };
        let _ = self.inner.outgoing.send(Message::text(msg.encode()));
    }

    /// The vehicle and seat the server gave this player, if any.
    pub fn seat(&self) -> Option<(u16, u8)> {
        let (vehicle, seat) = self.inner.seat.get();
        (vehicle != 0).then_some((vehicle, seat))
    }

    /// Whether this client owns (simulates) shared entity `id`.
    pub fn owns(&self, id: u16) -> bool {
        self.inner.owned.borrow().contains_key(&id)
    }

    /// The shared entities this client owns.
    pub fn owned_entities(&self) -> Vec<u16> {
        self.inner.owned.borrow().keys().copied().collect()
    }

    /// Sets the state of a shared entity this client owns; it is reported on
    /// the next tick. False when this client does not own it, has not had
    /// its starting state yet, or a number is not finite.
    pub fn set_entity_state(&self, id: u16, state: SharedEntity) -> bool {
        let mut owned = self.inner.owned.borrow_mut();
        let Some(o) = owned.get_mut(&id) else {
            return false;
        };
        if o.state.is_none() || !state.is_sane() {
            return false;
        }
        let state = SharedEntity {
            owner: self.inner.id.get(),
            ..state
        };
        o.state = Some(state);
        o.dirty = true;
        o.changed = Some(Instant::now());
        if let Some(shown) = self.inner.entities.borrow_mut().get_mut(&id) {
            *shown = state;
        }
        true
    }

    /// Reports the owned entities that changed, and the others once a second.
    /// Over UDP one that changed is also repeated for a moment, in case the
    /// datagram is lost.
    fn report_owned(&self) {
        let now = Instant::now();
        let over_udp = self.uses_udp();
        for (id, o) in self.inner.owned.borrow_mut().iter_mut() {
            let Some(state) = o.state else { continue };
            let due = o
                .sent
                .map_or(true, |at| now.duration_since(at) >= OWNED_REPORT_EVERY);
            let repeat = over_udp
                && o.changed
                    .is_some_and(|at| now.duration_since(at) < UDP_REPEAT_FOR);
            if o.dirty || due || repeat {
                self.send_frame(encode_entity_state(*id, o.epoch, &state));
                o.dirty = false;
                o.sent = Some(now);
            }
        }
    }

    pub fn state(&self) -> EntityState {
        self.inner.state.get()
    }

    /// The other players, by id.
    pub fn players(&self) -> Vec<RemotePlayer> {
        self.inner.players.borrow().values().cloned().collect()
    }

    pub fn player(&self, id: u16) -> Option<RemotePlayer> {
        self.inner.players.borrow().get(&id).cloned()
    }

    /// Where to draw a remote player now: shown two ticks in the past,
    /// blended between snapshots, and carried along its velocity for up to
    /// 250 ms when a snapshot is late. Model and flags are the newest
    /// received, not delayed. `None` while the player is out of streaming
    /// range.
    pub fn smoothed_state(&self, id: u16) -> Option<EntityState> {
        self.inner.smoothed(id)
    }

    // ---- local state ----------------------------------------------------

    pub fn set_coords(&self, x: f32, y: f32, z: f32) {
        self.update_state(|s| {
            s.x = x;
            s.y = y;
            s.z = z;
        });
    }

    pub fn set_heading(&self, heading: f32) {
        self.update_state(|s| s.heading = heading);
    }

    /// Replace the whole local state, as a game integration does every frame.
    /// A state holding a non-finite number is ignored. Nothing is sent while
    /// the state stays the same.
    pub fn set_state(&self, state: EntityState) {
        if state.is_sane() && state != self.inner.state.get() {
            self.inner.state.set(state);
            self.inner.dirty.set(true);
        }
    }

    /// How far voices carry on this server, in metres. `None` while not
    /// connected and when the server relays no voice.
    pub fn voice_range(&self) -> Option<f32> {
        self.inner.voice_range.get()
    }

    /// Send one frame of encoded audio (at most
    /// [`sixm_protocol::MAX_VOICE_PAYLOAD`] bytes) as this player's voice. The
    /// server passes it to the players within voice range. False, and nothing
    /// sent, when not connected, when the server relays no voice, or when the
    /// frame is empty or too long.
    pub fn send_voice(&self, audio: &[u8]) -> bool {
        let inner = &self.inner;
        if !inner.connected.get() || inner.voice_range.get().is_none() {
            return false;
        }
        let seq = inner.voice_seq.get().wrapping_add(1);
        let Some(frame) = sixm_protocol::encode_voice(seq, audio) else {
            return false;
        };
        inner.voice_seq.set(seq);
        inner.outgoing.send(Message::binary(frame)).is_ok()
    }

    /// Whether a game is attached, i.e. scripts can call natives.
    pub fn has_game(&self) -> bool {
        self.inner.game.is_some()
    }

    /// Change the local state; it is sent on the next tick.
    pub fn update_state(&self, change: impl FnOnce(&mut EntityState)) {
        let mut state = self.inner.state.get();
        change(&mut state);
        if state.is_sane() {
            self.inner.state.set(state);
            self.inner.dirty.set(true);
        }
    }

    // ---- events and commands -------------------------------------------

    /// Send an event to the server (Lua: `TriggerServerEvent`).
    pub fn emit_net(&self, name: &str, args: Vec<Json>) {
        self.send(&Msg::Event {
            name: name.to_string(),
            args,
            src: None,
        });
    }

    /// Deliver an event to every client-side resource. Returns how many handlers ran.
    pub fn trigger_event(&self, name: &str, args: &[Json], source: i64, from_net: bool) -> usize {
        self.runtimes()
            .iter()
            .map(|rt| rt.trigger_event(name, args, source, from_net))
            .sum()
    }

    /// Run a command: a client resource's if one owns it, otherwise the server's.
    pub fn execute_command(&self, raw: &str) {
        let parts = split_command(raw);
        let Some((name, args)) = parts.split_first() else {
            return;
        };
        for runtime in self.runtimes() {
            if runtime.has_command(name) {
                runtime.run_command(name, i64::from(self.id()), args, raw);
                return;
            }
        }
        let line: String = raw.chars().take(MAX_COMMAND_LENGTH).collect();
        self.emit_net(COMMAND_EVENT, vec![Json::from(line)]);
    }

    // ---- protocol -------------------------------------------------------

    fn send(&self, msg: &Msg) {
        if self.inner.connected.get() {
            let _ = self.inner.outgoing.send(Message::text(msg.encode()));
        }
    }

    /// A binary frame: in a datagram once UDP works, else on the WebSocket.
    fn send_frame(&self, frame: Vec<u8>) {
        let link = self.inner.udp.borrow().clone();
        match link {
            Some(link) => link.send(&frame, self.inner.applied.get().unwrap_or(0)),
            None => {
                let _ = self.inner.outgoing.send(Message::binary(frame));
            }
        }
    }

    /// The UDP side channel: bind, take snapshots, bind again now and then.
    /// Gives up, telling the server, when a bind goes unanswered.
    async fn run_udp(self, key: u64) {
        let target = format!("{}:{}", self.inner.options.host, self.inner.options.port);
        let Some(server) = tokio::net::lookup_host(target.as_str())
            .await
            .ok()
            .and_then(|mut addrs| addrs.next())
        else {
            return self.send(&Msg::Udp { ok: false });
        };
        let local = if server.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let socket = match UdpSocket::bind(local).await {
            Ok(socket) if socket.connect(server).await.is_ok() => socket,
            _ => return self.send(&Msg::Udp { ok: false }),
        };
        let link = Rc::new(UdpLink {
            socket,
            key,
            seq: Cell::new(0),
            sent_ack: Cell::new(0),
        });
        let bind = udp::bind(key);
        let mut pieces = Reassembler::default();
        let mut buf = vec![0u8; 2048];
        // While binding: until when to retry, and the next try.
        let mut binding = Some(tokio::time::Instant::now() + BIND_TIMEOUT);
        let mut next = tokio::time::Instant::now();
        while self.inner.connected.get() {
            let now = tokio::time::Instant::now();
            if binding.is_some_and(|until| now >= until) {
                // Unanswered: back to the WebSocket for the rest of the connection.
                self.inner.udp.borrow_mut().take();
                self.send(&Msg::Udp { ok: false });
                return;
            }
            if now >= next {
                if binding.is_none() {
                    binding = Some(now + BIND_TIMEOUT); // the periodic rebind
                }
                let _ = link.socket.try_send(&bind);
                next = now + BIND_RETRY;
            }
            tokio::select! {
                received = link.socket.recv(&mut buf) => {
                    // On Windows an ICMP error for an earlier send surfaces here.
                    let Ok(n) = received else {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                        continue;
                    };
                    match udp::read_from_server(&buf[..n], key) {
                        Some(FromServer::BindAck) if binding.is_some() => {
                            binding = None;
                            next = tokio::time::Instant::now() + REBIND_EVERY;
                            if self.inner.udp.borrow().is_none() {
                                *self.inner.udp.borrow_mut() = Some(link.clone());
                                self.send(&Msg::Udp { ok: true });
                            }
                        }
                        Some(FromServer::Snapshot(frame)) => self.on_binary(frame),
                        Some(FromServer::Piece(piece)) => {
                            if let Some(frame) = pieces.add(piece) {
                                self.on_binary(&frame);
                            }
                        }
                        _ => {}
                    }
                }
                () = tokio::time::sleep_until(next) => {}
            }
        }
    }

    /// The runtimes, cloned so no borrow is held while Lua runs.
    fn runtimes(&self) -> Vec<Rc<LuaRuntime>> {
        self.inner
            .runtimes
            .borrow()
            .iter()
            .map(|(_, rt)| rt.clone())
            .collect()
    }

    fn on_welcome(&self, welcome: Msg) {
        let Msg::Welcome {
            id,
            name,
            server_name,
            tick_rate,
            players,
            resources,
            voice_range,
            ..
        } = welcome
        else {
            return;
        };
        let inner = &self.inner;
        inner.id.set(id);
        if !name.is_empty() {
            *inner.name.borrow_mut() = name;
        }
        *inner.server_name.borrow_mut() = server_name;
        inner.tick_rate.set(tick_rate.clamp(1, 120));
        inner
            .voice_range
            .set(voice_range.filter(|range| range.is_finite() && *range > 0.0));
        {
            let mut known = inner.players.borrow_mut();
            for p in players {
                if p.id != id {
                    known.insert(
                        p.id,
                        RemotePlayer {
                            id: p.id,
                            name: p.name,
                            state: None,
                        },
                    );
                }
            }
        }
        if inner.options.run_scripts {
            for resource in resources {
                self.start_resource(resource);
            }
        }
    }

    fn on_message(&self, msg: Msg) {
        let inner = &self.inner;
        match msg {
            Msg::Join { id, name } if id != self.id() => {
                inner.players.borrow_mut().insert(
                    id,
                    RemotePlayer {
                        id,
                        name: name.clone(),
                        state: None,
                    },
                );
                inner.listener.player_joined(id, &name);
                self.trigger_event(
                    "playerJoined",
                    &[Json::from(id), Json::from(name)],
                    i64::from(id),
                    false,
                );
            }
            Msg::Leave { id, reason } => {
                let Some(player) = inner.players.borrow_mut().remove(&id) else {
                    return;
                };
                inner.tracks.borrow_mut().remove(&id);
                inner.listener.player_left(id, &player.name, &reason);
                let args = [Json::from(id), Json::from(player.name), Json::from(reason)];
                self.trigger_event("playerLeft", &args, i64::from(id), false);
            }
            Msg::Event { name, args, .. } => {
                self.trigger_event(&name, &args, 0, true);
            }
            Msg::Pong { ts } => inner.ping.set((now_ms() - ts).max(0.0) as i32),
            Msg::Kick { reason } => {
                *inner.kick_reason.borrow_mut() = Some(if reason.is_empty() {
                    "Kicked.".to_string()
                } else {
                    reason
                });
            }
            Msg::Own { id, epoch } => {
                // Also a fresh start after a script moved it: the next snapshot has the state.
                inner.owned.borrow_mut().insert(
                    id,
                    Owned {
                        epoch,
                        state: None,
                        dirty: true,
                        changed: None,
                        sent: None,
                    },
                );
                inner.listener.entity_owned(id);
            }
            Msg::Seated { vehicle, seat } => {
                let (before, _) = inner.seat.replace((vehicle, seat));
                inner.listener.seated(vehicle, seat);
                if before != 0 && before != vehicle {
                    self.trigger_event("leftVehicle", &[Json::from(before)], 0, false);
                }
                if vehicle != 0 {
                    let args = [Json::from(vehicle), Json::from(seat)];
                    self.trigger_event("enteredVehicle", &args, 0, false);
                }
            }
            Msg::SeatRefused {
                vehicle,
                seat,
                reason,
            } => {
                inner.listener.seat_refused(vehicle, seat, &reason);
                let args = [Json::from(vehicle), Json::from(seat), Json::from(reason)];
                self.trigger_event("seatRefused", &args, 0, false);
            }
            Msg::Disown { id } => {
                let was_owned = inner.owned.borrow_mut().remove(&id).is_some();
                if was_owned {
                    inner.listener.entity_disowned(id);
                }
            }
            _ => {}
        }
    }

    fn on_binary(&self, data: &[u8]) {
        if data.first() == Some(&sixm_protocol::bin::VOICE_FROM) {
            if let Some((from, seq, audio)) = sixm_protocol::decode_voice_from(data) {
                // Only players this client knows of: a frame can outlive its speaker.
                if self.inner.players.borrow().contains_key(&from) {
                    self.inner.listener.voice(from, seq, audio);
                }
            }
            return;
        }
        let counted = &self.inner.snapshot_bytes;
        counted.set(counted.get() + data.len() as u64);
        let Some((tick, base)) = snapshot_ticks(data) else {
            return;
        };
        if self
            .inner
            .applied
            .get()
            .is_some_and(|last| !newer(tick, last))
        {
            return; // a late datagram: a newer snapshot is already applied
        }
        let decoded = {
            let history = self.inner.history.borrow();
            let empty = Baseline::default();
            // A base this client no longer has: the snapshot cannot be read.
            // It is not acknowledged, so a later one names an older base.
            let baseline = match base {
                0 => &empty,
                base => match history.get(base) {
                    Some(baseline) => baseline,
                    None => return,
                },
            };
            decode_snapshot(data, baseline)
        };
        let Some(snapshot) = decoded else {
            return;
        };
        self.inner
            .history
            .borrow_mut()
            .push(tick, snapshot.baseline(), true);
        self.inner.applied.set(Some(tick));
        // Entities missing from the snapshot are out of range, or gone.
        let mut entities: BTreeMap<u16, SharedEntity> = snapshot.entities.iter().copied().collect();
        // What this client owns is what it simulates; an owned entity just
        // handed over starts from the server's state.
        for (id, owned) in self.inner.owned.borrow_mut().iter_mut() {
            match (&owned.state, entities.get_mut(id)) {
                (Some(mine), Some(shown)) => *shown = *mine,
                (None, Some(shown)) => owned.state = Some(*shown),
                _ => {}
            }
        }
        *self.inner.entities.borrow_mut() = entities;
        let inner = &self.inner;
        let time = inner.timeline.borrow_mut().on_snapshot(
            snapshot.tick,
            inner.local_ms(),
            inner.tick_ms(),
        );
        let entities = snapshot.players;
        let mut players = inner.players.borrow_mut();
        let mut tracks = inner.tracks.borrow_mut();
        // Anyone missing from the snapshot is out of streaming range.
        for player in players.values_mut() {
            player.state = None;
        }
        for (id, state) in entities {
            if let Some(player) = players.get_mut(&id) {
                player.state = Some(state);
                tracks.entry(id).or_default().push(time, state);
            }
        }
        // A player who comes back into range starts afresh instead of sliding across the gap.
        tracks.retain(|id, _| players.get(id).is_some_and(|p| p.state.is_some()));
    }

    fn tick(&self) {
        let now = now_ms();
        for runtime in self.runtimes() {
            runtime.tick(now);
        }
        self.inner.listener.tick(self);
        if self.inner.connected.get() {
            self.report_owned();
        }
        let now = Instant::now();
        let dirty = self.inner.dirty.replace(false);
        if dirty {
            self.inner.state_changed.set(Some(now));
        }
        // Over the WebSocket a state is sent once; over UDP it may be lost, so
        // it is repeated for a moment after a change, and sent once a second.
        let resend = self.uses_udp()
            && (self
                .inner
                .state_changed
                .get()
                .is_some_and(|at| now.duration_since(at) < UDP_REPEAT_FOR)
                || self
                    .inner
                    .state_sent
                    .get()
                    .map_or(true, |at| now.duration_since(at) >= UDP_RESEND_EVERY));
        if (dirty || resend) && self.inner.connected.get() {
            // A new number each time: the server drops a repeated one as a duplicate.
            let seq = self.inner.seq.get().wrapping_add(1);
            self.inner.seq.set(seq);
            self.inner.state_sent.set(Some(now));
            self.send_frame(encode_state(seq, &self.inner.state.get()));
        }
        // Over UDP the server learns what this client has from the datagrams;
        // with nothing else to send, one that only acknowledges.
        let link = self.inner.udp.borrow().clone();
        if let (Some(link), Some(applied)) = (link, self.inner.applied.get()) {
            if link.sent_ack.get() != applied {
                link.send(&[], applied);
            }
        }
    }

    fn teardown(&self, reason: &str) {
        let inner = &self.inner;
        if inner.torn_down.replace(true) {
            return;
        }
        inner.connected.set(false);
        inner.voice_range.set(None);
        let runtimes = std::mem::take(&mut *inner.runtimes.borrow_mut());
        for (_, runtime) in runtimes {
            runtime.destroy();
        }
        inner.players.borrow_mut().clear();
        inner.listener.disconnected(reason);
    }

    // ---- client-side Lua -----------------------------------------------

    fn start_resource(&self, resource: ClientResource) {
        let name = resource.name;
        if self.inner.runtimes.borrow().iter().any(|(n, _)| *n == name) {
            return;
        }
        let host = Rc::new(ScriptHost {
            client: Rc::downgrade(&self.inner),
            resource: name.clone(),
        });
        let runtime = match LuaRuntime::new(&name, Side::Client, host) {
            Ok(runtime) => Rc::new(runtime),
            Err(message) => {
                self.inner
                    .listener
                    .print(&format!("[{name}] could not start: {message}"));
                return;
            }
        };
        let installed = register_natives(&self.inner, runtime.lua()).and_then(|()| {
            game::install(
                runtime.lua(),
                self.inner.game.clone(),
                self.inner.options.allow_natives,
            )
        });
        if let Err(e) = installed {
            self.inner
                .listener
                .print(&format!("[{name}] could not start: {e}"));
            return;
        }
        self.inner
            .runtimes
            .borrow_mut()
            .push((name.clone(), runtime.clone()));
        for script in &resource.scripts {
            runtime.load_script(&script.code, &format!("@{name}/{}", script.file));
        }
        self.trigger_event("onClientResourceStart", &[Json::from(name)], 0, false);
    }
}

/// What a client-side Lua runtime asks of the client.
struct ScriptHost {
    client: Weak<Inner>,
    resource: String,
}

impl Host for ScriptHost {
    fn print(&self, line: &str) {
        if let Some(inner) = self.client.upgrade() {
            inner.listener.print(&format!("[{}] {line}", self.resource));
        }
    }

    fn error(&self, context: &str, message: &str) {
        if let Some(inner) = self.client.upgrade() {
            inner.listener.print(&format!(
                "[{}] script error in {context}: {message}",
                self.resource
            ));
        }
    }

    fn trigger_event(&self, name: &str, args: Vec<Json>) {
        if let Some(inner) = self.client.upgrade() {
            Client { inner }.trigger_event(name, &args, 0, false);
        }
    }

    fn call_export(&self, resource: &str, export: &str, args: Vec<Json>) -> Result<Json, String> {
        let inner = self.client.upgrade().ok_or("the client is shutting down")?;
        let target = inner
            .runtimes
            .borrow()
            .iter()
            .find(|(n, _)| n == resource)
            .map(|(_, rt)| rt.clone());
        match target {
            Some(rt) if rt.has_export(export) => rt.call_export(export, &args),
            _ => Err(format!("no export \"{export}\" in resource \"{resource}\"")),
        }
    }

    fn now_ms(&self) -> f64 {
        now_ms()
    }
}

/// A player id as scripts pass it: a number, or a string holding one.
fn player_id(value: &Value) -> Option<u16> {
    let n = match value {
        Value::Integer(i) => *i,
        Value::Number(n) if n.fract() == 0.0 => *n as i64,
        Value::String(s) => s.to_str().ok()?.trim().parse().ok()?,
        _ => return None,
    };
    u16::try_from(n).ok()
}

fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.to_string_lossy().to_string(),
        Value::Integer(i) => i.to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn coords(lua: &Lua, state: Option<EntityState>) -> mlua::Result<Value> {
    let Some(s) = state else {
        return Ok(Value::Nil);
    };
    let table = lua.create_table()?;
    table.set("x", s.x)?;
    table.set("y", s.y)?;
    table.set("z", s.z)?;
    Ok(Value::Table(table))
}

impl Inner {
    /// The state of a player as this client sees it: its own, or a streamed
    /// remote one, smoothed.
    fn state_of(&self, id: Option<u16>) -> Option<EntityState> {
        let id = id?;
        if id == self.id.get() {
            Some(self.state.get())
        } else {
            self.smoothed(id)
        }
    }

    fn smoothed(&self, id: u16) -> Option<EntityState> {
        let time = self
            .timeline
            .borrow()
            .render_time(self.local_ms(), self.tick_ms())?;
        self.tracks.borrow().get(&id)?.sample(time)
    }

    /// Milliseconds on this client's own steady clock.
    fn local_ms(&self) -> f64 {
        self.started_at.elapsed().as_secs_f64() * 1000.0
    }

    /// Milliseconds between two server ticks.
    fn tick_ms(&self) -> f64 {
        1000.0 / f64::from(self.tick_rate.get())
    }
}

/// The functions client-side scripts can call.
fn register_natives(inner: &Rc<Inner>, lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    let weak = Rc::downgrade(inner);
    macro_rules! native {
        ($name:literal, |$c:ident, $lua:ident, $args:pat_param, $ty:ty| $body:expr) => {{
            let weak = weak.clone();
            globals.set(
                $name,
                lua.create_function(move |$lua, $args: $ty| {
                    let $c = weak.upgrade().ok_or_else(|| mlua::Error::runtime("the client is shutting down"))?;
                    // Bound first so borrows inside the body end before the manager handle is dropped.
                    let result = $body;
                    result
                })?,
            )?;
        }};
    }

    native!("TriggerServerEvent", |c, _lua, (name, args), (Value, Variadic<Value>)| {
        let Value::String(name) = name else {
            return Err(mlua::Error::runtime("TriggerServerEvent: event name must be a string"));
        };
        let args = args.iter().map(lua_to_json).collect::<Result<Vec<_>, _>>().map_err(mlua::Error::runtime)?;
        Client { inner: c }.emit_net(&name.to_string_lossy(), args);
        Ok(())
    });
    native!("GetLocalPlayerId", |c, _lua, (), ()| Ok(c.id.get()));
    native!("GetLocalCoords", |c, lua, (), ()| coords(
        lua,
        Some(c.state.get())
    ));
    native!("GetLocalHeading", |c, _lua, (), ()| Ok(c
        .state
        .get()
        .heading));
    native!("SetLocalCoords", |c, _lua, (x, y, z), (f32, f32, f32)| {
        Client { inner: c }.set_coords(x, y, z);
        Ok(())
    });
    native!("SetLocalHeading", |c, _lua, heading, f32| {
        Client { inner: c }.set_heading(heading);
        Ok(())
    });
    native!("GetActivePlayers", |c, _lua, (), ()| {
        let mut ids: Vec<u16> = c.players.borrow().keys().copied().collect();
        ids.push(c.id.get());
        ids.sort_unstable();
        Ok(ids)
    });
    native!("GetPlayerName", |c, _lua, id, Value| {
        let id = player_id(&id);
        Ok(if id == Some(c.id.get()) {
            Some(c.name.borrow().clone())
        } else {
            id.and_then(|id| c.players.borrow().get(&id).map(|p| p.name.clone()))
        })
    });
    native!("GetPlayerCoords", |c, lua, id, Value| coords(
        lua,
        c.state_of(player_id(&id))
    ));
    native!("GetPlayerHeading", |c, _lua, id, Value| Ok(c
        .state_of(player_id(&id))
        .map_or(0.0, |s| s.heading)));
    native!("GetPlayerVelocity", |c, lua, id, Value| {
        let Some(s) = c.state_of(player_id(&id)) else {
            return Ok(Value::Nil);
        };
        let velocity = lua.create_table()?;
        velocity.set("x", s.vx)?;
        velocity.set("y", s.vy)?;
        velocity.set("z", s.vz)?;
        Ok(Value::Table(velocity))
    });
    // Lua integers are signed 64-bit: a key of 2^63 or more reads as negative, bit for bit the same.
    native!("GetPlayerModel", |c, _lua, id, Value| Ok(c
        .state_of(player_id(&id))
        .map_or(0, |s| s.model as i64)));
    native!("GetPlayerFlags", |c, _lua, id, Value| Ok(c
        .state_of(player_id(&id))
        .map_or(0, |s| s.flags)));
    globals.set("PlayerFlags", lua.create_table_from(flags::NAMED)?)?;
    native!("IsPlayerStreamed", |c, _lua, id, Value| Ok(c
        .state_of(player_id(&id))
        .is_some()));
    native!("GetPing", |c, _lua, (), ()| Ok(c.ping.get()));

    // Shared entities (vehicles) in streaming range; see docs/vehicles.md.
    let entity_of = |c: &Inner, id: &Value| -> Option<SharedEntity> {
        c.entities.borrow().get(&player_id(id)?).copied()
    };
    native!("GetAllVehicles", |c, _lua, (), ()| Ok(c
        .entities
        .borrow()
        .keys()
        .copied()
        .collect::<Vec<u16>>()));
    native!("DoesEntityExist", |c, _lua, id, Value| Ok(entity_of(
        &c, &id
    )
    .is_some()));
    native!("GetEntityCoords", |c, lua, id, Value| {
        let Some(e) = entity_of(&c, &id) else {
            return Ok(Value::Nil);
        };
        let t = lua.create_table()?;
        t.set("x", e.x)?;
        t.set("y", e.y)?;
        t.set("z", e.z)?;
        Ok(Value::Table(t))
    });
    native!("GetEntityHeading", |c, _lua, id, Value| Ok(entity_of(
        &c, &id
    )
    .map_or(0.0, |e| e.yaw)));
    native!("GetEntityRotation", |c, lua, id, Value| {
        let Some(e) = entity_of(&c, &id) else {
            return Ok(Value::Nil);
        };
        let t = lua.create_table()?;
        t.set("pitch", e.pitch)?;
        t.set("roll", e.roll)?;
        t.set("yaw", e.yaw)?;
        Ok(Value::Table(t))
    });
    native!("GetEntityModel", |c, _lua, id, Value| Ok(entity_of(
        &c, &id
    )
    .map_or(0, |e| e.model as i64)));
    native!("GetEntityOwner", |c, _lua, id, Value| Ok(entity_of(
        &c, &id
    )
    .map(|e| e.owner)));
    native!("EnterVehicle", |c, _lua, (id, seat), (Value, Option<u8>)| {
        if let Some(id) = player_id(&id) {
            Client { inner: c }.enter_vehicle(id, seat.unwrap_or(0));
        }
        Ok(())
    });
    native!("LeaveVehicle", |c, _lua, (), ()| {
        Client { inner: c }.leave_vehicle();
        Ok(())
    });
    // The vehicle a player sits in: this one's from the server's answer,
    // the others' from the snapshots.
    native!("GetVehiclePlayerIsIn", |c, _lua, id, Value| {
        let id = player_id(&id);
        let vehicle = if id == Some(c.id.get()) {
            c.seat.get().0
        } else {
            c.state_of(id).map_or(0, |s| s.vehicle)
        };
        Ok((vehicle != 0).then_some(vehicle))
    });
    native!("NetworkHasControlOfEntity", |c, _lua, id, Value| Ok(
        player_id(&id).is_some_and(|id| c.owned.borrow().contains_key(&id))
    ));
    // Moving what this client owns; false for anything else.
    let edit = |c: Rc<Inner>, id: &Value, change: &dyn Fn(&mut SharedEntity)| -> bool {
        let Some(id) = player_id(id) else {
            return false;
        };
        let Some(mut state) = c.owned.borrow().get(&id).and_then(|o| o.state) else {
            return false;
        };
        change(&mut state);
        Client { inner: c }.set_entity_state(id, state)
    };
    native!(
        "SetEntityCoords",
        |c, _lua, (id, x, y, z), (Value, f32, f32, f32)| Ok(
            edit(c, &id, &|e| (e.x, e.y, e.z) = (x, y, z))
        )
    );
    native!("SetEntityHeading", |c, _lua, (id, yaw), (Value, f32)| Ok(
        edit(c, &id, &|e| e.yaw = yaw.rem_euclid(360.0))
    ));
    native!(
        "SetEntityVelocity",
        |c, _lua, (id, x, y, z), (Value, f32, f32, f32)| Ok(edit(c, &id, &|e| (
            e.vx, e.vy, e.vz
        ) = (x, y, z)))
    );
    native!("GetServerName", |c, _lua, (), ()| Ok(c
        .server_name
        .borrow()
        .clone()));
    native!("GetConvar", |c, lua, (name, fallback), (Value, Value)| {
        let found = c.convars.borrow().get(&text(&name)).cloned();
        match found {
            Some(value) => Ok(Value::String(lua.create_string(&value)?)),
            None => Ok(fallback),
        }
    });
    native!("GetConvarInt", |c, _lua, (name, fallback), (Value, Option<i64>)| {
        let found = c.convars.borrow().get(&text(&name)).cloned();
        Ok(found.and_then(|v| v.trim().parse::<i64>().ok()).or(fallback).unwrap_or(0))
    });
    native!("ExecuteCommand", |c, _lua, raw, String| {
        Client { inner: c }.execute_command(&raw);
        Ok(())
    });
    native!("GetGameTimer", |c, _lua, (), ()| Ok(
        c.started_at.elapsed().as_millis() as i64
    ));
    Ok(())
}
