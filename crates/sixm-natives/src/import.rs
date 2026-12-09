//! Reads the ScriptHook VI NativeDB (`nativedb/db/<build>/natives.json`) and
//! keeps the part SixM can use.
//!
//! Kept: natives with a name, whose types SixM understands and whose cell
//! counts agree with what the NativeDB measured in the executable. Dropped:
//! unnamed natives, names the NativeDB itself says contradict the binary
//! (`guide-order-conflict`), and natives it marks as never to be called
//! (`verified-deny`). Addresses are not kept: SixM never needs them, the
//! program hooked into the game binds names to code.

use serde_json::Value as Json;

use crate::{Native, NativeDb, Param, Type};

/// What an import kept and why it dropped the rest.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub total: usize,
    pub kept: usize,
    pub unnamed: usize,
    /// Names that contradict the binary, per the NativeDB.
    pub conflicting_names: usize,
    /// Natives the NativeDB says must not be called.
    pub denied: usize,
    /// `(name, reason)` for natives dropped for any other reason.
    pub unsupported: Vec<(String, String)>,
}

fn text<'a>(value: &'a Json, key: &str) -> &'a str {
    value.get(key).and_then(Json::as_str).unwrap_or("")
}

fn convert(namespace: &str, hash: u64, entry: &Json) -> Result<Native, String> {
    let name = text(entry, "name");
    let vi = entry.get("vi").ok_or("no \"vi\" section")?;
    let ret_name = text(entry, "return_type");
    let ret = Type::parse(ret_name)
        .filter(|t| !matches!(t, Type::Pointer | Type::Str))
        .ok_or_else(|| format!("return type {ret_name}"))?;

    let measured: Vec<u64> = vi
        .get("cells")
        .and_then(Json::as_array)
        .map(|cells| cells.iter().filter_map(Json::as_u64).collect())
        .unwrap_or_default();
    let listed = entry
        .get("params")
        .and_then(Json::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if listed.len() != measured.len() {
        return Err("parameter list and measured cells differ in length".to_string());
    }
    let mut params = Vec::with_capacity(listed.len());
    for (param, cells) in listed.iter().zip(&measured) {
        let type_name = text(param, "type");
        let param_name = text(param, "name");
        let ty = Type::parse(type_name)
            .filter(|t| *t != Type::Void)
            .ok_or_else(|| format!("parameter type {type_name}"))?;
        if ty.cells() as u64 != *cells {
            return Err(format!(
                "parameter {param_name} ({type_name}) measured as {cells} cell(s)"
            ));
        }
        if param_name.is_empty() || param_name.contains([' ', ',', '\t']) {
            return Err("unusable parameter name".to_string());
        }
        params.push(Param {
            ty,
            type_name: type_name.to_string(),
            name: param_name.to_string(),
        });
    }
    let native = Native {
        hash,
        namespace: namespace.to_string(),
        name: name.to_string(),
        params,
        ret,
        ret_name: ret_name.to_string(),
        confidence: text(vi, "confidence").to_string(),
    };
    let argc = vi.get("argc").and_then(Json::as_u64);
    if argc != Some(native.arg_cells() as u64) {
        return Err("argument cell count disagrees with the executable".to_string());
    }
    let retc = vi.get("retc").and_then(Json::as_u64);
    if retc != Some(native.ret_cells() as u64) {
        return Err("return cell count disagrees with the executable".to_string());
    }
    Ok(native)
}

/// Convert the text of a ScriptHook VI `natives.json`.
pub fn from_scripthook_json(json: &str) -> Result<(NativeDb, ImportReport), String> {
    let root: Json = serde_json::from_str(json).map_err(|e| format!("not valid JSON: {e}"))?;
    let namespaces = root.as_object().ok_or("expected an object of namespaces")?;
    let mut report = ImportReport::default();
    let mut natives: Vec<Native> = Vec::new();
    let mut build = String::new();
    let mut seen = std::collections::HashSet::new();
    let mut denied = Vec::new();
    for (namespace, entries) in namespaces {
        let entries = entries
            .as_object()
            .ok_or_else(|| format!("namespace {namespace} is not an object"))?;
        for (hash_text, entry) in entries {
            report.total += 1;
            let name = text(entry, "name").to_string();
            let hash = crate::parse_hash(hash_text);
            let confidence = entry
                .get("vi")
                .map(|vi| text(vi, "confidence"))
                .unwrap_or("");
            // Off limits whether or not it has a name SixM keeps.
            if confidence == "verified-deny"
                || crate::DENIED_NAMESPACES.contains(&namespace.as_str())
            {
                denied.extend(hash);
            }
            match confidence {
                "unnamed" => {
                    report.unnamed += 1;
                    continue;
                }
                "guide-order-conflict" => {
                    report.conflicting_names += 1;
                    continue;
                }
                "verified-deny" => {
                    report.denied += 1;
                    continue;
                }
                _ => {}
            }
            if build.is_empty() {
                build = text(entry, "build").to_string();
            }
            let Some(hash) = hash else {
                report.unsupported.push((name, "bad hash".to_string()));
                continue;
            };
            if name.is_empty() || !seen.insert(name.clone()) {
                report
                    .unsupported
                    .push((name, "empty or repeated name".to_string()));
                continue;
            }
            match convert(namespace, hash, entry) {
                Ok(native) => natives.push(native),
                Err(reason) => report.unsupported.push((name, reason)),
            }
        }
    }
    natives.sort_by(|a, b| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name)));
    report.kept = natives.len();
    let mut db = NativeDb::from_natives(&build, natives)?;
    db.deny(denied);
    Ok((db, report))
}
