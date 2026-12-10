/*
 * SixM client, C interface (ABI 2). MIT licence.
 *
 * For programs hooked into the game: a script hook plugin, a trainer, a mod
 * loader. Link sixm.dll / libsixm.so, built from crates/sixm-client-ffi (on
 * Windows the import library is sixm.dll.lib). Your program owns the game
 * side; this library owns the connection to a SixM server, the other
 * players' states and the client-side Lua.
 *
 * How it runs:
 *   - sixm_client_create starts connecting and returns at once.
 *   - Call sixm_client_pump once per frame. All work happens inside it, on
 *     your thread: network, timers, scripts, and every callback below.
 *   - Scripts call game natives through your native_invoke callback. Pump
 *     from the thread natives may be called from (the game's script thread).
 *   - Each frame, tell the client where the local player is
 *     (sixm_client_set_state) and read the others (sixm_client_players).
 *   - Vehicles: read the ones in range with sixm_client_vehicles. The server
 *     hands each to one client, its owner (vehicle_owned callback); for those,
 *     set the state your game simulates each frame
 *     (sixm_client_set_vehicle_state). Seats are asked for with
 *     sixm_client_enter_vehicle and given by the server (seated callback).
 *
 * Rules:
 *   - Use one client from one thread: the thread that created it.
 *   - No function waits for the network.
 *   - Strings are NUL-terminated UTF-8. A string passed to a callback is
 *     valid only during that callback.
 *   - From inside a callback you may call anything except sixm_client_pump
 *     (returns SIXM_E_BUSY) and sixm_client_destroy (does nothing).
 *
 * SixM never talks to the game's own online services. It cannot tell what a
 * native id does, so keeping scripts away from natives that do is your
 * callback's job. Keep a modified game offline.
 */
#ifndef SIXM_H
#define SIXM_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define SIXM_ABI_VERSION 2

/* Results. */
#define SIXM_OK               0
#define SIXM_E_INVALID_ARG   -1
#define SIXM_E_NOT_CONNECTED -2
#define SIXM_E_BUSY          -3
#define SIXM_E_INTERNAL      -4
#define SIXM_E_NOT_OWNED     -5 /* the vehicle is another client's to move */

/* sixm_client_status / sixm_client_pump. */
#define SIXM_STATUS_CONNECTING   0
#define SIXM_STATUS_CONNECTED    1
#define SIXM_STATUS_DISCONNECTED 2 /* left, kicked or lost: see sixm_client_last_error */
#define SIXM_STATUS_FAILED       3 /* could not join: see sixm_client_last_error */

/* sixm_entity_state.flags. */
#define SIXM_FLAG_IN_VEHICLE 0x0001u
#define SIXM_FLAG_AIMING     0x0002u
#define SIXM_FLAG_SHOOTING   0x0004u
#define SIXM_FLAG_DEAD       0x0008u
#define SIXM_FLAG_SPRINTING  0x0010u

typedef struct sixm_client sixm_client;

/* What is synchronised for one player. 40 bytes. */
typedef struct sixm_entity_state {
    float    x, y, z;
    float    heading;      /* degrees */
    float    vx, vy, vz;   /* velocity */
    uint32_t flags;        /* SIXM_FLAG_* (the low 16 bits are sent) */
    uint64_t model;        /* 64-bit model key, 0 when unknown */
} sixm_entity_state;

typedef struct sixm_player {
    uint16_t          id;
    uint8_t           streamed;    /* 1: in range, `state` is meaningful */
    uint8_t           seat;        /* the seat in `vehicle`; 0 is the driver's */
    uint16_t          vehicle;     /* the vehicle the player sits in, 0 for none */
    uint8_t           reserved[2];
    sixm_entity_state state;
    char              name[64];    /* NUL-terminated, cut to fit */
} sixm_player;

/* A shared vehicle's state. 64 bytes. */
typedef struct sixm_vehicle_state {
    float    x, y, z;
    float    yaw, pitch, roll;    /* degrees */
    float    vx, vy, vz;          /* velocity */
    float    wx, wy, wz;          /* angular velocity, degrees per second */
    uint16_t owner;               /* the player who simulates it, 0 for the server */
    uint16_t flags;
    uint32_t reserved;
    uint64_t model;               /* 64-bit model key, 0 when unknown */
} sixm_vehicle_state;

typedef struct sixm_vehicle {
    uint16_t           id;
    uint8_t            owned;     /* 1: this client simulates it */
    uint8_t            reserved[5];
    sixm_vehicle_state state;
} sixm_vehicle;

/*
 * Natives. SixM has no table of natives: a script names one by its 64-bit id
 * and writes the signature itself. `id` is that number, passed through
 * unchanged; what it means is between your hook and the scripts written for
 * it. SixM checks the script's arguments against the script's signature and
 * packs them. Your callback makes the call and is the last word on what is
 * called: refuse ids you do not know, and anything that reaches the game's
 * own online services.
 *
 * `args` holds `argc` 8-byte cells:
 *   bool, int32, hash         one cell, the value in the low 32 bits
 *   int64                     one cell
 *   float                     one cell, the 32 bits of the float in the low half
 *   entity reference          two cells: lo, hi
 *   vector3                   two cells: x | y << 32, then z
 *   string                    one cell: pointer to NUL-terminated text, valid during the call
 *   out_...                   one cell: pointer to a 32-byte buffer the client reads after the call
 * Write the `retc` cells the native returned to `ret` (0, 1 or 2 cells, the
 * same layouts). Return SIXM_OK, or anything else to make the script's call
 * fail with an error instead.
 */
typedef int (*sixm_native_exists_fn)(void* user, uint64_t id);
typedef int (*sixm_native_invoke_fn)(void* user, uint64_t id, const uint64_t* args, uint32_t argc,
                                     uint64_t* ret, uint32_t retc);

/* Any function pointer may be NULL. */
typedef struct sixm_callbacks {
    uint32_t struct_size; /* sizeof(sixm_callbacks) */
    void*    user;        /* passed back to every callback */
    /* Script output and script errors, one line per call. */
    void (*log)(void* user, const char* line);
    void (*player_joined)(void* user, uint16_t id, const char* name);
    void (*player_left)(void* user, uint16_t id, const char* name, const char* reason);
    void (*disconnected)(void* user, const char* reason);
    /* Non-zero when the native can be called in the running game build. NULL: assumed callable. */
    sixm_native_exists_fn native_exists;
    /* NULL: no game is attached, and scripts that call natives get an error. */
    sixm_native_invoke_fn native_invoke;
    /* Added later in ABI 2: a host built without them passes a smaller
       struct_size, and they are treated as NULL. */
    /* This client simulates vehicle `id` from now on, starting from the
       state sixm_client_vehicles gives; report it with
       sixm_client_set_vehicle_state. */
    void (*vehicle_owned)(void* user, uint16_t id);
    void (*vehicle_disowned)(void* user, uint16_t id);
    /* The local player sits in `seat` of `vehicle` now; `vehicle` 0: nowhere. */
    void (*seated)(void* user, uint16_t vehicle, uint8_t seat);
    /* A seat request was refused: "no such vehicle", "no such seat",
       "too far" or "seat taken". */
    void (*seat_refused)(void* user, uint16_t vehicle, uint8_t seat, const char* reason);
    /* One frame of another player's voice: `length` bytes of encoded audio,
       valid only during the call. `seq` counts that player's frames and wraps;
       a gap is a lost frame. NULL: voice is not played. */
    void (*voice)(void* user, uint16_t from, uint16_t seq, const uint8_t* audio, size_t length);
} sixm_callbacks;

typedef struct sixm_options {
    uint32_t    struct_size;       /* sizeof(sixm_options) */
    uint16_t    port;              /* 0: the default, 30120 */
    uint8_t     secure;            /* non-zero: connect with TLS */
    uint8_t     run_scripts;       /* zero: do not run the server's client-side Lua */
    uint8_t     allow_natives;     /* non-zero: the server's scripts may call natives. A script
                                      writes the signature itself and a wrong one can crash
                                      the game: turn it on only for servers the player trusts */
    uint8_t     reserved[3];
    const char* host;              /* NULL: 127.0.0.1 */
    const char* name;              /* player name; NULL: "Player" */
    const char* build;             /* names your program in the server's log; may be NULL */
    const char* key_file;          /* file holding the player key, created when missing, so
                                      servers know the player as key:<public key> across runs.
                                      NULL: join without a key. Added later in ABI 2: a
                                      host built before it passes a smaller struct_size,
                                      and it is NULL */
} sixm_options;

uint32_t    sixm_abi_version(void);
const char* sixm_version(void); /* static text, e.g. "0.3.0" */

/* Start connecting. NULL when an argument is unusable (a NULL options, a
   struct_size smaller than the first version's, or a key_file that cannot be
   read or created, or holds something other than a key). The options are copied; the
   callbacks and `user` must stay valid until sixm_client_destroy returns. */
sixm_client* sixm_client_create(const sixm_options* options, const sixm_callbacks* callbacks);

/* Disconnect if needed and free the client. Callbacks may run during the
   call and never after it. */
void sixm_client_destroy(sixm_client* client);

/* Do the client's work. Returns SIXM_STATUS_* or a negative SIXM_E_*. */
int sixm_client_pump(sixm_client* client);

int sixm_client_status(const sixm_client* client);

/* Why the client is FAILED or DISCONNECTED. Copies at most `capacity` bytes
   including the NUL; returns the full length, so >= capacity means cut. */
size_t sixm_client_last_error(const sixm_client* client, char* buffer, size_t capacity);

uint16_t sixm_client_local_id(const sixm_client* client); /* 0 while not connected */
int32_t  sixm_client_ping(const sixm_client* client);     /* milliseconds, -1 when unknown */

/* Where the local player is. Sent on the next tick, and only when changed.
   SIXM_E_INVALID_ARG for a state holding NaN or infinity. */
int sixm_client_set_state(sixm_client* client, const sixm_entity_state* state);

/* Copy up to `capacity` other players to `out`; returns how many there are.
   States are smoothed for drawing: two server ticks in the past, blended between
   snapshots, carried along their velocity for up to 250 ms when one is late.
   Model and flags are not delayed: they are the newest received. */
size_t sixm_client_players(const sixm_client* client, sixm_player* out, size_t capacity);

/*
 * Voice. SixM carries encoded audio and never looks into it: recording,
 * encoding, decoding and playing are your program's work, and every client of
 * a server must use the same encoding. The server passes a frame to the
 * players within voice range of the speaker and to nobody else.
 */
#define SIXM_MAX_VOICE_PAYLOAD 1024

/* How far voices carry on this server, in metres. 0 while not connected and
   when the server relays no voice. */
float sixm_client_voice_range(const sixm_client* client);

/* Send one frame of encoded audio as the local player's voice.
   SIXM_E_INVALID_ARG for no audio or more than SIXM_MAX_VOICE_PAYLOAD bytes;
   SIXM_E_NOT_CONNECTED also when the server relays no voice. */
int sixm_client_send_voice(sixm_client* client, const uint8_t* audio, size_t length);

/* Copy up to `capacity` vehicles in range to `out`; returns how many there are. */
size_t sixm_client_vehicles(const sixm_client* client, sixm_vehicle* out, size_t capacity);

/* The state of a vehicle this client owns, as the game simulates it. Sent on
   the next tick. SIXM_E_NOT_OWNED when it is not this client's; `owner` is
   ignored. SIXM_E_INVALID_ARG for a state holding NaN or infinity. */
int sixm_client_set_vehicle_state(sixm_client* client, uint16_t id, const sixm_vehicle_state* state);

/* Seats. The answer comes to the seated or seat_refused callback. */
int sixm_client_enter_vehicle(sixm_client* client, uint16_t vehicle, uint8_t seat);
int sixm_client_leave_vehicle(sixm_client* client);
/* 1 and the vehicle and seat (each pointer may be NULL), or 0 when in none. */
int sixm_client_seat(const sixm_client* client, uint16_t* vehicle, uint8_t* seat);

/* Events. `args_json` is a JSON array such as "[1, \"two\"]", or NULL for none.
   emit:    to the server, like Lua's TriggerServerEvent.
   trigger: to the client-side scripts, like Lua's TriggerEvent. Use it to
            tell scripts about the game (a key press, a spawn). */
int sixm_client_emit(sixm_client* client, const char* event_name, const char* args_json);
int sixm_client_trigger(sixm_client* client, const char* event_name, const char* args_json);

/* Run a command line as if the player typed it. */
int sixm_client_command(sixm_client* client, const char* line);

/* Leave the server. The status turns DISCONNECTED during a later pump. */
void sixm_client_disconnect(sixm_client* client, const char* reason);

#ifdef __cplusplus
}
#endif

#endif /* SIXM_H */
