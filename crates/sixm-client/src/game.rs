//! The game, as client scripts reach it.
//!
//! SixM does not hook the game. A program that does embeds this client and
//! hands it a [`GameBridge`]; client-side Lua then calls game natives through
//! it. With no bridge, as in the headless client and the launcher, the same
//! functions exist and report that no game is attached, so one script runs in
//! both places.
//!
//! SixM carries no table of natives. A script names a native by its id and
//! writes the signature itself; SixM checks every argument against that
//! signature and packs it, and the bridge makes the call.

use std::rc::Rc;

use sixm_lua::mlua::{self, Function, Lua, MultiValue, Table, Value};
use sixm_natives::{
    pack_args, parse_hash, unpack_ret, EntityRef, Signature, Type, Value as NativeValue,
    MAX_RET_CELLS,
};

/// What the program hooked into the game does for the client.
///
/// Both methods are called from inside a script, on the thread that drives
/// the client. In a game that must be the thread natives may be called from.
/// An implementation must not call back into the client from them.
///
/// The bridge is the last word on what is called: it should refuse ids it
/// does not know, and any native that reaches the game's own online services.
pub trait GameBridge {
    /// Whether this native can be called in the running game build.
    fn native_exists(&self, id: u64) -> bool;

    /// Call the native with `args` (8-byte cells) and write what it returns
    /// into `ret`, which is exactly as long as the signature's return value.
    /// String arguments are pointers that stay valid until this returns.
    fn invoke_native(&self, id: u64, args: &[u64], ret: &mut [u64]) -> Result<(), String>;
}

const NO_GAME: &str = "no game is attached (natives only work in an in-game client)";
const NOT_ALLOWED: &str = "native calls are turned off in this client";
/// Registry slot of the metatable entity values share.
const ENTITY_METATABLE: &str = "sixm.entity";

fn entity_metatable(lua: &Lua) -> mlua::Result<Table> {
    if let Ok(Value::Table(existing)) = lua.named_registry_value::<Value>(ENTITY_METATABLE) {
        return Ok(existing);
    }
    let meta = lua.create_table()?;
    // Two references to the same entity are separate tables, so compare the words.
    meta.set(
        "__eq",
        lua.create_function(|_, (a, b): (Table, Table)| {
            Ok(a.raw_get::<i64>("lo")? == b.raw_get::<i64>("lo")?
                && a.raw_get::<i64>("hi")? == b.raw_get::<i64>("hi")?)
        })?,
    )?;
    meta.set(
        "__tostring",
        lua.create_function(|_, e: Table| {
            Ok(format!(
                "entity({:016X}{:016X})",
                e.raw_get::<i64>("hi")? as u64,
                e.raw_get::<i64>("lo")? as u64
            ))
        })?,
    )?;
    lua.set_named_registry_value(ENTITY_METATABLE, &meta)?;
    Ok(meta)
}

fn entity_to_lua(lua: &Lua, entity: EntityRef) -> mlua::Result<Value> {
    let table = lua.create_table()?;
    table.raw_set("lo", entity.lo as i64)?;
    table.raw_set("hi", entity.hi as i64)?;
    table.set_metatable(Some(entity_metatable(lua)?))?;
    Ok(Value::Table(table))
}

fn to_lua(lua: &Lua, value: NativeValue) -> mlua::Result<Value> {
    Ok(match value {
        NativeValue::Nil => Value::Nil,
        NativeValue::Bool(b) => Value::Boolean(b),
        NativeValue::Int(i) => Value::Integer(i),
        NativeValue::Float(f) => Value::Number(f),
        NativeValue::Str(s) => Value::String(lua.create_string(&s)?),
        NativeValue::Entity(e) => entity_to_lua(lua, e)?,
        NativeValue::Vector3([x, y, z]) => {
            // The runtime's own vector3, so the result has its arithmetic.
            let make: Function = lua.globals().get("vector3")?;
            make.call((x, y, z))?
        }
    })
}

fn number(table: &Table, key: &str) -> Option<f32> {
    match table.raw_get::<Value>(key).ok()? {
        Value::Number(n) => Some(n as f32),
        Value::Integer(i) => Some(i as f32),
        _ => None,
    }
}

fn integer(table: &Table, key: &str) -> Option<i64> {
    match table.raw_get::<Value>(key).ok()? {
        Value::Integer(i) => Some(i),
        _ => None,
    }
}

/// A script value as the argument for a parameter of type `ty`.
fn from_lua(value: &Value, ty: Type) -> Result<NativeValue, String> {
    Ok(match value {
        Value::Nil => NativeValue::Nil,
        Value::Boolean(b) => NativeValue::Bool(*b),
        Value::Integer(i) => NativeValue::Int(*i),
        // Arithmetic often leaves whole numbers as floats (10 / 2 is 5.0).
        Value::Number(n)
            if matches!(ty, Type::Int | Type::Hash | Type::Cell)
                && n.fract() == 0.0
                && n.abs() < 9_007_199_254_740_992.0 =>
        {
            NativeValue::Int(*n as i64)
        }
        Value::Number(n) => NativeValue::Float(*n),
        Value::String(s) => NativeValue::Str(s.to_string_lossy().to_string()),
        Value::Table(t) => {
            if let (Some(lo), Some(hi)) = (integer(t, "lo"), integer(t, "hi")) {
                NativeValue::Entity(EntityRef {
                    lo: lo as u64,
                    hi: hi as u64,
                })
            } else if let (Some(x), Some(y), Some(z)) =
                (number(t, "x"), number(t, "y"), number(t, "z"))
            {
                NativeValue::Vector3([x, y, z])
            } else {
                return Err("a table that is neither an entity nor a vector3".to_string());
            }
        }
        other => {
            return Err(format!(
                "a {} cannot be passed to a native",
                other.type_name()
            ))
        }
    })
}

struct Access {
    bridge: Option<Rc<dyn GameBridge>>,
    allow: bool,
}

/// A native id as scripts pass it: an integer, or a `"0x..."` string.
fn native_id(what: &Value) -> Option<u64> {
    match what {
        Value::Integer(i) => Some(*i as u64),
        Value::String(s) => parse_hash(&s.to_string_lossy()),
        _ => None,
    }
}

fn describe(what: &Value) -> String {
    match what {
        Value::String(s) => s.to_string_lossy().to_string(),
        Value::Integer(i) => format!("{:#018X}", *i as u64),
        other => other.type_name().to_string(),
    }
}

fn signature(table: &Table) -> Result<Signature, String> {
    let names: Vec<String> = match table.get::<Value>("args").map_err(|e| e.to_string())? {
        Value::Nil => Vec::new(),
        Value::Table(list) => list
            .sequence_values::<String>()
            .collect::<Result<_, _>>()
            .map_err(|_| "signature.args must be a list of type names".to_string())?,
        _ => return Err("signature.args must be a list of type names".to_string()),
    };
    let returns: Option<String> = table
        .get("returns")
        .map_err(|_| "signature.returns must be a type name".to_string())?;
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    Signature::parse(&names, returns.as_deref().unwrap_or("void"))
}

/// Install the game functions into a client-side Lua state: `IsGameAttached`,
/// `DoesNativeExist` and `InvokeNative`.
///
/// `allow` lets the scripts a server sends call natives. A native is called
/// with whatever signature the script wrote, and a wrong one can crash the
/// game, so a host turns this on only for servers the player chose to trust.
pub fn install(lua: &Lua, bridge: Option<Rc<dyn GameBridge>>, allow: bool) -> mlua::Result<()> {
    let access = Rc::new(Access { bridge, allow });
    let globals = lua.globals();

    let a = access.clone();
    globals.set(
        "IsGameAttached",
        lua.create_function(move |_, ()| Ok(a.bridge.is_some()))?,
    )?;

    let a = access.clone();
    globals.set(
        "DoesNativeExist",
        lua.create_function(move |_, what: Value| {
            let (Some(bridge), Some(id), true) = (a.bridge.as_ref(), native_id(&what), a.allow)
            else {
                return Ok(false);
            };
            Ok(bridge.native_exists(id))
        })?,
    )?;

    let a = access;
    globals.set(
        "InvokeNative",
        lua.create_function(
            move |lua, (what, sig, args): (Value, Value, MultiValue)| {
                let fail = |message: String| {
                    mlua::Error::runtime(format!("InvokeNative({}): {message}", describe(&what)))
                };
                let id = native_id(&what).ok_or_else(|| {
                    fail("expected a native id (an integer or \"0x...\")".to_string())
                })?;
                let Value::Table(sig) = sig else {
                    return Err(fail(
                        "expected a signature, e.g. { args = { \"entity\", \"bool\" }, returns = \"vector3\" }"
                            .to_string(),
                    ));
                };
                let sig = signature(&sig).map_err(fail)?;
                let bridge = a.bridge.as_ref().ok_or_else(|| fail(NO_GAME.to_string()))?;
                if !a.allow {
                    return Err(fail(NOT_ALLOWED.to_string()));
                }
                // Out-parameters take no value from the script.
                let args: Vec<Value> = args.into_iter().collect();
                if args.len() != sig.inputs() {
                    return Err(fail(format!(
                        "expected {} argument(s), got {}",
                        sig.inputs(),
                        args.len()
                    )));
                }
                let inputs = sig.params.iter().filter(|t| !matches!(t, Type::Out(_)));
                let mut values = Vec::with_capacity(args.len());
                for (index, (arg, ty)) in args.iter().zip(inputs).enumerate() {
                    values.push(
                        from_lua(arg, *ty)
                            .map_err(|e| fail(format!("argument {}: {e}", index + 1)))?,
                    );
                }
                let packed = pack_args(&sig.params, &values).map_err(|e| fail(e.0))?;
                let mut cells = [0u64; MAX_RET_CELLS];
                let out = &mut cells[..sig.ret.cells()];
                bridge.invoke_native(id, packed.cells(), out).map_err(fail)?;
                // The return value first (when there is one), then each
                // out-parameter in signature order.
                let mut results = MultiValue::new();
                let outputs = packed.outputs().map_err(|e| fail(e.0))?;
                if sig.ret != Type::Void || outputs.is_empty() {
                    results.push_back(to_lua(lua, unpack_ret(sig.ret, out))?);
                }
                for value in outputs {
                    results.push_back(to_lua(lua, value)?);
                }
                Ok(results)
            },
        )?,
    )?;
    Ok(())
}
