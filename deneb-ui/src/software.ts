import { recordHistory } from "./history";
import { state } from "./state";
import type { EngineType, SoftwareVersionItem } from "./types";
import { $, askConfirm, notifyStatusChanged, predictJavaForMc, runApiAction, showToast } from "./ui";

const ENGINE_LABELS: Record<EngineType, string> = {
  vanilla: "Vanilla",
  paper: "Paper",
  fabric: "Fabric",
  forge: "Forge",
  neoforge: "NeoForge",
};

function getSelectedVersionEntry(): SoftwareVersionItem | null {
  if (!state.softwareVersions) return null;
  const mc = $<HTMLSelectElement>("software-mc-select").value;
  return state.softwareVersions.versions.find((v) => v.version === mc) ?? null;
}

function getSelectedEngine(): EngineType | null {
  const raw = $<HTMLSelectElement>("software-engine-select").value;
  if (
    raw === "vanilla" ||
    raw === "paper" ||
    raw === "fabric" ||
    raw === "forge" ||
    raw === "neoforge"
  ) {
    return raw;
  }
  return null;
}

function isSoftwareInstalled(): boolean {
  return Boolean(state.installedFabric?.jar_name || state.installedFabric?.args_file);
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

async function populateLoaderBuilds(engine: "forge" | "neoforge", mcVersion: string): Promise<void> {
  const selId =
    engine === "forge" ? "software-forge-build-select" : "software-neoforge-build-select";
  const cache = engine === "forge" ? state.forgeBuildsCache : state.neoforgeBuildsCache;
  const sel = $<HTMLSelectElement>(selId);

  if (!mcVersion || !state.client) {
    sel.innerHTML = `<option value="latest">Latest recommended</option>`;
    return;
  }

  let builds = cache[mcVersion];
  if (!builds) {
    sel.innerHTML = `<option value="latest">Loading builds...</option>`;
    sel.disabled = true;
    try {
      const resp =
        engine === "forge"
          ? await state.client.getForgeBuilds(mcVersion)
          : await state.client.getNeoForgeBuilds(mcVersion);
      builds = resp.builds;
      cache[mcVersion] = builds;
    } catch (e) {
      sel.innerHTML = `<option value="latest">Latest available (auto)</option>`;
      sel.disabled = false;
      showToast(
        `Failed to load ${ENGINE_LABELS[engine]} builds for MC ${mcVersion}: ${(e as Error).message}`,
        "warn",
      );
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

  for (const b of builds) {
    const opt = document.createElement("option");
    opt.value = b.version;
    opt.textContent = b.channel && b.channel !== "BUILD" ? `${b.version} (${b.channel})` : b.version;
    sel.appendChild(opt);
  }

  if (
    state.installedFabric?.engine === engine &&
    state.installedFabric.mc_version === mcVersion &&
    state.installedFabric.build &&
    builds.some((b) => b.version === state.installedFabric!.build)
  ) {
    sel.value = state.installedFabric.build;
  }
}

function onEngineChanged(): void {
  const engine = getSelectedEngine();
  const mc = $<HTMLSelectElement>("software-mc-select").value;
  $("software-paper-options").classList.toggle("hidden", engine !== "paper");
  $("software-forge-options").classList.toggle("hidden", engine !== "forge");
  $("software-neoforge-options").classList.toggle("hidden", engine !== "neoforge");
  $("software-fabric-options").classList.toggle("hidden", engine !== "fabric");
  $("software-installer-note").classList.toggle(
    "hidden",
    engine !== "forge" && engine !== "neoforge",
  );

  if (engine === "paper" && mc) {
    void populatePaperBuilds(mc);
  } else if (engine === "forge" && mc) {
    void populateLoaderBuilds("forge", mc);
  } else if (engine === "neoforge" && mc) {
    void populateLoaderBuilds("neoforge", mc);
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
  const notes: string[] = [];
  if (!entry.engines.includes("fabric")) notes.push("Fabric requires 1.14+");
  if (!entry.engines.includes("neoforge")) notes.push("NeoForge requires 1.20.2+");
  hintEl.textContent =
    notes.length > 0
      ? `Available for MC ${entry.version}: ${availableLabels} (${notes.join(" · ")}).`
      : `Available for MC ${entry.version}: ${availableLabels}.`;

  onEngineChanged();
}

export function renderSoftwareSelectors(): void {
  if (!state.softwareVersions) return;
  state.installedFabric = state.softwareVersions.installed;
  state.serverJarPresent = isSoftwareInstalled();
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

export function wireSoftwareEvents(switchMainTab: (target: string) => void): void {
  $("btn-software-refresh").addEventListener("click", () => {
    state.paperBuildsCache = {};
    state.forgeBuildsCache = {};
    state.neoforgeBuildsCache = {};
    void loadSoftwareVersions();
  });
  $("btn-software-open-console").addEventListener("click", () => switchMainTab("console"));
  $("software-only-stable").addEventListener("change", renderSoftwareSelectors);
  $("software-mc-select").addEventListener("change", onMinecraftVersionChanged);
  $("software-engine-select").addEventListener("change", onEngineChanged);

  $("btn-software-install").addEventListener("click", async () => {
    const mc = $<HTMLSelectElement>("software-mc-select").value;
    const engine = getSelectedEngine();
    if (!mc || !engine) return;

    const build =
      engine === "paper"
        ? $<HTMLSelectElement>("software-paper-build-select").value
        : engine === "forge"
          ? $<HTMLSelectElement>("software-forge-build-select").value
          : engine === "neoforge"
            ? $<HTMLSelectElement>("software-neoforge-build-select").value
            : null;
    const loader =
      engine === "fabric" ? $<HTMLSelectElement>("software-loader-select").value : null;
    const installer =
      engine === "fabric" ? $<HTMLSelectElement>("software-installer-select").value : null;

    const usesInstaller = engine === "forge" || engine === "neoforge";
    const detailLine =
      engine === "paper"
        ? `Build: ${build && build !== "latest" ? `#${build}` : "latest stable"}`
        : engine === "forge" || engine === "neoforge"
          ? `Build: ${build && build !== "latest" ? build : "recommended / latest"} (--installServer)`
          : engine === "fabric"
            ? `Loader: ${loader || "latest"} · Installer: ${installer || "latest"}`
            : "Official Mojang server JAR";

    const extraNote = usesInstaller
      ? "\n\nThe official installer runs --installServer and streams live progress to the Console tab. This may take a few minutes."
      : "";

    const ok = await askConfirm(
      `Install / Switch to ${ENGINE_LABELS[engine]}`,
      `Deneb will install ${ENGINE_LABELS[engine]} for Minecraft ${mc} (${detailLine}) into ${state.dataDir || "~/deneb/server"} and remove any previous engine files.\n\nWorlds, mods, plugins, server.properties, and backups are preserved.\n\nAutomatic Java Runtime: ${predictJavaForMc(mc)}${extraNote}`,
      "Install / Switch",
    );
    if (!ok) return;

    const progressBox = $("software-install-progress");
    const progressText = $("software-install-progress-text");
    progressText.textContent = usesInstaller
      ? `Running ${ENGINE_LABELS[engine]} installer (--installServer)... Check Console for live output.`
      : `Downloading ${ENGINE_LABELS[engine]} ${mc}...`;
    progressBox.classList.remove("hidden");

    try {
      await runApiAction(async (c) => {
        showToast(
          usesInstaller
            ? `Installing ${ENGINE_LABELS[engine]} ${mc} (--installServer). Check Console for live progress.`
            : `Downloading ${ENGINE_LABELS[engine]} ${mc}...`,
          "info",
        );
        const res = await c.installSoftware({
          engine,
          mc_version: mc,
          build: build || null,
          loader_version: loader || null,
          installer_version: installer || null,
        });
        state.installedFabric = res.installed;
        state.serverJarPresent = isSoftwareInstalled();
        notifyStatusChanged();
        const targetDesc = res.args_file ? `@${res.args_file}` : res.jar_name;
        recordHistory(
          "fabric",
          `Installed ${ENGINE_LABELS[engine]}`,
          `${targetDesc} (MC ${mc})`,
          "success",
        );
        showToast(`${ENGINE_LABELS[engine]} installed: ${targetDesc}`, "success");
      });
    } finally {
      progressBox.classList.add("hidden");
    }
  });

  $("btn-software-uninstall").addEventListener("click", async () => {
    const cur = state.installedFabric;
    const targetDesc =
      cur?.launch_mode === "args_file" && cur.args_file
        ? `@${cur.args_file}`
        : cur?.jar_name;
    if (!targetDesc) return;

    const ok = await askConfirm(
      "Uninstall Server Software",
      `Remove the installed server engine files (${targetDesc}, libraries/, run.sh, run.bat, user_jvm_args.txt, installer JARs, and .deneb-engine.json)?\n\nYour world/, mods/, plugins/, server.properties, and backups will NOT be deleted.`,
      "Uninstall",
      "warning",
    );
    if (!ok) return;

    await runApiAction(async (c) => {
      const res = await c.uninstallSoftware();
      state.installedFabric = res.installed;
      state.serverJarPresent = isSoftwareInstalled();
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
