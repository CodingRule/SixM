# Vehicles and entity ownership

> [!NOTE]
> This is a design note for [#24](https://github.com/CodingRule/SixM/issues/24). **All four steps are
> implemented**: server scripts make vehicles, snapshots carry them to the players near them, one player at a time
> owns and moves each, players take seats (protocol 5, [scripting.md](scripting.md#vehicles)), and a host program
> drives them through the C interface ([embedding.md](embedding.md#vehicles)). None of it has run inside a game:
> SixM has no in-game host yet.

SixM synchronises one thing today: each player's own state, sent by that player. A world also has vehicles, and
later objects and non-player characters. Each of these needs:

- an **owner**, the one client that simulates it and reports its state;
- a way to **hand ownership over** when that client leaves, drives off or goes out of range;
- a place in the **snapshot**, so the other clients see it.

Vehicles come first, because players sit in them and drive them. What follows applies to any shared entity unless it
says otherwise.

## Goals and limits

- **One simulator per entity at any time.** Two clients both simulating the same vehicle is what makes cars jitter,
  teleport or fight each other. The server decides who simulates, and discards anyone else's reports.
- **The server has no game.** It cannot run physics, so it cannot know where a car should be. It can check what is
  cheap to check: who may report, how fast something moves, how many entities a player makes. The rest is trusted to
  the owner, and scripts can add their own checks.
- **Works in the headless client.** Bots must be able to create, drive and hand over vehicles, so that all of this
  is testable without a game, like everything else in SixM.
- Not in scope here: physics on the server, collisions between owners, destruction and damage models, and trailers
  or vehicles attached to others.

## Entity ids

Players keep their 16-bit slot ids (1 to `maxPlayers`). **Other entities get their own 16-bit id space**, separate
from players:

- Player ids are slots: reused lowest-first, bounded by `maxPlayers`, and scripts already treat them as "a
  player". Mixing vehicles in would make `GetPlayers` and every player id check wrong.
- Entities come and go much more often than players. Their ids are handed out increasing and wrap after 65,535,
  skipping ids still in use, so a recently removed id is not reused at once. A client that still had a state for an
  id must not confuse a new vehicle with the old one.
- The wire says which space an id is in by where it appears (the players part of a snapshot or the entities part),
  not by a tag on every entry.

An entity id means the same thing on the server and on every client. Each client maps it to its own local
reference: in a game, references are 16 bytes and local to one client ([natives.md](natives.md)), so they are never
sent.

## Ownership

Every entity has exactly one of:

- **A player owner**, who simulates it and sends its state.
- **The server**, for an entity nobody simulates: just created by a script, or parked with no player near. The
  server keeps its last state and sends it as is. It does not move.

### Who becomes the owner

| Moment | New owner |
|---|---|
| A script creates the entity | The server. It is handed to a player by the rules below on the next tick |
| A player takes the driver's seat | That player, if no one else is in the driver's seat and they are within reach (a few metres, `sv_entityReach`) |
| The owner leaves or is dropped | The nearest player that has the entity in streaming range; otherwise the server |
| The owner goes far from it (more than half the stream distance) while nobody drives it | The nearest player in range, if one is clearly nearer (say, by 10 m) than the owner; otherwise it stays |
| Nobody is in range of a server-owned entity | Nobody: it stays with the server, parked |
| A script sets it | Whoever the script names (`SetEntityOwner`) |
| The owner or the entity changes routing bucket | The server; then the rules above, among the players in the entity's bucket |

Only players in the entity's routing bucket count in any of these rules, and only they can sit in it
([scripting.md](scripting.md#routing-buckets-server)).

The driver rule wins over the distance rules, so the car a player drives is always theirs. The margin in the
distance rule keeps ownership from bouncing between two players standing at the same distance.

### Handing over

A handover must never leave two clients simulating, even for a tick. Each entity carries an **ownership epoch**, a
16-bit counter the server increases every time the owner changes.

1. The server picks the new owner and increases the epoch.
2. It tells the new owner with a control message, `own { id, epoch }`, and the old one with `disown { id }`. The
   entity's latest state goes in the snapshot as usual.
3. The new owner starts simulating from that state and sends `ENTITY_STATE` frames carrying the new epoch.
4. The server **drops any entity state whose epoch is not the current one**. Late frames from the old owner, already
   on their way, are ignored rather than fighting the new one.

If the new owner sends nothing within a short time (say 2 s), the server takes the entity back and tries the next
candidate. A player who never reports cannot freeze a car for everyone.

## A player in a vehicle

A player in a vehicle has two more fields:

| Field | Size | Meaning |
|---|---:|---|
| `vehicle` | 2 bytes | Entity id of the vehicle the player is in, `0` for none |
| `seat` | 1 byte | Seat index: `0` is the driver's seat, then the others in the vehicle's own order |

As built, they are not in `STATE`. A client asks for a seat with a control message (`seat`), the server answers
`seated` or `seat_refused`, and snapshots carry each player's `vehicle` and `seat` as the server gave them. The
server, not a field a client fills in, decides who sits where.

- The `IN_VEHICLE` flag stays as it is, and is set whenever `vehicle` is not `0`.
- The player's own `x`, `y`, `z` are still sent, and are where the player is. They are not made relative to the
  vehicle. Other clients put the player in the seat and ignore the position while `vehicle` is set. Scripts that
  read `GetPlayerCoords` keep working.
- With delta snapshots ([#18](https://github.com/CodingRule/SixM/issues/18)), a passenger's position is sent every
  tick, like the vehicle's. Leaving the passenger's position out while seated would save a few bytes; that is an
  option, not part of the first version.
- The server checks a seat claim: the vehicle exists, is within reach, and nobody else is in that seat. A refused
  claim is answered so the client can put the player back out.

## What the server checks

The server cannot simulate, but it can refuse what is clearly wrong and tell scripts about it:

- **Only the owner, with the current epoch, may update an entity.**
- **Speed.** A state that moved further than `sv_maxEntitySpeed` allows since the last one is refused. The default
  is high enough for anything a game is likely to have, and a server can set it lower. Refusing a few frames costs
  nothing: the next good one is accepted.
- **Jumps.** Moving further than the stream distance in one step is refused unless a script moved the entity itself
  (`SetEntityCoords`).
- **Creation.** Clients do not create shared entities in the first version; scripts do. If client creation comes
  later, it gets a per-player limit, a rate limit, and an `entityCreating` event a script can refuse, like
  `playerConnecting`.
- **Seats**, as above.

Each refusal counts as a strike against the player, like a malformed frame does today, so a client that keeps
sending impossible states is eventually kicked. Scripts get an event (`entityStateRefused`) to log or act on it.

## The snapshot

After the player entries, a snapshot carries the entities in range of the receiver, with the same delta scheme as
players: a mask of the fields that changed since the previous snapshot sent to that client, then those fields.

| Field | Size | Notes |
|---|---:|---|
| `id` | 2 | Entity id |
| `mask` | 1 | Which fields follow |
| position | 12 | `x`, `y`, `z` |
| rotation | 12 | yaw, pitch and roll, in degrees. Unlike a walking player, a car tilts and rolls |
| velocity | 12 | |
| angular velocity | 12 | Lets non-owners turn the vehicle smoothly between snapshots |
| model | 8 | Model key, `0` for unknown |
| owner | 2 | Player id, `0` for the server. Lets a client know whether it is the simulator |
| state flags | 2 | Engine running, lights and the like: a short shared list, as `StateFlags` is for players |

Entities follow the same culling as players: out of range, they leave the snapshot, and the client removes them
from its world. The owner is never culled from its own entities, even past the stream distance, while it still
owns them.

## Wire changes

All of this is one protocol version bump:

- A binary frame `ENTITY_STATE` (client → server, type `3`): `epoch`, `id`, then a full entity state. Only owners
  send it.
- `STATE` gains `vehicle` and `seat`.
- `SNAPSHOT` gains the entities part after the players part: an entity count, then the entries above.
- Control messages: `own { id, epoch }` and `disown { id }` from the server, and `seat { vehicle, seat }` from the
  client, answered with `seat_refused { vehicle, seat, reason }` when refused.

## Scripts

Server side, a first set:

| Function | Does |
|---|---|
| `CreateVehicle(model, x, y, z, heading)` | Makes a server-owned vehicle and returns its entity id |
| `DeleteEntity(id)` | Removes it for everyone |
| `GetEntityCoords(id)`, `GetEntityRotation(id)`, `GetEntityVelocity(id)` | Its last known state |
| `SetEntityCoords(id, x, y, z)` | Moves it, as a jump the speed check allows, and tells the owner |
| `GetEntityOwner(id)`, `SetEntityOwner(id, player)` | Who simulates it; `0` is the server |
| `GetVehiclePlayerIsIn(player)` | The vehicle id, or `nil` |
| `GetVehicleOccupants(id)` | `{ [seat] = player }` |

Events: `entityCreated`, `entityRemoved`, `entityOwnerChanged (id, from, to)`, `playerEnteredVehicle (player, id,
seat)`, `playerLeftVehicle`, `entityStateRefused (id, player, reason)`.

Client side, scripts read the entities in range (`GetEntities`, `GetEntityCoords`, ...) and know which ones they
own. In the headless client, an owned entity moves with simple kinematics, so bots can drive.

## In a game

A program embedding the client ([embedding.md](embedding.md)) would get:

- callbacks when an entity enters range (`entity_spawned`, with id, model and state), changes, and leaves;
- `sixm_client_set_entity_state(client, id, state)` for the entities it owns, called every frame like
  `sixm_client_set_state`;
- `own` and `disown` as callbacks, so the host knows when to start or stop driving its local copy from the
  network.

The host keeps the map from entity ids to its own local references. Non-owned entities are placed from snapshots,
smoothed the same way remote players are ([#7](https://github.com/CodingRule/SixM/issues/7)).

## Steps

Each is its own issue and pull request, testable with the headless client:

1. **Server entities, no owners.** `CreateVehicle` and `DeleteEntity` from server scripts; entities in the
   snapshot; the headless client lists them. Nothing moves. **Done.**
2. **Ownership.** `ENTITY_STATE`, epochs, `own` and `disown`, and the handover rules, with bots taking cars and
   leaving. The speed and jump checks. **Done.**
3. **Seats.** `vehicle` and `seat` in `STATE`, seat claims, the occupant functions and events. **Done**, with the
   seat in control messages rather than in `STATE` (see above).
4. **Embedding.** The C interface additions and their callbacks. **Done**, without an ABI change: the callbacks
   go at the end of `sixm_callbacks`, which a host built before them may pass shorter, and a player's vehicle and
   seat use reserved bytes of `sixm_player`.

## Questions still open

- **Rotation:** yaw, pitch and roll in degrees are easy to read and to write by hand, but they have gimbal problems.
  A quaternion (16 bytes, or 7 to 8 packed) is more robust. Which one does a game host find easier to hand over?
- **Reach and margins:** the reach for taking the driver's seat, and the distance margin for handovers, are guesses
  until someone drives with real latency. Should they be settings from the start?
- **Pushing parked cars:** settled by the rules above. A vehicle nobody drives goes to the nearest player in range,
  so whoever is close enough to bump it is already simulating it.
- **Two owners fighting over a collision** (two players' cars hitting each other) is left to the clients. Good
  enough for a first version?
