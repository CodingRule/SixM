//! Resources that name others with `dependency`: start order, refusals, and
//! stopping and restarting what depends on a resource.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;

use sixm_server::resources::ResourceManager;
use sixm_server::{Logger, Server, ServerOptions};

fn run(test: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, test);
}

struct Setup {
    dir: PathBuf,
    resources: ResourceManager,
    log: Rc<RefCell<Vec<String>>>,
}

impl Setup {
    /// A resource folder holding `(name, manifest lines)`, each resource with
    /// an empty server script unless its manifest names another.
    fn new(test: &str, resources: &[(&str, &str)]) -> Setup {
        let dir = std::env::temp_dir().join(format!("sixm-deps-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (name, lines) in resources {
            let folder = dir.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(
                folder.join("manifest.lua"),
                format!("server_script 'server.lua'\n{lines}\n"),
            )
            .unwrap();
            std::fs::write(folder.join("server.lua"), "").unwrap();
        }
        let (logger, log) = Logger::capture();
        let server = Server::new(ServerOptions {
            port: 0,
            host: "127.0.0.1".to_string(),
            logger: Logger::silent(),
            ..ServerOptions::default()
        })
        .unwrap();
        let resources = ResourceManager::new(server, &dir, logger, BTreeMap::new());
        resources.scan();
        Setup {
            dir,
            resources,
            log,
        }
    }

    fn logged(&self, needle: &str) -> bool {
        self.log.borrow().iter().any(|line| line.contains(needle))
    }

    /// Where the first line holding `needle` is in the log.
    fn position(&self, needle: &str) -> usize {
        self.log
            .borrow()
            .iter()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("nothing logged with {needle:?}"))
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        self.resources.stop_all();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `core`, `bank` that needs it, and `shop` that needs `bank`.
const CHAIN: [(&str, &str); 3] = [
    ("core", ""),
    ("bank", "dependency 'core'"),
    ("shop", "dependencies { 'bank', 'core' }"),
];

#[test]
fn starting_a_resource_starts_what_it_depends_on_first() {
    run(async {
        let setup = Setup::new("order", &CHAIN);
        assert!(setup.resources.start("shop"));
        assert_eq!(setup.resources.running(), ["core", "bank", "shop"]);
        // Starting one that is already running changes nothing.
        assert!(setup.resources.start("bank"));
        assert_eq!(setup.resources.running(), ["core", "bank", "shop"]);
    });
}

#[test]
fn a_dependency_runs_before_the_scripts_that_need_it() {
    run(async {
        let setup = Setup::new("exports", &CHAIN);
        std::fs::write(
            setup.dir.join("core/server.lua"),
            "exports('greeting', function() return 'hello from core' end)",
        )
        .unwrap();
        // Called while bank's script loads: core must already be running.
        std::fs::write(
            setup.dir.join("bank/server.lua"),
            "print(exports.core:greeting())",
        )
        .unwrap();
        assert!(setup.resources.start("bank"));
        assert!(setup.logged("hello from core"));
    });
}

#[test]
fn a_resource_whose_dependency_is_missing_or_fails_does_not_start() {
    run(async {
        let setup = Setup::new(
            "missing",
            &[
                ("lonely", "dependency 'nowhere'"),
                ("broken", "server_script 'gone.lua'"),
                ("needs_broken", "dependency 'broken'"),
            ],
        );
        assert!(!setup.resources.start("lonely"));
        assert!(setup.logged("cannot start \"lonely\": it needs \"nowhere\", which did not start"));

        assert!(!setup.resources.start("needs_broken"));
        assert!(setup.logged("cannot start \"broken\": script \"gone.lua\""));
        assert!(setup.logged("cannot start \"needs_broken\": it needs \"broken\""));
        assert!(setup.resources.running().is_empty());
    });
}

#[test]
fn dependencies_in_a_circle_are_refused_and_nothing_starts() {
    run(async {
        let setup = Setup::new(
            "cycle",
            &[
                ("a", "dependency 'b'"),
                ("b", "dependency 'c'"),
                ("c", "dependency 'a'"),
                ("itself", "dependency 'itself'"),
            ],
        );
        assert!(!setup.resources.start("a"));
        assert!(setup.logged("go round in a circle (a -> b -> c -> a)"));
        assert!(!setup.resources.start("itself"));
        assert!(setup.logged("(itself -> itself)"));
        assert!(setup.resources.running().is_empty());
    });
}

#[test]
fn stopping_a_resource_first_stops_what_depends_on_it() {
    run(async {
        let mut resources = CHAIN.to_vec();
        resources.push(("other", ""));
        let setup = Setup::new("stop", &resources);
        assert!(setup.resources.start("other"));
        assert!(setup.resources.start("shop"));

        assert!(setup.resources.stop("core"));
        assert_eq!(setup.resources.running(), ["other"]);
        let shop = setup.position("stopped resource shop");
        let bank = setup.position("stopped resource bank");
        let core = setup.position("stopped resource core");
        assert!(shop < bank && bank < core, "stopped in the wrong order");
    });
}

#[test]
fn restarting_a_resource_starts_what_depends_on_it_again() {
    run(async {
        let mut resources = CHAIN.to_vec();
        resources.push(("other", ""));
        let setup = Setup::new("restart", &resources);
        assert!(setup.resources.start("shop"));
        assert!(setup.resources.start("other"));

        assert!(setup.resources.restart("bank"));
        // core was not touched; shop came back after bank.
        assert_eq!(setup.resources.running(), ["core", "other", "bank", "shop"]);
        assert!(!setup.logged("stopped resource core"));
        assert!(setup.logged("stopped resource shop"));
    });
}
