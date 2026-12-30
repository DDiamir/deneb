import {
  DaemonClient,
  detectBestEndpoint,
  extractEndpointHost,
  generateProfileId,
  normalizeEndpointUrl,
  replaceEndpointPort,
  saveSettings,
} from "./api";
import { recordHistory } from "./history";
import { getActiveProfile, state } from "./state";
import type { JavaRuntimeInfo, ServerProfile } from "./types";
import {
  $,
  askConfirm,
  formatMbGiB,
  formatSize,
  getProfileEndpointLabel,
  notifyStatusChanged,
  runApiAction,
  showToast,
} from "./ui";

const JAVA_MC_RANGES: Record<number, string> = {
  8: "MC 1.0 – 1.16.5",
  16: "MC 1.17 – 1.17.1",
  17: "MC 1.18 – 1.20.4",
  21: "MC 1.20.5 – 1.21.11",
  25: "MC 26.1+",
};

export interface SettingsCallbacks {
  onResetView: () => void;
  onReconnect: () => Promise<void>;
}

let settingsCallbacks: SettingsCallbacks = {
  onResetView: () => {},
  onReconnect: async () => {},
};

export function registerSettingsCallbacks(cb: SettingsCallbacks): void {
  settingsCallbacks = cb;
}

export function renderServerSelector(): void {
  const listEl = $("sidebar-server-list");
  const countEl = $("sidebar-server-count");
  listEl.innerHTML = "";
  countEl.textContent = String(state.appSettings.servers.length);

  if (state.appSettings.servers.length === 0) {
    listEl.innerHTML = `<div class="sidebar-empty">No servers configured yet.</div>`;
    return;
  }

  const active = getActiveProfile();
  for (const srv of state.appSettings.servers) {
    const isActive = active?.id === srv.id;
    const btn = document.createElement("button");
    btn.type = "button";
    btn.role = "option";
    btn.setAttribute("aria-selected", String(isActive));
    btn.className = `sidebar-server-item${isActive ? " active" : ""}`;

    const nameEl = document.createElement("span");
    nameEl.className = "sidebar-server-name";
    nameEl.textContent = srv.server_name;

    const addrEl = document.createElement("span");
    addrEl.className = "sidebar-server-addr";
    addrEl.textContent = getProfileEndpointLabel(srv);
    if (srv.primary_url) {
      btn.title = `Daemon endpoint: ${srv.primary_url}`;
    }

    btn.append(nameEl, addrEl);
    btn.addEventListener("click", async () => {
      if (srv.id === state.appSettings.active_server_id) return;
      state.appSettings = await saveSettings({
        ...state.appSettings,
        active_server_id: srv.id,
      });
      settingsCallbacks.onResetView();
      renderServerSelector();
      notifyStatusChanged();
      await settingsCallbacks.onReconnect();
    });

    listEl.appendChild(btn);
  }
}

export function setSettingsTab(tab: "connection" | "daemon"): void {
  document.querySelectorAll<HTMLButtonElement>("[data-settings-tab]").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.settingsTab === tab);
  });
  $("new-instance-form").classList.add("hidden");
  $("settings-form").classList.toggle("hidden", tab !== "connection");
  $("daemon-config-form").classList.toggle("hidden", tab !== "daemon");

  if (tab === "daemon") {
    void populateDaemonConfigForm();
  }
}

interface UniqueServerHost {
  key: string;
  hostLabel: string;
  hostName: string | null;
  representative: ServerProfile;
  instanceCount: number;
}

function getServerHostKeys(profile: ServerProfile): string[] {
  const keys = [
    extractEndpointHost(profile.primary_url),
    extractEndpointHost(profile.secondary_url),
  ].filter(Boolean);
  return Array.from(new Set(keys));
}

function getUniqueServerHosts(): UniqueServerHost[] {
  const active = getActiveProfile();
  const groups: Array<{
    keys: Set<string>;
    profiles: ServerProfile[];
  }> = [];

  for (const srv of state.appSettings.servers) {
    const keys = getServerHostKeys(srv);
    const existing = groups.find((g) => keys.some((k) => g.keys.has(k)));
    if (existing) {
      keys.forEach((k) => existing.keys.add(k));
      existing.profiles.push(srv);
    } else {
      groups.push({
        keys: new Set(keys.length > 0 ? keys : [srv.id]),
        profiles: [srv],
      });
    }
  }

  return groups.map((group) => {
    const activeMatch = active && group.profiles.find((p) => p.id === active.id);
    const tokenMatch = group.profiles.find((p) => p.auth_token.trim().length > 0);
    const representative = activeMatch ?? tokenMatch ?? group.profiles[0];
    const hostLabel =
      extractEndpointHost(representative.primary_url) ||
      extractEndpointHost(representative.secondary_url) ||
      representative.host_name?.trim() ||
      representative.id;
    const hostName =
      representative.host_name?.trim() ||
      group.profiles.find((p) => p.host_name?.trim())?.host_name?.trim() ||
      null;
    const key = Array.from(group.keys)[0] ?? representative.id;
    return {
      key,
      hostLabel,
      hostName,
      representative,
      instanceCount: group.profiles.length,
    };
  });
}

function populateTargetHostSelect(): void {
  const select = $<HTMLSelectElement>("new-inst-target-host");
  select.innerHTML = "";

  const hosts = getUniqueServerHosts();
  const active = getActiveProfile();
  const activeHostKey = active ? getServerHostKeys(active)[0] : "";

  for (const h of hosts) {
    const opt = document.createElement("option");
    opt.value = h.representative.id;
    const hasDistinctName =
      h.hostName && h.hostName.toLowerCase() !== h.hostLabel.toLowerCase();
    if (hasDistinctName) {
      opt.textContent =
        h.instanceCount > 1
          ? `${h.hostName} (${h.hostLabel}) · ${h.instanceCount} instances`
          : `${h.hostName} (${h.hostLabel})`;
    } else {
      opt.textContent =
        h.instanceCount > 1 ? `${h.hostLabel} (${h.instanceCount} instances)` : h.hostLabel;
    }
    select.appendChild(opt);
  }

  const preferred =
    hosts.find((h) => active && h.representative.id === active.id) ??
    hosts.find((h) => activeHostKey && h.key === activeHostKey) ??
    hosts[0];
  if (preferred) {
    select.value = preferred.representative.id;
  }
}

function setNewInstanceStatus(variant: "ok" | "warn" | "error" | "hidden", text = ""): void {
  const box = $("new-instance-status");
  if (variant === "hidden") {
    box.className = "probe-result hidden";
    box.textContent = "";
    return;
  }
  box.className = `probe-result probe-result-${variant}`;
  box.textContent = text;
}

function setAddServerMode(mode: "instance" | "external"): void {
  state.addServerMode = mode;
  document.querySelectorAll<HTMLButtonElement>("[data-add-mode]").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.addMode === mode);
  });
  $("daemon-config-form").classList.add("hidden");
  $("new-instance-form").classList.toggle("hidden", mode !== "instance");
  $("settings-form").classList.toggle("hidden", mode !== "external");
}

function setProbeResult(variant: "ok" | "warn" | "error" | "hidden", text = ""): void {
  const box = $("test-connection-result");
  if (variant === "hidden") {
    box.className = "probe-result hidden";
    box.textContent = "";
    return;
  }
  box.className = `probe-result probe-result-${variant}`;
  box.textContent = text;
}

export function openSettingsModal(
  mode: "edit" | "add" = "edit",
  initialTab: "connection" | "daemon" = "connection",
): void {
  state.settingsMode = mode;
  const active = getActiveProfile();
  const isFirstServer = state.appSettings.servers.length === 0;
  const isAdd = mode === "add" || !active;
  const showAddModeSwitcher = isAdd && !isFirstServer;

  $("settings-modal-title").textContent = isAdd
    ? isFirstServer
      ? "Connection Setup (First Server)"
      : "Add Server"
    : `Settings — ${active.server_name}`;

  $("settings-tabs-bar").classList.toggle("hidden", showAddModeSwitcher);
  $("add-server-mode-bar").classList.toggle("hidden", !showAddModeSwitcher);
  $("tab-settings-daemon").classList.toggle("hidden", isAdd);
  $("btn-delete-profile").classList.toggle("hidden", isAdd || !active);

  if (isAdd) {
    $<HTMLInputElement>("cfg-server-name").value = isFirstServer
      ? "Main Server"
      : `Server ${state.appSettings.servers.length + 1}`;
    $<HTMLInputElement>("cfg-host-name").value = "";
    $<HTMLInputElement>("cfg-primary-url").value = "";
    $<HTMLInputElement>("cfg-secondary-url").value = "";
    $<HTMLInputElement>("cfg-token").value = "";
    $<HTMLInputElement>("cfg-ftp-user").value = "";
  } else {
    $<HTMLInputElement>("cfg-server-name").value = active.server_name;
    $<HTMLInputElement>("cfg-host-name").value = active.host_name ?? "";
    $<HTMLInputElement>("cfg-primary-url").value = active.primary_url;
    $<HTMLInputElement>("cfg-secondary-url").value = active.secondary_url;
    $<HTMLInputElement>("cfg-token").value = active.auth_token;
    $<HTMLInputElement>("cfg-ftp-user").value = active.ftp_user;
  }

  setProbeResult("hidden");
  setNewInstanceStatus("hidden");

  if (showAddModeSwitcher) {
    populateTargetHostSelect();
    $<HTMLInputElement>("new-inst-server-name").value = "";
    $<HTMLInputElement>("new-inst-ftp-user").value = "";
    setAddServerMode("instance");
  } else {
    setSettingsTab(isAdd ? "connection" : initialTab);
  }

  const modal = $("settings-modal");
  modal.classList.toggle("modal-backdrop-first-run", isFirstServer);
  modal.classList.remove("hidden");
}

export function closeSettingsModal(): void {
  if (state.creatingInstance) return;
  const modal = $("settings-modal");
  modal.classList.add("hidden");
  modal.classList.remove("modal-backdrop-first-run");
}

function renderJavaRuntimes(): void {
  const listEl = $("daemon-java-runtimes-list");
  const refreshBtn = $<HTMLButtonElement>("btn-refresh-java-runtimes");
  listEl.innerHTML = "";

  if (!state.client) {
    refreshBtn.disabled = true;
    listEl.innerHTML = `<div class="empty-state">Connect to a server to manage Java runtimes.</div>`;
    return;
  }

  refreshBtn.disabled = state.javaBusyMajor !== null;

  if (state.javaRuntimes.length === 0) {
    listEl.innerHTML = `<div class="empty-state">Loading Java runtimes...</div>`;
    return;
  }

  for (const rt of state.javaRuntimes) {
    listEl.appendChild(buildJavaRuntimeRow(rt));
  }
}

function buildJavaRuntimeRow(rt: JavaRuntimeInfo): HTMLElement {
  const row = document.createElement("div");
  row.className = "java-runtime-row";

  const info = document.createElement("div");
  info.className = "java-runtime-info";

  const titleRow = document.createElement("div");
  titleRow.className = "java-runtime-title-row";

  const title = document.createElement("span");
  title.className = "java-runtime-name";
  title.textContent = `Java ${rt.major}`;

  const mcRange = document.createElement("span");
  mcRange.className = "java-runtime-range";
  mcRange.textContent = JAVA_MC_RANGES[rt.major] ?? "";

  const statusBadge = document.createElement("span");
  statusBadge.className = `java-runtime-badge ${
    rt.installed ? "java-runtime-badge-installed" : "java-runtime-badge-missing"
  }`;
  statusBadge.textContent = rt.installed ? "Installed" : "Not Installed";

  titleRow.append(title, mcRange, statusBadge);

  if (rt.installed && !rt.managed) {
    const sysBadge = document.createElement("span");
    sysBadge.className = "java-runtime-badge java-runtime-badge-system";
    sysBadge.textContent = "System";
    sysBadge.title = "External runtime (not managed by Deneb)";
    titleRow.appendChild(sysBadge);
  }

  if (rt.in_use) {
    const useBadge = document.createElement("span");
    useBadge.className = "java-runtime-badge java-runtime-badge-inuse";
    useBadge.textContent = "In Use";
    titleRow.appendChild(useBadge);
  }

  const meta = document.createElement("div");
  meta.className = "java-runtime-meta";
  const parts: string[] = [];
  if (rt.installed && rt.version) parts.push(`v${rt.version}`);
  if (rt.installed && rt.size_bytes != null) parts.push(formatSize(rt.size_bytes));
  meta.textContent =
    parts.length > 0 ? parts.join(" · ") : rt.installed ? "Executable available" : "On-demand download from Adoptium";

  const pathEl = document.createElement("code");
  pathEl.className = "java-runtime-path";
  pathEl.textContent = rt.path;
  pathEl.title = rt.path;

  info.append(titleRow, meta, pathEl);

  const actions = document.createElement("div");
  actions.className = "java-runtime-actions";

  const anyBusy = state.javaBusyMajor !== null;
  const isThisBusy = state.javaBusyMajor === rt.major;

  if (!rt.installed) {
    const installBtn = document.createElement("button");
    installBtn.type = "button";
    installBtn.className = "btn btn-primary btn-sm";
    installBtn.textContent = isThisBusy ? "Installing..." : "Install";
    installBtn.disabled = anyBusy;
    installBtn.addEventListener("click", () => void handleInstallJavaRuntime(rt.major));
    actions.appendChild(installBtn);
  } else {
    const removeBtn = document.createElement("button");
    removeBtn.type = "button";
    removeBtn.className = "btn btn-danger btn-sm";
    removeBtn.textContent = isThisBusy ? "Removing..." : "Remove";
    removeBtn.disabled = anyBusy || rt.in_use || !rt.managed;
    if (rt.in_use) {
      removeBtn.title = "Stop the running server before removing this runtime.";
    } else if (!rt.managed) {
      removeBtn.title = "External system runtime cannot be removed from Deneb.";
    }
    removeBtn.addEventListener("click", () => void handleRemoveJavaRuntime(rt));
    actions.appendChild(removeBtn);
  }

  row.append(info, actions);
  return row;
}

export async function loadJavaRuntimes(): Promise<void> {
  if (!state.client) {
    state.javaRuntimes = [];
    renderJavaRuntimes();
    return;
  }

  renderJavaRuntimes();
  try {
    const res = await state.client.getJavaRuntimes();
    state.javaRuntimes = res.runtimes;
    renderJavaRuntimes();
  } catch (e) {
    const listEl = $("daemon-java-runtimes-list");
    listEl.innerHTML = `<div class="empty-state">Failed to load Java runtimes.</div>`;
    showToast(`Failed to load Java runtimes: ${(e as Error).message}`, "error");
  }
}

async function handleInstallJavaRuntime(major: number): Promise<void> {
  if (!state.client || state.javaBusyMajor !== null) return;
  state.javaBusyMajor = major;
  renderJavaRuntimes();
  showToast(`Downloading and installing Eclipse Temurin ${major}...`, "info");

  try {
    const info = await state.client.installJavaRuntime(major);
    showToast(
      `Installed Eclipse Temurin ${major}${info.version ? ` (${info.version})` : ""}.`,
      "success",
    );
    recordHistory(
      "config",
      "Installed Java runtime",
      `Eclipse Temurin ${major}${info.version ? ` v${info.version}` : ""} (${info.path})`,
      "success",
    );
    await populateDaemonConfigForm();
  } catch (e) {
    showToast(`Failed to install Java ${major}: ${(e as Error).message}`, "error");
  } finally {
    state.javaBusyMajor = null;
    renderJavaRuntimes();
  }
}

async function handleRemoveJavaRuntime(rt: JavaRuntimeInfo): Promise<void> {
  if (!state.client || state.javaBusyMajor !== null) return;
  const ok = await askConfirm(
    "Remove Java runtime",
    `Remove managed Eclipse Temurin ${rt.major} from:\n\n${rt.path}\n\nYou can reinstall it on demand at any time.`,
    "Remove",
    "warning",
  );
  if (!ok) return;

  state.javaBusyMajor = rt.major;
  renderJavaRuntimes();

  try {
    await state.client.deleteJavaRuntime(rt.major);
    showToast(`Removed Eclipse Temurin ${rt.major}.`, "info");
    recordHistory("config", "Removed Java runtime", `Eclipse Temurin ${rt.major}`, "warn");
    await populateDaemonConfigForm();
  } catch (e) {
    showToast(`Failed to remove Java ${rt.major}: ${(e as Error).message}`, "error");
  } finally {
    state.javaBusyMajor = null;
    renderJavaRuntimes();
  }
}

export async function populateDaemonConfigForm(): Promise<void> {
  const disconnectedBox = $("daemon-config-disconnected");
  const saveBtn = $<HTMLButtonElement>("btn-save-daemon-cfg");
  const inputs = [
    "daemon-memory",
    "daemon-data-dir",
    "daemon-backups-dir",
    "daemon-java8",
    "daemon-java16",
    "daemon-java17",
    "daemon-java21",
    "daemon-java25",
    "daemon-ftp-user",
  ].map((id) => $<HTMLInputElement>(id));

  if (!state.client) {
    disconnectedBox.classList.remove("hidden");
    saveBtn.disabled = true;
    inputs.forEach((inp) => (inp.disabled = true));
    $("daemon-ram-hint").innerHTML = `Host physical RAM: <strong>--</strong>`;
    state.javaRuntimes = [];
    renderJavaRuntimes();
    return;
  }

  disconnectedBox.classList.add("hidden");
  saveBtn.disabled = true;
  inputs.forEach((inp) => (inp.disabled = true));

  try {
    const cfg = await state.client.getDaemonConfig();
    state.daemonConfig = cfg;
    state.totalRamMb = cfg.total_ram_mb;
    state.maxBackups = cfg.max_backups;

    $<HTMLInputElement>("daemon-memory").value = cfg.memory;
    $<HTMLInputElement>("daemon-data-dir").value = cfg.data_dir;
    $<HTMLInputElement>("daemon-backups-dir").value = cfg.backups_dir;
    $<HTMLInputElement>("daemon-java8").value = cfg.java_8_bin;
    $<HTMLInputElement>("daemon-java16").value = cfg.java_16_bin;
    $<HTMLInputElement>("daemon-java17").value = cfg.java_17_bin;
    $<HTMLInputElement>("daemon-java21").value = cfg.java_21_bin;
    $<HTMLInputElement>("daemon-java25").value = cfg.java_25_bin;
    $<HTMLInputElement>("daemon-ftp-user").value = cfg.ftp_user;

    const hintEl = $("daemon-ram-hint");
    hintEl.innerHTML = `Host physical RAM: <strong></strong> · Current effective limit: <code></code>`;
    hintEl.querySelector("strong")!.textContent = formatMbGiB(cfg.total_ram_mb);
    hintEl.querySelector("code")!.textContent = `-Xmx${cfg.effective_memory}`;

    saveBtn.disabled = false;
    inputs.forEach((inp) => (inp.disabled = false));
    void loadJavaRuntimes();
  } catch (e) {
    showToast(`Failed to load daemon config.toml: ${(e as Error).message}`, "error");
  }
}

export async function testConnectionFromModal(): Promise<void> {
  const primaryInput = $<HTMLInputElement>("cfg-primary-url");
  const secondaryInput = $<HTMLInputElement>("cfg-secondary-url");
  const tokenInput = $<HTMLInputElement>("cfg-token");

  const primary = normalizeEndpointUrl(primaryInput.value);
  const secondary = normalizeEndpointUrl(secondaryInput.value);
  primaryInput.value = primary;
  secondaryInput.value = secondary;

  if (!primary) {
    setProbeResult("error", "Enter at least the Primary Endpoint (e.g. 192.168.1.100).");
    return;
  }

  const btn = $<HTMLButtonElement>("btn-test-connection");
  btn.disabled = true;
  setProbeResult("warn", "Testing connection (800ms timeout)...");

  try {
    const probe = await detectBestEndpoint({
      primary_url: primary,
      secondary_url: secondary,
      auth_token: tokenInput.value.trim(),
    });

    if (!probe.connected) {
      setProbeResult("error", probe.error ?? "Could not connect to deneb-daemon.");
      return;
    }

    const modeLabel = probe.mode === "PRIMARY" ? "Primary" : "Secondary";
    const latency = probe.latency_ms != null ? `${probe.latency_ms} ms` : "--";
    const ramText =
      probe.total_ram_mb != null ? ` · Host RAM: ${formatMbGiB(probe.total_ram_mb)}` : "";

    if (probe.auth_ok) {
      const hostNameInput = $<HTMLInputElement>("cfg-host-name");
      if (probe.host_name && !hostNameInput.value.trim()) {
        hostNameInput.value = probe.host_name;
      }
      const hostNameText = probe.host_name ? ` · Host: ${probe.host_name}` : "";
      setProbeResult(
        "ok",
        `Connected (${modeLabel} · ${probe.base_url})${hostNameText} · Latency: ${latency}${ramText} · Auth: OK`,
      );
    } else {
      setProbeResult(
        "warn",
        `Server reachable (${modeLabel} · ${latency}${ramText}), but auth_token is invalid or empty.`,
      );
    }
  } finally {
    btn.disabled = false;
  }
}

export function wireSettingsEvents(): void {
  document.querySelectorAll<HTMLButtonElement>("[data-settings-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      setSettingsTab(btn.dataset.settingsTab as "connection" | "daemon");
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-add-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (state.creatingInstance) return;
      setAddServerMode(btn.dataset.addMode as "instance" | "external");
    });
  });

  $("btn-add-server").addEventListener("click", () => openSettingsModal("add", "connection"));
  $("btn-reconnect").addEventListener("click", () => void settingsCallbacks.onReconnect());
  $("btn-open-settings").addEventListener("click", () =>
    openSettingsModal(getActiveProfile() ? "edit" : "add", "connection"),
  );
  $("btn-close-settings").addEventListener("click", closeSettingsModal);
  $("btn-cancel-settings").addEventListener("click", closeSettingsModal);
  $("btn-cancel-new-instance").addEventListener("click", closeSettingsModal);
  $("btn-cancel-daemon-cfg").addEventListener("click", closeSettingsModal);
  $("btn-refresh-java-runtimes").addEventListener("click", () => void loadJavaRuntimes());

  // Create New Isolated Instance on Same Server PC
  $("new-instance-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    if (state.creatingInstance) return;

    const targetSelect = $<HTMLSelectElement>("new-inst-target-host");
    const nameInput = $<HTMLInputElement>("new-inst-server-name");
    const cancelBtn = $<HTMLButtonElement>("btn-cancel-new-instance");
    const createBtn = $<HTMLButtonElement>("btn-create-instance");
    const createLabel = $("btn-create-instance-label");
    const closeBtn = $<HTMLButtonElement>("btn-close-settings");
    const modeBtns = document.querySelectorAll<HTMLButtonElement>("[data-add-mode]");

    const serverName = nameInput.value.trim();
    if (!serverName) {
      setNewInstanceStatus("error", "Enter a Server Name for the new instance.");
      return;
    }

    const targetProfile = state.appSettings.servers.find((s) => s.id === targetSelect.value);
    if (!targetProfile) {
      setNewInstanceStatus("error", "Select a valid Target Host.");
      return;
    }

    state.creatingInstance = true;
    targetSelect.disabled = true;
    nameInput.disabled = true;
    cancelBtn.disabled = true;
    createBtn.disabled = true;
    closeBtn.disabled = true;
    modeBtns.forEach((b) => (b.disabled = true));
    createLabel.textContent = "Creating Instance...";
    setNewInstanceStatus("warn", "Connecting to target host and provisioning new instance...");

    let createdSuccess = false;
    try {
      const active = getActiveProfile();
      let targetClient: DaemonClient | null = null;
      let detectedHostName = targetProfile.host_name?.trim() || "";

      if (
        active &&
        targetProfile.id === active.id &&
        state.client &&
        state.connection?.connected &&
        state.connection.auth_ok
      ) {
        targetClient = state.client;
        if (!detectedHostName && state.hostName) {
          detectedHostName = state.hostName;
        }
      } else {
        const probe = await detectBestEndpoint(targetProfile);
        if (!probe.connected) {
          throw new Error(probe.error ?? "Target Host is unreachable.");
        }
        if (!probe.auth_ok) {
          throw new Error(
            "Target Host responded, but its authentication token is invalid or missing.",
          );
        }
        targetClient = new DaemonClient(probe.base_url, targetProfile.auth_token);
        if (!detectedHostName && probe.host_name) {
          detectedHostName = probe.host_name;
        }
      }

      setNewInstanceStatus(
        "warn",
        "Creating isolated directories, config, and systemd service on target host...",
      );
      const created = await targetClient.createInstance(serverName);

      const customFtpUser = $<HTMLInputElement>("new-inst-ftp-user").value.trim();
      const newProfile: ServerProfile = {
        id: generateProfileId(),
        server_name: serverName,
        ...(detectedHostName ? { host_name: detectedHostName } : {}),
        primary_url: replaceEndpointPort(targetProfile.primary_url, created.port),
        secondary_url: targetProfile.secondary_url.trim()
          ? replaceEndpointPort(targetProfile.secondary_url, created.port)
          : "",
        auth_token: created.auth_token,
        ftp_user: customFtpUser || targetProfile.ftp_user,
      };

      state.appSettings = await saveSettings({
        active_server_id: newProfile.id,
        servers: [...state.appSettings.servers, newProfile],
      });

      recordHistory(
        "instance",
        "Created server instance",
        `Instance #${created.instance_number} (${newProfile.server_name}) on port ${created.port}`,
        "success",
        newProfile,
      );

      createdSuccess = true;
      state.creatingInstance = false;
      closeSettingsModal();
      settingsCallbacks.onResetView();
      renderServerSelector();
      notifyStatusChanged();
      showToast(
        `Created instance #${created.instance_number} "${newProfile.server_name}" on port ${created.port}. Connecting...`,
        "success",
      );
      void settingsCallbacks.onReconnect();
    } catch (err) {
      const msg = (err as Error).message || "Failed to create server instance.";
      setNewInstanceStatus("error", msg);
      showToast(msg, "error");
    } finally {
      state.creatingInstance = false;
      targetSelect.disabled = false;
      nameInput.disabled = false;
      cancelBtn.disabled = false;
      createBtn.disabled = false;
      closeBtn.disabled = false;
      modeBtns.forEach((b) => (b.disabled = false));
      createLabel.textContent = "Create Server Instance";
      if (!createdSuccess) {
        nameInput.focus();
      }
    }
  });

  // Normalize endpoint inputs on blur
  $<HTMLInputElement>("cfg-primary-url").addEventListener("blur", (e) => {
    const inp = e.target as HTMLInputElement;
    if (inp.value.trim()) inp.value = normalizeEndpointUrl(inp.value);
  });
  $<HTMLInputElement>("cfg-secondary-url").addEventListener("blur", (e) => {
    const inp = e.target as HTMLInputElement;
    if (inp.value.trim()) inp.value = normalizeEndpointUrl(inp.value);
  });

  $("btn-test-connection").addEventListener("click", () => void testConnectionFromModal());

  $("btn-delete-profile").addEventListener("click", async () => {
    const active = getActiveProfile();
    if (!active) return;
    const ok = await askConfirm(
      "Delete server profile",
      `Are you sure you want to delete profile "${active.server_name}" from Deneb? No files on the remote server will be removed.`,
      "Delete profile",
      "warning",
    );
    if (!ok) return;

    const remaining = state.appSettings.servers.filter((s) => s.id !== active.id);
    state.appSettings = await saveSettings({
      active_server_id: remaining[0]?.id ?? "",
      servers: remaining,
    });
    closeSettingsModal();
    settingsCallbacks.onResetView();
    renderServerSelector();
    notifyStatusChanged();
    showToast(`Deleted profile "${active.server_name}"`, "info");
    recordHistory("instance", "Deleted profile", active.server_name, "warn", active);
    await settingsCallbacks.onReconnect();
  });

  $("settings-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const primaryUrl = normalizeEndpointUrl($<HTMLInputElement>("cfg-primary-url").value);
    const secondaryUrl = normalizeEndpointUrl($<HTMLInputElement>("cfg-secondary-url").value);
    if (!primaryUrl) {
      showToast("Please enter a valid Primary Endpoint", "error");
      return;
    }

    const active = getActiveProfile();
    const isAdd = state.settingsMode === "add" || !active;
    const hostName = $<HTMLInputElement>("cfg-host-name").value.trim();
    const profile: ServerProfile = {
      id: isAdd ? generateProfileId() : active.id,
      server_name: $<HTMLInputElement>("cfg-server-name").value.trim() || "Minecraft Server",
      ...(hostName ? { host_name: hostName } : {}),
      primary_url: primaryUrl,
      secondary_url: secondaryUrl,
      auth_token: $<HTMLInputElement>("cfg-token").value.trim(),
      ftp_user: $<HTMLInputElement>("cfg-ftp-user").value.trim(),
    };

    const nextServers = isAdd
      ? [...state.appSettings.servers, profile]
      : state.appSettings.servers.map((s) => (s.id === profile.id ? profile : s));

    state.appSettings = await saveSettings({
      active_server_id: profile.id,
      servers: nextServers,
    });

    recordHistory(
      "instance",
      isAdd ? "Added external server" : "Updated profile",
      `${profile.server_name} (${profile.primary_url})`,
      "success",
      profile,
    );

    closeSettingsModal();
    settingsCallbacks.onResetView();
    renderServerSelector();
    notifyStatusChanged();
    showToast(
      isAdd
        ? `Added server "${profile.server_name}". Connecting...`
        : "Settings saved. Reconnecting...",
      "success",
    );
    void settingsCallbacks.onReconnect();
  });

  // Save Daemon Config (PUT /api/config — inside Settings modal)
  $("daemon-config-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    if (!state.client) {
      showToast("Not connected to deneb-daemon", "error");
      return;
    }

    await runApiAction(async (c) => {
      const updated = await c.saveDaemonConfig({
        memory: $<HTMLInputElement>("daemon-memory").value.trim(),
        data_dir: $<HTMLInputElement>("daemon-data-dir").value.trim(),
        backups_dir: $<HTMLInputElement>("daemon-backups-dir").value.trim(),
        java_8_bin: $<HTMLInputElement>("daemon-java8").value.trim(),
        java_16_bin: $<HTMLInputElement>("daemon-java16").value.trim(),
        java_17_bin: $<HTMLInputElement>("daemon-java17").value.trim(),
        java_21_bin: $<HTMLInputElement>("daemon-java21").value.trim(),
        java_25_bin: $<HTMLInputElement>("daemon-java25").value.trim(),
        ftp_user: $<HTMLInputElement>("daemon-ftp-user").value.trim(),
      });
      state.daemonConfig = updated;
      state.memory = updated.effective_memory;
      state.dataDir = updated.data_dir;
      state.maxBackups = updated.max_backups;
      await populateDaemonConfigForm();
      notifyStatusChanged();
      showToast(
        `Daemon settings saved (effective RAM: -Xmx${updated.effective_memory})`,
        "success",
      );
      recordHistory(
        "config",
        "Saved daemon config",
        `memory=${updated.memory} (effective -Xmx${updated.effective_memory}), data_dir=${updated.data_dir}`,
        "success",
      );
    });
  });
}
