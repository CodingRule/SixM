# UDP transport

> [!NOTE]
> This is a design note for [#6](https://github.com/CodingRule/SixM/issues/6). **It is implemented** (protocol 6):
> the wire format is in [protocol.md](protocol.md#datagrams). Two things changed while building it, and are below:
> client datagrams carry a type byte, and states are repeated over UDP. It builds on #30 and #24.

Everything goes over one WebSocket today, which is TCP. TCP delivers every byte, in order. When a packet is lost, the
bytes behind it wait for the retransmission, often 200 ms or more, and arrive together. For a position that is
replaced 20 times a second this is the wrong trade: the newer positions are held back to deliver an older one nobody
needs any more. Remote players then stop, then jump.

## Goals and limits

- **Positions and snapshots go over UDP**, where a lost datagram is simply lost and the next one is used.
- **Everything else stays on the WebSocket**: the handshake, events, commands, kicks, seat requests, ownership. These
  must arrive, in order, and TCP already does that well. SixM does not grow its own retransmission layer.
- **Voice stays on the WebSocket for now.** Voice frames (`VOICE`, `VOICE_FROM`, [protocol.md](protocol.md)) came after this note.
  Like positions, a late one is worth nothing, so they are a candidate for UDP later; today they take the WebSocket
  whatever the transport of states and snapshots.
- **The WebSocket is the fallback.** A client that cannot reach the UDP port (a proxy, a firewall, a strict NAT) keeps
  playing exactly as today, without any setting.
- **No amplification.** The server never sends a datagram to an address that has not proved, through the WebSocket,
  that it belongs to a player, and it never answers with more bytes than it was sent.
- **No new dependency for networking**, and no certificates to manage for someone running a server at home.
- Not in scope: encryption (see [Security](#security)), connection migration, and UDP for events.

## Why not QUIC, or a reliability layer of our own

The issue asks whether to build on an existing protocol (QUIC, ENet-style) or write a minimal reliability layer.

- **QUIC** (through `quinn`) would give both kinds of delivery, congestion control and encryption. It also needs a
  TLS certificate that clients trust. A home server has none, so clients would have to skip verification, which keeps
  the cost and removes most of the benefit. It is also a large dependency for what SixM needs.
- **Our own reliability layer** (acks, retransmission, ordering, fragmentation for events) is the part that takes
  the longest to get right, and it would duplicate what the WebSocket already does.
- **Keeping the WebSocket for reliable traffic** removes the need for either. Only unreliable datagrams are new, and
  those are simple. Many games use this split: TCP for what must arrive, UDP for what goes stale.

If SixM ever needs encryption on the datagrams too, QUIC datagrams (RFC 9221) are the way to get it, and this design
does not stand in the way: the datagram contents below would not change.

## Binding a player's UDP address

The server listens for UDP on the same address and port as its TCP endpoint (`30120` by default). `sv_udp false`
turns UDP off.

1. In `welcome`, a server with UDP on adds `"udp": { "key": "<16 hex digits>" }`. The key is 64 random bits, new for
   each connection. Only the client that opened that WebSocket learns it.
2. The client sends a **bind** datagram from its own UDP socket to the server's port: the key, then the byte `0x10`,
   then zeros up to 64 bytes. It sends it again every 250 ms until it gets an answer, at most 12 times (3 s).
3. The server looks the key up. An unknown key gets no answer at all. A known key binds that player to the
   datagram's source address, and the server answers with a **bind ack**: the key, then the byte `0x11` (9 bytes,
   smaller than the bind, so a spoofed bind cannot be used for amplification; and a spoofed bind cannot know the key).
4. On the ack, the client tells the server over the WebSocket: `{ "t": "udp", "ok": true }`. From then on the server
   sends snapshots over UDP, and the client may send its states over UDP.
5. Without an ack after 3 s, the client sends `{ "t": "udp", "ok": false }` and everything stays on the WebSocket.

Step 4 matters: a working bind means the client can reach the server, but only the ack shows that the server's
datagrams reach the client, through its NAT.

**While bound, the client binds again every 5 s.** That keeps the NAT mapping open even when nothing else flows (a
player alone gets no snapshots), and it follows an address change: the server moves the player to a new address
only on a bind, never on an ordinary datagram. When a rebind goes unanswered for 3 s, the client says `ok: false`, and
both sides go back to the WebSocket for the rest of the connection.

## Datagrams

| Direction | Layout | Size |
|---|---|---|
| client → server | `key` u64, `0x13`, `seq` u32, `ack` u32, then one binary frame (`STATE` or `ENTITY_STATE`), or nothing | 17 + frame |
| server → client | `key` u64, then one `SNAPSHOT` frame or one fragment of one | 8 + frame |
| either | `key` u64, then `0x10` (bind, padded to 64 bytes) or `0x11` (bind ack) | 64 / 9 |

- `key` comes first so that a datagram from anyone else costs one map lookup and is then dropped.
- `seq` counts the client's datagrams. The server drops any datagram not newer than the last one it took from that
  player (serial-number arithmetic, as `STATE` already does). This makes `ENTITY_STATE` safe against reordering,
  which it is not today, because a WebSocket never reorders.
- The type byte after the key tells a bind from data; without it, the first byte of `seq` could look like a bind.
- `ack` is the tick of the newest snapshot the client has applied (see below). A client with nothing to send still
  sends a 17-byte datagram when it applied a new snapshot, so the server learns what it has. At 20 Hz that is 340
  bytes a second.
- **States are repeated.** On the WebSocket a state is sent once, when it changes. Over UDP a lost one would never
  be sent again, and the others would see the player stop short of where they stopped. So the client sends its state
  every tick for 0.5 s after a change, then once a second; owned entities the same. Snapshots need no such rule:
  each one carries the current state of everything in range.
- The binary frames inside are the ones of [protocol.md](protocol.md#binary-frames), unchanged except for the
  snapshot header below. The same bytes are valid on the WebSocket.

## Snapshots that survive loss

Since #30 a snapshot holds only what changed since the **last snapshot sent**. That only works when every snapshot
arrives. Over UDP, the server instead encodes against the **last snapshot the client acknowledged**:

- The snapshot header gains `base`, a u32: the tick of the snapshot this one is relative to, or `0` for none (every
  entry complete).
- The server keeps the last 32 snapshots it sent each player (1.6 s at 20 Hz), as baselines. It encodes against the
  newest one the client acknowledged, if it still has it, and otherwise against nothing.
- The client keeps the last 32 snapshots it applied. It decodes against the one `base` names. When it no longer has
  it, the snapshot is dropped and not acknowledged; a later one will name a base it has, or none.
- The client applies a snapshot only if its tick is newer than the last applied one. An older one that arrives late
  is dropped.

On the WebSocket nothing is lost, so the server keeps using the last snapshot sent as `base`, and nothing changes in
size. The one exception is the switch back from UDP: the last snapshot sent may have been a lost datagram, so the
first one over the WebSocket is encoded against the last acknowledged one (or none). A still player costs the same 3 bytes as since #30 as long as the client keeps acknowledging. A lossy link costs
more, because the base is older, but never stalls: the cost of a lost datagram is bytes, not waiting.

**Large snapshots.** A datagram over about 1200 bytes risks being dropped or fragmented by the network, so the server
splits bigger snapshots itself: each piece is the key, `0x12`, the tick u32, the piece number u8 and the piece count
u8, then up to 1185 bytes of the frame (1200 in all). The client puts the pieces back together and drops a snapshot that is missing
one; it was not acknowledged, so the next snapshot is encoded against an older base. A snapshot that would take more
than 32 pieces (about 37 KB) goes over the WebSocket instead. That happens only on the first snapshot of a crowded
area, which then becomes the base.

## What the server checks

- A datagram whose key is unknown, or whose length cannot be a header plus a frame: dropped, nothing answered.
- A datagram from an address other than the player's bound one: dropped, even with the right key (only a bind moves
  the player).
- Binds: at most one per 100 ms per player; the rest are dropped.
- The frames inside go through the same checks as on the WebSocket (state rate, sanity, speed, owner and epoch), with
  the same strikes.
- UDP traffic counts as activity for the heartbeat, which stays on the WebSocket.

## Security

The datagrams are not encrypted, like the WebSocket without a TLS proxy. The key keeps off-path attackers out:
they would have to guess 64 random bits per connection. Someone who can read the traffic can read the key, as they
can read everything else already.

Behind a TLS proxy (`wss://`) the WebSocket is encrypted but the datagrams would not be. A client connecting with
`--secure` therefore does not use UDP unless told to (`--udp`). The server owner can also turn UDP off.

## Configuration

| Where | Setting | Default | Meaning |
|---|---|---|---|
| server | `sv_udp` | `true` | Listen for UDP on the TCP endpoint's address and port |
| client | `--udp` / `--no-udp` | on, off with `--secure` | Try UDP after joining |
| C interface | `sixm_options.udp` | `1` | The same, for a host program |

Hosting gets a second firewall rule and port forward: **UDP 30120** next to TCP 30120.

## Steps

1. **Snapshot bases** (protocol 6): `base` in the snapshot header and the server's and the client's 32-snapshot
   histories. Over the WebSocket the base is always the last snapshot sent, so nothing about UDP yet, and tests can
   already decode against older bases.
2. **UDP**: the server socket, binding, the datagrams above, splitting large snapshots, falling back, and the
   settings. Tested with a proxy in the tests that drops, duplicates and reorders datagrams.
3. **Embedding**: `sixm_options.udp`, and whether the connection uses UDP in `sixm_client_status` details.

## Open questions

- A path that works for binds but drops most other datagrams is not detected: snapshots get more expensive but keep
  coming. A server-side rule (too few acknowledgements: back to the WebSocket) may be worth adding after measuring.
- The history length (32) and the piece size (1180 bytes) are guesses, to measure.
- Sending `STATE` over UDP is the main gain for the other players' view; snapshots over UDP are the main gain for
  one's own. Both are in step 2; either could go first if step 2 is too large to review.
