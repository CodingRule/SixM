//! The SixM master list.
//!
//! A game server that wants to be found announces itself here once a minute.
//! Before listing it, the master asks the server itself who it is, at the
//! address the announcement came from, so nobody can list a server they do
//! not run or point the master at a third party. Launchers read the list.
//!
//! The whole protocol is two HTTP requests:
//!
//!   POST /announce      {"port": 30120}                 from a game server
//!   GET  /servers.json  -> {"servers": [ListedServer]}  from a launcher
//!
//! An entry that is not announced again for [`ENTRY_TTL`] disappears.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub mod client;
pub mod registry;
pub mod server;

pub const DEFAULT_MASTER_PORT: u16 = 30110;
/// How often a game server announces itself.
pub const ANNOUNCE_INTERVAL: Duration = Duration::from_secs(60);
/// How long the master keeps a server that stopped announcing: three missed announcements.
pub const ENTRY_TTL: Duration = Duration::from_secs(200);

pub const MAX_NAME_LENGTH: usize = 64;
pub const MAX_TAGS: usize = 16;
pub const MAX_TAG_LENGTH: usize = 32;
pub const MAX_VARS: usize = 32;
pub const MAX_VAR_LENGTH: usize = 128;
pub const MAX_RESOURCES: usize = 256;

/// What a game server sends to `POST /announce`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Announce {
    /// The port players connect to.
    pub port: u16,
    /// A name players should connect to instead of the bare IP address, with
    /// its port: `play.example.com:443`. It must resolve to the address the
    /// announcement comes from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// The address is served with TLS (a reverse proxy in front of the server).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secure: bool,
}

/// The master's answer to an announcement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnounceReply {
    pub ok: bool,
    /// The address the server is listed under.
    #[serde(default)]
    pub address: String,
    /// Why it was refused, when `ok` is false.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

/// One server in the list, as the server itself described it when it last announced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedServer {
    /// `host:port` to connect to.
    pub address: String,
    #[serde(default)]
    pub secure: bool,
    pub name: String,
    #[serde(default)]
    pub build: String,
    pub protocol: u32,
    pub clients: u32,
    pub max_clients: u32,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub vars: BTreeMap<String, String>,
    #[serde(default)]
    pub resources: Vec<String>,
    /// Seconds since the server last announced itself.
    #[serde(default)]
    pub age: u64,
}

/// The body of `GET /servers.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ServerList {
    pub servers: Vec<ListedServer>,
}

/// One player in a server's `/players.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedPlayer {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub ping: i32,
}

/// Text from a server, made safe to store and show: no control characters, bounded length.
pub fn clean_text(text: &str, max: usize) -> String {
    let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
    cleaned.trim().chars().take(max).collect()
}

/// Split `host:port`, `[v6]:port` or a bare host into its parts. `None` for
/// anything that is not a plain address (a path, a user name, spaces).
pub fn split_address(address: &str, default_port: u16) -> Option<(String, u16)> {
    let address = address.trim();
    if address.is_empty() || address.len() > 255 {
        return None;
    }
    let (host, port) = if let Some(rest) = address.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        match after.strip_prefix(':') {
            Some(port) => (host, Some(port)),
            None if after.is_empty() => (host, None),
            None => return None,
        }
    } else {
        match address.rsplit_once(':') {
            // More than one colon without brackets is a bare IPv6 address.
            Some((host, _)) if host.contains(':') => (address, None),
            Some((host, port)) => (host, Some(port)),
            None => (address, None),
        }
    };
    let port = match port {
        Some(text) => text.parse::<u16>().ok().filter(|p| *p != 0)?,
        None => default_port,
    };
    let valid = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'));
    valid.then(|| (host.to_string(), port))
}

/// `host:port`, with brackets around an IPv6 host.
pub fn join_address(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_split_and_join() {
        assert_eq!(
            split_address("play.example.com:443", 30120),
            Some(("play.example.com".into(), 443))
        );
        assert_eq!(
            split_address(" 10.0.0.5 ", 30120),
            Some(("10.0.0.5".into(), 30120))
        );
        assert_eq!(
            split_address("[::1]:8080", 30120),
            Some(("::1".into(), 8080))
        );
        assert_eq!(split_address("[::1]", 30120), Some(("::1".into(), 30120)));
        assert_eq!(split_address("::1", 30120), Some(("::1".into(), 30120)));
        assert_eq!(join_address("::1", 8080), "[::1]:8080");
        assert_eq!(join_address("host", 1), "host:1");
        for bad in [
            "",
            "host:0",
            "host:99999",
            "host:abc",
            "user@host",
            "host/path",
            "a b",
            "[::1]x",
            ":30120",
        ] {
            assert_eq!(split_address(bad, 30120), None, "{bad:?}");
        }
    }

    #[test]
    fn text_is_cleaned_and_bounded() {
        assert_eq!(clean_text("  My\u{0} Server\n ", 64), "My Server");
        assert_eq!(clean_text("abcdef", 3), "abc");
    }

    #[test]
    fn announcements_use_the_documented_json() {
        let plain = Announce {
            port: 30120,
            ..Default::default()
        };
        assert_eq!(serde_json::to_string(&plain).unwrap(), r#"{"port":30120}"#);
        let named: Announce =
            serde_json::from_str(r#"{"port":443,"address":"play.example.com:443","secure":true}"#)
                .unwrap();
        assert_eq!(named.address.as_deref(), Some("play.example.com:443"));
        assert!(named.secure);
    }
}
