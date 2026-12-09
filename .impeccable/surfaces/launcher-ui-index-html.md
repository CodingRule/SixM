---
version: 1
slug: "launcher-ui-index-html"
primary_target: "launcher/ui/index.html"
related_targets: ["launcher/ui/styles.css","launcher/ui/app.js"]
---

# SixM launcher window

Scope: the whole launcher window (`launcher/ui/`). Visitor mode: Operate.

Audience and job: players finding and joining a server; server owners and resource developers testing their own servers from the console. Equal weight.

Task: scan the list, search or filter it, pick a server, read what it is, join it. Or press F8 and type `connect host:port`.

Content: live rows from the servers themselves (name, players, ping, tags, resources). No public servers exist yet, so the empty state is the common first sight and must teach the three ways in: add a master list, connect directly, or press F8.

Constraints: no game is attached to a connection; say so at the Connect action and in the status bar. Static HTML/CSS/JS, no framework. System fonts only. Everything keyboard reachable.

Unresolved: what "Play" looks like once a game can be attached.

## Direction contract

THESIS: A server list read like a coastal chart at night: where each server lies and how deep the water is to it. It refuses the category's neon-on-black game launcher and its grid of promotional tiles.

OWN-WORLD: The night palette of a ship's chart display. Near-black water ground with a blue cast; panels in dark land khaki; a fixed six-step depth-blue ramp as the only blues; chart magenta, the logo's own magenta, for selection, focus and the one primary action; coral and orange from the logo only for live states (connecting, warning). Upright sans for names and for the launcher's own words; italic for what a server reports about itself right now (tags, player counts, ping, who is on), as charts set soundings and water names in italic. Favourites and the open console use ink, not magenta or orange. Tabular figures everywhere. Hairline rules, square corners with a 2px ease, no glow, no gradient fills.

STORY: The player sees which servers exist and how far each is, picks one, reads its particulars, and joins knowing whether a game is behind it. A developer presses F8 and is in a transcript of everything the server's scripts said.

FIRST VIEWPORT: A 68px left rail with 11px labels (logo, Servers, Favourites, Recent, then Console and Settings at the foot). A toolbar with search, filter toggles and Refresh. The server table fills the middle: favourite star, name with tags beneath, players as a figure and a ruled scale bar, ping as a sounding. A 320px detail panel on the right for the selected row, holding the Connect action. The list's foot carries the count and the depth key for ping. A 28px status bar along the bottom. The console slides up over the lower half on F8.

FORM: candidate 5 of 7, the nautical chart, in its night rendition. seed:1ede2aa28891c170. Signature move: ping as a sounding, an italic tabular figure on a depth tint that deepens with latency. Raised by the exposure-record challenger's discipline: the depth ramp is the only tonal blue scale, no off-ramp blues anywhere.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
