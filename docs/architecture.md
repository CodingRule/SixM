# Architecture

SixM has two programs, one shared protocol, and a library that puts the client inside another program. All of it
is written in Rust, in one Cargo workspace.

```mermaid
flowchart LR
  subgraph Clients
    HC["Headless client<br/>(client Lua runtime)"]
    GC["Client embedded in a game hook<br/>(sixm.dll)"]
    WEB["Browser / tools"]
  end

  subgraph Server["sixm-server, one TCP port (30120)"]
    WS["WebSocket endpoint"]
    HTTP["HTTP endpoints"]
    CORE["Server core"]
    RM["Resource manager"]
    subgraph Runtimes["Lua 5.4 runtimes, one per resource"]
      L1["resource A"]
      L2["resource B"]
    end
  end

  HC <-->|"JSON control + binary state"| WS
  GC -.->|same protocol| WS
  WEB -->|GET| HTTP
  WS <--> CORE
  HTTP --> CORE
  CORE <--> RM
  RM <--> L1
  RM <--> L2
```

## Pieces

**Server core** (`crates/sixm-server/src/core.rs`). Accepts connections, runs the handshake, assigns player slots
and runs the tick loop (20 Hz by default). On each tick it sends every client a snapshot of the players near it;
players out of range are culled. It also applies rate limiting and tracks heartbeats. The core knows nothing about
scripting: the Lua layer plugs into it through a handler trait.

**HTTP endpoints.** The same port answers plain HTTP: a status page at `/`, plus `/info.json`, `/players.json` and
`/dynamic.json`. A request that asks for a WebSocket upgrade on `/` or `/ws` becomes a player connection.

**Resource manager** (`crates/sixm-server/src/resources.rs`). Finds the resources on disk, loads each started
resource's `manifest.lua`, and routes events, commands and exports between resources and the network. It also
defines the server-side Lua functions (`GetPlayers`, `TriggerClientEvent`, ...). Reading `server.cfg` and the
operator's console commands are in `config.rs` and `app.rs`.

**Database** (`crates/sixm-server/src/db.rs`, `db.lua`). The `DB` script API. A call becomes a job for one worker
thread that owns the SQLite connection; the answer comes back over a channel and is handed to the script's
callback at the start of a later tick. Scripts get no file access: the worker refuses statements that would open
another file, and it enforces the time and size limits.

**Lua runtimes** (`crates/sixm-lua`). Each resource runs in its own Lua 5.4 state. The interpreter is the reference
Lua 5.4 implementation, embedded through [mlua](https://github.com/mlua-rs/mlua) and compiled into the executable,
so no system Lua is needed. Scripts are sandboxed: no `io`, no `package`, no `os.execute`, no filesystem access and
no native-code loading. The thread scheduler, events, commands and exports are themselves written in Lua
(`src/bootstrap.lua`); the Rust side sets up the state, converts values and runs the watchdog.

**Watchdog.** Every entry into a script (and every resume of a script thread) gets a budget of 50,000,000 Lua VM
instructions. A script that uses it up without yielding is stopped with an error, the error is logged, and the
server carries on. See [scripting.md](scripting.md#limits-to-know-about) for what the watchdog does not cover.

**Values between runtimes.** Lua states do not share memory. Event arguments, export arguments and results, and
everything sent over the network are converted to JSON and back, so only plain data crosses a resource boundary.

**Headless client** (`crates/sixm-client`). A client with no graphics. It connects, runs the client scripts of the
server's resources in its own Lua runtimes, and can simulate movement. It exists for tests and bots, and it lets
both halves of a resource be developed without a game. The connection logic is a library, so a future in-game
client can reuse it.

**Native calls** (`crates/sixm-natives`, `crates/sixm-client/src/game.rs`). A client script names a game native by
its id and writes the signature itself. `sixm-natives` checks the script's values against that signature, packs
them into the 8-byte cells a native takes, and unpacks what comes back. It calls nothing, and it holds no table of
natives. The call itself is made by a `GameBridge`, which the program inside the game provides. The headless
client and the launcher have none, so their scripts get an error. See [natives.md](natives.md).

**C interface** (`crates/sixm-client-ffi`, `include/sixm.h`). The client as `sixm.dll` / `libsixm.so`. The host
calls `sixm_client_pump` once per frame; that call polls the network and runs timers and scripts without waiting,
on the host's thread. So scripts run on the thread the host pumps from, which lets a host that pumps from the
game's script thread serve native calls directly. See [embedding.md](embedding.md).

**Server lists** (`crates/sixm-master`). The code that reads any master list, and `sixm-master`, a list as a
program: servers announce themselves to it and it connects back to check each one before listing it. A server
with `sv_master` set announces once a minute. See [server-list.md](server-list.md).

**Launcher** (`crates/sixm-launcher-core`, `launcher/`). A desktop app. The core crate is the launcher without its
window: settings, the server browser, the console's commands, and one session, which is a `sixm-client` on its own
thread. `launcher/src-tauri` is a thin Tauri shell that passes the window's requests to the core and its events
back; `launcher/ui` is the window, plain HTML, CSS and JavaScript. The shell is kept out of the workspace because it
needs a system web view to build. See [launcher.md](launcher.md).

**Shared protocol** (`crates/sixm-protocol`). `src/lib.rs` defines the message types and binary layouts used by
both sides. See [protocol.md](protocol.md).

## Threading

The server and the client are single-threaded. Each runs a tokio current-thread runtime that drives the sockets,
the tick loop and every Lua runtime in turn, so server state needs no locks and a script never runs at the same
time as another script. SixM starts two more threads, and neither runs scripts or touches server state: one reads
lines from standard input and hands them to the main thread, and, when a database is configured, one runs SQL
statements so that a slow statement cannot hold up the tick loop.

The cost of this design is that one slow script delays everything else until it yields or the watchdog stops it.

The embedded client keeps the same model with no thread of its own: its tokio runtime only runs while the host is
inside `sixm_client_pump`. Name lookups for the connection use tokio's blocking pool, as in the headless client.

## Technology

| | |
|---|---|
| Language | Rust (edition 2021, minimum version 1.80), one Cargo workspace |
| Async runtime | `tokio`, current-thread |
| Networking | WebSocket over TCP (`tokio-tungstenite`), HTTP/1 with `hyper` on the same port |
| Scripting | Lua 5.4 through `mlua`, built from the vendored Lua sources |
| Database | SQLite through `rusqlite`, built from the bundled SQLite sources (Cargo feature `sqlite`, on by default) |
| Launcher | Tauri 2; the window is static HTML, CSS and JavaScript with no framework |
| Outgoing HTTP | `reqwest`, for announcing to and reading server lists |
| Embedding | C ABI (`include/sixm.h`), a `cdylib` built from `crates/sixm-client-ffi` |
| Packaging | Source, or native executables for Windows x64 and Linux x64 attached to each release |

## Source layout

```
Cargo.toml                    workspace manifest
crates/sixm-protocol/src/
  lib.rs                      wire protocol: messages, binary frames, limits
  command.rs                  command-line splitting
crates/sixm-lua/src/
  lib.rs                      Lua state setup, sandbox, watchdog, entry points
  bootstrap.lua               scheduler, events, commands, exports, vector3
  json.rs                     Lua <-> JSON conversion
crates/sixm-natives/src/
  lib.rs                      value types, argument packing, signatures, the name hash
crates/sixm-server/src/
  core.rs                     networking, players, state sync, HTTP endpoints
  config.rs                   server.cfg parser
  manifest.rs                 manifest.lua parser
  resources.rs                resource manager and server-side Lua functions
  db.rs                       database worker thread (SQLite) and its limits
  db.lua                      the DB script API, on top of two Rust functions
  app.rs                      startup and console commands
  logger.rs                   log output
  main.rs                     sixm-server command line
crates/sixm-client/src/
  lib.rs                      client connection and client-side Lua functions
  game.rs                     natives for client scripts, the GameBridge trait
  main.rs                     sixm-client command line, bot swarm
crates/sixm-client-ffi/src/
  lib.rs                      the C interface
include/sixm.h                its header
crates/sixm-master/src/
  lib.rs                      list protocol types, address parsing
  client.rs                   announcing, reading a list, looking at one server
  registry.rs                 what is listed, limits, expiry
  server.rs, main.rs          the sixm-master program
crates/sixm-launcher-core/src/
  settings.rs                 name, master lists, favourites, history
  browser.rs                  the server list and one server's details
  console.rs                  what a console line means
  session.rs                  one connection, on its own thread
  launcher.rs                 the four behind one handle
launcher/src-tauri/           the Tauri shell (not in the workspace)
launcher/ui/                  the window
servers/, site/               the community server list and its page
```

Tests are unit tests inside those files plus integration tests in each crate's `tests` folder.
`cargo test --workspace` runs 188 of them. The ones for the game-facing parts use stand-ins for the game: a fake
`GameBridge` in `crates/sixm-client/tests/game.rs`, and C callbacks driven against a real server in
`crates/sixm-client-ffi/tests/embed.rs`. The launcher's logic and the master list are tested against real servers
on the test machine (`crates/sixm-launcher-core/tests`, `crates/sixm-master/tests`); the launcher's window is not
part of the automated tests. `crates/sixm-client-ffi/tests/smoke.c` checks the header from C and is
compiled by hand ([embedding.md](embedding.md#checking-your-build)).

## Releases

Pushing a tag that starts with `v` runs `.github/workflows/release.yml`. It runs the tests, builds `sixm-server`
and `sixm-client` in release mode on Windows and Linux, and attaches `sixm-<version>-windows-x64.zip`,
`sixm-<version>-linux-x64.tar.gz` and `SHA256SUMS.txt` to a GitHub release. Each archive holds the server and
client executables, `sixm-master`, the embeddable library with `include/sixm.h`, `server.cfg`, `resources/` and
`LICENSE`. The Windows archive also holds `sixm-launcher.exe`.

## What is not here

Nothing that runs the game, and nothing that gets into it: SixM's own in-game host has not been started, and
SixM does not use other projects' hooks. Nothing draws remote players. None of the game-facing code has been run
in the game.
See [game-integration.md](game-integration.md) and the roadmap in the [README](../README.md#roadmap).
