#!/usr/bin/env python3
"""Builds the SixM site and the community server list.

Reads every servers/<name>.json, checks it, and writes:

    <out>/servers.json   {"servers": [{"address": "host:port", "secure": false}, ...]}
    <out>/index.html     the home page, and the rest of site/ (servers/ is the list's page)
    <out>/sitemap.xml

site/og.png, the picture shown when a link is shared, is a 1200x630 capture of
site/_og.html. Files starting with an underscore are not published.

The list only holds addresses. A launcher asks each server itself for its
name, players and ping, so nothing here can claim numbers a server does not
have.

    python site/build.py --check        validate only (pull requests)
    python site/build.py --out _site    validate and build (deploys)

Standard library only.
"""
import argparse
import hashlib
import ipaddress
import json
import re
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SERVERS = ROOT / "servers"
SITE = ROOT / "site"

FILE_NAME = re.compile(r"^[a-z0-9][a-z0-9-]{1,39}\.json$")
HOST = re.compile(r"^(?=.{1,253}$)([A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?)(\.[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?)+$")
MAX_FILE_BYTES = 1024
MAX_SERVERS = 2000
ALLOWED_KEYS = {"address", "secure"}


def split_address(address):
    """'host:port' or '[v6]:port' -> (host, port), or None."""
    if address.startswith("["):
        host, _, rest = address[1:].partition("]")
        if not rest.startswith(":"):
            return None
        port = rest[1:]
    else:
        host, sep, port = address.rpartition(":")
        if not sep or ":" in host:
            return None
    if not port.isdigit() or not 1 <= int(port) <= 65535 or port != str(int(port)):
        return None
    return host, int(port)


def check_entry(path):
    """Returns ({'address', 'secure'}, None) or (None, why it is refused)."""
    if not FILE_NAME.match(path.name):
        return None, "the file name must be lower-case letters, digits and hyphens, 2 to 40 long, ending in .json"
    raw = path.read_bytes()
    if len(raw) > MAX_FILE_BYTES:
        return None, f"larger than {MAX_FILE_BYTES} bytes"
    try:
        entry = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        return None, f"not valid JSON ({error})"
    if not isinstance(entry, dict):
        return None, "must be a JSON object"
    extra = sorted(set(entry) - ALLOWED_KEYS)
    if extra:
        return None, f"unknown field(s): {', '.join(extra)}. Only address and secure are read"
    address = entry.get("address")
    if not isinstance(address, str):
        return None, 'needs "address": "host:port"'
    secure = entry.get("secure", False)
    if not isinstance(secure, bool):
        return None, '"secure" must be true or false'
    parts = split_address(address)
    if parts is None:
        return None, f'"{address}" is not host:port (the port is required, for example play.example.com:30120)'
    host, port = parts
    try:
        ip = ipaddress.ip_address(host)
    except ValueError:
        ip = None
    if ip is not None:
        # An address only the owner can reach has no place in a public list,
        # and would make every launcher knock on its own network.
        if not ip.is_global:
            return None, f"{host} is not a public address"
    elif not HOST.match(host) or host.lower().endswith((".local", ".localhost", ".internal", ".lan", ".home", ".test", ".example", ".invalid")):
        return None, f"{host} is not a public host name"
    host = host.lower()
    return {"address": f"[{host}]:{port}" if ":" in host else f"{host}:{port}", "secure": secure}, None


def collect():
    servers, errors, seen = [], [], {}
    files = sorted(p for p in SERVERS.iterdir() if p.is_file() and p.suffix == ".json") if SERVERS.is_dir() else []
    if len(files) > MAX_SERVERS:
        errors.append(f"servers/: more than {MAX_SERVERS} files")
    for path in files[:MAX_SERVERS]:
        entry, why = check_entry(path)
        if why:
            errors.append(f"servers/{path.name}: {why}")
        elif entry["address"] in seen:
            errors.append(f"servers/{path.name}: {entry['address']} is already listed by servers/{seen[entry['address']]}")
        else:
            seen[entry["address"]] = path.name
            servers.append(entry)
    return servers, errors


SITE_URL = "https://derpyleader.github.io/SixM/"
STATIC = {".css", ".js", ".svg", ".png", ".txt", ".ico"}


def version():
    """The workspace version from Cargo.toml."""
    match = re.search(r'^version\s*=\s*"([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M)
    if not match:
        raise SystemExit("error: no version in Cargo.toml")
    return match.group(1)


def write_site(out):
    """Copies site/ to out, filling in the pages' shared parts, and writes sitemap.xml.

    A page may hold <!--#header--> and <!--#footer--> (site/_header.html, site/_footer.html),
    {{root}} (the way back to the site's top folder), {{site}} (its public address),
    {{version}}, and {{cur:name}} on a link to the page called name.
    """
    parts = {name: (SITE / f"_{name}.html").read_text(encoding="utf-8").rstrip("\n") for name in ("header", "footer")}
    release = version()
    stamps = {kind: hashlib.sha256((SITE / f"site.{kind}").read_bytes()).hexdigest()[:10] for kind in ("css", "js")}
    pages = []
    for item in sorted(SITE.rglob("*")):
        relative = item.relative_to(SITE)
        if not item.is_file() or item.name.startswith("_") or "__pycache__" in relative.parts:
            continue
        target = out / relative
        if item.suffix == ".html":
            depth = len(relative.parts) - 1
            # The not-found page is served for any missing path, so its links start at the site's top.
            root = "/SixM/" if relative.name == "404.html" else "../" * depth
            name = "home" if relative == Path("index.html") else relative.parts[0].removesuffix(".html")
            text = item.read_text(encoding="utf-8")
            for part, body in parts.items():
                text = text.replace(f"<!--#{part}-->", body)
            text = re.sub(r"\{\{cur:([a-z0-9-]+)\}\}", lambda m: ' aria-current="page"' if m.group(1) == name else "", text)
            text = text.replace("{{root}}", root or "./").replace("{{site}}", SITE_URL).replace("{{version}}", release)
            # A browser keeps site.css and site.js for a while. Their address carries a mark of
            # their content, so a page never gets an older copy than the one it was written for.
            text = re.sub(r'((?:href|src)="[^"/]*(?:\.\./|/SixM/)?site\.(css|js))"', lambda m: f'{m.group(1)}?v={stamps[m.group(2)]}"', text)
            left = re.search(r"\{\{[^}]*\}\}|<!--#", text)
            if left:
                raise SystemExit(f"error: site/{relative.as_posix()}: unknown placeholder {left.group(0)}")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text, encoding="utf-8", newline="\n")
            if relative.name == "index.html":
                pages.append("/".join(relative.parts[:-1]) + ("/" if depth else ""))
        elif item.suffix in STATIC:
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(item, target)
    urls = "".join(f"  <url><loc>{SITE_URL}{page}</loc></url>\n" for page in sorted(pages))
    (out / "sitemap.xml").write_text(
        '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n'
        f"{urls}</urlset>\n",
        encoding="utf-8",
        newline="\n",
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--check", action="store_true", help="validate only")
    parser.add_argument("--out", help="folder to write the site to")
    args = parser.parse_args()
    if not args.check and not args.out:
        parser.error("give --check or --out <folder>")

    servers, errors = collect()
    for error in errors:
        print(f"error: {error}", file=sys.stderr)
    if errors:
        return 1
    print(f"{len(servers)} server(s) listed")
    if args.out:
        out = Path(args.out)
        write_site(out)
        (out / "servers.json").write_text(json.dumps({"servers": servers}, indent=1) + "\n", encoding="utf-8")
        (out / ".nojekyll").write_text("", encoding="utf-8")
        print(f"wrote {out / 'servers.json'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
