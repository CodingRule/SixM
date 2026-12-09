//! The server browser: what the master lists say, plus the player's own
//! favourites and history, and a closer look at one server.

use std::collections::BTreeMap;

use futures_util::future::join_all;
use serde::Serialize;
use sixm_master::{client, split_address, ListedPlayer, ListedServer};

use crate::settings::{canonical_address, Settings};

/// How many servers are looked at directly at the same time.
const PARALLEL_PROBES: usize = 12;

/// One line of the browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub address: String,
    pub secure: bool,
    pub name: String,
    pub build: String,
    pub protocol: u32,
    pub clients: u32,
    pub max_clients: u32,
    pub tags: Vec<String>,
    pub resources: Vec<String>,
    pub vars: BTreeMap<String, String>,
    /// The server answered, or a master listed it just now.
    pub online: bool,
    /// It speaks the protocol this launcher speaks.
    pub compatible: bool,
    pub favorite: bool,
    /// Seconds since the Unix epoch when the player last joined it, 0 for never.
    pub last_joined: u64,
    /// Round trip of one request in milliseconds, when it was measured.
    pub ping: Option<u32>,
}

impl Row {
    fn from_listed(server: ListedServer, settings: &Settings) -> Row {
        let last_joined = settings
            .history
            .iter()
            .find(|h| h.address == server.address)
            .map_or(0, |h| h.joined_at);
        Row {
            favorite: settings.favorites.contains(&server.address),
            last_joined,
            compatible: server.protocol == sixm_client::PROTOCOL_VERSION,
            online: true,
            ping: None,
            address: server.address,
            secure: server.secure,
            name: server.name,
            build: server.build,
            protocol: server.protocol,
            clients: server.clients,
            max_clients: server.max_clients,
            tags: server.tags,
            resources: server.resources,
            vars: server.vars,
        }
    }

    /// A server the player knows about that nobody answered for.
    fn offline(address: &str, secure: bool, name: &str, settings: &Settings) -> Row {
        Row {
            address: address.to_string(),
            secure,
            name: if name.is_empty() {
                address.to_string()
            } else {
                name.to_string()
            },
            build: String::new(),
            protocol: 0,
            clients: 0,
            max_clients: 0,
            tags: Vec::new(),
            resources: Vec::new(),
            vars: BTreeMap::new(),
            online: false,
            compatible: true,
            favorite: settings.favorites.iter().any(|f| f == address),
            last_joined: settings
                .history
                .iter()
                .find(|h| h.address == address)
                .map_or(0, |h| h.joined_at),
            ping: None,
        }
    }
}

/// The browser's contents after one refresh.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Listing {
    pub servers: Vec<Row>,
    /// One line per master list that could not be read.
    pub errors: Vec<String>,
    /// How many master lists were asked.
    pub masters: usize,
}

/// Look at one server directly.
async fn look(address: &str, secure: bool, settings: &Settings) -> Option<Row> {
    let (host, port) = split_address(address, crate::DEFAULT_GAME_PORT)?;
    let probe = client::probe(&host, port, secure, None).await.ok()?;
    let ping = probe.rtt_ms;
    let mut row = Row::from_listed(probe.into_listed(address.to_string(), secure), settings);
    row.ping = Some(ping);
    Some(row)
}

/// Run `jobs` a few at a time, keeping their order.
async fn in_batches<F: std::future::Future>(jobs: Vec<F>) -> Vec<F::Output> {
    let mut results = Vec::with_capacity(jobs.len());
    let mut jobs = jobs.into_iter().peekable();
    while jobs.peek().is_some() {
        let batch: Vec<F> = jobs.by_ref().take(PARALLEL_PROBES).collect();
        results.extend(join_all(batch).await);
    }
    results
}

/// Refresh the browser: every master list, then the favourites and recent
/// servers that no list mentioned, asked directly.
pub async fn refresh(settings: &Settings) -> Listing {
    let mut listing = Listing {
        masters: settings.masters.len(),
        ..Listing::default()
    };
    let answers = join_all(settings.masters.iter().map(|m| client::read(m))).await;
    let mut seen: Vec<String> = Vec::new();
    // Servers a static list only names: they are asked directly, below.
    let mut named: Vec<(String, bool)> = Vec::new();
    for (master, answer) in settings.masters.iter().zip(answers) {
        match answer {
            Ok(list) => {
                for (address, secure) in list.addresses {
                    if let Some(address) = canonical_address(&address) {
                        if !named.iter().any(|(a, _)| *a == address) {
                            named.push((address, secure));
                        }
                    }
                }
                for mut server in list.servers {
                    let Some(address) = canonical_address(&server.address) else {
                        continue;
                    };
                    if seen.contains(&address) {
                        continue;
                    }
                    seen.push(address.clone());
                    server.address = address;
                    listing.servers.push(Row::from_listed(server, settings));
                }
            }
            Err(reason) => listing.errors.push(format!("{master}: {reason}")),
        }
    }

    // Servers a list only named, then the player's own that no list described: ask each one.
    let mut own: Vec<(String, bool, String)> = named
        .into_iter()
        .map(|(address, secure)| (address, secure, String::new()))
        .collect();
    for favorite in &settings.favorites {
        if own.iter().any(|(a, _, _)| a == favorite) {
            continue;
        }
        let recent = settings.history.iter().find(|h| h.address == *favorite);
        own.push((
            favorite.clone(),
            recent.is_some_and(|h| h.secure),
            recent.map(|h| h.name.clone()).unwrap_or_default(),
        ));
    }
    for recent in &settings.history {
        if !own.iter().any(|(a, _, _)| *a == recent.address) {
            own.push((recent.address.clone(), recent.secure, recent.name.clone()));
        }
    }
    own.retain(|(address, _, _)| !seen.contains(address));
    let looked = in_batches(
        own.iter()
            .map(|(address, secure, _)| look(address, *secure, settings))
            .collect(),
    )
    .await;
    for ((address, secure, name), row) in own.iter().zip(looked) {
        listing
            .servers
            .push(row.unwrap_or_else(|| Row::offline(address, *secure, name, settings)));
    }
    listing
}

/// Measure the round trip to several servers. The answer has one entry per
/// address, in order; `None` where the server did not answer.
pub async fn pings(servers: &[(String, bool)]) -> Vec<Option<u32>> {
    in_batches(
        servers
            .iter()
            .map(|(address, secure)| async move {
                let (host, port) = split_address(address, crate::DEFAULT_GAME_PORT)?;
                let probe = client::probe(&host, port, *secure, None).await.ok()?;
                Some(probe.rtt_ms)
            })
            .collect(),
    )
    .await
}

/// One server, looked at closely.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Details {
    pub server: Row,
    pub players: Vec<ListedPlayer>,
}

/// Ask one server for everything it publishes.
pub async fn details(address: &str, secure: bool, settings: &Settings) -> Result<Details, String> {
    let canonical = canonical_address(address).ok_or("that is not a server address")?;
    let (host, port) = split_address(&canonical, crate::DEFAULT_GAME_PORT)
        .ok_or("that is not a server address")?;
    let probe = client::probe(&host, port, secure, None).await?;
    let ping = probe.rtt_ms;
    let mut server = Row::from_listed(probe.into_listed(canonical, secure), settings);
    server.ping = Some(ping);
    // The player list is a courtesy: a server that will not give it is still a server.
    let players = client::players(&host, port, secure)
        .await
        .unwrap_or_default();
    Ok(Details { server, players })
}
