# Resources and manifests

A **resource** is a folder of Lua 5.4 scripts that the server loads as a unit. Gameplay, chat, admin tools: everything
beyond the core is a resource.

## Layout

Resources live in `resources/`, one folder each. A resource needs a `manifest.lua`.

```
resources/
  hello/
    manifest.lua
    server.lua
    client.lua
```

The manifest file is always named `manifest.lua`. The resource's name is the name of its folder; that is the name
`ensure` and `exports.<name>` use.

Folders whose name is in square brackets, such as `resources/[core]/`, are categories: the server looks inside them
for resources (up to four levels deep) and the bracketed name is not part of any resource name. If two folders hold
a resource with the same name, the first one found is kept and a warning is logged.

## manifest.lua

The manifest is a Lua file made of simple directive calls. It is run in an empty Lua state that has only these
directives (no standard library), so a manifest can describe its resource and nothing else.

```lua
name 'hello'
description 'Greets players'
author 'you'
version '1.0.0'

server_script 'server.lua'
client_script 'client.lua'
```

### Metadata

| Directive | Example | Meaning |
|---|---|---|
| `name` | `name 'hello'` | Display name. The folder name is what identifies the resource |
| `description` | `description 'Greets players'` | One-line description |
| `author` | `author 'you'` | Author |
| `version` | `version '1.0.0'` | Version string |

`url` and `sixm_version` are accepted as metadata strings too. Metadata is informational: the server reads it and
does not act on it.

### Scripts

| Directive | Example | Runs on |
|---|---|---|
| `server_script` | `server_script 'server.lua'` | Server |
| `server_scripts` | `server_scripts { 'db.lua', 'server.lua' }` | Server |
| `client_script` | `client_script 'client.lua'` | Client |
| `client_scripts` | `client_scripts { 'hud.lua', 'client.lua' }` | Client |
| `shared_script` | `shared_script 'config.lua'` | Server and client |
| `shared_scripts` | `shared_scripts { 'config.lua', 'util.lua' }` | Server and client |

Paths are relative to the resource folder and must stay inside it: absolute paths and paths containing `..` are
refused. On each side the shared scripts run first, then that side's scripts, each group in the order listed. All
scripts of one resource on one side share the same globals. If a listed file is missing, the resource does not
start.

`dependency 'chat'` and `dependencies { ... }` are accepted so a manifest can record what it needs, but the server
does not check or order anything by them yet. Use the `ensure` order in `server.cfg`.

A resource with several files:

```lua
name 'bank'
description 'Accounts and transfers'
author 'you'
version '0.3.0'

shared_script 'config.lua'

server_scripts {
  'accounts.lua',
  'server.lua',
}

client_script 'client.lua'
```

In a shared script, use `IsDuplicityVersion()` to tell which side you are on:

```lua
-- config.lua
Config = { startingBalance = 500 }

if IsDuplicityVersion() then
  print('config loaded on the server')
end
```

## Starting a resource

Add an `ensure` line to [`server.cfg`](configuration.md):

```cfg
ensure hello
```

If one resource uses another's [exports](scripting.md#exports), `ensure` the provider first.

## Lifecycle

On the server:

- `onResourceStart (resourceName)` fires when a resource has started.
- `onResourceStop (resourceName)` fires when a resource is about to stop.

On the client, `onClientResourceStart (resourceName)` fires when a resource's client scripts have been loaded.

These fire in every running resource, so compare against `GetCurrentResourceName()`:

```lua
AddEventHandler('onResourceStart', function(resourceName)
  if resourceName ~= GetCurrentResourceName() then return end
  print('ready')
end)
```

## Server scripts and client scripts

- **Server scripts** run inside the dedicated server and can use the server-only API (`GetPlayers`,
  `TriggerClientEvent`, `DropPlayer`, ...).
- **Client scripts** run inside each connected client and can use the client-only API (`GetLocalPlayerId`,
  `TriggerServerEvent`, `SetLocalCoords`, ...). Today the only client is the headless client, which has no graphics.
- The two sides talk through [net events](scripting.md#events).

## What a resource cannot do

- Call game natives. SixM is not attached to a game yet.
- Draw UI. There is no UI layer.
- Touch the filesystem, run processes or load native code. See the [sandbox](scripting.md#sandbox).
- Share Lua values with another resource directly. Each resource has its own Lua state; events and exports copy
  their arguments. See [Values that cross a boundary](scripting.md#values-that-cross-a-boundary).
- Be hot-reloaded automatically. The console command `restart <resource>` rereads a resource from disk and restarts
  its server scripts, but clients that are already connected keep the client scripts they received when they
  joined. Automatic hot-reload is on the roadmap.

## Bundled resources

| Resource | Folder | What it does |
|---|---|---|
| `chat` | `[core]` | Chat between players |
| `welcome` | `[core]` | Greets joining players and announces joins and leaves |
| `hello` | `[examples]` | A tour of the scripting API |
| `password` | `[standard]` | A server password, sent by each player after joining |
| `world` | `[standard]` | One clock, weather and ambience for every player, owned by the server |

`password` and `world` are not started by the example `server.cfg`; add `ensure password` or `ensure world`.

### password

| Convar | Default | Meaning |
|---|---|---|
| `password` | unset | The password. Unset or empty: no password, everyone may play |
| `password_seconds` | `5` | How long a joining player has to send it |
| `password_exempt` | unset | Comma-separated player names let in without it, such as headless test clients |

A player sends it with the client command `login <password>`, from the client console or from the program that
embeds the client (`execute_command`). It may be sent before the server has announced the join. A wrong password
drops the player at once; none within `password_seconds` drops them too. The server counts wrong passwords per
address in its log. The comparison takes the same time however much of the password was right.

### world

| Convar | Default | Meaning |
|---|---|---|
| `world_time` | `08:00` | The time of day the clock starts at, `HH:MM` |
| `world_rate` | `2000` | Milliseconds of real time per game minute |
| `world_frozen` | `0` | `1` stops the clock |
| `world_weather` | unset | Passed to clients as it is; unset: each client keeps its own |
| `world_profile` | unset | Ambience, passed to clients as it is, such as `peds=10,traffic=10`; unset: their own |

The server sends the net event `world:state` with a table `{hour, minute, second, rate, frozen, weather, profile}`
every 2 seconds while anyone is online, and to each client that asks with `world:ask`, which the resource's client
script does when it starts. Client scripts, or the program embedding the client, handle `world:state` to apply it.
The console command `worldtime HH:MM` sets the clock; the client command `world` prints the last state received.

| | Tested |
|---|---|
| Password: right, wrong and missing; a reused player slot keeps its own timer | Yes (integration tests) |
| World state reaching a client; `worldtime` | Yes (integration tests) |
| Applying the world state in a game | No: SixM has no in-game client; an embedder applies it |

## Conventions

These are suggestions, not rules enforced by the server:

- Prefix event names with the resource name: `bank:deposit`, not `deposit`.
- Validate every argument of a net event on the server.
- Keep one resource focused on one job, and connect resources with exports and events.
