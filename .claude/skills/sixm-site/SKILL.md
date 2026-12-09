---
name: sixm-site
description: Use when changing the SixM website on GitHub Pages or the community server list: pages in site/, entries in servers/, the build script, SEO tags, or the publish workflow.
---

# The SixM site

Live at <https://codingrule.github.io/SixM/>. Sources in `site/`; server entries in `servers/`. Docs:
`docs/server-list.md`, `servers/README.md`.

## How it is built

`python site/build.py --out <folder>` (standard library only):

- copies `site/`, skipping files that start with `_`;
- fills each page: `<!--#header-->` and `<!--#footer-->` from `_header.html` / `_footer.html`, `{{root}}`,
  `{{site}}`, `{{version}}` (from `Cargo.toml`), `{{cur:name}}` on the current page's link;
- adds `?v=<content hash>` to `site.css` and `site.js` addresses, so a browser never pairs a new page with an
  old stylesheet;
- writes `servers.json` from `servers/*.json` and `sitemap.xml` from the pages named `index.html`.

`python site/build.py --check` only validates `servers/`. An unknown placeholder fails the build.

To look at it: build into `dist/site` (ignored by git) and serve that folder.

## Pages

- `index.html`: the home page. `servers/index.html`: the list. `404.html` uses `/SixM/` links because it is
  served for any missing path.
- `og.png` is a 1200x630 capture of `_og.html`.
- **`servers.json` stays at the site root.** Every launcher reads it from there.

## Rules

- No made-up servers, counts or claims. The home page reads the real list; an empty list says so.
- The `help` block on the home page is the launcher's real output (`console::HELP`). Keep them identical.
- The questions on the home page and the `FAQPage` JSON-LD must match word for word.
- The policy is `default-src 'self'`: no inline styles, no inline scripts, nothing from other hosts. JSON-LD
  blocks are data and are allowed.
- System fonts only.
- A server entry is one file with `address` and optionally `secure`. Nothing else is read.

## Publishing

A push to `main` touching `servers/`, `site/` or `Cargo.toml` runs `server-list.yml` and deploys to Pages.
If a deploy fails with an artifact error, start a **new** run from the workflow; re-running the failed one
uploads a second artifact and fails again.

There is no `robots.txt`: under `/SixM/` crawlers would not read it. The sitemap is submitted in Search
Console.
