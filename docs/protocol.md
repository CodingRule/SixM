# Wire protocol

This document describes protocol version **6**, as implemented in
[`crates/sixm-protocol/src/lib.rs`](../crates/sixm-protocol/src/lib.rs). That file is the source of truth; if the two
disagree, the code wins and this page has a bug. The server-side rules (timeouts, rate limits, close codes) are in
[`crates/sixm-server/src/core.rs`](../crates/sixm-server/src/core.rs).

Version 2 (SixM 0.3) widened `model` from 32 to 64 bits, because GTA VI identifies models by 64-bit keys. Nothing
else changed. Version 1 clients (SixM 0.1 and 0.2) are refused with a `reject` that says so.

> [!WARNING]
> SixM is pre-alpha. The protocol is not stable and will change without a compatibility period.

## Transport

- One WebSocket connection per player, opened with an HTTP upgrade request for `/` or `/ws`.
- Default port **30120** (TCP). The same port serves the HTTP endpoints.
- The same port number on **UDP** carries datagrams beside the WebSocket, when the server offers it: the client's
  states and the server's snapshots, see [Datagrams](#datagrams). Everything else stays on the WebSocket.
- **Text frames** carry JSON control messages.
- **Binary frames** carry entity state. They are sent many times per second, so they are packed tightly.
- All multi-byte binary fields are **little-endian**.
- No TLS in the server itself. A client connects with `wss://` only when a TLS reverse proxy sits in front.

## Limits

| Constant | Value | Meaning |
|---|---|---|
| `PROTOCOL_VERSION` | `6` | Sent by the client in `hello` |
| `DEFAULT_PORT` | `30120` | |
| `MAX_NAME_LENGTH` | `32` | Player names are cut to this many characters |
| `MAX_EVENT_NAME_LENGTH` | `128` | Maximum event name length, in UTF-16 code units. An empty name is invalid too |
| `MAX_JSON_FRAME` | `262144` (256 × 1024) | A JSON frame longer than this many bytes is not accepted |
| `COMMAND_EVENT` | `__sixm:command` | Reserved event name, see [Commands](#commands) |

The server also applies `MAX_JSON_FRAME` as the maximum size of any WebSocket message it reads. A client that sends
a larger one loses its connection.

## JSON control messages

Every control message is a JSON object with a string field `t` holding the message type. A frame that is not valid
JSON, is not an object, has no string `t`, has an unknown `t`, or exceeds `MAX_JSON_FRAME` is not a valid control
message.

```json
{ "t": "hello", "proto": 5, "name": "Alice", "build": "..." }
```

### Client → server

| `t` | Fields | Purpose |
|---|---|---|
| `hello` | `proto`, `name`, `build` (optional), `token` (optional) | First message. Announces the protocol version and player name |
| `event` | `name`, `args` (array, optional) | Trigger a net event on the server |
| `ping` | `ts` (number) | Latency probe. The server echoes `ts` back |
| `seat` | `vehicle`, `seat` | Sit in `seat` of shared entity `vehicle` (`0` is the driver's), or get out with `vehicle` `0`. Shares the event budget |
| `udp` | `ok` (boolean) | Whether binding the UDP side channel worked ([Datagrams](#datagrams)). With `true` the server sends snapshots in datagrams; with `false` it uses the WebSocket for the rest of the connection. Shares the event budget |

The server reads at most 64 characters of `build` and 4096 of `token`. `token` is carried through the handshake but
nothing uses it yet.

### Server → client

| `t` | Fields | Purpose |
|---|---|---|
| `welcome` | `id`, `name`, `serverName`, `tickRate`, `maxPlayers`, `players`, `resources`, `udp` (optional) | Handshake accepted |
| `reject` | `reason` | Handshake refused. The connection is closed after it |
| `join` | `id`, `name` | Another player joined |
| `leave` | `id`, `reason` | A player left |
| `pong` | `ts` | Reply to `ping`, echoing `ts` exactly as it was sent |
| `kick` | `reason` | The player is being removed. The connection is closed after it |
| `event` | `name`, `args`, `src` | Trigger a net event on the client. `src` is `0`, meaning the server |
| `own` | `id`, `epoch` | The client now simulates shared entity `id`. It starts from that entity's state in the next snapshot and reports it in `ENTITY_STATE` frames carrying `epoch` |
| `disown` | `id` | The client no longer simulates shared entity `id` |
| `seated` | `vehicle`, `seat` | Where this player sits now; `vehicle` `0` means nowhere. Sent after a granted `seat`, when a script seats or unseats the player, and when their vehicle goes away |
| `seat_refused` | `vehicle`, `seat`, `reason` | A `seat` request was refused: `"no such vehicle"`, `"no such seat"` (seats are 0 to 15), `"too far"` (further than `sv_entityReach`) or `"seat taken"` |

Fields of `welcome`:

| Field | Type | Meaning |
|---|---|---|
| `id` | integer | The player's id. Ids start at 1; a new player gets the lowest free one |
| `name` | string | The player's name as the server accepted it, after sanitising |
| `serverName` | string | The server's name |
| `tickRate` | integer | Snapshots per second |
| `maxPlayers` | integer | Number of player slots |
| `players` | `[{ id, name }]` | Everyone already connected, not including the receiver |
| `resources` | `[{ name, scripts: [{ file, code }] }]` | The client scripts of every started resource that has any, as source text |
| `udp` | `{ key }`, optional | Present when the server takes datagrams. `key` is 64 random bits as 16 hex digits, new for each connection: see [Datagrams](#datagrams) |

### Player names

Names supplied by clients are sanitised: Unicode control characters (`U+0000`–`U+001F` and `U+007F`–`U+009F`) are
removed, the result is trimmed, cut to `MAX_NAME_LENGTH` characters, and trimmed at the end again. The server
refuses a `hello` whose name is empty after sanitising.

### Handshake

1. The client opens the WebSocket and sends `hello` as its first frame. A connection that has not sent it within
   5 seconds is rejected.
2. The server answers `reject` when the first frame is not a `hello`, `proto` is not `6`, the name is empty after
   sanitising, the server is full, or a resource refuses the player in its `playerConnecting` handler. A resource
   may also defer the decision; an unanswered deferral is rejected after 10 seconds.
3. Otherwise the server answers `welcome`, sends `join` to the other players, and starts including the new player in
   snapshots once it has sent its first `STATE` frame.

The server closes a rejected connection with WebSocket close code `4001` and a kicked one with `4002`. A player
dropped for a timeout or for not reading its socket is cut off without a close handshake.

### Events

`event` carries a name and a JSON array of arguments. On the server an event is delivered only to resources that
registered its name with `RegisterNetEvent`, and the same holds on the client.

### Commands

A command line typed in a client that no client script handles is sent to the server as an `event` named
`__sixm:command` with the line as its only argument. The server ignores lines longer than 512 bytes, and runs the
command only if a resource registered it as unrestricted.

### Heartbeat and latency

- The server sends a WebSocket-level ping to every player every 5 seconds and measures the player's ping from the
  pong. A player from whom nothing has arrived for 15 seconds is dropped with the reason `timed out`.
- The JSON `ping` / `pong` pair lets the client measure its own round trip. The reference client sends one every
  2 seconds.

### What the server tolerates

| Behaviour | Consequence |
|---|---|
| More than 50 `event` or `ping` messages per second (bursts of up to 100) | An `event` over the limit gets the player kicked (`event rate limit`). A `ping` over the limit is not answered |
| More `STATE` frames per second than four times the tick rate | The extra frames are dropped silently |
| A malformed frame: invalid JSON, an unknown `t`, a bad event name, `args` that is not an array, a bad `ping`, a bad `STATE` frame | One strike. Five strikes get the player kicked (`too many malformed messages`). One strike is forgiven for every 10 seconds without a new one |
| Not reading from the socket until 16 MB are queued | The player is dropped. Snapshots are already skipped for a client with more than 1 MB queued |

## Binary frames

The first byte of a binary frame is its type.

| Type byte | Name | Direction | Content |
|---|---|---|---|
| `1` | `STATE` | client → server | The sending player's own state |
| `2` | `SNAPSHOT` | server → client | States of the entities relevant to that client |
| `3` | `ENTITY_STATE` | client → server | The state of a shared entity the sending client owns |
| `4` | `VOICE` | client → server | One frame of the sending player's encoded voice |
| `5` | `VOICE_FROM` | server → client | One frame of another player's voice, for those in voice range |

### EntityState (38 bytes)

Both frame types embed this structure. Offsets are relative to the start of the structure.

| Offset | Size | Type | Field | Notes |
|---:|---:|---|---|---|
| 0 | 4 | float32 | `x` | |
| 4 | 4 | float32 | `y` | |
| 8 | 4 | float32 | `z` | |
| 12 | 4 | float32 | `heading` | Degrees |
| 16 | 4 | float32 | `vx` | Velocity |
| 20 | 4 | float32 | `vy` | |
| 24 | 4 | float32 | `vz` | |
| 28 | 8 | uint64 | `model` | Model key (64-bit in GTA VI); `0` when unknown |
| 36 | 2 | uint16 | `flags` | `StateFlags` bitmask |

### StateFlags

| Bit | Value | Flag |
|---:|---:|---|
| 0 | `0x0001` | `IN_VEHICLE` |
| 1 | `0x0002` | `AIMING` |
| 2 | `0x0004` | `SHOOTING` |
| 3 | `0x0008` | `DEAD` |
| 4 | `0x0010` | `SPRINTING` |

Bits 5–15 are unused.

These flags are fields in the wire format. Nothing in SixM drives a game from them yet. Scripts read them with `GetPlayerFlags`
and name them with `PlayerFlags` ([scripting.md](scripting.md)).

### STATE frame (client → server), 43 bytes

| Offset | Size | Type | Field | Notes |
|---:|---:|---|---|---|
| 0 | 1 | uint8 | type | Always `1` |
| 1 | 4 | uint32 | `seq` | Sequence number chosen by the client |
| 5 | 4 | float32 | `x` | |
| 9 | 4 | float32 | `y` | |
| 13 | 4 | float32 | `z` | |
| 17 | 4 | float32 | `heading` | |
| 21 | 4 | float32 | `vx` | |
| 25 | 4 | float32 | `vy` | |
| 29 | 4 | float32 | `vz` | |
| 33 | 8 | uint64 | `model` | |
| 41 | 2 | uint16 | `flags` | |

The decoder returns nothing (the frame is treated as malformed) when:

- the frame is not exactly 43 bytes,
- the type byte is not `1`, or
- any of the seven floats is not finite (NaN or ±Infinity).

After a player's first accepted frame, the server ignores a frame whose `seq` is not newer than the last accepted
one. "Newer" is decided with wrap-around arithmetic: less than 2³¹ ahead of the last value, so the counter may wrap
from `0xFFFFFFFF` to `0`.

### SNAPSHOT frame (server → client)

Header:

| Offset | Size | Type | Field | Notes |
|---:|---:|---|---|---|
| 0 | 1 | uint8 | type | Always `2` |
| 1 | 4 | uint32 | `tick` | Server tick the snapshot was taken on (the low 32 bits of the tick counter) |
| 5 | 4 | uint32 | `base` | The tick of the snapshot this one is written against, or `0` for none |
| 9 | 2 | uint16 | `count` | Number of entries, N |

Followed by N entries, one after the other. An entry carries only the fields of the entity that changed since the
snapshot `base` names:

| Size | Type | Field | Present when |
|---:|---|---|---|
| 2 | uint16 | `id` (entity id) | Always |
| 1 | uint8 | `mask` | Always: which fields follow |
| 12 | float32 × 3 | `x`, `y`, `z` | bit 0 (`0x01`) of `mask` |
| 4 | float32 | `heading` | bit 1 (`0x02`) |
| 12 | float32 × 3 | `vx`, `vy`, `vz` | bit 2 (`0x04`) |
| 8 | uint64 | `model` | bit 3 (`0x08`) |
| 2 | uint16 | `flags` | bit 4 (`0x10`) |
| 3 | uint16, uint8 | `vehicle`, `seat`: the vehicle the player sits in (`0`: none) and the seat in it | bit 5 (`0x20`) |

The fields that are present follow the mask in this order. A field that is left out keeps the value the client got
for that entity in the base snapshot. So an entity that has not changed is 3 bytes, and a full entry is 44.

- An entity that was not in the base snapshot has every bit set (`0x3F`): the client has nothing to start from.
- `vehicle` and `seat` are the server's: they come from the seats it gave (`seat` below), never from a `STATE`
  frame.
- The base is a snapshot the client is known to have. Over the WebSocket, which loses nothing, that is the previous
  snapshot sent. Over UDP it is the newest one the client acknowledged ([Datagrams](#datagrams)), so a lost datagram
  costs bytes in the next snapshot rather than a stall. Both sides keep their last 32 snapshots (`HISTORY_LENGTH`).
- A client decodes each snapshot against the one `base` names, or against nothing for `0`. It drops a snapshot whose
  base it no longer has, and one that is not newer than the last it applied (a late datagram).
- Fields are compared bit for bit, so a value that changes even slightly is sent, exactly as it is.

After the players come the **shared entities** (vehicles, see [vehicles.md](vehicles.md)): a `uint16` count, M, then
M entries with the same scheme. Entity ids are their own space: player 3 and entity 3 are different things.

| Size | Type | Field | Present when |
|---:|---|---|---|
| 2 | uint16 | `id` (entity id) | Always |
| 1 | uint8 | `mask` | Always: which fields follow |
| 12 | float32 × 3 | `x`, `y`, `z` | bit 0 (`0x01`) |
| 12 | float32 × 3 | `yaw`, `pitch`, `roll`, degrees | bit 1 (`0x02`) |
| 12 | float32 × 3 | `vx`, `vy`, `vz` | bit 2 (`0x04`) |
| 12 | float32 × 3 | `wx`, `wy`, `wz`, angular velocity in degrees per second | bit 3 (`0x08`) |
| 8 | uint64 | `model` | bit 4 (`0x10`) |
| 2 | uint16 | `owner`: the player who simulates it, `0` for the server | bit 5 (`0x20`) |
| 2 | uint16 | `flags` | bit 6 (`0x40`) |

A full entity entry (`0x7F`) is 67 bytes. Today every entity is owned by the server and does not move unless a
script moves it, so after the first snapshot an entity costs 3 bytes a tick.

A snapshot is malformed when it is shorter than 7 bytes, the type byte is not `2`, an entry is cut short, a mask
has a bit set that its part does not use, an entry leaves fields out for an id the client has no state for, the
same id appears twice in one part, a float is not finite, the entities count is missing, or bytes are left over
after the last entry.

A snapshot holds only the entities relevant to the receiving client:

- It never contains the receiver itself.
- It contains only players who have sent at least one `STATE` frame.
- Shared entities are culled by distance like players.
- The server culls by distance, so players further away than the stream distance are left out. A receiver that has
  not reported a position yet gets no one while culling is on.
- A player that was in the previous snapshot and is missing from this one has gone out of range (or left); the
  client should stop showing it. If it comes back, it is sent in full again.
- The server sends nothing on a tick where the snapshot would be empty and the previous one was empty too.

### VOICE frame (client → server), 3 + N bytes

| Offset | Size | Field |
|---|---|---|
| 0 | 1 | type, `4` |
| 1 | 2 | `seq`, u16: counts this player's voice frames and wraps |
| 3 | N | encoded audio, 1 to 1024 bytes |

### VOICE_FROM frame (server → client), 5 + N bytes

| Offset | Size | Field |
|---|---|---|
| 0 | 1 | type, `5` |
| 1 | 2 | `speaker`, u16: the id of the player speaking |
| 3 | 2 | `seq`, u16, as the speaker sent it |
| 5 | N | the audio, as the speaker sent it |

- A `welcome` carries `voiceRange` (metres) when the server relays voice. Without it a client must send no
  `VOICE` frames: a server from before voice counts each one as a malformed frame.
- The server does not decode the audio. Every client of a server has to agree on the encoding; SixM does not
  fix one yet, and ships no code that records, encodes or plays sound.
- A frame goes to the players within `voiceRange` of the speaker, measured between the positions both last
  reported. A speaker or listener who has not reported a position is in range of nobody.
- 60 `VOICE` frames a second are accepted, bursts to 120; the rest are dropped. A listener with more than
  1 MB queued misses frames instead of hearing them late.
- An empty or oversized `VOICE` frame is a strike. With voice turned off (`sv_voicedistance 0`) the server
  ignores `VOICE` frames.
- A client that does not know `VOICE_FROM` ignores it, so voice did not change the protocol version.

### Worked example

The first snapshot with player 3 in it, and no shared entity in range, carries every field of the player, then an
empty entities part: 11 + 44 + 2 = 57 bytes:

```
02              type = SNAPSHOT
2A 00 00 00     tick = 42
00 00 00 00     base = none
01 00           count = 1
03 00           id = 3
3F              mask = every field
00 00 C8 42     x = 100.0
00 00 48 43     y = 200.0
00 00 F0 41     z = 30.0
00 00 B4 42     heading = 90.0
00 00 00 00     vx = 0
00 00 00 00     vy = 0
00 00 00 00     vz = 0
00 00 00 00 00 00 00 00     model = 0
10 00           flags = SPRINTING
00 00 00        vehicle = 0, seat = 0
00 00           entities: count = 0
```

If player 3 then only moves along x, the next snapshot is 11 + 15 + 2 = 28 bytes:

```
02              type = SNAPSHOT
2B 00 00 00     tick = 43
2A 00 00 00     base = 42
01 00           count = 1
03 00           id = 3
01              mask = position
9A 99 C8 42     x = 100.3
00 00 48 43     y = 200.0
00 00 F0 41     z = 30.0
00 00           entities: count = 0
```

### ENTITY_STATE frame (client → server), 63 bytes

Only the owner of a shared entity sends it, when the entity changes and at least once a second.

| Offset | Size | Type | Field | Notes |
|---:|---:|---|---|---|
| 0 | 1 | uint8 | type | Always `3` |
| 1 | 2 | uint16 | `id` | Entity id |
| 3 | 2 | uint16 | `epoch` | The one the server gave in `own` |
| 5 | 48 | float32 × 12 | `x` `y` `z`, `yaw` `pitch` `roll`, `vx` `vy` `vz`, `wx` `wy` `wz` | As in a snapshot entry |
| 53 | 8 | uint64 | `model` | |
| 61 | 2 | uint16 | `flags` | |

The owner field is not sent: the server knows it. The server:

- **drops the frame without a word** when the entity does not exist, the sender is not its owner, or `epoch` is not
  the current one: after a handover, frames from the old owner may still be on their way;
- **refuses it, as a strike,** when the entity moved further than `sv_maxEntitySpeed` allows since its last state
  (with a metre of slack), or further than the stream distance in one step;
- treats a frame that is not 63 bytes, or holds a number that is not finite, as malformed.

Who owns what, and when it changes hands, is described in [vehicles.md](vehicles.md#ownership). A new owner that has
not reported within 2 seconds loses the entity and is not given it again for 10 seconds.

## Datagrams

A server with UDP on (`sv_udp`, the default) takes datagrams on its TCP endpoint's address and port, and says so in
`welcome` with a key. Why the transport is split this way, and the choices behind it, are in
[transport.md](transport.md). Every datagram starts with that key (8 bytes, little-endian) and a type byte:

| Type | Direction | Then | Size |
|---|---|---|---|
| `0x10` bind | client → server | zeros | 64 bytes in all |
| `0x11` bind ack | server → client | nothing | 9 |
| `0x13` data | client → server | `seq` uint32, `ack` uint32, then one `STATE` or `ENTITY_STATE` frame, or nothing | 17 + frame |
| `0x02` (`SNAPSHOT`) | server → client | the rest of one snapshot frame | 8 + frame |
| `0x12` piece | server → client | `tick` uint32, piece uint8, count uint8, then up to 1185 bytes of a snapshot frame | at most 1200 |

1. The client sends a bind from its UDP socket every 250 ms until it gets a bind ack, for at most 3 seconds. Then it
   sends `{ "t": "udp", "ok": true }` on the WebSocket, or `ok: false` and stays on the WebSocket.
2. The server binds the player to the bind's source address and answers it. It answers nothing else, and nothing to
   an unknown key, so the port cannot be used to reflect traffic. Binds closer together than 100 ms are dropped.
3. While bound, the client binds again every 5 seconds, which keeps a NAT mapping open; a player moves to a new
   address only through a bind. A rebind unanswered for 3 seconds ends UDP for the connection (`ok: false`).
4. From a bound client the server takes data datagrams from its address only, and only with a `seq` newer than the
   last one (serial-number order). `ack` is the tick of the newest snapshot the client applied; a client with nothing
   else to send sends a data datagram with no frame when it applied a new snapshot.
5. Over UDP nobody sends a lost state again, so the client repeats its state every tick for 0.5 s after a change, and
   sends it once a second when it does not change. Owned entities are repeated the same way.
6. A snapshot over 1192 bytes is split into pieces. The client puts them back together and drops a snapshot that
   misses one. One that would need more than 32 pieces goes on the WebSocket.

The frames inside are the ones above and go through the same checks. Datagrams are not encrypted; a client that
connects with `wss://` does not use UDP unless asked to.

### What it costs

`sixm-client --bots 200 --spread 50` against a local server (`sv_tickrate 20`), each bot sent the other 199:

| | Per bot |
|---|---:|
| Protocol 2, every field every tick | 159.5 kB/s |
| Protocol 3, bots turning and walking every tick (position, heading and velocity change) | 117.8 kB/s |
| Protocol 3, a player standing still | 3 bytes a tick instead of 40 |

The bots are a worst case: they change direction every tick. A crowd that stands, or walks straight, costs less.

## Typical session

```mermaid
sequenceDiagram
  participant C as Client
  participant S as Server
  C->>S: hello { proto, name, build }
  alt accepted
    S->>C: welcome { id, name, serverName, tickRate, maxPlayers, players, resources }
  else refused
    S->>C: reject { reason }
  end
  loop while connected
    C->>S: STATE (binary)
    S->>C: SNAPSHOT (binary)
    C->>S: ping { ts }
    S->>C: pong { ts }
  end
  C->>S: event { name, args }
  S->>C: event { name, args, src }
  S->>C: join / leave / kick
```

The rates and ordering in the loop are decided by the server and client implementations, not by the wire format.
The reference client sends a `STATE` frame at most once per tick, and only when its state changed.
