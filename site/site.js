// Reads servers.json: the count on the home page, the addresses on the list page.
// Text is always set as text.
"use strict";

(async () => {
  // The home page only shows the count; the list page also has the table.
  const list = document.currentScript.dataset.list || "servers.json";
  const state = document.getElementById("state");
  const table = document.getElementById("servers");
  const rows = document.getElementById("rows");
  const count = document.getElementById("count");
  const plural = (n) => `${n} server${n === 1 ? "" : "s"}`;

  let servers;
  try {
    const response = await fetch(list, { cache: "no-store" });
    if (!response.ok) throw new Error(`answered ${response.status}`);
    servers = (await response.json()).servers;
    if (!Array.isArray(servers)) throw new Error("not a list");
  } catch (error) {
    if (state) state.textContent = `The list could not be read (${error.message}). Try again in a minute.`;
    else count.textContent = "Could not be read";
    return;
  }

  servers = servers.filter((server) => server && typeof server.address === "string");
  if (!rows) {
    count.textContent = servers.length === 0 ? "No servers yet" : plural(servers.length);
    return;
  }
  if (servers.length === 0) {
    state.textContent = "No servers are listed yet. Yours could be the first: see below.";
    count.textContent = "0 servers";
    return;
  }

  for (const server of servers) {
    const command = `connect ${server.address}${server.secure ? " secure" : ""}`;
    const address = document.createElement("td");
    address.textContent = server.address;
    if (server.secure) {
      const tls = document.createElement("span");
      tls.className = "tls";
      tls.textContent = "TLS";
      address.append(tls);
    }
    const join = document.createElement("td");
    const code = document.createElement("code");
    code.textContent = command;
    const copy = document.createElement("button");
    copy.className = "copy";
    copy.type = "button";
    copy.textContent = "Copy";
    copy.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(command);
        copy.textContent = "Copied";
      } catch {
        copy.textContent = "Select and copy";
      }
      setTimeout(() => (copy.textContent = "Copy"), 2000);
    });
    join.append(code, copy);
    const row = document.createElement("tr");
    row.append(address, join);
    rows.append(row);
  }
  count.textContent = plural(servers.length);
  state.hidden = true;
  table.hidden = false;
})();
