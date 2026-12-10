//! The SixM client behind a C interface (`include/sixm.h`).
//!
//! This is what a program hooked into the game links: a script hook plugin,
//! a trainer, a mod loader. That program owns the game side (reading the
//! local player, drawing remote ones, calling natives); this library owns the
//! connection, the other players' states and the client-side Lua.
//!
//! The client does nothing on its own. The host calls [`sixm_client_pump`]
//! once per frame and all work happens inside that call, on the host's
//! thread. Scripts therefore run on that thread too, so a host that pumps
//! from the game's script thread can serve native calls directly.
//!
//! Every function for one client must be called from the thread that created
//! it. No function blocks on the network.

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

use serde_json::Value as Json;
use sixm_client::{Client, ClientListener, ClientOptions, EntityState, GameBridge};

/// Version of this interface. It changes when a struct or a function changes
/// incompatibly; additions do not change it.
pub const SIXM_ABI_VERSION: u32 = 3;

pub const SIXM_OK: c_int = 0;
pub const SIXM_E_INVALID_ARG: c_int = -1;
pub const SIXM_E_NOT_CONNECTED: c_int = -2;
/// The function was called from inside a callback that does not allow it.
pub const SIXM_E_BUSY: c_int = -3;
pub const SIXM_E_INTERNAL: c_int = -4;

pub const SIXM_STATUS_CONNECTING: c_int = 0;
pub const SIXM_STATUS_CONNECTED: c_int = 1;
/// The connection ended: left, kicked or lost. See `sixm_client_last_error`.
pub const SIXM_STATUS_DISCONNECTED: c_int = 2;
/// The server could not be joined. See `sixm_client_last_error`.
pub const SIXM_STATUS_FAILED: c_int = 3;

/// How many times one pump lets the runtime poll the network and run tasks.
const PUMP_ROUNDS: usize = 4;

/// What is synchronised for one player. Mirrors the wire format.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SixmEntityState {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Degrees.
    pub heading: f32,
    pub vx: f32,
    pub vy: f32,
    pub vz: f32,
    /// `SIXM_FLAG_*` bits.
    pub flags: u32,
    /// 64-bit model key, 0 when unknown.
    pub model: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SixmPlayer {
    pub id: u16,
    /// 1 when the player is in streaming range and `state` is meaningful.
    pub streamed: u8,
    pub reserved: [u8; 5],
    pub state: SixmEntityState,
    /// NUL-terminated UTF-8, cut to fit.
    pub name: [c_char; 64],
}

pub type SixmLogFn = unsafe extern "C" fn(user: *mut c_void, line: *const c_char);
pub type SixmJoinedFn = unsafe extern "C" fn(user: *mut c_void, id: u16, name: *const c_char);
pub type SixmLeftFn =
    unsafe extern "C" fn(user: *mut c_void, id: u16, name: *const c_char, reason: *const c_char);
pub type SixmDisconnectedFn = unsafe extern "C" fn(user: *mut c_void, reason: *const c_char);
pub type SixmNativeExistsFn = unsafe extern "C" fn(user: *mut c_void, id: u64) -> c_int;
pub type SixmNativeInvokeFn = unsafe extern "C" fn(
    user: *mut c_void,
    id: u64,
    args: *const u64,
    argc: u32,
    ret: *mut u64,
    retc: u32,
) -> c_int;

/// Everything the client asks of its host. Any pointer may be null.
/// All callbacks run inside `sixm_client_pump` (or `sixm_client_destroy`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SixmCallbacks {
    /// `sizeof(sixm_callbacks)` as the host was built, so the struct can grow.
    pub struct_size: u32,
    pub user: *mut c_void,
    pub log: Option<SixmLogFn>,
    pub player_joined: Option<SixmJoinedFn>,
    pub player_left: Option<SixmLeftFn>,
    pub disconnected: Option<SixmDisconnectedFn>,
    pub native_exists: Option<SixmNativeExistsFn>,
    /// Null means no game is attached: scripts that call natives get an error.
    pub native_invoke: Option<SixmNativeInvokeFn>,
    /// One frame of another player's voice. Null: voice is not played.
    pub voice: Option<SixmVoiceFn>,
}

/// `audio` holds `length` bytes of encoded audio from player `from`, valid
/// only during the call. `seq` counts that player's frames and wraps.
pub type SixmVoiceFn =
    unsafe extern "C" fn(user: *mut c_void, from: u16, seq: u16, audio: *const u8, length: usize);

#[repr(C)]
pub struct SixmOptions {
    /// `sizeof(sixm_options)` as the host was built.
    pub struct_size: u32,
    /// Server port; 0 means the default (30120).
    pub port: u16,
    /// Non-zero: connect with TLS.
    pub secure: u8,
    /// Zero: do not run the server's client-side Lua.
    pub run_scripts: u8,
    /// Non-zero: let the server's scripts call natives (`InvokeNative`).
    pub allow_natives: u8,
    pub reserved: [u8; 3],
    /// Server address. Null means 127.0.0.1.
    pub host: *const c_char,
    /// Player name. Null means "Player".
    pub name: *const c_char,
    /// Free text identifying the host program, shown in the server's log. May be null.
    pub build: *const c_char,
}

/// Text for the host: valid UTF-8 with no interior NUL.
fn c_text(text: &str) -> CString {
    CString::new(text.replace('\0', " ")).unwrap_or_default()
}

/// # Safety
/// `pointer` is null or points at a NUL-terminated string.
unsafe fn text_arg(pointer: *const c_char) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    // SAFETY: guaranteed by the caller.
    Some(
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .to_string(),
    )
}

struct Shared {
    callbacks: SixmCallbacks,
    status: Cell<c_int>,
    error: RefCell<String>,
    client: RefCell<Option<Client>>,
}

impl Shared {
    fn log(&self, line: &str) {
        if let Some(log) = self.callbacks.log {
            let line = c_text(line);
            // SAFETY: the host promised a callable function for the lifetime of the client.
            unsafe { log(self.callbacks.user, line.as_ptr()) };
        }
    }

    fn client(&self) -> Option<Client> {
        self.client.borrow().clone().filter(Client::is_connected)
    }
}

impl ClientListener for Shared {
    fn print(&self, line: &str) {
        self.log(line);
    }

    fn player_joined(&self, id: u16, name: &str) {
        if let Some(joined) = self.callbacks.player_joined {
            let name = c_text(name);
            // SAFETY: as in `log`.
            unsafe { joined(self.callbacks.user, id, name.as_ptr()) };
        }
    }

    fn player_left(&self, id: u16, name: &str, reason: &str) {
        if let Some(left) = self.callbacks.player_left {
            let (name, reason) = (c_text(name), c_text(reason));
            // SAFETY: as in `log`.
            unsafe { left(self.callbacks.user, id, name.as_ptr(), reason.as_ptr()) };
        }
    }

    fn disconnected(&self, reason: &str) {
        self.status.set(SIXM_STATUS_DISCONNECTED);
        *self.error.borrow_mut() = reason.to_string();
        if let Some(disconnected) = self.callbacks.disconnected {
            let reason = c_text(reason);
            // SAFETY: as in `log`.
            unsafe { disconnected(self.callbacks.user, reason.as_ptr()) };
        }
    }

    fn voice(&self, from: u16, seq: u16, audio: &[u8]) {
        if let Some(voice) = self.callbacks.voice {
            // SAFETY: as in `log`; the slice outlives the call.
            unsafe { voice(self.callbacks.user, from, seq, audio.as_ptr(), audio.len()) };
        }
    }
}

/// Natives, served by the host's callbacks.
struct HostGame {
    callbacks: SixmCallbacks,
}

impl GameBridge for HostGame {
    fn native_exists(&self, id: u64) -> bool {
        match self.callbacks.native_exists {
            // SAFETY: the host promised a callable function for the lifetime of the client.
            Some(exists) => unsafe { exists(self.callbacks.user, id) != 0 },
            // A host that cannot say is assumed to try.
            None => true,
        }
    }

    fn invoke_native(&self, id: u64, args: &[u64], ret: &mut [u64]) -> Result<(), String> {
        let invoke = self
            .callbacks
            .native_invoke
            .ok_or("the host cannot call natives")?;
        // SAFETY: the host promised a callable function; every pointer is valid for the call
        // and the lengths are the slices' own.
        let code = unsafe {
            invoke(
                self.callbacks.user,
                id,
                args.as_ptr(),
                args.len() as u32,
                ret.as_mut_ptr(),
                ret.len() as u32,
            )
        };
        if code == SIXM_OK {
            Ok(())
        } else {
            Err(format!("the host could not call it (code {code})"))
        }
    }
}

/// One embedded client. Opaque to the host.
pub struct SixmClient {
    runtime: tokio::runtime::Runtime,
    local: tokio::task::LocalSet,
    shared: Rc<Shared>,
    pumping: Cell<bool>,
}

impl SixmClient {
    /// Let the runtime poll the network and run whatever is ready, without waiting.
    fn pump(&self) -> c_int {
        /// Clears the flag however the pump ends, a panic included.
        struct Pumping<'a>(&'a Cell<bool>);
        impl Drop for Pumping<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }

        if self.pumping.replace(true) {
            return SIXM_E_BUSY;
        }
        let _pumping = Pumping(&self.pumping);
        self.runtime.block_on(self.local.run_until(async {
            for _ in 0..PUMP_ROUNDS {
                tokio::task::yield_now().await;
            }
        }));
        self.shared.status.get()
    }
}

/// Run `body` so that a panic becomes `fallback` instead of unwinding into C.
fn guarded<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(fallback)
}

/// # Safety
/// `client` is null or a pointer from `sixm_client_create` that was not destroyed.
unsafe fn handle<'a>(client: *const SixmClient) -> Option<&'a SixmClient> {
    // SAFETY: guaranteed by the caller.
    unsafe { client.as_ref() }
}

fn json_args(text: Option<String>) -> Option<Vec<Json>> {
    match text {
        None => Some(Vec::new()),
        Some(text) if text.trim().is_empty() => Some(Vec::new()),
        Some(text) => match serde_json::from_str(&text).ok()? {
            Json::Array(items) => Some(items),
            _ => None,
        },
    }
}

#[no_mangle]
pub extern "C" fn sixm_abi_version() -> u32 {
    SIXM_ABI_VERSION
}

/// The library's version as static, NUL-terminated text.
#[no_mangle]
pub extern "C" fn sixm_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

/// Create a client and start connecting. Returns null when an argument is
/// unusable. The result of the connection shows in `sixm_client_status`.
///
/// # Safety
/// `options` and `callbacks` are null or point at structs whose `struct_size`
/// is set; their strings are NUL-terminated. The callbacks and their `user`
/// pointer must stay valid until `sixm_client_destroy` returns.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_create(
    options: *const SixmOptions,
    callbacks: *const SixmCallbacks,
) -> *mut SixmClient {
    guarded(std::ptr::null_mut(), || {
        // SAFETY: guaranteed by the caller.
        let (Some(options), callbacks) =
            (unsafe { options.as_ref() }, unsafe { callbacks.as_ref() })
        else {
            return std::ptr::null_mut();
        };
        if (options.struct_size as usize) < std::mem::size_of::<SixmOptions>()
            || callbacks
                .is_some_and(|c| (c.struct_size as usize) < std::mem::size_of::<SixmCallbacks>())
        {
            return std::ptr::null_mut();
        }
        let callbacks = callbacks.copied().unwrap_or(SixmCallbacks {
            struct_size: std::mem::size_of::<SixmCallbacks>() as u32,
            user: std::ptr::null_mut(),
            log: None,
            player_joined: None,
            player_left: None,
            disconnected: None,
            native_exists: None,
            native_invoke: None,
            voice: None,
        });

        let defaults = ClientOptions::default();
        // SAFETY: the strings are NUL-terminated per the contract.
        let (host, name, build) = unsafe {
            (
                text_arg(options.host),
                text_arg(options.name),
                text_arg(options.build),
            )
        };
        let client_options = ClientOptions {
            host: host.unwrap_or(defaults.host),
            port: if options.port == 0 {
                defaults.port
            } else {
                options.port
            },
            name: name.unwrap_or(defaults.name),
            build: match build {
                Some(build) => format!("{build} (sixm {})", env!("CARGO_PKG_VERSION")),
                None => format!("sixm-embed/{}", env!("CARGO_PKG_VERSION")),
            },
            secure: options.secure != 0,
            run_scripts: options.run_scripts != 0,
            allow_natives: options.allow_natives != 0,
        };

        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return std::ptr::null_mut();
        };
        let shared = Rc::new(Shared {
            callbacks,
            status: Cell::new(SIXM_STATUS_CONNECTING),
            error: RefCell::new(String::new()),
            client: RefCell::new(None),
        });
        let game: Option<Rc<dyn GameBridge>> = callbacks
            .native_invoke
            .is_some()
            .then(|| Rc::new(HostGame { callbacks }) as Rc<dyn GameBridge>);

        let local = tokio::task::LocalSet::new();
        let task_shared = shared.clone();
        local.spawn_local(async move {
            let listener: Rc<dyn ClientListener> = task_shared.clone();
            match Client::connect_with_game(client_options, listener, game).await {
                Ok(client) => {
                    // A server that drops the client at once has already reported it.
                    if task_shared.status.get() == SIXM_STATUS_CONNECTING {
                        task_shared.status.set(SIXM_STATUS_CONNECTED);
                    }
                    *task_shared.client.borrow_mut() = Some(client);
                }
                Err(reason) => {
                    task_shared.status.set(SIXM_STATUS_FAILED);
                    *task_shared.error.borrow_mut() = reason;
                }
            }
        });

        Box::into_raw(Box::new(SixmClient {
            runtime,
            local,
            shared,
            pumping: Cell::new(false),
        }))
    })
}

/// Do the client's work: network, timers, scripts, callbacks. Call it once
/// per frame. Returns the status (`SIXM_STATUS_*`) or a negative error.
///
/// # Safety
/// `client` is null or a live pointer from `sixm_client_create`.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_pump(client: *mut SixmClient) -> c_int {
    // SAFETY: guaranteed by the caller.
    let Some(client) = (unsafe { handle(client) }) else {
        return SIXM_E_INVALID_ARG;
    };
    guarded(SIXM_E_INTERNAL, || client.pump())
}

/// # Safety
/// `client` is null or a live pointer from `sixm_client_create`.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_status(client: *const SixmClient) -> c_int {
    // SAFETY: guaranteed by the caller.
    match unsafe { handle(client) } {
        Some(client) => client.shared.status.get(),
        None => SIXM_E_INVALID_ARG,
    }
}

/// Why the client is `FAILED` or `DISCONNECTED`. Copies at most `capacity`
/// bytes including the terminating NUL and returns the full length of the
/// text, so a result >= `capacity` means it was cut.
///
/// # Safety
/// `client` as above; `buffer` is null or valid for `capacity` bytes.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_last_error(
    client: *const SixmClient,
    buffer: *mut c_char,
    capacity: usize,
) -> usize {
    // SAFETY: guaranteed by the caller.
    let Some(client) = (unsafe { handle(client) }) else {
        return 0;
    };
    let error = client.shared.error.borrow();
    let bytes = error.as_bytes();
    if !buffer.is_null() && capacity > 0 {
        let count = bytes.len().min(capacity - 1);
        // SAFETY: `buffer` holds `capacity` bytes and `count + 1 <= capacity`.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.cast::<u8>(), count);
            *buffer.add(count) = 0;
        }
    }
    bytes.len()
}

/// The id the server gave this player, or 0 while not connected.
///
/// # Safety
/// `client` is null or a live pointer from `sixm_client_create`.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_local_id(client: *const SixmClient) -> u16 {
    // SAFETY: guaranteed by the caller.
    unsafe { handle(client) }
        .and_then(|c| c.shared.client())
        .map_or(0, |c| c.id())
}

/// Round trip to the server in milliseconds, or -1 when unknown.
///
/// # Safety
/// `client` is null or a live pointer from `sixm_client_create`.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_ping(client: *const SixmClient) -> i32 {
    // SAFETY: guaranteed by the caller.
    unsafe { handle(client) }
        .and_then(|c| c.shared.client())
        .map_or(-1, |c| c.ping())
}

/// How far voices carry on the server, in metres; 0 while not connected and
/// when the server relays no voice.
///
/// # Safety
/// `client` is null or a live pointer from `sixm_client_create`.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_voice_range(client: *const SixmClient) -> f32 {
    // SAFETY: guaranteed by the caller.
    unsafe { handle(client) }
        .and_then(|c| c.shared.client())
        .and_then(|c| c.voice_range())
        .unwrap_or(0.0)
}

/// Send `length` bytes of encoded audio as the local player's voice. The
/// server passes them to the players within voice range, unchanged.
/// `SIXM_E_INVALID_ARG` for no audio or more than 1024 bytes;
/// `SIXM_E_NOT_CONNECTED` also when the server relays no voice.
///
/// # Safety
/// `client` as above; `audio` is null or points at `length` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_send_voice(
    client: *mut SixmClient,
    audio: *const u8,
    length: usize,
) -> c_int {
    guarded(SIXM_E_INTERNAL, || {
        // SAFETY: guaranteed by the caller.
        let Some(handle) = (unsafe { handle(client) }) else {
            return SIXM_E_INVALID_ARG;
        };
        if audio.is_null() || length == 0 || length > sixm_protocol::MAX_VOICE_PAYLOAD {
            return SIXM_E_INVALID_ARG;
        }
        // SAFETY: `audio` points at `length` readable bytes per the contract.
        let audio = unsafe { std::slice::from_raw_parts(audio, length) };
        match handle.shared.client() {
            Some(client) if client.send_voice(audio) => SIXM_OK,
            _ => SIXM_E_NOT_CONNECTED,
        }
    })
}

/// Tell the client where the local player is. It is sent on the next tick,
/// and only when it changed. A state holding NaN or infinity is refused.
///
/// # Safety
/// `client` as above; `state` is null or points at a `sixm_entity_state`.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_set_state(
    client: *mut SixmClient,
    state: *const SixmEntityState,
) -> c_int {
    // SAFETY: guaranteed by the caller.
    let (Some(client), Some(state)) = (unsafe { handle(client) }, unsafe { state.as_ref() }) else {
        return SIXM_E_INVALID_ARG;
    };
    let Some(connection) = client.shared.client() else {
        return SIXM_E_NOT_CONNECTED;
    };
    let state = EntityState {
        x: state.x,
        y: state.y,
        z: state.z,
        heading: state.heading,
        vx: state.vx,
        vy: state.vy,
        vz: state.vz,
        model: state.model,
        flags: state.flags as u16,
    };
    if !state.is_sane() {
        return SIXM_E_INVALID_ARG;
    }
    connection.set_state(state);
    SIXM_OK
}

/// Copy the other players into `out` (up to `capacity` entries) and return
/// how many there are in total, which may be more than `capacity`.
///
/// # Safety
/// `client` as above; `out` is null or valid for `capacity` entries.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_players(
    client: *const SixmClient,
    out: *mut SixmPlayer,
    capacity: usize,
) -> usize {
    // SAFETY: guaranteed by the caller.
    let Some(connection) = unsafe { handle(client) }.and_then(|c| c.shared.client()) else {
        return 0;
    };
    let players = connection.players();
    if !out.is_null() {
        for (index, player) in players.iter().take(capacity).enumerate() {
            let state = player.state.unwrap_or_default();
            let mut name = [0 as c_char; 64];
            // Cut on a character boundary so the host always gets valid UTF-8.
            let mut end = player.name.len().min(name.len() - 1);
            while !player.name.is_char_boundary(end) {
                end -= 1;
            }
            for (slot, byte) in name.iter_mut().zip(&player.name.as_bytes()[..end]) {
                *slot = *byte as c_char;
            }
            let entry = SixmPlayer {
                id: player.id,
                streamed: u8::from(player.state.is_some()),
                reserved: [0; 5],
                state: SixmEntityState {
                    x: state.x,
                    y: state.y,
                    z: state.z,
                    heading: state.heading,
                    vx: state.vx,
                    vy: state.vy,
                    vz: state.vz,
                    flags: u32::from(state.flags),
                    model: state.model,
                },
                name,
            };
            // SAFETY: `index < capacity` and `out` holds `capacity` entries.
            unsafe { out.add(index).write(entry) };
        }
    }
    players.len()
}

/// Shared body of the two event functions.
///
/// # Safety
/// `client` as above; `event` and `args_json` are null or NUL-terminated.
unsafe fn event(
    client: *mut SixmClient,
    event: *const c_char,
    args_json: *const c_char,
    deliver: impl FnOnce(&Client, &str, Vec<Json>),
) -> c_int {
    // SAFETY: guaranteed by the caller.
    let (Some(client), Some(name)) = (unsafe { handle(client) }, unsafe { text_arg(event) }) else {
        return SIXM_E_INVALID_ARG;
    };
    // SAFETY: guaranteed by the caller.
    let Some(args) = json_args(unsafe { text_arg(args_json) }) else {
        return SIXM_E_INVALID_ARG;
    };
    let Some(connection) = client.shared.client() else {
        return SIXM_E_NOT_CONNECTED;
    };
    guarded(SIXM_E_INTERNAL, || {
        deliver(&connection, &name, args);
        SIXM_OK
    })
}

/// Send an event to the server, like Lua's `TriggerServerEvent`. `args_json`
/// is a JSON array (`"[1, \"two\"]"`) or null for no arguments.
///
/// # Safety
/// `client` as above; the strings are null or NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_emit(
    client: *mut SixmClient,
    event_name: *const c_char,
    args_json: *const c_char,
) -> c_int {
    // SAFETY: guaranteed by the caller.
    unsafe {
        event(client, event_name, args_json, |c, name, args| {
            c.emit_net(name, args)
        })
    }
}

/// Deliver an event to the client-side scripts, like Lua's `TriggerEvent`.
/// This is how a host tells scripts about the game (a key press, a spawn).
///
/// # Safety
/// `client` as above; the strings are null or NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_trigger(
    client: *mut SixmClient,
    event_name: *const c_char,
    args_json: *const c_char,
) -> c_int {
    // SAFETY: guaranteed by the caller.
    unsafe {
        event(client, event_name, args_json, |c, name, args| {
            c.trigger_event(name, &args, 0, false);
        })
    }
}

/// Run a command line, as if the player typed it.
///
/// # Safety
/// `client` as above; `line` is null or NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_command(
    client: *mut SixmClient,
    line: *const c_char,
) -> c_int {
    // SAFETY: guaranteed by the caller.
    let (Some(client), Some(line)) = (unsafe { handle(client) }, unsafe { text_arg(line) }) else {
        return SIXM_E_INVALID_ARG;
    };
    let Some(connection) = client.shared.client() else {
        return SIXM_E_NOT_CONNECTED;
    };
    guarded(SIXM_E_INTERNAL, || {
        connection.execute_command(&line);
        SIXM_OK
    })
}

/// Leave the server. The status turns `DISCONNECTED` during a later pump.
///
/// # Safety
/// `client` as above; `reason` is null or NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_disconnect(client: *mut SixmClient, reason: *const c_char) {
    // SAFETY: guaranteed by the caller.
    let Some(client) = (unsafe { handle(client) }) else {
        return;
    };
    // SAFETY: guaranteed by the caller.
    let reason = unsafe { text_arg(reason) }.unwrap_or_else(|| "Quit.".to_string());
    if let Some(connection) = client.shared.client() {
        connection.disconnect(&reason);
    }
}

/// Disconnect if needed and free the client. Callbacks may run during this
/// call and never after it. Must not be called from inside a callback.
///
/// # Safety
/// `client` is null or a live pointer from `sixm_client_create`; it is dead afterwards.
#[no_mangle]
pub unsafe extern "C" fn sixm_client_destroy(client: *mut SixmClient) {
    if client.is_null() {
        return;
    }
    // SAFETY: the pointer came from `Box::into_raw` in `sixm_client_create`.
    let client = unsafe { Box::from_raw(client) };
    if client.pumping.get() {
        // Destroying from inside a callback would free the stack it runs on. Leak instead.
        std::mem::forget(client);
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(connection) = client.shared.client() {
            connection.disconnect("Quit.");
            // Give the close frame a chance to leave.
            for _ in 0..8 {
                client.pump();
                if client.shared.status.get() != SIXM_STATUS_CONNECTED {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        drop(client);
    }));
}
