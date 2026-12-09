//! Calling game natives, without the game.
//!
//! A native is a game function that scripts can call. This crate turns script
//! values into the 8-byte cells a native takes and turns the cells it returns
//! back into values. It never calls anything itself: the caller hands the
//! cells to whatever is hooked into the game (see `sixm-client`'s
//! `GameBridge`).
//!
//! SixM carries no table of natives. A script names a native by its id and
//! spells out the signature itself (see [`Signature`]).
//!
//! Cell layouts:
//!   - every argument and return value is made of 8-byte cells;
//!   - an entity reference (ped, vehicle, object) is 16 bytes, two cells;
//!   - a `vector3` passed by value is two cells: `x | y << 32`, then `z`.

use std::ffi::CString;
use std::fmt;

/// Most cells one call may pass.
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
    /// One opaque 64-bit cell.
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
    /// A pointer the native reads or writes through. Scripts cannot pass one.
    Pointer,
}

impl Type {
    /// Parse a type name as scripts write it in a signature: `void`, `bool`,
    /// `int32`, `int64`, `float`, `hash`, `string`, `entity`, `vector3`.
    pub fn parse(name: &str) -> Option<Type> {
        Some(match name.trim() {
            "void" => Type::Void,
            "int" | "int32" | "uint32" | "int8" | "uint8" | "int16" | "uint16" => Type::Int,
            "hash" => Type::Hash,
            "any" | "int64" | "uint64" => Type::Cell,
            "bool" => Type::Bool,
            "float" => Type::Float,
            "entity" | "ped" | "vehicle" | "object" | "guid" => Type::Entity,
            "vector3" => Type::Vector3,
            "string" => Type::Str,
            "pointer" => Type::Pointer,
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

/// A native id as scripts write it: hex digits, with or without `0x`.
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

/// The signature of a native, as the script calling it spells it out. Type
/// names are the ones [`Type::parse`] accepts.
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
