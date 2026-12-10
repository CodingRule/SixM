use sixm_natives::{
    joaat, pack_args, parse_hash, unpack_ret, EntityRef, Signature, Type, Value, MAX_ARG_CELLS,
};

#[test]
fn arguments_pack_into_the_documented_cells() {
    let entity = EntityRef {
        lo: 0x1111_2222_3333_4444,
        hi: 0x5555_6666_7777_8888,
    };
    let packed = pack_args(
        &[
            Type::Entity,
            Type::Vector3,
            Type::Bool,
            Type::Float,
            Type::Int,
            Type::Hash,
            Type::Cell,
        ],
        &[
            Value::Entity(entity),
            Value::Vector3([1.0, 2.0, 3.0]),
            Value::Bool(true),
            Value::Float(0.5),
            Value::Int(-1),
            Value::Str("Some_Name".into()),
            Value::Int(-2),
        ],
    )
    .unwrap();
    assert_eq!(
        packed.cells(),
        &[
            entity.lo,
            entity.hi,
            u64::from(1.0f32.to_bits()) | u64::from(2.0f32.to_bits()) << 32,
            u64::from(3.0f32.to_bits()),
            1,
            u64::from(0.5f32.to_bits()),
            0xFFFF_FFFF,
            u64::from(joaat("some_name")),
            (-2i64) as u64,
        ]
    );
}

#[test]
fn string_arguments_point_at_nul_terminated_bytes() {
    let packed = pack_args(&[Type::Str], &[Value::Str("hello".into())]).unwrap();
    assert_eq!(packed.string_count(), 1);
    let pointer = packed.cells()[0] as usize as *const std::ffi::c_char;
    // SAFETY: `packed` is alive and owns the buffer the cell points at.
    let text = unsafe { std::ffi::CStr::from_ptr(pointer) };
    assert_eq!(text.to_str(), Ok("hello"));
    assert!(pack_args(&[Type::Str], &[Value::Str("a\0b".into())]).is_err());
}

#[test]
fn wrong_arguments_are_errors_not_guesses() {
    let err = |params: &[Type], values: &[Value]| pack_args(params, values).unwrap_err().0;
    assert!(err(&[Type::Int], &[]).contains("expected 1 argument(s), got 0"));
    assert!(err(&[Type::Int], &[Value::Float(1.5)]).contains("expected an integer"));
    assert!(err(&[Type::Int], &[Value::Int(1 << 40)]).contains("does not fit 32 bits"));
    assert!(err(&[Type::Bool], &[Value::Int(2)]).contains("expected a boolean"));
    assert!(err(&[Type::Entity], &[Value::Int(7)]).contains("expected an entity"));
    assert!(err(&[Type::Vector3], &[Value::Vector3([f32::NAN, 0.0, 0.0])]).contains("non-finite"));
    assert!(err(&[Type::Pointer], &[Value::Int(0)]).contains("pointer"));
    // A missing entity is the null reference, as scripts pass it.
    let null = pack_args(&[Type::Entity], &[Value::Nil]).unwrap();
    assert_eq!(null.cells(), &[0, 0]);
    // Unsigned 32-bit values are accepted for int, the way hashes are often written.
    let wide = pack_args(&[Type::Int], &[Value::Int(0xFFFF_FFFF)]).unwrap();
    assert_eq!(wide.cells(), &[0xFFFF_FFFF]);
    // One call cannot pass more cells than the limit.
    let many = vec![Type::Entity; MAX_ARG_CELLS / 2 + 1];
    let values = vec![Value::Nil; many.len()];
    assert!(err(&many, &values).contains("too many argument cells"));
}

#[test]
fn return_cells_unpack_by_type() {
    let x = u64::from(10.5f32.to_bits()) | u64::from((-2.0f32).to_bits()) << 32;
    let z = u64::from(30.0f32.to_bits());
    assert_eq!(
        unpack_ret(Type::Vector3, &[x, z]),
        Value::Vector3([10.5, -2.0, 30.0])
    );
    assert_eq!(
        unpack_ret(Type::Entity, &[1, 2]),
        Value::Entity(EntityRef { lo: 1, hi: 2 })
    );
    assert_eq!(
        unpack_ret(Type::Int, &[0xDEAD_BEEF_FFFF_FFFF]),
        Value::Int(-1)
    );
    assert_eq!(
        unpack_ret(Type::Hash, &[0xFFFF_FFFF]),
        Value::Int(0xFFFF_FFFF)
    );
    // Only the low byte of a bool cell is meaningful.
    assert_eq!(unpack_ret(Type::Bool, &[0xABCD_EF00]), Value::Bool(false));
    assert_eq!(unpack_ret(Type::Bool, &[0x0000_0101]), Value::Bool(true));
    assert_eq!(
        unpack_ret(Type::Float, &[u64::from(1.25f32.to_bits())]),
        Value::Float(1.25)
    );
    assert_eq!(unpack_ret(Type::Void, &[]), Value::Nil);
}

#[test]
fn the_name_hash_is_jenkins_one_at_a_time_over_lower_case() {
    // Reference values of the public one-at-a-time algorithm.
    assert_eq!(joaat("a"), 0xCA2E_9442);
    assert_eq!(
        joaat(
            "The quick brown fox jumps over the lazy dog"
                .to_lowercase()
                .as_str()
        ),
        joaat("THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG")
    );
    assert_eq!(joaat("adder"), joaat("ADDER"));
    assert_ne!(joaat("adder"), joaat("adde"));
    assert_eq!(joaat(""), 0);
}

#[test]
fn ids_parse_with_or_without_prefix() {
    assert_eq!(
        parse_hash("0x6C660BB25792A0F9"),
        Some(0x6C66_0BB2_5792_A0F9)
    );
    assert_eq!(parse_hash("ff"), Some(255));
    assert_eq!(parse_hash(""), None);
    assert_eq!(parse_hash("0x"), None);
    assert_eq!(parse_hash("0x1FFFFFFFFFFFFFFFF"), None);
    assert_eq!(parse_hash("xyz"), None);
}

#[test]
fn signatures_parse_and_refuse_pointers() {
    let sig = Signature::parse(&["ped", "bool", "vector3", "int32"], "void").unwrap();
    assert_eq!(
        sig.params,
        vec![Type::Entity, Type::Bool, Type::Vector3, Type::Int]
    );
    assert_eq!(sig.ret, Type::Void);
    assert!(Signature::parse(&["pointer"], "void").is_err());
    assert!(Signature::parse(&["nonsense"], "void").is_err());
    assert!(Signature::parse(&["void"], "void").is_err());
    assert!(Signature::parse(&[], "string").is_err());
    assert_eq!(
        Type::Entity.cells() + Type::Vector3.cells() + Type::Float.cells(),
        5
    );
}

#[test]
fn out_parameters_take_no_value_and_point_at_zeroed_buffers() {
    use sixm_natives::{Out, OUT_BUFFER_CELLS, OUT_GUARD};
    let sig =
        Signature::parse(&["int32", "out_float", "out_vector3", "out_entity"], "bool").unwrap();
    assert_eq!(sig.inputs(), 1);
    let packed = pack_args(&sig.params, &[Value::Int(5)]).unwrap();
    assert_eq!(packed.cells().len(), 4);
    assert_eq!(packed.cells()[0], 5);
    assert_eq!(packed.out_count(), 3);
    // Each pointer is a buffer of its own: zeroed for its type, guarded past it.
    for (cell, out) in packed.cells()[1..]
        .iter()
        .zip([Out::Float, Out::Vector3, Out::Entity])
    {
        // SAFETY: the buffer is owned by `packed`, alive here, OUT_BUFFER_CELLS long.
        let buffer =
            unsafe { std::slice::from_raw_parts(*cell as usize as *const u64, OUT_BUFFER_CELLS) };
        assert!(buffer[..out.cells()].iter().all(|&c| c == 0));
        assert!(buffer[out.cells()..].iter().all(|&c| c == OUT_GUARD));
    }
    // Untouched by a native, they read as zero values.
    assert_eq!(
        packed.outputs().unwrap(),
        vec![
            Value::Float(0.0),
            Value::Vector3([0.0, 0.0, 0.0]),
            Value::Entity(EntityRef::default())
        ]
    );
}

#[test]
fn out_values_are_read_as_their_type_says() {
    use sixm_natives::Out;
    let f = |v: f32| u64::from(v.to_bits());
    assert_eq!(Out::Int.read(&[u64::from(-3i32 as u32)]), Value::Int(-3));
    assert_eq!(Out::Hash.read(&[0xDEAD_BEEF]), Value::Int(0xDEAD_BEEF));
    assert_eq!(Out::Cell.read(&[u64::MAX]), Value::Int(-1));
    assert_eq!(
        Out::Bool.read(&[0x0100]),
        Value::Bool(false),
        "only the first byte counts"
    );
    assert_eq!(Out::Bool.read(&[1]), Value::Bool(true));
    assert_eq!(Out::Float.read(&[f(2.5)]), Value::Float(2.5));
    assert_eq!(
        Out::Vector3.read(&[f(1.0) | f(2.0) << 32, f(3.0)]),
        Value::Vector3([1.0, 2.0, 3.0])
    );
    assert_eq!(
        Out::Vector3Padded.read(&[f(1.0), f(2.0), f(3.0)]),
        Value::Vector3([1.0, 2.0, 3.0])
    );
    assert_eq!(
        Out::Entity.read(&[7, 9]),
        Value::Entity(EntityRef { lo: 7, hi: 9 })
    );
}

#[test]
fn a_native_writing_past_an_out_type_is_an_error_not_a_value() {
    let sig = Signature::parse(&["out_int32"], "void").unwrap();
    let packed = pack_args(&sig.params, &[]).unwrap();
    // What a native with a wrong signature does: it writes two cells where
    // the script said one.
    let buffer = packed.cells()[0] as usize as *mut u64;
    // SAFETY: the buffer is owned by `packed`, alive here, and longer than 2 cells.
    unsafe {
        buffer.write(42);
        buffer.add(1).write(43);
    }
    let error = packed.outputs().unwrap_err().0;
    assert!(
        error.contains("out-parameter 1") && error.contains("check the signature"),
        "{error}"
    );
}

#[test]
fn out_types_parse_and_untyped_pointers_stay_refused() {
    use sixm_natives::{Out, MAX_OUT_PARAMS};
    assert_eq!(Type::parse("out_int32"), Some(Type::Out(Out::Int)));
    assert_eq!(
        Type::parse("out_vector3_padded"),
        Some(Type::Out(Out::Vector3Padded))
    );
    assert_eq!(Type::parse("out_ped"), Some(Type::Out(Out::Entity)));
    assert!(
        Signature::parse(&[], "out_int32").is_err(),
        "an out type is not a return type"
    );
    let refused = Signature::parse(&["pointer"], "void").unwrap_err();
    assert!(
        refused.contains("untyped") && refused.contains("out_int32"),
        "{refused}"
    );
    let many = vec!["out_int32"; MAX_OUT_PARAMS + 1];
    let sig = Signature::parse(&many, "void").unwrap();
    assert!(pack_args(&sig.params, &[])
        .unwrap_err()
        .0
        .contains("too many out-parameters"));
}
