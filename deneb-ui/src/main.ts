import "./styles.css";
import { createIcon, hydrateIcons } from "./icons";
import {
  DaemonClient,
  detectBestEndpoint,
  extractEndpointHost,
  generateProfileId,
  loadSettings,
  normalizeEndpointUrl,
  replaceEndpointPort,
  saveSettings,
} from "./api";
import type {
  AppSettings,
  BackupItem,
  ConsoleLine,
  DaemonConfigResponse,
  EndpointProbeResult,
  FabricVersionsResponse,
  FtpInfo,
  InstalledFabricInfo,
  MetricsSnapshot,
  ModItem,
  PlayersOverview,
  PropertyEntry,
  ServerProfile,
  ServerStatus,
  WsEvent,
} from "./types";

// ---------------------------------------------------------------------------
// Application State
// ---------------------------------------------------------------------------

interface AppState {
  appSettings: AppSettings;
  connection: EndpointProbeResult | null;
  client: DaemonClient | null;
  ws: WebSocket | null;
  reconnectTimer: number | null;
  status: ServerStatus;
  installedFabric: InstalledFabricInfo | null;
  ftp: FtpInfo;
  memory: string;
  totalRamMb: number;
  serverJarPresent: boolean;
  eulaAccepted: boolean;
  ftpAvailable: boolean;
  dataDir: string;
  autoRestartEnabled: boolean;
  autoRestartIntervalMinutes: number;
  autoRestartBackup: boolean;
  autoRestartDraftEnabled: boolean;
  autoRestartDraftHours: number;
  autoRestartDraftBackup: boolean;
  autoRestartDirty: boolean;
  maxBackups: number;
  maxBackupsDirty: boolean;
  nextAutoRestartAt: number | null;
  restoreLocked: boolean;
  backups: BackupItem[];
  consoleLines: ConsoleLine[];
  commandHistory: string[];
  historyIndex: number;
  players: PlayersOverview;
  mods: ModItem[];
  properties: PropertyEntry[];
  propertiesDirty: boolean;
  fabricVersions: FabricVersionsResponse | null;
  daemonConfig: DaemonConfigResponse | null;
  busyAction: boolean;
  settingsMode: "edit" | "add";
  addServerMode: "instance" | "external";
  creatingInstance: boolean;
}

const state: AppState = {
  appSettings: {
    active_server_id: "",
    servers: [],
  },
  connection: null,
  client: null,
  ws: null,
  reconnectTimer: null,
  status: "OFFLINE",
  installedFabric: null,
  ftp: { active: false, port: 21, user: "", root_dir: "", relative_dir: "" },
  memory: "auto",
  totalRamMb: 0,
  serverJarPresent: true,
  eulaAccepted: true,
  ftpAvailable: true,
  dataDir: "",
  autoRestartEnabled: false,
  autoRestartIntervalMinutes: 360,
  autoRestartBackup: false,
  autoRestartDraftEnabled: false,
  autoRestartDraftHours: 6,
  autoRestartDraftBackup: false,
  autoRestartDirty: false,
  maxBackups: 2,
  maxBackupsDirty: false,
  nextAutoRestartAt: null,
  restoreLocked: false,
  backups: [],
  consoleLines: [],
  commandHistory: [],
  historyIndex: -1,
  players: { online: [], whitelist: [], ops: [] },
  mods: [],
  properties: [],
  propertiesDirty: false,
  fabricVersions: null,
  daemonConfig: null,
  busyAction: false,
  settingsMode: "edit",
  addServerMode: "instance",
  creatingInstance: false,
};

const MAX_RENDERED_LINES = 600;

function getActiveProfile(): ServerProfile | null {
  if (state.appSettings.servers.length === 0) return null;
  return (
    state.appSettings.servers.find((s) => s.id === state.appSettings.active_server_id) ??
    state.appSettings.servers[0]
  );
}

// ---------------------------------------------------------------------------
// DOM Helpers
// ---------------------------------------------------------------------------

function $<T extends HTMLElement>(id: string): T {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element #${id}`);
  return el as T;
}

function showToast(message: string, variant: "info" | "success" | "error" | "warn" = "info"): void {
  const container = $("toast-container");
  const el = document.createElement("div");
  el.className = `toast toast-${variant}`;
  el.textContent = message;
  container.appendChild(el);
  window.setTimeout(() => {
    el.remove();
  }, 4200);
}

function formatBytesGiB(bytes: number): string {
  const gib = bytes / 1024 ** 3;
  return `${gib.toFixed(2)} GB`;
}

function formatMbGiB(mb: number): string {
  if (!mb || mb <= 0) return "--";
  return `${(mb / 1024).toFixed(1)} GB (${mb} MB)`;
}

function formatSize(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

function formatUptime(secs: number): string {
  if (!secs || secs <= 0) return "--";
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  if (d > 0) return `${d}d ${h}h ${m}m`;
  if (h > 0) return `${h}h ${m}m ${s}s`;
  return `${m}m ${s}s`;
}

function formatCountdownShort(remainingSecs: number): string {
  const secs = Math.max(0, Math.floor(remainingSecs));
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m ${s}s`;
  return `${s}s`;
}

function minutesToClockHours(minutes: number): number {
  const rawHours = Math.round((minutes || 360) / 60);
  return Math.min(12, Math.max(1, rawHours));
}

function predictJavaForMc(mcVersion: string): string {
  const match = mcVersion.match(/^(\d+)\.(\d+)(?:\.(\d+))?/);
  if (!match) return "Temurin 21 JRE (Java 21)";
  const major = Number(match[1]);
  const minor = Number(match[2]);
  const patch = Number(match[3] ?? 0);
  if (major < 1 || (major === 1 && minor < 17)) {
    return "Temurin 8 JRE (Java 8)";
  }
  if (major === 1 && (minor < 20 || (minor === 20 && patch < 5))) {
    return "Temurin 17 JRE (Java 17)";
  }
  return "Temurin 21 JRE (Java 21)";
}

function switchMainTab(target: string): void {
  document.querySelectorAll(".tab-btn").forEach((b) => {
    b.classList.toggle("active", (b as HTMLElement).dataset.tab === target);
  });
  document.querySelectorAll(".tab-panel").forEach((p) => {
    p.classList.toggle("active", p.id === `panel-${target}`);
  });

  if (target === "players" && state.client) {
    void state.client.getPlayers().then((p) => {
      state.players = p;
      renderPlayers();
    });
  } else if (target === "mods-props" && state.client) {
    void Promise.all([state.client.listMods(), state.client.getProperties()]).then(
      ([mods, props]) => {
        state.mods = mods;
        if (!state.propertiesDirty) state.properties = props;
        renderMods();
        renderProperties();
      },
    );
  } else if (target === "fabric" && !state.fabricVersions && state.client) {
    void loadFabricVersions();
  } else if (target === "auto-restart") {
    renderAutoRestartTab();
    renderBackupsPanel();
    if (state.client) {
      void Promise.all([
        state.daemonConfig ? Promise.resolve(state.daemonConfig) : state.client.getDaemonConfig(),
        state.client.listBackups(),
      ])
        .then(([cfg, backupsRes]) => {
          state.daemonConfig = cfg;
          state.totalRamMb = cfg.total_ram_mb;
          state.maxBackups = backupsRes.max_backups;
          state.backups = backupsRes.backups;
          state.restoreLocked = backupsRes.restore_locked;
          renderAutoRestartTab();
          renderBackupsPanel();
        })
        .catch(() => {
          // status fields already hydrate the tab
        });
    }
  }
}

// ---------------------------------------------------------------------------
// Confirmation Modal Helper
// ---------------------------------------------------------------------------

let confirmResolver: ((ok: boolean) => void) | null = null;

function askConfirm(
  title: string,
  message: string,
  okLabel = "Confirm",
  variant: "default" | "warning" = "default",
): Promise<boolean> {
  $("confirm-title").textContent = title;
  $("confirm-message").textContent = message;
  $("btn-confirm-ok").textContent = okLabel;
  $("confirm-warning-icon").classList.toggle("hidden", variant !== "warning");
  $("confirm-modal").classList.remove("hidden");
  return new Promise((resolve) => {
    confirmResolver = resolve;
  });
}

function resolveConfirm(answer: boolean): void {
  $("confirm-modal").classList.add("hidden");
  if (confirmResolver) {
    const r = confirmResolver;
    confirmResolver = null;
    r(answer);
  }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

function renderServerSelector(): void {
  const select = $<HTMLSelectElement>("server-profile-select");
  select.innerHTML = "";

  if (state.appSettings.servers.length === 0) {
    const opt = document.createElement("option");
    opt.value = "";
    opt.textContent = "No servers";
    select.appendChild(opt);
    select.disabled = true;
    return;
  }

  select.disabled = false;
  for (const srv of state.appSettings.servers) {
    const opt = document.createElement("option");
    opt.value = srv.id;
    opt.textContent = srv.server_name;
    select.appendChild(opt);
  }

  const active = getActiveProfile();
  if (active) {
    select.value = active.id;
  }
}

function renderConnectionBadge(
  status: "connecting" | "primary" | "secondary" | "disconnected",
  latencyMs?: number | null,
): void {
  const badge = $("conn-badge");
  badge.className = "conn-badge";
  if (status === "primary") {
    badge.classList.add("conn-primary");
    badge.textContent =
      latencyMs != null ? `Connected (Primary · ${latencyMs}ms)` : "Connected (Primary)";
  } else if (status === "secondary") {
    badge.classList.add("conn-secondary");
    badge.textContent =
      latencyMs != null ? `Connected (Secondary · ${latencyMs}ms)` : "Connected (Secondary)";
  } else if (status === "connecting") {
    badge.classList.add("conn-connecting");
    badge.textContent = "Connecting...";
  } else {
    badge.classList.add("conn-disconnected");
    badge.textContent = "Disconnected";
  }
}

function renderAutoRestartBadge(): void {
  const badge = $("auto-restart-badge");
  const connected = Boolean(state.client && state.connection?.connected && state.connection.auth_ok);

  if (
    !connected ||
    state.status !== "ONLINE" ||
    !state.autoRestartEnabled ||
    state.nextAutoRestartAt == null
  ) {
    badge.classList.add("hidden");
    return;
  }

  const nowSecs = Math.floor(Date.now() / 1000);
  const remaining = Math.max(0, state.nextAutoRestartAt - nowSecs);
  const targetDate = new Date(state.nextAutoRestartAt * 1000);
  const clock = targetDate.toLocaleTimeString([], {
    hour12: false,
    hour: "2-digit",
    minute: "2-digit",
  });

  $("auto-restart-badge-text").textContent =
    remaining > 0
      ? `Auto-Restart: in ${formatCountdownShort(remaining)} (${clock})`
      : `Auto-Restart: now (${clock})`;
  badge.title = `Automatic restart every ${state.autoRestartIntervalMinutes} min · Next: ${targetDate.toLocaleString()}`;
  badge.classList.remove("hidden");

  const nextDetail = document.getElementById("auto-restart-next-detail");
  if (nextDetail) {
    nextDetail.textContent =
      remaining > 0
        ? `Next scheduled restart in ${formatCountdownShort(remaining)} (${targetDate.toLocaleString()})`
        : `Scheduled restart running now (${clock})`;
  }
}

function updateAutoRestartScheduleSummary(): void {
  const statusEl = document.getElementById("auto-restart-panel-status");
  const detailEl = document.getElementById("auto-restart-next-detail");
  if (!statusEl || !detailEl) return;

  const connected = Boolean(state.client && state.connection?.connected && state.connection.auth_ok);
  if (!connected) {
    statusEl.className = "badge";
    statusEl.textContent = "Disconnected";
    detailEl.textContent = "Connect to a server to manage Auto-Restart.";
    return;
  }

  if (!state.autoRestartEnabled) {
    statusEl.className = "badge";
    statusEl.textContent = "Disabled";
    detailEl.textContent = "Auto-restart is currently disabled.";
    return;
  }

  statusEl.className = "badge badge-accent";
  statusEl.textContent = `Active (${minutesToClockHours(state.autoRestartIntervalMinutes)}h)`;

  if (state.status !== "ONLINE" || state.nextAutoRestartAt == null) {
    detailEl.textContent = `Enabled (every ${minutesToClockHours(state.autoRestartIntervalMinutes)}h) · Timer starts once server is ONLINE.`;
  } else {
    renderAutoRestartBadge();
  }
}

function renderStatusAndControls(): void {
  const badge = $("server-status-badge");
  const st = state.status;
  badge.className = `status-badge status-${st.toLowerCase()}`;
  badge.textContent = st === "MAINTENANCE_FTP" ? "MAINTENANCE FTP" : st;

  const connected = Boolean(state.client && state.connection?.connected && state.connection.auth_ok);
  const profile = getActiveProfile();
  const serverLabel = profile?.server_name.trim() || "Minecraft Server";

  const btnStart = $<HTMLButtonElement>("btn-start");
  const btnStop = $<HTMLButtonElement>("btn-stop");
  const btnRestart = $<HTMLButtonElement>("btn-restart");
  const btnStopBackup = $<HTMLButtonElement>("btn-stop-backup");
  const btnRestartBackup = $<HTMLButtonElement>("btn-restart-backup");
  const btnRestoreBackup = $<HTMLButtonElement>("btn-restore-backup");
  const btnMaintEnable = $<HTMLButtonElement>("btn-maintenance-enable");
  const btnMaintDisable = $<HTMLButtonElement>("btn-maintenance-disable");
  const ftpHint = $("ftp-unavailable-hint");

  btnStart.disabled = !connected || state.busyAction || st !== "OFFLINE";
  btnStop.disabled =
    !connected || state.busyAction || (st !== "ONLINE" && st !== "STARTING");
  btnRestart.disabled =
    !connected || state.busyAction || (st !== "ONLINE" && st !== "STARTING");
  btnStopBackup.disabled =
    !connected || state.busyAction || st === "STOPPING" || st === "MAINTENANCE_FTP";
  btnRestartBackup.disabled =
    !connected || state.busyAction || (st !== "ONLINE" && st !== "STARTING");

  const restoreBlockedByState = st !== "OFFLINE";
  const restoreBlockedByLock = state.restoreLocked;
  btnRestoreBackup.disabled =
    !connected || state.busyAction || restoreBlockedByState || restoreBlockedByLock;
  if (!connected) {
    btnRestoreBackup.title = "Connect to a server to restore backups";
  } else if (restoreBlockedByState) {
    btnRestoreBackup.title =
      "Available only when the server is completely stopped (OFFLINE)";
  } else if (restoreBlockedByLock) {
    btnRestoreBackup.title =
      "Locked after restore: start and run the server again before restoring another backup";
  } else {
    btnRestoreBackup.title = "List and restore available backups";
  }

  const ftpBlocked = connected && !state.ftpAvailable;
  btnMaintEnable.disabled =
    !connected || state.busyAction || st === "MAINTENANCE_FTP" || ftpBlocked;
  btnMaintEnable.title = ftpBlocked
    ? "Maintenance Mode disabled: vsftpd and sudoers are not configured on the server."
    : "Stops this Minecraft instance cleanly and starts vsftpd for FileZilla";
  ftpHint.classList.toggle("hidden", !ftpBlocked);

  btnMaintDisable.disabled = !connected || state.busyAction || st !== "MAINTENANCE_FTP";

  // Clean Server Banner (no Fabric JAR present)
  const cleanBanner = $("clean-server-banner");
  if (connected && !state.serverJarPresent) {
    cleanBanner.classList.remove("hidden");
    $("clean-server-dir").textContent = state.dataDir || "~/deneb/server";
  } else {
    cleanBanner.classList.add("hidden");
  }

  // FTP Maintenance Banner
  const ftpBanner = $("ftp-banner");
  if (st === "MAINTENANCE_FTP") {
    ftpBanner.classList.remove("hidden");
    $("ftp-host-val").textContent = state.connection?.host || "--";
    $("ftp-port-val").textContent = String(state.ftp.port || 21);
    $("ftp-user-val").textContent = profile?.ftp_user.trim() || state.ftp.user || "--";
    const dirEl = $("ftp-dir-val");
    dirEl.textContent = state.ftp.relative_dir || state.ftp.root_dir || state.dataDir || "--";
    dirEl.title = state.ftp.root_dir || state.dataDir || "";
  } else {
    ftpBanner.classList.add("hidden");
  }

  // Installed Fabric Info
  const info = state.installedFabric;
  if (info) {
    const mc = info.mc_version ? `MC ${info.mc_version}` : "No JAR";
    $("fabric-meta-pill").textContent = `${serverLabel} · ${mc} · ${info.selected_java_label} · ${state.memory}`;
    $("fabric-cur-jar").textContent = info.jar_name ?? "Not detected";
    $("fabric-cur-mc").textContent = info.mc_version ?? "--";
    $("fabric-cur-loader").textContent = info.loader_version ?? "--";
    $("fabric-cur-launcher").textContent = info.launcher_version ?? "--";
    $("fabric-cur-java").textContent = `${info.selected_java_label} (${info.selected_java_bin})`;
  } else {
    $("fabric-meta-pill").textContent = `${serverLabel} · Fabric`;
  }

  // Fabric updater guard
  const warning = $("fabric-running-warning");
  const btnUpdate = $<HTMLButtonElement>("btn-fabric-update");
  if (st !== "OFFLINE") {
    warning.classList.remove("hidden");
    btnUpdate.disabled = true;
  } else {
    warning.classList.add("hidden");
    btnUpdate.disabled = !connected || state.busyAction;
  }

  renderAutoRestartBadge();
  updateAutoRestartScheduleSummary();
  renderAutoRestartTab();
  renderBackupsPanel();
}

function renderMetrics(m: MetricsSnapshot): void {
  const cpuPct = Math.max(0, Math.min(100, m.host_cpu_percent || 0));
  $("metric-cpu").textContent = `${cpuPct.toFixed(1)}%`;
  $("metric-cpu-bar").style.width = `${cpuPct.toFixed(0)}%`;

  const usedRam = m.host_ram_used_bytes || 0;
  const totalRam = m.host_ram_total_bytes || 1;
  const ramPct = Math.min(100, (usedRam / totalRam) * 100);
  $("metric-host-ram").textContent = `${formatBytesGiB(usedRam)} / ${formatBytesGiB(totalRam)}`;
  $("metric-host-ram-bar").style.width = `${ramPct.toFixed(0)}%`;

  $("metric-java-ram").textContent =
    m.java_rss_bytes > 0 ? formatBytesGiB(m.java_rss_bytes) : "0.00 GB";
  $("metric-uptime").textContent = `Uptime: ${formatUptime(m.mc_uptime_secs)}`;
}

function resetMetricsDisplay(): void {
  $("metric-cpu").textContent = "--%";
  $("metric-cpu-bar").style.width = "0%";
  $("metric-host-ram").textContent = "-- / --";
  $("metric-host-ram-bar").style.width = "0%";
  $("metric-java-ram").textContent = "0.00 GB";
  $("metric-uptime").textContent = "Uptime: --";
}

function createConsoleLineEl(line: ConsoleLine): HTMLDivElement {
  const row = document.createElement("div");
  row.className = `console-line level-${line.level} stream-${line.stream}`;

  const ts = document.createElement("span");
  ts.className = "console-line-ts";
  const d = new Date(line.timestamp);
  ts.textContent = Number.isNaN(d.getTime())
    ? ""
    : d.toLocaleTimeString([], { hour12: false, hour: "2-digit", minute: "2-digit", second: "2-digit" });

  const text = document.createElement("span");
  text.className = "console-line-text";
  text.textContent = line.text;

  row.append(ts, text);
  return row;
}

function renderConsoleFull(): void {
  const container = $("console-output");
  const filter = $<HTMLInputElement>("console-filter").value.trim().toLowerCase();
  const frag = document.createDocumentFragment();

  let shown = 0;
  for (const line of state.consoleLines) {
    if (filter && !line.text.toLowerCase().includes(filter)) continue;
    frag.appendChild(createConsoleLineEl(line));
    shown++;
  }

  container.innerHTML = "";
  container.appendChild(frag);
  $("console-line-count").textContent = `${shown} ${shown === 1 ? "line" : "lines"}`;

  if ($<HTMLInputElement>("console-autoscroll").checked) {
    container.scrollTop = container.scrollHeight;
  }
}

function appendConsoleLine(line: ConsoleLine): void {
  state.consoleLines.push(line);
  if (state.consoleLines.length > MAX_RENDERED_LINES) {
    state.consoleLines.shift();
  }

  const filter = $<HTMLInputElement>("console-filter").value.trim().toLowerCase();
  if (filter && !line.text.toLowerCase().includes(filter)) {
    return;
  }

  const container = $("console-output");
  container.appendChild(createConsoleLineEl(line));
  while (container.childElementCount > MAX_RENDERED_LINES) {
    container.firstElementChild?.remove();
  }

  $("console-line-count").textContent = `${container.childElementCount} ${container.childElementCount === 1 ? "line" : "lines"}`;

  if ($<HTMLInputElement>("console-autoscroll").checked) {
    container.scrollTop = container.scrollHeight;
  }
}

function renderPlayers(): void {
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
        });
      };

      row.append(nameEl, btnDeop);
      opsEl.appendChild(row);
    }
  }
}

function renderMods(): void {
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
    btnToggle.className = mod.enabled
      ? "btn btn-secondary btn-sm"
      : "btn btn-primary btn-sm";
    btnToggle.textContent = mod.enabled ? "Disable" : "Enable";
    btnToggle.onclick = async () => {
      await runApiAction(async (c) => {
        await c.toggleMod(mod.filename);
        state.mods = await c.listMods();
        renderMods();
        showToast(
          `${mod.display_name} ${mod.enabled ? "disabled" : "enabled"}`,
          "success",
        );
      });
    };

    tdActions.appendChild(btnToggle);
    tr.append(tdName, tdActions);
    tbody.appendChild(tr);
  }
}

function renderProperties(): void {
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

function renderFabricSelectors(): void {
  if (!state.fabricVersions) return;
  state.installedFabric = state.fabricVersions.installed;
  state.serverJarPresent = Boolean(state.fabricVersions.installed.jar_name);
  renderStatusAndControls();

  const onlyStable = $<HTMLInputElement>("fabric-only-stable").checked;
  const mcSel = $<HTMLSelectElement>("fabric-mc-select");
  const loaderSel = $<HTMLSelectElement>("fabric-loader-select");
  const instSel = $<HTMLSelectElement>("fabric-installer-select");

  const prevMc = mcSel.value || state.fabricVersions.installed.mc_version || "";
  const prevLoader = loaderSel.value || state.fabricVersions.installed.loader_version || "";
  const prevInst = instSel.value || state.fabricVersions.installed.launcher_version || "";

  const games = state.fabricVersions.game.filter((g) => !onlyStable || g.stable);
  mcSel.innerHTML = "";
  for (const g of games) {
    const opt = document.createElement("option");
    opt.value = g.version;
    opt.textContent = g.stable ? g.version : `${g.version} (snapshot)`;
    mcSel.appendChild(opt);
  }
  if (prevMc && games.some((g) => g.version === prevMc)) {
    mcSel.value = prevMc;
  }

  loaderSel.innerHTML = "";
  for (const l of state.fabricVersions.loader) {
    const opt = document.createElement("option");
    opt.value = l.version;
    opt.textContent = l.stable ? l.version : `${l.version} (beta)`;
    loaderSel.appendChild(opt);
  }
  if (prevLoader && state.fabricVersions.loader.some((l) => l.version === prevLoader)) {
    loaderSel.value = prevLoader;
  }

  instSel.innerHTML = "";
  for (const i of state.fabricVersions.installer) {
    const opt = document.createElement("option");
    opt.value = i.version;
    opt.textContent = i.stable ? i.version : `${i.version} (beta)`;
    instSel.appendChild(opt);
  }
  if (prevInst && state.fabricVersions.installer.some((i) => i.version === prevInst)) {
    instSel.value = prevInst;
  }

  updateFabricJavaPreview();
}

function updateFabricJavaPreview(): void {
  const mc = $<HTMLSelectElement>("fabric-mc-select").value;
  const preview = $("fabric-java-preview");
  preview.innerHTML = `Automatically selected Java runtime: <strong></strong>`;
  preview.querySelector("strong")!.textContent = mc ? predictJavaForMc(mc) : "--";
}

// ---------------------------------------------------------------------------
// Connection & WebSocket Management
// ---------------------------------------------------------------------------

function cleanupWs(): void {
  if (state.reconnectTimer !== null) {
    window.clearTimeout(state.reconnectTimer);
    state.reconnectTimer = null;
  }
  if (state.ws) {
    state.ws.onclose = null;
    state.ws.onerror = null;
    state.ws.onmessage = null;
    state.ws.close();
    state.ws = null;
  }
}

function resetServerRuntimeView(): void {
  state.status = "OFFLINE";
  state.installedFabric = null;
  state.ftp = { active: false, port: 21, user: "", root_dir: "", relative_dir: "" };
  state.memory = "auto";
  state.totalRamMb = 0;
  state.serverJarPresent = true;
  state.eulaAccepted = true;
  state.ftpAvailable = true;
  state.dataDir = "";
  state.autoRestartEnabled = false;
  state.autoRestartIntervalMinutes = 360;
  state.autoRestartBackup = false;
  state.autoRestartDraftEnabled = false;
  state.autoRestartDraftHours = 6;
  state.autoRestartDraftBackup = false;
  state.autoRestartDirty = false;
  state.maxBackups = 2;
  state.maxBackupsDirty = false;
  state.nextAutoRestartAt = null;
  state.restoreLocked = false;
  state.backups = [];
  state.consoleLines = [];
  state.players = { online: [], whitelist: [], ops: [] };
  state.mods = [];
  state.properties = [];
  state.propertiesDirty = false;
  state.fabricVersions = null;
  state.daemonConfig = null;
  resetMetricsDisplay();
  renderConsoleFull();
  renderPlayers();
  renderMods();
  renderProperties();
}

async function connectToDaemon(): Promise<void> {
  cleanupWs();

  const profile = getActiveProfile();
  if (!profile || !profile.primary_url.trim()) {
    state.connection = null;
    state.client = null;
    renderConnectionBadge("disconnected");
    renderStatusAndControls();
    openSettingsModal("add");
    return;
  }

  renderConnectionBadge("connecting");

  const probe = await detectBestEndpoint(profile);
  state.connection = probe;

  if (!probe.connected) {
    state.client = null;
    renderConnectionBadge("disconnected");
    renderStatusAndControls();
    showToast(probe.error ?? "Could not connect to the server", "error");
    return;
  }

  if (probe.total_ram_mb != null) state.totalRamMb = probe.total_ram_mb;
  if (probe.server_jar_present != null) state.serverJarPresent = probe.server_jar_present;
  if (probe.eula_accepted != null) state.eulaAccepted = probe.eula_accepted;
  if (probe.ftp_available != null) state.ftpAvailable = probe.ftp_available;

  const badgeMode = probe.mode === "PRIMARY" ? "primary" : "secondary";

  if (!probe.auth_ok) {
    state.client = null;
    renderConnectionBadge(badgeMode, probe.latency_ms);
    renderStatusAndControls();
    showToast(
      "The server responded, but the authentication token is invalid or empty.",
      "warn",
    );
    openSettingsModal("edit", "connection");
    return;
  }

  state.client = new DaemonClient(probe.base_url, profile.auth_token);
  renderConnectionBadge(badgeMode, probe.latency_ms);
  renderStatusAndControls();

  openWebSocket();
  void refreshAllAuxiliaryTabs();
}

function openWebSocket(): void {
  if (!state.client) return;
  cleanupWs();

  const ws = new WebSocket(state.client.getWsUrl());
  state.ws = ws;

  ws.onmessage = (ev) => {
    try {
      const msg = JSON.parse(String(ev.data)) as WsEvent;
      handleWsEvent(msg);
    } catch {
      // ignore malformed event
    }
  };

  ws.onclose = () => {
    if (state.ws !== ws) return;
    state.ws = null;
    renderConnectionBadge("disconnected");
    renderBackupsPanel();
    state.reconnectTimer = window.setTimeout(() => {
      void connectToDaemon();
    }, 3000);
  };

  ws.onerror = () => {
    ws.close();
  };
}

function handleWsEvent(ev: WsEvent): void {
  switch (ev.type) {
    case "init":
      state.status = ev.status;
      state.installedFabric = ev.installed_fabric;
      state.ftp = ev.ftp;
      state.memory = ev.memory;
      state.totalRamMb = ev.total_ram_mb;
      state.serverJarPresent = ev.server_jar_present;
      state.eulaAccepted = ev.eula_accepted;
      state.ftpAvailable = ev.ftp_available;
      state.dataDir = ev.data_dir;
      state.autoRestartEnabled = ev.auto_restart_enabled;
      state.autoRestartIntervalMinutes = ev.auto_restart_interval_minutes;
      state.autoRestartBackup = ev.auto_restart_backup;
      if (!state.autoRestartDirty) {
        state.autoRestartDraftEnabled = ev.auto_restart_enabled;
        state.autoRestartDraftHours = minutesToClockHours(ev.auto_restart_interval_minutes);
        state.autoRestartDraftBackup = ev.auto_restart_backup;
      }
      state.maxBackups = ev.max_backups;
      state.nextAutoRestartAt = ev.next_auto_restart_at;
      state.restoreLocked = ev.restore_locked;
      state.players.online = ev.online_players;
      state.consoleLines = ev.console_history.slice(-MAX_RENDERED_LINES);
      renderMetrics(ev.metrics);
      renderStatusAndControls();
      renderConsoleFull();
      renderPlayers();
      break;
    case "console_line":
      appendConsoleLine(ev.line);
      break;
    case "status_changed":
      state.status = ev.status;
      state.installedFabric = ev.installed_fabric;
      state.ftp = ev.ftp;
      state.memory = ev.memory;
      state.serverJarPresent = ev.server_jar_present;
      state.eulaAccepted = ev.eula_accepted;
      state.ftpAvailable = ev.ftp_available;
      state.dataDir = ev.data_dir;
      state.autoRestartEnabled = ev.auto_restart_enabled;
      state.autoRestartIntervalMinutes = ev.auto_restart_interval_minutes;
      state.autoRestartBackup = ev.auto_restart_backup;
      if (!state.autoRestartDirty) {
        state.autoRestartDraftEnabled = ev.auto_restart_enabled;
        state.autoRestartDraftHours = minutesToClockHours(ev.auto_restart_interval_minutes);
        state.autoRestartDraftBackup = ev.auto_restart_backup;
      }
      state.maxBackups = ev.max_backups;
      state.nextAutoRestartAt = ev.next_auto_restart_at;
      state.restoreLocked = ev.restore_locked;
      renderStatusAndControls();
      break;
    case "metrics":
      renderMetrics(ev.metrics);
      break;
    case "players_updated":
      state.players.online = ev.online_players;
      renderPlayers();
      break;
    case "pong":
      break;
  }
}

async function refreshAllAuxiliaryTabs(): Promise<void> {
  if (!state.client) return;
  try {
    const [status, players, mods, props, backupsRes] = await Promise.all([
      state.client.getStatus(),
      state.client.getPlayers(),
      state.client.listMods(),
      state.client.getProperties(),
      state.client.listBackups(),
    ]);
    state.status = status.status;
    state.installedFabric = status.installed_fabric;
    state.ftp = status.ftp;
    state.memory = status.memory;
    state.totalRamMb = status.total_ram_mb;
    state.serverJarPresent = status.server_jar_present;
    state.eulaAccepted = status.eula_accepted;
    state.ftpAvailable = status.ftp_available;
    state.dataDir = status.data_dir;
    state.autoRestartEnabled = status.auto_restart_enabled;
    state.autoRestartIntervalMinutes = status.auto_restart_interval_minutes;
    state.autoRestartBackup = status.auto_restart_backup;
    if (!state.autoRestartDirty) {
      state.autoRestartDraftEnabled = status.auto_restart_enabled;
      state.autoRestartDraftHours = minutesToClockHours(status.auto_restart_interval_minutes);
      state.autoRestartDraftBackup = status.auto_restart_backup;
    }
    state.maxBackups = backupsRes.max_backups;
    state.nextAutoRestartAt = status.next_auto_restart_at;
    state.restoreLocked = backupsRes.restore_locked;
    state.backups = backupsRes.backups;
    state.players = players;
    state.mods = mods;
    state.properties = props;
    state.propertiesDirty = false;
    renderStatusAndControls();
    renderPlayers();
    renderMods();
    renderProperties();
  } catch (e) {
    showToast(`Failed to sync data: ${(e as Error).message}`, "error");
  }
}

async function loadFabricVersions(): Promise<void> {
  if (!state.client) return;
  try {
    state.fabricVersions = await state.client.getFabricVersions();
    renderFabricSelectors();
  } catch (e) {
    showToast(`Failed to load Fabric versions: ${(e as Error).message}`, "error");
  }
}

async function runApiAction(fn: (client: DaemonClient) => Promise<void>): Promise<void> {
  if (!state.client) {
    showToast("Not connected to deneb-daemon", "error");
    return;
  }
  state.busyAction = true;
  renderStatusAndControls();
  try {
    await fn(state.client);
  } catch (e) {
    showToast((e as Error).message, "error");
  } finally {
    state.busyAction = false;
    renderStatusAndControls();
  }
}

// ---------------------------------------------------------------------------
// Settings Modal (Connection Profile & Daemon Config)
// ---------------------------------------------------------------------------

function setSettingsTab(tab: "connection" | "daemon"): void {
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
      representative.server_name;
    const key = Array.from(group.keys)[0] ?? representative.id;
    return {
      key,
      hostLabel,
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
    opt.textContent =
      h.instanceCount > 1
        ? `${h.hostLabel} (${h.instanceCount} instances · ${h.representative.server_name})`
        : `${h.hostLabel} — ${h.representative.server_name}`;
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

function openSettingsModal(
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
    $<HTMLInputElement>("cfg-primary-url").value = "";
    $<HTMLInputElement>("cfg-secondary-url").value = "";
    $<HTMLInputElement>("cfg-token").value = "";
    $<HTMLInputElement>("cfg-ftp-user").value = "";
  } else {
    $<HTMLInputElement>("cfg-server-name").value = active.server_name;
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
    setAddServerMode("instance");
  } else {
    setSettingsTab(isAdd ? "connection" : initialTab);
  }

  const modal = $("settings-modal");
  modal.classList.toggle("modal-backdrop-first-run", isFirstServer);
  modal.classList.remove("hidden");
}

function closeSettingsModal(): void {
  if (state.creatingInstance) return;
  const modal = $("settings-modal");
  modal.classList.add("hidden");
  modal.classList.remove("modal-backdrop-first-run");
}

function layoutAutoRestartClockNumbers(): void {
  const dial = document.getElementById("auto-restart-clock-dial");
  if (!dial) return;
  const radiusPct = 38.5;
  dial.querySelectorAll<HTMLButtonElement>(".clock-number").forEach((btn) => {
    const hour = Number(btn.dataset.hour);
    if (!Number.isInteger(hour) || hour < 1 || hour > 12) return;
    const rad = (((hour % 12) * 30 - 90) * Math.PI) / 180;
    btn.style.left = `${50 + radiusPct * Math.cos(rad)}%`;
    btn.style.top = `${50 + radiusPct * Math.sin(rad)}%`;
  });
}

function renderAutoRestartClock(): void {
  const clock = document.getElementById("auto-restart-clock");
  const hand = document.getElementById("auto-restart-clock-hand");
  const label = document.getElementById("auto-restart-hours-label");
  const badge = document.getElementById("auto-restart-hours-badge");
  if (!clock || !hand || !label || !badge) return;

  const hours = Math.min(12, Math.max(1, Math.round(state.autoRestartDraftHours || 6)));
  const deg = (hours % 12) * 30;
  hand.style.transform = `rotate(${deg}deg)`;
  clock.setAttribute("aria-valuenow", String(hours));

  clock.querySelectorAll<HTMLButtonElement>(".clock-number").forEach((btn) => {
    const active = Number(btn.dataset.hour) === hours;
    btn.classList.toggle("active", active);
    btn.setAttribute("aria-pressed", String(active));
  });

  label.textContent = hours === 1 ? "Every 1 hour" : `Every ${hours} hours`;
  badge.textContent = `${hours}h`;
}

function setAutoRestartDraftHours(hours: number): void {
  const clamped = Math.min(12, Math.max(1, Math.round(hours)));
  if (clamped !== state.autoRestartDraftHours) {
    state.autoRestartDraftHours = clamped;
    state.autoRestartDirty = true;
    renderAutoRestartTab();
  }
}

function renderAutoRestartTab(): void {
  const disconnectedBox = document.getElementById("auto-restart-disconnected");
  const enabledCb = document.getElementById("auto-restart-enabled") as HTMLInputElement | null;
  const backupCb = document.getElementById("auto-restart-backup") as HTMLInputElement | null;
  const saveBtn = document.getElementById("btn-save-auto-restart") as HTMLButtonElement | null;
  const clock = document.getElementById("auto-restart-clock");
  const dirtyHint = document.getElementById("auto-restart-dirty-hint");
  if (!disconnectedBox || !enabledCb || !backupCb || !saveBtn || !clock || !dirtyHint) return;

  const connected = Boolean(state.client && state.connection?.connected && state.connection.auth_ok);
  disconnectedBox.classList.toggle("hidden", connected);

  enabledCb.checked = state.autoRestartDraftEnabled;
  backupCb.checked = state.autoRestartDraftBackup;

  const controlsDisabled = !connected || state.busyAction;
  enabledCb.disabled = controlsDisabled;
  backupCb.disabled = controlsDisabled;
  saveBtn.disabled = controlsDisabled;
  clock.classList.toggle("disabled", controlsDisabled);

  dirtyHint.textContent = state.autoRestartDirty ? "Unsaved changes" : "";
  renderAutoRestartClock();
  updateAutoRestartScheduleSummary();
}

function renderBackupsPanel(): void {
  const usageBadge = document.getElementById("backups-panel-usage-badge");
  const lockHint = document.getElementById("backups-panel-lock-hint");
  const maxInp = document.getElementById("backup-max-backups") as HTMLInputElement | null;
  const saveBtn = document.getElementById("btn-save-max-backups") as HTMLButtonElement | null;
  const dirtyHint = document.getElementById("backup-retention-dirty-hint");
  if (!usageBadge || !lockHint || !maxInp || !saveBtn || !dirtyHint) return;

  const connected = Boolean(state.client && state.connection?.connected && state.connection.auth_ok);
  const count = state.backups.length;
  const max = state.maxBackups > 0 ? state.maxBackups : 2;
  usageBadge.textContent = `${count} of ${max} ${max === 1 ? "backup" : "backups"} used`;

  lockHint.classList.toggle("hidden", !(connected && state.restoreLocked));

  if (!state.maxBackupsDirty) {
    maxInp.value = String(max);
  }
  const controlsDisabled = !connected || state.busyAction;
  maxInp.disabled = controlsDisabled;
  saveBtn.disabled = controlsDisabled;
  dirtyHint.textContent = state.maxBackupsDirty ? "Unsaved changes" : "";

  const listEl = document.getElementById("backups-panel-list");
  if (!listEl) return;

  listEl.innerHTML = "";
  if (!connected) {
    listEl.innerHTML = `<div class="empty-state">Connect to server to view backups.</div>`;
    return;
  }

  if (state.backups.length === 0) {
    listEl.innerHTML = `<div class="empty-state">No backups found.</div>`;
    return;
  }

  const ordered = [...state.backups].sort(
    (a, b) => new Date(b.created_at).getTime() - new Date(a.created_at).getTime(),
  );

  ordered.forEach((item, idx) => {
    const isLatest = idx === 0 || item.is_latest;
    const row = document.createElement("div");
    row.className = `backup-readonly-row${isLatest ? " backup-row-latest" : ""}`;

    const titleLine = document.createElement("div");
    titleLine.className = "backup-title-line";

    const nameEl = document.createElement("span");
    nameEl.className = "backup-filename";
    nameEl.textContent = item.filename;
    titleLine.appendChild(nameEl);

    if (isLatest) {
      const latestBadge = document.createElement("span");
      latestBadge.className = "backup-latest-badge";
      latestBadge.textContent = "Latest";
      titleLine.appendChild(latestBadge);
    }

    const meta = document.createElement("div");
    meta.className = "backup-meta";
    meta.textContent = `Date: ${formatBackupTimestamp(item.created_at)} · Size: ${formatSize(item.size_bytes)}`;

    row.append(titleLine, meta);
    listEl.appendChild(row);
  });
}

function populateDaemonConfigForm(): Promise<void> {
  return populateDaemonConfigFormImpl();
}

async function populateDaemonConfigFormImpl(): Promise<void> {
  const disconnectedBox = $("daemon-config-disconnected");
  const saveBtn = $<HTMLButtonElement>("btn-save-daemon-cfg");
  const inputs = [
    "daemon-memory",
    "daemon-data-dir",
    "daemon-backups-dir",
    "daemon-java8",
    "daemon-java17",
    "daemon-java21",
    "daemon-ftp-user",
  ].map((id) => $<HTMLInputElement>(id));

  if (!state.client) {
    disconnectedBox.classList.remove("hidden");
    saveBtn.disabled = true;
    inputs.forEach((inp) => (inp.disabled = true));
    $("daemon-ram-hint").innerHTML = `Host physical RAM: <strong>--</strong>`;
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
    $<HTMLInputElement>("daemon-java17").value = cfg.java_17_bin;
    $<HTMLInputElement>("daemon-java21").value = cfg.java_21_bin;
    $<HTMLInputElement>("daemon-ftp-user").value = cfg.ftp_user;

    const hintEl = $("daemon-ram-hint");
    hintEl.innerHTML = `Host physical RAM: <strong></strong> · Current effective limit: <code></code>`;
    hintEl.querySelector("strong")!.textContent = formatMbGiB(cfg.total_ram_mb);
    hintEl.querySelector("code")!.textContent = `-Xmx${cfg.effective_memory}`;

    saveBtn.disabled = false;
    inputs.forEach((inp) => (inp.disabled = false));
  } catch (e) {
    showToast(`Failed to load daemon config.toml: ${(e as Error).message}`, "error");
  }
}

async function testConnectionFromModal(): Promise<void> {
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
    const ramText = probe.total_ram_mb != null ? ` · Host RAM: ${formatMbGiB(probe.total_ram_mb)}` : "";

    if (probe.auth_ok) {
      setProbeResult(
        "ok",
        `Connected (${modeLabel} · ${probe.base_url}) · Latency: ${latency}${ramText} · Auth: OK`,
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

// ---------------------------------------------------------------------------
// Backups Modal & Auto-Restart Backup 5s Warning Modal
// ---------------------------------------------------------------------------

let autoRestartBackupCountdownTimer: number | null = null;
let autoRestartBackupResolver: ((confirmed: boolean) => void) | null = null;

function closeAutoRestartBackupWarning(confirmed: boolean): void {
  if (autoRestartBackupCountdownTimer !== null) {
    window.clearInterval(autoRestartBackupCountdownTimer);
    autoRestartBackupCountdownTimer = null;
  }
  $("auto-restart-backup-modal").classList.add("hidden");
  if (autoRestartBackupResolver) {
    const resolve = autoRestartBackupResolver;
    autoRestartBackupResolver = null;
    resolve(confirmed);
  }
}

function getCurrentBackupLimitForWarning(): number {
  return state.maxBackups > 0 ? state.maxBackups : 2;
}

function askAutoRestartBackupConfirmation(): Promise<boolean> {
  if (autoRestartBackupCountdownTimer !== null) {
    window.clearInterval(autoRestartBackupCountdownTimer);
    autoRestartBackupCountdownTimer = null;
  }

  const limit = getCurrentBackupLimitForWarning();
  const warnBody = $("auto-backup-warn-body");
  warnBody.textContent = "";
  const lead = document.createTextNode("Deneb keeps at most ");
  const strong = document.createElement("strong");
  strong.textContent = limit === 1 ? "1 backup" : `${limit} backups`;
  const tail = document.createTextNode(
    limit === 1
      ? " at any time. Enabling this option causes frequent automatic restarts to periodically create new backups, automatically overwriting or deleting the only available backup."
      : ` at any time. Enabling this option causes frequent automatic restarts to periodically create new backups, automatically overwriting or deleting the ${limit} existing backups.`,
  );
  warnBody.append(lead, strong, tail);

  let remaining = 5;
  const confirmBtn = $<HTMLButtonElement>("btn-auto-backup-confirm");
  confirmBtn.disabled = true;
  confirmBtn.textContent = `Confirm (${remaining}s)`;
  $("auto-restart-backup-modal").classList.remove("hidden");

  autoRestartBackupCountdownTimer = window.setInterval(() => {
    remaining -= 1;
    if (remaining <= 0) {
      if (autoRestartBackupCountdownTimer !== null) {
        window.clearInterval(autoRestartBackupCountdownTimer);
        autoRestartBackupCountdownTimer = null;
      }
      confirmBtn.disabled = false;
      confirmBtn.textContent = "Confirm (0s)";
    } else {
      confirmBtn.textContent = `Confirm (${remaining}s)`;
    }
  }, 1000);

  return new Promise((resolve) => {
    autoRestartBackupResolver = resolve;
  });
}

function formatBackupTimestamp(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString([], {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
}

function renderBackupsList(): void {
  const container = $("backups-list");
  const lockNote = $("backups-modal-lock-note");
  lockNote.classList.toggle("hidden", !state.restoreLocked);

  const usageBadge = $("backups-usage-badge");
  const count = state.backups.length;
  const max = state.maxBackups > 0 ? state.maxBackups : 2;
  usageBadge.textContent = `${count} of ${max} ${max === 1 ? "backup" : "backups"} allowed`;
  renderBackupsPanel();

  container.innerHTML = "";
  if (state.backups.length === 0) {
    container.innerHTML = `<div class="empty-state">No backups available on this server.</div>`;
    return;
  }

  for (const item of state.backups) {
    const row = document.createElement("div");
    row.className = `backup-row${item.is_latest ? " backup-row-latest" : ""}`;

    const info = document.createElement("div");
    info.className = "backup-info";

    const titleLine = document.createElement("div");
    titleLine.className = "backup-title-line";

    const nameEl = document.createElement("span");
    nameEl.className = "backup-filename";
    nameEl.textContent = item.filename;
    titleLine.appendChild(nameEl);

    if (item.is_latest) {
      const latestBadge = document.createElement("span");
      latestBadge.className = "backup-latest-badge";
      latestBadge.textContent = "Latest";
      titleLine.appendChild(latestBadge);
    }

    const meta = document.createElement("div");
    meta.className = "backup-meta";
    meta.textContent = `Date: ${formatBackupTimestamp(item.created_at)} · Size: ${formatSize(item.size_bytes)}`;

    info.append(titleLine, meta);

    const actions = document.createElement("div");
    actions.className = "backup-actions";

    const btnRestore = document.createElement("button");
    btnRestore.type = "button";
    btnRestore.className = "btn btn-primary btn-sm";
    btnRestore.textContent = "Restore";
    btnRestore.disabled =
      state.busyAction || state.status !== "OFFLINE" || state.restoreLocked;
    btnRestore.onclick = async () => {
      const ok = await askConfirm(
        "Restore backup",
        `This will replace the backed-up items on the server (mods/, world/, usercache.json, ops.json, server.properties, whitelist.json) with:\n\n${item.filename}\n\nAfter restoring, the "Restore Backup" button will remain locked until the server is started again.`,
        "Restore now",
        "warning",
      );
      if (!ok) return;

      await runApiAction(async (c) => {
        showToast(`Restoring ${item.filename}...`, "info");
        await c.restoreBackup(item.filename);
        state.restoreLocked = true;
        closeBackupsModal();
        await refreshAllAuxiliaryTabs();
        showToast(
          `Restored backup ${item.filename}. Start the server before restoring again.`,
          "success",
        );
      });
    };

    const btnDelete = document.createElement("button");
    btnDelete.type = "button";
    btnDelete.className = "btn btn-danger btn-sm";
    btnDelete.append(createIcon("backup-delete", "ui-icon-sm"), "Delete");
    btnDelete.disabled = state.busyAction;
    btnDelete.onclick = async () => {
      const ok = await askConfirm(
        "Delete backup",
        `Are you sure you want to permanently delete "${item.filename}"?`,
        "Delete",
        "warning",
      );
      if (!ok) return;

      await runApiAction(async (c) => {
        await c.deleteBackup(item.filename);
        await loadBackupsModalData();
        showToast(`Deleted backup: ${item.filename}`, "info");
      });
    };

    actions.append(btnRestore, btnDelete);
    row.append(info, actions);
    container.appendChild(row);
  }
}

async function loadBackupsModalData(): Promise<void> {
  if (!state.client) return;
  try {
    const res = await state.client.listBackups();
    state.backups = res.backups;
    state.restoreLocked = res.restore_locked;
    state.maxBackups = res.max_backups;
    renderStatusAndControls();
    renderBackupsList();
  } catch (e) {
    showToast(`Failed to load backups: ${(e as Error).message}`, "error");
  }
}

async function openBackupsModal(): Promise<void> {
  if (!state.client) return;
  $("backups-modal").classList.remove("hidden");
  $("backups-list").innerHTML = `<div class="empty-state">Loading backups...</div>`;
  await loadBackupsModalData();
}

function closeBackupsModal(): void {
  $("backups-modal").classList.add("hidden");
}

// ---------------------------------------------------------------------------
// Event Wiring & Bootstrap
// ---------------------------------------------------------------------------

function wireEvents(): void {
  // Main Tabs
  document.querySelectorAll<HTMLButtonElement>(".tab-btn").forEach((btn) => {
    btn.addEventListener("click", () => switchMainTab(btn.dataset.tab!));
  });

  // Clean Server Onboarding Banner shortcut
  $("btn-goto-fabric").addEventListener("click", () => switchMainTab("fabric"));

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

  // Settings Modal Tabs & Add Server Mode Switcher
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

  // Multi-server selector & Add Server button
  $<HTMLSelectElement>("server-profile-select").addEventListener("change", async (e) => {
    const selectedId = (e.target as HTMLSelectElement).value;
    if (!selectedId || selectedId === state.appSettings.active_server_id) return;
    state.appSettings = await saveSettings({
      ...state.appSettings,
      active_server_id: selectedId,
    });
    resetServerRuntimeView();
    renderServerSelector();
    renderStatusAndControls();
    await connectToDaemon();
  });

  $("btn-add-server").addEventListener("click", () => openSettingsModal("add", "connection"));

  // Reconnect & Settings buttons
  $("btn-reconnect").addEventListener("click", () => void connectToDaemon());
  $("btn-open-settings").addEventListener("click", () =>
    openSettingsModal(getActiveProfile() ? "edit" : "add", "connection"),
  );
  $("btn-close-settings").addEventListener("click", closeSettingsModal);
  $("btn-cancel-settings").addEventListener("click", closeSettingsModal);
  $("btn-cancel-new-instance").addEventListener("click", closeSettingsModal);
  $("btn-cancel-daemon-cfg").addEventListener("click", closeSettingsModal);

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
      setNewInstanceStatus("error", "Select a valid Target Server PC.");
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
    setNewInstanceStatus("warn", "Connecting to target Server PC and provisioning new instance...");

    let createdSuccess = false;
    try {
      const active = getActiveProfile();
      let targetClient: DaemonClient | null = null;

      if (
        active &&
        targetProfile.id === active.id &&
        state.client &&
        state.connection?.connected &&
        state.connection.auth_ok
      ) {
        targetClient = state.client;
      } else {
        const probe = await detectBestEndpoint(targetProfile);
        if (!probe.connected) {
          throw new Error(probe.error ?? "Target Server PC is unreachable.");
        }
        if (!probe.auth_ok) {
          throw new Error(
            "Target Server PC responded, but its authentication token is invalid or missing.",
          );
        }
        targetClient = new DaemonClient(probe.base_url, targetProfile.auth_token);
      }

      setNewInstanceStatus(
        "warn",
        "Creating isolated directories, config, and systemd service on Server PC...",
      );
      const created = await targetClient.createInstance();

      const newProfile: ServerProfile = {
        id: generateProfileId(),
        server_name: serverName,
        primary_url: replaceEndpointPort(targetProfile.primary_url, created.port),
        secondary_url: targetProfile.secondary_url.trim()
          ? replaceEndpointPort(targetProfile.secondary_url, created.port)
          : "",
        auth_token: created.auth_token,
        ftp_user: targetProfile.ftp_user,
      };

      state.appSettings = await saveSettings({
        active_server_id: newProfile.id,
        servers: [...state.appSettings.servers, newProfile],
      });

      createdSuccess = true;
      state.creatingInstance = false;
      closeSettingsModal();
      resetServerRuntimeView();
      renderServerSelector();
      renderStatusAndControls();
      showToast(
        `Created instance #${created.instance_number} "${newProfile.server_name}" on port ${created.port}. Connecting...`,
        "success",
      );
      void connectToDaemon();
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

  // Test Connection
  $("btn-test-connection").addEventListener("click", () => void testConnectionFromModal());

  // Delete Profile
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
    resetServerRuntimeView();
    renderServerSelector();
    renderStatusAndControls();
    showToast(`Deleted profile "${active.server_name}"`, "info");
    await connectToDaemon();
  });

  // Save Connection Profile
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
    const profile: ServerProfile = {
      id: isAdd ? generateProfileId() : active.id,
      server_name: $<HTMLInputElement>("cfg-server-name").value.trim() || "Minecraft Server",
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

    closeSettingsModal();
    resetServerRuntimeView();
    renderServerSelector();
    renderStatusAndControls();
    showToast(
      isAdd
        ? `Added server "${profile.server_name}". Connecting...`
        : "Settings saved. Reconnecting...",
      "success",
    );
    void connectToDaemon();
  });

  // Auto-Restart Tab & Interactive Analog Clock
  layoutAutoRestartClockNumbers();
  const clock = $("auto-restart-clock");
  let draggingClock = false;

  const updateHourFromPointer = (clientX: number, clientY: number): void => {
    const rect = clock.getBoundingClientRect();
    const dx = clientX - (rect.left + rect.width / 2);
    const dy = clientY - (rect.top + rect.height / 2);
    let angleDeg = (Math.atan2(dx, -dy) * 180) / Math.PI;
    if (angleDeg < 0) angleDeg += 360;
    let hour = Math.round(angleDeg / 30);
    if (hour === 0 || hour > 12) hour = 12;
    setAutoRestartDraftHours(hour);
  };

  clock.addEventListener("pointerdown", (e: PointerEvent) => {
    if (e.button !== 0 || clock.classList.contains("disabled")) return;
    draggingClock = true;
    clock.classList.add("dragging");
    clock.setPointerCapture(e.pointerId);

    const numBtn = (e.target as HTMLElement).closest<HTMLButtonElement>(".clock-number");
    if (numBtn && numBtn.dataset.hour) {
      setAutoRestartDraftHours(Number(numBtn.dataset.hour));
    } else {
      updateHourFromPointer(e.clientX, e.clientY);
    }
  });

  clock.addEventListener("pointermove", (e: PointerEvent) => {
    if (!draggingClock) return;
    updateHourFromPointer(e.clientX, e.clientY);
  });

  const endClockDrag = (e: PointerEvent): void => {
    if (!draggingClock) return;
    draggingClock = false;
    clock.classList.remove("dragging");
    if (clock.hasPointerCapture(e.pointerId)) {
      clock.releasePointerCapture(e.pointerId);
    }
  };
  clock.addEventListener("pointerup", endClockDrag);
  clock.addEventListener("pointercancel", endClockDrag);

  clock.addEventListener("keydown", (e: KeyboardEvent) => {
    if (clock.classList.contains("disabled")) return;
    if (e.key === "ArrowRight" || e.key === "ArrowUp") {
      e.preventDefault();
      setAutoRestartDraftHours((state.autoRestartDraftHours % 12) + 1);
    } else if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
      e.preventDefault();
      setAutoRestartDraftHours(state.autoRestartDraftHours <= 1 ? 12 : state.autoRestartDraftHours - 1);
    }
  });

  $<HTMLInputElement>("auto-restart-enabled").addEventListener("change", (e) => {
    state.autoRestartDraftEnabled = (e.target as HTMLInputElement).checked;
    state.autoRestartDirty = true;
    renderAutoRestartTab();
  });

  const autoBackupCheckbox = $<HTMLInputElement>("auto-restart-backup");
  autoBackupCheckbox.addEventListener("change", async () => {
    if (!autoBackupCheckbox.checked) {
      state.autoRestartDraftBackup = false;
      state.autoRestartDirty = true;
      renderAutoRestartTab();
      return;
    }
    // Revert immediately until user finishes the mandatory 5s warning confirmation
    autoBackupCheckbox.checked = false;
    const confirmed = await askAutoRestartBackupConfirmation();
    if (confirmed) {
      autoBackupCheckbox.checked = true;
      state.autoRestartDraftBackup = true;
      state.autoRestartDirty = true;
      renderAutoRestartTab();
    }
  });

  $("btn-auto-backup-cancel").addEventListener("click", () =>
    closeAutoRestartBackupWarning(false),
  );
  $("btn-auto-backup-confirm").addEventListener("click", () =>
    closeAutoRestartBackupWarning(true),
  );

  $("btn-save-auto-restart").addEventListener("click", async () => {
    await runApiAction(async (c) => {
      const base = state.daemonConfig ?? (await c.getDaemonConfig());
      const intervalMinutes = state.autoRestartDraftHours * 60;
      const updated = await c.saveDaemonConfig({
        memory: base.memory,
        data_dir: base.data_dir,
        backups_dir: base.backups_dir,
        java_8_bin: base.java_8_bin,
        java_17_bin: base.java_17_bin,
        java_21_bin: base.java_21_bin,
        ftp_user: base.ftp_user,
        max_backups: base.max_backups,
        auto_restart_enabled: state.autoRestartDraftEnabled,
        auto_restart_interval_minutes: intervalMinutes,
        auto_restart_backup: state.autoRestartDraftBackup,
      });
      state.daemonConfig = updated;
      state.autoRestartEnabled = updated.auto_restart_enabled;
      state.autoRestartIntervalMinutes = updated.auto_restart_interval_minutes;
      state.autoRestartBackup = updated.auto_restart_backup;
      state.autoRestartDraftEnabled = updated.auto_restart_enabled;
      state.autoRestartDraftHours = minutesToClockHours(updated.auto_restart_interval_minutes);
      state.autoRestartDraftBackup = updated.auto_restart_backup;
      state.autoRestartDirty = false;
      const status = await c.getStatus();
      state.nextAutoRestartAt = status.next_auto_restart_at;
      renderStatusAndControls();
      showToast(
        updated.auto_restart_enabled
          ? `Auto-Restart saved (every ${minutesToClockHours(updated.auto_restart_interval_minutes)}h)`
          : "Auto-Restart saved (disabled)",
        "success",
      );
    });
  });

  // Backup Retention Limit Form (inside Backup & Auto-Restart tab)
  $<HTMLInputElement>("backup-max-backups").addEventListener("input", () => {
    state.maxBackupsDirty = true;
    renderBackupsPanel();
  });

  $("backup-retention-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    if (!state.client) {
      showToast("Not connected to deneb-daemon", "error");
      return;
    }

    const maxBackupsRaw = Number($<HTMLInputElement>("backup-max-backups").value);
    if (!Number.isInteger(maxBackupsRaw) || maxBackupsRaw < 1 || maxBackupsRaw > 50) {
      showToast("Max backups must be an integer between 1 and 50.", "error");
      return;
    }

    let surplus = 0;
    try {
      const currentBackups = await state.client.listBackups();
      state.backups = currentBackups.backups;
      state.maxBackups = currentBackups.max_backups;
      surplus = currentBackups.backups.length - maxBackupsRaw;
    } catch (err) {
      showToast(`Failed to check existing backups: ${(err as Error).message}`, "error");
      return;
    }

    if (surplus > 0) {
      const ok = await askConfirm(
        "Reduce backup retention limit",
        `There are currently ${state.backups.length} stored backups and you are lowering the limit to ${maxBackupsRaw}.\n\nSaving will immediately and permanently delete the ${surplus} oldest ${surplus === 1 ? "backup" : "backups"}. Do you want to continue?`,
        `Delete ${surplus} and save`,
        "warning",
      );
      if (!ok) return;
    }

    await runApiAction(async (c) => {
      const base = state.daemonConfig ?? (await c.getDaemonConfig());
      const updated = await c.saveDaemonConfig({
        memory: base.memory,
        data_dir: base.data_dir,
        backups_dir: base.backups_dir,
        java_8_bin: base.java_8_bin,
        java_17_bin: base.java_17_bin,
        java_21_bin: base.java_21_bin,
        ftp_user: base.ftp_user,
        max_backups: maxBackupsRaw,
      });
      state.daemonConfig = updated;
      state.maxBackups = updated.max_backups;
      state.maxBackupsDirty = false;
      const refreshed = await c.listBackups();
      state.backups = refreshed.backups;
      state.restoreLocked = refreshed.restore_locked;
      renderBackupsList();
      renderStatusAndControls();
      showToast(
        surplus > 0
          ? `Max backups saved (${updated.max_backups}) and deleted ${surplus} surplus ${surplus === 1 ? "backup" : "backups"}.`
          : `Max backups saved (${updated.max_backups})`,
        "success",
      );
    });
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
        java_17_bin: $<HTMLInputElement>("daemon-java17").value.trim(),
        java_21_bin: $<HTMLInputElement>("daemon-java21").value.trim(),
        ftp_user: $<HTMLInputElement>("daemon-ftp-user").value.trim(),
      });
      state.daemonConfig = updated;
      state.memory = updated.effective_memory;
      state.dataDir = updated.data_dir;
      state.maxBackups = updated.max_backups;
      await populateDaemonConfigForm();
      renderStatusAndControls();
      showToast(
        `Daemon settings saved (effective RAM: -Xmx${updated.effective_memory})`,
        "success",
      );
    });
  });

  // Confirm modal
  $("btn-confirm-cancel").addEventListener("click", () => resolveConfirm(false));
  $("btn-confirm-ok").addEventListener("click", () => resolveConfirm(true));

  // Server Controls (with guided clean-server / EULA check)
  $("btn-start").addEventListener("click", async () => {
    if (!state.serverJarPresent) {
      showToast("Install a version from the Fabric Versions tab first.", "warn");
      switchMainTab("fabric");
      return;
    }

    if (!state.eulaAccepted) {
      const ok = await askConfirm(
        "Accept Minecraft EULA",
        "Before starting the server for the first time, you must accept the Minecraft End User License Agreement (EULA) (https://aka.ms/MinecraftEULA).\n\nDeneb will write eula=true to eula.txt and start the server automatically.",
        "Accept EULA & Start",
      );
      if (!ok) return;

      await runApiAction(async (c) => {
        await c.acceptEula();
        state.eulaAccepted = true;
        await c.startServer();
        showToast("EULA accepted. Starting Minecraft Fabric server...", "success");
      });
      return;
    }

    await runApiAction(async (c) => {
      await c.startServer();
      showToast("Starting Minecraft Fabric server...", "success");
    });
  });

  $("btn-stop").addEventListener("click", async () => {
    const ok = await askConfirm(
      "Stop server",
      "Deneb will run save-all and stop to save the world cleanly before stopping Java (without creating a backup).",
      "Stop",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      await c.stopServer();
      showToast("Server stopped cleanly", "info");
    });
  });

  $("btn-restart").addEventListener("click", async () => {
    const ok = await askConfirm(
      "Restart server",
      "The world will be saved, Java will stop cleanly, and Minecraft will start again automatically (without creating a backup).",
      "Restart",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      await c.restartServer();
      showToast("Restarting Minecraft server...", "info");
    });
  });

  $("btn-stop-backup").addEventListener("click", async () => {
    const max = state.maxBackups > 0 ? state.maxBackups : 2;
    const retainText =
      max === 1 ? "at most 1 backup will be kept" : `at most the ${max} most recent backups will be kept`;
    const msg =
      state.status === "OFFLINE"
        ? `A .tar.gz backup will be created while the server is stopped (${retainText}).`
        : `Deneb will run save-all and stop, and once Java stops completely, it will create a .tar.gz backup (${retainText}).`;
    const ok = await askConfirm("Stop - Backup", msg, "Stop & Backup");
    if (!ok) return;
    await runApiAction(async (c) => {
      showToast("Stopping server and creating backup...", "info");
      const res = await c.stopServerWithBackup();
      const refreshed = await c.listBackups();
      state.backups = refreshed.backups;
      state.restoreLocked = refreshed.restore_locked;
      renderBackupsPanel();
      showToast(`Backup created: ${res.backup.filename}`, "success");
    });
  });

  $("btn-restart-backup").addEventListener("click", async () => {
    const max = state.maxBackups > 0 ? state.maxBackups : 2;
    const retainText =
      max === 1 ? "keeping at most 1 backup" : `keeping at most ${max} backups`;
    const ok = await askConfirm(
      "Restart - Backup",
      `The server will stop cleanly, create a .tar.gz backup (${retainText}), and automatically start Minecraft again when finished.`,
      "Restart with Backup",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      showToast("Stopping, backing up, and restarting server...", "info");
      const res = await c.restartServerWithBackup();
      const refreshed = await c.listBackups();
      state.backups = refreshed.backups;
      state.restoreLocked = refreshed.restore_locked;
      renderBackupsPanel();
      showToast(`Backup ${res.backup.filename} ready. Starting server...`, "success");
    });
  });

  $("btn-restore-backup").addEventListener("click", () => void openBackupsModal());
  $("btn-close-backups").addEventListener("click", closeBackupsModal);
  $("btn-cancel-backups").addEventListener("click", closeBackupsModal);
  $("btn-refresh-backups").addEventListener("click", () => void loadBackupsModalData());

  // Maintenance FTP Mode
  $("btn-maintenance-enable").addEventListener("click", async () => {
    const profile = getActiveProfile();
    const activeHost = state.connection?.host || "the active host";
    const ftpPort = state.ftp.port || 21;
    const ftpUser = profile?.ftp_user.trim() || state.ftp.user || "the configured user";
    const folder = state.ftp.relative_dir || state.ftp.root_dir || "deneb/server";
    const ok = await askConfirm(
      "Enable Maintenance Mode (FTP)",
      `This mode will run:\n1. save-all and stop only on this Minecraft instance (without affecting other instances).\n2. sudo systemctl start vsftpd on the server.\n\nYou can connect via FileZilla to:\n• Host: ${activeHost}\n• Port: ${ftpPort}\n• Username: ${ftpUser}\n• Folder: ${folder}`,
      "Enable FTP Mode",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      await c.enableMaintenance();
      showToast("FTP Maintenance Mode active (vsftpd started)", "warn");
    });
  });

  $("btn-maintenance-disable").addEventListener("click", () =>
    void runApiAction(async (c) => {
      await c.disableMaintenance();
      showToast("vsftpd stopped. Restoring Minecraft instance...", "success");
    }),
  );

  // Copy FTP buttons
  document.querySelectorAll<HTMLButtonElement>(".btn-copy").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const targetId = btn.dataset.copyTarget!;
      const value = $(targetId).textContent ?? "";
      try {
        await navigator.clipboard.writeText(value);
        showToast(`Copied: ${value}`, "success");
      } catch {
        showToast("Could not access clipboard", "warn");
      }
    });
  });

  // Console input & history
  const consoleInput = $<HTMLInputElement>("console-input");
  $("console-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const cmd = consoleInput.value.trim();
    if (!cmd) return;
    state.commandHistory.push(cmd);
    if (state.commandHistory.length > 100) state.commandHistory.shift();
    state.historyIndex = state.commandHistory.length;
    consoleInput.value = "";

    await runApiAction(async (c) => {
      await c.sendCommand(cmd);
    });
  });

  consoleInput.addEventListener("keydown", (e) => {
    if (e.key === "ArrowUp") {
      e.preventDefault();
      if (state.commandHistory.length === 0) return;
      state.historyIndex = Math.max(0, state.historyIndex - 1);
      consoleInput.value = state.commandHistory[state.historyIndex] ?? "";
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      if (state.commandHistory.length === 0) return;
      state.historyIndex = Math.min(state.commandHistory.length, state.historyIndex + 1);
      consoleInput.value = state.commandHistory[state.historyIndex] ?? "";
    }
  });

  $("console-filter").addEventListener("input", renderConsoleFull);
  $("btn-console-clear").addEventListener("click", () => {
    state.consoleLines = [];
    renderConsoleFull();
  });

  // Players filter & actions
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
    });
  });

  // Mods & Properties
  $("mods-filter").addEventListener("input", renderMods);
  $("props-filter").addEventListener("input", renderProperties);

  $("btn-save-properties").addEventListener("click", () =>
    void runApiAction(async (c) => {
      await c.saveProperties(state.properties);
      state.propertiesDirty = false;
      renderProperties();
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

  // Fabric updater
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
      renderStatusAndControls();
      showToast(`Fabric installed: ${res.jar_name}`, "success");
    });
  });
}

async function bootstrap(): Promise<void> {
  void hydrateIcons();
  wireEvents();
  state.appSettings = await loadSettings();
  renderServerSelector();
  renderStatusAndControls();
  window.setInterval(renderAutoRestartBadge, 1000);
  await connectToDaemon();
}

void bootstrap();
