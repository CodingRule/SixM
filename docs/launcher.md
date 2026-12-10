# The launcher

The SixM launcher is a desktop app: a list of servers you can search, a console, and a Connect button. It is the
way a player gets onto a SixM server.

> [!IMPORTANT]
> **No game is attached to the launcher yet.** Connecting joins the server with SixM's own client: you appear as a
> player, the server's client-side scripts run, and their output shows in the console. There is no game window.
> The launcher says so wherever it offers to connect.

## What it does

- **Servers.** Reads the [server list](server-list.md), then asks each server directly for its name, player count
  and ping. Search by name, tag, address or resource; hide empty or full servers; sort by any column.
- **Favourites and Recent.** Kept on your machine. They are asked directly, so they show up even when no list
  mentions them, and a server that does not answer is shown as not answering.
- **Connect directly.** Type an address when you know it.
- **Console.** `F8` opens it. Type `connect 127.0.0.1:30120` to join, `help` for the rest. Anything the launcher
  does not know is sent to the server you are connected to, so a server's own commands work (`say hello`).
- **Settings.** Your player name and the master lists to read.
- **Runtime.** Find, check and start an optional, separate program that runs the game, for development.
  Experimental; see [runtimes.md](runtimes.md).

## Keys

| Key | Does |
|---|---|
| `F8` | Open or close the console |
| `Esc` | Close the console |
| `/` or `Ctrl+F` | Search |
| `F5` | Refresh the list |
| `↑` `↓` | Move through the list |
| `Enter` | Connect to the selected server |

## Console commands

| Command | Does |
|---|---|
| `connect <address> [secure]` | Join a server. `connect play.example.com:443 secure` for one behind TLS. `sixm://host:port` works too |
| `disconnect` | Leave |
| `status` | Where the launcher is connected, and whether a game is attached |
| `players` | Who is on the server |
| `name [new name]` | Show or change your player name |
| `servers` | Refresh the list and print it |
| `favourite add\|remove\|list <address>` | Manage favourites (`favorite` and `fav` work too) |
| `master add\|remove\|list <address>` | Manage master lists |
| `runtime ...` | Find, check and start an optional, separate program that runs the game, for development. Experimental. See [runtimes.md](runtimes.md) |
| `dev [address]` | Start that runtime and join a development server (default `127.0.0.1:30120`) |
| `clear` | Empty the console |
| `quit` | Close the launcher |
| anything else | Sent to the server's resources |

## Reading the list

Players are shown as a count and a ruled bar; a full server's bar turns coral. Ping is shown as a figure on a
blue tint that deepens as the server gets further away. A dashed box means the server did not answer.

Every number comes from the server itself, asked just now. The launcher never fills in a name or a count.

## Build it

The launcher is a [Tauri](https://tauri.app) app. Its window is plain HTML, CSS and JavaScript in `launcher/ui/`;
everything it does is Rust, in `crates/sixm-launcher-core`.

You need the Rust toolchain. On Windows the window uses WebView2, which Windows 10 and 11 already have. On Linux
it needs the WebKitGTK development packages.

```powershell
cargo build --release --manifest-path launcher/src-tauri/Cargo.toml
```

The program is `launcher/src-tauri/target/release/sixm-launcher.exe`. It is one file; no Node.js and no installer
are involved.

The launcher is kept out of the main Cargo workspace, so the server and client still build on machines without a
web view. Its logic is tested with the rest: `cargo test -p sixm-launcher-core`.

## Where it keeps things

One file, `settings.json`, in the app's configuration folder (`%APPDATA%\dev.sixm.launcher\` on Windows): your
name, master lists, favourites and history. Beside it, `player.key` holds your player key, made on your first join:
servers know you by it across address changes ([identity.md](identity.md)). Whoever copies it can join as you. Nothing is sent anywhere except the requests the list and the servers
need.

## What was checked, and what was not

| | |
|---|---|
| The launcher's logic against a real master list and a real server (`cargo test -p sixm-launcher-core`) | ✅ |
| The built app on Windows 11: list, select, connect from the console, chat, disconnect, settings | ✅ Driven through the app's own window |
| Linux and macOS builds | ❌ Not built |
| An installer or automatic updates | ❌ None |
| A game behind the connection | ❌ Not possible yet |
