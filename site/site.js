// Shows the addresses in servers.json. Text is always set as text.
"use strict";

(async () => {
  const state = document.getElementById("state");
  const table = document.getElementById("servers");
  const rows = document.getElementById("rows");
  const count = document.getElementById("count");

  let servers;
  try {
    const response = await fetch("servers.json", { cache: "no-store" });
    if (!response.ok) throw new Error(`answered ${response.status}`);
    servers = (await response.json()).servers;
    if (!Array.isArray(servers)) throw new Error("not a list");
  } catch (error) {
    state.textContent = `The list could not be read (${error.message}). Try again in a minute.`;
    return;
  }

  if (servers.length === 0) {
    state.textContent = "No servers are listed yet. Yours could be the first: see below.";
    count.textContent = "0 servers";
    return;
  }

  for (const server of servers) {
    if (typeof server.address !== "string") continue;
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
  count.textContent = `${servers.length} server${servers.length === 1 ? "" : "s"}`;
  state.hidden = true;
  table.hidden = false;
})();
