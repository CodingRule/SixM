# The community server list

Every `.json` file in this folder is one SixM server. Together they are the list the SixM launcher shows by default,
published at <https://derpyleader.github.io/SixM/servers/>.

This is a stopgap until SixM has an official live list. It is deliberately simple: a file with your address.

## Add your server

1. Make sure your server is reachable from the internet on its port (`30120` unless you changed it). Open
   `http://<your address>:<port>/info.json` from another network: if that shows your server, players can reach it.
2. Add a file to this folder, named after your server: lower-case letters, digits and hyphens, ending in `.json`.
   For example `servers/sunny-keys-rp.json`:

   ```json
   {
     "address": "play.example.com:30120"
   }
   ```

   If your server is behind a TLS reverse proxy, say so:

   ```json
   {
     "address": "play.example.com:443",
     "secure": true
   }
   ```

3. Open a pull request. A check runs on it and says what is wrong if anything is. Once it is merged, your server is
   in the list within a few minutes.

## What goes in the file, and what does not

Only `address` (with its port) and, optionally, `secure`. Nothing else is read, and a file with other fields is
refused.

**Your server's name, player count, tags and ping are not written here.** The launcher asks your server for them
directly, every time someone refreshes, so the list cannot show a number your server does not report. If your
server is down, the launcher shows it as not answering.

The address must be public: a private or local address (`192.168.x.x`, `127.0.0.1`, `localhost`) is refused.

## Remove your server

Open a pull request that deletes your file.

## Rules

- One file per server, added by whoever runs it.
- The server must be a SixM server and must be up most of the time. Entries that stay dead are removed.
- Listing here does not mean SixM's maintainers checked, run or endorse the server.

## For maintainers

`python site/build.py --check` validates this folder. `python site/build.py --out _site` builds the page and
`servers.json`. The `Server list` workflow does both: the check on pull requests, the build and deploy on `main`.
