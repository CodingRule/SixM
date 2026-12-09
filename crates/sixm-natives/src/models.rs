//! Model names and their keys.
//!
//! GTA VI identifies a model (a vehicle, a character) by a 64-bit key, not by
//! the 32-bit name hash earlier games used, and the key cannot be computed
//! from the name with a public function. So SixM carries a table.

use std::collections::HashMap;
use std::sync::OnceLock;

const BUNDLED_TSV: &str = include_str!("../data/models-1794606036.tsv");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelKind {
    Vehicle,
    Ped,
}

impl ModelKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ModelKind::Vehicle => "vehicle",
            ModelKind::Ped => "ped",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub kind: ModelKind,
    /// Lower-case internal name, e.g. `airgator`.
    pub name: String,
    pub key: u64,
}

#[derive(Debug, Default)]
pub struct ModelCatalog {
    models: Vec<Model>,
    by_name: HashMap<String, usize>,
    by_key: HashMap<u64, usize>,
}

impl ModelCatalog {
    /// The catalog compiled into SixM.
    pub fn bundled() -> &'static ModelCatalog {
        static CATALOG: OnceLock<ModelCatalog> = OnceLock::new();
        CATALOG.get_or_init(|| {
            ModelCatalog::parse_tsv(BUNDLED_TSV).expect("the bundled model catalog is well-formed")
        })
    }

    /// Parse `kind <tab> name <tab> key` lines. `#` starts a comment.
    pub fn parse_tsv(text: &str) -> Result<ModelCatalog, String> {
        let mut catalog = ModelCatalog::default();
        for (number, line) in text.lines().enumerate() {
            let fail = |what: &str| format!("line {}: {what}", number + 1);
            let line = line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            let [kind, name, key] = fields[..] else {
                return Err(fail("expected 3 tab-separated fields"));
            };
            let kind = match kind {
                "vehicle" => ModelKind::Vehicle,
                "ped" => ModelKind::Ped,
                _ => return Err(fail("unknown kind")),
            };
            let key = crate::parse_hash(key).ok_or_else(|| fail("bad key"))?;
            catalog.insert(Model {
                kind,
                name: name.to_ascii_lowercase(),
                key,
            })?;
        }
        Ok(catalog)
    }

    /// Add a model. A name or key that is already present is an error.
    pub fn insert(&mut self, model: Model) -> Result<(), String> {
        let index = self.models.len();
        if self.by_name.contains_key(&model.name) {
            return Err(format!("model {} appears twice", model.name));
        }
        if self.by_key.contains_key(&model.key) {
            return Err(format!("model key {:#018X} appears twice", model.key));
        }
        self.by_name.insert(model.name.clone(), index);
        self.by_key.insert(model.key, index);
        self.models.push(model);
        Ok(())
    }

    pub fn to_tsv(&self) -> String {
        let mut out = String::new();
        for m in &self.models {
            out.push_str(&format!(
                "{}\t{}\t{:#018X}\n",
                m.kind.as_str(),
                m.name,
                m.key
            ));
        }
        out
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Model> {
        self.models.iter()
    }

    /// Look a model up by name, ignoring ASCII case.
    pub fn get(&self, name: &str) -> Option<&Model> {
        self.by_name
            .get(&name.to_ascii_lowercase())
            .map(|&i| &self.models[i])
    }

    pub fn get_by_key(&self, key: u64) -> Option<&Model> {
        self.by_key.get(&key).map(|&i| &self.models[i])
    }
}
