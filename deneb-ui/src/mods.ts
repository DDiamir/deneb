import { recordHistory } from "./history";
import { encodePropertiesMotd, syncMotdBuilderFromRaw, wireMotdBuilder } from "./motd";
import { getActiveProfile, state } from "./state";
import { $, askConfirm, notifyStatusChanged, runApiAction, showToast } from "./ui";

function getMotdPreviewMeta(): { serverName: string; maxPlayers: string } {
  const profile = getActiveProfile();
  const maxEntry = state.properties.find((p) => p.key === "max-players");
  return {
    serverName: profile?.server_name || "Minecraft Server",
    maxPlayers: maxEntry?.value.trim() || "20",
  };
}

export function renderMods(): void {
  const tbody = $("mods-table-body");
  const filter = $<HTMLInputElement>("mods-filter").value.trim().toLowerCase();
  const filtered = state.mods
    .filter((m) => m.display_name.toLowerCase().includes(filter))
    .sort((a, b) =>
      a.display_name.localeCompare(b.display_name, undefined, { sensitivity: "base" }),
    );

  tbody.innerHTML = "";
  if (filtered.length === 0) {
    tbody.innerHTML = `<tr><td colspan="2" class="empty-state">No mods found in /mods.</td></tr>`;
    return;
  }

  for (const mod of filtered) {
    const tr = document.createElement("tr");

    const tdName = document.createElement("td");
    const codeEl = document.createElement("code");
    codeEl.textContent = mod.display_name;
    if (!mod.enabled) {
      codeEl.className = "mod-name-disabled";
    }
    tdName.appendChild(codeEl);

    const tdActions = document.createElement("td");
    tdActions.className = "text-right";

    if (mod.enabled) {
      const btnDisable = document.createElement("button");
      btnDisable.className = "btn btn-secondary btn-sm";
      btnDisable.textContent = "Disable";
      btnDisable.onclick = async () => {
        const confirmed = await askConfirm(
          "Disable Mod",
          `Disable "${mod.display_name}" by renaming it to ${mod.filename}.disabled? Re-enabling requires Maintenance Mode (FTP).`,
          "Disable",
          "warning",
        );
        if (!confirmed) return;
        await runApiAction(async (c) => {
          await c.disableMod(mod.filename);
          state.mods = await c.listMods();
          renderMods();
          showToast(`Disabled mod ${mod.display_name}`, "success");
          recordHistory("config", "Disabled mod", mod.display_name, "info");
        });
      };
      tdActions.appendChild(btnDisable);
    } else {
      const disabledBadge = document.createElement("span");
      disabledBadge.className = "badge addon-disabled-badge";
      disabledBadge.textContent = "Disabled";
      tdActions.appendChild(disabledBadge);
    }

    tr.append(tdName, tdActions);
    tbody.appendChild(tr);
  }
}

export function renderPlugins(): void {
  const tbody = $("plugins-table-body");
  const filter = $<HTMLInputElement>("plugins-filter").value.trim().toLowerCase();
  const filtered = state.plugins
    .filter((p) => p.display_name.toLowerCase().includes(filter))
    .sort((a, b) =>
      a.display_name.localeCompare(b.display_name, undefined, { sensitivity: "base" }),
    );

  tbody.innerHTML = "";
  if (filtered.length === 0) {
    tbody.innerHTML = `<tr><td colspan="2" class="empty-state">No plugins found in /plugins.</td></tr>`;
    return;
  }

  for (const plugin of filtered) {
    const tr = document.createElement("tr");

    const tdName = document.createElement("td");
    const codeEl = document.createElement("code");
    codeEl.textContent = plugin.display_name;
    if (!plugin.enabled) {
      codeEl.className = "mod-name-disabled";
    }
    tdName.appendChild(codeEl);

    const tdActions = document.createElement("td");
    tdActions.className = "text-right";

    if (plugin.enabled) {
      const btnDisable = document.createElement("button");
      btnDisable.className = "btn btn-secondary btn-sm";
      btnDisable.textContent = "Disable";
      btnDisable.onclick = async () => {
        const confirmed = await askConfirm(
          "Disable Plugin",
          `Disable "${plugin.display_name}" by renaming it to ${plugin.filename}.disabled? Re-enabling requires Maintenance Mode (FTP).`,
          "Disable",
          "warning",
        );
        if (!confirmed) return;
        await runApiAction(async (c) => {
          await c.disablePlugin(plugin.filename);
          state.plugins = await c.listPlugins();
          renderPlugins();
          showToast(`Disabled plugin ${plugin.display_name}`, "success");
          recordHistory("config", "Disabled plugin", plugin.display_name, "info");
        });
      };
      tdActions.appendChild(btnDisable);
    } else {
      const disabledBadge = document.createElement("span");
      disabledBadge.className = "badge addon-disabled-badge";
      disabledBadge.textContent = "Disabled";
      tdActions.appendChild(disabledBadge);
    }

    tr.append(tdName, tdActions);
    tbody.appendChild(tr);
  }
}

export function renderDatapacks(): void {
  const worldBadge = $("datapacks-world-badge");
  const worldName = state.datapacksWorldName || "world";
  worldBadge.textContent = `${worldName}/datapacks`;

  const tbody = $("datapacks-table-body");
  const filter = $<HTMLInputElement>("datapacks-filter").value.trim().toLowerCase();
  const filtered = state.datapacks
    .filter((dp) => dp.display_name.toLowerCase().includes(filter))
    .sort((a, b) =>
      a.display_name.localeCompare(b.display_name, undefined, { sensitivity: "base" }),
    );

  tbody.innerHTML = "";
  if (filtered.length === 0) {
    tbody.innerHTML = `<tr><td colspan="3" class="empty-state">No datapacks found in ${worldName}/datapacks.</td></tr>`;
    return;
  }

  for (const dp of filtered) {
    const tr = document.createElement("tr");

    const tdName = document.createElement("td");
    const codeEl = document.createElement("code");
    codeEl.textContent = dp.display_name;
    if (!dp.enabled) {
      codeEl.className = "mod-name-disabled";
    }
    tdName.appendChild(codeEl);

    const tdKind = document.createElement("td");
    const kindBadge = document.createElement("span");
    kindBadge.className = "badge datapack-kind-badge";
    kindBadge.textContent = dp.kind === "directory" ? "FOLDER" : "ZIP";
    tdKind.appendChild(kindBadge);

    const tdActions = document.createElement("td");
    tdActions.className = "text-right";

    if (dp.enabled) {
      const btnDisable = document.createElement("button");
      btnDisable.className = "btn btn-secondary btn-sm";
      btnDisable.textContent = "Disable";
      btnDisable.onclick = async () => {
        const confirmed = await askConfirm(
          "Disable Datapack",
          `Move "${dp.display_name}" out of ${worldName}/datapacks into ${worldName}/datapacks_disabled? Re-enabling requires Maintenance Mode (FTP).`,
          "Disable",
          "warning",
        );
        if (!confirmed) return;
        await runApiAction(async (c) => {
          await c.disableDatapack(dp.name);
          const refreshed = await c.listDatapacks();
          state.datapacksWorldName = refreshed.world_name;
          state.datapacks = refreshed.datapacks;
          renderDatapacks();
          showToast(`Disabled datapack ${dp.display_name}`, "success");
          recordHistory("config", "Disabled datapack", dp.display_name, "info");
        });
      };
      tdActions.appendChild(btnDisable);
    } else {
      const disabledBadge = document.createElement("span");
      disabledBadge.className = "badge addon-disabled-badge";
      disabledBadge.textContent = "Disabled";
      tdActions.appendChild(disabledBadge);
    }

    tr.append(tdName, tdKind, tdActions);
    tbody.appendChild(tr);
  }
}

export function renderProperties(): void {
  const tbody = $("props-table-body");
  const filter = $<HTMLInputElement>("props-filter").value.trim().toLowerCase();
  $("props-dirty-hint").textContent = state.propertiesDirty ? "Unsaved changes" : "";

  tbody.innerHTML = "";
  const entries = state.properties.filter(
    (p) =>
      !filter ||
      p.key.toLowerCase().includes(filter) ||
      p.value.toLowerCase().includes(filter),
  );

  if (entries.length === 0) {
    tbody.innerHTML = `<tr><td colspan="2" class="empty-state">No properties to display (generated when Minecraft starts for the first time).</td></tr>`;
  } else {
    for (const entry of entries) {
      const tr = document.createElement("tr");

      const tdKey = document.createElement("td");
      tdKey.className = "prop-key";
      tdKey.textContent = entry.key;

      const tdVal = document.createElement("td");
      if (entry.value === "true" || entry.value === "false") {
        const sel = document.createElement("select");
        sel.className = "input input-sm";
        sel.dataset.propKey = entry.key;
        sel.innerHTML = `<option value="true">true</option><option value="false">false</option>`;
        sel.value = entry.value;
        sel.onchange = () => {
          entry.value = sel.value;
          state.propertiesDirty = true;
          $("props-dirty-hint").textContent = "Unsaved changes";
        };
        tdVal.appendChild(sel);
      } else {
        const inp = document.createElement("input");
        inp.type = "text";
        inp.className = "input input-sm";
        inp.dataset.propKey = entry.key;
        inp.value = entry.value;
        inp.oninput = () => {
          entry.value = inp.value;
          state.propertiesDirty = true;
          $("props-dirty-hint").textContent = "Unsaved changes";
          if (entry.key === "motd") {
            syncMotdBuilderFromRaw(entry.value, getMotdPreviewMeta());
          } else if (entry.key === "max-players") {
            const motdVal = state.properties.find((p) => p.key === "motd")?.value ?? "";
            syncMotdBuilderFromRaw(motdVal, getMotdPreviewMeta());
          }
        };
        tdVal.appendChild(inp);
      }

      tr.append(tdKey, tdVal);
      tbody.appendChild(tr);
    }
  }

  const motdVal = state.properties.find((p) => p.key === "motd")?.value ?? "";
  syncMotdBuilderFromRaw(motdVal, getMotdPreviewMeta());
}

function syncEncodedMotdIntoProperties(encoded: string): void {
  const existing = state.properties.find((p) => p.key === "motd");
  if (existing) {
    existing.value = encoded;
  } else {
    state.properties.push({ key: "motd", value: encoded });
  }

  const motdInput = document.querySelector<HTMLInputElement>(
    '#props-table-body input[data-prop-key="motd"]',
  );
  if (motdInput) {
    motdInput.value = encoded;
  }
}

export function wireModsAndPropertiesEvents(): void {
  $("mods-filter").addEventListener("input", renderMods);
  $("plugins-filter").addEventListener("input", renderPlugins);
  $("datapacks-filter").addEventListener("input", renderDatapacks);
  $("props-filter").addEventListener("input", renderProperties);

  wireMotdBuilder((encoded) => {
    syncEncodedMotdIntoProperties(encoded);
    state.propertiesDirty = true;
    $("props-dirty-hint").textContent = "Unsaved changes";
  });

  $("btn-save-motd").addEventListener("click", () => {
    const encoded = encodePropertiesMotd(
      $<HTMLInputElement>("motd-line-1").value,
      $<HTMLInputElement>("motd-line-2").value,
    );
    syncEncodedMotdIntoProperties(encoded);
    void runApiAction(async (c) => {
      await c.saveProperties(state.properties);
      state.propertiesDirty = false;
      renderProperties();
      notifyStatusChanged();
      recordHistory("config", "Saved MOTD", encoded || "(empty)", "success");
      showToast("Saved MOTD to server.properties (restart to apply)", "success");
    });
  });

  $("btn-reset-properties").addEventListener("click", async () => {
    const confirmed = await askConfirm(
      "Reset server.properties",
      "Restore all server.properties entries to standard Minecraft defaults? The previous file will be backed up to server.properties.bak. Restart the server to apply changes.",
      "Reset Defaults",
      "warning",
    );
    if (!confirmed) return;

    await runApiAction(async (c) => {
      const defaults = await c.resetProperties();
      state.properties = defaults;
      state.propertiesDirty = false;
      renderProperties();
      notifyStatusChanged();
      recordHistory(
        "config",
        "Reset server.properties to defaults",
        `${defaults.length} entries (backup saved to server.properties.bak)`,
        "warn",
      );
      showToast(
        "server.properties reset to defaults (previous file saved as .bak)",
        "success",
      );
    });
  });

  $("btn-save-properties").addEventListener("click", () =>
    void runApiAction(async (c) => {
      await c.saveProperties(state.properties);
      state.propertiesDirty = false;
      renderProperties();
      notifyStatusChanged();
      recordHistory(
        "config",
        "Saved server.properties",
        `${state.properties.length} entries`,
        "success",
      );
      showToast("Saved server.properties (comments preserved)", "success");
    }),
  );

  $("btn-reload-addons").addEventListener("click", () =>
    void runApiAction(async (c) => {
      const [mods, plugins, dpRes] = await Promise.all([
        c.listMods(),
        c.listPlugins().catch(() => []),
        c.listDatapacks().catch(() => ({ world_name: "world", datapacks: [] })),
      ]);
      state.mods = mods;
      state.plugins = plugins;
      state.datapacksWorldName = dpRes.world_name;
      state.datapacks = dpRes.datapacks;
      renderMods();
      renderPlugins();
      renderDatapacks();
      showToast("Reloaded mods, plugins, and datapacks", "info");
    }),
  );

  $("btn-reload-config").addEventListener("click", () =>
    void runApiAction(async (c) => {
      const props = await c.getProperties();
      state.properties = props;
      state.propertiesDirty = false;
      renderProperties();
      showToast("Reloaded server.properties", "info");
    }),
  );
}
