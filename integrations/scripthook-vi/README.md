# SixM plugin for ScriptHook VI

`sixm_plugin.c` is a [ScriptHook VI](https://github.com/modpapi/scripthook-vi) plugin that runs the SixM client
inside the game. It is the first in-game client SixM has, and it is a starting point, not a finished one.

> [!WARNING]
> **Nobody has run this in a game yet.** It compiles without warnings against ScriptHook VI's SDK (ABI 1.10) and
> runs end to end in ScriptHook VI's offline simulator against a real SixM server (see
> [Tested in the simulator](#tested-in-the-simulator)). The simulator has no game in it. If you can run the game
> and try the plugin there, please report what happens in [#2](https://github.com/CodingRule/SixM/issues/2).

## What it does

Once per frame, on the game's script thread:

1. It reads the local player's position, heading and model with natives (`PLAYER_PED_ID`, `GET_ENTITY_COORDS`,
   `GET_ENTITY_HEADING`, `GET_ENTITY_MODEL`) and gives them to the SixM client, which sends them to the server.
2. It pumps the client. That runs the server's client-side Lua, so a resource that calls
   `Natives.SET_CLOCK_TIME(12, 0, 0, false)` reaches the game through ScriptHook VI's invoker.
3. It writes players joining and leaving, script output and script errors to ScriptHook VI's log.

## Tested in the simulator

ScriptHook VI ships `shvi_sim`, which loads a plugin with no game and answers every native with zeros. On
2026-12-09 the plugin was run in it, built from ScriptHook VI's sources with MSVC, against a release build of
`sixm-server` on the same machine:

| Check | Simulator used | Result |
|---|---|---|
| The plugin loads, registers its script and reads its configuration | Unmodified | ✅ |
| It joins the server and appears in `/players.json` | Test variant | ✅ |
| A server-sent client script calls natives through the plugin and gets typed results back | Test variant | ✅ |
| The server sees the player's position and heading change as the stand-in player moves | Test variant | ✅ |
| A `NETWORK` native and a raw native id are refused before reaching the host | Test variant | ✅ |
| A native the build does not have is a script error, and the plugin keeps running | Test variant | ✅ |
| When the online guard latches, the scripts stop and no more natives are called | Test variant | ✅ |
| Unloading the plugin leaves the server | Test variant | ✅ |

The test variant is the same simulator with two local changes that are not in SixM or in ScriptHook VI: frames
take real time (the unmodified one runs them back to back, faster than a connection can open), and seven natives
return stand-in values (a player reference, a position that moves, a heading, a model key, a clock).

What this does not show: that ScriptHook VI's real core loads the plugin, that the real natives answer the way the
NativeDB says, or anything about performance in the game.

## What it does not do

- **It does not show other players.** Their states arrive (`sixm_client_players`), and nothing creates a character
  for them. That needs ScriptHook VI's async ped spawning, which its own documentation calls experimental.
- It sends no velocity and no flags (in vehicle, aiming, ...).
- It has no user interface: no chat box, no server list.
- Raw native ids (`InvokeNativeRaw`) are refused, because ScriptHook VI binds natives by name.

## Build

You need a ScriptHook VI checkout for its SDK headers. They are not part of SixM.

```sh
cargo build --release -p sixm-client-ffi
cmake -S integrations/scripthook-vi -B build/shvi -DSHVI_SDK=<scripthook-vi>/sdk
cmake --build build/shvi --config Release
```

This makes `sixm_shvi.asi`. Install it the way ScriptHook VI's documentation describes for plugins
(`<game>\shvi\plugins\`), and put `sixm.dll` (from `target/release/`) next to the game executable so Windows can
find it.

## Configure

Create `<game>\shvi\sixm.cfg`:

```
host 127.0.0.1
port 30120
name Player
```

Without the file, or without a `host` line, the plugin does nothing.

## Rules

- ScriptHook VI runs plugins in story mode only, and stops them for the session when its guard sees an online
  session. This plugin does not change that and adds no code to get around anything.
- SixM refuses every `NETWORK` native on its own. A SixM server is a separate program that speaks SixM's own
  protocol; nothing here talks to the game's online services. Keep a modified game offline.
- The [rules for anything involving the game](../../docs/game-integration.md#rules-for-anything-involving-the-game)
  apply here too.

## Licence

`sixm_plugin.c`, `CMakeLists.txt` and this file are MIT, like the rest of SixM. The plugin includes ScriptHook VI's
SDK headers, which are GPL-3.0-or-later, so **a binary built from it is covered by the GPL**: if you distribute
`sixm_shvi.asi`, do it under GPL-3.0-or-later and offer its source. SixM does not ship a built plugin.
