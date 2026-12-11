//! sixm-client: a headless client. It connects, runs the server's client-side
//! Lua, prints what happens, and takes commands from standard input.

use std::cell::Cell;
use std::io::BufRead;
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sixm_client::{Client, ClientListener, ClientOptions, DEFAULT_PORT, VERSION};

const HELP: &str = "\
Usage: sixm-client [options]

  -H, --host <address>   server address            (default: 127.0.0.1)
  -p, --port <number>    server port               (default: 30120)
  -n, --name <name>      player name               (default: Player)
      --pos <x,y,z>      starting position         (default: 0,0,0)
      --wander           walk around at random
      --secure           connect with TLS (for servers behind a TLS reverse proxy)
      --key <file>       the player key to prove to the server, created if the
                         file does not exist; the server then knows this player
                         as key:<public key> (bots share it)
      --bots <count>     load test: join as <count> wandering players named
                         <name>-1, <name>-2, ... and print statistics
      --spread <metres>  bots start within this distance of --pos  (default: 100)
      --ramp <per sec>   how fast the bots join                    (default: 50)
      --bot-scripts      bots run the server's client-side Lua too (default: off)
  -v, --version          print the version
  -h, --help             print this help

While connected, type a command and press Enter. Commands the server's
resources define (such as \"say hello\" or \"players\") work here, plus:

  /pos x y z     move to a position
  /list          list the players you know about
  /quit          disconnect
";

struct Args {
    options: ClientOptions,
    pos: Option<(f32, f32, f32)>,
    wander: bool,
    bots: u32,
    spread: f32,
    ramp: f32,
    bot_scripts: bool,
}

/// Most bots one process will run. Each is a full client with its own connection.
const MAX_BOTS: u32 = 10_000;

fn parse_pos(text: &str, separator: char) -> Option<(f32, f32, f32)> {
    let parts: Vec<f32> = text
        .split(separator)
        .filter(|p| !p.is_empty())
        .map(|p| p.trim().parse().ok())
        .collect::<Option<_>>()?;
    match parts[..] {
        [x, y, z] if x.is_finite() && y.is_finite() && z.is_finite() => Some((x, y, z)),
        _ => None,
    }
}

/// `Ok(None)` means the request was answered (help or version) and there is nothing to run.
fn parse_args(argv: impl Iterator<Item = String>) -> Result<Option<Args>, String> {
    let mut args = Args {
        options: ClientOptions::default(),
        pos: None,
        wander: false,
        bots: 0,
        spread: 100.0,
        ramp: 50.0,
        bot_scripts: false,
    };
    let mut argv = argv.peekable();
    while let Some(arg) = argv.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = |name: &str| {
            inline
                .clone()
                .or_else(|| argv.next())
                .ok_or(format!("{name} needs a value"))
        };
        match flag.as_str() {
            "-h" | "--help" => {
                print!("SixM headless client {VERSION}\n\n{HELP}");
                return Ok(None);
            }
            "-v" | "--version" => {
                println!("{VERSION}");
                return Ok(None);
            }
            "-H" | "--host" => args.options.host = value("--host")?,
            "-n" | "--name" => args.options.name = value("--name")?,
            "-p" | "--port" => {
                args.options.port = value("--port")?
                    .parse()
                    .map_err(|_| "--port must be a number from 1 to 65535".to_string())?;
            }
            "--pos" => {
                let text = value("--pos")?;
                args.pos = Some(
                    parse_pos(&text, ',')
                        .ok_or("--pos expects three numbers, e.g. --pos 10,20,0")?,
                );
            }
            "--wander" => args.wander = true,
            "--bots" => {
                args.bots = value("--bots")?
                    .parse()
                    .ok()
                    .filter(|n| (1..=MAX_BOTS).contains(n))
                    .ok_or(format!("--bots must be a number from 1 to {MAX_BOTS}"))?;
            }
            "--spread" => {
                args.spread = value("--spread")?
                    .parse()
                    .ok()
                    .filter(|m: &f32| m.is_finite() && *m >= 0.0)
                    .ok_or("--spread must be a distance in metres, 0 or more")?;
            }
            "--ramp" => {
                args.ramp = value("--ramp")?
                    .parse()
                    .ok()
                    .filter(|r: &f32| r.is_finite() && *r > 0.0)
                    .ok_or("--ramp must be a number of bots per second, above 0")?;
            }
            "--bot-scripts" => args.bot_scripts = true,
            "--secure" => args.options.secure = true,
            "--key" => {
                let path = value("--key")?;
                let identity = sixm_client::key_file::load_or_create(Path::new(&path))
                    .map_err(|e| format!("--key: {e}"))?;
                args.options.identity = Some(identity);
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    if args.options.port == 0 {
        args.options.port = DEFAULT_PORT;
    }
    Ok(Some(args))
}

/// A slowly turning walk, as a stand-in for a player moving about.
struct Walk {
    heading: Cell<f32>,
    last_step: Cell<Instant>,
    /// xorshift state; good enough for a random walk.
    rng: Cell<u64>,
}

impl Walk {
    fn new(seed: u64) -> Walk {
        let seed = seed | 1;
        Walk {
            heading: Cell::new((seed % 360) as f32),
            last_step: Cell::new(Instant::now()),
            rng: Cell::new(seed),
        }
    }

    /// Uniform in [0, 1).
    fn random(&self) -> f32 {
        let mut x = self.rng.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng.set(x);
        (x >> 40) as f32 / (1u64 << 24) as f32
    }

    fn step(&self, client: &Client) {
        const SPEED: f32 = 4.0; // metres per second
        let dt = self
            .last_step
            .replace(Instant::now())
            .elapsed()
            .as_secs_f32();
        let heading = (self.heading.get() + (self.random() - 0.5) * 400.0 * dt).rem_euclid(360.0);
        self.heading.set(heading);
        let (sin, cos) = heading.to_radians().sin_cos();
        client.update_state(|s| {
            s.vx = cos * SPEED;
            s.vy = sin * SPEED;
            s.x += s.vx * dt;
            s.y += s.vy * dt;
            s.heading = heading;
        });
    }
}

/// Prints what happens and, with `--wander`, walks the player about.
struct Terminal {
    wander: bool,
    walk: Walk,
    done: Cell<Option<tokio::sync::oneshot::Sender<()>>>,
}

/// One load-test player: walks, prints nothing, and notes when it is dropped.
struct Bot {
    walk: Walk,
    dropped: Cell<bool>,
}

impl ClientListener for Bot {
    fn tick(&self, client: &Client) {
        self.walk.step(client);
    }

    fn disconnected(&self, _reason: &str) {
        self.dropped.set(true);
    }
}

impl ClientListener for Terminal {
    fn print(&self, line: &str) {
        println!("{line}");
    }

    fn player_joined(&self, id: u16, name: &str) {
        println!("* {name} (#{id}) joined");
    }

    fn player_left(&self, id: u16, name: &str, reason: &str) {
        if reason.is_empty() {
            println!("* {name} (#{id}) left");
        } else {
            println!("* {name} (#{id}) left: {reason}");
        }
    }

    fn tick(&self, client: &Client) {
        if self.wander {
            self.walk.step(client);
        }
    }

    fn disconnected(&self, reason: &str) {
        println!("disconnected: {reason}");
        if let Some(done) = self.done.take() {
            let _ = done.send(());
        }
    }
}

fn handle_line(client: &Client, line: &str) {
    let raw = line.trim();
    if raw.is_empty() {
        return;
    }
    let bare = raw.strip_prefix('/').unwrap_or(raw);
    let (command, rest) = bare.split_once(char::is_whitespace).unwrap_or((bare, ""));
    match command {
        "quit" | "exit" => client.disconnect("Quit."),
        "pos" => match parse_pos(rest, ' ') {
            Some((x, y, z)) => {
                client.set_coords(x, y, z);
                println!("moved to {x}, {y}, {z}");
            }
            None => println!("usage: /pos x y z"),
        },
        "list" => {
            println!("#{} {} (you)", client.id(), client.name());
            for p in client.players() {
                match p.state {
                    Some(s) => {
                        println!("#{} {} at {:.1}, {:.1}, {:.1}", p.id, p.name, s.x, s.y, s.z)
                    }
                    None => println!("#{} {} (out of range)", p.id, p.name),
                }
            }
        }
        _ => client.execute_command(raw),
    }
}

/// What the bots that are still connected measure right now.
#[derive(Debug, Default, PartialEq)]
struct SwarmStats {
    connected: usize,
    dropped: usize,
    ping_avg: f64,
    ping_max: i32,
    /// How many other players the average bot has in streaming range.
    streamed_avg: f64,
    /// Snapshot bytes the connected bots have received, all together.
    snapshot_bytes: u64,
}

fn swarm_stats(bots: &[(Client, Rc<Bot>)]) -> SwarmStats {
    let mut stats = SwarmStats::default();
    let (mut ping_sum, mut ping_count, mut streamed) = (0i64, 0i64, 0usize);
    for (client, bot) in bots {
        if bot.dropped.get() || !client.is_connected() {
            stats.dropped += 1;
            continue;
        }
        stats.connected += 1;
        let ping = client.ping();
        if ping >= 0 {
            ping_sum += i64::from(ping);
            ping_count += 1;
            stats.ping_max = stats.ping_max.max(ping);
        }
        stats.snapshot_bytes += client.snapshot_bytes();
        streamed += client
            .players()
            .iter()
            .filter(|p| p.state.is_some())
            .count();
    }
    if ping_count > 0 {
        stats.ping_avg = ping_sum as f64 / ping_count as f64;
    }
    if stats.connected > 0 {
        stats.streamed_avg = streamed as f64 / stats.connected as f64;
    }
    stats
}

/// `--bots`: join as many players and report how the server copes.
async fn run_swarm(args: Args, seed: u64) -> ExitCode {
    let (cx, cy, cz) = args.pos.unwrap_or((0.0, 0.0, 0.0));
    let placement = Walk::new(seed);
    let mut bots: Vec<(Client, Rc<Bot>)> = Vec::new();
    let mut refused = 0u32;
    let mut last_refusal = String::new();
    let gap = Duration::from_secs_f32(1.0 / args.ramp);
    println!(
        "joining {}:{} with {} bot(s), {} per second",
        args.options.host, args.options.port, args.bots, args.ramp
    );
    for n in 1..=args.bots {
        let options = ClientOptions {
            name: format!("{}-{n}", args.options.name),
            run_scripts: args.bot_scripts,
            ..args.options.clone()
        };
        let bot = Rc::new(Bot {
            walk: Walk::new(seed.wrapping_mul(u64::from(n)).wrapping_add(u64::from(n))),
            dropped: Cell::new(false),
        });
        match Client::connect(options, bot.clone()).await {
            Ok(client) => {
                // Uniform over a disc, so the crowd is as dense at the edge as in the middle.
                let (angle, radius) = (
                    placement.random() * std::f32::consts::TAU,
                    placement.random().sqrt() * args.spread,
                );
                client.set_coords(cx + angle.cos() * radius, cy + angle.sin() * radius, cz);
                bots.push((client, bot));
            }
            Err(reason) => {
                refused += 1;
                last_refusal = reason;
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(gap) => {}
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    if refused > 0 {
        println!("{refused} bot(s) could not join; the last reason: {last_refusal}");
    }
    if bots.is_empty() {
        return ExitCode::FAILURE;
    }

    let mut report = tokio::time::interval(Duration::from_secs(5));
    report.tick().await;
    let mut last = (swarm_stats(&bots).snapshot_bytes, Instant::now());
    loop {
        tokio::select! {
            _ = report.tick() => {
                let s = swarm_stats(&bots);
                // Snapshot traffic per bot over the last report, in kB/s.
                let seconds = last.1.elapsed().as_secs_f64().max(0.001);
                let per_bot = s.snapshot_bytes.saturating_sub(last.0) as f64
                    / seconds
                    / s.connected.max(1) as f64
                    / 1000.0;
                last = (s.snapshot_bytes, Instant::now());
                println!(
                    "bots: {} connected, {} dropped | ping avg {:.1} ms, max {} ms | each sees {:.1} player(s), receives {:.1} kB/s",
                    s.connected, s.dropped, s.ping_avg, s.ping_max, s.streamed_avg, per_bot
                );
                if s.connected == 0 {
                    println!("every bot was dropped");
                    return ExitCode::FAILURE;
                }
            }
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    for (client, _) in &bots {
        client.disconnect("Quit.");
    }
    // Let the close frames leave before the runtime goes away.
    tokio::time::sleep(Duration::from_millis(200)).await;
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(Some(args)) => args,
        Ok(None) => return ExitCode::SUCCESS,
        Err(message) => {
            eprint!("{message}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };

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
    let local = tokio::task::LocalSet::new();
    local.block_on(&runtime, async move {
        let (done_tx, mut done) = tokio::sync::oneshot::channel();
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1)
            | 1;
        if args.bots > 0 {
            return run_swarm(args, seed).await;
        }
        let terminal = Rc::new(Terminal {
            wander: args.wander,
            walk: Walk::new(seed),
            done: Cell::new(Some(done_tx)),
        });

        let (host, port) = (args.options.host.clone(), args.options.port);
        let client = match Client::connect(args.options, terminal).await {
            Ok(client) => client,
            Err(reason) => {
                eprintln!("could not join {host}:{port}: {reason}");
                return ExitCode::FAILURE;
            }
        };
        if let Some((x, y, z)) = args.pos {
            client.set_coords(x, y, z);
        }
        println!(
            "joined \"{}\" as {} (#{}), {} other player(s) online",
            client.server_name(),
            client.name(),
            client.id(),
            client.players().len()
        );

        // Standard input is read on its own thread; lines are handed to the client's thread.
        let (line_tx, mut lines) = tokio::sync::mpsc::unbounded_channel::<String>();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if line_tx.send(line).is_err() {
                    break;
                }
            }
        });

        let mut input_open = true;
        loop {
            tokio::select! {
                line = lines.recv(), if input_open => match line {
                    Some(line) => handle_line(&client, &line),
                    // Standard input ended (no terminal attached): stay connected.
                    None => input_open = false,
                },
                _ = &mut done => break,
                _ = tokio::signal::ctrl_c() => client.disconnect("Quit."),
            }
        }
        ExitCode::SUCCESS
    })
}
