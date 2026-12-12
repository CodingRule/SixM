//! What the launcher remembers between runs. One JSON file.

use std::path::Path;

use serde::{Deserialize, Serialize};
use sixm_master::{clean_text, join_address, split_address};

/// Master lists a fresh install reads: the community list published from the
/// SixM repository (`servers/` there; see `docs/server-list.md`).
pub const DEFAULT_MASTERS: &[&str] = &["https://derpyleader.github.io/SixM/servers.json"];

const MAX_FAVORITES: usize = 200;
const MAX_HISTORY: usize = 30;
const MAX_MASTERS: usize = 8;
const MAX_PLAYER_NAME: usize = 32;

/// A server the player joined before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recent {
    pub address: String,
    #[serde(default)]
    pub secure: bool,
    /// The server's name when it was last joined.
    #[serde(default)]
    pub name: String,
    /// Seconds since the Unix epoch.
    #[serde(default)]
    pub joined_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// The name the player joins servers with.
    pub player_name: String,
    /// Master list addresses.
    pub masters: Vec<String>,
    /// Favourite servers, as `host:port`.
    pub favorites: Vec<String>,
    /// Most recent first.
    pub history: Vec<Recent>,
    /// The optional game runtime used for development (`docs/runtimes.md`).
    pub runtime: crate::runtime::RuntimeSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            player_name: "Player".to_string(),
            masters: DEFAULT_MASTERS.iter().map(|m| m.to_string()).collect(),
            favorites: Vec::new(),
            history: Vec::new(),
            runtime: Default::default(),
        }
    }
}

/// `host:port` in one spelling, so the same server is not kept twice.
pub fn canonical_address(address: &str) -> Option<String> {
    let (host, port) = split_address(address, crate::DEFAULT_GAME_PORT)?;
    Some(join_address(&host.to_ascii_lowercase(), port))
}

impl Settings {
    /// Read the file. A missing or unreadable file gives the defaults: the
    /// launcher must start whatever state its settings are in.
    pub fn load(path: &Path) -> Settings {
        let mut settings: Settings = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        // Migrate the previous built-in list before tidy deduplicates saved URLs.
        for master in &mut settings.masters {
            if master == "https://codingrule.github.io/SixM/servers.json" {
                *master = DEFAULT_MASTERS[0].to_owned();
            }
        }
        settings.tidy();
        settings
    }

    /// Write the file, by way of a temporary one so a crash cannot leave half of it.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, text).map_err(|e| e.to_string())?;
        std::fs::rename(&temporary, path).map_err(|e| e.to_string())
    }

    /// Bring every field back within its limits. Called after loading and after every change.
    pub fn tidy(&mut self) {
        self.player_name = clean_text(&self.player_name, MAX_PLAYER_NAME);
        if self.player_name.is_empty() {
            self.player_name = "Player".to_string();
        }

        let mut masters = Vec::new();
        for master in &self.masters {
            if let Ok(url) = sixm_master::client::normalize_url(master) {
                if !masters.contains(&url) {
                    masters.push(url);
                }
            }
        }
        masters.truncate(MAX_MASTERS);
        self.masters = masters;

        let mut favorites = Vec::new();
        for favorite in &self.favorites {
            if let Some(address) = canonical_address(favorite) {
                if !favorites.contains(&address) {
                    favorites.push(address);
                }
            }
        }
        favorites.truncate(MAX_FAVORITES);
        self.favorites = favorites;

        let mut history: Vec<Recent> = Vec::new();
        for recent in &self.history {
            let Some(address) = canonical_address(&recent.address) else {
                continue;
            };
            if history.iter().any(|h| h.address == address) {
                continue;
            }
            history.push(Recent {
                address,
                secure: recent.secure,
                name: clean_text(&recent.name, sixm_master::MAX_NAME_LENGTH),
                joined_at: recent.joined_at,
            });
        }
        history.truncate(MAX_HISTORY);
        self.history = history;

        self.runtime.tidy();
    }

    pub fn is_favorite(&self, address: &str) -> bool {
        canonical_address(address).is_some_and(|a| self.favorites.contains(&a))
    }

    /// Add or remove a favourite. Returns whether it is one now; `None` for a bad address.
    pub fn set_favorite(&mut self, address: &str, favorite: bool) -> Option<bool> {
        let address = canonical_address(address)?;
        self.favorites.retain(|f| *f != address);
        if favorite {
            self.favorites.insert(0, address);
        }
        self.tidy();
        Some(favorite)
    }

    /// Put a server at the top of the history.
    pub fn remember(&mut self, address: &str, secure: bool, name: &str, joined_at: u64) {
        let Some(address) = canonical_address(address) else {
            return;
        };
        self.history.retain(|h| h.address != address);
        self.history.insert(
            0,
            Recent {
                address,
                secure,
                name: name.to_string(),
                joined_at,
            },
        );
        self.tidy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_the_old_community_list_without_losing_custom_lists() {
        let current = "https://derpyleader.github.io/SixM/servers.json";
        assert_eq!(Settings::default().masters, [current]);
        let path = std::env::temp_dir().join(format!("sixm-list-{}.json", std::process::id()));
        let custom = "https://example.org/servers.json";
        let mut settings = Settings {
            masters: vec![
                custom.into(),
                "https://codingrule.github.io/SixM/servers.json".into(),
                current.into(),
            ],
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).masters, [custom, current]);
        settings.masters.clear();
        settings.save(&path).unwrap();
        assert!(Settings::load(&path).masters.is_empty());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_missing_or_broken_file_gives_the_defaults() {
        let dir = std::env::temp_dir().join(format!("sixm-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("deep/settings.json");
        assert_eq!(Settings::load(&path), Settings::default());

        let mut settings = Settings {
            player_name: "Alice".to_string(),
            ..Settings::default()
        };
        settings.set_favorite("Play.Example.com", true);
        settings.save(&path).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded.player_name, "Alice");
        assert_eq!(loaded.favorites, ["play.example.com:30120"]);

        std::fs::write(&path, "{ this is not json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        // A file from a newer or older launcher: unknown fields ignored, missing ones defaulted.
        std::fs::write(&path, r#"{"playerName":"Bob","later":true}"#).unwrap();
        assert_eq!(Settings::load(&path).player_name, "Bob");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn everything_is_brought_within_its_limits() {
        let mut settings = Settings {
            player_name: "  \u{7}  ".to_string(),
            masters: vec![
                "list.example.com:30110".into(),
                "http://list.example.com:30110/".into(),
                "ftp://nope".into(),
            ],
            favorites: vec![
                "a:1".into(),
                "A:1".into(),
                "not an address".into(),
                "b".into(),
            ],
            history: (0..40)
                .map(|n| Recent {
                    address: format!("10.0.0.{n}"),
                    secure: false,
                    name: "x\ny".into(),
                    joined_at: n,
                })
                .collect(),
            runtime: Default::default(),
        };
        settings.tidy();
        assert_eq!(settings.player_name, "Player");
        assert_eq!(settings.masters, ["http://list.example.com:30110"]);
        assert_eq!(settings.favorites, ["a:1", "b:30120"]);
        assert_eq!(settings.history.len(), MAX_HISTORY);
        assert_eq!(settings.history[0].name, "xy");
        assert_eq!(settings.history[0].address, "10.0.0.0:30120");
    }

    #[test]
    fn favourites_and_history_keep_one_entry_per_server() {
        let mut settings = Settings::default();
        assert_eq!(settings.set_favorite("host:30120", true), Some(true));
        assert_eq!(settings.set_favorite("HOST", true), Some(true));
        assert_eq!(settings.favorites, ["host:30120"]);
        assert!(settings.is_favorite("host"));
        assert_eq!(settings.set_favorite("host", false), Some(false));
        assert!(settings.favorites.is_empty());
        assert_eq!(settings.set_favorite("bad address", true), None);

        settings.remember("one", false, "One", 10);
        settings.remember("two", true, "Two", 20);
        settings.remember("ONE:30120", false, "One again", 30);
        let names: Vec<_> = settings.history.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["One again", "Two"]);
        assert!(settings.history[1].secure);
    }
}
