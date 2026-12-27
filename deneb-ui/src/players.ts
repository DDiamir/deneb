import { recordHistory } from "./history";
import { state } from "./state";
import { $, runApiAction, showToast } from "./ui";

export function renderPlayers(): void {
  const { online, whitelist, ops } = state.players;
  $("tab-players-count").textContent = String(online.length);
  $("online-count-badge").textContent = `${online.length} online`;
  $("whitelist-count-badge").textContent = String(whitelist.length);
  $("ops-count-badge").textContent = String(ops.length);

  const opNames = new Set(ops.map((o) => o.name.toLowerCase()));
  const wlNames = new Set(whitelist.map((w) => w.name.toLowerCase()));

  // Online list (filtered in real time)
  const onlineFilter = $<HTMLInputElement>("online-players-filter").value.trim().toLowerCase();
  const filteredOnline = onlineFilter
    ? online.filter((p) => p.toLowerCase().includes(onlineFilter))
    : online;

  const onlineEl = $("online-players-list");
  onlineEl.innerHTML = "";
  if (online.length === 0) {
    onlineEl.innerHTML = `<div class="empty-state">No players currently online.</div>`;
  } else if (filteredOnline.length === 0) {
    onlineEl.innerHTML = `<div class="empty-state">No matching online players.</div>`;
  } else {
    for (const player of filteredOnline) {
      const row = document.createElement("div");
      row.className = "list-row";

      const nameEl = document.createElement("span");
      nameEl.className = "list-row-name";
      nameEl.textContent = player;

      const actions = document.createElement("div");
      actions.className = "list-row-actions";

      const btnKick = document.createElement("button");
      btnKick.className = "btn btn-danger btn-sm";
      btnKick.textContent = "Kick";
      btnKick.onclick = async () => {
        const reasonRaw = window.prompt(`Kick reason for ${player} (optional):`);
        if (reasonRaw === null) return;
        const reason = reasonRaw.trim() || undefined;
        await runApiAction(async (c) => {
          await c.kickPlayer(player, reason);
          showToast(`Kicked player ${player}`, "info");
          recordHistory(
            "players",
            "Kicked player",
            reason ? `${player} (${reason})` : player,
            "warn",
          );
        });
      };

      const isOp = opNames.has(player.toLowerCase());
      const btnOp = document.createElement("button");
      btnOp.className = "btn btn-secondary btn-sm";
      btnOp.textContent = isOp ? "DeOP" : "OP";
      btnOp.onclick = async () => {
        await runApiAction(async (c) => {
          state.players = await c.manageOp(isOp ? "deop" : "op", player);
          renderPlayers();
          showToast(`${isOp ? "DeOP" : "OP"} applied to ${player}`, "success");
          recordHistory("players", isOp ? "Revoked OP" : "Granted OP", player, "info");
        });
      };

      const isWl = wlNames.has(player.toLowerCase());
      const btnWl = document.createElement("button");
      btnWl.className = "btn btn-ghost btn-sm";
      btnWl.textContent = isWl ? "Unwhitelist" : "Whitelist";
      btnWl.onclick = async () => {
        await runApiAction(async (c) => {
          state.players = await c.manageWhitelist(isWl ? "remove" : "add", player);
          renderPlayers();
          showToast(`Whitelist updated for ${player}`, "success");
          recordHistory(
            "players",
            isWl ? "Removed from whitelist" : "Added to whitelist",
            player,
            "info",
          );
        });
      };

      actions.append(btnKick, btnOp, btnWl);
      row.append(nameEl, actions);
      onlineEl.appendChild(row);
    }
  }

  // Whitelist
  const wlEl = $("whitelist-list");
  wlEl.innerHTML = "";
  if (whitelist.length === 0) {
    wlEl.innerHTML = `<div class="empty-state">Whitelist is empty.</div>`;
  } else {
    for (const entry of whitelist) {
      const row = document.createElement("div");
      row.className = "list-row";
      const nameEl = document.createElement("span");
      nameEl.className = "list-row-name";
      nameEl.textContent = entry.name;

      const btnRemove = document.createElement("button");
      btnRemove.className = "btn btn-danger btn-sm";
      btnRemove.textContent = "Remove";
      btnRemove.onclick = async () => {
        await runApiAction(async (c) => {
          state.players = await c.manageWhitelist("remove", entry.name);
          renderPlayers();
          showToast(`Removed ${entry.name} from whitelist`, "info");
          recordHistory("players", "Removed from whitelist", entry.name, "info");
        });
      };

      row.append(nameEl, btnRemove);
      wlEl.appendChild(row);
    }
  }

  // Ops
  const opsEl = $("ops-list");
  opsEl.innerHTML = "";
  if (ops.length === 0) {
    opsEl.innerHTML = `<div class="empty-state">No operators configured.</div>`;
  } else {
    for (const entry of ops) {
      const row = document.createElement("div");
      row.className = "list-row";
      const nameEl = document.createElement("span");
      nameEl.className = "list-row-name";
      nameEl.textContent = `${entry.name} (lvl ${entry.level})`;

      const btnDeop = document.createElement("button");
      btnDeop.className = "btn btn-danger btn-sm";
      btnDeop.textContent = "DeOP";
      btnDeop.onclick = async () => {
        await runApiAction(async (c) => {
          state.players = await c.manageOp("deop", entry.name);
          renderPlayers();
          showToast(`DeOP applied to ${entry.name}`, "info");
          recordHistory("players", "Revoked OP", entry.name, "info");
        });
      };

      row.append(nameEl, btnDeop);
      opsEl.appendChild(row);
    }
  }
}

export function wirePlayersEvents(): void {
  $("online-players-filter").addEventListener("input", renderPlayers);
  $("btn-players-refresh").addEventListener("click", () =>
    void runApiAction(async (c) => {
      state.players = await c.refreshPlayers();
      renderPlayers();
      showToast("Player list updated", "info");
    }),
  );

  $("whitelist-add-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const inp = $<HTMLInputElement>("whitelist-add-input");
    const player = inp.value.trim();
    if (!player) return;
    await runApiAction(async (c) => {
      state.players = await c.manageWhitelist("add", player);
      inp.value = "";
      renderPlayers();
      showToast(`Added ${player} to whitelist`, "success");
      recordHistory("players", "Added to whitelist", player, "success");
    });
  });

  $("op-add-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const inp = $<HTMLInputElement>("op-add-input");
    const player = inp.value.trim();
    if (!player) return;
    await runApiAction(async (c) => {
      state.players = await c.manageOp("op", player);
      inp.value = "";
      renderPlayers();
      showToast(`Granted OP to ${player}`, "success");
      recordHistory("players", "Granted OP", player, "success");
    });
  });
}
