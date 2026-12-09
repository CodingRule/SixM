# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

Tauri 2 desktop app. The interface is static HTML, CSS and JavaScript with no framework and no bundler, in `launcher/ui/`. Everything that is not drawing is Rust, in `crates/sixm-launcher-core`. Chosen by the project owner.

## Users

Two groups, weighted equally (confirmed by the owner):

- **Players** who want to find a SixM server and join it.
- **Server owners and resource developers** who test their own servers and scripts, and live in the console.

Both sit at a desktop PC, usually with a game or an editor on the same machine.

## Product Purpose

SixM is an open-source multiplayer framework for GTA VI: a dedicated server, Lua resources and a client. The launcher is the front door: it lists servers, lets the player search them, joins one, and gives a console for commands and debugging. Success is a player going from opening the launcher to being connected to the server they wanted in a few seconds, and a developer seeing what their scripts print without leaving it.

## Positioning

Everything in SixM is SixM's own: its own client, its own list protocol, no other GTA VI project's hook, loader or native database. The owner calls this "proprietary": it means own-built, not closed; the code is MIT-licensed.

## Operating Context

- The server list comes from master lists. The default one is a static list published from the SixM repository on GitHub Pages: a server owner adds one small file with their address. A live master server (`sixm-master`) exists for later.
- A list only holds addresses and what servers said about themselves. The launcher asks each server directly for its live name, player count and ping.
- The console is opened with F8. Lines the launcher does not know are sent to the server the player is connected to.
- Favourites and history are kept on the player's machine.

## Capabilities and Constraints

- Works today: browsing, searching, favourites, history, direct connect, joining a server with SixM's client, running the server's client-side Lua, the console.
- **No game is attached.** The launcher's client is headless: it joins the server and runs scripts, but there is no game window and game natives are not callable. The interface must say this plainly wherever joining is offered and must never imply the player is about to play.
- No accounts, no sign-in, no store, no news feed.
- Terms: "server", "master list", "resource" (a server's script package), "console", "native" (a game function scripts call).

## Brand Commitments

- Name: SixM. Logo: a hexagon holding a "6", with three nodes on alternating corners (`assets/logo.svg`).
- Logo gradient: magenta `#e0218a`, coral `#ff5a4d`, orange `#ff9a1f`.
- It must read as its own product, not as a copy of FiveM.
- Plain, honest wording. The project's documents state what is untested.

## Evidence on Hand

- A working server with `/info.json`, `/players.json`, `/dynamic.json`.
- Bundled resources: `chat`, `welcome`, `hello`.
- No public servers exist yet. The launcher never shows made-up servers, names or player counts, in the app or in any preview of it (decided by the owner).

## Product Principles

1. Say what is true. If there is no game behind a connection, say so where the player decides.
2. The list is the product. Finding and joining a server takes the fewest steps possible.
3. The console is one key away, never in the way.
4. Everything works from the keyboard.
5. Nothing waits on the network: the window stays usable while servers answer or do not.
