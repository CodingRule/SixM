# Game natives

A native is a function of the game that scripts can call: set the clock, read an entity's position, start a task.
Since 0.3 SixM knows GTA VI's natives by name, and client-side Lua can call them when the client runs inside the
game.

> [!IMPORTANT]
> Native calls have been tested against a stand-in for the game, never in the game itself. See
> [game-integration.md](game-integration.md) for what is and is not verified.

## Where natives work

| Where the script runs | Native calls |
|---|---|
| Server | None. The server has no game. `GetHashKey`, `GetModelKey`, `GetModelName` and `GetModelKind` work, because they only read tables |
| Headless client (`sixm-client`) | The functions exist. `IsGameAttached()` is `false` and a call raises an error saying no game is attached |
| Client embedded in a game ([embedding.md](embedding.md)) | Calls go to the game through the host program |

Write client scripts so they run in both kinds of client:

```lua
if IsGameAttached() then
  Natives.SET_CLOCK_TIME(12, 0, 0, false)
end
```

## Calling a native

```lua
local ped = Natives.PLAYER_PED_ID()
local pos = Natives.GET_ENTITY_COORDS(ped, true)
print(pos.x, pos.y, pos.z)

Natives.SET_ENTITY_COORDS(ped, pos + vector3(0, 0, 2), false, false, false, true, 0.0)
```

`Natives.NAME(...)` is the same as `InvokeNative('NAME', ...)`.

| Function | Avail. | Description |
|---|:-:|---|
| `IsGameAttached()` | C | Whether this client can call natives |
| `Natives.NAME(...)` | C | Call a native by name and return its result |
| `InvokeNative(name, ...)` | C | The same, with the name as a string. An id (`'0x6C660BB25792A0F9'`) is accepted too |
| `DoesNativeExist(name)` | C | `true` when a game is attached, SixM allows the native and the game build has it |
| `GetNativeInfo(name)` | C | A table describing the native, or `nil`. Works without a game |
| `InvokeNativeRaw(id, signature, ...)` | C | Call a native SixM has no name for. Off unless the client was started with it allowed. See [below](#natives-without-a-name) |
| `GetHashKey(text)` | S C | The 32-bit name hash GTA scripts use (case-insensitive) |
| `GetModelKey(name)` | S C | The 64-bit key of a vehicle or character model, or `nil` if SixM does not know the name |
| `GetModelName(key)` | S C | The name for a model key, or `nil` |
| `GetModelKind(nameOrKey)` | S C | `'vehicle'`, `'ped'` or `nil` |

`GetNativeInfo` returns:

```lua
local info = GetNativeInfo('GET_ENTITY_COORDS')
-- info.name        'GET_ENTITY_COORDS'
-- info.namespace   'ENTITY'
-- info.hash        '0x6C660BB25792A0F9'
-- info.signature   'Vector3 GET_ENTITY_COORDS(Entity entity, BOOL alive)'
-- info.confidence  'verified-medium'
-- info.callable    true          (when false, info.reason says why)
```

## Values

SixM checks every argument against the native's signature before the game sees it. A value of the wrong kind is a
script error, and the error message includes the signature. Nothing is guessed, because a wrong argument can crash
the game.

| Native type | Pass | Returned as |
|---|---|---|
| `int` | An integer. A whole float (`5.0`) is accepted | Integer |
| `BOOL` | `true` or `false` (`0` and `1` are accepted) | Boolean |
| `float` | A number | Number |
| `Hash` | An integer, or a string, which is hashed with `GetHashKey` | Integer |
| `Entity`, `Ped`, `Vehicle`, `Object`, `Pickup` | An entity value a native returned, or `nil` for "no entity" | Entity value |
| `Vector3` | A `vector3` (any table with numeric `x`, `y` and `z`) | `vector3` |
| `const char*` | A string without NUL bytes | Not returned by any native in the table |
| `Any`, `Cam`, `Blip`, `Interior`, ... | An integer | Integer |
| Pointers (`Any*`, `int*`, `Vector3*`, ...) | **Cannot be passed.** The native is not callable from scripts yet | |

**Entities.** GTA VI does not use the integer handles earlier games did. An entity is a 16-byte reference, and in Lua
it is a table with two integer fields, `lo` and `hi`. Treat it as opaque: get it from one native and hand it to
another. Two entity values are equal with `==` when they refer to the same entity, and `tostring` prints the
reference. Entity values mean something only on the client that got them; do not send one to the server or to
another player.

**Model keys.** Models are identified by 64-bit keys that cannot be computed from the name, so SixM carries a
catalog of 342 vehicles and 863 characters. A key is a Lua integer holding the same 64 bits, so a key with the top
bit set prints as a negative number. That is the same key.

```lua
local key = GetModelKey('airgator')
print(GetModelName(key), GetModelKind(key))   -- airgator   vehicle
```

## What SixM refuses

- **`NETWORK` natives.** They drive the game's own online services. SixM refuses all of them, by name and by raw id.
  This is checked inside SixM and no setting turns it off.
- **Natives the NativeDB marks as never to be called.**
- **Natives with pointer parameters**, for now: 155 of the 2,204 in the table.
- **Names the NativeDB says contradict the binary.** They are left out of the table, so calling one is an "unknown
  native" error.

That leaves 2,012 natives callable. Run `sixm-nativedb stats` to see the count per namespace.

## How sure is a name?

The table says what each native is *called*. How sure anyone is of that name varies, and `GetNativeInfo(name).confidence`
tells you, in the NativeDB's own words:

| Confidence | Meaning |
|---|---|
| `verified-high`, `verified-medium`, `verified-descriptive` | The behaviour was checked in the binary or in the game |
| `corroborated`, `inferred-high`, `inferred-medium`, `scout-high`, `vi-natives` | Evidence supports the name; behaviour not checked |
| `guide` | The name came from a list and nobody checked it against the binary |

Parameter types and counts do not depend on the name: they were measured in the executable, and SixM's importer
drops any native whose types do not add up to the measured size. So a `guide` native takes the arguments the table
says. Whether it does what its name suggests is the open question. Prefer verified natives for anything that
matters, and expect surprises from the rest.

## Natives without a name

About two thirds of the game's natives have no name yet. `InvokeNativeRaw` calls one by id, with a signature the
script writes itself:

```lua
local sig = { args = { 'ped', 'bool' }, returns = 'void' }
InvokeNativeRaw('0x3BD903475A3C78C9', sig, ped, true)
```

Type names: `bool`, `int32` (also `int8`, `uint8`, `int16`, `uint16`, `uint32`), `int64`, `uint64`, `float`, `hash`,
`string`, `entity` (also `ped`, `vehicle`, `object`, `guid`) and `vector3`; `returns` also takes `void`.

This is off by default and must be turned on by whoever runs the client (`allow_raw_natives` in the
[C interface](embedding.md)). The reason: a server sends the client its scripts, and with raw calls a careless or
hostile script can crash the player's game with a wrong signature. A host that binds natives by name, like
ScriptHook VI, cannot serve raw ids at all. `NETWORK` ids are refused here too.

## The table

The table is compiled into SixM. It describes one game build: the Xbox Series executable 1.0.2.1. A different build
needs a different table, and the host program decides per native whether its build has it (`DoesNativeExist`).

```sh
sixm-nativedb stats                 # counts per namespace
sixm-nativedb find COORDS           # natives whose name contains COORDS
sixm-nativedb info SET_CLOCK_TIME   # one native: signature, id, confidence
sixm-nativedb model airgator        # a model's key
```

(`cargo run -p sixm-natives --bin sixm-nativedb -- stats` from a checkout.)

It is adapted from the NativeDB of [ScriptHook VI](https://github.com/modpapi/scripthook-vi), which its contributors
license under CC BY 4.0, and two vehicle keys come from [gta6master](https://github.com/oakboat/gta6master) (MIT).
The data is **not** under SixM's MIT licence; see
[crates/sixm-natives/data/NOTICE.md](../crates/sixm-natives/data/NOTICE.md) for the licence, the attribution and
exactly what was changed. SixM keeps names, types and ids, and no addresses.

To rebuild it from a ScriptHook VI checkout:

```sh
sixm-nativedb import <scripthook-vi>/nativedb/db/1794606036/natives.json crates/sixm-natives/data/natives-1794606036.tsv
sixm-nativedb import-models <scripthook-vi>/nativedb/db/1794606036/names/vehicles.tsv \
    <scripthook-vi>/nativedb/db/1794606036/names/ped_models.tsv \
    crates/sixm-natives/data/models-1794606036.tsv <gta6master>/data/vehicles.tsv
```

## For hosts: how arguments reach the game

A native takes and returns 8-byte cells. SixM packs the arguments and the host passes the cells on unchanged:

| Type | Cells |
|---|---|
| `int`, `BOOL`, `Hash`, handles | One. 32-bit values sit in the low half |
| `float` | One, with the float's 32 bits in the low half |
| Entity reference | Two: `lo`, then `hi` |
| `Vector3` | Two: `x` in the low half of the first and `y` in the high half, then `z` |
| String | One: a pointer to NUL-terminated text that stays valid for the call |

These layouts are the NativeDB's findings for build 1.0.2.1.
