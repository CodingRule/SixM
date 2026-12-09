# GTA VI integration: where it stands and how to help

SixM's server, Lua resources and headless client work today. Since 0.3 SixM also has the pieces an in-game client is
made of: a table of game natives, native calls from client Lua, a C interface for embedding the client in a program
hooked into the game, and a first plugin that uses it. What it does not have is a report of any of that running in
the game.

Status as of 2026-12-09.

## The short version

| Piece | State |
|---|---|
| SixM server, resources, protocol, headless client | ✅ Works |
| Native table and model keys ([natives.md](natives.md)) | ✅ In SixM. 2,204 named natives for build 1.0.2.1, 2,012 of them callable from scripts |
| Native calls from client Lua | ✅ Works against a stand-in for the game (tests). Not run in the game |
| C interface for embedding the client ([embedding.md](embedding.md)) | ✅ Works, tested from Rust and from C. Not run in the game |
| [ScriptHook VI plugin](../integrations/scripthook-vi/README.md) | ⚠️ Runs end to end in ScriptHook VI's offline simulator against a real server. **Never run in the game** |
| Showing other players in the world | ❌ Not started |
| GTA VI on PC | ❌ No PC release. See [the runtime problem](#the-runtime-problem) |

## What changed around SixM

When SixM 0.2 came out, nothing could call the game's natives and the runtime SixM planned to hook had nothing
playable. Two things happened since.

**Single-player script hooks appeared.** Three open projects call the game's natives today, on the Xbox Series
executable (version 1.0.2.1) running on Windows under a community compatibility layer:

| Project | What it is | Licence | What SixM uses from it |
|---|---|---|---|
| [ScriptHook VI](https://github.com/modpapi/scripthook-vi) | Script hook with a C plugin ABI, a NativeDB and a trainer. Story mode only | GPL-3.0-or-later (code), CC BY 4.0 (NativeDB) | The NativeDB, adapted, as SixM's native table and model catalog. Its plugin ABI is what SixM's first plugin targets. None of its code |
| [gta6master](https://github.com/oakboat/gta6master) | Single-player trainer with a Lua 5.4 API | MIT | The idea behind `InvokeNativeRaw` (the script spells out the signature), and two vehicle keys ScriptHook VI's table lacks. Its vehicle table agrees with ScriptHook VI's on the other 327 |
| [gta6-modding-sdk](https://github.com/liam-mcelhaney122/gta6-modding-sdk) | Modding SDK with C, C++, Python and Luau bindings | **None: all rights reserved** | Nothing. Without a licence nobody may copy from it. It could host SixM through the [C interface](embedding.md) |

All three say they are for single-player, offline use, and SixM follows them: see
[what SixM will not do](#what-sixm-will-not-do).

A fourth project, **Sawgrass** (a Rust roleplay server with Luau resources), was listed by trackers, and its
repository now returns "not found". SixM took nothing from it. The load test in `sixm-client --bots` exists because
its published bot figures were a good idea, not because of its code.

**The compatibility layer was taken down.** GitHub blocks VIctory (the layer the three projects above run under)
after a DMCA notice from Take-Two. The block is dated 2026-12-01.

## The runtime problem

SixM does not run the game and never will: something else has to. Today that something is a compatibility layer for
the Xbox Series executable, and the known one is blocked on GitHub. SixM does not link to copies of it, does not
explain how to get one, and will not.

So the honest position is:

- Everything in SixM that needs no game works and is tested.
- The game-facing pieces are written against published interfaces (ScriptHook VI's SDK, the NativeDB) and tested
  against stand-ins.
- Whether they work in the game is unknown until someone who can legally run it reports back.

A PC release of GTA VI would change the runtime and every address, and none of SixM's design: natives are bound by
name by whatever hook exists then.

## What an in-game client needs, in order

1. **A game that runs.** Not SixM's work. See above.
2. **A hook that can call natives on the game's script thread.** ScriptHook VI, gta6master and gta6-modding-sdk each
   provide one.
3. **SixM's client inside that process** ([#2](https://github.com/CodingRule/SixM/issues/2),
   [#4](https://github.com/CodingRule/SixM/issues/4)). Done as a library: `sixm.dll` with a C header. The host calls
   one function per frame. See [embedding.md](embedding.md).
4. **Reading the local player** ([#3](https://github.com/CodingRule/SixM/issues/3)). The ScriptHook VI plugin reads
   position, heading and model through natives. Velocity and flags are not read yet. Untested in the game.
5. **Showing remote players.** Not started. It means creating, moving and removing a character for each player the
   server streams. ScriptHook VI can spawn peds through the game's async natives and calls that experimental.
6. **Game functions for scripts.** Done on SixM's side: `Natives.NAME(...)` in client Lua, checked against the
   native table. See [natives.md](natives.md).

## What SixM will not do

- **It never calls `NETWORK` natives.** They drive the game's own online services. SixM refuses them by name and by
  raw id, whatever a script or a server asks. The check is in SixM, not in the host.
- **It does not work around any guard.** ScriptHook VI stops its plugins when it detects an online session. SixM's
  plugin runs under that rule and adds nothing to change it.
- **It does not ship game data or a way to obtain the game.** The native table holds names, types and ids that
  ScriptHook VI's contributors published under CC BY 4.0, and no addresses. See
  [the notice](../crates/sixm-natives/data/NOTICE.md).

A SixM server is its own program speaking [SixM's protocol](protocol.md). Connecting to one is not connecting to
Rockstar's or Xbox's services, and a modified game must stay away from those.

## How to help without the game

Most open work needs no game files at all:

- the [issues labelled `help wanted`](https://github.com/CodingRule/SixM/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22)
  and [`good first issue`](https://github.com/CodingRule/SixM/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22)
- networking: UDP transport ([#6](https://github.com/CodingRule/SixM/issues/6)), interpolation
  ([#7](https://github.com/CodingRule/SixM/issues/7)), delta-compressed snapshots. `sixm-client --bots` gives you
  numbers to compare
- natives: pointer parameters cannot be passed from scripts yet, which leaves 155 of the table's natives uncallable
- a host for another hook: the [C interface](embedding.md) is small, and `crates/sixm-client-ffi/tests/smoke.c`
  shows the whole life of a client
- scripting: more of the API, and limits the watchdog does not cover yet (memory, long built-in calls)
- hosting: bans and identifiers ([#9](https://github.com/CodingRule/SixM/issues/9)), trying the Linux build on a
  real host
- writing resources and reporting what the API is missing

The roadmap as a whole is discussed in [#12](https://github.com/CodingRule/SixM/issues/12).

## How to help if you can run the game

You are the people this project cannot move forward without.

- **Try the plugin and report.** Build the [ScriptHook VI plugin](../integrations/scripthook-vi/README.md), point it
  at a SixM server on your own machine, and say in [#2](https://github.com/CodingRule/SixM/issues/2) what happened:
  whether it loaded, whether the server saw you move, what the log said.
- **Take a research issue.** The issues labelled
  [`needs-game-copy`](https://github.com/CodingRule/SixM/issues?q=is%3Aissue+is%3Aopen+label%3Aneeds-game-copy)
  describe what has to be found in the running game.
- **Check native names.** `GetNativeInfo(name).confidence` says how sure the NativeDB is of a name. Corrections
  belong upstream, in ScriptHook VI's NativeDB; SixM regenerates its table from there.

### Rules for anything involving the game

These are not negotiable, and issues or pull requests that break them are removed.

- **Never post game files.** No archives, executables, shaders, textures, audio, saves, memory dumps, or logs that
  quote them. Describe what you found; do not attach it.
- **No keys, no decryption, no dumping guides, no links to taken-down software.** SixM does not explain how to get
  the game's files onto a PC or how to run them, and neither may issues, comments or pull requests.
- **Own what you use.** Work only from a copy you bought.
- **Nothing online.** Do not connect a modified game to Rockstar's or Xbox's services.

## Why not just wait?

Because the server side does not have to. The protocol, the scripting API and the tooling can all be designed, tested
and hardened now with the headless client, so that when the game side is available the client is the only missing
piece.
