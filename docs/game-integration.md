# GTA VI integration: where it stands and how to help

SixM's server, Lua resources, launcher and headless client work today. SixM also has the pieces an in-game client
is made of: native calls from client Lua, and a C interface for carrying the client inside a program hooked into
the game. What it does not have is that program. Nothing of SixM has run inside the game.

Status as of 2026-12-10.

## The short version

| Piece | State |
|---|---|
| Server, resources, protocol, headless client | ✅ Works |
| Launcher: server list, search, console, connect ([launcher.md](launcher.md)) | ✅ Works. Joins servers with SixM's own client; no game behind it |
| Native calls from client Lua ([natives.md](natives.md)) | ✅ Works against a stand-in for the game (tests). Not run in the game |
| C interface for embedding the client ([embedding.md](embedding.md)) | ✅ Works, tested from Rust and from C. Not run in the game |
| In-game host, the parts that need no game: frame loop, local player handed over, a character per player in range ([`crates/sixm-host`](../crates/sixm-host/src/lib.rs)) | ✅ Works against a stand-in for the game (tests). Not run in the game |
| SixM's own loader, script-thread hook and native invoker | ❌ Not started |
| Showing other players in the world | ⚠️ The host keeps the characters; creating and moving one in the game is not written |
| GTA VI on PC | ❌ No PC release |

## Everything is SixM's own

SixM is not built on other GTA VI projects. It does not use another project's script hook, loader, native
database or model list, and it will not be made to run as a plugin of one.

That is a choice with a cost, stated plainly:

- **0.3 carried a native table and a plugin for a third-party script hook. Both were removed in 0.4.** Scripts now
  call natives by id with a signature they write themselves, and SixM ships no ids.
- **The hard part is still ahead.** Getting SixM's client into the game needs a loader, a way onto the game's
  script thread and a way to call natives, per game build. SixM has to do that work itself, from a copy of the game
  someone owns. None of it exists yet.

## What an in-game client needs, in order

1. **A game that runs on a PC.** Not SixM's work, and there is no PC release.
2. **SixM's own host inside that process.** A loader that gets SixM's code into the game, finds the thread scripts
   run on, and calls natives. `crates/sixm-host` is the part that needs no game: it runs the client frame by frame
   and calls a `Game` trait for everything else. The loader, the hook and the `Game` for the real game are not
   started. Tracked in [#2](https://github.com/CodingRule/SixM/issues/2).
3. **SixM's client in that host.** Done as a library: `sixm.dll` with a C header. The host calls one function per
   frame. See [embedding.md](embedding.md).
4. **Reading the local player** ([#3](https://github.com/CodingRule/SixM/issues/3)). Position, heading, velocity,
   model and a few flags, every frame. The interface to hand them over exists (`sixm_client_set_state`); reading
   them from the game is the host's job.
5. **Showing remote players.** Creating, moving and removing a character for each player the server streams.
   `crates/sixm-host` decides when (in range, out of range, new model, gone) and where; the game calls that do it
   are not written.
6. **Game functions for scripts.** Done on SixM's side: `InvokeNative(id, signature, ...)` in client Lua. See
   [natives.md](natives.md).

## What SixM will not do

- **It does not reach the game's own online services.** A SixM server is its own program speaking
  [SixM's protocol](protocol.md). Connecting to one is not connecting to Rockstar's or Xbox's services, and a
  modified game must stay away from those. SixM has no table of natives, so it cannot tell which ids go online:
  a host must refuse them.
- **It does not ship game data or a way to obtain the game.**
- **It does not build on other projects' reverse engineering.**

## How to help without the game

Most open work needs no game files at all:

- the [issues labelled `help wanted`](https://github.com/CodingRule/SixM/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22)
  and [`good first issue`](https://github.com/CodingRule/SixM/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22)
- networking: UDP transport ([#6](https://github.com/CodingRule/SixM/issues/6)), delta-compressed snapshots. `sixm-client --bots` gives you
  numbers to compare
- the launcher: it is new and has been run on one Windows machine
- hosting: a live master list (`sixm-master`) exists and nobody has run one in public; bans and identifiers
  ([#9](https://github.com/CodingRule/SixM/issues/9))
- scripting: more of the API, and limits the watchdog does not cover yet (memory, long built-in calls)
- writing resources and reporting what the API is missing

The roadmap as a whole is discussed in [#12](https://github.com/CodingRule/SixM/issues/12).

### Rules for anything involving the game

These are not negotiable, and issues or pull requests that break them are removed.

- **Never post game files.** No archives, executables, shaders, textures, audio, saves, memory dumps, or logs that
  quote them. Describe what you found; do not attach it.
- **No keys, no decryption, no dumping guides, no links to taken-down software.** SixM does not explain how to get
  the game's files onto a PC or how to run them, and neither may issues, comments or pull requests.
- **Own what you use.** Work only from a copy you bought.
- **Nothing online.** Do not connect a modified game to Rockstar's or Xbox's services.

## Why not just wait?

Because the server side does not have to. The protocol, the scripting API, the launcher and the tooling can all be
designed, tested and hardened now with the headless client, so that when the game side is available the host is the
only missing piece.
