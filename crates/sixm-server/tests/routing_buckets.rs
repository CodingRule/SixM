//! The routing bucket functions as server scripts see them. What buckets do
//! to snapshots, owners and seats is in tests/core.rs.

use std::collections::BTreeMap;

use sixm_server::resources::ResourceManager;
use sixm_server::{Logger, Server, ServerOptions};

#[test]
fn scripts_read_and_set_routing_buckets_and_bad_buckets_are_errors() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, async {
        let dir = std::env::temp_dir().join(format!("sixm-buckets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("rooms");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("manifest.lua"), "server_script 'server.lua'\n").unwrap();
        std::fs::write(
            folder.join("server.lua"),
            r#"
local car = CreateVehicle(1, 0.0, 0.0, 0.0)
print('new car', GetEntityRoutingBucket(car))
print('moved', SetEntityRoutingBucket(car, 4294967295), GetEntityRoutingBucket(car))
print('unknown car', SetEntityRoutingBucket(999, 1), GetEntityRoutingBucket(999))
print('unknown player', SetPlayerRoutingBucket(5, 1), GetPlayerRoutingBucket(5))
for _, bad in ipairs({ -1, 4294967296, 1.5, 'two' }) do
  local ok, err = pcall(SetEntityRoutingBucket, car, bad)
  print('bad', ok, err:find('the bucket must be a whole number', 1, true) ~= nil)
end
"#,
        )
        .unwrap();

        let (logger, log) = Logger::capture();
        let server = Server::new(ServerOptions {
            port: 0,
            logger: Logger::silent(),
            ..ServerOptions::default()
        })
        .unwrap();
        let resources = ResourceManager::new(server, &dir, logger, BTreeMap::new());
        resources.scan();
        assert!(resources.start("rooms"));

        let printed: Vec<String> = log.borrow().clone();
        let has = |needle: &str| printed.iter().any(|line| line.contains(needle));
        assert!(has("new car\t0"), "{printed:#?}");
        assert!(has("moved\ttrue\t4294967295"), "{printed:#?}");
        assert!(has("unknown car\tfalse\tnil"), "{printed:#?}");
        assert!(has("unknown player\tfalse\tnil"), "{printed:#?}");
        assert_eq!(
            printed
                .iter()
                .filter(|line| line.contains("bad\tfalse\ttrue"))
                .count(),
            4,
            "{printed:#?}"
        );
        resources.stop_all();
        let _ = std::fs::remove_dir_all(dir);
    });
}
