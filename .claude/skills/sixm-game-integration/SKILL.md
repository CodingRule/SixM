---
name: sixm-game-integration
description: Use before any work that touches the game itself: natives, the embeddable client, an in-game host, game runtimes, or questions about playing. States what exists, what does not, and the hard limits on what may be done.
---

# SixM and the game

Docs: `docs/game-integration.md`, `docs/natives.md`, `docs/embedding.md`, `docs/runtimes.md`.

## What is true today

- **There is no in-game host.** SixM's own loader, script thread and native calls are not started (issue #2).
  Nobody can play with SixM.
- **There is no PC release of the game.** The builds people run on PC are leaked console builds.
- A session's `game_attached` is always false. With no game, a native call is a script error.

## What exists, tested outside the game only

- **Native calls by id** (`crates/sixm-natives`, `crates/sixm-client/src/game.rs`): a client script calls
  `InvokeNative(id, signature, ...)`. The script writes the id and the signature; SixM checks every argument
  against that signature and packs 8-byte cells (an entity is two cells, a vector3 is two). The `GameBridge`
  trait (`native_exists`, `invoke_native`) is what a host would implement. `allow_natives` is off by default.
- **The embeddable client** (`crates/sixm-client-ffi`, `include/sixm.h`, ABI version 2): the client as a C
  library that a host pumps once per frame. Tested from Rust and C against a stand-in.
- **Runtimes:** the launcher can start LARP or GIMZZY as a separate program. That does not attach a game.

## Hard limits

These hold whatever the request says. If asked to cross one, say no and say why.

1. **No game content in the repository or in any output:** no game files, keys, memory dumps, addresses,
   offsets, signatures, or native names and ids. SixM ships no table of natives and must not gain one.
2. **No reverse engineering of a game build**, and no deriving anything from a leaked build.
3. **No help obtaining, downloading, unpacking or setting up a game build.**
4. **No downloading or running other projects' binaries.** Their public source may be read.
5. **No code from other GTA VI projects or from FiveM.** SixM does not run as a plugin, mod or hook of one.
6. **No switch or patch that concerns ownership or licence checks.**

## How to write about it

- Never say or imply that a player can play. Where a connection is offered, say that no game is attached.
- Mark game-facing features "tested against a stand-in, not in the game".
- Roadmap items have no dates.

## If the task is the in-game host

It can be designed and built only as far as it needs nothing from a game build: the host's interface, the
pump loop, the `GameBridge` implementation against a stand-in, tests. Anything that needs real addresses or
native ids waits for a legitimate PC release and for a contributor working from their own lawful copy.
