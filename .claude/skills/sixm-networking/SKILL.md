---
name: sixm-networking
description: Use when touching SixM's wire protocol, state sync, rate limits, the master server or server lists. Gives the frame layout, the rules for changing it, and where each piece lives.
---

# SixM networking

The full reference is `docs/protocol.md` and `docs/server-list.md`. This is the short version and the rules.

## Game protocol (`crates/sixm-protocol`)

- WebSocket over TCP, port 30120, shared with HTTP. No UDP yet.
- `PROTOCOL_VERSION` is **2**. The client sends it in `hello`; a mismatch is a `reject`.
- **JSON text frames** carry control: client sends `hello`, `event`, `ping`; server sends `welcome`, `reject`,
  `join`, `leave`, `pong`, `kick`, `event`. `welcome` carries every started resource's client scripts as text.
- **Binary frames:** type byte `1` = `STATE` (client to server, the player's own state), `2` = `SNAPSHOT`
  (server to client, the entities relevant to that client), `4` = `VOICE` (client to server, encoded audio the
  server never decodes), `5` = `VOICE_FROM` (server to client, a speaker within `sv_voicedistance`).
- **EntityState is 38 bytes:** `x y z` f32, `heading` f32, `vx vy vz` f32, `model` u64, `flags` u16. All
  little-endian.
- Snapshots are sent at the tick rate (20 Hz by default) with distance-based culling. Only player state is
  synced: no vehicles, no entity ownership, no state bags.

## Limits the server enforces (`crates/sixm-server/src/core.rs`)

- 50 `event`/`ping` messages a second, bursts to 100; over it, an `event` gets the player kicked.
- `STATE` frames beyond four times the tick rate are dropped.
- A malformed frame is a strike; five strikes get the player kicked, and one is forgiven per 10 quiet seconds.
- A client that does not read is skipped past 1 MB queued and dropped at 16 MB.
- JSON frames over 256 KiB are refused. Names are cut to 32 characters, event names to 128.

## Changing the protocol

1. Change `sixm-protocol` first, with a round-trip test there.
2. A change old clients cannot read bumps `PROTOCOL_VERSION`. Update the tests that name the number.
3. Update `docs/protocol.md` in the same change, including the constants table.
4. The C header `include/sixm.h` has its own `SIXM_ABI_VERSION`; bump it when the C structs change.

## Server lists (`crates/sixm-master`)

- A list holds **addresses only**. The launcher asks each server itself for name, players and ping, so a list
  cannot claim numbers a server does not report.
- **Community list:** one small JSON file per server in `servers/`, built by `site/build.py` into
  `servers.json` on GitHub Pages. This is the launcher's default master
  (`https://codingrule.github.io/SixM/servers.json`). That address must not move.
- **Live master:** `sixm-master`. A server announces with `POST /announce {"port": ...}`; the master probes
  the announcing address before listing it; `GET /servers.json` returns the list. Entries expire after 200 s.
- The probe is written to be SSRF-safe: the address is resolved once and pinned, redirects are not followed,
  and `X-Forwarded-For` is believed only from configured proxies. Keep those properties.
- Server settings: `sv_master`, `sv_listing_address`, `sv_listing_secure` (`crates/sixm-server/src/config.rs`).

## Not tested

The live master has never been run on the public internet or behind a real proxy. Say so when it comes up.
