//! Puts the pieces together: reads `server.cfg`, starts the server and its
//! resources, and defines the operator's console commands.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::config::{apply_config, parse_config, SqlSettings};
use crate::core::{Server, ServerOptions};
use crate::db::{Database, Limits};
use crate::logger::Logger;
use crate::resources::ResourceManager;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct AppOptions {
    /// `server.cfg`. When the file does not exist, defaults are used and every resource is started.
    pub config_path: Option<PathBuf>,
    pub resources_dir: PathBuf,
    /// Overrides the port from the configuration.
    pub port: Option<u16>,
    pub logger: Logger,
}

/// A running server with its resources.
#[derive(Clone)]
pub struct App {
    pub server: Server,
    pub resources: ResourceManager,
    log: Logger,
    /// Set by the `quit` console command.
    quit: Rc<RefCell<Option<tokio::sync::oneshot::Sender<()>>>>,
}

/// Where and how this server lists itself (`sv_master` and friends).
#[derive(Default)]
struct Listing {
    masters: Vec<String>,
    address: Option<String>,
    secure: bool,
}

/// Tell every configured master list that this server exists, once a minute
/// for as long as it runs. A master drops a server that stops announcing, so
/// there is nothing to do on shutdown. Each master's state is logged when it
/// changes, not every minute.
async fn announce_loop(server: Server, listing: Listing, port: u16, log: Logger) {
    let announcement = sixm_master::Announce {
        port,
        address: listing.address.clone(),
        secure: listing.secure,
    };
    // Per master: the last thing logged about it.
    let mut last: Vec<Option<String>> = vec![None; listing.masters.len()];
    while server.is_running() {
        for (master, last) in listing.masters.iter().zip(&mut last) {
            let outcome = match sixm_master::client::announce(master, &announcement).await {
                Ok(reply) if reply.ok => format!("listed on {master} as {}", reply.address),
                Ok(reply) => format!("{master} refused to list this server: {}", reply.error),
                Err(e) => format!("could not announce to {master}: {e}"),
            };
            if last.as_deref() != Some(outcome.as_str()) {
                if outcome.starts_with("listed") {
                    log.info(outcome.clone());
                } else {
                    log.warn(outcome.clone());
                }
                *last = Some(outcome);
            }
        }
        tokio::time::sleep(sixm_master::ANNOUNCE_INTERVAL).await;
    }
}

impl App {
    /// Start a server. Must be called inside a tokio `LocalSet`.
    pub async fn start(options: AppOptions) -> Result<App, String> {
        let log = options.logger.clone();
        let mut server_options = ServerOptions {
            logger: log.clone(),
            build: VERSION.to_string(),
            ..ServerOptions::default()
        };
        let mut convars = BTreeMap::new();
        let mut sql = SqlSettings::default();
        let mut listing = Listing::default();
        // None = no configuration file: start everything that is found.
        let ensure: Option<Vec<String>>;

        match options.config_path.as_deref() {
            Some(path) if path.is_file() => {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                let parsed = parse_config(&text);
                let applied = apply_config(&parsed.commands);
                let file = file_name(path);
                let mut errors: Vec<_> =
                    parsed.errors.iter().chain(applied.errors.iter()).collect();
                errors.sort_by_key(|e| e.line);
                for e in errors {
                    log.warn(format!("{file}: line {}: {}", e.line, e.message));
                }
                for unknown in &applied.unknown {
                    log.warn(format!(
                        "{file}: line {}: unknown command \"{}\"",
                        unknown.line, unknown.name
                    ));
                }
                let s = applied.settings;
                if let Some(v) = s.port {
                    server_options.port = v;
                }
                if let Some(v) = s.host {
                    server_options.host = v;
                }
                if let Some(v) = s.name {
                    server_options.name = v;
                }
                if let Some(v) = s.max_players {
                    server_options.max_players = v;
                }
                if let Some(v) = s.tick_rate {
                    server_options.tick_rate = v;
                }
                if let Some(v) = s.stream_distance {
                    server_options.stream_distance = v;
                }
                if let Some(v) = s.max_entity_speed {
                    server_options.max_entity_speed = v;
                }
                if let Some(v) = s.entity_reach {
                    server_options.entity_reach = v;
                }
                if let Some(v) = s.voice_range {
                    server_options.voice_range = v;
                }
                if let Some(v) = s.trusted_proxies {
                    server_options.trusted_proxies = v;
                }
                if let Some(v) = s.tags {
                    server_options.tags = v;
                }
                listing = Listing {
                    masters: s.masters.unwrap_or_default(),
                    address: s.listing_address,
                    secure: s.listing_secure.unwrap_or(false),
                };
                sql = s.sql;
                server_options.vars = applied.info_vars.into_iter().collect();
                convars = applied.convars.into_iter().collect();
                ensure = Some(applied.resources);
            }
            Some(path) => {
                log.warn(format!(
                    "no configuration at {}; using defaults and starting every resource",
                    path.display()
                ));
                ensure = None;
            }
            None => ensure = None,
        }
        if let Some(port) = options.port {
            server_options.port = port;
        }
        // The ban list sits beside the configuration file. With no file
        // (a quick local run, tests) bans last until the server stops.
        server_options.ban_file = options
            .config_path
            .as_deref()
            .map(|path| path.parent().unwrap_or(Path::new(".")).join("bans.json"));

        let server = Server::new(server_options)?;
        let resources = ResourceManager::new(
            server.clone(),
            options.resources_dir.clone(),
            log.clone(),
            convars,
        );
        if let Some(connection) = sql.connection.as_deref() {
            // A relative database path is next to the configuration file.
            let base = options
                .config_path
                .as_deref()
                .and_then(Path::parent)
                .unwrap_or(Path::new("."));
            match Database::open(connection, base, database_limits(&sql)) {
                Ok(database) => {
                    resources.set_database(database);
                    log.info("database ready (SQLite)");
                }
                Err(e) => log.error(format!(
                    "database not available: {e}; resources that use DB will get errors"
                )),
            }
        }
        let found = resources.scan();
        log.info(format!(
            "found {} resource(s) in {}",
            found.len(),
            options.resources_dir.display()
        ));

        let app = App {
            server: server.clone(),
            resources: resources.clone(),
            log: log.clone(),
            quit: Rc::new(RefCell::new(None)),
        };
        app.add_console_commands();

        let port = server
            .start()
            .await
            .map_err(|e| format!("could not listen: {e}"))?;
        for name in ensure.unwrap_or(found) {
            resources.start(&name);
        }
        log.info(format!(
            "{} is listening on port {port} ({})",
            server.name(),
            status_url(&server.host(), port)
        ));
        if !listing.masters.is_empty() {
            tokio::task::spawn_local(announce_loop(server.clone(), listing, port, log.clone()));
        }
        Ok(app)
    }

    /// Stop the resources, disconnect everyone and close the listener. Safe to call twice.
    pub async fn stop(&self, reason: &str) {
        self.resources.stop_all();
        self.server.stop(reason).await;
    }

    /// Run one line typed in the server console.
    pub fn console_line(&self, line: &str) {
        let raw = line.trim();
        if raw.is_empty() {
            return;
        }
        if !self.resources.execute_command(raw, 0) {
            let name = raw.split_whitespace().next().unwrap_or(raw);
            self.log
                .warn(format!("unknown command: {name} (try \"help\")"));
        }
    }

    /// Resolves when the operator types `quit`.
    pub fn quit_requested(&self) -> tokio::sync::oneshot::Receiver<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        *self.quit.borrow_mut() = Some(tx);
        rx
    }

    fn add_console_commands(&self) {
        let r = &self.resources;

        {
            let (resources, log) = (r.clone(), self.log.clone());
            r.add_builtin("help", "list console commands", move |_, _| {
                let rows: Vec<String> = resources.builtins().iter().map(|(name, help)| format!("  {name:<10} {help}")).collect();
                log.info(format!(
                    "console commands:\n{}\n  (resources add their own, e.g. \"say\" and \"players\")",
                    rows.join("\n")
                ));
            });
        }
        {
            let (server, resources, log) = (self.server.clone(), r.clone(), self.log.clone());
            r.add_builtin("status", "show players and uptime", move |_, _| {
                log.info(format!(
                    "{} player(s), tick {}, {} resource(s) running",
                    server.player_count(),
                    server.tick(),
                    resources.running().len()
                ));
                for id in server.player_ids() {
                    if let Some(p) = server.player(id) {
                        log.info(format!(
                            "  #{} {}  {}ms  {}",
                            p.id, p.name, p.ping, p.endpoint
                        ));
                    }
                }
            });
        }
        {
            let (resources, log) = (r.clone(), self.log.clone());
            r.add_builtin("resources", "list resources", move |_, _| {
                for name in resources.available() {
                    let state = if resources.is_running(&name) {
                        "started"
                    } else {
                        "stopped"
                    };
                    log.info(format!("  {state}  {name}"));
                }
            });
        }
        {
            let (resources, log) = (r.clone(), self.log.clone());
            r.add_builtin("refresh", "look for new resources on disk", move |_, _| {
                log.info(format!("found {} resource(s)", resources.scan().len()));
            });
        }
        for (command, help) in [
            ("start", "start a resource"),
            ("ensure", "start or restart a resource"),
            ("restart", "restart a resource"),
            ("stop", "stop a resource"),
        ] {
            let (resources, log) = (r.clone(), self.log.clone());
            r.add_builtin(command, help, move |args, _| {
                let Some(name) = args.first() else {
                    log.warn(format!("usage: {command} <resource>"));
                    return;
                };
                match command {
                    "start" => {
                        resources.start(name);
                    }
                    "stop" => {
                        if !resources.stop(name) {
                            log.warn(format!("\"{name}\" is not running"));
                        }
                    }
                    _ => {
                        resources.restart(name);
                    }
                }
            });
        }
        {
            let (server, log) = (self.server.clone(), self.log.clone());
            r.add_builtin(
                "kick",
                "kick a player: kick <id> [reason]",
                move |args, _| {
                    let id = args.first().and_then(|a| a.parse::<u16>().ok());
                    let reason = if args.len() > 1 {
                        args[1..].join(" ")
                    } else {
                        "Kicked by the server.".to_string()
                    };
                    if !id.is_some_and(|id| server.kick(id, &reason)) {
                        log.warn("usage: kick <id> [reason]  (see \"status\" for ids)");
                    }
                },
            );
        }
        {
            let (server, log) = (self.server.clone(), self.log.clone());
            r.add_builtin(
                "ban",
                "ban a player or an identifier: ban <id|identifier> [reason]",
                move |args, _| {
                    let Some(target) = args.first() else {
                        log.warn("usage: ban <id|identifier> [reason]  (see \"status\" for ids)");
                        return;
                    };
                    let reason = if args.len() > 1 {
                        args[1..].join(" ")
                    } else {
                        "Banned by the server.".to_string()
                    };
                    let outcome = match target.parse::<u16>() {
                        Ok(id) => server.ban_player(id, &reason).map(|found| {
                            if found {
                                format!("banned player {id}")
                            } else {
                                format!("no player {id} (see \"status\" for ids)")
                            }
                        }),
                        Err(_) => server.ban_identifier(target, &reason).map(|ok| {
                            if ok {
                                format!("banned {target}")
                            } else {
                                format!("\"{target}\" is not an identifier")
                            }
                        }),
                    };
                    match outcome {
                        Ok(said) => log.info(said),
                        Err(e) => log.error(e),
                    }
                },
            );
        }
        {
            let (server, log) = (self.server.clone(), self.log.clone());
            r.add_builtin("unban", "lift a ban: unban <identifier>", move |args, _| {
                let Some(identifier) = args.first() else {
                    log.warn("usage: unban <identifier>  (see \"banlist\")");
                    return;
                };
                match server.unban(identifier) {
                    Ok(true) => log.info(format!("unbanned {identifier}")),
                    Ok(false) => log.warn(format!("{identifier} is not banned")),
                    Err(e) => log.error(e),
                }
            });
        }
        {
            let (server, log) = (self.server.clone(), self.log.clone());
            r.add_builtin("banlist", "list the bans", move |_, _| {
                let bans = server.bans();
                if bans.is_empty() {
                    log.info("no bans");
                }
                for ban in bans {
                    log.info(format!("{}  {}", ban.identifier, ban.reason));
                }
            });
        }
        {
            let quit = self.quit.clone();
            r.add_builtin("quit", "stop the server", move |_, _| {
                if let Some(tx) = quit.borrow_mut().take() {
                    let _ = tx.send(());
                }
            });
        }
    }
}

/// The `sql_*` limits from the configuration, over the defaults.
fn database_limits(sql: &SqlSettings) -> Limits {
    let mut limits = Limits::default();
    if let Some(n) = sql.max_pending {
        limits.max_pending = n as usize;
    }
    if let Some(ms) = sql.timeout_ms {
        limits.timeout = std::time::Duration::from_millis(ms);
    }
    if let Some(n) = sql.max_rows {
        limits.max_rows = n as usize;
    }
    if let Some(n) = sql.max_result_bytes {
        limits.max_result_bytes = usize::try_from(n).unwrap_or(usize::MAX);
    }
    limits
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// Where to open the status page from this machine. A server listening on
/// every address is reached on the loopback one; one bound to a single
/// address, such as a LAN or VPN one, only there.
fn status_url(host: &str, port: u16) -> String {
    let host = match host {
        "" | "0.0.0.0" => "127.0.0.1",
        "::" => "::1",
        host => host,
    };
    // An IPv6 address, stored without brackets.
    if host.contains(':') {
        format!("http://[{host}]:{port}/")
    } else {
        format!("http://{host}:{port}/")
    }
}

#[cfg(test)]
mod tests {
    use super::status_url;

    #[test]
    fn the_status_page_link_uses_the_address_the_server_is_bound_to() {
        assert_eq!(status_url("0.0.0.0", 30120), "http://127.0.0.1:30120/");
        assert_eq!(status_url("127.0.0.1", 30120), "http://127.0.0.1:30120/");
        assert_eq!(status_url("100.64.1.2", 30120), "http://100.64.1.2:30120/");
        assert_eq!(status_url("::", 30120), "http://[::1]:30120/");
        assert_eq!(status_url("fd7a::5", 30120), "http://[fd7a::5]:30120/");
    }
}
