/*
 * Checks include/sixm.h against the built library from C: the struct layouts
 * the header promises, and one client taken from creation to a failed
 * connection. Not run by `cargo test`; see docs/embedding.md for the command.
 * Exit code 0 means it passed.
 */
#include <sixm.h>

#include <stdio.h>
#include <string.h>

#if defined(__cplusplus)
#  define CHECK_SIZE(type, size) static_assert(sizeof(type) == (size), #type)
#else
#  define CHECK_SIZE(type, size) typedef char check_##type[sizeof(type) == (size) ? 1 : -1]
#endif

CHECK_SIZE(sixm_entity_state, 40);
CHECK_SIZE(sixm_player, 112);
CHECK_SIZE(sixm_callbacks, 16 + 11 * sizeof(void*));
CHECK_SIZE(sixm_vehicle_state, 64);
CHECK_SIZE(sixm_vehicle, 72);
CHECK_SIZE(sixm_options, 12 + 4 + 3 * sizeof(void*));

static int g_logged;
static int g_net_events;

static void on_log(void* user, const char* line) {
    (void)user;
    (void)line;
    ++g_logged;
}

static void on_net_event(void* user, const char* name, const char* args_json) {
    (void)user;
    (void)name;
    (void)args_json;
    ++g_net_events;
}

int main(void) {
    sixm_options options;
    sixm_callbacks callbacks;
    sixm_client* client;
    sixm_player players[4];
    char error[128];
    int status = SIXM_STATUS_CONNECTING;
    int i;

    if (sixm_abi_version() != SIXM_ABI_VERSION) {
        printf("ABI %u, header %d\n", (unsigned)sixm_abi_version(), SIXM_ABI_VERSION);
        return 1;
    }
    printf("sixm %s\n", sixm_version());

    memset(&options, 0, sizeof(options));
    options.struct_size = sizeof(options);
    options.host = "127.0.0.1";
    options.port = 1; /* nothing listens here */
    options.name = "Smoke";
    options.run_scripts = 1;
    memset(&callbacks, 0, sizeof(callbacks));
    callbacks.struct_size = sizeof(callbacks);
    callbacks.log = on_log;
    callbacks.net_event = on_net_event;

    if (sixm_client_create(NULL, NULL) != NULL) return 2;
    client = sixm_client_create(&options, &callbacks);
    if (!client) return 3;
    if (sixm_client_status(client) != SIXM_STATUS_CONNECTING) return 4;
    if (sixm_client_players(client, players, 4) != 0) return 5;
    if (sixm_client_emit(client, "x", NULL) != SIXM_E_NOT_CONNECTED) return 6;

    /* Pump as a game loop would, until the connection attempt fails. */
    for (i = 0; i < 2000000 && status == SIXM_STATUS_CONNECTING; ++i) status = sixm_client_pump(client);
    if (status != SIXM_STATUS_FAILED) {
        printf("status %d\n", status);
        return 7;
    }
    if (sixm_client_last_error(client, error, sizeof(error)) == 0) return 8;
    printf("failed as expected: %s\n", error);
    /* Nothing connected, so the server sent nothing. */
    if (g_net_events != 0) return 9;
    sixm_client_destroy(client);
    printf("ok\n");
    return 0;
}
