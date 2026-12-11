<p align="center">
  <img src="assets/banner.svg" alt="SixM — Lua-scripted multiplayer, built for the next generation." width="100%">
</p>

<h1 align="center">SixM: GTA VI multiplayer framework</h1>

<p align="center">
  <b>An open-source multiplayer framework for GTA VI (GTA 6): a dedicated server, a Lua resource system and a client,
  with gameplay written as scripts.</b><br>
  What FiveM is to GTA V, SixM aims to be for GTA VI. In development: nothing runs inside the game yet.
</p>

<p align="center">
  <a href="https://github.com/CodingRule/SixM/releases/latest"><img alt="Latest version" src="https://img.shields.io/github/v/release/CodingRule/SixM?include_prereleases&label=version&color=e0218a&style=for-the-badge&labelColor=070b10"></a>
  <img alt="Status: pre-alpha" src="https://img.shields.io/badge/status-pre--alpha-e0218a?style=for-the-badge&labelColor=070b10">
  <img alt="Windows and Linux" src="https://img.shields.io/badge/runs%20on-Windows%20%7C%20Linux-ff5a4d?style=for-the-badge&labelColor=070b10">
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-ff5a4d?style=for-the-badge&labelColor=070b10&logo=rust&logoColor=white">
  <img alt="Scripted in Lua 5.4" src="https://img.shields.io/badge/scripted%20in-Lua%205.4-ff5a4d?style=for-the-badge&labelColor=070b10&logo=lua&logoColor=white">
  <br>
  <a href="LICENSE"><img alt="Licence: MIT" src="https://img.shields.io/badge/licence-MIT-ff9a1f?style=for-the-badge&labelColor=070b10"></a>
  <img alt="Independent project" src="https://img.shields.io/badge/independent-own%20code-ff9a1f?style=for-the-badge&labelColor=070b10">
  <a href="https://github.com/CodingRule/SixM/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/CodingRule/SixM/ci.yml?branch=main&label=CI&style=for-the-badge&labelColor=070b10"></a>
  <a href="https://discord.gg/PnhYQFfXGn"><img alt="Join the SixM Discord" src="https://img.shields.io/badge/Discord-join-5865F2?style=for-the-badge&labelColor=070b10&logo=discord&logoColor=white"></a>
</p>

<p align="center">
  <b><a href="https://codingrule.github.io/SixM/">Website</a></b> &nbsp;·&nbsp;
  <b><a href="https://discord.gg/PnhYQFfXGn">Discord</a></b> &nbsp;·&nbsp;
  <b><a href="#quick-start">Quick start</a></b> &nbsp;·&nbsp;
  <b><a href="#your-first-resource">First resource</a></b> &nbsp;·&nbsp;
  <b><a href="docs/scripting.md">Lua API</a></b> &nbsp;·&nbsp;
  <b><a href="#architecture">Architecture</a></b> &nbsp;·&nbsp;
  <b><a href="#roadmap">Roadmap</a></b> &nbsp;·&nbsp;
  <b><a href="#help-wanted">Help wanted</a></b> &nbsp;·&nbsp;
  <b><a href="#faq">FAQ</a></b> &nbsp;·&nbsp;
  <b><a href="#legal">Legal</a></b>
</p>

> [!IMPORTANT]
> **SixM is pre-alpha (v0.4.0). You cannot play GTA VI multiplayer with it today.**
>
> - SixM does **not** launch, modify or contain GTA VI.
> - What works and is tested: the dedicated server, the Lua resource system, the **launcher** (server list, search,
>   console, connect) and a **headless client** used for testing and bots.
> - The launcher joins servers with SixM's own client. **No game is attached to it**: a connection shows the
>   server's players and script output, not a game window.
> - **Everything in SixM is SixM's own.** It is not built on other GTA VI projects' hooks, loaders or native
>   databases, and it does not run as a plugin of one. SixM's own way into the game has not been started. Read
>   [docs/game-integration.md](docs/game-integration.md) before expecting anything.
> - No game files, keys or assets are in this repository, and none ever will be.

If anyone from [gtagta.com](https://gtagta.com/) or [portwatch-sixm.xyz](https://portwatch-sixm.xyz) wants the
collab, I'm down for it.

**Come and talk:** the SixM Discord is at <https://discord.gg/PnhYQFfXGn>. The website and the community server
list are at <https://codingrule.github.io/SixM/>.

## What works today

| | Area | Notes |
|:-:|---|---|
| ✅ | Dedicated server | Handshake, player slots, tick loop (20 Hz by default), heartbeat, rate limiting |
| ✅ | State sync | Position/state snapshots with distance-based stream culling |
| ✅ | HTTP endpoints | `/info.json`, `/players.json`, `/dynamic.json` and a status page at `/`, on the game port |
| ✅ | Configuration | `server.cfg` with `ensure`, convars and endpoint settings |
| ✅ | Resource system | Server-side and client-side Lua scripts, declared in a `manifest.lua` |
| ✅ | Scripting | Lua 5.4. Threads, local and net events (both directions), commands, exports, convars, JSON |
| ✅ | Database for resources | Server scripts store data in an SQLite file through `DB`: parameterised statements, transactions, limits. The server does the file access |
| ✅ | Script watchdog | A script that runs too long without yielding is stopped and the error is logged; the server keeps running |
| ✅ | Headless client | Connects, runs client Lua, can simulate movement. For tests and bots |
| ✅ | Load testing | `sixm-client --bots 500` joins as many wandering players and prints ping and streaming figures |
| ✅ | Launcher | A desktop app: server list with search and filters, favourites, history, direct connect, and a console (`F8`) where `connect host:port` works. Joins with SixM's own client. See [docs/launcher.md](docs/launcher.md) |
| 🧪 | Game runtimes for development | The launcher can find, check and start LARP or the GIMZZY build of it as a **separate program** (`runtime`, `dev` in the console). Nothing of SixM runs inside them and they attach no game to SixM. Tested against a stand-in, **never against a real runtime**. See [docs/runtimes.md](docs/runtimes.md) |
| ✅ | Server lists | A community list published from this repository (add a file with your address), and `sixm-master`, a live list servers announce themselves to. See [docs/server-list.md](docs/server-list.md) |
| 🧪 | Natives from client Lua | `InvokeNative(id, signature, ...)`, with every argument checked against the signature the script wrote. SixM ships no table of natives. Tested against a stand-in for the game, **not in the game**. See [docs/natives.md](docs/natives.md) |
| 🧪 | Embeddable client | `sixm.dll` / `libsixm.so` with a C header, for a program hooked into the game. Tested from Rust and C, **not in the game**. See [docs/embedding.md](docs/embedding.md) |
| ✅ | Standalone executables | Native `sixm-server` and `sixm-client` binaries for Windows and Linux (about 4 MB and 2 MB on Windows). The Linux build is built in CI and has not been run on a real host yet |
| ❌ | In-game client | Not started. SixM needs its own host inside the game (loader, script thread, native calls); it does not use other projects' hooks. Nothing shows other players in the world |
| 🧪 | UDP transport | States and snapshots go in UDP datagrams beside the WebSocket, which keeps events and the handshake and takes over when UDP cannot get through. Tested through a proxy that loses, duplicates and reorders datagrams, **not on the internet yet**. See [docs/transport.md](docs/transport.md) |
| 🧪 | Entity ownership and vehicles | Server scripts make vehicles; one player at a time simulates each, and players take seats. Tested with headless clients, **not in the game**. See [docs/vehicles.md](docs/vehicles.md) |
| ❌ | State bags | Only player and vehicle state is synced |
| ❌ | Server-authoritative validation | Client-reported state is sanity-checked, not validated against game rules |
| ❌ | UI layer, permissions, hot-reload | See the [roadmap](#roadmap) |

## Quick start

SixM is written in Rust. You can download a release or build it yourself.

### Option 1: download a release

Get the archive for your system from the [releases page](https://github.com/CodingRule/SixM/releases):
`sixm-<version>-windows-x64.zip` or `sixm-<version>-linux-x64.tar.gz`. Each one holds `sixm-server`, `sixm-client`,
`sixm-master`, `server.cfg`, the `resources/` folder, the embeddable client in `embed/` and `LICENSE`. The Windows
archive also holds the launcher, `sixm-launcher.exe`. Unpack it, open a terminal in the unpacked folder and start the
server:

```powershell
.\sixm-server.exe
```

In a second terminal, connect a headless client:

```powershell
.\sixm-client.exe --name Alice
```

On Linux the commands are `./sixm-server` and `./sixm-client --name Alice`. The executables are not code-signed, so
Windows SmartScreen may warn the first time.

### Option 2: build from source

You need a [Rust toolchain](https://rustup.rs) (1.80 or newer) and a C compiler, because the Lua interpreter is
compiled from source as part of the build: the MSVC Build Tools on Windows, gcc or clang on Linux. On Linux the
client's TLS support also needs the OpenSSL development headers (`libssl-dev`) and `pkg-config`. No system Lua is
needed.

```powershell
git clone https://github.com/CodingRule/SixM
```

```powershell
cd SixM
```

Start the server:

```powershell
cargo run --release -p sixm-server
```

In a second terminal, connect a headless client:

```powershell
cargo run --release -p sixm-client -- --name Alice
```

### Try it

The server listens on port `30120` (TCP) for both HTTP and WebSocket traffic. Open <http://localhost:30120/> for the
status page, or <http://localhost:30120/players.json> to see Alice in the player list.

Headless client flags:

| Flag | Meaning |
|---|---|
| `-H`, `--host <address>` | Server address to connect to (default `127.0.0.1`) |
| `-p`, `--port <number>` | Server port (default `30120`) |
| `-n`, `--name <name>` | Player name (default `Player`) |
| `--pos <x,y,z>` | Starting position (default `0,0,0`) |
| `--wander` | Walk around at random, so there is movement to sync |
| `--secure` | Connect with TLS, for servers behind a TLS reverse proxy |
| `--bots <count>` | Load test: join as `<count>` wandering players named `<name>-1`, `<name>-2`, ... |
| `--spread <metres>` | Bots start within this distance of `--pos` (default `100`) |
| `--ramp <per second>` | How fast the bots join (default `50`) |
| `--bot-scripts` | Bots run the server's client-side Lua too (off by default) |

With `--bots` the client prints one line every five seconds, for example
`bots: 40 connected, 0 dropped | ping avg 0.3 ms, max 1 ms | each sees 39.0 player(s)`. Raise `sv_maxclients` first:
the server refuses players beyond it.

Both the server and the client read commands from their terminal. In the server console try `help`, `status`,
`players` or `say hello`; in the client try `say hello`, `hello`, `near`, `/pos 10 20 0` or `/list`. `help`, `status`,
`/pos` and `/list` are built in; the others come from the resources that ship in `resources/`: `chat`,
`welcome` and `hello`.

To use the launcher instead of the headless client, build it (see [docs/launcher.md](docs/launcher.md)), press
`F8` and type `connect 127.0.0.1:30120`.

Run the tests:

```powershell
cargo test --workspace
```

Build optimised executables:

```powershell
cargo build --release -p sixm-server -p sixm-client
```

The binaries land in `target/release/`. They run without Rust or Lua installed. The server looks for `server.cfg`
and `resources/` next to its executable when a `resources` folder is there, and in the working directory otherwise.
A binary started from the repository root as `target\release\sixm-server.exe` therefore uses the repository's
`server.cfg` and `resources/`.

## Your first resource

A resource is a folder under `resources/` with a `manifest.lua` and some scripts.

```
resources/
  greeter/
    manifest.lua
    server.lua
    client.lua
```

**`resources/greeter/manifest.lua`**

```lua
name 'greeter'
description 'Greets players'
author 'you'
version '1.0.0'

server_script 'server.lua'
client_script 'client.lua'
```

**`resources/greeter/server.lua`**

```lua
-- A client asks to be greeted; answer only that client.
RegisterNetEvent('greeter:greetMe', function()
  local id = source -- the player who sent the event
  print(('greeting player %d'):format(id))
  TriggerClientEvent('greeter:greeting', id, 'Welcome, ' .. GetPlayerName(id) .. '!')
end)

-- greet <message...>, typed in the server console or by a connected client, sends a message to every connected client.
RegisterCommand('greet', function(source, args, raw)
  TriggerClientEvent('greeter:greeting', -1, table.concat(args, ' '))
end, false)

-- Threads can sleep without blocking the server.
Citizen.CreateThread(function()
  while true do
    Citizen.Wait(10000)
    print(('%d player(s) online'):format(GetNumPlayers()))
  end
end)
```

**`resources/greeter/client.lua`**

```lua
RegisterNetEvent('greeter:greeting', function(message)
  print(message)
end)

Citizen.CreateThread(function()
  Citizen.Wait(1000)
  TriggerServerEvent('greeter:greetMe')
end)
```

Enable it in `server.cfg`:

```cfg
ensure greeter
```

Restart the server and connect a headless client (the client prefixes script output with the resource name). The client sends `greeter:greetMe`, the server replies with
`greeter:greeting`, and the client prints the greeting. That is a full net event round trip.

Next: the [Lua API reference](docs/scripting.md) and the [resource and manifest reference](docs/resources.md).

## Architecture

```mermaid
flowchart LR
  subgraph Clients
    HC["Headless client<br/>(client Lua runtime)"]
    GC["Client embedded in a game hook<br/>(sixm.dll, untested in game)"]
    WEB["Browser / tools"]
  end

  subgraph Server["sixm-server, one TCP port (30120)"]
    WS["WebSocket endpoint"]
    HTTP["HTTP endpoints<br/>/ · /info.json · /players.json · /dynamic.json"]
    CORE["Server core<br/>handshake · slots · tick loop<br/>snapshots · stream culling · rate limits"]
    RM["Resource manager<br/>server.cfg · manifests · events · exports"]
    subgraph Runtimes["Lua 5.4 runtimes (mlua), one per resource"]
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

- **One port.** HTTP and WebSocket share TCP port `30120`.
- **One thread.** A single-threaded tokio runtime drives the network, the tick loop and every Lua runtime. SQL
  statements of the database API run on a separate worker thread.
- **Two kinds of frames.** JSON text frames carry control messages and events. Binary frames carry packed entity
  state. The exact layout is in [docs/protocol.md](docs/protocol.md).
- **One Lua runtime per resource.** Scripts run in a sandboxed Lua 5.4 state (the reference interpreter, embedded
  with [mlua](https://github.com/mlua-rs/mlua)). There is no `io`, no `os.execute`, and no filesystem or native-code
  loading from scripts. A watchdog stops a script that runs too long without yielding.
- **Client scripts are real.** The headless client runs each resource's client scripts in its own Lua runtime, so
  both halves of a resource can be tested without a game.
- **Natives by id.** A client script names a game native by its id and writes the signature itself. SixM checks
  the arguments; the program inside the game makes the call. With no game attached the call is a script error.
- **Eight Rust crates.** `sixm-protocol` (wire format), `sixm-lua` (script runtime), `sixm-natives` (native call
  packing), `sixm-server`, `sixm-client`, `sixm-client-ffi` (the client as a C library), `sixm-master` (server
  list) and `sixm-launcher-core` (the launcher without its window). The launcher's window is in `launcher/`.

**Why Rust.** An in-game client has to be native code that can be loaded next to the game, which the earlier Node.js
implementation could not be. The port also made the Windows executables small (about 2 MB each instead of about 96 MB) and
lets SixM embed the reference Lua 5.4 interpreter.

More detail in [docs/architecture.md](docs/architecture.md).

## Configuration

The server reads `server.cfg`. A minimal file:

```cfg
sv_hostname "My SixM server"
sv_maxclients 32
endpoint_add_tcp "0.0.0.0:30120"

sets tags "roleplay, dev"
set mykey value

ensure hello
```

| Directive | Purpose |
|---|---|
| `sv_hostname "<name>"` | Server name |
| `sv_maxclients <n>` | Number of player slots |
| `endpoint_add_tcp "<ip>:<port>"` | Address and port to listen on (HTTP and WebSocket) |
| `ensure <resource>` | Start a resource from `resources/` |
| `set <key> <value>` | Set a convar, readable from Lua with `GetConvar` |
| `sets <key> <value>` | Set a convar that is also published as server info |
| `sql_connection "<file>"` | SQLite database file that resources store data in through `DB` |

Full reference: [docs/configuration.md](docs/configuration.md).

## HTTP endpoints

Served on the same port as the game traffic.

| Path | Returns |
|---|---|
| `/` | Human-readable status page |
| `/info.json` | Server information |
| `/players.json` | Connected players |
| `/dynamic.json` | Values that change while the server runs |

## Coming from FiveM?

SixM borrows the developer experience, not the code. Function names for events and threads are deliberately the
same, so the mental model carries over. The game-facing parts do not exist yet.

| In FiveM | In SixM | Notes |
|---|---|---|
| `fxmanifest.lua` | `manifest.lua` | `name`, `description`, `author`, `version`, `server_script(s)`, `client_script(s)`, `shared_script(s)` |
| `server.cfg`, `ensure` | `server.cfg`, `ensure` | Same idea. See [docs/configuration.md](docs/configuration.md) for what is supported |
| The FiveM client and its server list | The SixM launcher | Server list, search, favourites, `F8` console, `connect`. No game behind it yet |
| `Citizen.CreateThread`, `Citizen.Wait`, `SetTimeout` | Same names | `CreateThread` and `Wait` aliases included |
| `AddEventHandler`, `RegisterNetEvent`, `TriggerEvent` | Same names | |
| `TriggerClientEvent`, `TriggerServerEvent`, `source` | Same names | Target `-1` means everyone |
| `RegisterCommand`, `exports`, convars | Same names | |
| `GetPlayers`, `GetPlayerName`, `DropPlayer`, ... | Same names | A small subset. See [docs/scripting.md](docs/scripting.md) |
| Game natives (peds, vehicles, world) | `InvokeNative(id, signature, ...)` on the client | Only in a client embedded in the game, which does not exist yet. SixM ships no native names or ids. See [docs/natives.md](docs/natives.md) |
| NUI (HTML UI) | **Not available** | |
| OneSync | **No equivalent** | Only basic distance-based stream culling of player state |
| State bags | **Not available** | On the roadmap |
| ACL / `add_ace` | **Not available** | On the roadmap |
| Lua 5.4, JavaScript, C# runtimes | **Lua 5.4 only** | Lua 5.4, as in FiveM. There is no JavaScript or C# runtime |
| UDP (ENet) transport | **WebSocket, plus UDP datagrams** | Positions and snapshots over UDP, the rest over the WebSocket. Not ENet |

Existing FiveM resources will not run unmodified: SixM has no table of native names, and there is no NUI or
framework layer to call into.

## Roadmap

- [x] Dedicated server, resource system, net events, headless client
- [x] Server and client core ported to Rust ([#5](https://github.com/CodingRule/SixM/issues/5))
- [x] Watchdog for runaway scripts ([#8](https://github.com/CodingRule/SixM/issues/8))
- [x] Linux release builds ([#11](https://github.com/CodingRule/SixM/issues/11))
- [x] Database API for resources, SQLite ([#14](https://github.com/CodingRule/SixM/issues/14))
- [x] Native calls from client Lua, by id. See [docs/natives.md](docs/natives.md)
- [x] Typed out-parameters for natives ([#17](https://github.com/CodingRule/SixM/issues/17)). Untyped pointers stay refused
- [x] Launcher: server list, search, console, connect. See [docs/launcher.md](docs/launcher.md)
- [x] Server lists: a community list on GitHub Pages and a live master. See [docs/server-list.md](docs/server-list.md)
- [x] C interface for embedding the client ([#4](https://github.com/CodingRule/SixM/issues/4)). See [docs/embedding.md](docs/embedding.md)
- [x] 64-bit model keys in the protocol (version 2)
- [x] Load-test bots in the headless client
- [x] Delta-compressed snapshots, protocol version 3 ([#18](https://github.com/CodingRule/SixM/issues/18)). See [docs/protocol.md](docs/protocol.md)
- [ ] SixM's own in-game host: loader, script thread, native calls. See [docs/game-integration.md](docs/game-integration.md)
- [ ] Showing remote players in the world
- [ ] Velocity and state flags read from the game
- [ ] Launcher builds for Linux, an installer, automatic updates
- [x] UDP beside the WebSocket for states and snapshots, protocol version 6. See [docs/transport.md](docs/transport.md)
- [x] Vehicles made by server scripts and streamed to clients, protocol version 4. See [docs/scripting.md](docs/scripting.md#vehicles)
- [x] Entity ownership (one player simulates each vehicle) and seats, protocol version 5. See [docs/vehicles.md](docs/vehicles.md)
- [x] Vehicles and seats in the C interface for embedding. See [docs/embedding.md](docs/embedding.md#vehicles)
- [ ] Server-authoritative validation
- [ ] State bags
- [ ] Additional script runtimes (JavaScript, C#)? Undecided
- [ ] Resource hot-reload
- [ ] ACL / permissions
- [ ] Web admin panel

No dates. Items land when they work. The roadmap is discussed in
[#12](https://github.com/CodingRule/SixM/issues/12).

## Help wanted

SixM needs two kinds of people.

**Anyone who writes code.** Networking, scripting and hosting work needs no game at all. Start with the issues
labelled [`good first issue`](https://github.com/CodingRule/SixM/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22)
or [`help wanted`](https://github.com/CodingRule/SixM/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22).

**Anyone who runs a server.** Add it to the [community server list](servers/README.md) so it shows up in every
launcher, and say what the launcher or the server is missing.

Read [docs/game-integration.md](docs/game-integration.md) before proposing anything that touches the game. Never
post game files, keys or instructions for obtaining them.

## FAQ

### Can I play GTA 6 multiplayer with SixM today?

No. SixM has a working server and a launcher that lists servers and joins them, but nothing of SixM runs inside
the game. Joining a server from the launcher makes you a player on it and shows you its script output; there is no
game window. Nobody can play GTA VI multiplayer through SixM.

### Is SixM "FiveM for GTA 6"?

That is the goal: custom multiplayer servers for GTA VI with gameplay written in Lua, the way FiveM does it for
GTA V. SixM is a separate project with its own code. It is not made by, or affiliated with, Cfx.re or Rockstar Games.

### When will GTA 6 multiplayer mods work?

There is no date. It depends on GTA VI running on a PC, which is not SixM's work. There is no PC release, and the
community layer that ran the Xbox Series version has been taken down after a DMCA notice. See
[docs/game-integration.md](docs/game-integration.md).

### Is there a GTA 6 roleplay (RP) server I can join?

Not on SixM. You can host a SixM server now and write the Lua resources for one, but players can only connect with
the headless client.

### Do I need to own GTA VI?

Not to run the server, write resources or contribute to the networking and scripting code. Any future in-game client
will require your own copy of the game. SixM will never ship game files.

### Will my FiveM resources work?

Not unmodified. The event, thread and command functions have the same names, so plain Lua logic ports easily.
Native calls do not port: SixM calls natives by id with a signature the script writes, and ships no names. There
is no NUI.

### How do I host a SixM server?

Download the [latest release](https://github.com/CodingRule/SixM/releases) for Windows or Linux, unpack it, run
`sixm-server` (`sixm-server.exe` on Windows), and read [docs/hosting.md](docs/hosting.md). The server is one
small executable (about 4 MB on Windows); there is no runtime to install.

## Project layout

```
SixM/
  Cargo.toml            Cargo workspace: version, shared dependencies, release profile
  crates/
    sixm-protocol/      wire protocol and command splitting, shared by server and client
    sixm-lua/           sandboxed Lua 5.4 runtime: threads, events, commands, exports, watchdog
    sixm-natives/       game native calls: value types, argument packing, the name hash
    sixm-server/        dedicated server (library and the sixm-server binary)
    sixm-client/        headless client (library and the sixm-client binary), natives for client Lua
    sixm-client-ffi/    the client as a C library (sixm.dll / libsixm.so)
    sixm-master/        server list: the live master and the code that reads any list
    sixm-launcher-core/ the launcher without its window: browser, console, session
  include/sixm.h        C header of that library
  launcher/             the launcher app: ui/ (the window) and src-tauri/ (Tauri shell)
  servers/              the community server list: one file per server
  site/                 the page that publishes that list
  resources/            resources, one folder each; [brackets] are category folders
  docs/                 documentation
  assets/               logo and banner
  server.cfg            server configuration
```

Tests sit next to the code (`crates/*/src` and `crates/*/tests`) and run with `cargo test --workspace`.

## Documentation

- [Lua scripting API](docs/scripting.md)
- [Resources and manifests](docs/resources.md)
- [Configuration (`server.cfg`)](docs/configuration.md)
- [Hosting a server](docs/hosting.md)
- [GTA VI integration: status and how to help](docs/game-integration.md)
- [The launcher](docs/launcher.md)
- [Game runtimes for development](docs/runtimes.md)
- [Server lists](docs/server-list.md)
- [Game natives](docs/natives.md)
- [Embedding the client (C interface)](docs/embedding.md)
- [Wire protocol](docs/protocol.md)
- [Architecture](docs/architecture.md)
- Release notes: [v0.4.0](docs/releases/v0.4.0.md), [v0.3.0](docs/releases/v0.3.0.md), [v0.2.0](docs/releases/v0.2.0.md)

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first, and the
[Code of Conduct](CODE_OF_CONDUCT.md). Report security issues privately as described in [SECURITY.md](SECURITY.md).

## Legal

SixM is an independent, community project. It is **not affiliated with, endorsed by, or connected to Rockstar Games,
Take-Two Interactive, or Cfx.re / FiveM**.

- All code in this repository is original. It is inspired by the developer experience of FiveM and is not derived
  from Cfx.re or FiveM source code.
- SixM is not built on other GTA VI projects. It contains no script hook, loader, native database or model list
  from one. (Version 0.3 carried a third-party native table and a plugin for a third-party hook; both were removed
  in 0.4.)
- Grand Theft Auto, GTA, Rockstar Games, Take-Two, FiveM and all related names and marks are trademarks of their
  respective owners. They are used here only to describe what this project is and is not.
- This repository contains no game code, game files, keys or assets, and contributions that include any will be
  rejected.
- SixM does not launch or modify any game.
- SixM must not be used to reach Rockstar's or Xbox's online services.

## License

[MIT](LICENSE) © 2026 SixM contributors
