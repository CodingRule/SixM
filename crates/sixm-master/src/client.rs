//! The outgoing side: a game server announcing itself, the master checking a
//! server, a launcher reading the list or looking at one server.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::{
    clean_text, join_address, Announce, AnnounceReply, ListedPlayer, ListedServer, MAX_NAME_LENGTH,
    MAX_RESOURCES, MAX_TAGS, MAX_TAG_LENGTH, MAX_VARS, MAX_VAR_LENGTH,
};

const TIMEOUT: Duration = Duration::from_secs(5);
/// Most bytes read from any answer. A full list of a few thousand servers fits.
const MAX_BODY: usize = 4 * 1024 * 1024;
/// Most bytes read from one game server's answers.
const MAX_PROBE_BODY: usize = 256 * 1024;

/// What a game server says about itself (`/info.json` and `/dynamic.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub name: String,
    pub build: String,
    pub protocol: u32,
    pub clients: u32,
    pub max_clients: u32,
    pub tags: Vec<String>,
    pub vars: BTreeMap<String, String>,
    pub resources: Vec<String>,
    /// Time the first request took, in milliseconds.
    pub rtt_ms: u32,
}

impl Probe {
    pub fn into_listed(self, address: String, secure: bool) -> ListedServer {
        ListedServer {
            address,
            secure,
            name: self.name,
            build: self.build,
            protocol: self.protocol,
            clients: self.clients,
            max_clients: self.max_clients,
            tags: self.tags,
            vars: self.vars,
            resources: self.resources,
            age: 0,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InfoJson {
    server: String,
    name: String,
    #[serde(default)]
    build: String,
    protocol: u32,
    max_players: u32,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    vars: BTreeMap<String, String>,
    #[serde(default)]
    resources: Vec<String>,
}

#[derive(Deserialize)]
struct DynamicJson {
    clients: u32,
}

/// `http://host:port`, without a trailing slash. A bare `host:port` means plain HTTP.
pub fn normalize_url(url: &str) -> Result<String, String> {
    let url = url.trim().trim_end_matches('/');
    if url.is_empty() {
        return Err("no address given".to_string());
    }
    let full = if url.starts_with("http://") || url.starts_with("https://") {
        url.to_string()
    } else if url.contains("://") {
        return Err(format!("{url}: only http and https are supported"));
    } else {
        format!("http://{url}")
    };
    if full.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("{url}: not an address"));
    }
    Ok(full)
}

fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .connect_timeout(TIMEOUT)
        .user_agent(concat!("sixm/", env!("CARGO_PKG_VERSION")))
}

fn describe(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "no answer in time".to_string()
    } else if error.is_connect() {
        "could not connect".to_string()
    } else {
        // The URL is the caller's to mention; reqwest's text repeats it.
        error.without_url_ref().to_string()
    }
}

trait WithoutUrl {
    fn without_url_ref(&self) -> String;
}

impl WithoutUrl for reqwest::Error {
    fn without_url_ref(&self) -> String {
        let text = self.to_string();
        match self.url() {
            Some(url) => text.replace(&format!(" for url ({url})"), ""),
            None => text,
        }
    }
}

/// Read a body, refusing one that is larger than `max`.
async fn body(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>, String> {
    if response.content_length().is_some_and(|n| n > max as u64) {
        return Err("the answer is too large".to_string());
    }
    let mut out = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| describe(&e))? {
        if out.len() + chunk.len() > max {
            return Err("the answer is too large".to_string());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn get_json<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    max: usize,
) -> Result<T, String> {
    let response = client.get(url).send().await.map_err(|e| describe(&e))?;
    if !response.status().is_success() {
        return Err(format!("answered {}", response.status().as_u16()));
    }
    let bytes = body(response, max).await?;
    serde_json::from_slice(&bytes).map_err(|_| "the answer is not what a SixM server sends".into())
}

/// A client for talking to one game server. Redirects are refused, and with
/// `pin` the host name is tied to one address: the master uses both so that a
/// server can only ever make it talk to the address that announced.
fn probe_client(host: &str, pin: Option<SocketAddr>) -> Result<reqwest::Client, String> {
    let mut builder = builder().redirect(reqwest::redirect::Policy::none());
    if let Some(address) = pin {
        builder = builder.resolve(host, address);
    }
    builder.build().map_err(|e| e.to_string())
}

fn base_url(host: &str, port: u16, secure: bool) -> String {
    let scheme = if secure { "https" } else { "http" };
    format!("{scheme}://{}", join_address(host, port))
}

/// Ask a game server who it is.
pub async fn probe(
    host: &str,
    port: u16,
    secure: bool,
    pin: Option<SocketAddr>,
) -> Result<Probe, String> {
    let client = probe_client(host, pin)?;
    let base = base_url(host, port, secure);
    let started = Instant::now();
    let info: InfoJson = get_json(&client, &format!("{base}/info.json"), MAX_PROBE_BODY).await?;
    let rtt_ms = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
    if info.server != "SixM" {
        return Err("not a SixM server".to_string());
    }
    let dynamic: DynamicJson =
        get_json(&client, &format!("{base}/dynamic.json"), MAX_PROBE_BODY).await?;
    let name = clean_text(&info.name, MAX_NAME_LENGTH);
    if name.is_empty() {
        return Err("the server has no name".to_string());
    }
    Ok(Probe {
        name,
        build: clean_text(&info.build, 32),
        protocol: info.protocol,
        clients: dynamic.clients,
        max_clients: info.max_players,
        tags: info
            .tags
            .iter()
            .map(|t| clean_text(t, MAX_TAG_LENGTH))
            .filter(|t| !t.is_empty())
            .take(MAX_TAGS)
            .collect(),
        vars: info
            .vars
            .iter()
            .map(|(k, v)| (clean_text(k, MAX_TAG_LENGTH), clean_text(v, MAX_VAR_LENGTH)))
            .filter(|(k, _)| !k.is_empty())
            .take(MAX_VARS)
            .collect(),
        resources: info
            .resources
            .iter()
            .map(|r| clean_text(r, MAX_NAME_LENGTH))
            .filter(|r| !r.is_empty())
            .take(MAX_RESOURCES)
            .collect(),
        rtt_ms,
    })
}

/// The players on a game server, as its `/players.json` lists them.
pub async fn players(host: &str, port: u16, secure: bool) -> Result<Vec<ListedPlayer>, String> {
    let client = probe_client(host, None)?;
    let url = format!("{}/players.json", base_url(host, port, secure));
    let mut players: Vec<ListedPlayer> = get_json(&client, &url, MAX_PROBE_BODY).await?;
    for player in &mut players {
        player.name = clean_text(&player.name, MAX_NAME_LENGTH);
    }
    Ok(players)
}

/// Announce a game server to a master. `Err` when the master could not be
/// reached; a master that answers but refuses returns `Ok` with `ok == false`.
pub async fn announce(master: &str, announcement: &Announce) -> Result<AnnounceReply, String> {
    let client = builder().build().map_err(|e| e.to_string())?;
    let url = format!("{}/announce", normalize_url(master)?);
    let response = client
        .post(&url)
        .json(announcement)
        .send()
        .await
        .map_err(|e| describe(&e))?;
    let status = response.status();
    let bytes = body(response, MAX_PROBE_BODY).await?;
    serde_json::from_slice(&bytes).map_err(|_| format!("answered {}", status.as_u16()))
}

/// Most entries read from one list.
const MAX_LIST_ENTRIES: usize = 5000;

/// What a master list holds. There are two kinds of list and one may mix them:
/// a live master (`sixm-master`) describes each server as the server last
/// described itself; a static list, such as a file published from a
/// repository, only names addresses, and the reader asks each server itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MasterList {
    /// Servers the list describes.
    pub servers: Vec<ListedServer>,
    /// Servers the list only names: `(host:port, secure)`.
    pub addresses: Vec<(String, bool)>,
}

/// Where a list is read from: the address itself when it names a `.json`
/// file, otherwise `/servers.json` under it.
pub fn list_url(master: &str) -> Result<String, String> {
    let base = normalize_url(master)?;
    let path = base.split(['?', '#']).next().unwrap_or(&base);
    if path.to_ascii_lowercase().ends_with(".json") {
        Ok(base)
    } else {
        Ok(format!("{base}/servers.json"))
    }
}

/// Read a master list of either kind.
pub async fn read(master: &str) -> Result<MasterList, String> {
    const NOT_A_LIST: &str = "the answer is not a SixM server list";
    let client = builder().build().map_err(|e| e.to_string())?;
    let value: serde_json::Value = get_json(&client, &list_url(master)?, MAX_BODY)
        .await
        .map_err(|e| match e.as_str() {
            "the answer is not what a SixM server sends" => NOT_A_LIST.to_string(),
            _ => e,
        })?;
    let entries = value
        .get("servers")
        .and_then(serde_json::Value::as_array)
        .ok_or(NOT_A_LIST)?;
    let mut list = MasterList::default();
    // A list is somebody else's computer too: bound and clean what it sent.
    for entry in entries.iter().take(MAX_LIST_ENTRIES) {
        let Some(address) = entry.get("address").and_then(serde_json::Value::as_str) else {
            continue;
        };
        if crate::split_address(address, 0).is_none() {
            continue;
        }
        match serde_json::from_value::<ListedServer>(entry.clone()) {
            Ok(mut s) => {
                s.name = clean_text(&s.name, MAX_NAME_LENGTH);
                s.build = clean_text(&s.build, 32);
                s.tags = s
                    .tags
                    .iter()
                    .map(|t| clean_text(t, MAX_TAG_LENGTH))
                    .take(MAX_TAGS)
                    .collect();
                s.resources.truncate(MAX_RESOURCES);
                list.servers.push(s);
            }
            // No description: an address-only entry.
            Err(_) => {
                let secure = entry
                    .get("secure")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                list.addresses.push((address.trim().to_string(), secure));
            }
        }
    }
    Ok(list)
}

/// Read the servers a master describes. Address-only entries are left out;
/// use [`read`] to get those too.
pub async fn list(master: &str) -> Result<Vec<ListedServer>, String> {
    Ok(read(master).await?.servers)
}

#[cfg(test)]
mod tests {
    use super::{list_url, normalize_url};

    #[test]
    fn a_list_is_read_from_its_file_or_from_servers_json() {
        assert_eq!(
            list_url("127.0.0.1:30110").unwrap(),
            "http://127.0.0.1:30110/servers.json"
        );
        assert_eq!(
            list_url("https://example.github.io/SixM/servers.json").unwrap(),
            "https://example.github.io/SixM/servers.json"
        );
        assert_eq!(
            list_url("https://example.com/list.JSON?v=2").unwrap(),
            "https://example.com/list.JSON?v=2"
        );
        assert!(list_url("").is_err());
    }

    #[test]
    fn urls_are_normalised() {
        assert_eq!(
            normalize_url("127.0.0.1:30110").unwrap(),
            "http://127.0.0.1:30110"
        );
        assert_eq!(
            normalize_url(" https://list.example.com/ ").unwrap(),
            "https://list.example.com"
        );
        assert!(normalize_url("").is_err());
        assert!(normalize_url("ftp://x").is_err());
        assert!(normalize_url("http://a b").is_err());
    }
}
