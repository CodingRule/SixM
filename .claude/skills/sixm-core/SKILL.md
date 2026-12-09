---
name: sixm-core
description: Use when changing SixM's Rust crates, server, Lua resource runtime, configuration, or when you need the build, test and release commands. Maps each crate to its job and the files that matter.
---

# SixM core

## Layout

| Path | What it is |
|---|---|
| `crates/sixm-protocol` | The wire format: JSON control messages, binary `STATE`/`SNAPSHOT` frames, limits. No I/O |
| `crates/sixm-lua` | One sandboxed Lua 5.4 state per resource (mlua, vendored Lua). `bootstrap.lua` defines the script API; `json.rs` |
| `crates/sixm-natives` | Packing native-call arguments from a signature the script wrote. **No table of natives** |
| `crates/sixm-server` | The dedicated server. `core.rs` (handshake, slots, tick, snapshots, culling, rate limits), `app.rs` (HTTP + WebSocket on one port, announce loop), `config.rs` (`server.cfg`), `manifest.rs`, `resources.rs`, `db.rs` + `db.lua` (SQLite API) |
| `crates/sixm-client` | The client as a library, plus a headless binary with bots (`main.rs`). `game.rs` is the `GameBridge` trait |
| `crates/sixm-client-ffi` | The client as a C library (`sixm.dll` / `libsixm.so`); header in `include/sixm.h` |
| `crates/sixm-master` | Server-list protocol, registry, the `sixm-master` binary |
| `crates/sixm-launcher-core` | Everything the launcher does without a window |
| `launcher/` | The Tauri 2 window: `src-tauri/` (own workspace and lockfile) and `ui/` (plain HTML, CSS, JS) |
| `resources/` | Bundled resources: `[core]/chat`, `[core]/welcome`, `[examples]/hello` |
| `servers/`, `site/` | The community server list and the website |

## How it runs

- One tokio current-thread runtime with a `LocalSet` drives the network, the tick loop and every Lua state.
  Lua states are not `Send`; keep them on that thread. SQL runs on a separate worker thread.
- One TCP port (30120) carries HTTP (`/`, `/info.json`, `/players.json`, `/dynamic.json`) and the WebSocket.
- A watchdog stops a script that runs too long without yielding. Scripts have no `io`, no `os.execute`, no
  native loading.
- The client runs each resource's client scripts in its own Lua state, so both halves of a resource are
  testable without a game.

## Commands

Run the four checks in `CLAUDE.md` before calling anything done. Others:

```powershell
cargo run --release -p sixm-server
```

```powershell
cargo run --release -p sixm-client -- --name Alice
```

```powershell
cargo run --release -p sixm-client -- --bots 200 --wander
```

Load tests need `sv_maxclients` raised in `server.cfg` first.

## Things that bite

- **Shell heredocs eat backslashes.** Do not patch Rust, Python or JS through a bash heredoc when the text has
  `\n`, `\b` or `\\`. Write the file with the editor tool, or a script file, instead.
- **`cargo fmt` moves lines.** A scripted find-and-replace written before formatting may not match after it.
- **Clippy is `-D warnings`.** `field_reassign_with_default` and friends fail CI.
- **A test helper program** must be a `[[bin]]` of the crate and found with `env!("CARGO_BIN_EXE_<name>")`.
  Do not guess its path under `target/`; newer cargo lays `target/` out differently.
- **The Windows import library** for the C client is `sixm.dll.lib`; there is no static library.

## Releasing

Version lives in `[workspace.package]` in `Cargo.toml` and in `launcher/src-tauri/Cargo.toml`. A tag `vX.Y.Z`
runs `release.yml`: tests, builds for Windows and Linux, the launcher on Windows only, and a prerelease with
the notes from `docs/releases/vX.Y.Z.md`. The site shows the version from `Cargo.toml`.

## Docs to keep in step

`docs/architecture.md`, `docs/scripting.md` (Lua API), `docs/resources.md`, `docs/configuration.md`,
`docs/hosting.md`, and the "What works today" table in `README.md`.
