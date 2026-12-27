import { recordHistory } from "./history";
import { state } from "./state";
import { $, notifyStatusChanged, runApiAction, showToast } from "./ui";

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

    const btnToggle = document.createElement("button");
    btnToggle.className = mod.enabled ? "btn btn-secondary btn-sm" : "btn btn-primary btn-sm";
    btnToggle.textContent = mod.enabled ? "Disable" : "Enable";
    btnToggle.onclick = async () => {
      await runApiAction(async (c) => {
        await c.toggleMod(mod.filename);
        state.mods = await c.listMods();
        renderMods();
        showToast(`${mod.display_name} ${mod.enabled ? "disabled" : "enabled"}`, "success");
        recordHistory(
          "config",
          mod.enabled ? "Disabled mod" : "Enabled mod",
          mod.display_name,
          "info",
        );
      });
    };

    tdActions.appendChild(btnToggle);
    tr.append(tdName, tdActions);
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
    return;
  }

  for (const entry of entries) {
    const tr = document.createElement("tr");

    const tdKey = document.createElement("td");
    tdKey.className = "prop-key";
    tdKey.textContent = entry.key;

    const tdVal = document.createElement("td");
    if (entry.value === "true" || entry.value === "false") {
      const sel = document.createElement("select");
      sel.className = "input input-sm";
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
      inp.value = entry.value;
      inp.oninput = () => {
        entry.value = inp.value;
        state.propertiesDirty = true;
        $("props-dirty-hint").textContent = "Unsaved changes";
      };
      tdVal.appendChild(inp);
    }

    tr.append(tdKey, tdVal);
    tbody.appendChild(tr);
  }
}

export function wireModsAndPropertiesEvents(): void {
  // Subtabs (Mods / Properties)
  document.querySelectorAll<HTMLButtonElement>(".subtab-btn[data-subtab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const sub = btn.dataset.subtab!;
      document
        .querySelectorAll(".subtab-btn[data-subtab]")
        .forEach((b) => b.classList.remove("active"));
      document.querySelectorAll(".subpanel").forEach((p) => p.classList.remove("active"));
      btn.classList.add("active");
      $(`subpanel-${sub}`).classList.add("active");
    });
  });

  $("mods-filter").addEventListener("input", renderMods);
  $("props-filter").addEventListener("input", renderProperties);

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

  $("btn-reload-mods-props").addEventListener("click", () =>
    void runApiAction(async (c) => {
      const [mods, props] = await Promise.all([c.listMods(), c.getProperties()]);
      state.mods = mods;
      state.properties = props;
      state.propertiesDirty = false;
      renderMods();
      renderProperties();
      showToast("Reloaded mods and server.properties", "info");
    }),
  );
}
