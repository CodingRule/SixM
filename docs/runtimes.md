# Game runtimes (experimental)

A **runtime** is somebody else's program that runs the game. The launcher can find one on your machine, check
it, start it as a separate process and show what it prints. This is for development: it puts the game on the
same screen as the launcher's console while you work on a server and its scripts.

SixM works the same with no runtime at all, and none is chosen by default.

> [!IMPORTANT]
> - **Nothing of SixM runs inside a runtime.** The launcher starts it as a separate program. SixM is not loaded
>   into it, is not a plugin or a mod of it, and contains none of its code.
> - **A runtime does not attach the game to SixM.** A connection made in development mode is still the
>   launcher's own client: the server's client scripts run in the launcher and cannot call natives.
> - **SixM does not supply, check, copy or change the game.** You point the launcher at your own copy; it only
>   passes that folder on. SixM never sets a switch that concerns what you own.
> - **Not run against a real runtime.** Everything here was written from the two projects' public source and
>   documentation and is tested against a stand-in program. See [What is tested](#what-is-tested).

## What is known

| Runtime | `runtime use` | What it is |
|---|---|---|
| LARP | `larp` | [larpcity/larp](https://github.com/larpcity/larp), "LarpCity": a compatibility layer that runs an Xbox Series title on Windows from files the player supplies. GPL-3.0-or-later |
| GIMZZY larp | `gimzzy` | A modified build of `larp` by GIMZZY, with the same program name and command line. GPL-3.0-or-later |

Both are forks in one family, so one module covers them
([`runtime/larp.rs`](../crates/sixm-launcher-core/src/runtime/larp.rs)).

## Setup

1. Get the runtime from its own project and set it up as its own instructions say. SixM does not download it.
The launcher's **Runtime** page does all of the following with fields and a Start button. The console
commands below do the same.

2. In the launcher, press `F8` and choose it:

   ```
   runtime use larp
   ```

3. Say where it is, unless it is in one of the usual places (`Larp` or `larp` under your Downloads, Desktop,
   Games or home folder, or `C:\`). The folder is the one holding `bin\larp.exe`, or `larp.exe` itself:

   ```
   runtime path C:\Games\Larp
   ```

4. Say where your own copy of the game is: the folder holding `game_scarlett_master.exe`. If you ran LARP's own
   "select game folder" step, the launcher reads the folder it saved (`game-dir.txt`) and this can be skipped.

   ```
   runtime game D:\my-game
   ```

5. Check, then start:

   ```
   runtime
   runtime start
   ```

`runtime` prints what was found, the release the package says it is, and everything that is wrong. Problems
marked **cannot start** have to be fixed first; **warnings** do not stop a start.

## Commands

| Command | What it does |
|---|---|
| `runtime` | What is chosen, whether it was found, what is wrong |
| `runtime use larp\|gimzzy\|none` | Choose a runtime, or none |
| `runtime path <folder>\|auto` | Where it is installed. `auto`: look in the usual places |
| `runtime game <folder>\|auto` | Your own copy of the game. `auto`: what the runtime's own setup saved |
| `runtime profile series-x\|series-s\|auto` | The console model the runtime shows the game. `auto`: the runtime's own choice |
| `runtime mods on\|off` | Whether LARP may load the mods in its own folders (`off` sets `LARP_NO_MODS=1`) |
| `runtime start` | Start it. What it prints is shown in the console and kept in a log file |
| `runtime stop` | Stop it, and the game with it |
| `dev [address]` | Development mode: start the runtime and join a server (default `127.0.0.1:30120`) |
| `runtime help` | This list |

`runtime`, `rt` and `dev` are the launcher's words now, so a server resource's command with one of those names
cannot be typed in the launcher's console.

### What starting does

For LARP and GIMZZY the launcher runs, in the package's folder:

```
bin\larp.exe run <game folder>\game_scarlett_master.exe [--console series-x|series-s] --execute
```

with these variables added to its environment, and nothing else:

| Variable | Value |
|---|---|
| `LARP_GAME_DIR` | The game folder |
| `LARP_CACHE_DIR`, `LARP_DATA_DIR` | `cache` and `data` in the package's folder, made if missing |
| `LARP_DLSS_PATH`, `LARP_FSR_PATH`, `LARP_SHADER_REPLACE` | `bin\dlss`, `bin\fsr`, `bin\shader-replace`, each only if that folder exists |
| `LARP_NO_MODS=1` | Only for LARP, after `runtime mods off` |

It does not set the input, display or graphics switches that LARP's own `series-x.cmd` scripts set; LARP's
defaults and its in-game settings menu apply. Use LARP's scripts when you want those presets.

### Logs

Each start writes `logs\runtime-<name>-<time>.log` beside the launcher's settings file
(`%APPDATA%\dev.sixm.launcher\logs` on Windows), beginning with the command line and the variables that were
set. The ten newest are kept per runtime. The console shows at most 40 lines a second; the log file has all of
them. The runtime's own logs stay where it writes them.

### Stopping

A runtime the launcher started ends with `runtime stop`, with `quit`, and when the launcher closes, because
the launcher holds the pipes it prints to.

## Development mode

`dev [address]` does two things: it starts the chosen runtime if it is ready, and it joins the server with the
launcher's own client. If the runtime cannot start, it says why and joins anyway.

What that gives you today: the game on screen, and beside it a client that takes part in the server's
lifecycle (joining, events, commands, client scripts, leaving) with its output in the console. What it does
not give you: scripts acting on the game. That needs SixM's own host inside the game, which is not started
([game-integration.md](game-integration.md)).

## The two runtimes compared

Read from the sources on 9 December 2026. "Says" marks a project's own statement that was not checked.

| | LARP (LarpCity) | GIMZZY larp |
|---|---|---|
| Where the source is | A public Git repository with full history | No repository of the author's. The source travels as an archive beside the binaries; what was read is a third party's mirror |
| What was read | `main`, 1.3 line | [A mirror](https://github.com/atox07/GimmzyLARP-3.0-out-preload) named "3.0" whose readme says "V4", three commits |
| Is it what it claims | Yes: releases, tags and history agree | Not verifiable for 4.0.0. The mirror cannot be tied to a release, and no Git history of the author exists |
| Licence | GPL-3.0-or-later | GPL-3.0-or-later. A packaged build was reported to carry a `dxgi.dll` of unknown licence |
| Activity | Many contributors, commits daily, CI, issue templates, review rules | One author's builds, passed on through community servers |
| Releases | Tagged, with `SHA256SUMS.txt`; channels for NVIDIA, AMD, Intel Arc and Linux | Version folders (1.x to 4.0.0 within four days) |
| Says which release it is | `BUILD.txt` in the package; a line in its log | Not established |
| Architecture | Rust workspace: loader, PE reader, high-level emulation of the console's system calls, D3D12 translation, shader translation | The same tree with changes (input, frame generation, display modes, a `preload` command) |
| Command line | `larp run <exe> [--console ...] --execute`, documented, plus diagnostic commands | The same `run`; fewer diagnostic commands |
| Documentation | Setup, troubleshooting, every command and environment switch | A short readme |
| Hardware | Says NVIDIA, AMD, Intel Arc; Linux through Proton | Says it was developed on one NVIDIA card; AMD and Intel untested |
| Stability | Says which crashes are known and how to report them with logs | Says "experimental", "many changes are not yet tested in game" |
| Loading native mods | Yes: every `.dll` and `.asi` in its `mods` folders, switched off with `LARP_NO_MODS=1` | No general mod loader in the source that was read |
| Scripting or networking interface | None | None |
| Access to game functions for SixM | None | None |

Performance was not measured for either, and no figure is repeated here: the published ones come from third
parties and could not be checked.

Neither project offers anything SixM's scripts could call. LARP's mod loader loads other people's native code
into the game's process; SixM does not use it, and `runtime mods off` asks LARP not to load any.

### Recommendation

**Use LARP as the development runtime.** It has a public source history, documented commands and switches,
releases with checksums, the widest stated hardware support, and a way to switch mods off for a clean run.
GIMZZY is supported because it starts the same way, but its 4.0.0 source could not be verified, so the launcher
treats it as the less certain choice and says when a folder does not look like what was chosen.

## What is tested

| | State |
|---|---|
| Finding a package by folder, by `bin` folder and by program | ✅ Tested |
| Reading the release from `BUILD.txt`, the game folder from `game-dir.txt` | ✅ Tested, against files written by the tests. LARP's real `BUILD.txt` was not seen |
| Telling LARP and GIMZZY apart (`COPYRIGHT-GIMZZY.txt`) | ✅ Tested the same way |
| Building the command line and environment | ✅ Tested against the spelling in LARP's source |
| Starting, showing output, log files, stopping, ending codes | ✅ Tested end to end with a stand-in program ([`tests/support/stand_in_runtime.rs`](../crates/sixm-launcher-core/tests/support/stand_in_runtime.rs)) |
| Development mode | ✅ Tested for what the launcher does. 🧪 Not tried next to a running game |
| Starting a real LARP or GIMZZY package | ❌ Never done |
| Any release older or newer than the ones read | ❌ Unknown; the launcher warns |
| The Runtime page in the launcher's window | ✅ Tried in the real launcher on Windows 11 against the stand-in: choose, save and check, start, and the state returning to ready when it ends |
| Linux | ❌ The launcher itself is not built for Linux yet |

Checking a package only reads files. The runtime's program is run only by `runtime start` and `dev`.

## Adding another runtime

A runtime is one implementation of
[`GameRuntime`](../crates/sixm-launcher-core/src/runtime/mod.rs): its name, how to find it and what is wrong
with it (`inspect`), and how to start it (`plan`, which returns the program, arguments, environment and
folder as plain data). Add it to the `KNOWN` list and it appears in `runtime use`. Nothing else in the launcher
knows which runtime is in use.

An official PC release of the game would be added the same way: finding its install folder and starting its
executable. That is also where SixM's own in-game host would connect, by turning "a game is attached" on for
the session; today no runtime can do that.

## Licences

LARP and GIMZZY larp are licensed under GPL-3.0-or-later by their authors. SixM is MIT-licensed, contains no
code from either and does not distribute them. It starts them the way a script would.
