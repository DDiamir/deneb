import { recordHistory } from "./history";
import { state } from "./state";
import type { EngineType, SoftwareVersionItem } from "./types";
import { $, askConfirm, notifyStatusChanged, predictJavaForMc, runApiAction, showToast } from "./ui";

const ENGINE_LABELS: Record<EngineType, string> = {
  vanilla: "Vanilla",
  paper: "Paper",
  fabric: "Fabric",
};

function getSelectedVersionEntry(): SoftwareVersionItem | null {
  if (!state.softwareVersions) return null;
  const mc = $<HTMLSelectElement>("software-mc-select").value;
  return state.softwareVersions.versions.find((v) => v.version === mc) ?? null;
}

function getSelectedEngine(): EngineType | null {
  const raw = $<HTMLSelectElement>("software-engine-select").value;
  if (raw === "vanilla" || raw === "paper" || raw === "fabric") {
    return raw;
  }
  return null;
}

function updateJavaPreview(): void {
  const mc = $<HTMLSelectElement>("software-mc-select").value;
  const preview = $("software-java-preview");
  preview.innerHTML = `Automatically selected Java runtime: <strong></strong>`;
  preview.querySelector("strong")!.textContent = mc ? predictJavaForMc(mc) : "--";
}

async function populatePaperBuilds(mcVersion: string): Promise<void> {
  const sel = $<HTMLSelectElement>("software-paper-build-select");
  if (!mcVersion || !state.client) {
    sel.innerHTML = `<option value="latest">Latest stable</option>`;
    return;
  }

  let builds = state.paperBuildsCache[mcVersion];
  if (!builds) {
    sel.innerHTML = `<option value="latest">Loading builds...</option>`;
    sel.disabled = true;
    try {
      const resp = await state.client.getPaperBuilds(mcVersion);
      builds = resp.builds;
      state.paperBuildsCache[mcVersion] = builds;
    } catch (e) {
      sel.innerHTML = `<option value="latest">Latest stable (auto)</option>`;
      sel.disabled = false;
      showToast(`Failed to load Paper builds for MC ${mcVersion}: ${(e as Error).message}`, "warn");
      return;
    }
  }

  sel.disabled = false;
  sel.innerHTML = "";
  if (builds.length === 0) {
    const opt = document.createElement("option");
    opt.value = "latest";
    opt.textContent = "No builds reported";
    sel.appendChild(opt);
    return;
  }

  builds.forEach((b, idx) => {
    const opt = document.createElement("option");
    opt.value = String(b.build);
    opt.textContent =
      idx === 0
        ? `#${b.build} (latest · ${b.channel})`
        : `#${b.build} (${b.channel})`;
    sel.appendChild(opt);
  });

  if (
    state.installedFabric?.engine === "paper" &&
    state.installedFabric.mc_version === mcVersion &&
    state.installedFabric.build &&
    builds.some((b) => String(b.build) === state.installedFabric!.build)
  ) {
    sel.value = state.installedFabric.build;
  }
}

function onEngineChanged(): void {
  const engine = getSelectedEngine();
  const mc = $<HTMLSelectElement>("software-mc-select").value;
  $("software-paper-options").classList.toggle("hidden", engine !== "paper");
  $("software-fabric-options").classList.toggle("hidden", engine !== "fabric");

  if (engine === "paper" && mc) {
    void populatePaperBuilds(mc);
  }
  updateJavaPreview();
}

function onMinecraftVersionChanged(): void {
  const entry = getSelectedVersionEntry();
  const engineSel = $<HTMLSelectElement>("software-engine-select");
  const hintEl = $("software-engine-hint");
  const prevEngine = getSelectedEngine() ?? state.installedFabric?.engine ?? null;

  engineSel.innerHTML = "";
  if (!entry || entry.engines.length === 0) {
    const opt = document.createElement("option");
    opt.value = "";
    opt.textContent = "No engines available";
    engineSel.appendChild(opt);
    hintEl.textContent = "Select a Minecraft version to inspect available server engines.";
    onEngineChanged();
    return;
  }

  for (const eng of entry.engines) {
    const opt = document.createElement("option");
    opt.value = eng;
    opt.textContent = ENGINE_LABELS[eng];
    engineSel.appendChild(opt);
  }

  if (prevEngine && entry.engines.includes(prevEngine)) {
    engineSel.value = prevEngine;
  } else {
    engineSel.value = entry.engines[0];
  }

  const availableLabels = entry.engines.map((e) => ENGINE_LABELS[e]).join(", ");
  const fabricNote = entry.engines.includes("fabric") ? "" : " (Fabric requires MC 1.14+)";
  hintEl.textContent = `Available for MC ${entry.version}: ${availableLabels}${fabricNote}.`;

  onEngineChanged();
}

export function renderSoftwareSelectors(): void {
  if (!state.softwareVersions) return;
  state.installedFabric = state.softwareVersions.installed;
  state.serverJarPresent = Boolean(state.softwareVersions.installed.jar_name);
  notifyStatusChanged();

  const onlyStable = $<HTMLInputElement>("software-only-stable").checked;
  const mcSel = $<HTMLSelectElement>("software-mc-select");
  const loaderSel = $<HTMLSelectElement>("software-loader-select");
  const instSel = $<HTMLSelectElement>("software-installer-select");

  const installedMc = state.softwareVersions.installed.mc_version;
  const installedLoader = state.softwareVersions.installed.loader_version;
  const installedLauncher = state.softwareVersions.installed.launcher_version;

  const prevMc = mcSel.value || installedMc || "";
  const prevLoader = loaderSel.value || installedLoader || "";
  const prevInst = instSel.value || installedLauncher || "";

  const versions = state.softwareVersions.versions.filter((v) => !onlyStable || v.stable);
  mcSel.innerHTML = "";
  for (const v of versions) {
    const opt = document.createElement("option");
    opt.value = v.version;
    if (v.version === installedMc) {
      opt.textContent = v.stable ? `${v.version} (current)` : `${v.version} (snapshot · current)`;
    } else {
      opt.textContent = v.stable ? v.version : `${v.version} (snapshot)`;
    }
    mcSel.appendChild(opt);
  }
  if (prevMc && versions.some((v) => v.version === prevMc)) {
    mcSel.value = prevMc;
  }

  loaderSel.innerHTML = "";
  for (const l of state.softwareVersions.fabric_loader) {
    const opt = document.createElement("option");
    opt.value = l.version;
    if (l.version === installedLoader) {
      opt.textContent = l.stable ? `${l.version} (current)` : `${l.version} (beta · current)`;
    } else {
      opt.textContent = l.stable ? l.version : `${l.version} (beta)`;
    }
    loaderSel.appendChild(opt);
  }
  if (prevLoader && state.softwareVersions.fabric_loader.some((l) => l.version === prevLoader)) {
    loaderSel.value = prevLoader;
  }

  instSel.innerHTML = "";
  for (const i of state.softwareVersions.fabric_installer) {
    const opt = document.createElement("option");
    opt.value = i.version;
    if (i.version === installedLauncher) {
      opt.textContent = i.stable ? `${i.version} (current)` : `${i.version} (beta · current)`;
    } else {
      opt.textContent = i.stable ? i.version : `${i.version} (beta)`;
    }
    instSel.appendChild(opt);
  }
  if (prevInst && state.softwareVersions.fabric_installer.some((i) => i.version === prevInst)) {
    instSel.value = prevInst;
  }

  onMinecraftVersionChanged();
}

export async function loadSoftwareVersions(): Promise<void> {
  if (!state.client) return;
  try {
    state.softwareVersions = await state.client.getSoftwareVersions();
    if (state.softwareVersions.warnings && state.softwareVersions.warnings.length > 0) {
      showToast(state.softwareVersions.warnings[0], "warn");
    }
    renderSoftwareSelectors();
  } catch (e) {
    showToast(`Failed to load server software catalog: ${(e as Error).message}`, "error");
  }
}

export function wireSoftwareEvents(): void {
  $("btn-software-refresh").addEventListener("click", () => {
    state.paperBuildsCache = {};
    void loadSoftwareVersions();
  });
  $("software-only-stable").addEventListener("change", renderSoftwareSelectors);
  $("software-mc-select").addEventListener("change", onMinecraftVersionChanged);
  $("software-engine-select").addEventListener("change", onEngineChanged);

  $("btn-software-install").addEventListener("click", async () => {
    const mc = $<HTMLSelectElement>("software-mc-select").value;
    const engine = getSelectedEngine();
    if (!mc || !engine) return;

    const build =
      engine === "paper" ? $<HTMLSelectElement>("software-paper-build-select").value : null;
    const loader =
      engine === "fabric" ? $<HTMLSelectElement>("software-loader-select").value : null;
    const installer =
      engine === "fabric" ? $<HTMLSelectElement>("software-installer-select").value : null;

    const detailLine =
      engine === "paper"
        ? `Build: ${build && build !== "latest" ? `#${build}` : "latest stable"}`
        : engine === "fabric"
          ? `Loader: ${loader || "latest"} · Installer: ${installer || "latest"}`
          : "Official Mojang server JAR";

    const ok = await askConfirm(
      `Install / Switch to ${ENGINE_LABELS[engine]}`,
      `Deneb will install ${ENGINE_LABELS[engine]} for Minecraft ${mc} (${detailLine}) into ${state.dataDir || "~/deneb/server"} and remove any previous engine JAR.\n\nWorlds, mods, plugins, server.properties, and backups are preserved.\n\nAutomatic Java Runtime: ${predictJavaForMc(mc)}`,
      "Install / Switch",
    );
    if (!ok) return;

    await runApiAction(async (c) => {
      showToast(`Downloading ${ENGINE_LABELS[engine]} ${mc}...`, "info");
      const res = await c.installSoftware({
        engine,
        mc_version: mc,
        build: build || null,
        loader_version: loader || null,
        installer_version: installer || null,
      });
      state.installedFabric = res.installed;
      state.serverJarPresent = Boolean(res.installed.jar_name);
      notifyStatusChanged();
      recordHistory(
        "fabric",
        `Installed ${ENGINE_LABELS[engine]}`,
        `${res.jar_name} (MC ${mc})`,
        "success",
      );
      showToast(`${ENGINE_LABELS[engine]} installed: ${res.jar_name}`, "success");
    });
  });

  $("btn-software-uninstall").addEventListener("click", async () => {
    const cur = state.installedFabric;
    if (!cur?.jar_name) return;

    const ok = await askConfirm(
      "Uninstall Server Software",
      `Remove the installed server JAR (${cur.jar_name}) and .deneb-engine.json manifest?\n\nYour world/, mods/, plugins/, server.properties, and backups will NOT be deleted.`,
      "Uninstall",
      "warning",
    );
    if (!ok) return;

    await runApiAction(async (c) => {
      const res = await c.uninstallSoftware();
      state.installedFabric = res.installed;
      state.serverJarPresent = Boolean(res.installed.jar_name);
      notifyStatusChanged();
      recordHistory(
        "fabric",
        "Uninstalled server software",
        res.removed_jar ? `Removed ${res.removed_jar}` : "Cleared engine manifest",
        "warn",
      );
      showToast("Server software uninstalled (worlds and addons preserved).", "info");
    });
  });
}
