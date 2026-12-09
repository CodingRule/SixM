//! sixm-master: the server list SixM servers announce themselves to.

use std::net::IpAddr;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use sixm_master::server::{Master, MasterOptions};
use sixm_master::DEFAULT_MASTER_PORT;

const HELP: &str = "\
Usage: sixm-master [options]

  -H, --host <address>   address to listen on            (default: 0.0.0.0)
  -p, --port <number>    port to listen on               (default: 30110)
      --proxy <ip>       a reverse proxy whose X-Forwarded-For is believed;
                         repeat for more than one
      --ttl <seconds>    drop a server this long after its last announcement
                                                         (default: 200)
  -v, --version          print the version
  -h, --help             print this help

Game servers list themselves by putting this in their server.cfg:

  sv_master \"http://<this machine>:30110\"

Launchers read the list from http://<this machine>:30110/servers.json
";

fn parse_args(argv: impl Iterator<Item = String>) -> Result<Option<MasterOptions>, String> {
    let mut options = MasterOptions::default();
    let mut argv = argv.peekable();
    while let Some(arg) = argv.next() {
        let mut value = |name: &str| argv.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "-h" | "--help" => {
                print!("SixM master list {}\n\n{HELP}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "-v" | "--version" => {
                println!("{}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "-H" | "--host" => options.host = value("--host")?,
            "-p" | "--port" => {
                options.port = value("--port")?
                    .parse()
                    .map_err(|_| "--port must be a number from 0 to 65535".to_string())?;
            }
            "--proxy" => {
                let ip: IpAddr = value("--proxy")?
                    .parse()
                    .map_err(|_| "--proxy must be an IP address".to_string())?;
                options.trusted_proxies.push(ip);
            }
            "--ttl" => {
                let seconds: u64 = value("--ttl")?
                    .parse()
                    .ok()
                    .filter(|s| (30..=86_400).contains(s))
                    .ok_or("--ttl must be a number of seconds from 30 to 86400")?;
                options.limits.ttl = Duration::from_secs(seconds);
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(Some(options))
}

fn main() -> ExitCode {
    let mut options = match parse_args(std::env::args().skip(1)) {
        Ok(Some(options)) => options,
        Ok(None) => return ExitCode::SUCCESS,
        Err(message) => {
            eprint!("{message}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    options.log = Arc::new(|line| println!("{line}"));
    if options.port == 0 {
        options.port = DEFAULT_MASTER_PORT;
    }

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("could not start the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async move {
        let host = options.host.clone();
        let master = match Master::start(options).await {
            Ok(master) => master,
            Err(e) => {
                eprintln!("could not listen: {e}");
                return ExitCode::FAILURE;
            }
        };
        println!(
            "SixM master list {} listening on {host}:{} (http://127.0.0.1:{}/servers.json)",
            env!("CARGO_PKG_VERSION"),
            master.port(),
            master.port()
        );
        let _ = tokio::signal::ctrl_c().await;
        ExitCode::SUCCESS
    })
}
