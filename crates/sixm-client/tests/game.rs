//! Client-side native calls against a stand-in for the game. The ids here
//! are arbitrary numbers the stand-in understands; SixM gives them no meaning.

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

const LOCAL_PLAYER: u64 = 0x10;
const POSITION_OF: u64 = 0x11;
const HASH_OF: u64 = 0x12;
const ALWAYS_FAILS: u64 = 0x13;
const NOT_IN_THIS_BUILD: u64 = 0x14;
const SET_POSITION: u64 = 0x15;
/// Writes through its out-parameters (int32, float, bool, vector3, entity,
/// padded vector3) from its one input, and returns the input doubled.
const FILLS_OUTS: u64 = 0x16;
/// Writes two cells through a pointer its signature says holds one.
const WRITES_TOO_MUCH: u64 = 0x17;
const PLAYER: (u64, u64) = (0x1111_2222_3333_4444, 0x5555_6666_7777_8888);

/// A game that knows a handful of ids and records every call.
#[derive(Default)]
struct FakeGame {
    calls: RefCell<Vec<(u64, Vec<u64>)>>,
    /// What string arguments pointed at, read during the call.
    strings: RefCell<Vec<String>>,
}

fn f(value: f32) -> u64 {
    u64::from(value.to_bits())
}

impl GameBridge for FakeGame {
    fn native_exists(&self, id: u64) -> bool {
        id != NOT_IN_THIS_BUILD
    }

    fn invoke_native(&self, id: u64, args: &[u64], ret: &mut [u64]) -> Result<(), String> {
        self.calls.borrow_mut().push((id, args.to_vec()));
        match id {
            LOCAL_PLAYER => ret.copy_from_slice(&[PLAYER.0, PLAYER.1]),
            POSITION_OF => ret.copy_from_slice(&[f(100.5) | f(-20.25) << 32, f(30.0)]),
            HASH_OF => {
                // SAFETY: the client keeps string arguments alive for the call.
                let text = unsafe { CStr::from_ptr(args[0] as usize as *const c_char) };
                self.strings
                    .borrow_mut()
                    .push(text.to_string_lossy().to_string());
                ret[0] = 0xDEAD_BEEF;
            }
            ALWAYS_FAILS => return Err("the game said no".to_string()),
            FILLS_OUTS => {
                let input = args[0] as u32 as i32;
                let at = |i: usize| args[i] as usize as *mut u64;
                // SAFETY: the client passes live out buffers of at least 4 cells.
                unsafe {
                    at(1).write(u64::from((input + 1) as u32));
                    at(2).write(f(input as f32 / 2.0));
                    at(3).write(1);
                    at(4).write(f(1.0) | f(2.0) << 32);
                    at(4).add(1).write(f(3.0));
                    at(5).write(PLAYER.0);
                    at(5).add(1).write(PLAYER.1);
                    at(6).write(f(4.0));
                    at(6).add(1).write(f(5.0));
                    at(6).add(2).write(f(6.0));
                }
                if let Some(cell) = ret.first_mut() {
                    *cell = u64::from((input * 2) as u32);
                }
            }
            WRITES_TOO_MUCH => {
                let at = args[0] as usize as *mut u64;
                // SAFETY: as above; two cells fit in the buffer.
                unsafe {
                    at.write(1);
                    at.add(1).write(2);
                }
            }
            _ => ret.iter_mut().for_each(|cell| *cell = 7),
        }
        Ok(())
    }
}

struct Fixture {
    output: Rc<Output>,
    game: Rc<FakeGame>,
    runtime: LuaRuntime,
}

fn fixture(attach: bool, allow: bool) -> Fixture {
    let output = Rc::new(Output::default());
    let fake = Rc::new(FakeGame::default());
    let runtime = LuaRuntime::new("test", Side::Client, output.clone()).unwrap();
    let bridge: Option<Rc<dyn GameBridge>> = attach.then(|| fake.clone() as Rc<dyn GameBridge>);
    game::install(runtime.lua(), bridge, allow).unwrap();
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
    let fx = fixture(true, true);
    let lines = fx.run(
        r#"
        local ped = InvokeNative(0x10, { returns = "entity" })
        local pos = InvokeNative("0x11", { args = { "entity", "bool" }, returns = "vector3" }, ped, true)
        print(IsGameAttached(), tostring(ped), pos.x, pos.y, pos.z)
        print((pos + vector3(1, 1, 1)).x)
        InvokeNative(0x15, { args = { "entity", "vector3", "bool", "float", "int32", "hash" } },
          ped, vector3(1, 2, 3), false, 0, 30.0, "adder")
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
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0], (LOCAL_PLAYER, vec![]));
    assert_eq!(calls[1], (POSITION_OF, vec![PLAYER.0, PLAYER.1, 1]));
    assert_eq!(
        calls[2],
        (
            SET_POSITION,
            vec![
                PLAYER.0,
                PLAYER.1,
                f(1.0) | f(2.0) << 32,
                f(3.0),
                0,
                f(0.0),
                // 30.0 is a whole number, so it is accepted where an int is expected.
                30,
                u64::from(sixm_natives::joaat("adder")),
            ]
        )
    );
}

#[test]
fn entities_compare_by_value_and_strings_stay_valid_for_the_call() {
    let fx = fixture(true, true);
    let lines = fx.run(
        r#"
        local sig = { returns = "entity" }
        local a, b = InvokeNative(0x10, sig), InvokeNative(0x10, sig)
        print(a == b, rawequal(a, b))
        print(InvokeNative(0x12, { args = { "string" }, returns = "hash" }, "adder"))
        print(InvokeNative(0x77, { returns = "int32" }), InvokeNative(0x77, {}))
        "#,
    );
    assert_eq!(lines[0], "true\tfalse");
    assert_eq!(lines[1], "3735928559");
    // No `returns` means void: the call returns nothing.
    assert_eq!(lines[2], "7\tnil");
    assert_eq!(*fx.game.strings.borrow(), vec!["adder".to_string()]);
}

#[test]
fn bad_calls_are_script_errors_and_never_reach_the_game() {
    let fx = fixture(true, true);
    let lines = fx.run(
        r#"
        local function try(...) local ok, err = pcall(...) print(ok, err) end
        try(InvokeNative, "not an id", {})
        try(InvokeNative, 0x11)
        try(InvokeNative, 0x11, { args = { "entity", "bool" }, returns = "vector3" }, 5, true)
        try(InvokeNative, 0x11, { args = { "entity", "bool" }, returns = "vector3" })
        try(InvokeNative, 0x11, { args = { "pointer" } }, 0)
        try(InvokeNative, 0x11, { args = { "int32" } }, 1.5)
        try(InvokeNative, 0x11, { args = { "nonsense" } }, 1)
        try(InvokeNative, 0x11, { returns = "string" })
        try(InvokeNative, 0x11, { args = "entity" })
        "#,
    );
    let expected = [
        "expected a native id",
        "expected a signature",
        "argument 1: expected an entity",
        "expected 2 argument(s), got 0",
        "pointer",
        "expected an integer",
        "unknown argument type",
        "not supported",
        "must be a list of type names",
    ];
    assert_eq!(lines.len(), expected.len());
    for (line, wanted) in lines.iter().zip(expected) {
        assert!(line.starts_with("false\t"), "{line}");
        assert!(line.contains(wanted), "{line} should mention {wanted}");
    }
    assert!(fx.game.calls.borrow().is_empty());
}

#[test]
fn the_game_decides_what_exists_and_may_refuse_a_call() {
    let fx = fixture(true, true);
    let lines = fx.run(
        r#"
        print(DoesNativeExist(0x10), DoesNativeExist("0x14"), DoesNativeExist("nope"), DoesNativeExist())
        print(pcall(InvokeNative, 0x13, {}))
        "#,
    );
    assert_eq!(lines[0], "true\tfalse\tfalse\tfalse");
    assert!(
        lines[1].starts_with("false\t") && lines[1].contains("the game said no"),
        "{}",
        lines[1]
    );
}

#[test]
fn a_host_that_did_not_allow_natives_gets_none() {
    let fx = fixture(true, false);
    let lines = fx.run(
        r#"
        print(IsGameAttached(), DoesNativeExist(0x10))
        print(pcall(InvokeNative, 0x10, { returns = "entity" }))
        "#,
    );
    assert_eq!(lines[0], "true\tfalse");
    assert!(lines[1].contains("turned off"), "{}", lines[1]);
    assert!(fx.game.calls.borrow().is_empty());
}

#[test]
fn without_a_game_the_functions_exist_and_say_so() {
    let fx = fixture(false, true);
    let lines = fx.run(
        r#"
        print(IsGameAttached(), DoesNativeExist(0x10))
        print(pcall(InvokeNative, 0x10, { returns = "entity" }))
        print(GetHashKey("adder") == GetHashKey("ADDER"), GetHashKey("adder"))
        print(Natives, GetNativeInfo, GetModelKey)
        "#,
    );
    assert_eq!(lines[0], "false\tfalse");
    assert!(lines[1].contains("no game is attached"), "{}", lines[1]);
    assert_eq!(lines[2], format!("true\t{}", sixm_natives::joaat("adder")));
    // SixM carries no table of natives or models, so the functions that read one are gone.
    assert_eq!(lines[3], "nil\tnil\tnil");
}

#[test]
fn out_parameters_come_back_as_extra_results_after_the_return_value() {
    let fx = fixture(true, true);
    let lines = fx.run(
        r#"
        local sig = { args = { "int32", "out_int32", "out_float", "out_bool", "out_vector3", "out_entity", "out_vector3_padded" },
                      returns = "int32" }
        local doubled, n, half, yes, v, ped, padded = InvokeNative(0x16, sig, 21)
        print(doubled, n, half, yes, v.x, v.y, v.z, tostring(ped), padded.x, padded.y, padded.z)
        -- With no return value the out values are the results.
        local only = InvokeNative(0x16, { args = { "int32", "out_int32", "out_float", "out_bool",
          "out_vector3", "out_entity", "out_vector3_padded" } }, 1)
        print(only)
        "#,
    );
    assert_eq!(
        lines,
        vec![
            "42	22	10.5	true	1.0	2.0	3.0	entity(55556666777788881111222233334444)	4.0	5.0	6.0",
            "2",
        ]
    );
    // The script passed one value; the game got one value and six pointers.
    let calls = fx.game.calls.borrow();
    assert_eq!(calls[0].1.len(), 7);
    assert_eq!(calls[0].1[0], 21);
}

#[test]
fn a_native_that_writes_past_its_out_type_is_a_script_error() {
    let fx = fixture(true, true);
    let lines = fx.run(
        r#"
        local ok, err = pcall(InvokeNative, 0x17, { args = { "out_int32" } })
        print(ok, err)
        print(pcall(InvokeNative, 0x16, { args = { "pointer" } }, 0))
        "#,
    );
    assert!(
        lines[0].starts_with("false	") && lines[0].contains("wrote more than its type holds"),
        "{lines:?}"
    );
    assert!(
        lines[1].starts_with("false	") && lines[1].contains("untyped pointer"),
        "{lines:?}"
    );
}
