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
//!   - a `vector3` passed by value is two cells: `x | y << 32`, then `z`;
//!   - an out-parameter is one cell, the address of a zeroed buffer of
//!     [`OUT_BUFFER_CELLS`] cells this crate owns for the call. What the
//!     native wrote there comes back after the call as an extra result.

use std::ffi::CString;
use std::fmt;

/// Most cells one call may pass.
pub const MAX_ARG_CELLS: usize = 64;
/// Most cells a native returns (an entity reference or a vector).
pub const MAX_RET_CELLS: usize = 2;
/// Cells each out-parameter's buffer has: more than any out type takes, so a
/// native that writes a little more than the signature says does not write
/// past the buffer. The cells past the declared width hold [`OUT_GUARD`].
pub const OUT_BUFFER_CELLS: usize = 4;
/// What the unused cells of an out buffer hold, to see a native write there.
pub const OUT_GUARD: u64 = 0x5A5A_5A5A_5A5A_5A5A;
/// Most out-parameters one call may have.
pub const MAX_OUT_PARAMS: usize = 16;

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
    /// A typed out-parameter: SixM passes the address of a buffer and gives
    /// the script what the native wrote there.
    Out(Out),
}

/// What an out-parameter's buffer is read as after the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    /// 32-bit signed integer in the first 4 bytes.
    Int,
    /// 32-bit hash in the first 4 bytes.
    Hash,
    /// The first 8 bytes.
    Cell,
    /// The first byte, non-zero is `true`.
    Bool,
    /// 32-bit float in the first 4 bytes.
    Float,
    /// 16 bytes, as a returned entity reference.
    Entity,
    /// Two cells, as a `vector3` passed by value: `x | y << 32`, then `z`.
    Vector3,
    /// Three cells, one 32-bit float at the start of each: `x`, `y`, `z`.
    Vector3Padded,
}

impl Out {
    /// Cells of the buffer this type reads.
    pub fn cells(self) -> usize {
        match self {
            Out::Entity | Out::Vector3 => 2,
            Out::Vector3Padded => 3,
            _ => 1,
        }
    }

    /// The value the native left in `buffer`.
    pub fn read(self, buffer: &[u64]) -> Value {
        let float = |cell: u64| f32::from_bits(cell as u32);
        match self {
            Out::Int => Value::Int(i64::from(buffer[0] as u32 as i32)),
            Out::Hash => Value::Int(i64::from(buffer[0] as u32)),
            Out::Cell => Value::Int(buffer[0] as i64),
            Out::Bool => Value::Bool(buffer[0] & 0xFF != 0),
            Out::Float => Value::Float(f64::from(float(buffer[0]))),
            Out::Entity => Value::Entity(EntityRef {
                lo: buffer[0],
                hi: buffer[1],
            }),
            Out::Vector3 => {
                Value::Vector3([float(buffer[0]), float(buffer[0] >> 32), float(buffer[1])])
            }
            Out::Vector3Padded => {
                Value::Vector3([float(buffer[0]), float(buffer[1]), float(buffer[2])])
            }
        }
    }
}

impl Type {
    /// Parse a type name as scripts write it in a signature: `void`, `bool`,
    /// `int32`, `int64`, `float`, `hash`, `string`, `entity`, `vector3`, and
    /// the out-parameters `out_int32`, `out_int64`, `out_hash`, `out_bool`,
    /// `out_float`, `out_entity`, `out_vector3`, `out_vector3_padded`.
    pub fn parse(name: &str) -> Option<Type> {
        Some(match name.trim() {
            "out_int" | "out_int32" | "out_uint32" | "out_int8" | "out_uint8" | "out_int16"
            | "out_uint16" => Type::Out(Out::Int),
            "out_hash" => Type::Out(Out::Hash),
            "out_any" | "out_int64" | "out_uint64" => Type::Out(Out::Cell),
            "out_bool" => Type::Out(Out::Bool),
            "out_float" => Type::Out(Out::Float),
            "out_entity" | "out_ped" | "out_vehicle" | "out_object" | "out_guid" => {
                Type::Out(Out::Entity)
            }
            "out_vector3" => Type::Out(Out::Vector3),
            "out_vector3_padded" => Type::Out(Out::Vector3Padded),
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
/// returned: string arguments and out-parameters point into it.
#[derive(Debug, Default)]
pub struct PackedArgs {
    cells: Vec<u64>,
    /// Owns the bytes the string cells point at.
    strings: Vec<CString>,
    /// The out-parameters' buffers, in signature order. Boxed, so the
    /// addresses in `cells` stay valid when the vector grows or moves.
    outs: Vec<(Out, Box<[u64; OUT_BUFFER_CELLS]>)>,
}

impl PackedArgs {
    pub fn cells(&self) -> &[u64] {
        &self.cells
    }

    /// How many string arguments the cells point at.
    pub fn string_count(&self) -> usize {
        self.strings.len()
    }

    /// How many out-parameters the cells point at.
    pub fn out_count(&self) -> usize {
        self.outs.len()
    }

    /// What the native wrote into the out-parameters, in signature order.
    /// An error when it wrote past what an out type declares: the signature
    /// is wrong, and the values cannot be trusted.
    pub fn outputs(&self) -> Result<Vec<Value>, ArgError> {
        self.outs
            .iter()
            .enumerate()
            .map(|(index, (out, buffer))| {
                if buffer[out.cells()..].iter().any(|&cell| cell != OUT_GUARD) {
                    return Err(ArgError(format!(
                        "out-parameter {}: the native wrote more than its type holds; check the signature",
                        index + 1
                    )));
                }
                Ok(out.read(&buffer[..]))
            })
            .collect()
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

/// Pack `values` as the arguments of a native taking `params`. An
/// out-parameter takes no value: `values` holds one per other parameter, in
/// order, and each out-parameter gets a zeroed buffer of its own.
///
/// Conversions are strict on purpose: a wrong cell can crash the game, so a
/// value of the wrong kind is an error, not a guess.
pub fn pack_args(params: &[Type], values: &[Value]) -> Result<PackedArgs, ArgError> {
    let inputs = params.iter().filter(|t| !matches!(t, Type::Out(_))).count();
    if inputs != values.len() {
        return Err(ArgError(format!(
            "expected {inputs} argument(s), got {}",
            values.len()
        )));
    }
    let outs = params.len() - inputs;
    if outs > MAX_OUT_PARAMS {
        return Err(ArgError(format!(
            "too many out-parameters ({outs}, the limit is {MAX_OUT_PARAMS})"
        )));
    }
    let mut packed = PackedArgs::default();
    let mut values = values.iter();
    for (index, ty) in params.iter().enumerate() {
        let at = index + 1;
        if let Type::Out(out) = ty {
            let mut buffer = Box::new([OUT_GUARD; OUT_BUFFER_CELLS]);
            buffer[..out.cells()].fill(0);
            packed.cells.push(buffer.as_ptr() as usize as u64);
            packed.outs.push((*out, buffer));
            continue;
        }
        let Some(value) = values.next() else {
            unreachable!("counted above")
        };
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
            (Type::Out(_), _) => unreachable!("handled above"),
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
        Type::Void | Type::Pointer | Type::Str | Type::Out(_) => Value::Nil,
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
    /// How many values a script passes: one per parameter but the
    /// out-parameters.
    pub fn inputs(&self) -> usize {
        self.params
            .iter()
            .filter(|t| !matches!(t, Type::Out(_)))
            .count()
    }

    pub fn parse(params: &[&str], ret: &str) -> Result<Signature, String> {
        let ret_type = Type::parse(ret).ok_or_else(|| format!("unknown return type \"{ret}\""))?;
        if matches!(ret_type, Type::Pointer | Type::Str | Type::Out(_)) {
            return Err(format!("return type \"{ret}\" is not supported"));
        }
        let mut parsed = Vec::with_capacity(params.len());
        for name in params {
            match Type::parse(name) {
                Some(Type::Void) | None => return Err(format!("unknown argument type \"{name}\"")),
                Some(Type::Pointer) => {
                    return Err("untyped pointer arguments cannot be passed from scripts; \
                                an out-parameter with a type (out_int32, out_float, ...) can"
                        .to_string())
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
