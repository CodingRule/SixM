//! The ban list: identifiers (as `GetPlayerIdentifiers` gives them, such as
//! `ip:203.0.113.7`) that may not join, with why and when.
//!
//! It lives in a JSON file beside the configuration, written again whole
//! after every change (to a temporary file, then renamed over the old one),
//! so it survives a restart and a crash in the middle of a write. A file
//! that cannot be read is an error at start: carrying on with an empty list
//! and writing it back would lose every ban in it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Longest identifier and reason kept, in characters.
pub const MAX_IDENTIFIER_LENGTH: usize = 128;
pub const MAX_REASON_LENGTH: usize = 256;

/// One banned identifier.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ban {
    pub identifier: String,
    pub reason: String,
    /// Unix time of the ban, in seconds.
    pub at: u64,
}

#[derive(Serialize, Deserialize)]
struct File {
    bans: Vec<Ban>,
}

/// The bans, by identifier, and where they are kept (`None`: in memory only).
#[derive(Debug, Default)]
pub struct Bans {
    list: BTreeMap<String, Ban>,
    path: Option<PathBuf>,
}

/// An identifier as the list keeps it: trimmed, and refused when empty, too
/// long, or holding control characters.
pub fn clean_identifier(identifier: &str) -> Option<String> {
    let identifier = identifier.trim();
    let ok = !identifier.is_empty()
        && identifier.chars().count() <= MAX_IDENTIFIER_LENGTH
        && !identifier.chars().any(char::is_control);
    ok.then(|| identifier.to_string())
}

fn clean_reason(reason: &str) -> String {
    let reason: String = reason
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_REASON_LENGTH)
        .collect();
    let reason = reason.trim();
    if reason.is_empty() {
        "Banned by the server.".to_string()
    } else {
        reason.to_string()
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Bans {
    /// The bans kept in `path`; none when the file does not exist yet. An
    /// error when it exists but cannot be read as a ban list.
    pub fn load(path: &Path) -> Result<Bans, String> {
        let mut bans = Bans {
            list: BTreeMap::new(),
            path: Some(path.to_path_buf()),
        };
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(bans),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let file: File = serde_json::from_str(&text).map_err(|e| {
            format!(
                "{}: not a ban list ({e}); fix the file or move it away",
                path.display()
            )
        })?;
        for ban in file.bans {
            if let Some(identifier) = clean_identifier(&ban.identifier) {
                bans.list
                    .insert(identifier.clone(), Ban { identifier, ..ban });
            }
        }
        Ok(bans)
    }

    /// The ban on any of `identifiers`, if there is one.
    pub fn find(&self, identifiers: &[String]) -> Option<&Ban> {
        identifiers.iter().find_map(|id| self.list.get(id.trim()))
    }

    /// Bans each of `identifiers` for `reason`. Gives how many were not banned
    /// already, or why the list could not be saved (the bans stay in effect
    /// until the server stops).
    pub fn ban(&mut self, identifiers: &[String], reason: &str) -> Result<usize, String> {
        let reason = clean_reason(reason);
        let at = now_secs();
        let mut added = 0;
        for identifier in identifiers.iter().filter_map(|i| clean_identifier(i)) {
            if !self.list.contains_key(&identifier) {
                added += 1;
            }
            self.list.insert(
                identifier.clone(),
                Ban {
                    identifier,
                    reason: reason.clone(),
                    at,
                },
            );
        }
        self.save()?;
        Ok(added)
    }

    /// Lifts the ban on `identifier`. Gives whether there was one, or why the
    /// list could not be saved.
    pub fn unban(&mut self, identifier: &str) -> Result<bool, String> {
        let Some(identifier) = clean_identifier(identifier) else {
            return Ok(false);
        };
        if self.list.remove(&identifier).is_none() {
            return Ok(false);
        }
        self.save()?;
        Ok(true)
    }

    /// Every ban, by identifier.
    pub fn all(&self) -> Vec<Ban> {
        self.list.values().cloned().collect()
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let file = File { bans: self.all() };
        let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, text + "\n")
            .and_then(|()| std::fs::rename(&temporary, path))
            .map_err(|e| format!("could not save the ban list to {}: {e}", path.display()))
    }
}
