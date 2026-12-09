# Game natives

A native is a function of the game that scripts can call. Client-side Lua can call natives when the SixM client
runs inside the game and the program hosting it allows that.

> [!IMPORTANT]
> Native calls have been tested against a stand-in for the game, never in the game itself. SixM has no in-game
> host of its own yet. See [game-integration.md](game-integration.md).

## SixM has no table of natives

SixM does not ship names, signatures or ids of the game's natives, and it does not ship model names or keys.
Everything in SixM is SixM's own; nothing is taken from another GTA VI project's research.

So a script names a native by its **id**, a 64-bit number, and **writes the signature itself**. SixM passes the
id through unchanged. What an id means is between the scripts and the host program that makes the call.

## Where natives work

| Where the script runs | Native calls |
|---|---|
| Server | None. The server has no game. `GetHashKey` works, because it only computes |
| Headless client (`sixm-client`) and the launcher | The functions exist. `IsGameAttached()` is `false` and a call raises an error saying no game is attached |
| Client embedded in a game ([embedding.md](embedding.md)) | Calls go to the game through the host program, if the host turned native calls on |

Write client scripts so they run in both kinds of client:

```lua
if IsGameAttached() then
  InvokeNative(SET_CLOCK, { args = { 'int32', 'int32', 'int32' } }, 12, 0, 0)
end
```

## Calling a native

```lua
local LOCAL_PLAYER = 0x1111111111111111   -- ids are examples, not real ones
local POSITION_OF  = 0x2222222222222222

local ped = InvokeNative(LOCAL_PLAYER, { returns = 'entity' })
local pos = InvokeNative(POSITION_OF, { args = { 'entity', 'bool' }, returns = 'vector3' }, ped, true)
print(pos.x, pos.y, pos.z)
```

| Function | Avail. | Description |
|---|:-:|---|
| `IsGameAttached()` | C | Whether a game is behind this client |
| `InvokeNative(id, signature, ...)` | C | Call a native. `id` is an integer or a `'0x...'` string. `signature` is a table: `args`, a list of type names (optional), and `returns`, a type name (optional, `void` when left out) |
| `DoesNativeExist(id)` | C | `true` when a game is attached, native calls are on, and the host says the running game build has this id |
| `GetHashKey(text)` | S C | The 32-bit name hash GTA scripts use (case-insensitive) |

## Types

SixM checks every argument against the signature the script wrote before the host sees the call. A value of the
wrong kind is a script error. Nothing is guessed.

| Type name | Pass | Returned as |
|---|---|---|
| `int32` (also `int`, `int8`, `uint8`, `int16`, `uint16`, `uint32`) | An integer. A whole float (`5.0`) is accepted | Integer |
| `bool` | `true` or `false` (`0` and `1` are accepted) | Boolean |
| `float` | A number | Number |
| `hash` | An integer, or a string, which is hashed with `GetHashKey` | Integer |
| `int64` (also `uint64`, `any`) | An integer | Integer |
| `entity` (also `ped`, `vehicle`, `object`, `guid`) | An entity value a native returned, or `nil` for "no entity" | Entity value |
| `vector3` | A `vector3` (any table with numeric `x`, `y` and `z`) | `vector3` |
| `string` | A string without NUL bytes | Cannot be returned |
| `void` | Only as `returns` | Nothing |
| `pointer` | **Cannot be passed.** | |

**Entities.** An entity is a 16-byte reference, and in Lua it is a table with two integer fields, `lo` and `hi`.
Treat it as opaque: get it from one native and hand it to another. Two entity values are equal with `==` when
they refer to the same entity, and `tostring` prints the reference. Entity values mean something only on the
client that got them; do not send one to the server or to another player.

## What protects the player

- **Native calls are off unless the host turns them on** (`allow_natives`). A server sends the client its scripts,
  and a script writes its own signatures: a wrong one can crash the game. A host should turn this on only for
  servers the player chose to trust.
- **The host has the last word.** Every call goes through the host's callback, which may refuse it.
- **SixM cannot tell what an id does.** It has no table, so it cannot refuse natives that reach the game's own
  online services. That is the host's job: a host must refuse ids it does not know and anything that goes online.
- A wrong argument count or type never reaches the host.

## For hosts: how arguments reach the game

A native takes and returns 8-byte cells. SixM packs the arguments and the host passes the cells on unchanged:

| Type | Cells |
|---|---|
| `int32`, `bool`, `hash` | One. The value sits in the low 32 bits |
| `int64` | One |
| `float` | One, with the float's 32 bits in the low half |
| Entity reference | Two: `lo`, then `hi` |
| `vector3` | Two: `x` in the low half of the first and `y` in the high half, then `z` |
| `string` | One: a pointer to NUL-terminated text that stays valid for the call |

A return value uses the same layouts: 0, 1 or 2 cells.

## Changes in 0.4

0.3 shipped a table of native names and model keys adapted from another project's database. It is gone, and so
are the functions that read it: `Natives.NAME(...)`, calling `InvokeNative` by name, `GetNativeInfo`,
`InvokeNativeRaw`, `GetModelKey`, `GetModelName`, `GetModelKind`, and the `sixm-nativedb` tool. `InvokeNative`
now takes an id and a signature, as above.
