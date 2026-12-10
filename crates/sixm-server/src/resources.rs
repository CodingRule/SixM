//! Resource manager: finds resources on disk, runs their server-side Lua,
//! hands their client-side Lua to joining players, and connects every Lua
//! runtime to the server (events, players, commands, convars, exports, the
//! database).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value as Json;
use sixm_lua::mlua::{self, Function, Lua, MultiValue, Table, Value, Variadic};
use sixm_lua::{lua_to_json, Host, LuaRuntime, Side};
use sixm_protocol::command::split_command;
use sixm_protocol::{ClientResource, ClientScript, COMMAND_EVENT};
use tokio::sync::oneshot;

use crate::core::{ConnectDecision, ConnectInfo, PlayerInfo, Server, ServerHandler};
use crate::db::{
    Database, Job, Outcome, Reply, SqlValue, Statement, MAX_PARAMETERS, MAX_TRANSACTION_STATEMENTS,
};
use crate::logger::Logger;
use crate::manifest::{parse_manifest, Manifest, MANIFEST_FILE};

const MAX_SCAN_DEPTH: usize = 4;
const MAX_COMMAND_LENGTH: usize = 512;
/// The `DB` script API, written in Lua on top of two natives.
const DB_LUA: &str = include_str!("db.lua");

/// A console command implemented by the host rather than by a resource.
pub type Builtin = Rc<dyn Fn(&[String], &str)>;

struct Resource {
    name: String,
    /// What its manifest names with `dependency`; all of them run while it does.
    dependencies: Vec<String>,
    runtime: LuaRuntime,
    client_scripts: Vec<ClientScript>,
    db: Rc<DbClient>,
}

/// One started resource as the database sees it. A restarted resource gets a
/// new one, so an answer meant for the old Lua state is never handed to the new.
#[derive(Default)]
struct DbClient {
    /// Calls that have not been answered yet.
    in_flight: Cell<usize>,
}

/// A `DB` call the worker has not answered yet.
struct PendingQuery {
    resource: String,
    client: Rc<DbClient>,
    callback: Option<Function>,
    /// The `source` global at the time of the call; the callback sees it again.
    source: Value,
    transaction: bool,
}

struct Inner {
    server: Server,
    dir: PathBuf,
    log: Logger,
    started_at: Instant,
    convars: RefCell<BTreeMap<String, String>>,
    /// `None` when no database is configured or it could not be opened.
    db: RefCell<Option<Database>>,
    /// Declared before `running`, so callbacks are dropped before their Lua states.
    db_pending: RefCell<HashMap<u64, PendingQuery>>,
    db_next_id: Cell<u64>,
    /// name -> folder, for every resource found on disk
    available: RefCell<BTreeMap<String, PathBuf>>,
    /// started resources, in start order
    running: RefCell<Vec<Rc<Resource>>>,
    builtins: RefCell<BTreeMap<String, (String, Builtin)>>,
    /// The player a `playerDropped` event is about; their slot is already free.
    dropping: RefCell<Option<PlayerInfo>>,
}

/// Cheap handle; clones share one manager.
#[derive(Clone)]
pub struct ResourceManager {
    inner: Rc<Inner>,
}

impl ResourceManager {
    pub fn new(
        server: Server,
        resources_dir: impl Into<PathBuf>,
        log: Logger,
        convars: BTreeMap<String, String>,
    ) -> Self {
        let inner = Rc::new(Inner {
            server: server.clone(),
            dir: resources_dir.into(),
            log,
            started_at: Instant::now(),
            convars: RefCell::new(convars),
            db: RefCell::new(None),
            db_pending: RefCell::new(HashMap::new()),
            db_next_id: Cell::new(1),
            available: RefCell::new(BTreeMap::new()),
            running: RefCell::new(Vec::new()),
            builtins: RefCell::new(BTreeMap::new()),
            dropping: RefCell::new(None),
        });
        server.set_handler(Rc::new(Hooks {
            inner: Rc::downgrade(&inner),
        }));
        ResourceManager { inner }
    }

    /// Give resources a database to reach through the `DB` script API.
    pub fn set_database(&self, database: Database) {
        *self.inner.db.borrow_mut() = Some(database);
    }

    /// Find every folder holding a manifest. `[category]` folders are looked into.
    pub fn scan(&self) -> Vec<String> {
        self.inner.scan()
    }

    /// Start a resource, and first the resources it depends on. Returns
    /// whether it is running afterwards.
    pub fn start(&self, name: &str) -> bool {
        Inner::start(&self.inner, name, &mut Vec::new())
    }

    /// Stop a resource, and first the running resources that depend on it.
    /// Returns whether it was running.
    pub fn stop(&self, name: &str) -> bool {
        if self.inner.find(name).is_none() {
            return false;
        }
        for dependent in self.inner.dependents_of(name).iter().rev() {
            self.inner
                .log
                .info(format!("stopping {dependent}, which needs {name}"));
            self.inner.stop(dependent);
        }
        self.inner.stop(name)
    }

    /// Stop, look at the disk again, and start. The running resources that
    /// depend on it are stopped first and started again after it.
    pub fn restart(&self, name: &str) -> bool {
        let dependents = self.inner.dependents_of(name);
        self.stop(name);
        self.inner.scan();
        let started = self.start(name);
        if started {
            for dependent in &dependents {
                self.start(dependent);
            }
        }
        started
    }

    pub fn stop_all(&self) {
        let names: Vec<String> = self
            .inner
            .running
            .borrow()
            .iter()
            .rev()
            .map(|r| r.name.clone())
            .collect();
        for name in names {
            self.inner.stop(&name);
        }
    }

    pub fn running(&self) -> Vec<String> {
        self.inner
            .running
            .borrow()
            .iter()
            .map(|r| r.name.clone())
            .collect()
    }

    pub fn available(&self) -> Vec<String> {
        self.inner.available.borrow().keys().cloned().collect()
    }

    pub fn is_running(&self, name: &str) -> bool {
        self.inner.find(name).is_some()
    }

    /// Deliver an event to every running resource. Returns how many handlers ran.
    pub fn trigger_event(&self, name: &str, args: &[Json], source: i64, from_net: bool) -> usize {
        self.inner.trigger_event(name, args, source, from_net)
    }

    /// Register a console command implemented in Rust.
    pub fn add_builtin(&self, name: &str, help: &str, run: impl Fn(&[String], &str) + 'static) {
        self.inner
            .builtins
            .borrow_mut()
            .insert(name.to_lowercase(), (help.to_string(), Rc::new(run)));
    }

    /// `(name, help)` of every built-in console command.
    pub fn builtins(&self) -> Vec<(String, String)> {
        self.inner
            .builtins
            .borrow()
            .iter()
            .map(|(n, (h, _))| (n.clone(), h.clone()))
            .collect()
    }

    /// Run a command line. Source 0 is the server console; anything else is a
    /// player, who can only run commands a resource registered as unrestricted.
    /// Returns whether something handled it.
    pub fn execute_command(&self, raw: &str, source: i64) -> bool {
        self.inner.execute_command(raw, source)
    }
}

fn read_manifest(name: &str, dir: &Path) -> Result<Manifest, String> {
    let text = std::fs::read_to_string(dir.join(MANIFEST_FILE))
        .map_err(|e| format!("{MANIFEST_FILE}: {e}"))?;
    parse_manifest(&text, &format!("@{name}/{MANIFEST_FILE}"))
}

impl Inner {
    fn find(&self, name: &str) -> Option<Rc<Resource>> {
        self.running
            .borrow()
            .iter()
            .find(|r| r.name == name)
            .cloned()
    }

    /// The running resources, cloned so no borrow is held while Lua runs.
    fn snapshot(&self) -> Vec<Rc<Resource>> {
        self.running.borrow().clone()
    }

    fn scan(&self) -> Vec<String> {
        let mut found = BTreeMap::new();
        self.walk(&self.dir, 0, &mut found);
        let names = found.keys().cloned().collect();
        *self.available.borrow_mut() = found;
        names
    }

    fn walk(&self, dir: &Path, depth: usize, found: &mut BTreeMap<String, PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        for path in dirs {
            let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            if name.len() >= 2 && name.starts_with('[') && name.ends_with(']') {
                if depth < MAX_SCAN_DEPTH {
                    self.walk(&path, depth + 1, found);
                }
            } else if path.join(MANIFEST_FILE).is_file() {
                if let Some(first) = found.get(&name) {
                    self.log.warn(format!(
                        "duplicate resource \"{name}\" at {}; keeping {}",
                        path.display(),
                        first.display()
                    ));
                } else {
                    found.insert(name, path);
                }
            }
        }
    }

    /// The running resources that need `name`, directly or through another,
    /// in start order.
    fn dependents_of(&self, name: &str) -> Vec<String> {
        let mut needed = vec![name.to_string()];
        let mut dependents = Vec::new();
        // A resource starts after everything it needs, so one pass in start
        // order finds the whole chain.
        for resource in self.running.borrow().iter() {
            if resource.dependencies.iter().any(|d| needed.contains(d)) {
                needed.push(resource.name.clone());
                dependents.push(resource.name.clone());
            }
        }
        dependents
    }

    /// `starting` holds the resources whose dependencies are being started,
    /// to tell a cycle from a resource needed twice.
    fn start(this: &Rc<Inner>, name: &str, starting: &mut Vec<String>) -> bool {
        if this.find(name).is_some() {
            return true;
        }
        if starting.iter().any(|s| s == name) {
            let mut cycle = starting.clone();
            cycle.push(name.to_string());
            this.log.error(format!(
                "cannot start \"{name}\": its dependencies go round in a circle ({})",
                cycle.join(" -> ")
            ));
            return false;
        }
        let Some(dir) = this.available.borrow().get(name).cloned() else {
            this.log.error(format!(
                "cannot start \"{name}\": no such resource in {}",
                this.dir.display()
            ));
            return false;
        };
        let manifest = match read_manifest(name, &dir) {
            Ok(manifest) => manifest,
            Err(message) => {
                this.log
                    .error(format!("cannot start \"{name}\": {message}"));
                return false;
            }
        };
        starting.push(name.to_string());
        let missing = manifest
            .dependencies
            .iter()
            .find(|dependency| !Inner::start(this, dependency, starting))
            .cloned();
        starting.pop();
        if let Some(dependency) = missing {
            this.log.error(format!(
                "cannot start \"{name}\": it needs \"{dependency}\", which did not start"
            ));
            return false;
        }
        let resource = match Inner::load(this, name, &dir, manifest) {
            Ok(resource) => resource,
            Err(message) => {
                this.log
                    .error(format!("cannot start \"{name}\": {message}"));
                return false;
            }
        };
        this.sync_server();
        this.trigger_event(
            "onResourceStart",
            &[Json::from(resource.name.as_str())],
            0,
            false,
        );
        this.log.info(format!("started resource {name}"));
        true
    }

    fn load(
        this: &Rc<Inner>,
        name: &str,
        dir: &Path,
        manifest: Manifest,
    ) -> Result<Rc<Resource>, String> {
        // Scripts are read up front so a missing file fails the start cleanly.
        let read = |rel: &String| -> Result<ClientScript, String> {
            let code = std::fs::read_to_string(dir.join(rel))
                .map_err(|e| format!("script \"{rel}\": {e}"))?;
            Ok(ClientScript {
                file: rel.clone(),
                code,
            })
        };
        let shared = manifest
            .shared_scripts
            .iter()
            .map(read)
            .collect::<Result<Vec<_>, _>>()?;
        let mut server_scripts = shared.clone();
        for rel in &manifest.server_scripts {
            server_scripts.push(read(rel)?);
        }
        let mut client_scripts = shared;
        for rel in &manifest.client_scripts {
            client_scripts.push(read(rel)?);
        }

        let host = Rc::new(ResourceHost {
            manager: Rc::downgrade(this),
            resource: name.to_string(),
        });
        let runtime = LuaRuntime::new(name, Side::Server, host)?;
        register_natives(this, runtime.lua()).map_err(|e| e.to_string())?;
        register_entities(this, runtime.lua(), name).map_err(|e| e.to_string())?;
        let db = Rc::new(DbClient::default());
        register_db(this, runtime.lua(), name, &db).map_err(|e| e.to_string())?;

        let resource = Rc::new(Resource {
            name: name.to_string(),
            dependencies: manifest.dependencies,
            runtime,
            client_scripts,
            db,
        });
        // Registered before its scripts run, so they can already trigger events and call exports.
        this.running.borrow_mut().push(resource.clone());
        for script in &server_scripts {
            resource
                .runtime
                .load_script(&script.code, &format!("@{name}/{}", script.file));
        }
        Ok(resource)
    }

    fn stop(&self, name: &str) -> bool {
        let Some(resource) = self.find(name) else {
            return false;
        };
        self.trigger_event("onResourceStop", &[Json::from(name)], 0, false);
        self.running.borrow_mut().retain(|r| r.name != name);
        // What it made goes with it, so a restart does not leave duplicates.
        self.server.delete_entities_of(name);
        // Answers that are still on their way have nobody to go to.
        self.db_pending
            .borrow_mut()
            .retain(|_, pending| !Rc::ptr_eq(&pending.client, &resource.db));
        resource.runtime.destroy();
        self.sync_server();
        self.log.info(format!("stopped resource {name}"));
        true
    }

    /// Tell the server what joining clients should run and what `/info.json` lists.
    /// Clients run them in this order, which is start order: a resource's
    /// dependencies before it.
    fn sync_server(&self) {
        let running = self.snapshot();
        self.server
            .set_resource_names(running.iter().map(|r| r.name.clone()).collect());
        self.server.set_client_resources(
            running
                .iter()
                .filter(|r| !r.client_scripts.is_empty())
                .map(|r| ClientResource {
                    name: r.name.clone(),
                    scripts: r.client_scripts.clone(),
                })
                .collect(),
        );
    }

    fn trigger_event(&self, name: &str, args: &[Json], source: i64, from_net: bool) -> usize {
        self.snapshot()
            .iter()
            .map(|r| r.runtime.trigger_event(name, args, source, from_net))
            .sum()
    }

    fn call_export(&self, resource: &str, export: &str, args: &[Json]) -> Result<Json, String> {
        let target = self
            .find(resource)
            .ok_or_else(|| format!("no running resource \"{resource}\""))?;
        if !target.runtime.has_export(export) {
            return Err(format!(
                "resource \"{resource}\" has no export \"{export}\""
            ));
        }
        target.runtime.call_export(export, args)
    }

    fn execute_command(&self, raw: &str, source: i64) -> bool {
        let parts = split_command(raw);
        let Some((name, args)) = parts.split_first() else {
            return false;
        };

        // Resource commands are matched exactly as registered; console built-ins ignore case.
        for resource in self.snapshot() {
            if !resource.runtime.has_command(name) {
                continue;
            }
            if source != 0 && resource.runtime.is_command_restricted(name) {
                self.log.warn(format!(
                    "player {source} was refused restricted command \"{name}\""
                ));
                return false;
            }
            resource.runtime.run_command(name, source, args, raw);
            return true;
        }
        if source == 0 {
            let builtin = self
                .builtins
                .borrow()
                .get(&name.to_lowercase())
                .map(|(_, run)| run.clone());
            if let Some(run) = builtin {
                run(args, raw);
                return true;
            }
        }
        false
    }

    /// Queues a `DB` call for the resource `name`. The answer reaches
    /// `callback` through [`deliver_db`](Self::deliver_db).
    fn submit_db(
        &self,
        name: &str,
        client: &Rc<DbClient>,
        statements: Vec<Statement>,
        transaction: bool,
        callback: Option<Function>,
        source: Value,
    ) -> Result<(), String> {
        let db = self.db.borrow();
        let Some(db) = db.as_ref() else {
            return Err(
                "no database is available (set sql_connection in server.cfg and check the log)"
                    .to_string(),
            );
        };
        let limit = db.limits().max_pending;
        if client.in_flight.get() >= limit {
            return Err(format!(
                "resource \"{name}\" already has {limit} calls waiting for the database (sql_max_pending)"
            ));
        }
        let id = self.db_next_id.get();
        self.db_next_id.set(id + 1);
        db.submit(Job {
            id,
            statements,
            transaction,
        })?;
        client.in_flight.set(client.in_flight.get() + 1);
        self.db_pending.borrow_mut().insert(
            id,
            PendingQuery {
                resource: name.to_string(),
                client: client.clone(),
                callback,
                source,
                transaction,
            },
        );
        Ok(())
    }

    /// Hands every answer the database worker has finished to the script that
    /// asked. Called once per tick, before sleeping threads are woken.
    fn deliver_db(&self) {
        loop {
            let reply = self.db.borrow().as_ref().and_then(Database::poll);
            let Some(Reply { id, result }) = reply else {
                return;
            };
            // Gone when its resource stopped in the meantime.
            let Some(pending) = self.db_pending.borrow_mut().remove(&id) else {
                continue;
            };
            let client = &pending.client;
            client
                .in_flight
                .set(client.in_flight.get().saturating_sub(1));
            let Some(resource) = self
                .find(&pending.resource)
                .filter(|r| Rc::ptr_eq(&r.db, client))
            else {
                continue;
            };
            let Some(callback) = pending.callback else {
                if let Err(message) = result {
                    self.log
                        .error(format!("[{}] db: {message}", pending.resource));
                }
                continue;
            };
            let transaction = pending.transaction;
            resource
                .runtime
                .spawn(&callback, "db", &pending.source, move |lua| {
                    db_callback_args(lua, result, transaction)
                });
        }
    }

    /// A connected player, or the one a `playerDropped` handler is asking about.
    fn player(&self, id: i64) -> Option<PlayerInfo> {
        let id = u16::try_from(id).ok()?;
        self.server.player(id).or_else(|| {
            self.dropping
                .borrow()
                .as_ref()
                .filter(|p| p.id == id)
                .cloned()
        })
    }
}

/// What a resource's Lua runtime asks of the manager.
struct ResourceHost {
    manager: Weak<Inner>,
    resource: String,
}

impl Host for ResourceHost {
    fn print(&self, line: &str) {
        if let Some(m) = self.manager.upgrade() {
            m.log.info(format!("[{}] {line}", self.resource));
        }
    }

    fn error(&self, context: &str, message: &str) {
        if let Some(m) = self.manager.upgrade() {
            m.log
                .error(format!("[{}] {context}: {message}", self.resource));
        }
    }

    fn trigger_event(&self, name: &str, args: Vec<Json>) {
        if let Some(m) = self.manager.upgrade() {
            m.trigger_event(name, &args, 0, false);
        }
    }

    fn call_export(&self, resource: &str, export: &str, args: Vec<Json>) -> Result<Json, String> {
        match self.manager.upgrade() {
            Some(m) => m.call_export(resource, export, &args),
            None => Err("the server is shutting down".to_string()),
        }
    }

    fn now_ms(&self) -> f64 {
        now_ms()
    }
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// Turns what the server reports into Lua events.
struct Hooks {
    inner: Weak<Inner>,
}

/// What `playerConnecting` handlers decided, shared with the Lua callbacks.
#[derive(Default)]
struct Connecting {
    kick_reason: Option<String>,
    deferred: Option<oneshot::Receiver<Option<String>>>,
    finish: Option<oneshot::Sender<Option<String>>>,
}

impl ServerHandler for Hooks {
    fn player_connecting(&self, info: &ConnectInfo) -> ConnectDecision {
        let Some(inner) = self.inner.upgrade() else {
            return ConnectDecision::Accept;
        };
        let state = Rc::new(RefCell::new(Connecting::default()));

        for resource in inner.snapshot() {
            let state = state.clone();
            let name = info.name.clone();
            resource
                .runtime
                .trigger_event_with("playerConnecting", 0, false, move |lua| {
                    let set_kick_reason = {
                        let state = state.clone();
                        lua.create_function(move |_, reason: Option<String>| {
                            state.borrow_mut().kick_reason =
                                Some(reason.unwrap_or_else(|| "Rejected.".to_string()));
                            Ok(())
                        })?
                    };
                    let deferrals = lua.create_table()?;
                    {
                        let state = state.clone();
                        deferrals.set(
                            "defer",
                            lua.create_function(move |_, ()| {
                                let mut s = state.borrow_mut();
                                if s.deferred.is_none() && s.finish.is_none() {
                                    let (tx, rx) = oneshot::channel();
                                    s.finish = Some(tx);
                                    s.deferred = Some(rx);
                                }
                                Ok(())
                            })?,
                        )?;
                    }
                    deferrals.set(
                        "update",
                        lua.create_function(|_, _: Variadic<Value>| Ok(()))?,
                    )?;
                    {
                        let state = state.clone();
                        deferrals.set(
                            "done",
                            lua.create_function(move |_, reason: Option<String>| {
                                let mut s = state.borrow_mut();
                                match s.finish.take() {
                                    Some(finish) => {
                                        let _ = finish.send(reason);
                                    }
                                    // Not deferred: done("reason") is a plain rejection.
                                    None if s.deferred.is_none() => {
                                        if let Some(reason) = reason {
                                            s.kick_reason = Some(reason);
                                        }
                                    }
                                    None => {}
                                }
                                Ok(())
                            })?,
                        )?;
                    }
                    (name, set_kick_reason, deferrals).into_lua_multi(lua)
                });
        }

        let mut state = state.borrow_mut();
        if let Some(reason) = state.kick_reason.take() {
            return ConnectDecision::Reject(reason);
        }
        match state.deferred.take() {
            Some(pending) => ConnectDecision::Defer(pending),
            None => ConnectDecision::Accept,
        }
    }

    fn player_joined(&self, player: &PlayerInfo) {
        if let Some(inner) = self.inner.upgrade() {
            let args = [Json::from(player.id), Json::from(player.name.as_str())];
            inner.trigger_event("playerJoined", &args, i64::from(player.id), false);
        }
    }

    fn player_dropped(&self, player: &PlayerInfo, reason: &str) {
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        let reason = if reason.is_empty() {
            "Disconnected."
        } else {
            reason
        };
        *inner.dropping.borrow_mut() = Some(player.clone());
        inner.trigger_event(
            "playerDropped",
            &[Json::from(reason)],
            i64::from(player.id),
            false,
        );
        *inner.dropping.borrow_mut() = None;
    }

    fn entity_owner_changed(&self, id: u16, from: u16, to: u16) {
        if let Some(inner) = self.inner.upgrade() {
            inner.trigger_event(
                "entityOwnerChanged",
                &[Json::from(id), Json::from(from), Json::from(to)],
                0,
                false,
            );
        }
    }

    fn entity_state_refused(&self, id: u16, player: u16, reason: &str) {
        if let Some(inner) = self.inner.upgrade() {
            inner.trigger_event(
                "entityStateRefused",
                &[Json::from(id), Json::from(player), Json::from(reason)],
                0,
                false,
            );
        }
    }

    fn player_entered_vehicle(&self, player: u16, vehicle: u16, seat: u8) {
        if let Some(inner) = self.inner.upgrade() {
            inner.trigger_event(
                "playerEnteredVehicle",
                &[Json::from(player), Json::from(vehicle), Json::from(seat)],
                0,
                false,
            );
        }
    }

    fn player_left_vehicle(&self, player: u16, vehicle: u16, seat: u8) {
        if let Some(inner) = self.inner.upgrade() {
            inner.trigger_event(
                "playerLeftVehicle",
                &[Json::from(player), Json::from(vehicle), Json::from(seat)],
                0,
                false,
            );
        }
    }

    fn net_event(&self, player: u16, name: &str, args: Vec<Json>) {
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        if name == COMMAND_EVENT {
            if let Some(raw) = args.first().and_then(Json::as_str) {
                if raw.len() <= MAX_COMMAND_LENGTH {
                    inner.execute_command(raw, i64::from(player));
                }
            }
            return;
        }
        inner.trigger_event(name, &args, i64::from(player), true);
    }

    fn tick(&self, _tick: u64, _dt_ms: f64) {
        if let Some(inner) = self.inner.upgrade() {
            inner.deliver_db();
            let now = now_ms();
            for resource in inner.snapshot() {
                resource.runtime.tick(now);
            }
        }
    }
}

use mlua::IntoLuaMulti;

/// A player id as scripts pass it: a number, or a string holding one.
fn player_id(value: &Value) -> i64 {
    match value {
        Value::Integer(i) => *i,
        Value::Number(n) if n.fract() == 0.0 => *n as i64,
        Value::String(s) => s
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(-1),
        _ => -1,
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.to_string_lossy().to_string(),
        Value::Integer(i) => i.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Boolean(b) => b.to_string(),
        _ => String::new(),
    }
}

/// A model key as scripts pass it: an integer, or a `"0x..."` string for a
/// key too wide for a Lua integer to show plainly.
fn model_key(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(i) => Some(*i as u64),
        Value::Number(n) if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 => {
            Some(*n as i64 as u64)
        }
        Value::String(s) => {
            let text = s.to_str().ok()?;
            let digits = text
                .trim()
                .strip_prefix("0x")
                .or_else(|| text.trim().strip_prefix("0X"))?;
            u64::from_str_radix(digits, 16).ok()
        }
        _ => None,
    }
}

/// An entity id as scripts pass it.
fn entity_id(value: &Value) -> Option<u16> {
    u16::try_from(player_id(value)).ok().filter(|id| *id != 0)
}

/// The shared entity functions of one resource's scripts: vehicles it makes
/// are its own, and go when it stops (see docs/vehicles.md).
fn register_entities(inner: &Rc<Inner>, lua: &Lua, resource: &str) -> mlua::Result<()> {
    let globals = lua.globals();
    let weak = Rc::downgrade(inner);
    macro_rules! native {
        ($name:literal, |$m:ident, $lua:ident, $args:pat_param, $ty:ty| $body:expr) => {{
            let weak = weak.clone();
            globals.set(
                $name,
                lua.create_function(move |$lua, $args: $ty| {
                    let $m = weak
                        .upgrade()
                        .ok_or_else(|| mlua::Error::runtime("the server is shutting down"))?;
                    let result = $body;
                    result
                })?,
            )?;
        }};
    }
    let owner = resource.to_string();
    native!("CreateVehicle", |m, _lua, (model, x, y, z, heading), (Value, f32, f32, f32, Option<f32>)| {
        let model = model_key(&model)
            .ok_or_else(|| mlua::Error::runtime("CreateVehicle: the model must be an integer or a \"0x...\" key"))?;
        Ok(m.server.create_entity(&owner, model, [x, y, z], heading.unwrap_or(0.0)))
    });
    native!("DeleteEntity", |m, _lua, id, Value| Ok(
        entity_id(&id).is_some_and(|id| m.server.delete_entity(id))
    ));
    native!("DoesEntityExist", |m, _lua, id, Value| Ok(entity_id(&id)
        .and_then(|id| m.server.entity(id))
        .is_some()));
    native!("GetAllVehicles", |m, _lua, (), ()| Ok(m
        .server
        .entity_ids()));
    native!("GetEntityCoords", |m, lua, id, Value| {
        match entity_id(&id).and_then(|id| m.server.entity(id)) {
            Some(e) => {
                let t = lua.create_table()?;
                t.set("x", e.x)?;
                t.set("y", e.y)?;
                t.set("z", e.z)?;
                Ok(Value::Table(t))
            }
            None => Ok(Value::Nil),
        }
    });
    native!("GetEntityHeading", |m, _lua, id, Value| Ok(entity_id(&id)
        .and_then(|id| m.server.entity(id))
        .map_or(0.0, |e| e.yaw)));
    native!("GetEntityRotation", |m, lua, id, Value| {
        match entity_id(&id).and_then(|id| m.server.entity(id)) {
            Some(e) => {
                let t = lua.create_table()?;
                t.set("pitch", e.pitch)?;
                t.set("roll", e.roll)?;
                t.set("yaw", e.yaw)?;
                Ok(Value::Table(t))
            }
            None => Ok(Value::Nil),
        }
    });
    // Lua integers are signed 64-bit: a key of 2^63 or more reads as negative, bit for bit the same.
    native!("GetEntityModel", |m, _lua, id, Value| Ok(entity_id(&id)
        .and_then(|id| m.server.entity(id))
        .map_or(0, |e| e.model as i64)));
    native!("GetEntityOwner", |m, _lua, id, Value| Ok(entity_id(&id)
        .and_then(|id| m.server.entity(id))
        .map(|e| e.owner)));
    native!(
        "SetEntityCoords",
        |m, _lua, (id, x, y, z), (Value, f32, f32, f32)| Ok(
            entity_id(&id).is_some_and(|id| m.server.set_entity_coords(id, [x, y, z]))
        )
    );
    native!("GetVehiclePlayerIsIn", |m, _lua, player, Value| Ok(
        u16::try_from(player_id(&player))
            .ok()
            .and_then(|p| m.server.seat_of(p))
            .map(|(vehicle, _)| vehicle)
    ));
    native!("GetPlayerSeat", |m, _lua, player, Value| Ok(u16::try_from(
        player_id(&player)
    )
    .ok()
    .and_then(|p| m.server.seat_of(p))
    .map(|(_, seat)| seat)));
    native!("GetVehicleOccupants", |m, lua, id, Value| {
        let t = lua.create_table()?;
        for (seat, player) in entity_id(&id)
            .map(|v| m.server.occupants(v))
            .unwrap_or_default()
        {
            t.set(seat, player)?;
        }
        Ok(t)
    });
    native!("SetPlayerIntoVehicle", |m, _lua, (player, id, seat), (Value, Value, Option<u8>)| {
        let (Ok(player), Some(id)) = (u16::try_from(player_id(&player)), entity_id(&id)) else {
            return Ok((false, Some("no such player or vehicle".to_string())));
        };
        Ok(match m.server.seat_player(player, id, seat.unwrap_or(0)) {
            Ok(()) => (true, None),
            Err(why) => (false, Some(why.to_string())),
        })
    });
    native!("RemovePlayerFromVehicle", |m, _lua, player, Value| Ok(
        u16::try_from(player_id(&player)).is_ok_and(|p| m.server.unseat_player(p))
    ));
    native!("SetEntityOwner", |m, _lua, (id, player), (Value, Value)| {
        let player = u16::try_from(player_id(&player)).unwrap_or(u16::MAX);
        Ok(entity_id(&id).is_some_and(|id| m.server.set_entity_owner(id, player)))
    });
    Ok(())
}

/// The functions server-side scripts can call. Each holds the manager weakly,
/// so a runtime never keeps the server alive.
fn register_natives(inner: &Rc<Inner>, lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    let weak = Rc::downgrade(inner);
    // Shorthand: a native that needs the manager, and fails cleanly once it is gone.
    macro_rules! native {
        ($name:literal, |$m:ident, $lua:ident, $args:pat_param, $ty:ty| $body:expr) => {{
            let weak = weak.clone();
            globals.set(
                $name,
                lua.create_function(move |$lua, $args: $ty| {
                    let $m = weak.upgrade().ok_or_else(|| mlua::Error::runtime("the server is shutting down"))?;
                    // Bound first so borrows inside the body end before the manager handle is dropped.
                    let result = $body;
                    result
                })?,
            )?;
        }};
    }

    // players
    native!("GetPlayers", |m, _lua, (), ()| Ok(m.server.player_ids()));
    native!("GetNumPlayers", |m, _lua, (), ()| Ok(m
        .server
        .player_count()));
    native!("GetPlayerName", |m, _lua, id, Value| Ok(m
        .player(player_id(&id))
        .map(|p| p.name)));
    native!("GetPlayerPing", |m, _lua, id, Value| Ok(m
        .player(player_id(&id))
        .map_or(-1, |p| p.ping)));
    native!("GetPlayerEndpoint", |m, _lua, id, Value| Ok(m
        .player(player_id(&id))
        .map(|p| p.endpoint)));
    native!("GetPlayerIdentifiers", |m, _lua, id, Value| Ok(m
        .player(player_id(&id))
        .map(|p| p.identifiers)
        .unwrap_or_default()));
    native!("GetPlayerCoords", |m, lua, id, Value| {
        match m.player(player_id(&id)) {
            Some(p) => {
                let coords = lua.create_table()?;
                coords.set("x", p.state.x)?;
                coords.set("y", p.state.y)?;
                coords.set("z", p.state.z)?;
                Ok(Value::Table(coords))
            }
            None => Ok(Value::Nil),
        }
    });
    native!("GetPlayerHeading", |m, _lua, id, Value| Ok(m
        .player(player_id(&id))
        .map_or(0.0, |p| p.state.heading)));
    native!("GetPlayerVelocity", |m, lua, id, Value| {
        match m.player(player_id(&id)) {
            Some(p) => {
                let velocity = lua.create_table()?;
                velocity.set("x", p.state.vx)?;
                velocity.set("y", p.state.vy)?;
                velocity.set("z", p.state.vz)?;
                Ok(Value::Table(velocity))
            }
            None => Ok(Value::Nil),
        }
    });
    // Lua integers are signed 64-bit: a key of 2^63 or more reads as negative, bit for bit the same.
    native!("GetPlayerModel", |m, _lua, id, Value| Ok(m
        .player(player_id(&id))
        .map_or(0, |p| p.state.model as i64)));
    native!("GetPlayerFlags", |m, _lua, id, Value| Ok(m
        .player(player_id(&id))
        .map_or(0, |p| p.state.flags)));
    globals.set(
        "PlayerFlags",
        lua.create_table_from(sixm_protocol::flags::NAMED)?,
    )?;
    native!("DropPlayer", |m, _lua, (id, reason), (Value, Option<String>)| {
        if let Ok(id) = u16::try_from(player_id(&id)) {
            m.server.kick(id, reason.as_deref().unwrap_or("Dropped by the server."));
        }
        Ok(())
    });

    // bans: kept by the server (see bans.rs). A ban that could not be saved
    // still holds until the server stops; the failure is logged.
    let saved = |m: &Inner, result: Result<bool, String>| match result {
        Ok(done) => done,
        Err(e) => {
            m.log.error(e);
            true
        }
    };
    native!("BanPlayer", |m, _lua, (id, reason), (Value, Option<String>)| {
        let Ok(id) = u16::try_from(player_id(&id)) else {
            return Ok(false);
        };
        let reason = reason.unwrap_or_else(|| "Banned by the server.".to_string());
        Ok(saved(&m, m.server.ban_player(id, &reason)))
    });
    native!("BanIdentifier", |m, _lua, (identifier, reason), (Value, Option<String>)| {
        let reason = reason.unwrap_or_else(|| "Banned by the server.".to_string());
        Ok(saved(&m, m.server.ban_identifier(&text(&identifier), &reason)))
    });
    native!("UnbanIdentifier", |m, _lua, identifier, Value| {
        let result = m.server.unban(&text(&identifier));
        Ok(match result {
            Ok(was) => was,
            Err(e) => {
                m.log.error(e);
                true
            }
        })
    });
    native!("GetBan", |m, lua, identifier, Value| {
        match m.server.ban_of(&[text(&identifier)]) {
            Some(ban) => {
                let t = lua.create_table()?;
                t.set("identifier", ban.identifier)?;
                t.set("reason", ban.reason)?;
                t.set("at", ban.at)?;
                Ok(Value::Table(t))
            }
            None => Ok(Value::Nil),
        }
    });
    native!("GetBans", |m, lua, (), ()| {
        let list = lua.create_table()?;
        for (i, ban) in m.server.bans().into_iter().enumerate() {
            let t = lua.create_table()?;
            t.set("identifier", ban.identifier)?;
            t.set("reason", ban.reason)?;
            t.set("at", ban.at)?;
            list.set(i + 1, t)?;
        }
        Ok(list)
    });
    native!(
        "SetPlayerVoiceMuted",
        |m, _lua, (id, muted), (Value, bool)| {
            Ok(u16::try_from(player_id(&id)).is_ok_and(|id| m.server.set_voice_muted(id, muted)))
        }
    );
    native!("IsPlayerVoiceMuted", |m, _lua, id, Value| {
        Ok(u16::try_from(player_id(&id)).is_ok_and(|id| m.server.is_voice_muted(id)))
    });
    native!("GetVoiceRange", |m, _lua, (), ()| Ok(m
        .server
        .voice_range()
        .max(0.0)));

    // events
    native!("TriggerClientEvent", |m, _lua, (name, target, args), (Value, Value, Variadic<Value>)| {
        let Value::String(name) = name else {
            return Err(mlua::Error::runtime("TriggerClientEvent: event name must be a string"));
        };
        let target = match target {
            Value::Integer(i) => i32::try_from(i).ok(),
            Value::Number(n) if n.fract() == 0.0 => Some(n as i32),
            _ => None,
        }
        .ok_or_else(|| mlua::Error::runtime("TriggerClientEvent: target must be a player id or -1"))?;
        let args = args.iter().map(lua_to_json).collect::<Result<Vec<_>, _>>().map_err(mlua::Error::runtime)?;
        m.server.emit_net(target, &name.to_string_lossy(), args);
        Ok(())
    });

    // convars
    native!("GetConvar", |m, lua, (name, fallback), (Value, Value)| {
        let found = m.convars.borrow().get(&text(&name)).cloned();
        match found {
            Some(value) => Ok(Value::String(lua.create_string(&value)?)),
            None => Ok(fallback),
        }
    });
    native!("GetConvarInt", |m, _lua, (name, fallback), (Value, Option<i64>)| {
        let found = m.convars.borrow().get(&text(&name)).cloned();
        Ok(found.and_then(|v| leading_int(&v)).or(fallback).unwrap_or(0))
    });
    native!("SetConvar", |m, _lua, (name, value), (Value, Value)| {
        m.convars.borrow_mut().insert(text(&name), text(&value));
        Ok(())
    });

    // resources and commands
    native!("GetResourceState", |m, _lua, name, String| {
        Ok(if m.find(&name).is_some() {
            "started"
        } else if m.available.borrow().contains_key(&name) {
            "stopped"
        } else {
            "missing"
        })
    });
    native!("GetNumResources", |m, _lua, (), ()| Ok(m
        .running
        .borrow()
        .len()));
    native!("ExecuteCommand", |m, _lua, raw, String| Ok(
        m.execute_command(&raw, 0)
    ));
    native!("GetGameTimer", |m, _lua, (), ()| Ok(
        m.started_at.elapsed().as_millis() as i64
    ));
    native!("GetHostName", |m, _lua, (), ()| Ok(m.server.name()));
    Ok(())
}

/// Installs `DB` in a server-side runtime: two natives in a private table,
/// and `db.lua` on top of them.
fn register_db(
    inner: &Rc<Inner>,
    lua: &Lua,
    name: &str,
    client: &Rc<DbClient>,
) -> mlua::Result<()> {
    let bridge = lua.create_table()?;
    bridge.set("null", Value::NULL)?;

    let weak = Rc::downgrade(inner);
    bridge.set(
        "ready",
        lua.create_function(move |_, ()| {
            Ok(weak.upgrade().is_some_and(|m| m.db.borrow().is_some()))
        })?,
    )?;

    // submit(statements, transaction, callback) -> nil | message
    let weak = Rc::downgrade(inner);
    let (name, client) = (name.to_string(), client.clone());
    bridge.set(
        "submit",
        lua.create_function(
            move |lua, (statements, transaction, callback): (Table, bool, Option<Function>)| {
                let Some(m) = weak.upgrade() else {
                    return Ok(Some("the server is shutting down".to_string()));
                };
                let source = lua.globals().raw_get("source")?;
                let outcome = db_statements(&statements).and_then(|statements| {
                    m.submit_db(&name, &client, statements, transaction, callback, source)
                });
                Ok(outcome.err())
            },
        )?,
    )?;

    lua.load(DB_LUA).set_name("@sixm/db.lua").call(bridge)
}

/// The `{ wantsRows, sql, params }` list `db.lua` builds, as statements.
fn db_statements(list: &Table) -> Result<Vec<Statement>, String> {
    let count = list.raw_len();
    if count > MAX_TRANSACTION_STATEMENTS {
        return Err(format!(
            "a transaction can hold at most {MAX_TRANSACTION_STATEMENTS} statements (got {count})"
        ));
    }
    let lua_error = |e: mlua::Error| e.to_string();
    let mut statements = Vec::with_capacity(count);
    for index in 1..=count {
        let entry: Table = list.raw_get(index).map_err(lua_error)?;
        let wants_rows: bool = entry.raw_get(1).map_err(lua_error)?;
        let sql: mlua::String = entry.raw_get(2).map_err(lua_error)?;
        let Ok(sql) = sql.to_str().map(|s| s.to_string()) else {
            return Err("the SQL text is not valid UTF-8".to_string());
        };
        let params = match entry.raw_get::<Option<Table>>(3).map_err(lua_error)? {
            Some(params) => db_params(&params)?,
            None => Vec::new(),
        };
        statements.push(Statement {
            sql,
            params,
            wants_rows,
        });
    }
    Ok(statements)
}

/// A script's parameter table as values to bind. The count is `params.n` when
/// that is a whole number (as `table.pack` sets it), else the highest positive
/// integer key, so a `nil` in the middle of the list is kept.
fn db_params(params: &Table) -> Result<Vec<SqlValue>, String> {
    let lua_error = |e: mlua::Error| e.to_string();
    let count = match params.raw_get::<Value>("n").map_err(lua_error)? {
        Value::Integer(n) => n,
        Value::Number(n) if n.fract() == 0.0 => n as i64,
        Value::Nil => {
            let mut highest = 0;
            for pair in params.pairs::<Value, Value>() {
                if let (Value::Integer(key), _) = pair.map_err(lua_error)? {
                    highest = highest.max(key);
                }
            }
            highest
        }
        other => {
            return Err(format!(
                "params.n must be a whole number, got {}",
                other.type_name()
            ))
        }
    };
    let count = usize::try_from(count)
        .ok()
        .filter(|count| *count <= MAX_PARAMETERS)
        .ok_or_else(|| {
            format!("a statement can bind 0 to {MAX_PARAMETERS} parameters (got {count})")
        })?;
    let mut values = Vec::with_capacity(count);
    for index in 1..=count {
        values.push(match params.raw_get::<Value>(index).map_err(lua_error)? {
            Value::Nil => SqlValue::Null,
            value if value == Value::NULL => SqlValue::Null,
            Value::Boolean(flag) => SqlValue::Integer(i64::from(flag)),
            Value::Integer(i) => SqlValue::Integer(i),
            Value::Number(n) => SqlValue::Real(n),
            Value::String(text) => match text.to_str() {
                Ok(valid) => SqlValue::Text(valid.to_string()),
                Err(_) => SqlValue::Blob(text.as_bytes().to_vec()),
            },
            other => {
                return Err(format!(
                    "parameter {index} is a {}: only nil, DB.NULL, booleans, numbers and strings can be bound",
                    other.type_name()
                ))
            }
        });
    }
    Ok(values)
}

/// The arguments of a `DB` callback: `(nil, result)` or `(message)`. A
/// transaction's result is the list of its statements' results.
fn db_callback_args(
    lua: &Lua,
    result: Result<Vec<Outcome>, String>,
    transaction: bool,
) -> mlua::Result<MultiValue> {
    let outcomes = match result {
        Ok(outcomes) => outcomes,
        Err(message) => return message.into_lua_multi(lua),
    };
    let mut results = outcomes.iter().map(|outcome| db_result(lua, outcome));
    let value = if transaction {
        Value::Table(lua.create_sequence_from(results.collect::<mlua::Result<Vec<_>>>()?)?)
    } else {
        results.next().transpose()?.unwrap_or(Value::Nil)
    };
    (Value::Nil, value).into_lua_multi(lua)
}

/// One statement's result: a list of rows keyed by column name, or
/// `{ affected = n, insertId = id }`. SQL NULL is `nil`: the key is absent.
fn db_result(lua: &Lua, outcome: &Outcome) -> mlua::Result<Value> {
    let table = match outcome {
        Outcome::Done {
            affected,
            insert_id,
        } => {
            let done = lua.create_table_with_capacity(0, 2)?;
            done.raw_set("affected", *affected)?;
            done.raw_set("insertId", *insert_id)?;
            done
        }
        Outcome::Rows { columns, rows } => {
            let names = columns
                .iter()
                .map(|name| lua.create_string(name))
                .collect::<mlua::Result<Vec<_>>>()?;
            let list = lua.create_table_with_capacity(rows.len(), 0)?;
            for (index, row) in rows.iter().enumerate() {
                let fields = lua.create_table_with_capacity(0, names.len())?;
                for (name, value) in names.iter().zip(row) {
                    let value = match value {
                        SqlValue::Null => continue,
                        SqlValue::Integer(i) => Value::Integer(*i),
                        SqlValue::Real(f) => Value::Number(*f),
                        SqlValue::Text(text) => Value::String(lua.create_string(text)?),
                        SqlValue::Blob(bytes) => Value::String(lua.create_string(bytes)?),
                    };
                    fields.raw_set(name, value)?;
                }
                list.raw_set(index + 1, fields)?;
            }
            list
        }
    };
    Ok(Value::Table(table))
}

/// The integer a string starts with (`"30 seconds"` reads as 30).
fn leading_int(text: &str) -> Option<i64> {
    let t = text.trim_start();
    let (sign, digits) = match t.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, t.strip_prefix('+').unwrap_or(t)),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    digits[..end].parse::<i64>().ok().map(|n| sign * n)
}
