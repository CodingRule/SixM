//! `server.cfg` parser.
//!
//! Syntax: one command per line, arguments separated by whitespace.
//!   - `#` or `//` starts a comment when it appears at the start of a token
//!     (so an unquoted `https://example.com` is NOT cut short).
//!   - "double quoted" arguments may contain spaces; `\"` and `\\` are escapes.
//!   - Blank lines are ignored.
//!
//! Nothing here fails on bad input: problems are reported as [`ConfigError`]
//! entries so the caller can print them all at once.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One parsed line: a lower-cased command name and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub name: String,
    pub args: Vec<String>,
    /// 1-based line number in the source text.
    pub line: usize,
}

/// A syntax or validation problem on one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub line: usize,
    pub message: String,
}

/// Result of [`parse_config`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedConfig {
    pub commands: Vec<Command>,
    pub errors: Vec<ConfigError>,
}

/// Server settings found in a config. Only what was actually configured is `Some`,
/// so defaults are never clobbered.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Settings {
    pub name: Option<String>,
    pub max_players: Option<u32>,
    pub port: Option<u16>,
    pub host: Option<String>,
    pub tick_rate: Option<u32>,
    pub stream_distance: Option<f32>,
    /// How far a player's voice carries, in metres (`sv_voicedistance`). 0 turns voice off.
    pub voice_range: Option<f32>,
    /// Fastest a shared entity may move, m/s (`sv_maxEntitySpeed`).
    pub max_entity_speed: Option<f32>,
    /// How near a player must be to a vehicle to take a seat (`sv_entityReach`).
    pub entity_reach: Option<f32>,
    /// Proxies whose `X-Forwarded-For` is believed, by address.
    pub trusted_proxies: Option<Vec<std::net::IpAddr>>,
    pub tags: Option<Vec<String>>,
    /// Master lists this server announces itself to (`sv_master`). Empty: unlisted.
    pub masters: Option<Vec<String>>,
    /// The `host:port` players should use instead of the bare IP address (`sv_listing_address`).
    pub listing_address: Option<String>,
    /// That address is served with TLS (`sv_listing_secure`).
    pub listing_secure: Option<bool>,
    /// Refuse players without a key (`sv_requirePlayerKey`).
    pub require_player_key: Option<bool>,
    /// The hosts a player's key proof may name (`sv_playerKeyHosts`).
    pub player_key_hosts: Option<Vec<String>>,
    /// The `sql_*` settings of the `DB` script API.
    pub sql: SqlSettings,
}

/// Database settings. They are private to the host: unlike other settings they
/// are never stored as convars, so no script can read them with `GetConvar`.
#[derive(Clone, PartialEq, Default)]
pub struct SqlSettings {
    /// Where the database is. May hold credentials: never log or publish it.
    pub connection: Option<String>,
    /// Calls one resource may have waiting for an answer.
    pub max_pending: Option<u32>,
    /// Milliseconds one call may run.
    pub timeout_ms: Option<u64>,
    /// Rows one call may return.
    pub max_rows: Option<u32>,
    /// Bytes of row data one call may return.
    pub max_result_bytes: Option<u64>,
}

impl std::fmt::Debug for SqlSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqlSettings")
            .field("connection", &self.connection.as_ref().map(|_| "<set>"))
            .field("max_pending", &self.max_pending)
            .field("timeout_ms", &self.timeout_ms)
            .field("max_rows", &self.max_rows)
            .field("max_result_bytes", &self.max_result_bytes)
            .finish()
    }
}

/// Result of [`apply_config`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AppliedConfig {
    /// Every convar set with `set`, `setr`, `sets` or a bare `sv_*` line. The
    /// `sql_*` settings are not convars and are never in here.
    pub convars: BTreeMap<String, String>,
    /// Names of the convars set with `setr`, in first-seen order.
    pub replicated: Vec<String>,
    /// Resources to start, in order, without duplicates.
    pub resources: Vec<String>,
    pub settings: Settings,
    /// Convars set with `sets`: these are public (shown in `/info.json`).
    pub info_vars: BTreeMap<String, String>,
    /// Commands this module does not know; the caller decides what to do with them.
    pub unknown: Vec<Command>,
    pub errors: Vec<ConfigError>,
}

/// Result of [`load_config`].
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedConfig {
    pub path: PathBuf,
    pub commands: Vec<Command>,
    /// `applied.errors` holds the parse and validation errors together, in line order.
    pub applied: AppliedConfig,
}

fn is_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\r' | '\x0c' | '\x0b')
}

/// Split one line into tokens.
fn tokenize_line(line: &str) -> Result<Vec<String>, &'static str> {
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < n {
        while i < n && is_space(chars[i]) {
            i += 1;
        }
        if i >= n || chars[i] == '#' || (chars[i] == '/' && chars.get(i + 1) == Some(&'/')) {
            break; // end of line or comment
        }
        let mut token = String::new();
        while i < n && !is_space(chars[i]) {
            if chars[i] != '"' {
                token.push(chars[i]);
                i += 1;
                continue;
            }
            i += 1;
            let mut closed = false;
            while i < n {
                let ch = chars[i];
                let next = chars.get(i + 1).copied();
                if ch == '\\' && matches!(next, Some('"' | '\\')) {
                    token.extend(next);
                    i += 2;
                } else if ch == '"' {
                    closed = true;
                    i += 1;
                    break;
                } else {
                    token.push(ch);
                    i += 1;
                }
            }
            if !closed {
                return Err("unterminated quoted string");
            }
        }
        tokens.push(token);
    }
    Ok(tokens)
}

/// Split config text into commands. Lines that cannot be tokenised are reported and skipped.
pub fn parse_config(text: &str) -> ParsedConfig {
    let mut parsed = ParsedConfig::default();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text); // BOM
    for (idx, raw) in text.split('\n').enumerate() {
        let line = idx + 1;
        let mut tokens = match tokenize_line(raw) {
            Ok(tokens) => tokens,
            Err(message) => {
                parsed.errors.push(ConfigError {
                    line,
                    message: message.to_string(),
                });
                continue;
            }
        };
        if tokens.is_empty() {
            continue;
        }
        let name = tokens.remove(0).to_lowercase();
        if name.is_empty() {
            parsed.errors.push(ConfigError {
                line,
                message: "empty command name".to_string(),
            });
            continue;
        }
        parsed.commands.push(Command {
            name,
            args: tokens,
            line,
        });
    }
    parsed
}

/// An optionally signed run of ASCII digits within `min..=max`.
fn parse_integer(value: &str, min: i64, max: i64) -> Option<i64> {
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value
        .parse::<i64>()
        .ok()
        .filter(|n| (min..=max).contains(n))
}

/// `port`, `host:port` or `[v6]:port`.
fn parse_endpoint(value: &str) -> Option<(Option<String>, u16)> {
    let s = value.trim();
    let (host, port_text) = match s.rfind(':') {
        None => (None, s),
        Some(colon) => {
            let host = &s[..colon];
            let host = host
                .strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .unwrap_or(host);
            (
                (!host.is_empty()).then(|| host.to_string()),
                &s[colon + 1..],
            )
        }
    };
    let port = parse_integer(port_text, 0, 65535)?;
    Some((host, port as u16))
}

/// Convars that also drive a server setting. `None` when `key` is not one of them,
/// otherwise the validation result.
fn apply_setting(settings: &mut Settings, key: &str, value: &str) -> Option<Result<(), String>> {
    let result = match key {
        "sv_hostname" => {
            if value.trim().is_empty() {
                Err("sv_hostname must not be empty".to_string())
            } else {
                settings.name = Some(value.to_string());
                Ok(())
            }
        }
        "sv_maxclients" => match parse_integer(value, 1, 65535) {
            Some(n) => {
                settings.max_players = Some(n as u32);
                Ok(())
            }
            None => Err(format!(
                "sv_maxclients must be an integer between 1 and 65535 (got \"{value}\")"
            )),
        },
        "sv_port" => match parse_integer(value, 0, 65535) {
            Some(n) => {
                settings.port = Some(n as u16);
                Ok(())
            }
            None => Err(format!(
                "sv_port must be an integer between 0 and 65535 (got \"{value}\")"
            )),
        },
        "sv_host" => {
            if value.trim().is_empty() {
                Err("sv_host must not be empty".to_string())
            } else {
                settings.host = Some(value.trim().to_string());
                Ok(())
            }
        }
        "sv_tickrate" => match parse_integer(value, 1, 240) {
            Some(n) => {
                settings.tick_rate = Some(n as u32);
                Ok(())
            }
            None => Err(format!(
                "sv_tickrate must be an integer between 1 and 240 (got \"{value}\")"
            )),
        },
        "sv_streamdistance" => match value.trim().parse::<f32>().ok().filter(|n| n.is_finite()) {
            Some(n) => {
                settings.stream_distance = Some(n);
                Ok(())
            }
            None => Err(format!(
                "sv_streamdistance must be a number (got \"{value}\")"
            )),
        },
        "sv_maxentityspeed" => match value.trim().parse::<f32>().ok().filter(|n| n.is_finite() && *n > 0.0) {
            Some(n) => {
                settings.max_entity_speed = Some(n);
                Ok(())
            }
            None => Err(format!(
                "sv_maxEntitySpeed must be a number above 0 (got \"{value}\")"
            )),
        },
        "sv_entityreach" => match value.trim().parse::<f32>().ok().filter(|n| n.is_finite() && *n > 0.0) {
            Some(n) => {
                settings.entity_reach = Some(n);
                Ok(())
            }
            None => Err(format!(
                "sv_entityReach must be a number above 0 (got \"{value}\")"
            )),
        },
        "sv_voicedistance" => match value.trim().parse::<f32>().ok().filter(|n| n.is_finite()) {
            Some(n) => {
                settings.voice_range = Some(n);
                Ok(())
            }
            None => Err(format!(
                "sv_voicedistance must be a number (got \"{value}\")"
            )),
        },
        "sv_proxies" => {
            let mut proxies = Vec::new();
            for part in value.split([',', ' ']).filter(|p| !p.trim().is_empty()) {
                match part.trim().parse::<std::net::IpAddr>() {
                    Ok(ip) => proxies.push(ip),
                    Err(_) => {
                        return Some(Err(format!(
                            "sv_proxies must be IP addresses (got \"{}\")",
                            part.trim()
                        )))
                    }
                }
            }
            settings.trusted_proxies = Some(proxies);
            Ok(())
        }
        "sv_master" => {
            let mut masters = Vec::new();
            for part in value.split([',', ' ']).filter(|p| !p.trim().is_empty()) {
                match sixm_master::client::normalize_url(part) {
                    Ok(url) => masters.push(url),
                    Err(e) => return Some(Err(format!("sv_master: {e}"))),
                }
            }
            settings.masters = Some(masters);
            Ok(())
        }
        "sv_listing_address" => match sixm_master::split_address(value, 0) {
            // Port 0 is what a missing port parses to here: the address must name one.
            Some((_, port)) if port != 0 => {
                settings.listing_address = Some(value.trim().to_string());
                Ok(())
            }
            _ => Err(format!(
                "sv_listing_address must be host:port, for example play.example.com:443 (got \"{value}\")"
            )),
        },
        "sv_listing_secure" => match parse_bool(value) {
            Some(v) => {
                settings.listing_secure = Some(v);
                Ok(())
            }
            None => Err(format!(
                "sv_listing_secure must be true or false (got \"{value}\")"
            )),
        },
        "sv_requireplayerkey" => match parse_bool(value) {
            Some(v) => {
                settings.require_player_key = Some(v);
                Ok(())
            }
            None => Err(format!(
                "sv_requirePlayerKey must be true or false (got \"{value}\")"
            )),
        },
        "sv_playerkeyhosts" => {
            let hosts: Vec<String> = value
                .split([',', ' '])
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .map(str::to_string)
                .collect();
            match hosts.iter().find(|h| h.contains(['/', '@']) || h.len() > 255) {
                Some(bad) => Err(format!(
                    "sv_playerKeyHosts must be host names or host:port, without a scheme (got \"{bad}\")"
                )),
                None => {
                    settings.player_key_hosts = Some(hosts);
                    Ok(())
                }
            }
        }
        _ => return None,
    };
    Some(result)
}

/// The private database settings. `None` when `key` is not one of them,
/// otherwise the validation result.
fn apply_sql_setting(sql: &mut SqlSettings, key: &str, value: &str) -> Option<Result<(), String>> {
    let mut number =
        |min: i64, max: i64, store: &mut dyn FnMut(&mut SqlSettings, i64)| match parse_integer(
            value.trim(),
            min,
            max,
        ) {
            Some(n) => {
                store(sql, n);
                Ok(())
            }
            None => Err(format!(
                "{key} must be an integer between {min} and {max} (got \"{value}\")"
            )),
        };
    Some(match key {
        "sql_connection" => {
            if value.trim().is_empty() {
                Err("sql_connection must not be empty".to_string())
            } else {
                sql.connection = Some(value.trim().to_string());
                Ok(())
            }
        }
        "sql_max_pending" => number(1, 100_000, &mut |s, n| s.max_pending = Some(n as u32)),
        "sql_timeout" => number(1, 600_000, &mut |s, n| s.timeout_ms = Some(n as u64)),
        "sql_max_rows" => number(1, 10_000_000, &mut |s, n| s.max_rows = Some(n as u32)),
        "sql_max_result_bytes" => number(1024, 1 << 30, &mut |s, n| {
            s.max_result_bytes = Some(n as u64)
        }),
        _ => return None,
    })
}

fn is_sql_setting(key: &str) -> bool {
    matches!(
        key,
        "sql_connection"
            | "sql_max_pending"
            | "sql_timeout"
            | "sql_max_rows"
            | "sql_max_result_bytes"
    )
}

/// `1`, `true`, `on`, `yes` or their opposites.
fn parse_bool(value: &str) -> Option<bool> {
    match value.trim() {
        "1" | "true" | "on" | "yes" => Some(true),
        "0" | "false" | "off" | "no" => Some(false),
        _ => None,
    }
}

fn is_setting_convar(key: &str) -> bool {
    matches!(
        key,
        "sv_hostname"
            | "sv_maxclients"
            | "sv_port"
            | "sv_host"
            | "sv_tickrate"
            | "sv_streamdistance"
            | "sv_voicedistance"
            | "sv_maxentityspeed"
            | "sv_entityreach"
            | "sv_proxies"
            | "sv_master"
            | "sv_listing_address"
            | "sv_listing_secure"
            | "sv_requireplayerkey"
            | "sv_playerkeyhosts"
    )
}

#[derive(PartialEq)]
enum ConvarKind {
    Private,
    Replicated,
    Public,
}

fn set_convar(cfg: &mut AppliedConfig, line: usize, key: &str, value: String, kind: ConvarKind) {
    let lower = key.to_lowercase();
    if is_sql_setting(&lower) {
        // Host-only: applied, but never stored where a script or `/info.json` could read it.
        let result = if kind == ConvarKind::Public {
            Err(format!(
                "{lower} is private and cannot be published with sets: use \"{lower} <value>\""
            ))
        } else {
            apply_sql_setting(&mut cfg.settings.sql, &lower, &value).unwrap_or(Ok(()))
        };
        if let Err(message) = result {
            cfg.errors.push(ConfigError { line, message });
        }
        return;
    }
    match kind {
        ConvarKind::Private => {}
        ConvarKind::Replicated => {
            if !cfg.replicated.iter().any(|k| k == key) {
                cfg.replicated.push(key.to_string());
            }
        }
        ConvarKind::Public => {
            cfg.info_vars.insert(key.to_string(), value.clone());
            if lower == "tags" {
                let tags = value
                    .split(',')
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(String::from);
                cfg.settings.tags = Some(tags.collect());
            }
        }
    }
    if let Some(Err(message)) = apply_setting(&mut cfg.settings, &lower, &value) {
        cfg.errors.push(ConfigError { line, message });
    }
    cfg.convars.insert(key.to_string(), value);
}

/// Interpret parsed commands: convars, resources to start and server settings.
pub fn apply_config(commands: &[Command]) -> AppliedConfig {
    let mut cfg = AppliedConfig::default();
    for cmd in commands {
        let Command { name, args, line } = cmd;
        let line = *line;
        let error = |cfg: &mut AppliedConfig, message: String| {
            cfg.errors.push(ConfigError { line, message })
        };
        match name.as_str() {
            "set" | "setr" | "sets" => {
                if args.len() < 2 {
                    error(&mut cfg, format!("{name} expects a name and a value"));
                    continue;
                }
                let kind = match name.as_str() {
                    "setr" => ConvarKind::Replicated,
                    "sets" => ConvarKind::Public,
                    _ => ConvarKind::Private,
                };
                set_convar(&mut cfg, line, &args[0], args[1..].join(" "), kind);
            }
            "ensure" | "start" | "stop" => {
                let [resource] = args.as_slice() else {
                    error(
                        &mut cfg,
                        format!("{name} expects exactly one resource name"),
                    );
                    continue;
                };
                if resource.is_empty() {
                    error(
                        &mut cfg,
                        format!("{name} expects exactly one resource name"),
                    );
                } else if name == "stop" {
                    cfg.resources.retain(|r| r != resource);
                } else if !cfg.resources.contains(resource) {
                    cfg.resources.push(resource.clone());
                }
            }
            "endpoint_add_tcp" => {
                let endpoint = match args.as_slice() {
                    [value] => parse_endpoint(value),
                    _ => None,
                };
                match endpoint {
                    Some((host, port)) => {
                        cfg.settings.port = Some(port);
                        if host.is_some() {
                            cfg.settings.host = host;
                        }
                    }
                    None => error(
                        &mut cfg,
                        "endpoint_add_tcp expects \"host:port\" with a port between 0 and 65535"
                            .to_string(),
                    ),
                }
            }
            // Accepted for familiarity; SixM only listens on TCP (WebSocket).
            "endpoint_add_udp" => {}
            // Bare form: `sv_hostname "My Server"`.
            _ if is_setting_convar(name) || is_sql_setting(name) => {
                if args.is_empty() {
                    error(&mut cfg, format!("{name} expects a value"));
                } else {
                    set_convar(&mut cfg, line, name, args.join(" "), ConvarKind::Private);
                }
            }
            _ => cfg.unknown.push(cmd.clone()),
        }
    }
    cfg
}

/// Read, parse and interpret a config file. Fails only when the file cannot be
/// read; syntax and validation problems land in `applied.errors`.
pub fn load_config(path: impl AsRef<Path>) -> std::io::Result<LoadedConfig> {
    let path = path.as_ref();
    let bytes = std::fs::read(path)?;
    let parsed = parse_config(&String::from_utf8_lossy(&bytes));
    let mut applied = apply_config(&parsed.commands);
    applied.errors.extend(parsed.errors);
    applied.errors.sort_by_key(|e| e.line);
    Ok(LoadedConfig {
        path: path.to_path_buf(),
        commands: parsed.commands,
        applied,
    })
}
