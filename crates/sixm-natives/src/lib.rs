//! What SixM knows about GTA VI's script natives, without the game.
//!
//! A native is a game function that scripts can call. This crate holds a
//! table of them (name, parameter types, return type), turns script values
//! into the 8-byte cells a native takes, and turns the cells it returns back
//! into values. It never calls anything itself: the caller hands the cells to
//! whatever is hooked into the game (see `sixm-client`'s `GameBridge`).
//!
//! The bundled table is derived from the ScriptHook VI NativeDB, which is
//! licensed CC BY 4.0. See `data/NOTICE.md`.
//!
//! Layout facts used here, all per the NativeDB for build 1.0.2.1:
//!   - every argument and return value is made of 8-byte cells;
//!   - an entity reference (ped, vehicle, object, pickup) is 16 bytes, two cells;
//!   - a `Vector3` passed by value is two cells: `x | y << 32`, then `z`.

use std::collections::{BTreeSet, HashMap};
use std::ffi::CString;
use std::fmt;
use std::sync::OnceLock;

pub mod import;
pub mod models;

pub use models::ModelCatalog;

/// The game build the bundled table describes (Xbox Series executable 1.0.2.1).
pub const BUNDLED_BUILD: &str = "1.0.2.1";
/// PE timestamp of that executable; the NativeDB is keyed by it.
pub const BUNDLED_BUILD_ID: u32 = 1_794_606_036;

const BUNDLED_TSV: &str = include_str!("../data/natives-1794606036.tsv");

/// Namespaces whose natives SixM refuses to call, whatever the script asks.
///
/// `NETWORK` drives the game's own online services. SixM does its own
/// networking and must never touch those.
pub const DENIED_NAMESPACES: &[&str] = &["NETWORK"];

/// Most cells one call may pass. The largest native in the table takes 34.
pub const MAX_ARG_CELLS: usize = 64;
/// Most cells a native returns (an entity reference or a vector).
pub const MAX_RET_CELLS: usize = 2;

/// A 16-byte entity reference. GTA VI scripts hold entities as these, not as
/// the integer handles earlier games used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct EntityRef {
    pub lo: u64,
    pub hi: u64,
}

impl EntityRef {
    pub fn is_null(&self) -> bool {
        self.lo == 0 && self.hi == 0
    }
}

/// How one parameter or return value is carried in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Void,
    /// 32-bit signed integer in one cell.
    Int,
    /// 32-bit hash in one cell. Scripts may pass a string, which is hashed.
    Hash,
    /// One opaque cell: `Any` and the handle types that are a single cell
    /// (`Cam`, `Blip`, `Interior`, ...).
    Cell,
    Bool,
    /// 32-bit float in one cell.
    Float,
    /// Two cells.
    Entity,
    /// Two cells.
    Vector3,
    /// Pointer to a NUL-terminated string.
    Str,
    /// A pointer the native reads or writes through. Not callable from
    /// scripts: the pointed-to layouts are not established.
    Pointer,
}

impl Type {
    /// Parse a NativeDB type name (`BOOL`, `Ped`, `const char*`, ...) or one
    /// of the lower-case names explicit signatures use (`bool`, `entity`, ...).
    pub fn parse(name: &str) -> Option<Type> {
        let name = name.trim();
        Some(match name {
            "void" => Type::Void,
            "int" | "int32" | "uint32" | "int8" | "uint8" | "int16" | "uint16" => Type::Int,
            "Hash" | "hash" => Type::Hash,
            "Any" | "any" | "int64" | "uint64" | "Cam" | "Volume" | "Prompt" | "ScrHandle"
            | "Blip" | "Interior" | "ItemSet" | "AnimScene" | "FireId" => Type::Cell,
            "BOOL" | "bool" => Type::Bool,
            "float" => Type::Float,
            "Entity" | "Ped" | "Vehicle" | "Object" | "Pickup" | "entity" | "ped" | "vehicle"
            | "object" | "guid" => Type::Entity,
            "Vector3" | "vector3" => Type::Vector3,
            "const char*" | "string" => Type::Str,
            "pointer" => Type::Pointer,
            other if other.ends_with('*') => Type::Pointer,
            _ => return None,
        })
    }

    /// Cells this type occupies as an argument or as a return value.
    pub fn cells(self) -> usize {
        match self {
            Type::Void => 0,
            Type::Entity | Type::Vector3 => 2,
            _ => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub ty: Type,
    /// The type as the NativeDB spells it (`Ped`, `BOOL`, ...).
    pub type_name: String,
    pub name: String,
}

/// One native of the table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Native {
    /// The NativeDB's 64-bit id for this native.
    pub hash: u64,
    pub namespace: String,
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Type,
    pub ret_name: String,
    /// How sure the NativeDB is of the *name*, in its own words:
    /// `verified-high`, `corroborated`, `guide`, ... Types and cell counts
    /// come from the executable and do not depend on it.
    pub confidence: String,
}

impl Native {
    pub fn arg_cells(&self) -> usize {
        self.params.iter().map(|p| p.ty.cells()).sum()
    }

    pub fn ret_cells(&self) -> usize {
        self.ret.cells()
    }

    /// `Ok` when a script may call this native by name.
    pub fn callable(&self) -> Result<(), String> {
        if DENIED_NAMESPACES.contains(&self.namespace.as_str()) {
            return Err(format!(
                "{} natives are refused: SixM never drives the game's own online services",
                self.namespace
            ));
        }
        if let Some(p) = self.params.iter().find(|p| p.ty == Type::Pointer) {
            return Err(format!(
                "parameter \"{}\" is a pointer ({}), which scripts cannot pass yet",
                p.name, p.type_name
            ));
        }
        Ok(())
    }

    /// `Vector3 GET_ENTITY_COORDS(Entity entity, BOOL alive)`
    pub fn signature(&self) -> String {
        let params: Vec<String> = self
            .params
            .iter()
            .map(|p| format!("{} {}", p.type_name, p.name))
            .collect();
        format!("{} {}({})", self.ret_name, self.name, params.join(", "))
    }
}

/// A table of natives for one game build.
#[derive(Debug, Default)]
pub struct NativeDb {
    build: String,
    natives: Vec<Native>,
    by_name: HashMap<String, usize>,
    by_hash: HashMap<u64, usize>,
    /// Ids that must never be called, named or not.
    denied: BTreeSet<u64>,
}

impl NativeDb {
    /// The table compiled into SixM.
    pub fn bundled() -> &'static NativeDb {
        static DB: OnceLock<NativeDb> = OnceLock::new();
        DB.get_or_init(|| {
            NativeDb::parse_tsv(BUNDLED_TSV).expect("the bundled native table is well-formed")
        })
    }

    pub fn from_natives(build: &str, natives: Vec<Native>) -> Result<NativeDb, String> {
        let mut db = NativeDb {
            build: build.to_string(),
            natives: Vec::with_capacity(natives.len()),
            by_name: HashMap::new(),
            by_hash: HashMap::new(),
            denied: BTreeSet::new(),
        };
        for native in natives {
            let index = db.natives.len();
            if db.by_name.insert(native.name.clone(), index).is_some() {
                return Err(format!("native name {} appears twice", native.name));
            }
            if db.by_hash.insert(native.hash, index).is_some() {
                return Err(format!("native hash {:#018X} appears twice", native.hash));
            }
            if DENIED_NAMESPACES.contains(&native.namespace.as_str()) {
                db.denied.insert(native.hash);
            }
            db.natives.push(native);
        }
        Ok(db)
    }

    /// Mark ids that must never be called. The importer uses it for natives
    /// that have no name in the table but are known to be off limits.
    pub fn deny(&mut self, hashes: impl IntoIterator<Item = u64>) {
        self.denied.extend(hashes);
    }

    /// Whether calling this id is refused, by name or by raw id.
    pub fn is_denied(&self, hash: u64) -> bool {
        self.denied.contains(&hash)
    }

    pub fn denied_count(&self) -> usize {
        self.denied.len()
    }

    /// Parse SixM's own compact format, the one [`NativeDb::to_tsv`] writes:
    /// `hash <tab> namespace <tab> name <tab> return <tab> params <tab> confidence`,
    /// where params is `Type name` pairs joined by commas (or `-` for none).
    /// Lines starting with `#` are comments; `#build <id>` names the build and
    /// `!deny <hash>` marks an id that must never be called.
    pub fn parse_tsv(text: &str) -> Result<NativeDb, String> {
        let mut build = String::new();
        let mut natives = Vec::new();
        let mut denied = Vec::new();
        for (number, line) in text.lines().enumerate() {
            let fail = |what: &str| format!("line {}: {what}", number + 1);
            let line = line.trim_end_matches('\r');
            if let Some(rest) = line.strip_prefix("#build ") {
                build = rest.trim().to_string();
                continue;
            }
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix("!deny\t") {
                denied.push(parse_hash(rest).ok_or_else(|| fail("bad hash"))?);
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            let [hash, namespace, name, ret_name, params, confidence] = fields[..] else {
                return Err(fail("expected 6 tab-separated fields"));
            };
            let hash = parse_hash(hash).ok_or_else(|| fail("bad hash"))?;
            let ret = Type::parse(ret_name).ok_or_else(|| fail("unknown return type"))?;
            if ret == Type::Pointer || ret == Type::Str {
                return Err(fail("unsupported return type"));
            }
            let mut parsed = Vec::new();
            if params != "-" {
                for param in params.split(',') {
                    let (type_name, param_name) = param
                        .rsplit_once(' ')
                        .ok_or_else(|| fail("parameter without a name"))?;
                    let ty = Type::parse(type_name).filter(|t| *t != Type::Void);
                    parsed.push(Param {
                        ty: ty.ok_or_else(|| fail("unknown parameter type"))?,
                        type_name: type_name.to_string(),
                        name: param_name.to_string(),
                    });
                }
            }
            let native = Native {
                hash,
                namespace: namespace.to_string(),
                name: name.to_string(),
                params: parsed,
                ret,
                ret_name: ret_name.to_string(),
                confidence: confidence.to_string(),
            };
            if native.arg_cells() > MAX_ARG_CELLS {
                return Err(fail("too many argument cells"));
            }
            natives.push(native);
        }
        let mut db = NativeDb::from_natives(&build, natives)?;
        db.deny(denied);
        Ok(db)
    }

    /// The table in the format [`NativeDb::parse_tsv`] reads, without the
    /// comment header.
    pub fn to_tsv(&self) -> String {
        let mut out = String::new();
        for hash in &self.denied {
            // Named natives of a denied namespace are denied by their rows.
            if !self.by_hash.contains_key(hash) {
                out.push_str(&format!("!deny\t{hash:#018X}\n"));
            }
        }
        for n in &self.natives {
            let params: Vec<String> = n
                .params
                .iter()
                .map(|p| format!("{} {}", p.type_name, p.name))
                .collect();
            let params = if params.is_empty() {
                "-".to_string()
            } else {
                params.join(",")
            };
            out.push_str(&format!(
                "{:#018X}\t{}\t{}\t{}\t{}\t{}\n",
                n.hash, n.namespace, n.name, n.ret_name, params, n.confidence
            ));
        }
        out
    }

    /// The game build this table describes, e.g. `1.0.2.1`.
    pub fn build(&self) -> &str {
        &self.build
    }

    pub fn len(&self) -> usize {
        self.natives.len()
    }

    pub fn is_empty(&self) -> bool {
        self.natives.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Native> {
        self.natives.iter()
    }

    /// Look a native up by name. Names are upper-case; the lookup is exact.
    pub fn get(&self, name: &str) -> Option<&Native> {
        self.by_name.get(name).map(|&i| &self.natives[i])
    }

    pub fn get_by_hash(&self, hash: u64) -> Option<&Native> {
        self.by_hash.get(&hash).map(|&i| &self.natives[i])
    }
}

/// `0x6C660BB25792A0F9`, with or without the prefix.
pub fn parse_hash(text: &str) -> Option<u64> {
    let text = text.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    if digits.is_empty() || digits.len() > 16 {
        return None;
    }
    u64::from_str_radix(digits, 16).ok()
}

/// Jenkins one-at-a-time over the lower-cased bytes: the 32-bit hash GTA
/// scripts use for names (Lua: `GetHashKey`).
pub fn joaat(text: &str) -> u32 {
    let mut h: u32 = 0;
    for byte in text.bytes() {
        h = h.wrapping_add(u32::from(byte.to_ascii_lowercase()));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// A script value on its way into or out of a native.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Entity(EntityRef),
    Vector3([f32; 3]),
}

impl Value {
    fn kind(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "a boolean",
            Value::Int(_) => "an integer",
            Value::Float(_) => "a number",
            Value::Str(_) => "a string",
            Value::Entity(_) => "an entity",
            Value::Vector3(_) => "a vector3",
        }
    }
}

/// Arguments packed for one call. Keep it alive until the native has
/// returned: string arguments point into it.
#[derive(Debug, Default)]
pub struct PackedArgs {
    cells: Vec<u64>,
    /// Owns the bytes the string cells point at.
    strings: Vec<CString>,
}

impl PackedArgs {
    pub fn cells(&self) -> &[u64] {
        &self.cells
    }

    /// How many string arguments the cells point at.
    pub fn string_count(&self) -> usize {
        self.strings.len()
    }
}

/// Why arguments could not be packed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgError(pub String);

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn f32_cell(value: f32) -> u64 {
    u64::from(value.to_bits())
}

/// Pack `values` as the arguments of a native taking `params`.
///
/// Conversions are strict on purpose: a wrong cell can crash the game, so a
/// value of the wrong kind is an error, not a guess.
pub fn pack_args(params: &[Type], values: &[Value]) -> Result<PackedArgs, ArgError> {
    if params.len() != values.len() {
        return Err(ArgError(format!(
            "expected {} argument(s), got {}",
            params.len(),
            values.len()
        )));
    }
    let mut packed = PackedArgs::default();
    for (index, (ty, value)) in params.iter().zip(values).enumerate() {
        let at = index + 1;
        let wrong = |expected: &str| {
            ArgError(format!(
                "argument {at}: expected {expected}, got {}",
                value.kind()
            ))
        };
        match (ty, value) {
            (Type::Int, Value::Int(i)) => {
                // Accept the signed and the unsigned reading of 32 bits.
                let narrow = i32::try_from(*i)
                    .map(|v| v as u32)
                    .or_else(|_| u32::try_from(*i))
                    .map_err(|_| ArgError(format!("argument {at}: {i} does not fit 32 bits")))?;
                packed.cells.push(u64::from(narrow));
            }
            (Type::Int, Value::Bool(b)) | (Type::Bool, Value::Bool(b)) => {
                packed.cells.push(u64::from(*b))
            }
            (Type::Int, _) => return Err(wrong("an integer")),
            (Type::Bool, Value::Int(i @ (0 | 1))) => packed.cells.push(*i as u64),
            (Type::Bool, _) => return Err(wrong("a boolean")),
            (Type::Hash, Value::Int(i)) => {
                let narrow = u32::try_from(*i)
                    .or_else(|_| i32::try_from(*i).map(|v| v as u32))
                    .map_err(|_| ArgError(format!("argument {at}: {i} is not a 32-bit hash")))?;
                packed.cells.push(u64::from(narrow));
            }
            (Type::Hash, Value::Str(s)) => packed.cells.push(u64::from(joaat(s))),
            (Type::Hash, _) => return Err(wrong("a hash (integer) or a name (string)")),
            (Type::Cell, Value::Int(i)) => packed.cells.push(*i as u64),
            (Type::Cell, Value::Bool(b)) => packed.cells.push(u64::from(*b)),
            (Type::Cell, _) => return Err(wrong("an integer")),
            (Type::Float, Value::Float(f)) => packed.cells.push(f32_cell(*f as f32)),
            (Type::Float, Value::Int(i)) => packed.cells.push(f32_cell(*i as f32)),
            (Type::Float, _) => return Err(wrong("a number")),
            (Type::Entity, Value::Entity(e)) => packed.cells.extend([e.lo, e.hi]),
            (Type::Entity, Value::Nil) => packed.cells.extend([0, 0]),
            (Type::Entity, _) => return Err(wrong("an entity")),
            (Type::Vector3, Value::Vector3([x, y, z])) => {
                if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                    return Err(ArgError(format!(
                        "argument {at}: vector3 holds a non-finite number"
                    )));
                }
                packed.cells.push(f32_cell(*x) | f32_cell(*y) << 32);
                packed.cells.push(f32_cell(*z));
            }
            (Type::Vector3, _) => return Err(wrong("a vector3")),
            (Type::Str, Value::Str(s)) => {
                let owned = CString::new(s.as_str())
                    .map_err(|_| ArgError(format!("argument {at}: string holds a NUL byte")))?;
                // The heap buffer does not move when the CString does.
                packed.cells.push(owned.as_ptr() as usize as u64);
                packed.strings.push(owned);
            }
            (Type::Str, _) => return Err(wrong("a string")),
            (Type::Pointer, _) => {
                return Err(ArgError(format!(
                    "argument {at}: pointer parameters cannot be passed from scripts"
                )))
            }
            (Type::Void, _) => {
                return Err(ArgError(format!(
                    "argument {at}: void is not a parameter type"
                )))
            }
        }
    }
    if packed.cells.len() > MAX_ARG_CELLS {
        return Err(ArgError(format!(
            "too many argument cells ({}, the limit is {MAX_ARG_CELLS})",
            packed.cells.len()
        )));
    }
    Ok(packed)
}

/// Read a native's return value out of the cells it left. `cells` must hold
/// at least `ty.cells()` cells.
pub fn unpack_ret(ty: Type, cells: &[u64]) -> Value {
    let float = |cell: u64| f32::from_bits(cell as u32);
    match ty {
        Type::Void | Type::Pointer | Type::Str => Value::Nil,
        Type::Int => Value::Int(i64::from(cells[0] as u32 as i32)),
        Type::Hash => Value::Int(i64::from(cells[0] as u32)),
        Type::Cell => Value::Int(cells[0] as i64),
        Type::Bool => Value::Bool(cells[0] & 0xFF != 0),
        Type::Float => Value::Float(f64::from(float(cells[0]))),
        Type::Entity => Value::Entity(EntityRef {
            lo: cells[0],
            hi: cells[1],
        }),
        Type::Vector3 => Value::Vector3([float(cells[0]), float(cells[0] >> 32), float(cells[1])]),
    }
}

/// A signature a script spells out itself, for natives the table has no name
/// for. Type names are the lower-case ones [`Type::parse`] accepts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub params: Vec<Type>,
    pub ret: Type,
}

impl Signature {
    pub fn parse(params: &[&str], ret: &str) -> Result<Signature, String> {
        let ret_type = Type::parse(ret).ok_or_else(|| format!("unknown return type \"{ret}\""))?;
        if matches!(ret_type, Type::Pointer | Type::Str) {
            return Err(format!("return type \"{ret}\" is not supported"));
        }
        let mut parsed = Vec::with_capacity(params.len());
        for name in params {
            match Type::parse(name) {
                Some(Type::Void) | None => return Err(format!("unknown argument type \"{name}\"")),
                Some(Type::Pointer) => {
                    return Err("pointer arguments cannot be passed from scripts".to_string())
                }
                Some(ty) => parsed.push(ty),
            }
        }
        Ok(Signature {
            params: parsed,
            ret: ret_type,
        })
    }
}
