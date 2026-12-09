use sixm_natives::import::from_scripthook_json;
use sixm_natives::models::ModelKind;
use sixm_natives::{
    joaat, pack_args, parse_hash, unpack_ret, EntityRef, ModelCatalog, NativeDb, Signature, Type,
    Value, MAX_ARG_CELLS, MAX_RET_CELLS,
};

#[test]
fn the_bundled_table_loads_and_is_consistent() {
    let db = NativeDb::bundled();
    assert_eq!(db.build(), "1.0.2.1");
    assert!(
        db.len() > 2000,
        "only {} natives in the bundled table",
        db.len()
    );
    for native in db.iter() {
        assert!(!native.name.is_empty());
        assert_eq!(
            native.name,
            native.name.to_ascii_uppercase(),
            "names are upper-case"
        );
        assert!(native.arg_cells() <= MAX_ARG_CELLS, "{}", native.name);
        assert!(native.ret_cells() <= MAX_RET_CELLS, "{}", native.name);
        assert!(
            !native.confidence.is_empty() && native.confidence != "unnamed",
            "{}",
            native.name
        );
        assert_ne!(native.confidence, "guide-order-conflict", "{}", native.name);
        assert_eq!(
            db.get_by_hash(native.hash).map(|n| &n.name),
            Some(&native.name)
        );
    }
}

#[test]
fn the_bundled_table_round_trips_through_its_own_format() {
    let db = NativeDb::bundled();
    let again = NativeDb::parse_tsv(&format!("#build {}\n{}", db.build(), db.to_tsv())).unwrap();
    assert_eq!(again.len(), db.len());
    assert!(db.iter().zip(again.iter()).all(|(a, b)| a == b));
    assert_eq!(again.denied_count(), db.denied_count());
}

#[test]
fn well_known_natives_have_the_measured_shapes() {
    let db = NativeDb::bundled();
    let coords = db.get("GET_ENTITY_COORDS").unwrap();
    assert_eq!(
        coords.signature(),
        "Vector3 GET_ENTITY_COORDS(Entity entity, BOOL alive)"
    );
    assert_eq!((coords.arg_cells(), coords.ret_cells()), (3, 2));
    assert_eq!(coords.hash, 0x6C66_0BB2_5792_A0F9);
    assert!(coords.callable().is_ok());

    let ped = db.get("PLAYER_PED_ID").unwrap();
    assert_eq!(
        (ped.arg_cells(), ped.ret_cells(), ped.ret),
        (0, 2, Type::Entity)
    );

    let set = db.get("SET_ENTITY_COORDS").unwrap();
    assert_eq!(set.arg_cells(), 9);
    assert!(db.get("get_entity_coords").is_none(), "lookups are exact");
}

#[test]
fn network_natives_and_pointer_parameters_are_refused() {
    let db = NativeDb::bundled();
    let network: Vec<_> = db.iter().filter(|n| n.namespace == "NETWORK").collect();
    assert!(!network.is_empty());
    for native in network {
        let reason = native.callable().unwrap_err();
        assert!(reason.contains("NETWORK"), "{reason}");
    }
    // Unnamed NETWORK natives and the ones the NativeDB says never to call are denied by id.
    let named_network = db.iter().filter(|n| n.namespace == "NETWORK").count();
    assert!(db.denied_count() > named_network);
    assert!(db
        .iter()
        .filter(|n| n.namespace == "NETWORK")
        .all(|n| db.is_denied(n.hash)));
    assert!(!db.is_denied(db.get("GET_ENTITY_COORDS").unwrap().hash));
    let cover = db.get("TASK_ENTER_COVER").unwrap();
    assert!(cover.callable().unwrap_err().contains("pointer"));
}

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
            Value::Str("Story000".into()),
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
            u64::from(joaat("story000")),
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
    // Only the low byte of a BOOL cell is meaningful.
    assert_eq!(unpack_ret(Type::Bool, &[0xABCD_EF00]), Value::Bool(false));
    assert_eq!(unpack_ret(Type::Bool, &[0x0000_0101]), Value::Bool(true));
    assert_eq!(
        unpack_ret(Type::Float, &[u64::from(1.25f32.to_bits())]),
        Value::Float(1.25)
    );
    assert_eq!(unpack_ret(Type::Void, &[]), Value::Nil);
}

#[test]
fn joaat_matches_known_hashes() {
    // Values listed in the NativeDB weapon and loadout tables.
    assert_eq!(joaat("LOADOUT_ALLIGATOR"), 0xE108_7D2F);
    assert_eq!(joaat("loadout_alligator"), 0xE108_7D2F);
    assert_eq!(
        joaat("WEAPONKIT_AUTORIFLE_ASSAULT_CHARACTER_PETE_01"),
        0x2C65_966E
    );
    assert_eq!(joaat(""), 0);
}

#[test]
fn hashes_parse_with_or_without_prefix() {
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
fn explicit_signatures_parse_and_refuse_pointers() {
    let sig = Signature::parse(&["ped", "bool", "vector3", "int32"], "void").unwrap();
    assert_eq!(
        sig.params,
        vec![Type::Entity, Type::Bool, Type::Vector3, Type::Int]
    );
    assert_eq!(sig.ret, Type::Void);
    assert!(Signature::parse(&["pointer"], "void").is_err());
    assert!(Signature::parse(&["int*"], "void").is_err());
    assert!(Signature::parse(&["nonsense"], "void").is_err());
    assert!(Signature::parse(&[], "string").is_err());
}

#[test]
fn the_model_catalog_resolves_names_and_keys() {
    let models = ModelCatalog::bundled();
    assert!(models.len() > 1000);
    let airgator = models.get("AirGator").unwrap();
    assert_eq!(airgator.kind, ModelKind::Vehicle);
    assert_eq!(airgator.key, 0x1088_0FEC_5B24_5C35);
    assert_eq!(
        models.get_by_key(airgator.key).map(|m| m.name.as_str()),
        Some("airgator")
    );
    let alligator = models.get("a_c_alligator_01").unwrap();
    assert_eq!(alligator.kind, ModelKind::Ped);
    assert!(models.get("no_such_model").is_none());
    let again = ModelCatalog::parse_tsv(&models.to_tsv()).unwrap();
    assert_eq!(again.len(), models.len());
}

const SAMPLE: &str = r#"{
  "ENTITY": {
    "0x6C660BB25792A0F9": {
      "name": "GET_ENTITY_COORDS",
      "params": [{"type": "Entity", "name": "entity"}, {"type": "BOOL", "name": "alive"}],
      "return_type": "Vector3", "build": "1.0.2.1",
      "vi": {"rva": "0x1", "argc": 3, "retc": 2, "cells": [2, 1], "confidence": "verified-medium"}
    },
    "0x0000000000000001": {
      "name": "WRONG_CELLS",
      "params": [{"type": "Entity", "name": "entity"}],
      "return_type": "void", "build": "1.0.2.1",
      "vi": {"rva": "0x2", "argc": 1, "retc": 0, "cells": [1], "confidence": "guide"}
    },
    "0x0000000000000002": {
      "name": "CONTRADICTED",
      "params": [], "return_type": "void", "build": "1.0.2.1",
      "vi": {"rva": "0x3", "argc": 0, "retc": 0, "cells": [], "confidence": "guide-order-conflict"}
    },
    "0x0000000000000003": {
      "name": "NEVER_CALL",
      "params": [], "return_type": "void", "build": "1.0.2.1",
      "vi": {"rva": "0x4", "argc": 0, "retc": 0, "cells": [], "confidence": "verified-deny"}
    }
  },
  "_UNNAMED": {
    "0x0000000000000004": {
      "name": "_0x0000000000000004",
      "params": [], "return_type": "void", "build": "1.0.2.1",
      "vi": {"rva": "0x5", "argc": 0, "retc": 0, "cells": [], "confidence": "unnamed"}
    }
  }
}"#;

#[test]
fn the_importer_keeps_only_what_adds_up() {
    let (db, report) = from_scripthook_json(SAMPLE).unwrap();
    assert_eq!(db.len(), 1);
    assert_eq!(db.build(), "1.0.2.1");
    assert!(db.get("GET_ENTITY_COORDS").is_some());
    assert_eq!(report.total, 5);
    assert_eq!(report.kept, 1);
    assert_eq!(report.unnamed, 1);
    assert_eq!(report.conflicting_names, 1);
    assert_eq!(report.denied, 1);
    assert_eq!(report.unsupported.len(), 1);
    assert_eq!(report.unsupported[0].0, "WRONG_CELLS");
    // The denied native is gone from the table but its id is still refused.
    assert!(db.is_denied(3));
    assert!(db.get_by_hash(3).is_none());
    assert!(db.to_tsv().contains("!deny\t0x0000000000000003"));
    // Addresses never reach SixM's format.
    assert!(!db.to_tsv().contains("0x1\t"));
    assert!(from_scripthook_json("[]").is_err());
}
