//! Client-side natives against a stand-in for the game.

use std::cell::RefCell;
use std::ffi::{c_char, CStr};
use std::rc::Rc;

use serde_json::Value as Json;
use sixm_client::game::{self, GameBridge};
use sixm_lua::{Host, LuaRuntime, Side};

/// Collects what scripts print and the errors nobody caught.
#[derive(Default)]
struct Output {
    lines: RefCell<Vec<String>>,
    errors: RefCell<Vec<String>>,
}

impl Host for Output {
    fn print(&self, line: &str) {
        self.lines.borrow_mut().push(line.to_string());
    }
    fn error(&self, _context: &str, message: &str) {
        self.errors.borrow_mut().push(message.to_string());
    }
    fn trigger_event(&self, _name: &str, _args: Vec<Json>) {}
    fn call_export(
        &self,
        _resource: &str,
        _export: &str,
        _args: Vec<Json>,
    ) -> Result<Json, String> {
        Err("no exports here".to_string())
    }
    fn now_ms(&self) -> f64 {
        0.0
    }
}

/// One recorded call: id, name, argument cells.
type Call = (u64, Option<String>, Vec<u64>);

/// A game that knows a handful of natives and records every call.
#[derive(Default)]
struct FakeGame {
    calls: RefCell<Vec<Call>>,
    /// What string arguments pointed at, read during the call.
    strings: RefCell<Vec<String>>,
}

const PLAYER: (u64, u64) = (0x1111_2222_3333_4444, 0x5555_6666_7777_8888);

fn f(value: f32) -> u64 {
    u64::from(value.to_bits())
}

impl GameBridge for FakeGame {
    fn native_exists(&self, _hash: u64, name: Option<&str>) -> bool {
        name != Some("GET_ENTITY_HEADING")
    }

    fn invoke_native(
        &self,
        hash: u64,
        name: Option<&str>,
        args: &[u64],
        ret: &mut [u64],
    ) -> Result<(), String> {
        self.calls
            .borrow_mut()
            .push((hash, name.map(str::to_string), args.to_vec()));
        match name {
            Some("PLAYER_PED_ID") => ret.copy_from_slice(&[PLAYER.0, PLAYER.1]),
            Some("GET_ENTITY_COORDS") => {
                ret.copy_from_slice(&[f(100.5) | f(-20.25) << 32, f(30.0)])
            }
            Some("GET_HASH_KEY") => {
                // SAFETY: the client keeps string arguments alive for the call.
                let text = unsafe { CStr::from_ptr(args[0] as usize as *const c_char) };
                self.strings
                    .borrow_mut()
                    .push(text.to_string_lossy().to_string());
                ret[0] = 0xDEAD_BEEF;
            }
            Some("GET_ENTITY_HEALTH") => return Err("the game said no".to_string()),
            None => ret.iter_mut().for_each(|cell| *cell = 7),
            _ => {}
        }
        Ok(())
    }
}

struct Fixture {
    output: Rc<Output>,
    game: Rc<FakeGame>,
    runtime: LuaRuntime,
}

fn fixture(attach: bool, allow_raw: bool) -> Fixture {
    let output = Rc::new(Output::default());
    let fake = Rc::new(FakeGame::default());
    let runtime = LuaRuntime::new("test", Side::Client, output.clone()).unwrap();
    let bridge: Option<Rc<dyn GameBridge>> = attach.then(|| fake.clone() as Rc<dyn GameBridge>);
    game::install(runtime.lua(), bridge, allow_raw).unwrap();
    Fixture {
        output,
        game: fake,
        runtime,
    }
}

impl Fixture {
    /// Run a script and return what it printed. Fails the test on an uncaught error.
    fn run(&self, code: &str) -> Vec<String> {
        self.runtime.load_script(code, "@test/client.lua");
        let errors = self.output.errors.borrow();
        assert!(errors.is_empty(), "script error: {errors:?}");
        std::mem::take(&mut *self.output.lines.borrow_mut())
    }
}

#[test]
fn natives_are_called_with_packed_arguments_and_typed_results() {
    let fx = fixture(true, false);
    let lines = fx.run(
        r#"
        local ped = InvokeNative("PLAYER_PED_ID")
        local pos = Natives.GET_ENTITY_COORDS(ped, true)
        print(IsGameAttached(), tostring(ped), pos.x, pos.y, pos.z)
        print((pos + vector3(1, 1, 1)).x)
        Natives.SET_ENTITY_COORDS(ped, vector3(1, 2, 3), false, false, false, true, 0)
        Natives.SET_CLOCK_TIME(12, 30.0, 0, false)
        "#,
    );
    assert_eq!(
        lines,
        vec![
            "true\tentity(55556666777788881111222233334444)\t100.5\t-20.25\t30.0",
            "101.5",
        ]
    );
    let calls = fx.game.calls.borrow();
    assert_eq!(calls.len(), 4);
    let ped_id = sixm_natives::NativeDb::bundled()
        .get("PLAYER_PED_ID")
        .unwrap()
        .hash;
    assert_eq!(
        calls[0],
        (ped_id, Some("PLAYER_PED_ID".to_string()), vec![])
    );
    assert_eq!(calls[1].1.as_deref(), Some("GET_ENTITY_COORDS"));
    assert_eq!(calls[1].2, vec![PLAYER.0, PLAYER.1, 1]);
    assert_eq!(
        calls[2].2,
        vec![
            PLAYER.0,
            PLAYER.1,
            f(1.0) | f(2.0) << 32,
            f(3.0),
            0,
            0,
            0,
            1,
            f(0.0)
        ]
    );
    // 30.0 is a whole number, so it is accepted where an int is expected.
    assert_eq!(calls[3].2, vec![12, 30, 0, 0]);
}

#[test]
fn entities_compare_by_value_and_strings_stay_valid_for_the_call() {
    let fx = fixture(true, false);
    let lines = fx.run(
        r#"
        local a, b = Natives.PLAYER_PED_ID(), Natives.PLAYER_PED_ID()
        print(a == b, rawequal(a, b))
        print(Natives.GET_HASH_KEY("adder"))
        print(pcall(function() Natives.nothing = 1 end))
        "#,
    );
    assert_eq!(lines[0], "true\tfalse");
    assert_eq!(lines[1], "3735928559");
    assert!(lines[2].starts_with("false\t"), "{}", lines[2]);
    assert!(lines[2].contains("read-only"), "{}", lines[2]);
    assert_eq!(*fx.game.strings.borrow(), vec!["adder".to_string()]);
}

#[test]
fn bad_calls_are_script_errors_and_never_reach_the_game() {
    let fx = fixture(true, false);
    let lines = fx.run(
        r#"
        local function try(...) local ok, err = pcall(...) print(ok, err) end
        try(InvokeNative, "NO_SUCH_NATIVE")
        try(InvokeNative, "GET_ENTITY_COORDS", 5, true)
        try(InvokeNative, "GET_ENTITY_COORDS")
        try(InvokeNative, "TASK_ENTER_COVER")
        try(InvokeNative, "SET_CLOCK_TIME", 1.5, 0, 0, false)
        try(InvokeNativeRaw, "0x1", { returns = "int32" })
        "#,
    );
    assert_eq!(lines.len(), 6);
    assert!(lines[0].contains("unknown native"), "{}", lines[0]);
    assert!(
        lines[1].contains("argument 1: expected an entity"),
        "{}",
        lines[1]
    );
    assert!(
        lines[1].contains("Vector3 GET_ENTITY_COORDS(Entity entity, BOOL alive)"),
        "the error shows the signature: {}",
        lines[1]
    );
    assert!(
        lines[2].contains("expected 2 argument(s), got 0"),
        "{}",
        lines[2]
    );
    assert!(lines[3].contains("pointer"), "{}", lines[3]);
    assert!(lines[4].contains("expected an integer"), "{}", lines[4]);
    assert!(lines[5].contains("turned off"), "{}", lines[5]);
    assert!(lines.iter().all(|l| l.starts_with("false\t")));
    assert!(fx.game.calls.borrow().is_empty());
}

#[test]
fn network_natives_are_refused_by_name_and_by_raw_id() {
    let fx = fixture(true, true);
    let db = sixm_natives::NativeDb::bundled();
    let network = db.iter().find(|n| n.namespace == "NETWORK").unwrap();
    let lines = fx.run(&format!(
        r#"
        print(pcall(InvokeNative, "{name}"))
        print(pcall(InvokeNativeRaw, "{hash:#018X}", {{ returns = "void" }}))
        print(DoesNativeExist("{name}"), GetNativeInfo("{name}").callable)
        "#,
        name = network.name,
        hash = network.hash,
    ));
    assert!(
        lines[0].starts_with("false\t") && lines[0].contains("NETWORK"),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].starts_with("false\t") && lines[1].contains("refused"),
        "{}",
        lines[1]
    );
    assert_eq!(lines[2], "false\tfalse");
    assert!(fx.game.calls.borrow().is_empty());
}

#[test]
fn raw_calls_work_when_allowed_and_take_their_signature_from_the_script() {
    let fx = fixture(true, true);
    let lines = fx.run(
        r#"
        local sig = { args = { "ped", "bool", "float", "string", "hash" }, returns = "vector3" }
        local v = InvokeNativeRaw("0xABCDEF0123456789", sig, Natives.PLAYER_PED_ID(), true, 2, "hi", "adder")
        print(v.x, v.z)
        print(InvokeNativeRaw(0x77, { returns = "int32" }))
        print(pcall(InvokeNativeRaw, 0x77, { args = { "pointer" } }, 0))
        "#,
    );
    assert!(
        lines[0].starts_with("9.8e-45") || lines[0].contains("e-45"),
        "{}",
        lines[0]
    );
    assert_eq!(lines[1], "7");
    assert!(lines[2].contains("pointer"), "{}", lines[2]);
    let calls = fx.game.calls.borrow();
    let raw = &calls[1];
    assert_eq!((raw.0, raw.1.clone()), (0xABCD_EF01_2345_6789, None));
    assert_eq!(raw.2.len(), 2 + 1 + 1 + 1 + 1);
    assert_eq!(raw.2[2], 1);
    assert_eq!(raw.2[3], f(2.0));
    assert_eq!(raw.2[5], u64::from(sixm_natives::joaat("adder")));
}

#[test]
fn info_and_existence_come_from_the_table_and_the_game() {
    let fx = fixture(true, false);
    let lines = fx.run(
        r#"
        local info = GetNativeInfo("get_entity_coords")
        print(info.name, info.namespace, info.hash, info.confidence, info.callable)
        print(info.signature)
        print(GetNativeInfo("0x6C660BB25792A0F9").name, GetNativeInfo("NOPE"))
        print(DoesNativeExist("PLAYER_PED_ID"), DoesNativeExist("GET_ENTITY_HEADING"), DoesNativeExist("NOPE"))
        print(pcall(InvokeNative, "GET_ENTITY_HEALTH", Natives.PLAYER_PED_ID()))
        "#,
    );
    assert_eq!(
        lines[0],
        "GET_ENTITY_COORDS\tENTITY\t0x6C660BB25792A0F9\tverified-medium\ttrue"
    );
    assert_eq!(
        lines[1],
        "Vector3 GET_ENTITY_COORDS(Entity entity, BOOL alive)"
    );
    assert_eq!(lines[2], "GET_ENTITY_COORDS\tnil");
    assert_eq!(lines[3], "true\tfalse\tfalse");
    assert!(
        lines[4].starts_with("false\t") && lines[4].contains("the game said no"),
        "{}",
        lines[4]
    );
}

#[test]
fn without_a_game_the_functions_exist_and_say_so() {
    let fx = fixture(false, true);
    let lines = fx.run(
        r#"
        print(IsGameAttached(), DoesNativeExist("PLAYER_PED_ID"))
        print(pcall(InvokeNative, "PLAYER_PED_ID"))
        print(pcall(InvokeNativeRaw, 0x77, { returns = "void" }))
        print(GetNativeInfo("PLAYER_PED_ID").signature)
        print(GetHashKey("adder"), GetModelKey("airgator") ~= nil, GetModelName(GetModelKey("airgator")), GetModelKind("airgator"), GetModelKey("nope"))
        "#,
    );
    assert_eq!(lines[0], "false\tfalse");
    assert!(lines[1].contains("no game is attached"), "{}", lines[1]);
    assert!(lines[2].contains("no game is attached"), "{}", lines[2]);
    assert_eq!(lines[3], "Ped PLAYER_PED_ID()");
    assert_eq!(
        lines[4],
        format!(
            "{}\ttrue\tairgator\tvehicle\tnil",
            sixm_natives::joaat("adder")
        )
    );
}
