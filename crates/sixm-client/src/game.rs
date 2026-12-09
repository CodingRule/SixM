//! The game, as client scripts reach it.
//!
//! SixM does not hook the game. A program that does (a script hook plugin, a
//! trainer, a mod loader) embeds this client and hands it a [`GameBridge`];
//! client-side Lua then calls game natives through it. With no bridge, as in
//! the headless client, the same functions exist and report that no game is
//! attached, so one script runs in both places.
//!
//! What scripts may call is decided here, not by the bridge: the native has
//! to be in SixM's table (or raw calls have to be allowed), its namespace
//! must not be a denied one, and every argument has to match its type.

use std::rc::Rc;

use sixm_lua::mlua::{self, Function, Lua, MultiValue, Table, Value, Variadic};
use sixm_natives::{
    pack_args, parse_hash, unpack_ret, EntityRef, Native, NativeDb, Signature, Type,
    Value as NativeValue, MAX_RET_CELLS,
};

/// What the program hooked into the game does for the client.
///
/// Both methods are called from inside a script, on the thread that drives
/// the client. In a game that must be the thread natives may be called from
/// (the game's script thread). An implementation must not call back into the
/// client from them.
pub trait GameBridge {
    /// Whether this native can be called in the running game build. `name`
    /// is given for natives from SixM's table and `None` for raw calls; a
    /// host binds whichever of the two it knows natives by.
    fn native_exists(&self, hash: u64, name: Option<&str>) -> bool;

    /// Call the native with `args` (8-byte cells) and write what it returns
    /// into `ret`, which is exactly as long as the native's return value.
    /// String arguments are pointers that stay valid until this returns.
    fn invoke_native(
        &self,
        hash: u64,
        name: Option<&str>,
        args: &[u64],
        ret: &mut [u64],
    ) -> Result<(), String>;
}

const NO_GAME: &str = "no game is attached (natives only work in an in-game client)";
/// Registry slot of the metatable entity values share.
const ENTITY_METATABLE: &str = "sixm.entity";

/// `Natives.NAME(...)` is `InvokeNative("NAME", ...)`.
const NATIVES_TABLE: &str = r#"
Natives = setmetatable({}, {
  __index = function(self, name)
    local call = function(...) return InvokeNative(name, ...) end
    rawset(self, name, call)
    return call
  end,
  __newindex = function() error('Natives is read-only', 2) end,
})
"#;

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
    allow_raw: bool,
}

impl Access {
    fn call(
        &self,
        lua: &Lua,
        hash: u64,
        name: Option<&str>,
        params: &[Type],
        ret: Type,
        args: &[Value],
    ) -> Result<Value, String> {
        let bridge = self.bridge.as_ref().ok_or(NO_GAME)?;
        if args.len() != params.len() {
            return Err(format!(
                "expected {} argument(s), got {}",
                params.len(),
                args.len()
            ));
        }
        let mut values = Vec::with_capacity(args.len());
        for (index, (arg, ty)) in args.iter().zip(params).enumerate() {
            values.push(from_lua(arg, *ty).map_err(|e| format!("argument {}: {e}", index + 1))?);
        }
        let packed = pack_args(params, &values).map_err(|e| e.0)?;
        let mut cells = [0u64; MAX_RET_CELLS];
        let out = &mut cells[..ret.cells()];
        bridge.invoke_native(hash, name, packed.cells(), out)?;
        to_lua(lua, unpack_ret(ret, out)).map_err(|e| e.to_string())
    }
}

/// The table's entry for what a script passed: a name (any case) or an id.
fn lookup(what: &Value) -> Option<&'static Native> {
    let db = NativeDb::bundled();
    match what {
        Value::String(s) => {
            let text = s.to_string_lossy();
            db.get(&text.to_ascii_uppercase())
                .or_else(|| parse_hash(&text).and_then(|h| db.get_by_hash(h)))
        }
        Value::Integer(i) => db.get_by_hash(*i as u64),
        _ => None,
    }
}

fn raw_hash(what: &Value) -> Option<u64> {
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

/// Install the game functions into a client-side Lua state: `IsGameAttached`,
/// `GetNativeInfo`, `DoesNativeExist`, `InvokeNative`, `InvokeNativeRaw` and
/// the `Natives` table.
///
/// `allow_raw` lets scripts call natives SixM's table has no name for, with a
/// signature they spell out themselves. Leave it off unless you trust every
/// server the client joins with the stability of your game: a wrong signature
/// crashes it.
pub fn install(lua: &Lua, bridge: Option<Rc<dyn GameBridge>>, allow_raw: bool) -> mlua::Result<()> {
    let access = Rc::new(Access { bridge, allow_raw });
    let globals = lua.globals();

    let a = access.clone();
    globals.set(
        "IsGameAttached",
        lua.create_function(move |_, ()| Ok(a.bridge.is_some()))?,
    )?;

    globals.set(
        "GetNativeInfo",
        lua.create_function(|lua, what: Value| {
            let Some(native) = lookup(&what) else {
                return Ok(Value::Nil);
            };
            let info = lua.create_table()?;
            info.set("name", native.name.as_str())?;
            info.set("namespace", native.namespace.as_str())?;
            info.set("hash", format!("{:#018X}", native.hash))?;
            info.set("signature", native.signature())?;
            info.set("confidence", native.confidence.as_str())?;
            match native.callable() {
                Ok(()) => info.set("callable", true)?,
                Err(reason) => {
                    info.set("callable", false)?;
                    info.set("reason", reason)?;
                }
            }
            Ok(Value::Table(info))
        })?,
    )?;

    let a = access.clone();
    globals.set(
        "DoesNativeExist",
        lua.create_function(move |_, what: Value| {
            let (Some(bridge), Some(native)) = (a.bridge.as_ref(), lookup(&what)) else {
                return Ok(false);
            };
            Ok(native.callable().is_ok() && bridge.native_exists(native.hash, Some(&native.name)))
        })?,
    )?;

    let a = access.clone();
    globals.set(
        "InvokeNative",
        lua.create_function(move |lua, (what, args): (Value, Variadic<Value>)| {
            let fail = |message: String| {
                mlua::Error::runtime(format!("InvokeNative({}): {message}", describe(&what)))
            };
            let native = lookup(&what).ok_or_else(|| fail("unknown native".to_string()))?;
            native.callable().map_err(fail)?;
            let params: Vec<Type> = native.params.iter().map(|p| p.ty).collect();
            a.call(
                lua,
                native.hash,
                Some(&native.name),
                &params,
                native.ret,
                &args,
            )
            .map_err(|e| fail(format!("{e}; signature: {}", native.signature())))
        })?,
    )?;

    let a = access;
    globals.set(
        "InvokeNativeRaw",
        lua.create_function(
            move |lua, (what, signature, args): (Value, Table, MultiValue)| {
                let fail = |message: String| {
                    mlua::Error::runtime(format!("InvokeNativeRaw({}): {message}", describe(&what)))
                };
                if !a.allow_raw {
                    return Err(fail(
                        "raw native calls are turned off in this client".to_string(),
                    ));
                }
                let hash = raw_hash(&what).ok_or_else(|| {
                    fail("expected a native id (integer or \"0x...\")".to_string())
                })?;
                if NativeDb::bundled().is_denied(hash) {
                    return Err(fail("this native is refused".to_string()));
                }
                let names: Vec<String> = match signature.get::<Value>("args")? {
                    Value::Nil => Vec::new(),
                    Value::Table(list) => {
                        list.sequence_values::<String>().collect::<Result<_, _>>()?
                    }
                    _ => {
                        return Err(fail(
                            "signature.args must be a list of type names".to_string(),
                        ))
                    }
                };
                let returns: Option<String> = signature.get("returns")?;
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let signature =
                    Signature::parse(&names, returns.as_deref().unwrap_or("void")).map_err(fail)?;
                let args: Vec<Value> = args.into_iter().collect();
                a.call(lua, hash, None, &signature.params, signature.ret, &args)
                    .map_err(fail)
            },
        )?,
    )?;

    lua.load(NATIVES_TABLE).set_name("@sixm/natives.lua").exec()
}
