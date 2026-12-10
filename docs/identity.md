# Player keys

> [!NOTE]
> Part 2 of [#9](https://github.com/CodingRule/SixM/issues/9). Part 1 made bans last across restarts; this gives
> players an identifier that does not change with their address.

Until now a player's only identifier was their address, `ip:203.0.113.7`. A ban followed the address: someone on a
shared or changing address could be caught by another's ban, or get past their own. Names are not unique and prove
nothing.

Now a client can hold a **player key**, an Ed25519 key pair it makes once and keeps. When it joins a server it
proves it holds the key, and the server adds a second identifier:

```
ip:203.0.113.7
key:3b6a27bcceb6a42d62a3a8d02a6f0d73653215771de243a63ac048a18b59da29
```

The `key:` part is the public key in hex. It is the same on every server and after every address change, for as
long as the player keeps the key. Resources see it in `GetPlayerIdentifiers`, and `ban`, `BanIdentifier` and the
rest take it like any identifier.

## How the proof works

1. The client opens the WebSocket. The server answers the upgrade with a `Sixm-Challenge` header: 128 random bits,
   new for each connection.
2. The client signs the challenge together with the host it dialled, the value of the `Host` header it sent (for
   example `play.example.com:443`), and puts the proof in its `hello`:
   `"proof": { "key": "<64 hex>", "host": "play.example.com:443", "sig": "<128 hex>" }`.
3. The server checks the signature against the challenge it sent, and checks that the host is one of its own (see
   below). Then it adds `key:<public key>` to the player's identifiers, before bans are looked up and before
   `playerConnecting` runs.

What is signed is the text `SixM player key proof 1`, a zero byte, the challenge, a zero byte and the host in lower
case. The prefix keeps a SixM signature from being taken for a signature over anything else. The server verifies
with `verify_strict`, which also refuses weak keys, whose signatures can be made without the secret, and
signatures altered after signing.

A proof that does not check is refused with `invalid player key proof`, not ignored: a client that sends one
expects to be known by its key. A client that sends none joins with `ip:` only, unless the server requires a key.

Nothing changes for clients and servers that do not know about keys: the header is one an older client does not
read, and `proof` is a field an older server does not read. The protocol version is unchanged.

## Which host

A recorded proof cannot be used again: the next connection gets another challenge. But a server the player joins
could, while the player is joining, open its own connection to another server, pass that server's challenge to the
player, and use the player's answer to join the other server as them. The host in the proof is there to stop this:
the player signed the address of the server they meant to join, and the other server can see it is not its own.

For that, a server must know its own address. It takes, in this order:

1. `sv_playerKeyHosts` in `server.cfg`, the names players reach it by: `sv_playerKeyHosts "play.example.com"`. A
   name without a port matches any port.
2. Otherwise, `sv_listing_address`, the address it publishes in server lists.
3. Otherwise, the `Host` header of the player's own request. That is right for a player who connects directly, and
   catches a proof made for another server by mistake. It does **not** stop a server that relays on purpose,
   because the relaying server writes that header itself.

So a public server whose players' keys grant something (an admin role, an account) should set one of the first
two. Behind a TLS proxy, the proxy must pass the `Host` header on unchanged; Caddy does.

## What it does not do

- **It is not encryption.** On a plain `ws://` connection, someone on the network path who relays the whole
  session in place, with the player dialling the right name, cannot be told apart. `wss://` behind a TLS proxy
  with a real certificate closes that, as it does for everything else on the connection.
- **It is not an account.** A key is only as permanent as the file that holds it. A player who loses it gets a new
  identifier; a banned player can make a new key, as they could change address. Ban both identifiers
  (`ban <player id>` does) and use `sv_requirePlayerKey` if keyless players should stay out.
- **Whoever copies the key file is that player.** On Linux the client creates it readable by its owner only; on
  Windows it gets the permissions of the folder it is in.

## Settings

| Where | Setting | Default | Meaning |
|---|---|---|---|
| server | `sv_requirePlayerKey` | `false` | Refuse players who send no proof (`this server requires a player key`) |
| server | `sv_playerKeyHosts` | empty | The names players reach the server by, comma- or space-separated |
| client | `--key <file>` | none | Prove the key in this file, creating it when missing |
| launcher | | `player.key` beside its settings | Created on the first join, used for every server |
| C interface | `sixm_options.key_file` | `NULL` | The same as `--key`; `NULL` joins without a key |

The key file holds the secret half as 64 hex digits and a newline.
