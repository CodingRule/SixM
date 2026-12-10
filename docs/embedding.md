# Embedding the client

SixM's client is a library. A program that runs inside the game, the *host*, carries it through a small C
interface. The host owns the game side: reading the local player, drawing the others, calling natives. The library
owns the connection, the other players' states and the client-side Lua.

> [!IMPORTANT]
> The library is tested end to end from Rust and from C against a real server. **No host exists yet**: SixM's own
> in-game host has not been started, and SixM does not run as a plugin of other projects' hooks. See
> [game-integration.md](game-integration.md).

## What you get

- `sixm.dll` on Windows, `libsixm.so` on Linux. Build it with `cargo build --release -p sixm-client-ffi`; it lands
  in `target/release/`. On Windows, link against `sixm.dll.lib`.
- [`include/sixm.h`](../include/sixm.h): the whole interface, about 250 lines, with the rules in its comments.

It is plain C, with no callbacks into your code except the ones you register.

## How it runs

The client never works on its own. You call `sixm_client_pump` once per frame, and everything happens inside that
call, on your thread: network, timers, scripts, and every callback. Nothing waits for the network, so a pump with
nothing to do returns at once.

That is why natives work. Scripts run inside the pump, so when you pump from the thread natives may be called
from, a script's native call arrives in your `native_invoke` callback on that thread.

```c
#include <sixm.h>

static int invoke(void* user, uint64_t id, const uint64_t* args, uint32_t argc,
                  uint64_t* ret, uint32_t retc) {
    /* Look `id` up in what your host knows. Refuse what you do not know.
       Call it with `args`, copy what it returned into `ret`, return SIXM_OK. */
}

void start(void) {
    sixm_options options = { sizeof(options) };
    sixm_callbacks callbacks = { sizeof(callbacks) };
    options.host = "127.0.0.1";
    options.name = "Player";
    options.run_scripts = 1;
    options.allow_natives = 1;            /* only for servers the player trusts */
    callbacks.native_invoke = invoke;
    client = sixm_client_create(&options, &callbacks);   /* returns at once */
}

void every_frame(void) {
    if (sixm_client_status(client) == SIXM_STATUS_CONNECTED) {
        sixm_entity_state me = read_local_player();
        sixm_client_set_state(client, &me);
    }
    sixm_client_pump(client);

    sixm_player others[64];
    size_t count = sixm_client_players(client, others, 64);
    /* draw the ones with .streamed == 1 */
}
```

## The functions

| Function | What it does |
|---|---|
| `sixm_abi_version()`, `sixm_version()` | Check you loaded the library you were built for |
| `sixm_client_create(options, callbacks)` | Start connecting. Returns immediately |
| `sixm_client_pump(client)` | Do the client's work. Returns the status |
| `sixm_client_status(client)` | `CONNECTING`, `CONNECTED`, `DISCONNECTED` or `FAILED` |
| `sixm_client_last_error(client, buffer, capacity)` | Why it failed or was disconnected |
| `sixm_client_set_state(client, state)` | Where the local player is. Sent on the next tick, only when changed |
| `sixm_client_players(client, out, capacity)` | The other players and, for those in range, their states, smoothed for drawing (see [scripting.md](scripting.md#local-player-and-others-client)) |
| `sixm_client_local_id(client)`, `sixm_client_ping(client)` | This player's id; the round trip in milliseconds |
| `sixm_client_emit(client, event, args_json)` | Send an event to the server (`TriggerServerEvent`) |
| `sixm_client_trigger(client, event, args_json)` | Send an event to the client-side scripts (`TriggerEvent`): a key press, a spawn |
| `sixm_client_command(client, line)` | Run a command line as if the player typed it |
| `sixm_client_vehicles(client, out, capacity)` | The vehicles in range, their states, and which ones this client owns |
| `sixm_client_set_vehicle_state(client, id, state)` | The state of a vehicle this client owns, as the game simulates it. `SIXM_E_NOT_OWNED` for any other |
| `sixm_client_enter_vehicle(client, vehicle, seat)`, `sixm_client_leave_vehicle(client)` | Ask the server for a seat (`0` is the driver's), or to get out |
| `sixm_client_seat(client, &vehicle, &seat)` | `1` and where the local player sits, or `0` |
| `sixm_client_disconnect(client, reason)` | Leave the server |
| `sixm_client_destroy(client)` | Disconnect if needed and free everything |

## The callbacks

All optional, all called inside `sixm_client_pump`.

| Callback | When |
|---|---|
| `log(user, line)` | A script printed something, or a script error nobody caught |
| `player_joined(user, id, name)`, `player_left(user, id, name, reason)` | Someone joined or left the server |
| `disconnected(user, reason)` | The connection ended |
| `native_exists(user, id)` | A script asks whether your game build has a native |
| `native_invoke(user, id, args, argc, ret, retc)` | A script calls a native |
| `vehicle_owned(user, id)`, `vehicle_disowned(user, id)` | This client starts or stops simulating a vehicle |
| `seated(user, vehicle, seat)` | The local player sits there now; `vehicle` `0` means nowhere |
| `seat_refused(user, vehicle, seat, reason)` | A seat request was refused, with why |
| `net_event(user, name, args_json)` | The server sent an event (`TriggerClientEvent`); `args_json` is its arguments as a JSON array |

`net_event` is called for every event that arrives from the server, before the client-side scripts see it, whether
or not a script registered it and whether or not scripts run (`run_scripts` `0`). So a host can act on the server's
events without a client script that prints them. Events raised on the client itself (`sixm_client_trigger`, a
script's `TriggerEvent`, `playerJoined` and the like) do not come to it. From Rust, the same is
`ClientListener::net_event`.

Leave `native_invoke` null and the client behaves like the headless one: scripts that call natives get an error.

SixM has no table of natives. `id` is the number the script passed, unchanged; what it means is between your host
and the scripts written for it. The arguments arrive as 8-byte cells, packed according to the signature the script
wrote; the layouts are in [natives.md](natives.md#for-hosts-how-arguments-reach-the-game) and in the header.
Return anything other than `SIXM_OK` and the script's call fails with an error instead of continuing with garbage.

## Rules

- **One thread.** Use a client only from the thread that created it.
- **From inside a callback** you may call anything except `sixm_client_pump` (it returns `SIXM_E_BUSY`) and
  `sixm_client_destroy` (it does nothing).
- **Strings** are NUL-terminated UTF-8. A string handed to a callback is valid only during that callback.
- **Struct sizes.** Set `struct_size` in `sixm_options` and `sixm_callbacks`. `sixm_client_create` returns null if
  either is smaller than the library expects. The vehicle and seat callbacks, and after them `net_event`, came
  later in ABI 2: a host built before them passes a smaller `sixm_callbacks`, which is accepted, and they stay
  unset. New callbacks are only ever added at the end.
- **`allow_natives`** lets the server's scripts call natives. A script writes its own signatures and a wrong one
  can crash the game. Leave it `0` unless the player chose to trust the server.
- **Your callback is the last word.** SixM cannot tell what an id does. Refuse ids you do not know, and refuse
  anything that reaches the game's own online services. Keep a modified game offline.

## Vehicles

The server hands each vehicle to one client, its owner, which simulates it ([vehicles.md](vehicles.md)). In a game:

1. Each frame, read `sixm_client_vehicles`. Make a local vehicle for each new id, remove the ones that are gone, and
   place the others from their state: these are driven by someone else.
2. When `vehicle_owned` fires for an id, your game drives that vehicle from now on, starting from the state in
   `sixm_client_vehicles`. Each frame, hand its state to `sixm_client_set_vehicle_state`.
3. When `vehicle_disowned` fires, stop driving it and place it from the snapshots again.
4. Seats are the server's to give: ask with `sixm_client_enter_vehicle`, and put the player in the seat when
   `seated` says so. Other players' seats are in `sixm_player.vehicle` and `.seat`.

Entity ids are the server's and the same for every client. Keep your own map from them to your game's references.

## Checking your build

[`crates/sixm-client-ffi/tests/smoke.c`](../crates/sixm-client-ffi/tests/smoke.c) checks the header's struct sizes
at compile time and takes one client from creation to a failed connection. With MSVC, from the repository root:

```bat
cargo build -p sixm-client-ffi
cl /W4 /I include crates\sixm-client-ffi\tests\smoke.c /link target\debug\sixm.dll.lib
copy target\debug\sixm.dll . && smoke.exe
```

With GCC or Clang on Linux:

```sh
cargo build -p sixm-client-ffi
cc -Wall -Iinclude crates/sixm-client-ffi/tests/smoke.c -Ltarget/debug -lsixm -o smoke
LD_LIBRARY_PATH=target/debug ./smoke
```

It prints `ok` and exits with 0. CI runs both, as C and as C++, with warnings as errors, on every change. On Linux
the build needs OpenSSL's headers and `pkg-config` (`libssl-dev` on Debian and Ubuntu).

## What is tested

| What | State |
|---|---|
| The functions and callbacks, driven from Rust the way a host would, against a real server ([`embed.rs`](../crates/sixm-client-ffi/tests/embed.rs)) | ✅ Tested |
| `net_event`: the server's events with their arguments as JSON, in order, and not the host's own | ✅ Tested from Rust against a real server |
| A host built before `net_event` (smaller `struct_size`) is never handed one | ✅ Tested from Rust |
| The header's struct sizes and one client from creation to a failed connection, from C and C++ ([`smoke.c`](../crates/sixm-client-ffi/tests/smoke.c)) | ✅ Run by CI on Windows and Linux, as C and C++. `smoke.c` sets `net_event` but connects to nothing, so it checks the field exists, not that it is called |
| A host inside the game | ❌ Not tested: no host exists |

## Changes in 0.4

The interface is now ABI 2. `native_exists` and `native_invoke` lost their `name` argument, because SixM no longer
has names for natives, and `allow_raw_natives` became `allow_natives`.

## From Rust

Rust programs skip the C layer: depend on `sixm-client`, implement `GameBridge`, and call
`Client::connect_with_game`. The C library is a thin wrapper around exactly that. The launcher uses the same
crate, with no bridge.
