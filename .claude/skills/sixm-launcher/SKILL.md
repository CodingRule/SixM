---
name: sixm-launcher
description: Use when changing the SixM launcher: its core crate, its Tauri window and page, its console commands, or the optional game runtimes (LARP, GIMZZY). Covers structure, the look, and how to check a change in the real app.
---

# The SixM launcher

Docs: `docs/launcher.md`, `docs/runtimes.md`.

## Structure

- **`crates/sixm-launcher-core`** holds all behaviour, so it is tested without a window:
  - `settings.rs`: one JSON file (name, masters, favourites, history, runtime). `tidy()` clamps every field.
  - `browser.rs`: reads master lists, asks servers for details and pings.
  - `console.rs`: only *parses* a line into a `Command`. `launcher.rs` carries it out.
  - `session.rs`: one connection on its own thread; talks back through `Event::{Log, State}`.
  - `runtime/`: optional game runtimes (see below).
  - `launcher.rs`: `Launcher`, the single handle the window uses. `exec(line)` returns an `Effect`.
- **`launcher/src-tauri/src/main.rs`** only forwards: one `#[tauri::command]` per `Launcher` method, and the
  `sixm-event` event for logs and state. Put no logic there.
- **`launcher/ui/`** is `index.html`, `styles.css`, `app.js`. No framework, no bundler, no npm.

## Adding something

- **A console command:** variant in `console::Command`, a parse arm and test in `console.rs`, the action in
  `Launcher::exec`, a line in `console::HELP`, a row in `docs/launcher.md`. The website prints the `help`
  output word for word (`site/index.html`): keep it identical.
- **Something the page needs:** a method on `Launcher`, a `#[tauri::command]` in `main.rs` added to
  `generate_handler!`, and an entry in **both** `tauriApi` and `previewApi` in `app.js`.

## The page

- The policy forbids inline styles and scripts. Set styles through `el(..., { style })`, which uses the CSS
  object model.
- `previewApi` is what runs when the page is opened in a browser. It answers with **nothing**: no servers, no
  players. Never put sample data in it.
- `[hidden]` is forced with `display: none !important` except on the console, which slides.
- `.stage` is one clipped grid row: a long page scrolls inside itself, never the window.
- Minimum window 940px. Below 1060px the sidebar folds to an icon rail and the detail panel narrows.

## The look

Black and greys with **one colour**, the logo's magenta (`--magenta`, `--magenta-ink`, `--magenta-wash`).
Magenta marks selection, focus, the primary action and faults. Square corners eased by 2px, 1px hairlines, no
shadows except the console's, system fonts only, tabular figures. Italic is for what a server reports about
itself. The ping scale is greys: lighter is closer. `DESIGN.md` still describes the older blue-and-khaki
palette and is out of date for the launcher; the site still uses that older palette.

## Runtimes (`runtime/`)

A runtime is somebody else's program that runs the game. The launcher finds it, checks it, starts it as a
**separate process** and shows its output. Nothing of SixM is loaded into it and it attaches no game.

- `mod.rs`: the `GameRuntime` trait (`inspect` reads files only; `plan` returns the command as data) and the
  `KNOWN` list. A new runtime is one implementation plus one entry there.
- `larp.rs`: LARP and the GIMZZY build, told apart by `COPYRIGHT-GIMZZY.txt`. The release is read from
  `BUILD.txt`, the game folder from `game-dir.txt`.
- `process.rs`: spawn, copy output to the console (40 lines a second) and to a log file, stop.
- Only the game, cache and data folders and the mods switch are passed. **Never** set a switch about what the
  player owns.
- Tested only against `tests/support/stand_in_runtime.rs`. Never run against a real runtime; never download or
  run one, and never set up a game build.

## Checking a change in the real app

1. `cargo build --release --locked --manifest-path launcher/src-tauri/Cargo.toml` (the page is embedded at
   build time, so rebuild after UI edits).
2. Back up `%APPDATA%\dev.sixm.launcher\settings.json`; restore it afterwards.
3. Start the app with `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333` and drive the
   page over the DevTools protocol (evaluate script in the page, capture screenshots).
4. For layout only, serving `launcher/ui/` statically is enough; it runs on `previewApi`.

The launcher is built and tried on Windows only.
