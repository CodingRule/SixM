/*
 * SixM for ScriptHook VI: a plugin that puts the SixM client inside the game.
 * SPDX-License-Identifier: MIT (this file). It includes ScriptHook VI's SDK
 * headers, which are GPL-3.0-or-later: a binary built from it is covered by
 * the GPL. See README.md in this folder.
 *
 * STATUS: EXPERIMENTAL AND NEVER RUN IN A GAME. It compiles against
 * ScriptHook VI SDK ABI 1.10 and runs end to end in ScriptHook VI's offline
 * simulator against a real SixM server. Nobody has loaded it in the game.
 * Expect to debug it.
 *
 * What it does, once per frame on the game's script thread:
 *   1. reads the local player's position, heading and model with natives and
 *      hands them to the SixM client;
 *   2. pumps the client, which runs the server's client-side Lua; a script
 *      calling a native ends up in native_invoke() below, on this thread;
 *   3. logs players coming and going.
 * What it does not do yet: show the other players in the world. Their states
 * are available (sixm_client_players) and nothing draws them.
 *
 * Configuration: <game>\shvi\sixm.cfg, one "key value" per line:
 *     host 127.0.0.1
 *     port 30120
 *     name Player
 * Without that file, or without a host line, the plugin stays idle.
 *
 * ScriptHook VI runs plugins in story mode only and stops them for good when
 * its guard sees an online session. This plugin adds nothing that changes
 * that, and SixM refuses NETWORK natives on its own.
 */
#include <shvi/platform.h>
#include <shvi/shvi.h>

#include <sixm.h>

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const shvi_api* g_api;
static sixm_client* g_client;

typedef struct config {
    char host[256];
    char name[64];
    unsigned port;
} config;

static void logf_(const char* prefix, const char* text) {
    char line[512];
    snprintf(line, sizeof(line), "sixm: %s%s", prefix, text ? text : "");
    g_api->log(line);
}

/* ---- configuration ------------------------------------------------------ */

static void trim(char* text) {
    size_t n = strlen(text);
    while (n && (text[n - 1] == '\n' || text[n - 1] == '\r' || text[n - 1] == ' ' || text[n - 1] == '\t')) text[--n] = 0;
}

static int load_config(config* out) {
    char path[600];
    char line[400];
    FILE* file;
    size_t dir = shvi_mod_data_dir(path, sizeof(path));
    memset(out, 0, sizeof(*out));
    out->port = 30120;
    snprintf(out->name, sizeof(out->name), "Player");
    if (!dir || dir + sizeof("sixm.cfg") > sizeof(path)) return 0;
    memcpy(path + dir, "sixm.cfg", sizeof("sixm.cfg"));
    file = fopen(path, "r");
    if (!file) return 0;
    while (fgets(line, sizeof(line), file)) {
        char* value = strchr(line, ' ');
        if (line[0] == '#' || !value) continue;
        *value++ = 0;
        while (*value == ' ') ++value;
        trim(value);
        if (!strcmp(line, "host")) snprintf(out->host, sizeof(out->host), "%s", value);
        else if (!strcmp(line, "name")) snprintf(out->name, sizeof(out->name), "%s", value);
        else if (!strcmp(line, "port")) out->port = (unsigned)strtoul(value, NULL, 10);
    }
    fclose(file);
    return out->host[0] != 0 && out->port > 0 && out->port < 65536;
}

/* ---- natives for the client's scripts ----------------------------------- */

/* ScriptHook VI binds natives by name, so a raw id (name == NULL) cannot be served. */
static int native_exists(void* user, uint64_t hash, const char* name) {
    (void)user;
    (void)hash;
    if (!name) return 0;
    if (!SHVI_API_HAS(g_api, native_exists)) return 1;
    return g_api->native_exists(shvi_engine_hash(name));
}

static int native_invoke(void* user, uint64_t hash, const char* name, const uint64_t* args, uint32_t argc,
                         uint64_t* ret, uint32_t retc) {
    uint64_t engine;
    uint64_t* result;
    uint32_t i;
    (void)user;
    (void)hash;
    if (!name) return SIXM_E_INVALID_ARG;
    if (g_api->is_blocked()) return SIXM_E_BUSY;
    engine = shvi_engine_hash(name);
    /* An unbound native returns zeros; refuse instead, so the script gets an error. */
    if (SHVI_API_HAS(g_api, native_exists) && !g_api->native_exists(engine)) return SIXM_E_NOT_CONNECTED;
    g_api->native_init(engine);
    for (i = 0; i < argc; ++i) g_api->native_push64(args[i]);
    result = g_api->native_call();
    if (retc && !result) return SIXM_E_INTERNAL;
    for (i = 0; i < retc; ++i) ret[i] = result[i];
    return SIXM_OK;
}

/* ---- the local player ---------------------------------------------------- */

static int bound(const char* name) {
    return !SHVI_API_HAS(g_api, native_exists) || g_api->native_exists(shvi_engine_hash(name));
}

/* Fills `state` from the game. Returns 0 when the player cannot be read this frame. */
static int read_local_player(sixm_entity_state* state) {
    uint64_t* r;
    shvi_entity_ref ped;
    uint32_t xy_lo, xy_hi, z;
    memset(state, 0, sizeof(*state));
    if (!bound("PLAYER_PED_ID") || !bound("GET_ENTITY_COORDS")) return 0;

    g_api->native_init(shvi_engine_hash("PLAYER_PED_ID"));
    r = g_api->native_call();
    if (!r) return 0;
    ped.lo = r[0];
    ped.hi = r[1];
    if (!ped.lo && !ped.hi) return 0;

    /* Vector3 comes back in two cells: x | y << 32, then z. */
    g_api->native_init(shvi_engine_hash("GET_ENTITY_COORDS"));
    g_api->native_push64(ped.lo);
    g_api->native_push64(ped.hi);
    g_api->native_push64(1);
    r = g_api->native_call();
    if (!r) return 0;
    xy_lo = (uint32_t)r[0];
    xy_hi = (uint32_t)(r[0] >> 32);
    z = (uint32_t)r[1];
    memcpy(&state->x, &xy_lo, 4);
    memcpy(&state->y, &xy_hi, 4);
    memcpy(&state->z, &z, 4);

    if (bound("GET_ENTITY_HEADING")) {
        g_api->native_init(shvi_engine_hash("GET_ENTITY_HEADING"));
        g_api->native_push64(ped.lo);
        g_api->native_push64(ped.hi);
        r = g_api->native_call();
        if (r) state->heading = shvi_u2f(r[0]);
    }
    if (bound("GET_ENTITY_MODEL")) {
        g_api->native_init(shvi_engine_hash("GET_ENTITY_MODEL"));
        g_api->native_push64(ped.lo);
        g_api->native_push64(ped.hi);
        r = g_api->native_call();
        if (r) state->model = r[0];
    }
    /* A value the game has not filled in yet must not reach the wire as NaN. */
    if (state->x != state->x || state->y != state->y || state->z != state->z) return 0;
    if (state->heading != state->heading) state->heading = 0.0f;
    return 1;
}

/* ---- callbacks from the client ------------------------------------------ */

static void on_log(void* user, const char* line) {
    (void)user;
    logf_("", line);
}

static void on_joined(void* user, uint16_t id, const char* name) {
    (void)user;
    (void)id;
    logf_("joined: ", name);
}

static void on_left(void* user, uint16_t id, const char* name, const char* reason) {
    (void)user;
    (void)id;
    (void)reason;
    logf_("left: ", name);
}

static void on_disconnected(void* user, const char* reason) {
    (void)user;
    logf_("disconnected: ", reason);
}

/* ---- the script ---------------------------------------------------------- */

static void script_main(void* user) {
    config cfg;
    sixm_options options;
    sixm_callbacks callbacks;
    int announced = 0;
    (void)user;

    if (!load_config(&cfg)) {
        logf_("idle: no host in shvi\\sixm.cfg", "");
        return;
    }

    memset(&options, 0, sizeof(options));
    options.struct_size = sizeof(options);
    options.host = cfg.host;
    options.port = (uint16_t)cfg.port;
    options.name = cfg.name;
    options.build = "scripthook-vi";
    options.run_scripts = 1;
    options.allow_raw_natives = 0;

    memset(&callbacks, 0, sizeof(callbacks));
    callbacks.struct_size = sizeof(callbacks);
    callbacks.log = on_log;
    callbacks.player_joined = on_joined;
    callbacks.player_left = on_left;
    callbacks.disconnected = on_disconnected;
    callbacks.native_exists = native_exists;
    callbacks.native_invoke = native_invoke;

    g_client = sixm_client_create(&options, &callbacks);
    if (!g_client) {
        logf_("could not create the client", "");
        return;
    }
    logf_("connecting to ", cfg.host);

    for (;;) {
        sixm_entity_state state;
        int status;
        /* shvi_plugin_unload ran while this script was waiting. */
        if (!g_client) return;
        /* The guard has latched: leave the server and stop for the session. (A host that kills every
           script when it latches never gets here; then nothing pumps the client again, so no script
           and no native runs, and the server drops the silent connection.) */
        if (g_api->is_blocked()) break;

        status = sixm_client_status(g_client);
        if (status == SIXM_STATUS_CONNECTED) {
            if (!announced) {
                announced = 1;
                logf_("connected as ", cfg.name);
            }
            if (read_local_player(&state)) sixm_client_set_state(g_client, &state);
        }
        status = sixm_client_pump(g_client);
        if (status == SIXM_STATUS_FAILED || status == SIXM_STATUS_DISCONNECTED) {
            char reason[256];
            sixm_client_last_error(g_client, reason, sizeof(reason));
            logf_("stopped: ", reason);
            break;
        }
        g_api->script_wait(0);
    }

    sixm_client_destroy(g_client);
    g_client = NULL;
}

/* The host is removing the plugin: leave the server now rather than letting the connection time out.
   Hosts call this between frames, from the thread that runs them, so the script is not inside a pump. */
SHVI_PLUGIN_EXPORT void shvi_plugin_unload(void) {
    if (g_client) {
        sixm_client_destroy(g_client);
        g_client = NULL;
    }
}

SHVI_PLUGIN_EXPORT int shvi_plugin_load(const shvi_api* api) {
    if (!shvi_api_compatible(api)) return SHVI_E_ABI_MISMATCH;
    if (sixm_abi_version() != SIXM_ABI_VERSION) return SHVI_E_ABI_MISMATCH;
    g_api = api;
    return api->script_register(SHVI_THIS_MODULE, script_main, NULL);
}
