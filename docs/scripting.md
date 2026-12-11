# Lua scripting API

SixM resources are written in Lua 5.4. Server scripts run inside the dedicated server; client scripts run inside the
client (today, the headless client). Each resource gets its own Lua runtime on each side.

> [!NOTE]
> There are no game-world natives. SixM is not attached to a game yet, so there is nothing to spawn, drive or shoot.
> The API below covers threads, events, players, commands, convars, exports and a database.

**Availability column:** `S` = server scripts, `C` = client scripts, `S C` = both.

- [Threads and timers](#threads-and-timers)
- [Events](#events)
- [Built-in events](#built-in-events)
- [Players (server)](#players-server)
- [Local player and others (client)](#local-player-and-others-client)
- [Routing buckets (server)](#routing-buckets-server)
- [Commands](#commands)
- [Convars](#convars)
- [Exports](#exports)
- [Database (server)](#database-server)
- [Utilities](#utilities)
- [Values that cross a boundary](#values-that-cross-a-boundary)
- [Sandbox](#sandbox)
- [Limits to know about](#limits-to-know-about)
- [Changes since 0.1](#changes-since-01)

## Threads and timers

| Function | Avail. | Description |
|---|:-:|---|
| `Citizen.CreateThread(fn)` / `CreateThread(fn)` | S C | Run `fn` as a thread that may call `Wait`. It runs immediately, up to its first `Wait` |
| `Citizen.Wait(ms)` / `Wait(ms)` | S C | Suspend the current thread for `ms` milliseconds |
| `Citizen.SetTimeout(ms, fn)` / `SetTimeout(ms, fn)` | S C | Call `fn` once after `ms` milliseconds. `fn` may call `Wait` |

```lua
Citizen.CreateThread(function()
  while true do
    Citizen.Wait(5000)
    print('five seconds passed')
  end
end)

SetTimeout(1000, function()
  print('one second after start')
end)
```

Sleeping threads are woken on the server's tick (20 times per second by default), so a `Wait` is never shorter than
asked but can be up to one tick longer. `Wait(0)` resumes on the next tick.

A loop inside a thread must call `Wait`. A thread that never yields is stopped by the
[watchdog](#limits-to-know-about), and until that happens nothing else on the server runs.

## Events

| Function | Avail. | Description |
|---|:-:|---|
| `AddEventHandler(name, fn)` | S C | Register a handler for an event. Returns a handle |
| `RemoveEventHandler(handle)` | S C | Remove a handler registered with `AddEventHandler` |
| `RegisterNetEvent(name[, fn])` | S C | Allow `name` to be received over the network. With `fn`, also registers it as a handler and returns its handle |
| `TriggerEvent(name, ...)` | S C | Trigger a local event: every resource on the same side that has a handler for `name` receives it |
| `TriggerClientEvent(name, target, ...)` | S | Send an event to a client. `target` is a player id, or `-1` for everyone |
| `TriggerServerEvent(name, ...)` | C | Send an event to the server |
| `source` (global) | S | Inside a server handler for a net event: the id of the player who sent it. `0` for events that did not come from a player |

An event must be registered with `RegisterNetEvent` on the receiving side before it can arrive over the network.
An event that arrives without being registered is ignored.

```lua
-- server.lua
RegisterNetEvent('chat:say', function(text)
  local id = source
  TriggerClientEvent('chat:message', -1, GetPlayerName(id), text)
end)
```

```lua
-- client.lua
RegisterNetEvent('chat:message', function(author, text)
  print(author .. ': ' .. text)
end)

TriggerServerEvent('chat:say', 'hello everyone')
```

Removing a handler:

```lua
local handle = AddEventHandler('my:event', function(value)
  print('got', value)
end)

TriggerEvent('my:event', 42)
RemoveEventHandler(handle)
```

Every handler runs as its own thread, so it may call `Wait`. `TriggerEvent` runs each handler up to its first `Wait`
(or to its end) before it returns.

`source` is a global that is only meaningful while a handler runs. Copy it into a local (`local id = source`) before
calling `Wait`.

Event arguments are copied, not shared: see [Values that cross a boundary](#values-that-cross-a-boundary). The
name of an event sent over the network can be up to 128 characters long.

Never trust arguments that arrive from a client. Check types and ranges in every server-side net event handler. The
server allows each client 50 events per second on average, with bursts of up to 100, and kicks a client that goes
over.

## Built-in events

Server:

| Event | Arguments | When |
|---|---|---|
| `playerConnecting` | `name, setKickReason, deferrals` | A player is connecting, before they get a slot or an id |
| `playerJoined` | `id, name` | A player has joined. `source` is their id too |
| `playerDropped` | `reason` | A player left. `source` is their id |
| `onResourceStart` | `resourceName` | A resource started (its scripts have already run) |
| `onResourceStop` | `resourceName` | A resource is about to stop |

Client:

| Event | Arguments | When |
|---|---|---|
| `onClientResourceStart` | `resourceName` | A resource's client scripts have been loaded |
| `onClientReady` | `id` | The client has joined and all client scripts are loaded. `id` is the local player's id |
| `playerJoined` | `id, name` | Another player joined after you |
| `playerLeft` | `id, name, reason` | Another player left |

```lua
AddEventHandler('playerJoined', function(id, name)
  print(('player %d joined: %s'):format(id, name))
end)

AddEventHandler('playerDropped', function(reason)
  print(('%s left (%s)'):format(GetPlayerName(source), reason))
end)

AddEventHandler('onResourceStart', function(resourceName)
  if resourceName == GetCurrentResourceName() then
    print('this resource just started')
  end
end)
```

Inside a `playerDropped` handler the player's slot is already free, but `GetPlayerName(source)` and the other player
functions still answer for that player until the handlers have run.

### Refusing a connection

`playerConnecting` handlers decide whether a player may join:

```lua
AddEventHandler('playerConnecting', function(name, setKickReason, deferrals)
  if #name < 2 then
    setKickReason('Your name must be at least 2 characters long.')
  end
end)
```

- `setKickReason(reason)` refuses the player with that reason.
- `deferrals.defer()` postpones the decision, for example to `Wait` or to ask another resource. Finish with
  `deferrals.done()` to accept or `deferrals.done(reason)` to refuse. A deferred connection that is not finished
  within 10 seconds is refused.
- `deferrals.update(message)` is accepted and does nothing yet.

These three are real functions passed by the server. They are the one exception to the rule that functions cannot
be passed in events.

## Players (server)

| Function | Avail. | Returns |
|---|:-:|---|
| `GetPlayers()` | S | List of connected player ids, ascending |
| `GetNumPlayers()` | S | Number of connected players |
| `GetPlayerName(id)` | S | The player's name, or `nil` for an unknown id |
| `GetPlayerPing(id)` | S | The player's ping in milliseconds (`0` until first measured), or `-1` for an unknown id |
| `GetPlayerIdentifiers(id)` | S | List of identifiers for the player. Today that is one entry, `ip:<address>` |
| `GetPlayerEndpoint(id)` | S | The player's network endpoint as `address:port`, or `nil` for an unknown id |
| `GetPlayerCoords(id)` | S | The player's position as a table with `x`, `y` and `z`, or `nil` for an unknown id |
| `GetPlayerHeading(id)` | S | The player's heading in degrees (`0.0` for an unknown id) |
| `GetPlayerVelocity(id)` | S | The player's velocity as a table with `x`, `y` and `z`, or `nil` for an unknown id |
| `GetPlayerModel(id)` | S | The player's 64-bit model key as an integer (`0` when unknown or for an unknown id) |
| `GetPlayerFlags(id)` | S | The player's state flags as a bitmask, see `PlayerFlags` below (`0` for an unknown id) |
| `DropPlayer(id, reason)` | S | Disconnects the player with `reason` |
| `BanPlayer(id, reason)` | S | Bans every identifier of the player and disconnects them. `false` for an unknown id |
| `BanIdentifier(identifier, reason)` | S | Bans one identifier (as `GetPlayerIdentifiers` gives it) and disconnects whoever playing has it. `false` when it is not an identifier |
| `UnbanIdentifier(identifier)` | S | Lifts a ban. `true` when there was one |
| `GetBan(identifier)` | S | `{ identifier, reason, at }` (`at` in Unix seconds) for a banned identifier, or `nil` |
| `GetBans()` | S | Every ban, as a list of those tables |

Player ids start at 1; a new player gets the lowest free id. Functions that take an id accept a number or a string
holding one.

```lua
for _, id in ipairs(GetPlayers()) do
  local pos = GetPlayerCoords(id)
  print(GetPlayerName(id), GetPlayerPing(id), pos.x, pos.y, pos.z)
end

DropPlayer(3, 'Kicked by an admin')
BanPlayer(4, 'Cheating')
```

`PlayerFlags` names the bits of `GetPlayerFlags`, on both sides: `IN_VEHICLE`, `AIMING`, `SHOOTING`, `DEAD` and
`SPRINTING` ([protocol.md](protocol.md#stateflags)). Test one with Lua's `&`:

```lua
if GetPlayerFlags(id) & PlayerFlags.IN_VEHICLE ~= 0 then
  print(GetPlayerName(id) .. ' is driving')
end
```

Lua integers are signed 64-bit, so a model key of 2^63 or more comes back negative, with the same bits. Compare it
with a hexadecimal literal (`GetPlayerModel(id) == 0xDEADBEEFCAFEF00D`) or print it with `('%x'):format(model)`.

A player's position, heading, velocity, model and flags are **whatever that player's client sent**. The server
checks that they are well-formed numbers and nothing more, so a modified client can report itself anywhere, in
any model, alive when it is dead. Do not grant, punish or pay out on them alone.

`GetPlayerCoords` returns a plain table, not a `vector3`. Wrap it if you want vector arithmetic:
`vector3(pos.x, pos.y, pos.z)`. A player who has not reported a position yet is at `0, 0, 0`.

Positions, headings, velocities, models and flags are reported by clients. There is no server-authoritative
validation yet, so do not treat them as proof of anything.

### Voice

The server passes a player's voice to the players within `sv_voicedistance` metres, in the speaker's
[routing bucket](#routing-buckets-server). Scripts decide who may speak:

| Function | What it does |
|---|---|
| `SetPlayerVoiceMuted(id, muted)` | Stop (or resume) relaying a player's voice. Returns `false` when there is no such player |
| `IsPlayerVoiceMuted(id)` | Whether a script muted the player |
| `GetVoiceRange()` | How far voices carry, in metres; `0` when voice is off |

A mute lasts until the player leaves. The relay is tested with clients that send bytes; no SixM client records
or plays sound yet, so nothing is audible today.

## Local player and others (client)

| Function | Avail. | Returns |
|---|:-:|---|
| `GetLocalPlayerId()` | C | This client's player id |
| `GetLocalCoords()` | C | This client's position, as a table with `x`, `y` and `z` |
| `GetLocalHeading()` | C | This client's heading in degrees |
| `SetLocalCoords(x, y, z)` | C | Sets this client's position |
| `SetLocalHeading(h)` | C | Sets this client's heading |
| `GetActivePlayers()` | C | List of the player ids this client knows about, including its own |
| `GetPlayerName(id)` | C | Name of a player, or `nil` for an unknown id |
| `GetPlayerCoords(id)` | C | Position of a player, or `nil` while that player is out of streaming range |
| `GetPlayerHeading(id)` | C | Heading of a player (`0.0` while that player is out of streaming range) |
| `GetPlayerVelocity(id)` | C | Velocity of a player as a table with `x`, `y` and `z`, or `nil` while that player is out of streaming range |
| `GetPlayerModel(id)` | C | Model key of a player as an integer (`0` when unknown or while out of streaming range) |
| `GetPlayerFlags(id)` | C | State flags of a player as a bitmask, see `PlayerFlags` (`0` while out of streaming range) |
| `IsPlayerStreamed(id)` | C | Whether that player's state is currently being sent to this client. Always `true` for the local player |
| `GetPing()` | C | Round trip to the server in milliseconds, or `-1` before the first measurement |
| `GetServerName()` | C | The server's name (`sv_hostname`) |

```lua
SetLocalCoords(100.0, 200.0, 30.0)
SetLocalHeading(90.0)

for _, id in ipairs(GetActivePlayers()) do
  print(id, GetPlayerName(id), IsPlayerStreamed(id))
end
```

The server only streams players within range of a client, so position data on the client is limited to players that
are currently streamed to it.

On the client, other players are **smoothed**, the way they would be drawn: shown two server ticks in the past
(100 ms at `sv_tickrate 20`), blended between the snapshots around that moment, with heading turning the short way
round (headings come back from 0 to 360). When a snapshot is late, a player keeps moving along their last velocity
for up to 250 ms, then stops. A player who comes back into range starts from their new position instead of sliding
across the gap. Model and flags are not delayed: they are always the newest received, so a script sees "aiming" or
"dead" as soon as the snapshot arrives. The local player is never smoothed.

When the client runs inside a game, the program hosting it sets the local position every frame from the game, so
`SetLocalCoords` and `SetLocalHeading` are overwritten there. They are for the headless client.

## Vehicles

A server script makes a vehicle; the server sends it to the players near it, like players, and client scripts read
it. Entity ids are their own numbers, apart from player ids. Today a vehicle belongs to the server: nobody drives it,
and it moves only when a script moves it. Who simulates a vehicle, seats and driving are the next steps of
[vehicles.md](vehicles.md).

| Function | Avail. | Returns |
|---|:-:|---|
| `CreateVehicle(model, x, y, z, heading)` | S | Makes a vehicle and gives its entity id, or `nil` when the server holds 4096 already. `model` is an integer or a `'0x...'` key |
| `DeleteEntity(id)` | S | Removes it for everyone. `true` when there was one |
| `SetEntityCoords(id, x, y, z)` | S | Moves it. `false` for an unknown id |
| `GetAllVehicles()` | S C | The ids of every vehicle (on the client: every one in streaming range) |
| `DoesEntityExist(id)` | S C | Whether the vehicle exists (on the client: is in range) |
| `GetEntityCoords(id)` | S C | Its position as a table with `x`, `y` and `z`, or `nil` |
| `GetEntityHeading(id)` | S C | Its heading (yaw) in degrees, `0.0` for an unknown id |
| `GetEntityRotation(id)` | S C | `{ pitch, roll, yaw }` in degrees, or `nil` |
| `GetEntityModel(id)` | S C | Its model key as an integer, `0` for an unknown id |
| `GetEntityOwner(id)` | S C | The player who simulates it, `0` for the server; `nil` for an unknown id |
| `SetEntityOwner(id, player)` | S | Hands it to `player` and keeps it there; `0` gives it back to the server and lets the rules below decide again. `false` for an unknown id or player |
| `NetworkHasControlOfEntity(id)` | C | Whether this client owns it |
| `SetEntityCoords(id, x, y, z)`, `SetEntityHeading(id, h)`, `SetEntityVelocity(id, x, y, z)` | C | Moves a vehicle this client owns; the change goes to the server on the next tick. `false` for one it does not own |
| `GetVehiclePlayerIsIn(player)` | S C | The vehicle a player sits in, or `nil` |
| `GetPlayerSeat(player)` | S | The seat a player sits in, or `nil` |
| `GetVehicleOccupants(id)` | S | `{ [seat] = player }`; seat `0` is the driver's |
| `SetPlayerIntoVehicle(player, id, seat)` | S | Seats a player wherever they are (no reach check). `true`, or `false` and why |
| `RemovePlayerFromVehicle(player)` | S | Gets a player out. `true` when they were in one |
| `EnterVehicle(id, seat)` | C | Asks the server for a seat (`0`, the driver's, by default); the answer is the `enteredVehicle` or `seatRefused` event |
| `LeaveVehicle()` | C | Asks the server to get this player out |

A vehicle belongs to the resource that made it: stopping or restarting the resource removes it, so a restart does
not leave copies behind.

**Who simulates it.** The server hands each vehicle to one player, its owner, who moves it and reports it; the others
see what the owner reports. A vehicle nobody owns goes to the nearest player in streaming range. An owner who walks
off (more than half the stream distance) hands it to a player at least 10 m nearer. When the owner leaves, it goes to
the next nearest, or back to the server. A new owner whose game does not report the vehicle within 2 seconds loses it.
A report that moves the vehicle faster than `sv_maxEntitySpeed`, or further than the stream distance at once, is
refused and counts as a strike.

| Event | Side | Arguments |
|---|:-:|---|
| `entityOwnerChanged` | S | `id`, `from`, `to`: the old and new owner, `0` for the server |
| `entityStateRefused` | S | `id`, `player`, `reason` (`"too fast"` or `"jump"`) |
| `playerEnteredVehicle` | S | `player`, `id`, `seat` |
| `playerLeftVehicle` | S | `player`, `id`, `seat`: they got out, a script took them out, the vehicle went away or they left |
| `enteredVehicle` | C | `id`, `seat`: this player sits there now |
| `leftVehicle` | C | `id`: this player got out of it |
| `seatRefused` | C | `id`, `seat`, `reason`: `"no such vehicle"`, `"no such seat"`, `"too far"`, `"seat taken"` or `"in another routing bucket"` |

**Seats.** Seats are numbered from 0, the driver's, to 15. A player takes one within `sv_entityReach` (5 m) of the
vehicle, if nobody sits in it. The driver owns the vehicle while driving.

```lua
-- server
local car = CreateVehicle('0x0000000012345678', 100.0, 200.0, 30.0, 90.0)

-- client
for _, id in ipairs(GetAllVehicles()) do
  local pos = GetEntityCoords(id)
  print(id, pos.x, pos.y, pos.z, GetEntityHeading(id))
end
```

## Routing buckets (server)

A routing bucket is a separate copy of the world on the same server: an apartment interior, a garage, a cell, a
race. Every player and every vehicle is in one bucket, a number; everyone starts in bucket `0`. A player sees, and
is seen by, only the players and vehicles in their own bucket.

| Function | Avail. | Returns |
|---|:-:|---|
| `GetPlayerRoutingBucket(id)` | S | The player's bucket, or `nil` for an unknown id |
| `SetPlayerRoutingBucket(id, bucket)` | S | Moves the player to `bucket`. `false` for an unknown id |
| `GetEntityRoutingBucket(id)` | S | The vehicle's bucket, or `nil` for an unknown id |
| `SetEntityRoutingBucket(id, bucket)` | S | Moves the vehicle to `bucket`. `false` for an unknown id |

A bucket is a whole number from `0` to `4294967295`; anything else raises an error. A move takes effect at once:

- **What a player sees.** From the next snapshot the player has only the players and vehicles of their new bucket,
  and the ones they left disappear from their world.
- **Seats.** Nobody sits in a vehicle in another bucket. A player who moves without their vehicle gets out of it,
  and so does everyone left behind in a vehicle that moves. Move the vehicle first, then its occupants, and seat
  them again.
- **Owners.** Only a player in a vehicle's bucket simulates it. A vehicle whose owner is now elsewhere goes back
  to the server, and the usual rules hand it to someone in its bucket on the next tick. `SetEntityOwner` refuses a
  player in another bucket.

Buckets separate what is streamed and voice, nothing else: a player hears only voices from their own bucket.
Events, `TriggerClientEvent(-1, ...)`, chat, commands, convars and `GetPlayers()` still reach every player,
whatever their bucket. Filter by bucket in the script when that matters.
Clients are not told their bucket.

```lua
-- Into a private interior with their car, and back out
local function enterGarage(player, car)
  local bucket = 1000 + player
  SetEntityRoutingBucket(car, bucket)
  SetPlayerRoutingBucket(player, bucket)
  SetPlayerIntoVehicle(player, car, 0)
end

local function leaveGarage(player, car)
  SetEntityRoutingBucket(car, 0)
  SetPlayerRoutingBucket(player, 0)
  SetPlayerIntoVehicle(player, car, 0)
end
```

## Game natives (client)

Client scripts can call the game's natives when the client runs inside the game and the program hosting it allows
that. In the headless client and the launcher the same functions exist, `IsGameAttached()` is `false`, and a call
raises an error.

| Function | Avail. | Description |
|---|:-:|---|
| `IsGameAttached()` | C | Whether a game is behind this client |
| `InvokeNative(id, signature, ...)` | C | Call a native by its id, with a signature the script writes |
| `DoesNativeExist(id)` | C | Whether the native can be called right now |
| `GetHashKey(text)` | S C | The 32-bit name hash GTA scripts use |

```lua
if IsGameAttached() then
  local pos = InvokeNative(POSITION_OF, { args = { 'entity', 'bool' }, returns = 'vector3' }, ped, true)
  print(pos.x, pos.y, pos.z)
end
```

SixM ships no table of natives: no names, no ids. [natives.md](natives.md) has the type names, the rules and what
protects the player.

## Commands

| Function | Avail. | Description |
|---|:-:|---|
| `RegisterCommand(name, fn, restricted)` | S C | Register a command. `fn` receives `(source, args, raw)` |
| `ExecuteCommand(str)` | S C | Run a command line as if it had been typed in that side's console |

`args` is a list of the words after the command name; `raw` is the full command line. Double quotes group words
(`say "hello world"` has one argument), and a leading `/` is ignored. Command names are case-sensitive.

A server command registered with `restricted` set to `true` can only be run from the server console. With `false`,
connected players can run it too, and `source` is their player id (`0` for the console). A command typed in a client
runs there if a client script registered it (`source` is then the local player's id), and is sent to the server
otherwise. `restricted` has no effect on client commands.

```lua
RegisterCommand('announce', function(source, args, raw)
  TriggerClientEvent('chat:message', -1, 'server', table.concat(args, ' '))
end, false)

ExecuteCommand('announce Restart in five minutes')
```

On the server, `ExecuteCommand` runs the line as the console (`source` is `0`) and returns `true` when a command
handled it. The server console's built-in commands (`status`, `kick`, ...) are listed in
[hosting.md](hosting.md#operating-it).

There is no ACL/permission system yet (it is on the roadmap).

## Convars

| Function | Avail. | Description |
|---|:-:|---|
| `GetConvar(name, default)` | S C | Read a convar as a string, or `default` when unset |
| `GetConvarInt(name, default)` | S C | Read a convar as an integer, or `default` (`0` if omitted) when unset or not a number |
| `SetConvar(name, value)` | S | Set a convar |

```lua
local motd = GetConvar('motd', 'Welcome!')
local limit = GetConvarInt('sv_maxclients', 32)
SetConvar('motd', 'Server restarts at midnight')
```

Convars are usually set in [`server.cfg`](configuration.md) with `set` and `sets`.

`SetConvar` changes what `GetConvar` returns from then on. It does not change server settings such as
`sv_maxclients`, which are read once at startup, and it does not change what `/info.json` shows.

Convars are not sent to clients yet. In client scripts `GetConvar` and `GetConvarInt` exist but always return the
default.

## Exports

| Function | Avail. | Description |
|---|:-:|---|
| `exports('name', fn)` | S C | Expose `fn` to other resources under `name` |
| `exports.<resource>:<name>(...)` | S C | Call a function exported by another resource. `exports.<resource>.<name>(...)` works too |

```lua
-- resource "bank", server.lua
local balances = {}

exports('getBalance', function(id)
  return balances[id] or 0
end)
```

```lua
-- another resource, server.lua
local balance = exports.bank:getBalance(source)
```

Exports connect resources on the same side: server scripts call server exports, client scripts call client exports.
The exporting resource has to be started first (`ensure` it earlier in `server.cfg`). Calling an export of a
resource that is not running, or one that does not exist, raises an error, and so does an export that raises one.

An export call returns one value: the export's first result. Arguments and the result are copied, not shared: see
the next section.

## Database (server)

Server scripts can keep data in an SQL database through `DB`. The server does the reading and writing; a script
never opens a file or a connection. The database is [SQLite](https://www.sqlite.org/lang.html), stored in the one
file the operator names with [`sql_connection`](configuration.md#database). `DB` does not exist in client scripts.

| Function | Avail. | Description |
|---|:-:|---|
| `DB.query(sql, params, callback)` | S | Run a statement and pass its rows to `callback(err, rows)` |
| `DB.execute(sql, params, callback)` | S | Run a statement and pass `callback(err, result)`, where `result` is `{ affected = n, insertId = id }` |
| `DB.transaction(fn, callback)` | S | Run several statements as one unit: all of them, or none. `callback(err, results)` |
| `DB.await.query(sql, params)` | S | Like `DB.query`, but waits and returns the rows. Raises an error if the statement fails |
| `DB.await.execute(sql, params)` | S | Like `DB.execute`, but waits and returns the result |
| `DB.await.transaction(fn)` | S | Like `DB.transaction`, but waits and returns the results |
| `DB.NULL` | S | A parameter value that binds SQL `NULL` |
| `DB.ready()` | S | `true` when a database is configured and open |

```lua
-- Tables are the resource's own business: create them when it starts.
DB.execute([[
  CREATE TABLE IF NOT EXISTS accounts (
    owner TEXT PRIMARY KEY,
    balance INTEGER NOT NULL DEFAULT 0
  )
]])

RegisterCommand('balance', function(source)
  local owner = GetPlayerIdentifiers(source)[1]
  DB.query('SELECT balance FROM accounts WHERE owner = ?', { owner }, function(err, rows)
    if err then return print('could not read the balance: ' .. err) end
    local balance = rows[1] and rows[1].balance or 0
    TriggerClientEvent('chat:message', source, 'bank', 'Balance: ' .. balance)
  end)
end)
```

**Calls do not block.** A call hands the statement to a database thread and returns at once. The answer arrives on
a later tick, and the callback then runs as its own thread, so it may call `Wait`. Inside it, `source` is what it
was where the call was made. `params` and `callback` are optional, and the callback may be given in place of
`params`. Statements run one at a time, in the order the calls were made, across all resources.

**Waiting for the answer.** In a thread, event handler, command, export or timeout, the `DB.await` functions do
the same work and return the answer instead of taking a callback:

```lua
CreateThread(function()
  local rows = DB.await.query('SELECT owner, balance FROM accounts ORDER BY balance DESC LIMIT ?', { 10 })
  for i, row in ipairs(rows) do
    print(i, row.owner, row.balance)
  end

  local ok, err = pcall(DB.await.execute, 'INSERT INTO accounts (owner) VALUES (?)', { 'ip:127.0.0.1' })
  if not ok then print('insert failed: ' .. err) end
end)
```

**Parameters.** Write `?` where a value goes and pass the values in a list, in order. Never build SQL by joining
strings with values from players: that is how SQL injection happens. One call runs one statement; text with two
statements separated by `;` is refused.

| Lua value | Bound as |
|---|---|
| `nil`, `DB.NULL` | `NULL` |
| Booleans | `1` and `0` (SQLite has no boolean type) |
| Integers | 64-bit integer |
| Floats | Floating-point number |
| Strings | Text, or a blob when the string is not valid UTF-8 |

Anything else (a table, a function) raises an error.

> [!IMPORTANT]
> Lua cannot see a `nil` at the end of a list: `{ 'Alice', nil }` is a list of one value. A statement that expects
> two then fails with "2 parameter(s) but 1 were given". Write `{ 'Alice', DB.NULL }`, or state the count with
> `{ 'Alice', nil, n = 2 }` (`table.pack` does this for you). A `nil` in the middle of the list is fine.

**Rows.** `rows` is a list; each row is a table keyed by column name. Integers, floats and text arrive as Lua
integers, floats and strings, and a blob arrives as a string. A column that is `NULL` is absent from its row
(`row.note == nil`). Give computed columns a name with `AS`, as in `SELECT COUNT(*) AS n`.

**`affected` and `insertId`.** `affected` is the number of rows the statement inserted, updated or deleted, `0` for
anything else. `insertId` is the row id of the most recent `INSERT` on the database, so read it only in the result
of an `INSERT`.

**Transactions.** The function you pass receives `tx` and lists statements with `tx.query` and `tx.execute`. It
runs immediately and only records them: no result is available inside it. The statements then run in order as one
transaction. If one fails, none of them takes effect, and `err` names the statement that failed.

```lua
DB.transaction(function(tx)
  tx.execute('UPDATE accounts SET balance = balance - ? WHERE owner = ?', { 50, from })
  tx.execute('UPDATE accounts SET balance = balance + ? WHERE owner = ?', { 50, to })
  tx.query('SELECT owner, balance FROM accounts WHERE owner IN (?, ?)', { from, to })
end, function(err, results)
  if err then return print('transfer failed: ' .. err) end
  -- results[1] and results[2] are { affected, insertId }; results[3] is a list of rows.
end)
```

A `CHECK (balance >= 0)` constraint on the column makes the transfer above fail, and leave both accounts alone,
when the sender cannot pay. Do not send `BEGIN` and `COMMIT` as separate calls: a transaction left open by one call
is rolled back when that call ends.

**Errors.** There are two kinds:

- A statement that fails (bad SQL, a broken constraint, a limit below) reports through `err`, a string. `rows` or
  `result` is then `nil`. The `DB.await` functions raise it instead. If the call had no callback, the error is
  logged.
- A call that could not be queued raises an error where it is made: wrong argument types, no database
  (`DB.ready()` is `false`), or too many calls of this resource still waiting for their answer.

**Limits.** They protect the server from one resource. The operator can change them in
[`server.cfg`](configuration.md#database).

| Limit | Default | What happens beyond it |
|---|---|---|
| Calls of one resource waiting for an answer | 64 | The next call raises an error |
| Time one call may run (a transaction counts as one call) | 5 seconds | It is stopped and fails with "timed out" |
| Rows one call may return | 10,000 | The call fails. Use `LIMIT`, or `DB.execute` when you do not need the rows |
| Row data one call may return | 8 MiB | The call fails |
| Statements in one transaction | 1,000 | The call raises an error |

**What to know before relying on it:**

- **All resources share one database.** There are no per-resource namespaces or permissions: any resource can read
  and change any table. Prefix your table names with your resource's name, and only run resources you trust.
- A resource that stops gets no more answers. Statements it already sent still run.
- Statements cannot reach other files: `ATTACH DATABASE`, `VACUUM INTO` and `load_extension` are refused.
- Nothing is migrated for you. Create and change your tables with your own `CREATE TABLE IF NOT EXISTS` and
  `ALTER TABLE` statements.
- SQLite is the only database supported. There is no MySQL or MariaDB driver.

## Utilities

| Function | Avail. | Description |
|---|:-:|---|
| `GetCurrentResourceName()` | S C | Name of the resource the script belongs to |
| `IsDuplicityVersion()` | S C | `true` on the server, `false` on the client. Useful in shared scripts |
| `IS_SERVER`, `IS_CLIENT` (globals) | S C | The same information as booleans |
| `GetGameTimer()` | S C | Milliseconds since the server started (server) or since this client connected (client) |
| `GetResourceState(name)` | S | `'started'`, `'stopped'` (found on disk, not running) or `'missing'` |
| `GetNumResources()` | S | Number of running resources |
| `GetHostName()` | S | The server's name (`sv_hostname`) |
| `json.encode(value)` | S C | Serialise a Lua value to a JSON string |
| `json.decode(str)` | S C | Parse a JSON string into a Lua value |
| `vector3(x, y, z)` | S C | Create a 3D vector |
| `print(...)` | S C | Write to the console, prefixed with the resource name |

```lua
if IsDuplicityVersion() then
  print('running on the server, in ' .. GetCurrentResourceName())
end

local text = json.encode({ name = 'Alice', level = 3 })
local data = json.decode(text)

local spawn = vector3(0.0, 0.0, 72.0)
print(spawn.x, spawn.y, spawn.z)
```

A `vector3` has the fields `x`, `y` and `z` and supports `+` and `-` with another vector, `*` and `/` with a number,
unary minus, `==`, and `#v` for its length:

```lua
local distance = #(vector3(10.0, 0.0, 0.0) - vector3(4.0, 8.0, 0.0)) -- 10.0
```

`json.encode` raises an error for values JSON cannot hold (functions, userdata, threads), for tables that contain
themselves, and for tables nested more than 64 levels deep. `json.decode` raises an error for invalid JSON.

## Values that cross a boundary

Each resource has its own Lua state, so a value is never shared between resources: it is converted to JSON and
rebuilt on the other side. This applies to:

- arguments of `TriggerEvent`, `TriggerClientEvent` and `TriggerServerEvent`;
- arguments and the result of an export call.

It applies even when the handler is in the same resource as the caller. The rules:

| Lua value | Arrives as |
|---|---|
| `nil`, booleans, strings | The same value |
| Integers | The same integer (the full 64-bit range) |
| Floats | The same float. NaN and infinities become `nil` |
| A table whose keys are exactly `1..n` | A list with the same items |
| Any other table | A table with the same entries. Integer keys stay integers, and so do string keys that are a whole number in text form (`"7"` arrives as `7`). Float and boolean keys arrive as strings |
| Functions, userdata, threads | `nil` |

What follows from that:

- An export cannot return a function, and a function cannot be passed to another resource in an event. The only
  functions that arrive in an event are the ones the server passes to `playerConnecting`.
- Metatables are not kept. A `vector3` arrives as a plain table with `x`, `y` and `z`.
- The receiver gets a copy. Changing a table you received does not change the sender's table.
- A table that contains itself, or is nested more than 64 levels deep, cannot be sent: the triggering call raises an
  error.
- Strings must be valid UTF-8 to arrive unchanged; other bytes are replaced.

## Sandbox

Scripts run in a real Lua 5.4 interpreter with a reduced standard library:

- available: the base functions, `coroutine`, `table`, `string`, `utf8`, `math`
- `os` has only `os.time`, `os.clock`, `os.date` and `os.difftime`
- `debug` has only `debug.traceback`
- no `io` library, no `os.execute`, no filesystem access from scripts. Server scripts store data through
  [`DB`](#database-server), where the server does the file access for them
- no `package` library: `require` raises an error, and `dofile` and `loadfile` do not exist. Split a resource into
  several files by listing them in its [manifest](resources.md)
- `load` accepts Lua source text only, not precompiled bytecode
- no loading of native code

A resource talks to the outside world only through the API on this page.

## Limits to know about

- **Watchdog.** A script that executes more than 50,000,000 Lua VM instructions without yielding is stopped with an
  "exceeded instruction limit" error. The error is logged with a traceback and the server keeps running. The budget
  applies separately to each thread, event handler, command, export call and timeout, and starts again every time
  one of them resumes after a `Wait`. Only that thread or handler is stopped; the resource stays started, and its
  other threads and handlers keep working. `pcall` cannot catch the error. While a script is using up its budget,
  nothing else on the server runs.
- **What the watchdog does not cover.** It counts Lua VM instructions only. A single long call into a built-in
  function, such as `string.find` with a pathological pattern on a long string, is not interrupted. There is also no
  memory limit: a script can allocate until the process runs out of memory.
- `Wait` only works in threads, event handlers, commands, exports and timeouts. It raises an error at the top level
  of a script file, and it does not sleep inside a coroutine a script creates itself.
- An export that calls `Wait` returns nothing (`nil`) to its caller; it finishes later on its own.
- Values passed between resources and over the network are copied through JSON, as described
  [above](#values-that-cross-a-boundary).
- Command names are case-sensitive.

## Changes in 0.4

- **Natives are called by id.** `InvokeNative(id, signature, ...)` replaces calling by name. `Natives`,
  `GetNativeInfo`, `InvokeNativeRaw`, `GetModelKey`, `GetModelName` and `GetModelKind` are gone, with the table
  they read. See [natives.md](natives.md#changes-in-04).

## Changes in 0.3

- **Game natives on the client** and `GetHashKey`.
- **Protocol version 2.** A 0.2 client cannot join a 0.3 server, or the other way round. Scripts are not affected.

## Changes since 0.1

SixM 0.1 ran scripts on a Lua 5.3 VM written in JavaScript. Since 0.2 the server and client are written in Rust and
embed the reference Lua 5.4 interpreter. The API functions are the same, and existing resources run unchanged unless
they relied on one of these:

- **Lua 5.4 instead of 5.3.** Mostly additions, such as `<const>` and `<close>` variables. The Lua 5.4 manual lists
  the few incompatibilities with 5.3.
- **Integers are 64-bit.** The 0.1 limit of 32-bit integers is gone.
- **There is a watchdog.** In 0.1 a script that looped without calling `Wait` blocked the server for good. Now it is
  stopped, subject to the caveats above.
- **Values between resources go through JSON.** Functions, userdata and non-finite numbers arrive as `nil` in events
  and export calls, as described above.
