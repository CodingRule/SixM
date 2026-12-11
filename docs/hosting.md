# Hosting a server

This covers running a SixM server that other people can join. Read the limits at the end before you open one to the
public: SixM is pre-alpha.

## What you need

- A machine that stays on, running 64-bit Windows or Linux. Use the release archive for your system, or build from
  source on any system with a Rust toolchain (see the [README](../README.md#quick-start)).
- One **TCP** port, `30120` by default. HTTP and the game connection share it. No UDP port is used.
- Little else. `sixm-server` is a single executable (about 4 MB on Windows) with nothing to install beside it,
  and a full 32-player server measured about 13 MB of memory on a Windows desktop PC.

> [!NOTE]
> The Linux build is new in 0.2.0. It is built and its tests pass in CI, but nobody has run it on a real Linux host
> yet. Please report how it goes.

## Start it

From a release, unpack the archive first. On Windows, extract `sixm-<version>-windows-x64.zip` and run this in the
extracted folder:

```powershell
.\sixm-server.exe
```

On Linux:

```sh
tar -xzf sixm-0.4.0-linux-x64.tar.gz
```

```sh
cd sixm-0.4.0
```

```sh
./sixm-server
```

From source:

```powershell
cargo run --release -p sixm-server
```

The server reads `server.cfg` and the `resources` folder next to the executable when a `resources` folder is there
(as in a release archive), and otherwise from the current folder (as when run from source). Useful options:

| Option | Meaning |
|---|---|
| `-c`, `--config <file>` | Use another configuration file |
| `-r`, `--resources <dir>` | Use another resources folder |
| `-p`, `--port <number>` | Override the port from the configuration |
| `--no-console` | Do not read commands from standard input. Use this when running as a service |
| `--log-level <level>` | `debug`, `info`, `warn` or `error`. The `SIXM_LOG_LEVEL` environment variable sets the default |

Check it is up by opening `http://localhost:30120/` on the server machine.

The release executables are not code-signed, so Windows SmartScreen may warn the first time you run one. Each
release comes with a `SHA256SUMS.txt` file if you want to check a download. On Windows, compare the output of this
with the line for the zip:

```powershell
Get-FileHash .\sixm-0.4.0-windows-x64.zip -Algorithm SHA256
```

On Linux, with `SHA256SUMS.txt` in the same folder as the archive:

```sh
sha256sum --ignore-missing -c SHA256SUMS.txt
```

## Let players on your network join

Players connect to the server machine's local address, for example `192.168.1.20`:

```powershell
.\sixm-client.exe --host 192.168.1.20 --name Alice
```

On Windows the firewall asks the first time the server runs; allow it on the network types you use. To add the rule
yourself, run this in an administrator PowerShell:

```powershell
New-NetFirewallRule -DisplayName "SixM server" -Direction Inbound -Protocol TCP -LocalPort 30120 -Action Allow
```

## Let players on the internet join

1. Give the server machine a fixed local address (a DHCP reservation in your router).
2. In the router, forward **TCP 30120** to that address.
3. Give players your public IP address, or a DNS name that points at it.

Some internet providers put customers behind carrier-grade NAT, where port forwarding cannot work. In that case rent
a small VPS and run the server there.

The listen address is set in `server.cfg`. `0.0.0.0` accepts connections from anywhere; `127.0.0.1` accepts them only
from the same machine, which is what you want behind a reverse proxy:

```cfg
endpoint_add_tcp "0.0.0.0:30120"
```

## Encryption (TLS)

The server speaks plain HTTP and WebSocket. Anyone on the path can read and alter the traffic. For a public server,
put a reverse proxy that terminates TLS in front of it and have the server listen on `127.0.0.1` only.

Any proxy that supports WebSocket upgrades works. With [Caddy](https://caddyserver.com), which obtains a certificate
by itself, the whole configuration is:

```
play.example.com {
    reverse_proxy 127.0.0.1:30120
}
```

Players then connect with `--secure` on the proxy's port:

```powershell
.\sixm-client.exe --host play.example.com --port 443 --secure --name Alice
```

Behind a proxy the server would otherwise see every player coming from the proxy's address. Name the proxy
addresses in `server.cfg` and the server believes `X-Forwarded-For` from them, and nobody else:

```
sv_proxies "127.0.0.1, 10.0.0.5"
```

The client address is the right-most one in the header that is not itself a listed proxy, so a chain of two
proxies works. `GetPlayerEndpoint` and the `ip:` identifier then show the player, not the proxy.

The proxy must also pass the `Host` header on unchanged, which Caddy does: players' key proofs name the host they
dialled. Set `sv_playerKeyHosts "play.example.com"` (or `sv_listing_address`) so the server knows that name is its
own; see [identity.md](identity.md#which-host).

Entries are single addresses, not ranges. A proxy that adds its own `X-Forwarded-For` line instead of appending
to the client's is read correctly, and so is an entry with a port (`203.0.113.9:51234`). If the entry a proxy
added is not an address at all, the server stops there and uses the proxy's address, rather than believe
whatever the client wrote before it.

## Run it as a service on Linux

A systemd unit, assuming the release archive was unpacked into `/opt/sixm` (so that `/opt/sixm/sixm-server`,
`/opt/sixm/server.cfg` and `/opt/sixm/resources` exist):

```ini
[Unit]
Description=SixM server
After=network-online.target
Wants=network-online.target

[Service]
User=sixm
WorkingDirectory=/opt/sixm
ExecStart=/opt/sixm/sixm-server --no-console
Restart=on-failure
NoNewPrivileges=true

[Install]
WantedBy=multi-user.target
```

Run it as its own unprivileged user, never as root.

## Operating it

Type these in the server console:

| Command | Does |
|---|---|
| `help` | List the console commands |
| `status` | Player count, tick and running resources, then each player's id, name, ping and address |
| `kick <id> [reason]` | Remove a player |
| `ban <id or identifier> [reason]` | Ban a player (every identifier they have) or one identifier such as `ip:203.0.113.7` or `key:3b6a…`, and remove whoever playing has it |
| `unban <identifier>` | Lift a ban |
| `banlist` | List the bans |
| `resources` | List resources and whether they are started |
| `start <resource>`, `stop <resource>` | Start or stop a resource |
| `restart <resource>`, `ensure <resource>` | Stop the resource if it is running, reread its files from disk and start it |
| `refresh` | Look for new resource folders |
| `quit` | Stop the server and disconnect everyone |

Resources add their own commands; the bundled ones add `say <text>` and `players`. Ctrl+C stops the server the same
way `quit` does.

Bans are kept in `bans.json`, beside `server.cfg`, and last across restarts. A banned client is refused before
it takes a slot, with the reason. The file is plain JSON you can edit while the server is stopped; if it cannot be
read, the server refuses to start rather than run with no bans. Run without a configuration file, the server keeps
bans in memory only.

A player who joined with a player key has two identifiers, `ip:` and `key:` ([identity.md](identity.md)). A ban on
the key follows the player to any address, for as long as they keep that key; a ban on the address follows the
address. `ban <player id>` bans both. A player without a key has only `ip:`, and `sv_requirePlayerKey true` keeps
such players out.

Clients that are already connected keep the client scripts they received when they joined, so after `restart` they
have to reconnect to get new client code.

Monitoring tools can poll `/dynamic.json` for the player count and `/players.json` for names and pings. Those
endpoints are public and unauthenticated; they never include addresses.

## The database

Resources that store data need `sql_connection` in `server.cfg` (see
[configuration.md](configuration.md#database)). With `sql_connection "sixm.db"` the data is one SQLite file next to
`server.cfg`.

- **Back it up.** Stop the server and copy the file. While the server runs, copy it with SQLite's own tools
  (`sqlite3 sixm.db ".backup backup.db"`), not with a plain file copy, which can catch a half-written change.
- **Keep it on a local disk.** SQLite's file locking is not reliable on network shares.
- The account the server runs as needs to write to the file and to its folder.
- Every resource can read and change every table. Only run resources you trust.

## What has been tested

| Scenario | Result |
|---|---|
| 32 players on a 32-slot server, through the machine's LAN address (Windows desktop, 0.2.0) | Every client received 20 snapshots per second, no errors, about 13 MB of server memory |
| A 33rd player | Refused with "server is full" |
| 40 bots from `sixm-client --bots 40` on the same machine (Windows desktop, 0.3.0, debug build) | All stayed connected; each was sent the other 39; ping under 1 ms |
| A client through a TLS reverse proxy with `--secure` | Worked with 0.1. **Not tested again** since the client was rewritten in Rust |
| Players joining from another machine or across the internet | **Not tested yet** |
| 100 to 1,000 bots, release build, bots on the same machine as the server (Windows, Ryzen 7 5800X3D, 0.4.0) | See [How many players one server holds](#how-many-players-one-server-holds) below |
| The database with real load | **Not tested** beyond the automated tests, which use small tables |
| The Linux executables and the systemd unit above | **Not run on a real host.** The Linux build and its test suite pass in CI |

### How many players one server holds

Release build of 0.4.0 on Windows 11, AMD Ryzen 7 5800X3D (8 cores, 16 threads), 32 GB. The server and the bots ran
on the same machine, with the bots split over one `sixm-client --bots` process per 250. `sv_tickrate 20`,
`sv_streamdistance 500`. Figures are averages over 30 seconds after the crowd had settled. "Server CPU" is the
share of one core: the server runs on a single thread, so 100 % is its ceiling.

| Bots | `--spread` | Stayed connected | Ping avg / max | Players each bot is sent | Server CPU | Server memory |
|---:|---:|---|---|---:|---:|---:|
| 100 | 300 m | 100 of 100 | 0.4 / 2 ms | 88 | 5 % | 22 MB |
| 250 | 300 m | 250 of 250 | 2.1 / 8 ms | 226 | 19 % | 48 MB |
| 500 | 300 m | 500 of 500 | 5.3 / 24 ms | 444 | 54 % | 91 MB |
| 1,000 | 300 m | 1,000 of 1,000 | **123 / 359 ms** | 900 | **99 %** | 470 MB |
| 1,000 | 3,000 m | 1,000 of 1,000 | 11.7 / 35 ms | 26 | 82 % | 171 MB |

- **Up to 500 players in one crowd** the server keeps up with room to spare.
- **1,000 players in one crowd is the cliff.** The server's thread is saturated, ping climbs past 100 ms and memory
  grows as outgoing data queues up. Nobody was dropped during the 30 seconds measured.
- **Spreading the crowd out helps the ping and memory, less the CPU.** With 1,000 players over 3,000 m, each is
  sent only 26 others and ping stays low, but the server still uses 82 % of its core. The distance check in
  `send_snapshots` is about a million comparisons per tick, which is small next to that, so most of the cost is
  probably in handling 1,000 connections that each send and receive 20 frames a second. This was not profiled.
- With everyone in one crowd, CPU grows roughly with the square of the player count (5 % → 19 % → 54 % from
  100 → 250 → 500), because each of N players is sent the other N − 1 every tick.

### Measuring it yourself

The headless client can join as many players at once:

```sh
sixm-client --host 127.0.0.1 --bots 200 --spread 300
```

Each bot is a full client with its own connection, walking at random within `--spread` metres of `--pos`. Every
five seconds the client prints how many bots are still connected, their ping, and how many other players each one
is being sent, which is what `sv_streamdistance` controls. Set `sv_maxclients` high enough first. Bots do not run the
server's client-side Lua unless you add `--bot-scripts`.

Bots on the same machine as the server measure the server, not a network. Run them from another machine to see
both.

## Limits to know before going public

- **No accounts.** A player key gives a player an identifier that survives an address change, but a player can
  make a new key as easily as they can change address, and names are not unique. Plain `ws://` is not encrypted,
  so someone on the network path can still act as a player. See [identity.md](identity.md). A resource can refuse
  connections in `playerConnecting`.
- **One database, shared by all resources.** There are no per-resource permissions, and statements run one at a
  time: a slow statement makes the other resources' statements wait, up to `sql_timeout`.
- **No server list.** Players need your address.
- **Client state is trusted.** Positions are checked for being valid numbers, not for being possible.
- **A bad script can still hurt.** The watchdog stops a script that runs 50,000,000 Lua instructions without
  yielding, and the server keeps running, but everything waits while that script uses up its budget. The watchdog
  does not interrupt a single long call into a built-in function, and there is no memory limit for scripts. Only
  run resources you trust. See [scripting.md](scripting.md#limits-to-know-about).
- **No per-address connection limit.** There is a cap on connections that have not finished joining, and nothing more.
- **Clients are text-only.** There is no in-game client.
