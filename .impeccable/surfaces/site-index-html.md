---
version: 1
slug: "site-index-html"
primary_target: "site/index.html"
related_targets: ["site/site.css","site/site.js","site/servers/index.html"]
---

# Surface: SixM public site home (site/index.html)

Mode: Persuade. Established world: Night Chart (DESIGN.md), at reading scale.

## Scope

The home page of the GitHub Pages site. The community server list moves to `site/servers/index.html` unchanged in function; `servers.json` stays at the site root because the launcher reads it there.

## Audience and job

- Server owners, scripters and contributors who heard "GTA VI multiplayer" and want to know what is real.
- Players checking whether they can play yet (they cannot; the page says so first).
- Action (owner's answer): go to GitHub, and join the Discord (https://discord.gg/PnhYQFfXGn). Download is secondary.
- Proof on hand: the feature table in README.md, real code from the README's first resource, the launcher's real `help` output, the live `servers.json`.
- Constraints: no fake servers, no fake player counts, no invented claims, no web fonts, no screenshots showing a test server.

## Direction contract

THESIS: The page is an honest survey. It shows what SixM does today as surveyed water and what does not exist yet as blank, dashed, unsurveyed water. It refuses the category default of a hero promising gameplay over a feature-card grid.

OWN-WORLD: Night Chart. Near-black water, khaki land for chrome and notes, pale ink, depth-blue contour lines, chart magenta only on the primary action, focus and links. A double neatline frames the chart; solid position marks for surveyed, hollow for reported, dashed for unsurveyed. Hairlines, 2px corners, system sans and system mono.

STORY: The visitor learns in seconds that SixM is a real, working server, scripting system and launcher, and that the in-game part is not started. They believe it because the page marks its own gaps. They go to GitHub or the Discord.

FIRST VIEWPORT: Left, the h1 naming the product and category, one paragraph, the primary button "SixM on GitHub" with "Join the Discord" beside it and a download link under them. Right, taking about 7 of 12 columns, the survey chart: Surveyed (five items over contour lines), Reported (two), Unsurveyed (three, on blank water behind a dashed limit).

FORM: "Surveyed / unsurveyed", position 3 of 7 on the ordered list, dealt as the lead. seed:dd209cf7db73228c. Signature motion: the contour lines are drawn once on load; nothing else moves.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance

## Unresolved

- A real launcher screenshot with the public (empty) list would be stronger proof than the console transcript; none is captured yet.
