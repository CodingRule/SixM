# Server lists

A launcher has to learn which servers exist. It reads **master lists** for that. There are two kinds, and a
launcher can read any number of either.

| | Community list (default) | Live master (`sixm-master`) |
|---|---|---|
| What it is | A file published from the SixM repository | A small server program |
| How a server gets on it | Its owner adds a file by pull request | It announces itself once a minute |
| What the list holds | Addresses only | Addresses and what each server last said about itself |
| Who runs it | GitHub Pages | Whoever starts `sixm-master` |
| State | In use | Works and is tested; nobody runs a public one yet |

Either way, **the launcher asks each server directly** for its name, players and ping before showing it. A list
cannot make a server look fuller or closer than the server itself reports.

## The community list

Published at <https://derpyleader.github.io/SixM/servers/> and read by every launcher by default
(`https://derpyleader.github.io/SixM/servers.json`).

To add your server, put one small file in the [`servers/`](../servers/README.md) folder of the repository and open
a pull request. The file holds your address and nothing else:

```json
{
  "address": "play.example.com:30120"
}
```

[`servers/README.md`](../servers/README.md) has the steps and the rules. A check runs on every pull request, and a
merge publishes the list within a few minutes.

This is a stopgap until there is an official live list. It needs a maintainer to merge each addition, and a dead
server stays listed until someone removes its file.

### The file a launcher reads

```json
{
  "servers": [
    { "address": "play.example.com:30120", "secure": false }
  ]
}
```

Any address ending in `.json` is read as such a file, so you can publish your own list anywhere that serves a
file and add it in the launcher's Settings.

## A live master

`sixm-master` is the list as a program. Servers announce themselves to it, so nobody has to merge anything, and a
server that stops announcing disappears after about three minutes.

```sh
sixm-master --port 30110
```

A server lists itself by naming the master in `server.cfg`:

```
sv_master "http://list.example.com:30110"
```

and players add `http://list.example.com:30110` as a master list in the launcher.

### What keeps the list honest

- **The master checks every announcement.** It connects back to the address the announcement came from and asks
  the server who it is. A server nobody can reach, or something that is not a SixM server, is not listed.
- **Nobody can list someone else's address.** The master only ever connects to the address that announced. A
  server may ask to be listed under a host name (`sv_listing_address "play.example.com:443"`), and the master
  accepts that only when the name resolves to the announcing address.
- **Limits.** One address may announce every few seconds at most and list up to 8 servers; the list holds 5,000.

### Options

| Option | Meaning |
|---|---|
| `-H`, `--host <address>` | Address to listen on (default `0.0.0.0`) |
| `-p`, `--port <number>` | Port (default `30110`) |
| `--proxy <ip>` | A reverse proxy whose `X-Forwarded-For` is believed. Needed when the master sits behind one, or every server looks like the proxy |
| `--ttl <seconds>` | Drop a server this long after its last announcement (default `200`) |

### The protocol

Two HTTP requests.

`POST /announce` from a game server:

```json
{ "port": 30120 }
```

optionally with `"address": "play.example.com:443"` and `"secure": true`. The answer is
`{"ok": true, "address": "203.0.113.5:30120"}`, or `{"ok": false, "error": "..."}`.

`GET /servers.json` from a launcher:

```json
{
  "servers": [
    {
      "address": "203.0.113.5:30120", "secure": false,
      "name": "My Server", "build": "0.4.0", "protocol": 3,
      "clients": 3, "maxClients": 32,
      "tags": ["rp"], "vars": {}, "resources": ["chat"], "age": 12
    }
  ]
}
```

### Not tested

A master on the public internet, a master behind a reverse proxy (the `--proxy` path has no test of its own), and
more than a handful of servers.

## Server settings

| Setting | Meaning |
|---|---|
| `sv_master "<url> [<url> ...]"` | Live masters to announce to. Without it the server announces nowhere |
| `sv_listing_address "<host:port>"` | The address players should use instead of the bare IP. It must resolve to this server |
| `sv_listing_secure true` | That address is served with TLS (a reverse proxy in front of the server) |

The community list needs none of these: it is a file, and the server does not know it is on it.
