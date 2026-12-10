//! The C interface, driven the way a host inside the game drives it: create,
//! pump once per frame, feed the local state, serve native calls. The server
//! is a real one on another thread.

use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use sixm::*;
use sixm_server::app::{App, AppOptions};
use sixm_server::logger::Logger;

const CLIENT_LUA: &str = r#"
-- 0x10 and 0x11 are ids the test's host understands; SixM gives them no meaning.
RegisterNetEvent('bridge:go')
AddEventHandler('bridge:go', function()
  print('attached', IsGameAttached(), DoesNativeExist(0x10))
  local ped = InvokeNative(0x10, { returns = 'entity' })
  local pos = InvokeNative(0x11, { args = { 'entity', 'bool' }, returns = 'vector3' }, ped, true)
  print('coords', pos.x, pos.y, pos.z)
  print('denied', pcall(InvokeNative, 0x12, { args = { 'entity' }, returns = 'int32' }, ped))
  TriggerServerEvent('bridge:report', pos.x)
end)
RegisterNetEvent('bridge:echo')
AddEventHandler('bridge:echo', function(x) print('got', x) end)
AddEventHandler('host:key', function(key, down)
  print('key', key, down)
end)
RegisterCommand('where', function() print('here') end)
"#;

const SERVER_LUA: &str = r#"
RegisterNetEvent('bridge:report')
AddEventHandler('bridge:report', function(x)
  TriggerClientEvent('bridge:echo', source, x)
end)
RegisterNetEvent('bridge:start')
AddEventHandler('bridge:start', function()
  TriggerClientEvent('bridge:go', source)
end)
RegisterNetEvent('bridge:whoami')
AddEventHandler('bridge:whoami', function()
  local ids = GetPlayerIdentifiers(source)
  TriggerClientEvent('bridge:echo', source, ids[#ids])
end)
RegisterCommand('makecar', function(source)
  local p = GetPlayerCoords(source)
  CreateVehicle(42, p.x + 2.0, p.y, p.z, 0.0)
end, false)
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
        let dir = std::env::temp_dir().join(format!("sixm-ffi-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bridge = dir.join("resources/bridge");
        std::fs::create_dir_all(&bridge).unwrap();
        std::fs::write(
            bridge.join("manifest.lua"),
            "name 'bridge'\nserver_script 'server.lua'\nclient_script 'client.lua'\n",
        )
        .unwrap();
        std::fs::write(bridge.join("server.lua"), SERVER_LUA).unwrap();
        std::fs::write(bridge.join("client.lua"), CLIENT_LUA).unwrap();
        let config = dir.join("server.cfg");
        std::fs::write(
            &config,
            "sv_hostname \"FFI Test\"\nsv_maxclients 8\nsv_tickrate 60\nsv_streamdistance 100\n\
             endpoint_add_tcp \"127.0.0.1:0\"\nensure bridge\n",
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

/// What the host side saw through the callbacks.
#[derive(Default)]
struct Host {
    lines: RefCell<Vec<String>>,
    joined: RefCell<Vec<(u16, String)>>,
    left: RefCell<Vec<(u16, String)>>,
    disconnected: RefCell<Vec<String>>,
    natives: RefCell<Vec<(u64, Vec<u64>)>>,
    owned: RefCell<Vec<u16>>,
    disowned: RefCell<Vec<u16>>,
    seated: RefCell<Vec<(u16, u8)>>,
    refused: RefCell<Vec<String>>,
}

unsafe fn text(pointer: *const c_char) -> String {
    CStr::from_ptr(pointer).to_string_lossy().to_string()
}

unsafe extern "C" fn on_log(user: *mut c_void, line: *const c_char) {
    (*(user as *const Host)).lines.borrow_mut().push(text(line));
}

unsafe extern "C" fn on_joined(user: *mut c_void, id: u16, name: *const c_char) {
    (*(user as *const Host))
        .joined
        .borrow_mut()
        .push((id, text(name)));
}

unsafe extern "C" fn on_left(
    user: *mut c_void,
    id: u16,
    name: *const c_char,
    _reason: *const c_char,
) {
    (*(user as *const Host))
        .left
        .borrow_mut()
        .push((id, text(name)));
}

unsafe extern "C" fn on_disconnected(user: *mut c_void, reason: *const c_char) {
    (*(user as *const Host))
        .disconnected
        .borrow_mut()
        .push(text(reason));
}

unsafe extern "C" fn on_owned(user: *mut c_void, id: u16) {
    (*(user as *const Host)).owned.borrow_mut().push(id);
}

unsafe extern "C" fn on_disowned(user: *mut c_void, id: u16) {
    (*(user as *const Host)).disowned.borrow_mut().push(id);
}

unsafe extern "C" fn on_seated(user: *mut c_void, vehicle: u16, seat: u8) {
    (*(user as *const Host))
        .seated
        .borrow_mut()
        .push((vehicle, seat));
}

unsafe extern "C" fn on_seat_refused(
    user: *mut c_void,
    _vehicle: u16,
    _seat: u8,
    reason: *const c_char,
) {
    (*(user as *const Host))
        .refused
        .borrow_mut()
        .push(text(reason));
}

unsafe extern "C" fn native_exists(_user: *mut c_void, id: u64) -> c_int {
    c_int::from(id == 0x10 || id == 0x11)
}

unsafe extern "C" fn native_invoke(
    user: *mut c_void,
    id: u64,
    args: *const u64,
    argc: u32,
    ret: *mut u64,
    retc: u32,
) -> c_int {
    let args = std::slice::from_raw_parts(args, argc as usize).to_vec();
    let ret = std::slice::from_raw_parts_mut(ret, retc as usize);
    (*(user as *const Host))
        .natives
        .borrow_mut()
        .push((id, args));
    let f = |value: f32| u64::from(value.to_bits());
    match id {
        0x10 => ret.copy_from_slice(&[0xAAAA, 0xBBBB]),
        0x11 => ret.copy_from_slice(&[f(12.5) | f(-3.0) << 32, f(40.0)]),
        _ => return -7,
    }
    SIXM_OK
}

fn callbacks(host: &Host, with_game: bool) -> SixmCallbacks {
    SixmCallbacks {
        struct_size: std::mem::size_of::<SixmCallbacks>() as u32,
        user: host as *const Host as *mut c_void,
        log: Some(on_log),
        player_joined: Some(on_joined),
        player_left: Some(on_left),
        disconnected: Some(on_disconnected),
        native_exists: with_game.then_some(native_exists as SixmNativeExistsFn),
        native_invoke: with_game.then_some(native_invoke as SixmNativeInvokeFn),
        vehicle_owned: Some(on_owned),
        vehicle_disowned: Some(on_disowned),
        seated: Some(on_seated),
        seat_refused: Some(on_seat_refused),
        voice: None,
    }
}

/// A created client plus the strings its options point at.
struct Embedded {
    client: *mut SixmClient,
}

impl Embedded {
    fn create(port: u16, name: &str, host: &Host, with_game: bool) -> Embedded {
        let client = Embedded::try_create(port, name, host, with_game, None);
        assert!(!client.is_null());
        Embedded { client }
    }

    fn try_create(
        port: u16,
        name: &str,
        host: &Host,
        with_game: bool,
        key_file: Option<&CStr>,
    ) -> *mut SixmClient {
        let address = CString::new("127.0.0.1").unwrap();
        let name = CString::new(name).unwrap();
        let build = CString::new("embed-test").unwrap();
        let options = SixmOptions {
            struct_size: std::mem::size_of::<SixmOptions>() as u32,
            port,
            secure: 0,
            run_scripts: 1,
            allow_natives: u8::from(with_game),
            reserved: [0; 3],
            host: address.as_ptr(),
            name: name.as_ptr(),
            build: build.as_ptr(),
            key_file: key_file.map_or(std::ptr::null(), CStr::as_ptr),
        };
        // The options are copied during the call, so the strings may go afterwards.
        unsafe { sixm_client_create(&options, &callbacks(host, with_game)) }
    }

    /// Pump like a game loop until `done`, failing after three seconds.
    fn pump_until(&self, what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            unsafe { sixm_client_pump(self.client) };
            if done() {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn status(&self) -> c_int {
        unsafe { sixm_client_status(self.client) }
    }

    fn connect(&self) {
        self.pump_until("the connection", || self.status() != SIXM_STATUS_CONNECTING);
        assert_eq!(self.status(), SIXM_STATUS_CONNECTED, "{}", self.error());
    }

    fn error(&self) -> String {
        let mut buffer = [0 as c_char; 256];
        unsafe {
            sixm_client_last_error(self.client, buffer.as_mut_ptr(), buffer.len());
            text(buffer.as_ptr())
        }
    }

    fn players(&self) -> Vec<SixmPlayer> {
        let mut out = vec![unsafe { std::mem::zeroed::<SixmPlayer>() }; 8];
        let total = unsafe { sixm_client_players(self.client, out.as_mut_ptr(), out.len()) };
        out.truncate(total);
        out
    }

    fn vehicles(&self) -> Vec<SixmVehicle> {
        let mut out = vec![SixmVehicle::default(); 8];
        let total = unsafe { sixm_client_vehicles(self.client, out.as_mut_ptr(), out.len()) };
        out.truncate(total);
        out
    }

    fn command(&self, line: &str) -> c_int {
        let line = CString::new(line).unwrap();
        unsafe { sixm_client_command(self.client, line.as_ptr()) }
    }

    fn emit(&self, event: &str, args: &str) -> c_int {
        let (event, args) = (CString::new(event).unwrap(), CString::new(args).unwrap());
        unsafe { sixm_client_emit(self.client, event.as_ptr(), args.as_ptr()) }
    }
}

impl Drop for Embedded {
    fn drop(&mut self) {
        unsafe { sixm_client_destroy(self.client) };
    }
}

fn has(lines: &RefCell<Vec<String>>, needle: &str) -> bool {
    lines.borrow().iter().any(|l| l.contains(needle))
}

#[test]
fn the_interface_reports_its_version() {
    assert_eq!(sixm_abi_version(), SIXM_ABI_VERSION);
    let version = unsafe { text(sixm_version()) };
    assert_eq!(version, env!("CARGO_PKG_VERSION"));
}

#[test]
fn scripts_call_natives_through_the_host() {
    let server = Server::start("natives");
    let host = Host::default();
    let embedded = Embedded::create(server.port, "InGame", &host, true);
    embedded.connect();
    assert_ne!(unsafe { sixm_client_local_id(embedded.client) }, 0);

    assert_eq!(embedded.emit("bridge:start", "[]"), SIXM_OK);
    embedded.pump_until("the server's answer", || has(&host.lines, "got\t12.5"));

    let lines = host.lines.borrow();
    assert!(
        lines.iter().any(|l| l == "[bridge] attached\ttrue\ttrue"),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l == "[bridge] coords\t12.5\t-3.0\t40.0"),
        "{lines:?}"
    );
    // The host refused id 0x12 with code -7; the script sees an error, not a crash.
    assert!(
        lines
            .iter()
            .any(|l| l.contains("denied\tfalse") && l.contains("code -7")),
        "{lines:?}"
    );
    let natives = host.natives.borrow();
    assert_eq!(natives[0], (0x10, vec![]));
    assert_eq!(natives[1], (0x11, vec![0xAAAA, 0xBBBB, 1]));
    assert_eq!(natives[2], (0x12, vec![0xAAAA, 0xBBBB]));
}

#[test]
fn state_goes_out_and_other_players_come_in() {
    let server = Server::start("state");
    let (host_a, host_b) = (Host::default(), Host::default());
    let a = Embedded::create(server.port, "Alice", &host_a, false);
    a.connect();
    let b = Embedded::create(server.port, "Bob", &host_b, false);
    b.connect();

    let state = SixmEntityState {
        x: 10.0,
        y: 20.0,
        z: 30.0,
        heading: 90.0,
        vx: 1.0,
        flags: 0x10,
        model: 0xA10B_B1F7_EDA7_D841,
        ..Default::default()
    };
    assert_eq!(unsafe { sixm_client_set_state(a.client, &state) }, SIXM_OK);
    let near = SixmEntityState {
        x: 12.0,
        y: 20.0,
        z: 30.0,
        ..Default::default()
    };
    assert_eq!(unsafe { sixm_client_set_state(b.client, &near) }, SIXM_OK);
    let bad = SixmEntityState {
        x: f32::NAN,
        ..Default::default()
    };
    assert_eq!(
        unsafe { sixm_client_set_state(a.client, &bad) },
        SIXM_E_INVALID_ARG
    );

    // Alice's first state, sent as she connected, may reach Bob before the one
    // set above: wait for that one, not for her first appearance.
    b.pump_until("Alice's state to be streamed to Bob", || {
        unsafe { sixm_client_pump(a.client) };
        b.players()
            .first()
            .is_some_and(|p| p.streamed == 1 && p.state == state)
    });
    let seen = b.players();
    assert_eq!(seen.len(), 1);
    assert_eq!(unsafe { text(seen[0].name.as_ptr()) }, "Alice");
    assert_eq!(seen[0].state, state);
    // Alice joined first, so she was told about Bob; Bob learned of Alice from the welcome.
    a.pump_until("the join callback", || !host_a.joined.borrow().is_empty());
    assert_eq!(host_a.joined.borrow()[0].1, "Bob");

    // Asking with no room still reports how many there are.
    assert_eq!(
        unsafe { sixm_client_players(b.client, std::ptr::null_mut(), 0) },
        1
    );

    drop(b);
    a.pump_until("the leave callback", || !host_a.left.borrow().is_empty());
    assert_eq!(host_a.left.borrow()[0].1, "Bob");
}

#[test]
fn events_and_commands_reach_the_scripts_without_a_game() {
    let server = Server::start("events");
    let host = Host::default();
    let embedded = Embedded::create(server.port, "Headless", &host, false);
    embedded.connect();

    let (event, args) = (
        CString::new("host:key").unwrap(),
        CString::new(r#"["F4", true]"#).unwrap(),
    );
    assert_eq!(
        unsafe { sixm_client_trigger(embedded.client, event.as_ptr(), args.as_ptr()) },
        SIXM_OK
    );
    assert!(has(&host.lines, "key\tF4\ttrue"));

    let line = CString::new("where").unwrap();
    assert_eq!(
        unsafe { sixm_client_command(embedded.client, line.as_ptr()) },
        SIXM_OK
    );
    assert!(has(&host.lines, "[bridge] here"));

    // Arguments must be a JSON array.
    let not_a_list = CString::new("{}").unwrap();
    assert_eq!(
        unsafe { sixm_client_trigger(embedded.client, event.as_ptr(), not_a_list.as_ptr()) },
        SIXM_E_INVALID_ARG
    );

    // With no native callback the scripts are told there is no game.
    assert_eq!(embedded.emit("bridge:start", "[]"), SIXM_OK);
    embedded.pump_until("the script error", || {
        has(&host.lines, "no game is attached")
    });
    assert!(has(&host.lines, "attached\tfalse\tfalse"));

    let reason = CString::new("Bye.").unwrap();
    unsafe { sixm_client_disconnect(embedded.client, reason.as_ptr()) };
    embedded.pump_until("the disconnect", || {
        embedded.status() == SIXM_STATUS_DISCONNECTED
    });
    assert_eq!(*host.disconnected.borrow(), vec!["Bye.".to_string()]);
    assert_eq!(embedded.error(), "Bye.");
    assert_eq!(embedded.emit("bridge:start", "[]"), SIXM_E_NOT_CONNECTED);
}

#[test]
fn a_server_that_is_not_there_fails_without_blocking() {
    // Bind and drop a listener to get a port nothing listens on.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let host = Host::default();
    let started = Instant::now();
    let embedded = Embedded::create(port, "Nobody", &host, false);
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "create must not wait for the network"
    );
    assert_eq!(embedded.status(), SIXM_STATUS_CONNECTING);
    let deadline = Instant::now() + Duration::from_secs(15);
    while embedded.status() == SIXM_STATUS_CONNECTING {
        let before = Instant::now();
        unsafe { sixm_client_pump(embedded.client) };
        assert!(
            before.elapsed() < Duration::from_millis(250),
            "pump must not wait for the network"
        );
        assert!(Instant::now() < deadline, "the failure never surfaced");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(embedded.status(), SIXM_STATUS_FAILED);
    assert!(!embedded.error().is_empty());
    assert_eq!(embedded.players().len(), 0);
}

#[test]
fn bad_arguments_are_refused() {
    unsafe {
        assert!(sixm_client_create(std::ptr::null(), std::ptr::null()).is_null());
        let mut options: SixmOptions = std::mem::zeroed();
        // struct_size 0: built against something smaller than this library knows.
        assert!(sixm_client_create(&options, std::ptr::null()).is_null());
        options.struct_size = std::mem::size_of::<SixmOptions>() as u32;
        let callbacks: SixmCallbacks = std::mem::zeroed();
        assert!(sixm_client_create(&options, &callbacks).is_null());

        assert_eq!(sixm_client_pump(std::ptr::null_mut()), SIXM_E_INVALID_ARG);
        assert_eq!(sixm_client_status(std::ptr::null()), SIXM_E_INVALID_ARG);
        assert_eq!(sixm_client_local_id(std::ptr::null()), 0);
        assert_eq!(sixm_client_ping(std::ptr::null()), -1);
        sixm_client_destroy(std::ptr::null_mut());
    }
}

#[test]
fn a_host_drives_the_vehicle_it_owns_and_takes_its_seat() {
    let server = Server::start("vehicles");
    let (host_a, host_b) = (Host::default(), Host::default());
    let a = Embedded::create(server.port, "Alice", &host_a, false);
    a.connect();
    let b = Embedded::create(server.port, "Bob", &host_b, false);
    b.connect();
    let at = |x: f32| SixmEntityState {
        x,
        ..Default::default()
    };
    assert_eq!(
        unsafe { sixm_client_set_state(a.client, &at(0.0)) },
        SIXM_OK
    );
    assert_eq!(
        unsafe { sixm_client_set_state(b.client, &at(10.0)) },
        SIXM_OK
    );
    let both = |done: &dyn Fn() -> bool| {
        a.pump_until("both clients", || {
            unsafe { sixm_client_pump(b.client) };
            done()
        })
    };
    both(&|| !b.players().is_empty() && b.players()[0].streamed == 1);

    // A car beside Alice: hers to simulate.
    assert_eq!(a.command("makecar"), SIXM_OK);
    both(&|| a.vehicles().first().is_some_and(|v| v.owned == 1));
    let car = a.vehicles()[0];
    assert_eq!(host_a.owned.borrow().as_slice(), [car.id]);
    assert_eq!((car.state.x, car.state.model), (2.0, 42));

    // Alice's game moves it; Bob sees it moved, and cannot move it himself.
    let moved = SixmVehicleState {
        x: 3.0,
        yaw: 45.0,
        ..car.state
    };
    assert_eq!(
        unsafe { sixm_client_set_vehicle_state(a.client, car.id, &moved) },
        SIXM_OK
    );
    both(&|| {
        b.vehicles()
            .first()
            .is_some_and(|v| v.state.x == 3.0 && v.owned == 0)
    });
    assert_eq!(
        unsafe { sixm_client_set_vehicle_state(b.client, car.id, &moved) },
        SIXM_E_NOT_OWNED
    );
    let bad = SixmVehicleState {
        y: f32::NAN,
        ..moved
    };
    assert_eq!(
        unsafe { sixm_client_set_vehicle_state(a.client, car.id, &bad) },
        SIXM_E_INVALID_ARG
    );

    // Alice takes the wheel; Bob sees her in it, and cannot have her seat.
    assert_eq!(
        unsafe { sixm_client_enter_vehicle(a.client, car.id, 0) },
        SIXM_OK
    );
    both(&|| host_a.seated.borrow().contains(&(car.id, 0)));
    let (mut vehicle, mut seat) = (0u16, 9u8);
    assert_eq!(
        unsafe { sixm_client_seat(a.client, &mut vehicle, &mut seat) },
        1
    );
    assert_eq!((vehicle, seat), (car.id, 0));
    both(&|| {
        b.players()
            .first()
            .is_some_and(|p| (p.vehicle, p.seat) == (car.id, 0))
    });
    assert_eq!(
        unsafe { sixm_client_enter_vehicle(b.client, car.id, 0) },
        SIXM_OK
    );
    both(&|| {
        host_b
            .refused
            .borrow()
            .iter()
            .any(|r| r == "too far" || r == "seat taken")
    });

    assert_eq!(unsafe { sixm_client_leave_vehicle(a.client) }, SIXM_OK);
    both(&|| host_a.seated.borrow().contains(&(0, 0)));
    assert_eq!(
        unsafe { sixm_client_seat(a.client, std::ptr::null_mut(), std::ptr::null_mut()) },
        0
    );
    assert_eq!(
        unsafe { sixm_client_enter_vehicle(a.client, 0, 0) },
        SIXM_E_INVALID_ARG
    );
}

#[test]
fn a_host_built_before_the_vehicle_callbacks_still_connects() {
    let server = Server::start("old-host");
    let host = Host::default();
    // The struct as ABI 2 first had it: no vehicle or seat callbacks.
    let old_size = std::mem::offset_of!(SixmCallbacks, vehicle_owned) as u32;
    let mut callbacks = callbacks(&host, false);
    callbacks.struct_size = old_size;
    // Whatever lies past the old size is not read.
    callbacks.vehicle_owned = None;
    let address = CString::new("127.0.0.1").unwrap();
    let name = CString::new("Old").unwrap();
    let options = SixmOptions {
        struct_size: std::mem::size_of::<SixmOptions>() as u32,
        port: server.port,
        secure: 0,
        run_scripts: 1,
        allow_natives: 0,
        reserved: [0; 3],
        host: address.as_ptr(),
        name: name.as_ptr(),
        build: std::ptr::null(),
        key_file: std::ptr::null(),
    };
    let client = unsafe { sixm_client_create(&options, &callbacks) };
    assert!(!client.is_null());
    let old = Embedded { client };
    old.connect();
    // Smaller than ABI 2 ever was: refused.
    callbacks.struct_size = old_size - 8;
    assert!(unsafe { sixm_client_create(&options, &callbacks) }.is_null());
}

/// The `key:` identifier the server gives this client, as its scripts see it.
fn server_side_key(embedded: &Embedded, host: &Host) -> String {
    assert_eq!(embedded.emit("bridge:whoami", "[]"), SIXM_OK);
    embedded.pump_until("the identifier", || has(&host.lines, "got	key:"));
    let lines = host.lines.borrow();
    let line = lines.iter().find(|l| l.contains("got	key:")).unwrap();
    line[line.find("key:").unwrap()..].trim().to_string()
}

#[test]
fn a_key_file_gives_the_player_the_same_key_each_time() {
    let server = Server::start("key");
    let dir = std::env::temp_dir().join(format!("sixm-ffi-key-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("player.key");
    let key_file = CString::new(path.to_str().unwrap()).unwrap();

    let mut seen = Vec::new();
    for run in 0..2 {
        let host = Host::default();
        let client = Embedded::try_create(server.port, "Keyed", &host, false, Some(&key_file));
        assert!(!client.is_null(), "run {run}");
        let embedded = Embedded { client };
        embedded.connect();
        seen.push(server_side_key(&embedded, &host));
    }
    assert_eq!(
        seen[0], seen[1],
        "the second run read the key the first one made"
    );
    assert_eq!(seen[0].len(), 4 + 64);
    assert_eq!(std::fs::read_to_string(&path).unwrap().trim().len(), 64);

    // A file that holds something else is refused, and kept as it was.
    std::fs::write(&path, "not a key").unwrap();
    let host = Host::default();
    assert!(Embedded::try_create(server.port, "Keyed", &host, false, Some(&key_file)).is_null());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "not a key");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_host_built_before_the_key_file_still_connects_and_has_no_key() {
    let server = Server::start("old-options");
    let host = Host::default();
    let address = CString::new("127.0.0.1").unwrap();
    let name = CString::new("Old").unwrap();
    let options = SixmOptions {
        struct_size: std::mem::offset_of!(SixmOptions, key_file) as u32,
        port: server.port,
        secure: 0,
        run_scripts: 1,
        allow_natives: 0,
        reserved: [0; 3],
        host: address.as_ptr(),
        name: name.as_ptr(),
        build: std::ptr::null(),
        // Past the old struct_size: never read.
        key_file: c"/nowhere/that/exists/player.key".as_ptr(),
    };
    let client = unsafe { sixm_client_create(&options, &callbacks(&host, false)) };
    assert!(!client.is_null());
    let old = Embedded { client };
    old.connect();
    assert_eq!(old.emit("bridge:whoami", "[]"), SIXM_OK);
    old.pump_until("the identifier", || has(&host.lines, "got	ip:"));
}

#[test]
fn the_structs_have_the_layout_the_header_documents() {
    use std::mem::{offset_of, size_of};
    // sixm_player: the vehicle and seat took reserved bytes; the size did not change.
    assert_eq!(size_of::<SixmPlayer>(), 8 + 40 + 64);
    assert_eq!(
        (
            offset_of!(SixmPlayer, seat),
            offset_of!(SixmPlayer, vehicle)
        ),
        (3, 4)
    );
    assert_eq!(offset_of!(SixmPlayer, state), 8);
    // sixm_vehicle_state is 64 bytes; sixm_vehicle puts it after 8.
    assert_eq!(size_of::<SixmVehicleState>(), 64);
    assert_eq!(offset_of!(SixmVehicleState, model), 56);
    assert_eq!(size_of::<SixmVehicle>(), 72);
    assert_eq!(offset_of!(SixmVehicle, state), 8);
}
