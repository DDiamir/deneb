import { recordHistory } from "./history";
import { state } from "./state";
import { $, askConfirm, notifyStatusChanged, predictJavaForMc, runApiAction, showToast } from "./ui";

export function renderFabricSelectors(): void {
  if (!state.fabricVersions) return;
  state.installedFabric = state.fabricVersions.installed;
  state.serverJarPresent = Boolean(state.fabricVersions.installed.jar_name);
  notifyStatusChanged();

  const onlyStable = $<HTMLInputElement>("fabric-only-stable").checked;
  const mcSel = $<HTMLSelectElement>("fabric-mc-select");
  const loaderSel = $<HTMLSelectElement>("fabric-loader-select");
  const instSel = $<HTMLSelectElement>("fabric-installer-select");

  const installedMc = state.fabricVersions.installed.mc_version;
  const installedLoader = state.fabricVersions.installed.loader_version;
  const installedLauncher = state.fabricVersions.installed.launcher_version;

  const prevMc = mcSel.value || installedMc || "";
  const prevLoader = loaderSel.value || installedLoader || "";
  const prevInst = instSel.value || installedLauncher || "";

  const games = state.fabricVersions.game.filter((g) => !onlyStable || g.stable);
  mcSel.innerHTML = "";
  for (const g of games) {
    const opt = document.createElement("option");
    opt.value = g.version;
    if (g.version === installedMc) {
      opt.textContent = g.stable ? `${g.version} (current)` : `${g.version} (snapshot · current)`;
    } else {
      opt.textContent = g.stable ? g.version : `${g.version} (snapshot)`;
    }
    mcSel.appendChild(opt);
  }
  if (prevMc && games.some((g) => g.version === prevMc)) {
    mcSel.value = prevMc;
  }

  loaderSel.innerHTML = "";
  for (const l of state.fabricVersions.loader) {
    const opt = document.createElement("option");
    opt.value = l.version;
    if (l.version === installedLoader) {
      opt.textContent = l.stable ? `${l.version} (current)` : `${l.version} (beta · current)`;
    } else {
      opt.textContent = l.stable ? l.version : `${l.version} (beta)`;
    }
    loaderSel.appendChild(opt);
  }
  if (prevLoader && state.fabricVersions.loader.some((l) => l.version === prevLoader)) {
    loaderSel.value = prevLoader;
  }

  instSel.innerHTML = "";
  for (const i of state.fabricVersions.installer) {
    const opt = document.createElement("option");
    opt.value = i.version;
    if (i.version === installedLauncher) {
      opt.textContent = i.stable ? `${i.version} (current)` : `${i.version} (beta · current)`;
    } else {
      opt.textContent = i.stable ? i.version : `${i.version} (beta)`;
    }
    instSel.appendChild(opt);
  }
  if (prevInst && state.fabricVersions.installer.some((i) => i.version === prevInst)) {
    instSel.value = prevInst;
  }

  updateFabricJavaPreview();
}

export function updateFabricJavaPreview(): void {
  const mc = $<HTMLSelectElement>("fabric-mc-select").value;
  const preview = $("fabric-java-preview");
  preview.innerHTML = `Automatically selected Java runtime: <strong></strong>`;
  preview.querySelector("strong")!.textContent = mc ? predictJavaForMc(mc) : "--";
}

export async function loadFabricVersions(): Promise<void> {
  if (!state.client) return;
  try {
    state.fabricVersions = await state.client.getFabricVersions();
    renderFabricSelectors();
  } catch (e) {
    showToast(`Failed to load Fabric versions: ${(e as Error).message}`, "error");
  }
}

export function wireFabricEvents(): void {
  $("btn-fabric-refresh").addEventListener("click", () => void loadFabricVersions());
  $("fabric-only-stable").addEventListener("change", renderFabricSelectors);
  $("fabric-mc-select").addEventListener("change", updateFabricJavaPreview);

  $("btn-fabric-update").addEventListener("click", async () => {
    const mc = $<HTMLSelectElement>("fabric-mc-select").value;
    const loader = $<HTMLSelectElement>("fabric-loader-select").value;
    const installer = $<HTMLSelectElement>("fabric-installer-select").value;
    if (!mc || !loader) return;

    const ok = await askConfirm(
      "Install / Update Fabric server",
      `Deneb will download Fabric MC ${mc} (Loader ${loader}, Installer ${installer}) into ${state.dataDir || "~/deneb/server"} and replace the previous JAR.\n\nAutomatic Java Runtime: ${predictJavaForMc(mc)}`,
      "Install / Update",
    );
    if (!ok) return;

    await runApiAction(async (c) => {
      showToast("Downloading Fabric...", "info");
      const res = await c.updateFabric(mc, loader, installer);
      state.installedFabric = res.installed;
      state.serverJarPresent = Boolean(res.installed.jar_name);
      notifyStatusChanged();
      recordHistory(
        "fabric",
        "Updated Fabric server",
        `${res.jar_name} (MC ${mc}, Loader ${loader})`,
        "success",
      );
      showToast(`Fabric installed: ${res.jar_name}`, "success");
    });
  });
}
