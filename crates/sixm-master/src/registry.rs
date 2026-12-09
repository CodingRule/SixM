//! The list itself: what is in it, what may be added, when an entry goes.
//! Pure bookkeeping with the clock passed in, so it is tested without waiting.

use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use crate::ListedServer;

/// Limits of a [`Registry`].
#[derive(Debug, Clone)]
pub struct Limits {
    /// An entry not announced again for this long is dropped.
    pub ttl: Duration,
    /// Servers in the whole list.
    pub max_servers: usize,
    /// Servers one IP address may list (several servers behind one address).
    pub max_per_ip: usize,
    /// One IP address may announce this often. Each accepted announcement
    /// makes the master open a connection, so this also bounds that.
    pub min_interval: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            ttl: crate::ENTRY_TTL,
            max_servers: 5000,
            max_per_ip: 8,
            min_interval: Duration::from_secs(5),
        }
    }
}

struct Entry {
    owner: IpAddr,
    seen: Instant,
    server: ListedServer,
}

/// Why an announcement is not even looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    TooOften,
    TooManyFromThisAddress,
    ListFull,
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Refusal::TooOften => "announced too often; once a minute is enough",
            Refusal::TooManyFromThisAddress => "too many servers listed from this address",
            Refusal::ListFull => "the list is full",
        }
    }
}

pub struct Registry {
    limits: Limits,
    /// By listed address.
    entries: BTreeMap<String, Entry>,
    /// When each IP address last had an announcement admitted.
    last_announce: HashMap<IpAddr, Instant>,
}

impl Registry {
    pub fn new(limits: Limits) -> Registry {
        Registry {
            limits,
            entries: BTreeMap::new(),
            last_announce: HashMap::new(),
        }
    }

    fn expire(&mut self, now: Instant) {
        let ttl = self.limits.ttl;
        self.entries.retain(|_, e| now.duration_since(e.seen) < ttl);
        let window = self.limits.min_interval;
        self.last_announce
            .retain(|_, at| now.duration_since(*at) < window);
    }

    /// Decide whether an announcement from `owner` for `address` is worth
    /// checking, and count it against that address's rate if so.
    pub fn admit(&mut self, owner: IpAddr, address: &str, now: Instant) -> Result<(), Refusal> {
        self.expire(now);
        if self.last_announce.contains_key(&owner) {
            return Err(Refusal::TooOften);
        }
        let known = self.entries.contains_key(address);
        if !known {
            if self.entries.len() >= self.limits.max_servers {
                return Err(Refusal::ListFull);
            }
            let from_owner = self.entries.values().filter(|e| e.owner == owner).count();
            if from_owner >= self.limits.max_per_ip {
                return Err(Refusal::TooManyFromThisAddress);
            }
        }
        self.last_announce.insert(owner, now);
        Ok(())
    }

    /// Add or refresh a server that passed its check.
    pub fn insert(&mut self, owner: IpAddr, server: ListedServer, now: Instant) {
        self.entries.insert(
            server.address.clone(),
            Entry {
                owner,
                seen: now,
                server,
            },
        );
    }

    /// The list: fullest servers first, then by name.
    pub fn list(&mut self, now: Instant) -> Vec<ListedServer> {
        self.expire(now);
        let mut servers: Vec<ListedServer> = self
            .entries
            .values()
            .map(|e| {
                let mut server = e.server.clone();
                server.age = now.duration_since(e.seen).as_secs();
                server
            })
            .collect();
        servers.sort_by(|a, b| {
            b.clients
                .cmp(&a.clients)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        servers
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(address: &str, name: &str, clients: u32) -> ListedServer {
        ListedServer {
            address: address.to_string(),
            secure: false,
            name: name.to_string(),
            build: "0.3.0".to_string(),
            protocol: 2,
            clients,
            max_clients: 32,
            tags: vec![],
            vars: BTreeMap::new(),
            resources: vec![],
            age: 0,
        }
    }

    fn ip(last: u8) -> IpAddr {
        IpAddr::from([203, 0, 113, last])
    }

    fn limits() -> Limits {
        Limits {
            ttl: Duration::from_secs(200),
            max_servers: 3,
            max_per_ip: 2,
            min_interval: Duration::from_secs(5),
        }
    }

    #[test]
    fn entries_are_listed_fullest_first_and_expire() {
        let mut registry = Registry::new(limits());
        let start = Instant::now();
        registry.insert(ip(1), server("203.0.113.1:30120", "beta", 3), start);
        registry.insert(ip(2), server("203.0.113.2:30120", "Alpha", 3), start);
        registry.insert(
            ip(3),
            server("203.0.113.3:30120", "busy", 20),
            start + Duration::from_secs(100),
        );

        let at = start + Duration::from_secs(150);
        let names: Vec<_> = registry.list(at).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["busy", "Alpha", "beta"]);
        assert_eq!(registry.list(at)[0].age, 50);

        // The first two were last seen 200 s ago.
        let later = start + Duration::from_secs(200);
        let names: Vec<_> = registry.list(later).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["busy"]);
        // Announcing again keeps an entry alive and updates it in place.
        registry.insert(ip(3), server("203.0.113.3:30120", "busy", 21), later);
        assert_eq!(registry.len(), 1);
        assert_eq!(registry.list(later)[0].clients, 21);
    }

    #[test]
    fn one_address_cannot_announce_too_often() {
        let mut registry = Registry::new(limits());
        let start = Instant::now();
        assert_eq!(registry.admit(ip(1), "a:1", start), Ok(()));
        assert_eq!(
            registry.admit(ip(1), "a:1", start + Duration::from_secs(4)),
            Err(Refusal::TooOften)
        );
        // Another address is not affected, and the first may announce again after the interval.
        assert_eq!(
            registry.admit(ip(2), "b:1", start + Duration::from_secs(4)),
            Ok(())
        );
        assert_eq!(
            registry.admit(ip(1), "a:1", start + Duration::from_secs(5)),
            Ok(())
        );
    }

    #[test]
    fn the_list_and_each_address_have_a_cap() {
        let mut registry = Registry::new(limits());
        let mut now = Instant::now();
        let mut step = || {
            now += Duration::from_secs(10);
            now
        };
        for port in [1, 2] {
            let address = format!("203.0.113.1:{port}");
            let at = step();
            assert_eq!(registry.admit(ip(1), &address, at), Ok(()));
            registry.insert(ip(1), server(&address, "s", 0), at);
        }
        let at = step();
        assert_eq!(
            registry.admit(ip(1), "203.0.113.1:3", at),
            Err(Refusal::TooManyFromThisAddress)
        );
        // Refreshing one it already lists is still fine.
        let at = step();
        assert_eq!(registry.admit(ip(1), "203.0.113.1:2", at), Ok(()));

        let at = step();
        assert_eq!(registry.admit(ip(2), "203.0.113.2:1", at), Ok(()));
        registry.insert(ip(2), server("203.0.113.2:1", "s", 0), at);
        let at = step();
        assert_eq!(
            registry.admit(ip(3), "203.0.113.3:1", at),
            Err(Refusal::ListFull)
        );
        assert!(Refusal::ListFull.message().contains("full"));
    }
}
