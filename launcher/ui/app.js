// SixM launcher window. All data comes from the Rust side through `api`;
// outside the app (a browser preview) a stand-in that answers with nothing is used.
"use strict";

const $ = (id) => document.getElementById(id);

/** Create an element. Text is always set as text, never as HTML. */
function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value === undefined || value === null || value === false) continue;
    if (key === "class") node.className = value;
    else if (key === "text") node.textContent = value;
    // Through the CSS object model: the page's policy refuses style attributes.
    else if (key === "style") node.style.cssText = value;
    else if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (key === "hidden" || key === "disabled") node[key] = Boolean(value);
    else node.setAttribute(key, value === true ? "" : String(value));
  }
  for (const child of children.flat(Infinity)) {
    if (child === null || child === undefined || child === false) continue;
    node.append(child.nodeType ? child : document.createTextNode(String(child)));
  }
  return node;
}

function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("aria-hidden", "true");
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  use.setAttribute("href", `#i-${name}`);
  svg.append(use);
  return svg;
}

// ------------------------------------------------------------------- backend

function tauriApi(tauri) {
  const call = tauri.core.invoke;
  return {
    preview: false,
    settings: () => call("get_settings"),
    saveSettings: (playerName, masters) => call("save_settings", { playerName, masters }),
    setFavorite: (address, favorite) => call("set_favorite", { address, favorite }),
    clearHistory: () => call("clear_history"),
    refresh: () => call("refresh"),
    details: (address, secure) => call("details", { address, secure }),
    pings: (servers) => call("pings", { servers }),
    connect: (address, secure) => call("connect", { address, secure }),
    disconnect: () => call("disconnect"),
    exec: (line) => call("exec", { line }),
    state: () => call("get_state"),
    version: () => call("version"),
    quit: () => call("quit"),
    runtime: () => call("get_runtime"),
    saveRuntime: (settings) => call("save_runtime", { settings }),
    listen: (handler) => tauri.event.listen("sixm-event", (event) => handler(event.payload)),
  };
}

/**
 * Outside the app (the page opened in a browser) there is nothing to talk to.
 * This stand-in answers with nothing: no servers, no players, no connection.
 * It exists only so the layout can be looked at; it never invents data.
 */
function previewApi() {
  let settings = { playerName: "Player", masters: [], favorites: [], history: [] };
  let handler = () => {};
  // The runtimes the launcher knows. Nothing is ever found from a browser.
  const runtime = {
    settings: { kind: "", path: "", gameDir: "", profile: "", noMods: false },
    known: [
      { id: "larp", name: "LARP", profiles: ["series-x", "series-s"] },
      { id: "gimzzy", name: "GIMZZY larp", profiles: ["series-x", "series-s"] },
    ],
    name: "", found: false, ready: false, running: false, root: "", version: "", gameDir: "", blocks: [], warnings: [], notes: [],
  };
  const idle = { status: "idle", address: "", secure: false, serverName: "", playerId: 0, playerName: "", ping: -1, players: [], gameAttached: false };
  const log = (level, text) => handler({ type: "log", level, text });
  const noApp = "This is the page opened in a browser, not the SixM launcher, so it cannot reach servers.";
  return {
    preview: true,
    settings: async () => settings,
    saveSettings: async (playerName, masters) => (settings = { ...settings, playerName: playerName.trim() || "Player", masters }),
    setFavorite: async (_address, favorite) => favorite,
    clearHistory: async () => {},
    refresh: async () => ({ servers: [], errors: [], masters: settings.masters.length }),
    details: async () => { throw noApp; },
    pings: async (list) => list.map(() => null),
    connect: async () => { log("error", `Could not join: ${noApp}`); },
    disconnect: async () => { log("info", "Not connected."); },
    exec: async (line) => {
      const text = line.trim();
      if (!text) return "none";
      log("input", text);
      if (text.toLowerCase() === "clear") return "clear";
      log("warn", noApp);
      return "none";
    },
    state: async () => idle,
    version: async () => "",
    quit: async () => {},
    runtime: async () => runtime,
    saveRuntime: async (settings) => {
      runtime.settings = settings;
      const chosen = runtime.known.find((k) => k.id === settings.kind);
      runtime.name = chosen ? chosen.name : "";
      runtime.blocks = chosen ? [noApp] : [];
      return runtime;
    },
    listen: async (h) => { handler = h; },
  };
}

const api = window.__TAURI__ ? tauriApi(window.__TAURI__) : previewApi();

// --------------------------------------------------------------------- state

const view = {
  section: "servers", // servers | favorites | recent | settings
  servers: [],
  errors: [],
  masters: 0,
  loading: true,
  query: "",
  hideEmpty: false,
  hideFull: false,
  sort: { key: "players", dir: -1 },
  selected: null, // address
  details: null, // { address, loading, error, players, server }
  session: { status: "idle", address: "", players: [], ping: -1 },
  settings: { playerName: "Player", masters: [], favorites: [], history: [] },
  draftMasters: [],
};

// ---------------------------------------------------------------- the browser

/** Depth step for a ping: shallow water is close. */
function depth(ping) {
  if (ping === null || ping === undefined) return null;
  if (ping < 30) return 1;
  if (ping < 60) return 2;
  if (ping < 100) return 3;
  if (ping < 150) return 4;
  if (ping < 250) return 5;
  return 6;
}

function sounding(server) {
  if (!server.online) return el("span", { class: "sounding none", title: "No answer" }, "–");
  const step = depth(server.ping);
  if (step === null) return el("span", { class: "sounding wait", title: "Measuring" }, "·");
  return el("span", { class: `sounding d${step}`, title: `${server.ping} ms` }, String(server.ping));
}

function matches(server, query) {
  if (!query) return true;
  const hay = [server.name, server.address, ...server.tags, ...server.resources].join(" ").toLowerCase();
  return query.toLowerCase().split(/\s+/).every((word) => hay.includes(word));
}

function visibleServers() {
  let list = view.servers.filter((s) => matches(s, view.query));
  if (view.section === "favorites") list = list.filter((s) => s.favorite);
  if (view.section === "recent") list = list.filter((s) => s.lastJoined > 0);
  if (view.hideEmpty) list = list.filter((s) => !s.online || s.clients > 0);
  if (view.hideFull) list = list.filter((s) => !s.online || s.clients < s.maxClients);
  const { key, dir } = view.sort;
  const value = {
    name: (s) => s.name.toLowerCase(),
    players: (s) => (s.online ? s.clients : -1),
    ping: (s) => (s.online && s.ping !== null ? s.ping : Number.MAX_SAFE_INTEGER),
  }[key];
  if (view.section === "recent") return list.sort((a, b) => b.lastJoined - a.lastJoined);
  return list.sort((a, b) => {
    // Servers that did not answer always sink to the bottom.
    if (a.online !== b.online) return a.online ? -1 : 1;
    const [x, y] = [value(a), value(b)];
    return (x < y ? -1 : x > y ? 1 : a.name.localeCompare(b.name)) * (x === y ? 1 : dir);
  });
}

function serverRow(server) {
  const selected = server.address === view.selected;
  const full = server.online && server.maxClients > 0 && server.clients >= server.maxClients;
  const share = server.maxClients > 0 ? Math.min(1, server.clients / server.maxClients) : 0;
  const fill = el("b");
  fill.style.width = `${Math.round(share * 100)}%`;
  return el("tr", {
    class: server.online ? "" : "offline",
    tabindex: selected ? 0 : -1,
    "aria-selected": selected ? "true" : "false",
    "data-address": server.address,
  },
    el("td", { class: "c-fav" },
      el("button", {
        class: "fav", "aria-pressed": server.favorite ? "true" : "false",
        title: server.favorite ? "Remove from favourites" : "Add to favourites",
        "data-fav": server.address,
      }, icon("star"), el("span", { class: "sr", text: server.favorite ? "Favourite" : "Not a favourite" }))),
    el("td", { class: "c-name" },
      el("div", { class: "name" }, el("span", { text: server.name }), server.secure && icon("lock")),
      el("div", { class: "sub" },
        el("span", { class: "addr", text: server.address }),
        !server.online && el("span", { class: "quiet", text: "no answer" }),
        server.online && !server.compatible && el("span", { class: "flag", text: "different version" }),
        server.tags.slice(0, 4).map((tag) => el("span", { class: "tag", text: tag })))),
    el("td", { class: "c-players" },
      server.online
        ? el("div", { class: "players" },
            el("span", { class: "count" }, String(server.clients), el("i", { text: ` / ${server.maxClients}` })),
            el("div", { class: `scale${full ? " full" : ""}` }, fill))
        : el("div", { class: "players unknown", text: "unknown" })),
    el("td", { class: "ping" }, sounding(server)));
}

function emptyState() {
  const has = view.servers.length > 0;
  if (view.loading) return null;
  if (has) {
    const what = { favorites: "No favourites match.", recent: "Nothing recent matches.", servers: "No server matches." }[view.section];
    const none = {
      favorites: ["No favourites yet", "Select a server and press the star to keep it here. Favourites are asked directly, so they show up even when no list mentions them."],
      recent: ["You have not joined a server yet", "Servers you join are kept here, most recent first."],
      servers: null,
    }[view.section];
    const anyInSection = view.servers.some((s) => view.section === "servers" || (view.section === "favorites" ? s.favorite : s.lastJoined > 0));
    if (!anyInSection && none) return [el("h2", { text: none[0] }), el("p", { text: none[1] })];
    return [el("h2", { text: what }), el("p", {}, "Try fewer words, or turn off a filter. ", el("button", { class: "link", "data-action": "clear-filters", text: "Clear search and filters" }))];
  }
  if (view.section === "favorites") return [el("h2", { text: "No favourites yet" }), el("p", { text: "Select a server and press the star to keep it here." })];
  if (view.section === "recent") return [el("h2", { text: "You have not joined a server yet" }), el("p", { text: "Servers you join are kept here, most recent first." })];
  const failed = view.errors.length > 0;
  const title = view.masters === 0 ? "No master list is set" : failed ? "The server list could not be read" : "No servers are listed right now";
  const lead = view.masters === 0
    ? "The launcher reads server addresses from a master list, and none is set. There are three ways in."
    : failed
      ? "You can still join a server you know."
      : "The master list answered and has no servers on it. You can still join a server you know.";
  return [
    el("h2", { text: title }),
    el("p", { text: lead }),
    el("ul", { class: "ways" },
      el("li", {}, el("strong", { text: "Connect directly" }), el("span", {}, "Type a server's address in the panel on the right, for example ", el("code", { text: "127.0.0.1:30120" }), ".")),
      el("li", {}, el("strong", { text: "Use the console" }), el("span", {}, "Press ", el("kbd", { text: "F8" }), " and type ", el("code", { text: "connect 127.0.0.1:30120" }), ".")),
      el("li", {}, el("strong", { text: "Add a master list" }), el("span", {}, "Open ", el("button", { class: "link", "data-action": "open-settings", text: "Settings" }), " and add the address of a list."))),
  ];
}

function renderList() {
  const rows = $("rows");
  const empty = $("empty");
  const title = { servers: "Servers", favorites: "Favourites", recent: "Recent" }[view.section] || "Servers";
  $("browser-title").textContent = title;

  if (view.loading && view.servers.length === 0) {
    rows.replaceChildren(...Array.from({ length: 6 }, (_, i) =>
      el("tr", { class: "skeleton" }, el("td"), el("td", {}, el("div", { style: `width:${42 + ((i * 17) % 40)}%` })), el("td", {}, el("div", { style: "width:70%;margin-left:auto" })), el("td", {}, el("div", { style: "width:40px;margin-left:auto" })))));
    empty.hidden = true;
    $("list-count").textContent = "Reading the server list…";
    return;
  }

  const list = visibleServers();
  if (view.selected && !list.some((s) => s.address === view.selected)) {
    // Keep the selection only while its row is on screen.
    if (!view.servers.some((s) => s.address === view.selected)) selectServer(null);
  }
  rows.replaceChildren(...list.map(serverRow));
  if (!rows.querySelector('tr[tabindex="0"]') && rows.firstElementChild) rows.firstElementChild.tabIndex = 0;

  const state = list.length === 0 ? emptyState() : null;
  empty.hidden = !state;
  $("servers").hidden = list.length === 0;
  if (state) empty.replaceChildren(...state);

  const online = list.filter((s) => s.online);
  const players = online.reduce((sum, s) => sum + s.clients, 0);
  $("list-count").textContent = list.length === 0 ? "" :
    `${list.length} server${list.length === 1 ? "" : "s"}, ${players} player${players === 1 ? "" : "s"} online` +
    (list.length < view.servers.length ? ` (${view.servers.length} in all)` : "");

  const errors = $("list-errors");
  errors.hidden = view.errors.length === 0;
  errors.replaceChildren(...view.errors.map((e) => {
    const at = e.indexOf(": ", 8);
    const [url, why] = at > 0 ? [e.slice(0, at), e.slice(at + 2)] : ["", e];
    return el("li", {},
      url ? `The server list at ${url} could not be read (${why}). ` : `A server list could not be read (${why}). `,
      "Press Refresh to try again, or change the list in ",
      el("button", { class: "link", "data-action": "open-settings", text: "Settings" }), ".");
  }));

  for (const th of document.querySelectorAll(".servers th[aria-sort]")) {
    const key = th.querySelector("button").dataset.sort;
    th.setAttribute("aria-sort", key !== view.sort.key ? "none" : view.sort.dir > 0 ? "ascending" : "descending");
  }
}

async function refresh() {
  const button = $("refresh");
  button.classList.add("busy");
  button.disabled = true;
  view.loading = true;
  renderList();
  try {
    const listing = await api.refresh();
    view.servers = listing.servers;
    view.errors = listing.errors;
    view.masters = listing.masters;
  } catch (error) {
    view.errors = [String(error)];
  }
  view.loading = false;
  button.classList.remove("busy");
  button.disabled = false;
  renderList();
  renderDetail();
  measure();
}

/** Ask the first servers that have no ping yet how far away they are. */
async function measure() {
  const wanted = view.servers.filter((s) => s.online && s.ping === null).slice(0, 48);
  if (wanted.length === 0) return;
  let pings;
  try { pings = await api.pings(wanted.map((s) => [s.address, s.secure])); } catch { return; }
  wanted.forEach((server, i) => {
    const live = view.servers.find((s) => s.address === server.address);
    if (live && pings[i] !== null && pings[i] !== undefined) live.ping = pings[i];
  });
  renderList();
}

// ----------------------------------------------------------------- the detail

function selectServer(address) {
  view.selected = address;
  view.details = address ? { address, loading: true } : null;
  renderDetail();
  if (!address) return;
  const server = view.servers.find((s) => s.address === address);
  api.details(address, server ? server.secure : false).then(
    (details) => {
      if (view.selected !== address) return;
      view.details = { address, loading: false, ...details };
      // What the server just said is fresher than the list.
      const row = view.servers.find((s) => s.address === address);
      if (row) Object.assign(row, { ...details.server, favorite: row.favorite, lastJoined: row.lastJoined });
      renderList();
      renderDetail();
    },
    (error) => {
      if (view.selected !== address) return;
      view.details = { address, loading: false, error: String(error) };
      renderDetail();
    });
}

function joinBlock(server) {
  const session = view.session;
  const here = session.address === server.address && session.status !== "idle";
  if (here && session.status === "connected") {
    return el("div", { class: "join" },
      el("button", { class: "btn danger wide", "data-action": "disconnect", text: "Disconnect" }),
      el("p", {}, el("strong", { text: "You are connected. " }), "Press ", el("kbd", { text: "F8" }), " to see what the server's scripts print and to type commands."));
  }
  if (here) {
    return el("div", { class: "join" },
      el("button", { class: "btn wide", "data-action": "disconnect", text: "Stop connecting" }),
      el("p", { text: "Waiting for the server to answer." }));
  }
  if (server.online && !server.compatible) {
    return el("div", { class: "join" },
      el("button", { class: "btn primary wide", disabled: true, text: "Connect" }),
      el("p", { class: "warn", text: `This server speaks protocol ${server.protocol} and this launcher does not. Update whichever is older.` }));
  }
  return el("div", { class: "join" },
    el("button", { class: "btn primary wide", "data-action": "connect", "data-address": server.address, "data-secure": server.secure ? "1" : "", text: "Connect" }),
    el("p", {}, el("strong", { text: "No game is attached yet. " }), "Connecting joins the server with SixM's own client: you see its players and script output in the console, not a game window."));
}

function directConnect() {
  return el("div", { class: "direct" },
    el("h2", { text: "Connect directly" }),
    el("p", { text: "Join a server by its address. Select a server in the list to see it here instead." }),
    el("form", { id: "direct-form" },
      el("input", { type: "text", id: "direct-address", "aria-label": "Server address", placeholder: "127.0.0.1:30120", spellcheck: "false", autocomplete: "off" }),
      el("label", { class: "check" }, el("input", { type: "checkbox", id: "direct-secure" }), el("span", { text: "The server uses TLS" })),
      el("p", { class: "field-error", id: "direct-error", role: "alert", hidden: true }),
      el("button", { class: "btn primary wide", type: "submit", text: "Connect" })),
    el("div", { class: "join" }, el("p", {}, el("strong", { text: "No game is attached yet. " }), "A connection shows the server's players and script output in the console, not a game window.")));
}

function renderDetail() {
  const panel = $("detail");
  const server = view.selected && view.servers.find((s) => s.address === view.selected);
  if (!server) return panel.replaceChildren(directConnect());
  const details = view.details && view.details.address === server.address ? view.details : null;
  const step = depth(server.ping);

  const head = el("div", {},
    el("h2", { class: "selectable", text: server.name }),
    el("div", { class: "addr-line selectable" }, server.secure && icon("lock"), el("span", { text: server.address })));

  const facts = el("dl", { class: "facts" },
    el("div", {}, el("dt", { text: "Players" }), el("dd", { text: server.online ? `${server.clients} / ${server.maxClients}` : "–" })),
    el("div", {}, el("dt", { text: "Ping" }), el("dd", { text: step === null ? "–" : `${server.ping} ms` })),
    el("div", {}, el("dt", { text: "Version" }), el("dd", { text: server.build || "–" })));

  const blocks = [];
  if (details && details.loading) {
    blocks.push(el("p", { class: "muted", text: "Asking the server…" }));
  } else if (details && details.error) {
    blocks.push(el("p", { class: "muted", text: "This server did not answer just now, so there is nothing more to show. You can still try to connect." }));
  } else if (details) {
    const people = details.players;
    blocks.push(el("div", { class: "block" },
      el("h3", {}, "Players", el("span", { text: String(people.length) })),
      people.length === 0
        ? el("p", { class: "muted", text: "Nobody is on right now." })
        : el("ul", { class: "people" }, people.slice(0, 60).map((p) => el("li", {}, el("span", { text: p.name }), el("span", { text: p.ping >= 0 ? `${p.ping} ms` : "" }))))));
    if (server.resources.length) {
      blocks.push(el("div", { class: "block" },
        el("h3", {}, "Resources", el("span", { text: String(server.resources.length) })),
        el("ul", { class: "chips" }, server.resources.slice(0, 80).map((r) => el("li", { text: r })))));
    }
    const vars = Object.entries(server.vars || {});
    if (vars.length || server.tags.length) {
      blocks.push(el("div", { class: "block" },
        el("h3", {}, "About"),
        el("dl", { class: "vars" },
          server.tags.length ? [el("dt", { text: "tags" }), el("dd", { text: server.tags.join(", ") })] : [],
          vars.filter(([k]) => k !== "tags").map(([k, v]) => [el("dt", { text: k }), el("dd", { text: v })]))));
    }
  }
  panel.replaceChildren(head, facts, joinBlock(server), ...blocks);
}

// ---------------------------------------------------------------- the console

const consoleState = { history: [], cursor: -1, draft: "", pinned: true, lines: 0 };
const MAX_LINES = 2000;

function stamp() {
  return new Date().toLocaleTimeString("en-GB", { hour12: false });
}

function print(level, text) {
  const log = $("log");
  const placeholder = log.querySelector(".log-empty");
  if (placeholder) placeholder.remove();
  log.append(el("div", { class: `line ${level}` }, el("time", { text: stamp() }), el("span", { text })));
  if (++consoleState.lines > MAX_LINES) { log.firstElementChild.remove(); consoleState.lines--; }
  if (consoleState.pinned) log.scrollTop = log.scrollHeight;
}

function clearConsole() {
  consoleState.lines = 0;
  $("log").replaceChildren(el("p", { class: "log-empty", text: "Nothing here yet. What a server's scripts print shows up in this window." }));
}

function setConsole(open) {
  const panel = $("console");
  panel.hidden = !open;
  $("console-toggle").setAttribute("aria-pressed", open ? "true" : "false");
  if (open) {
    const log = $("log");
    log.scrollTop = log.scrollHeight;
    $("command").focus();
  } else if (panel.contains(document.activeElement)) {
    $("console-toggle").focus();
  }
}

async function run(line) {
  const text = line.trim();
  if (!text) return;
  if (consoleState.history[0] !== text) consoleState.history.unshift(text);
  consoleState.history.length = Math.min(consoleState.history.length, 100);
  consoleState.cursor = -1;
  consoleState.pinned = true;
  let effect = "none";
  try { effect = await api.exec(text); } catch (error) { print("error", String(error)); }
  if (effect === "clear") clearConsole();
  else if (effect === "quit") api.quit();
  else if (effect === "settings") await loadSettings();
  else if (effect === "refresh") { await loadSettings(); refresh(); }
}

// ----------------------------------------------------------------- the status

function renderStatus() {
  const s = view.session;
  $("lamp").dataset.status = s.status;
  const text = $("status-text");
  if (s.status === "connected") {
    text.replaceChildren(
      "Connected to ", el("b", { text: s.serverName }),
      ` as ${s.playerName} #${s.playerId} · `,
      el("i", { text: s.ping >= 0 ? `${s.ping} ms` : "measuring" }),
      ` · ${s.players.length} player${s.players.length === 1 ? "" : "s"} · `,
      s.gameAttached ? "game attached" : "no game attached");
  } else if (s.status === "connecting") {
    text.replaceChildren("Connecting to ", el("b", { text: s.address }), "…");
  } else {
    text.replaceChildren("Not connected");
  }
  $("command").placeholder = s.status === "connected" ? "say hello, or help for the launcher's commands" : "connect 127.0.0.1:30120";
  const leave = $("status-disconnect");
  leave.hidden = s.status === "idle";
  leave.textContent = s.status === "connecting" ? "Stop" : "Disconnect";
}

// --------------------------------------------------------------- the settings

async function loadSettings() {
  view.settings = await api.settings();
  // Favourites and history live in the settings; mirror them onto the rows.
  for (const server of view.servers) {
    server.favorite = view.settings.favorites.includes(server.address);
  }
  renderSettings();
  renderList();
}

function renderSettings() {
  if (document.activeElement !== $("player-name")) $("player-name").value = view.settings.playerName;
  view.draftMasters = [...view.settings.masters];
  renderMasters();
  const count = view.settings.history.length;
  $("history-hint").textContent = count === 0 ? "No servers joined yet." : `${count} server${count === 1 ? "" : "s"} you joined ${count === 1 ? "is" : "are"} kept under Recent.`;
  $("clear-history").disabled = count === 0;
}

function renderMasters() {
  const list = $("masters");
  if (view.draftMasters.length === 0) {
    return list.replaceChildren(el("li", { class: "none", text: "No master list. The server list will be empty." }));
  }
  list.replaceChildren(...view.draftMasters.map((url) =>
    el("li", {}, el("span", { class: "selectable", text: url }),
      el("button", { type: "button", class: "icon-btn", "data-remove-master": url, title: "Remove" }, icon("close"), el("span", { class: "sr", text: `Remove ${url}` })))));
}

function addMaster() {
  const input = $("master-new");
  const error = $("master-error");
  let value = input.value.trim().replace(/\/+$/, "");
  error.hidden = true;
  if (!value) return;
  if (/\s/.test(value) || (value.includes("://") && !/^https?:\/\//i.test(value))) {
    error.textContent = "That is not an address. Use something like https://example.com/servers.json or host:30110.";
    error.hidden = false;
    return;
  }
  if (!/^https?:\/\//i.test(value)) value = `http://${value}`;
  if (!view.draftMasters.includes(value)) view.draftMasters.push(value);
  input.value = "";
  renderMasters();
}

function showSection(section) {
  view.section = section;
  const settings = section === "settings";
  const runtime = section === "runtime";
  $("view-browser").hidden = settings || runtime;
  $("detail").hidden = settings || runtime;
  $("view-settings").hidden = !settings;
  $("view-runtime").hidden = !runtime;
  for (const button of document.querySelectorAll(".rail-btn[data-view]")) {
    if (button.dataset.view === section) button.setAttribute("aria-current", "page");
    else button.removeAttribute("aria-current");
  }
  clearInterval(view.runtimeTimer);
  if (runtime) {
    loadRuntime(true);
    // A runtime ends on its own; keep what is shown true while the page is open.
    view.runtimeTimer = setInterval(() => loadRuntime(false), 2000);
  } else if (settings) renderSettings();
  else renderList();
}

// ---------------------------------------------------------------- the runtime

/** Read the runtime's state. `form` also puts the saved choices back into the fields. */
async function loadRuntime(form) {
  try { view.runtime = await api.runtime(); } catch (error) { print("error", String(error)); return; }
  renderRuntime(form);
}

function option(value, text, selected) {
  return el("option", { value, text, selected: selected ? true : undefined });
}

function renderRuntime(form) {
  const r = view.runtime;
  if (!r) return;
  if (form) {
    const chosen = r.known.find((k) => k.id === r.settings.kind);
    $("rt-kind").replaceChildren(option("", "None", !chosen), ...r.known.map((k) => option(k.id, k.name, k.id === r.settings.kind)));
    $("rt-profile").replaceChildren(option("", "The runtime's own choice", !r.settings.profile),
      ...(chosen ? chosen.profiles : []).map((p) => option(p, p === "series-x" ? "Series X" : p === "series-s" ? "Series S" : p, p === r.settings.profile)));
    $("rt-path").value = r.settings.path;
    $("rt-game").value = r.settings.gameDir;
    $("rt-mods").checked = !r.settings.noMods;
    for (const id of ["rt-path", "rt-game", "rt-profile", "rt-mods"]) $(id).disabled = !chosen;
  }

  const line = (term, kind, text) => el("li", {}, el("span", { class: "term", text: term }), el("span", { class: kind, text }));
  const found = $("rt-found");
  if (!r.name) {
    found.className = "found none";
    found.replaceChildren(el("li", { text: "No runtime is chosen. SixM works without one." }));
  } else {
    found.className = "found";
    found.replaceChildren(...[
      line(r.name, r.found ? "path" : "fault", r.found ? r.root : "Not found"),
      r.found && line("Release", r.version ? "path" : "note", r.version || "Not stated by the package"),
      r.gameDir && line("Game folder", "path", r.gameDir),
      ...r.blocks.map((text) => line("Cannot start", "fault", text)),
      ...r.warnings.map((text) => line("Warning", "warn", text)),
      ...r.notes.map((text) => line("Note", "note", text)),
      line("State", r.running || r.ready ? "good" : "note", r.running ? "Running" : r.ready ? "Ready to start" : "Not ready"),
    ].filter(Boolean));
  }

  const start = $("rt-start");
  start.textContent = r.running ? "Stop runtime" : "Start runtime";
  start.className = r.running ? "btn danger big" : "btn primary big";
  start.disabled = !r.running && !r.ready;
  $("rt-dev").disabled = r.running || !r.ready;
}

async function saveRuntime() {
  const settings = {
    kind: $("rt-kind").value,
    path: $("rt-path").value.trim(),
    gameDir: $("rt-game").value.trim(),
    profile: $("rt-profile").value,
    noMods: !$("rt-mods").checked,
  };
  try { view.runtime = await api.saveRuntime(settings); } catch (error) { print("error", String(error)); setConsole(true); return; }
  renderRuntime(true);
  $("rt-saved").textContent = "Saved and checked.";
  setTimeout(() => ($("rt-saved").textContent = ""), 2500);
}

/** Start or stop through the console, so what happens is printed where the runtime's output goes. */
async function runtimeCommand(line) {
  setConsole(true);
  await run(line);
  await loadRuntime(false);
}

// ------------------------------------------------------------------- actions

async function connect(address, secure) {
  try { await api.connect(address, secure); } catch (error) { print("error", String(error)); setConsole(true); }
}

function focusRow(address) {
  const row = $("rows").querySelector(`tr[data-address="${CSS.escape(address)}"]`);
  if (row) { row.focus({ preventScroll: true }); row.scrollIntoView({ block: "nearest" }); }
}

function moveSelection(step) {
  const rows = [...$("rows").querySelectorAll("tr[data-address]")];
  if (rows.length === 0) return;
  const index = rows.findIndex((r) => r.dataset.address === view.selected);
  const next = rows[Math.max(0, Math.min(rows.length - 1, index < 0 ? 0 : index + step))];
  selectServer(next.dataset.address);
  renderList();
  focusRow(next.dataset.address);
}

function wire() {
  for (const button of document.querySelectorAll(".rail-btn[data-view]")) {
    button.addEventListener("click", () => showSection(button.dataset.view));
  }
  $("console-toggle").addEventListener("click", () => setConsole($("console").hidden));
  $("runtime-form").addEventListener("submit", (event) => { event.preventDefault(); saveRuntime(); });
  // Choosing another runtime changes what the other fields mean: save at once.
  $("rt-kind").addEventListener("change", saveRuntime);
  $("rt-start").addEventListener("click", () => runtimeCommand(view.runtime && view.runtime.running ? "runtime stop" : "runtime start"));
  $("rt-dev").addEventListener("click", () => runtimeCommand("dev 127.0.0.1:30120"));
  $("console-close").addEventListener("click", () => setConsole(false));
  $("refresh").addEventListener("click", refresh);
  $("search").addEventListener("input", (e) => { view.query = e.target.value; renderList(); });
  $("hide-empty").addEventListener("change", (e) => { view.hideEmpty = e.target.checked; renderList(); });
  $("hide-full").addEventListener("change", (e) => { view.hideFull = e.target.checked; renderList(); });

  for (const button of document.querySelectorAll(".servers th button[data-sort]")) {
    button.addEventListener("click", () => {
      const key = button.dataset.sort;
      // A first click sorts the way that is most useful: fullest first, nearest first, A to Z.
      view.sort = view.sort.key === key ? { key, dir: -view.sort.dir } : { key, dir: key === "players" ? -1 : 1 };
      renderList();
    });
  }

  $("rows").addEventListener("click", async (event) => {
    const fav = event.target.closest("[data-fav]");
    if (fav) {
      event.stopPropagation();
      const server = view.servers.find((s) => s.address === fav.dataset.fav);
      if (!server) return;
      try { server.favorite = await api.setFavorite(server.address, !server.favorite); } catch (error) { print("warn", String(error)); }
      view.settings = await api.settings();
      return renderList();
    }
    const row = event.target.closest("tr[data-address]");
    if (!row) return;
    if (row.dataset.address !== view.selected) { selectServer(row.dataset.address); renderList(); }
    // The list was redrawn: put the keyboard back on the row that was clicked.
    focusRow(row.dataset.address);
  });
  $("rows").addEventListener("dblclick", (event) => {
    const row = event.target.closest("tr[data-address]");
    const server = row && view.servers.find((s) => s.address === row.dataset.address);
    if (server && (server.compatible || !server.online)) connect(server.address, server.secure);
  });
  $("rows").addEventListener("keydown", (event) => {
    if (event.target.closest("[data-fav]")) return;
    if (event.key === "ArrowDown") { event.preventDefault(); moveSelection(1); }
    else if (event.key === "ArrowUp") { event.preventDefault(); moveSelection(-1); }
    else if (event.key === "Enter") {
      const server = view.servers.find((s) => s.address === view.selected);
      if (server && (server.compatible || !server.online)) connect(server.address, server.secure);
    }
  });
  $("rows").addEventListener("focusin", (event) => {
    const row = event.target.closest("tr[data-address]");
    if (row && event.target === row && row.dataset.address !== view.selected) { selectServer(row.dataset.address); renderList(); focusRow(row.dataset.address); }
  });

  document.addEventListener("click", (event) => {
    const target = event.target.closest("[data-action]");
    if (!target) return;
    const action = target.dataset.action;
    if (action === "connect") connect(target.dataset.address, Boolean(target.dataset.secure));
    else if (action === "disconnect") api.disconnect();
    else if (action === "open-settings") showSection("settings");
    else if (action === "clear-filters") {
      view.query = ""; view.hideEmpty = false; view.hideFull = false;
      $("search").value = ""; $("hide-empty").checked = false; $("hide-full").checked = false;
      renderList();
    }
  });
  $("status-disconnect").addEventListener("click", () => api.disconnect());

  $("detail").addEventListener("submit", (event) => {
    if (event.target.id !== "direct-form") return;
    event.preventDefault();
    const value = $("direct-address").value.trim();
    const error = $("direct-error");
    if (!/^[\w.\-:[\]]+$/.test(value) || !value) {
      error.textContent = "Enter an address such as 127.0.0.1:30120 or play.example.com.";
      error.hidden = false;
      $("direct-address").focus();
      return;
    }
    error.hidden = true;
    connect(value, $("direct-secure").checked);
  });

  $("prompt").addEventListener("submit", (event) => {
    event.preventDefault();
    const input = $("command");
    const line = input.value;
    input.value = "";
    run(line);
  });
  $("command").addEventListener("keydown", (event) => {
    const input = event.target;
    const h = consoleState.history;
    if (event.key === "ArrowUp" && h.length) {
      event.preventDefault();
      if (consoleState.cursor < 0) consoleState.draft = input.value;
      consoleState.cursor = Math.min(h.length - 1, consoleState.cursor + 1);
      input.value = h[consoleState.cursor];
    } else if (event.key === "ArrowDown" && consoleState.cursor >= 0) {
      event.preventDefault();
      consoleState.cursor -= 1;
      input.value = consoleState.cursor < 0 ? consoleState.draft : h[consoleState.cursor];
    }
  });
  $("log").addEventListener("scroll", () => {
    const log = $("log");
    consoleState.pinned = log.scrollHeight - log.scrollTop - log.clientHeight < 24;
  });

  $("master-add").addEventListener("click", addMaster);
  $("master-new").addEventListener("keydown", (event) => { if (event.key === "Enter") { event.preventDefault(); addMaster(); } });
  $("masters").addEventListener("click", (event) => {
    const button = event.target.closest("[data-remove-master]");
    if (!button) return;
    view.draftMasters = view.draftMasters.filter((m) => m !== button.dataset.removeMaster);
    renderMasters();
  });
  $("clear-history").addEventListener("click", async () => {
    await api.clearHistory();
    for (const server of view.servers) server.lastJoined = 0;
    await loadSettings();
  });
  $("settings-form").addEventListener("submit", async (event) => {
    event.preventDefault();
    addMaster();
    if (!$("master-error").hidden) return;
    const before = view.settings.masters.join("\n");
    view.settings = await api.saveSettings($("player-name").value, view.draftMasters);
    $("player-name").value = view.settings.playerName;
    renderSettings();
    $("saved").textContent = "Saved.";
    setTimeout(() => ($("saved").textContent = ""), 2500);
    if (view.settings.masters.join("\n") !== before) refresh();
  });

  document.addEventListener("keydown", (event) => {
    const typing = /^(INPUT|TEXTAREA)$/.test(document.activeElement?.tagName || "");
    if (event.key === "F8") { event.preventDefault(); setConsole($("console").hidden); }
    else if (event.key === "Escape" && !$("console").hidden) { event.preventDefault(); setConsole(false); }
    else if (event.key === "F5") { event.preventDefault(); if (view.section !== "settings") refresh(); }
    else if ((event.key === "/" && !typing) || (event.key.toLowerCase() === "f" && (event.ctrlKey || event.metaKey))) {
      if (view.section === "settings") return;
      event.preventDefault();
      $("search").focus();
      $("search").select();
    }
  });
}

function onEvent(event) {
  if (event.type === "log") {
    print(event.level, event.text);
    // A failed join is worth seeing even with the console shut.
    if (event.level === "error" && event.text.startsWith("Could not join")) setConsole(true);
    // A runtime prints when it starts and when it ends: bring its page up to date soon after.
    if (view.section === "runtime") {
      clearTimeout(view.runtimeSoon);
      view.runtimeSoon = setTimeout(() => loadRuntime(false), 400);
    }
  } else if (event.type === "state") {
    const before = view.session.status;
    const count = view.session.players.length;
    const was = view.session.address;
    view.session = event.state;
    renderStatus();
    renderDetail();
    // Joining, leaving, or anyone else doing so changes what the selected server would report: ask it again.
    const about = event.state.address || was;
    if (view.selected && view.selected === about && (event.state.status !== before || event.state.players.length !== count)) {
      setTimeout(() => { if (view.selected === about) selectServer(about); }, 400);
    }
    if (event.state.status === "connected" && before !== "connected") {
      setConsole(true);
      api.settings().then((settings) => {
        view.settings = settings;
        const recent = settings.history.find((h) => h.address === event.state.address);
        const row = view.servers.find((s) => s.address === event.state.address);
        if (row && recent) row.lastJoined = recent.joinedAt;
        else if (!row) refresh();
        renderList();
      });
    }
  }
}

async function start() {
  wire();
  clearConsole();
  $("preview-notice").hidden = !api.preview;
  await api.listen(onEvent);
  const version = await api.version();
  $("version").textContent = version;
  $("rail-version").textContent = version ? `v${version}` : "";
  view.session = await api.state();
  renderStatus();
  renderDetail();
  await loadSettings();
  refresh();
}

start();
