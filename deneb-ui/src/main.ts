import "./styles.css";
import {
  DaemonClient,
  detectBestEndpoint,
  generateProfileId,
  loadSettings,
  normalizeEndpointUrl,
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
  maxBackups: number;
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
  maxBackups: 2,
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

const AUTO_RESTART_PRESETS = new Set([120, 240, 360, 720, 1440]);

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
  }
}

// ---------------------------------------------------------------------------
// Confirmation Modal Helper
// ---------------------------------------------------------------------------

let confirmResolver: ((ok: boolean) => void) | null = null;

function askConfirm(title: string, message: string, okLabel = "Confirmar"): Promise<boolean> {
  $("confirm-title").textContent = title;
  $("confirm-message").textContent = message;
  $("btn-confirm-ok").textContent = okLabel;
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
    opt.textContent = "Sin servidores";
    select.appendChild(opt);
    select.disabled = true;
    return;
  }

  select.disabled = false;
  for (const srv of state.appSettings.servers) {
    const opt = document.createElement("option");
    opt.value = srv.id;
    let portLabel = "";
    try {
      const parsed = new URL(srv.primary_url);
      if (parsed.port) portLabel = ` (:${parsed.port})`;
    } catch {
      // ignore
    }
    opt.textContent = `${srv.server_name}${portLabel}`;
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
      latencyMs != null ? `Conectado (Principal · ${latencyMs}ms)` : "Conectado (Principal)";
  } else if (status === "secondary") {
    badge.classList.add("conn-secondary");
    badge.textContent =
      latencyMs != null ? `Conectado (Secundario · ${latencyMs}ms)` : "Conectado (Secundario)";
  } else if (status === "connecting") {
    badge.classList.add("conn-connecting");
    badge.textContent = "Conectando...";
  } else {
    badge.classList.add("conn-disconnected");
    badge.textContent = "Desconectado";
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
      ? `Reinicio auto: en ${formatCountdownShort(remaining)} (${clock})`
      : `Reinicio auto: ahora (${clock})`;
  badge.title = `Reinicio automático cada ${state.autoRestartIntervalMinutes} min · Próximo: ${targetDate.toLocaleString()}`;
  badge.classList.remove("hidden");
}

function renderStatusAndControls(): void {
  const badge = $("server-status-badge");
  const st = state.status;
  badge.className = `status-badge status-${st.toLowerCase()}`;
  badge.textContent = st === "MAINTENANCE_FTP" ? "MANTENIMIENTO FTP" : st;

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
    btnRestoreBackup.title = "Conéctate a un servidor para restaurar backups";
  } else if (restoreBlockedByState) {
    btnRestoreBackup.title =
      "Disponible únicamente cuando el servidor está completamente apagado (OFFLINE)";
  } else if (restoreBlockedByLock) {
    btnRestoreBackup.title =
      "Bloqueado tras restaurar: inicia y ejecuta el servidor nuevamente antes de restaurar otra copia";
  } else {
    btnRestoreBackup.title = "Listar y restaurar copias de seguridad disponibles";
  }

  const ftpBlocked = connected && !state.ftpAvailable;
  btnMaintEnable.disabled =
    !connected || state.busyAction || st === "MAINTENANCE_FTP" || ftpBlocked;
  btnMaintEnable.title = ftpBlocked
    ? "Modo Mantenimiento deshabilitado: falta configurar vsftpd y sudoers en el servidor."
    : "Detiene esta instancia de Minecraft y activa vsftpd para FileZilla";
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
    const mc = info.mc_version ? `MC ${info.mc_version}` : "Sin JAR";
    $("fabric-meta-pill").textContent = `${serverLabel} · ${mc} · ${info.selected_java_label} · ${state.memory}`;
    $("fabric-cur-jar").textContent = info.jar_name ?? "No detectado";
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
  $("console-line-count").textContent = `${shown} líneas`;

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

  $("console-line-count").textContent = `${container.childElementCount} líneas`;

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

  // Online list
  const onlineEl = $("online-players-list");
  onlineEl.innerHTML = "";
  if (online.length === 0) {
    onlineEl.innerHTML = `<div class="empty-state">No hay jugadores conectados ahora.</div>`;
  } else {
    for (const player of online) {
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
        const reason = window.prompt(`Razón del kick para ${player} (opcional):`) ?? undefined;
        if (reason === null) return;
        await runApiAction(async (c) => {
          await c.kickPlayer(player, reason);
          showToast(`Jugador ${player} expulsado`, "info");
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
          showToast(`${isOp ? "DeOP" : "OP"} aplicado a ${player}`, "success");
        });
      };

      const isWl = wlNames.has(player.toLowerCase());
      const btnWl = document.createElement("button");
      btnWl.className = "btn btn-ghost btn-sm";
      btnWl.textContent = isWl ? "Quitar WL" : "Whitelist";
      btnWl.onclick = async () => {
        await runApiAction(async (c) => {
          state.players = await c.manageWhitelist(isWl ? "remove" : "add", player);
          renderPlayers();
          showToast(`Whitelist actualizada para ${player}`, "success");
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
    wlEl.innerHTML = `<div class="empty-state">La whitelist está vacía.</div>`;
  } else {
    for (const entry of whitelist) {
      const row = document.createElement("div");
      row.className = "list-row";
      const nameEl = document.createElement("span");
      nameEl.className = "list-row-name";
      nameEl.textContent = entry.name;

      const btnRemove = document.createElement("button");
      btnRemove.className = "btn btn-danger btn-sm";
      btnRemove.textContent = "Quitar";
      btnRemove.onclick = async () => {
        await runApiAction(async (c) => {
          state.players = await c.manageWhitelist("remove", entry.name);
          renderPlayers();
          showToast(`${entry.name} eliminado de la whitelist`, "info");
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
    opsEl.innerHTML = `<div class="empty-state">No hay operadores configurados.</div>`;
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
          showToast(`DeOP aplicado a ${entry.name}`, "info");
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
  const filtered = state.mods.filter((m) => m.display_name.toLowerCase().includes(filter));

  tbody.innerHTML = "";
  if (filtered.length === 0) {
    tbody.innerHTML = `<tr><td colspan="4" class="empty-state">No se encontraron mods en /mods.</td></tr>`;
    return;
  }

  for (const mod of filtered) {
    const tr = document.createElement("tr");

    const tdName = document.createElement("td");
    tdName.innerHTML = `<code></code>`;
    tdName.querySelector("code")!.textContent = mod.display_name;

    const tdStatus = document.createElement("td");
    const badge = document.createElement("span");
    badge.className = `status-badge ${mod.enabled ? "status-online" : "status-offline"}`;
    badge.textContent = mod.enabled ? "Activo" : "Desactivado";
    tdStatus.appendChild(badge);

    const tdSize = document.createElement("td");
    tdSize.className = "muted-text";
    tdSize.textContent = formatSize(mod.size_bytes);

    const tdActions = document.createElement("td");
    tdActions.className = "text-right";
    const btnGroup = document.createElement("div");
    btnGroup.style.display = "inline-flex";
    btnGroup.style.gap = "6px";

    const btnToggle = document.createElement("button");
    btnToggle.className = "btn btn-secondary btn-sm";
    btnToggle.textContent = mod.enabled ? "Desactivar" : "Activar";
    btnToggle.onclick = async () => {
      await runApiAction(async (c) => {
        await c.toggleMod(mod.filename);
        state.mods = await c.listMods();
        renderMods();
        showToast(
          `${mod.display_name} ${mod.enabled ? "desactivado" : "activado"}`,
          "success",
        );
      });
    };

    const btnDelete = document.createElement("button");
    btnDelete.className = "btn btn-danger btn-sm";
    btnDelete.textContent = "Eliminar";
    btnDelete.onclick = async () => {
      const ok = await askConfirm(
        "Eliminar mod",
        `¿Seguro que deseas eliminar permanentemente "${mod.filename}" del servidor?`,
        "Eliminar",
      );
      if (!ok) return;
      await runApiAction(async (c) => {
        await c.deleteMod(mod.filename);
        state.mods = await c.listMods();
        renderMods();
        showToast(`Mod ${mod.filename} eliminado`, "info");
      });
    };

    btnGroup.append(btnToggle, btnDelete);
    tdActions.appendChild(btnGroup);
    tr.append(tdName, tdStatus, tdSize, tdActions);
    tbody.appendChild(tr);
  }
}

function renderProperties(): void {
  const tbody = $("props-table-body");
  const filter = $<HTMLInputElement>("props-filter").value.trim().toLowerCase();
  $("props-dirty-hint").textContent = state.propertiesDirty ? "Cambios sin guardar" : "";

  tbody.innerHTML = "";
  const entries = state.properties.filter(
    (p) =>
      !filter ||
      p.key.toLowerCase().includes(filter) ||
      p.value.toLowerCase().includes(filter),
  );

  if (entries.length === 0) {
    tbody.innerHTML = `<tr><td colspan="2" class="empty-state">No hay propiedades para mostrar (se generan al iniciar Minecraft por primera vez).</td></tr>`;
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
        $("props-dirty-hint").textContent = "Cambios sin guardar";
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
        $("props-dirty-hint").textContent = "Cambios sin guardar";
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
  preview.innerHTML = `Runtime Java seleccionado automáticamente: <strong></strong>`;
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
  state.maxBackups = 2;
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
    showToast(probe.error ?? "No se pudo conectar con el servidor", "error");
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
      "El servidor respondió, pero el Token de autenticación es inválido o está vacío.",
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
    const [status, players, mods, props] = await Promise.all([
      state.client.getStatus(),
      state.client.getPlayers(),
      state.client.listMods(),
      state.client.getProperties(),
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
    state.maxBackups = status.max_backups;
    state.nextAutoRestartAt = status.next_auto_restart_at;
    state.restoreLocked = status.restore_locked;
    state.players = players;
    state.mods = mods;
    state.properties = props;
    state.propertiesDirty = false;
    renderStatusAndControls();
    renderPlayers();
    renderMods();
    renderProperties();
  } catch (e) {
    showToast(`Error sincronizando datos: ${(e as Error).message}`, "error");
  }
}

async function loadFabricVersions(): Promise<void> {
  if (!state.client) return;
  try {
    state.fabricVersions = await state.client.getFabricVersions();
    renderFabricSelectors();
  } catch (e) {
    showToast(`Error cargando versiones Fabric: ${(e as Error).message}`, "error");
  }
}

async function runApiAction(fn: (client: DaemonClient) => Promise<void>): Promise<void> {
  if (!state.client) {
    showToast("Sin conexión con deneb-daemon", "error");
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
  $("settings-form").classList.toggle("hidden", tab !== "connection");
  $("daemon-config-form").classList.toggle("hidden", tab !== "daemon");

  if (tab === "daemon") {
    void populateDaemonConfigForm();
  }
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
  const isAdd = mode === "add" || !active;

  $("settings-modal-title").textContent = isAdd
    ? state.appSettings.servers.length === 0
      ? "Configuración de Conexión (Primer Servidor)"
      : "Añadir Servidor o Instancia"
    : `Ajustes — ${active.server_name}`;

  $("tab-settings-daemon").classList.toggle("hidden", isAdd);
  $("btn-delete-profile").classList.toggle("hidden", isAdd || !active);

  if (isAdd) {
    $<HTMLInputElement>("cfg-server-name").value =
      state.appSettings.servers.length === 0
        ? "Servidor Principal"
        : `Servidor ${state.appSettings.servers.length + 1}`;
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
  setSettingsTab(isAdd ? "connection" : initialTab);
  $("settings-modal").classList.remove("hidden");
}

function closeSettingsModal(): void {
  $("settings-modal").classList.add("hidden");
}

function applyAutoRestartToForm(
  enabled: boolean,
  intervalMinutes: number,
  autoBackup: boolean,
): void {
  const safeMinutes = Math.max(2, Math.floor(intervalMinutes || 360));
  const cb = $<HTMLInputElement>("daemon-auto-restart-enabled");
  const preset = $<HTMLSelectElement>("daemon-auto-restart-preset");
  const valueInp = $<HTMLInputElement>("daemon-auto-restart-value");
  const unitSel = $<HTMLSelectElement>("daemon-auto-restart-unit");
  const backupCb = $<HTMLInputElement>("daemon-auto-restart-backup");

  cb.checked = enabled;
  backupCb.checked = autoBackup;

  if (AUTO_RESTART_PRESETS.has(safeMinutes)) {
    preset.value = String(safeMinutes);
    valueInp.value = String(safeMinutes / 60);
    unitSel.value = "hours";
  } else {
    preset.value = "custom";
    if (safeMinutes >= 60 && safeMinutes % 60 === 0) {
      valueInp.value = String(safeMinutes / 60);
      unitSel.value = "hours";
    } else {
      valueInp.value = String(safeMinutes);
      unitSel.value = "minutes";
    }
  }
}

function readAutoRestartIntervalMinutes(): number {
  const rawVal = Number($<HTMLInputElement>("daemon-auto-restart-value").value);
  const unit = $<HTMLSelectElement>("daemon-auto-restart-unit").value;
  if (!Number.isFinite(rawVal) || rawVal <= 0) return 0;
  return unit === "hours" ? Math.round(rawVal * 60) : Math.round(rawVal);
}

function syncAutoRestartControlsDisabled(formEnabled: boolean): void {
  const cb = $<HTMLInputElement>("daemon-auto-restart-enabled");
  const preset = $<HTMLSelectElement>("daemon-auto-restart-preset");
  const valueInp = $<HTMLInputElement>("daemon-auto-restart-value");
  const unitSel = $<HTMLSelectElement>("daemon-auto-restart-unit");
  const backupCb = $<HTMLInputElement>("daemon-auto-restart-backup");

  cb.disabled = !formEnabled;
  const subDisabled = !formEnabled || !cb.checked;
  preset.disabled = subDisabled;
  valueInp.disabled = subDisabled;
  unitSel.disabled = subDisabled;
  backupCb.disabled = subDisabled;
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
    "daemon-max-backups",
  ].map((id) => $<HTMLInputElement>(id));

  if (!state.client) {
    disconnectedBox.classList.remove("hidden");
    saveBtn.disabled = true;
    inputs.forEach((inp) => (inp.disabled = true));
    syncAutoRestartControlsDisabled(false);
    $("daemon-ram-hint").innerHTML = `RAM física del host: <strong>--</strong>`;
    return;
  }

  disconnectedBox.classList.add("hidden");
  saveBtn.disabled = true;
  inputs.forEach((inp) => (inp.disabled = true));
  syncAutoRestartControlsDisabled(false);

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
    $<HTMLInputElement>("daemon-max-backups").value = String(cfg.max_backups);
    applyAutoRestartToForm(
      cfg.auto_restart_enabled,
      cfg.auto_restart_interval_minutes,
      cfg.auto_restart_backup,
    );

    const hintEl = $("daemon-ram-hint");
    hintEl.innerHTML = `RAM física del host: <strong></strong> · Límite efectivo actual: <code></code>`;
    hintEl.querySelector("strong")!.textContent = formatMbGiB(cfg.total_ram_mb);
    hintEl.querySelector("code")!.textContent = `-Xmx${cfg.effective_memory}`;

    saveBtn.disabled = false;
    inputs.forEach((inp) => (inp.disabled = false));
    syncAutoRestartControlsDisabled(true);
  } catch (e) {
    showToast(`No se pudo cargar config.toml del daemon: ${(e as Error).message}`, "error");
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
    setProbeResult("error", "Introduce al menos el Endpoint Principal (ej. 192.168.1.100).");
    return;
  }

  const btn = $<HTMLButtonElement>("btn-test-connection");
  btn.disabled = true;
  setProbeResult("warn", "Probando conexión (timeout 800 ms)...");

  try {
    const probe = await detectBestEndpoint({
      primary_url: primary,
      secondary_url: secondary,
      auth_token: tokenInput.value.trim(),
    });

    if (!probe.connected) {
      setProbeResult("error", probe.error ?? "No se pudo conectar con deneb-daemon.");
      return;
    }

    const modeLabel = probe.mode === "PRIMARY" ? "Principal" : "Secundario";
    const latency = probe.latency_ms != null ? `${probe.latency_ms} ms` : "--";
    const ramText = probe.total_ram_mb != null ? ` · RAM host: ${formatMbGiB(probe.total_ram_mb)}` : "";

    if (probe.auth_ok) {
      setProbeResult(
        "ok",
        `Conectado (${modeLabel} · ${probe.base_url}) · Latencia: ${latency}${ramText} · Autenticación: OK`,
      );
    } else {
      setProbeResult(
        "warn",
        `Servidor alcanzable (${modeLabel} · ${latency}${ramText}), pero el auth_token es inválido o está vacío.`,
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
  const inp = document.getElementById("daemon-max-backups") as HTMLInputElement | null;
  const parsed = inp ? Number(inp.value) : NaN;
  if (Number.isInteger(parsed) && parsed >= 1 && parsed <= 50) {
    return parsed;
  }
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
  const lead = document.createTextNode("Deneb conserva como máximo ");
  const strong = document.createElement("strong");
  strong.textContent =
    limit === 1 ? "1 copia de seguridad" : `${limit} copias de seguridad`;
  const tail = document.createTextNode(
    limit === 1
      ? " en todo momento. Si activas esta opción, los reinicios automáticos frecuentes crearán backups nuevos de forma periódica y sobrescribirán o eliminarán automáticamente la única copia disponible."
      : ` en todo momento. Si activas esta opción, los reinicios automáticos frecuentes crearán backups nuevos de forma periódica y sobrescribirán o eliminarán automáticamente las únicas ${limit} copias disponibles.`,
  );
  warnBody.append(lead, strong, tail);

  let remaining = 5;
  const confirmBtn = $<HTMLButtonElement>("btn-auto-backup-confirm");
  confirmBtn.disabled = true;
  confirmBtn.textContent = `Confirmar (${remaining}s)`;
  $("auto-restart-backup-modal").classList.remove("hidden");

  autoRestartBackupCountdownTimer = window.setInterval(() => {
    remaining -= 1;
    if (remaining <= 0) {
      if (autoRestartBackupCountdownTimer !== null) {
        window.clearInterval(autoRestartBackupCountdownTimer);
        autoRestartBackupCountdownTimer = null;
      }
      confirmBtn.disabled = false;
      confirmBtn.textContent = "Confirmar (0s)";
    } else {
      confirmBtn.textContent = `Confirmar (${remaining}s)`;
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
  usageBadge.textContent = `${count} de ${max} ${max === 1 ? "backup permitida" : "backups permitidas"}`;

  container.innerHTML = "";
  if (state.backups.length === 0) {
    container.innerHTML = `<div class="empty-state">No hay copias de seguridad disponibles en este servidor.</div>`;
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
      latestBadge.textContent = "Más reciente";
      titleLine.appendChild(latestBadge);
    }

    const meta = document.createElement("div");
    meta.className = "backup-meta";
    meta.textContent = `Fecha: ${formatBackupTimestamp(item.created_at)} · Tamaño: ${formatSize(item.size_bytes)}`;

    info.append(titleLine, meta);

    const actions = document.createElement("div");
    actions.className = "backup-actions";

    const btnRestore = document.createElement("button");
    btnRestore.type = "button";
    btnRestore.className = "btn btn-primary btn-sm";
    btnRestore.textContent = "Restaurar";
    btnRestore.disabled =
      state.busyAction || state.status !== "OFFLINE" || state.restoreLocked;
    btnRestore.onclick = async () => {
      const ok = await askConfirm(
        "Restaurar copia de seguridad",
        `Se reemplazarán en el servidor los elementos respaldados (mods/, world/, usercache.json, ops.json, server.properties, whitelist.json) con el contenido de:\n\n${item.filename}\n\nTras restaurar, el botón "Restaurar Backup" quedará bloqueado hasta el próximo encendido del servidor.`,
        "Restaurar ahora",
      );
      if (!ok) return;

      await runApiAction(async (c) => {
        showToast(`Restaurando ${item.filename}...`, "info");
        await c.restoreBackup(item.filename);
        state.restoreLocked = true;
        closeBackupsModal();
        await refreshAllAuxiliaryTabs();
        showToast(
          `Backup ${item.filename} restaurado. Inicia el servidor antes de restaurar nuevamente.`,
          "success",
        );
      });
    };

    const btnDelete = document.createElement("button");
    btnDelete.type = "button";
    btnDelete.className = "btn btn-danger btn-sm";
    btnDelete.textContent = "Eliminar";
    btnDelete.disabled = state.busyAction;
    btnDelete.onclick = async () => {
      const ok = await askConfirm(
        "Eliminar copia de seguridad",
        `¿Seguro que deseas eliminar permanentemente "${item.filename}"?`,
        "Eliminar",
      );
      if (!ok) return;

      await runApiAction(async (c) => {
        await c.deleteBackup(item.filename);
        await loadBackupsModalData();
        showToast(`Copia eliminada: ${item.filename}`, "info");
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
    showToast(`Error cargando backups: ${(e as Error).message}`, "error");
  }
}

async function openBackupsModal(): Promise<void> {
  if (!state.client) return;
  $("backups-modal").classList.remove("hidden");
  $("backups-list").innerHTML = `<div class="empty-state">Cargando copias de seguridad...</div>`;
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

  // Settings Modal Tabs
  document.querySelectorAll<HTMLButtonElement>("[data-settings-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      setSettingsTab(btn.dataset.settingsTab as "connection" | "daemon");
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
  $("btn-cancel-daemon-cfg").addEventListener("click", closeSettingsModal);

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
      "Eliminar perfil de servidor",
      `¿Seguro que deseas eliminar el perfil "${active.server_name}" de Deneb? Esto no borra ningún archivo en el servidor remoto.`,
      "Eliminar perfil",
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
    showToast(`Perfil "${active.server_name}" eliminado`, "info");
    await connectToDaemon();
  });

  // Save Connection Profile
  $("settings-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const primaryUrl = normalizeEndpointUrl($<HTMLInputElement>("cfg-primary-url").value);
    const secondaryUrl = normalizeEndpointUrl($<HTMLInputElement>("cfg-secondary-url").value);
    if (!primaryUrl) {
      showToast("Debes indicar un Endpoint Principal válido", "error");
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
        ? `Servidor "${profile.server_name}" añadido. Conectando...`
        : "Configuración guardada. Reconectando...",
      "success",
    );
    void connectToDaemon();
  });

  // Auto-restart interval controls sync inside Daemon Settings
  $<HTMLInputElement>("daemon-auto-restart-enabled").addEventListener("change", () => {
    syncAutoRestartControlsDisabled(Boolean(state.client));
  });

  const autoBackupCheckbox = $<HTMLInputElement>("daemon-auto-restart-backup");
  autoBackupCheckbox.addEventListener("change", async () => {
    if (!autoBackupCheckbox.checked) {
      return;
    }
    // Revert immediately until user finishes the mandatory 5s warning confirmation
    autoBackupCheckbox.checked = false;
    const confirmed = await askAutoRestartBackupConfirmation();
    if (confirmed) {
      autoBackupCheckbox.checked = true;
    }
  });

  $("btn-auto-backup-cancel").addEventListener("click", () =>
    closeAutoRestartBackupWarning(false),
  );
  $("btn-auto-backup-confirm").addEventListener("click", () =>
    closeAutoRestartBackupWarning(true),
  );

  $<HTMLSelectElement>("daemon-auto-restart-preset").addEventListener("change", (e) => {
    const val = (e.target as HTMLSelectElement).value;
    if (val === "custom") return;
    const mins = Number(val);
    if (Number.isFinite(mins) && mins >= 60) {
      $<HTMLInputElement>("daemon-auto-restart-value").value = String(mins / 60);
      $<HTMLSelectElement>("daemon-auto-restart-unit").value = "hours";
    }
  });

  const syncPresetFromCustom = (): void => {
    const mins = readAutoRestartIntervalMinutes();
    $<HTMLSelectElement>("daemon-auto-restart-preset").value = AUTO_RESTART_PRESETS.has(mins)
      ? String(mins)
      : "custom";
  };

  $<HTMLInputElement>("daemon-auto-restart-value").addEventListener("input", syncPresetFromCustom);
  $<HTMLSelectElement>("daemon-auto-restart-unit").addEventListener("change", syncPresetFromCustom);

  // Save Daemon Config (PUT /api/config)
  $("daemon-config-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    if (!state.client) {
      showToast("Sin conexión con deneb-daemon", "error");
      return;
    }

    const autoEnabled = $<HTMLInputElement>("daemon-auto-restart-enabled").checked;
    const autoMinutes = readAutoRestartIntervalMinutes();
    const autoBackup = $<HTMLInputElement>("daemon-auto-restart-backup").checked;
    const maxBackupsRaw = Number($<HTMLInputElement>("daemon-max-backups").value);

    if (autoEnabled && autoMinutes < 2) {
      showToast(
        "El intervalo de reinicio automático debe ser de al menos 2 minutos.",
        "error",
      );
      return;
    }

    if (!Number.isInteger(maxBackupsRaw) || maxBackupsRaw < 1 || maxBackupsRaw > 50) {
      showToast(
        "El máximo de copias de seguridad debe ser un número entero entre 1 y 50.",
        "error",
      );
      return;
    }

    let surplus = 0;
    try {
      const currentBackups = await state.client.listBackups();
      state.backups = currentBackups.backups;
      state.maxBackups = currentBackups.max_backups;
      surplus = currentBackups.backups.length - maxBackupsRaw;
    } catch (err) {
      showToast(
        `No se pudo verificar las copias existentes: ${(err as Error).message}`,
        "error",
      );
      return;
    }

    if (surplus > 0) {
      const ok = await askConfirm(
        "Reducir límite de copias de seguridad",
        `Actualmente existen ${state.backups.length} copias almacenadas y vas a reducir el límite a ${maxBackupsRaw}.\n\nAl guardar, se eliminarán permanentemente de inmediato ${surplus} copia${surplus === 1 ? "" : "s"} más antigua${surplus === 1 ? "" : "s"}. ¿Deseas continuar?`,
        `Eliminar ${surplus} y guardar`,
      );
      if (!ok) return;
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
        auto_restart_enabled: autoEnabled,
        auto_restart_interval_minutes: autoMinutes > 0 ? autoMinutes : 360,
        auto_restart_backup: autoBackup,
        max_backups: maxBackupsRaw,
      });
      state.daemonConfig = updated;
      state.memory = updated.effective_memory;
      state.dataDir = updated.data_dir;
      state.autoRestartEnabled = updated.auto_restart_enabled;
      state.autoRestartIntervalMinutes = updated.auto_restart_interval_minutes;
      state.autoRestartBackup = updated.auto_restart_backup;
      state.maxBackups = updated.max_backups;
      await populateDaemonConfigForm();
      if (surplus > 0) {
        const refreshed = await c.listBackups();
        state.backups = refreshed.backups;
        state.restoreLocked = refreshed.restore_locked;
        renderBackupsList();
      }
      renderStatusAndControls();
      showToast(
        surplus > 0
          ? `Configuración guardada (-Xmx${updated.effective_memory}) y eliminadas ${surplus} copia${surplus === 1 ? "" : "s"} sobrante${surplus === 1 ? "" : "s"}.`
          : `Configuración del daemon guardada (RAM efectiva: -Xmx${updated.effective_memory})`,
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
      showToast("Primero instala una versión desde la pestaña Versiones Fabric.", "warn");
      switchMainTab("fabric");
      return;
    }

    if (!state.eulaAccepted) {
      const ok = await askConfirm(
        "Aceptar el EULA de Minecraft",
        "Para encender el servidor por primera vez debes aceptar el Acuerdo de Licencia de Usuario Final (EULA) de Minecraft (https://aka.ms/MinecraftEULA).\n\nDeneb escribirá eula=true en eula.txt e iniciará el servidor automáticamente.",
        "Aceptar EULA y Encender",
      );
      if (!ok) return;

      await runApiAction(async (c) => {
        await c.acceptEula();
        state.eulaAccepted = true;
        await c.startServer();
        showToast("EULA aceptado. Iniciando servidor Minecraft Fabric...", "success");
      });
      return;
    }

    await runApiAction(async (c) => {
      await c.startServer();
      showToast("Iniciando servidor Minecraft Fabric...", "success");
    });
  });

  $("btn-stop").addEventListener("click", async () => {
    const ok = await askConfirm(
      "Detener servidor (Stop)",
      "Se ejecutará save-all y stop para guardar el mundo limpiamente antes de detener Java (sin crear copia de seguridad).",
      "Stop",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      await c.stopServer();
      showToast("Servidor detenido limpiamente", "info");
    });
  });

  $("btn-restart").addEventListener("click", async () => {
    const ok = await askConfirm(
      "Reiniciar servidor (Restart)",
      "Se guardará el mundo, se detendrá Java y volverá a arrancar automáticamente (sin crear copia de seguridad).",
      "Restart",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      await c.restartServer();
      showToast("Reiniciando servidor Minecraft...", "info");
    });
  });

  $("btn-stop-backup").addEventListener("click", async () => {
    const max = state.maxBackups > 0 ? state.maxBackups : 2;
    const retainText =
      max === 1 ? "se conservará como máximo 1 backup" : `se conservarán como máximo los ${max} backups más recientes`;
    const msg =
      state.status === "OFFLINE"
        ? `Se creará una copia de seguridad .tar.gz con el servidor detenido (${retainText}).`
        : `Se ejecutará save-all y stop y, una vez detenido Java por completo, se creará una copia de seguridad .tar.gz (${retainText}).`;
    const ok = await askConfirm("Stop - Backup", msg, "Stop y Backup");
    if (!ok) return;
    await runApiAction(async (c) => {
      showToast("Deteniendo servidor y creando copia de seguridad...", "info");
      const res = await c.stopServerWithBackup();
      showToast(`Backup creado: ${res.backup.filename}`, "success");
    });
  });

  $("btn-restart-backup").addEventListener("click", async () => {
    const max = state.maxBackups > 0 ? state.maxBackups : 2;
    const retainText =
      max === 1 ? "conservando máximo 1 backup" : `conservando máximo ${max} backups`;
    const ok = await askConfirm(
      "Restart - Backup",
      `Se detendrá el servidor limpiamente, se creará una copia de seguridad .tar.gz (${retainText}) y al finalizar se volverá a iniciar Minecraft automáticamente.`,
      "Restart con Backup",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      showToast("Deteniendo, respaldando y reiniciando servidor...", "info");
      const res = await c.restartServerWithBackup();
      showToast(`Backup ${res.backup.filename} listo. Servidor iniciando...`, "success");
    });
  });

  $("btn-restore-backup").addEventListener("click", () => void openBackupsModal());
  $("btn-close-backups").addEventListener("click", closeBackupsModal);
  $("btn-cancel-backups").addEventListener("click", closeBackupsModal);
  $("btn-refresh-backups").addEventListener("click", () => void loadBackupsModalData());

  // Maintenance FTP Mode
  $("btn-maintenance-enable").addEventListener("click", async () => {
    const profile = getActiveProfile();
    const activeHost = state.connection?.host || "el host activo";
    const ftpPort = state.ftp.port || 21;
    const ftpUser = profile?.ftp_user.trim() || state.ftp.user || "el usuario configurado";
    const folder = state.ftp.relative_dir || state.ftp.root_dir || "deneb/server";
    const ok = await askConfirm(
      "Activar Modo Mantenimiento (FTP FileZilla)",
      `Este modo ejecutará:\n1. save-all y stop únicamente en esta instancia de Minecraft (sin afectar a otras instancias).\n2. sudo systemctl start vsftpd en el servidor.\n\nPodrás conectarte con FileZilla a:\n• Host: ${activeHost}\n• Puerto: ${ftpPort}\n• Usuario: ${ftpUser}\n• Carpeta: ${folder}`,
      "Activar Modo FTP",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      await c.enableMaintenance();
      showToast("Modo Mantenimiento FTP activo (vsftpd iniciado)", "warn");
    });
  });

  $("btn-maintenance-disable").addEventListener("click", () =>
    void runApiAction(async (c) => {
      await c.disableMaintenance();
      showToast("vsftpd detenido. Restaurando instancia...", "success");
    }),
  );

  // Copy FTP buttons
  document.querySelectorAll<HTMLButtonElement>(".btn-copy").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const targetId = btn.dataset.copyTarget!;
      const value = $(targetId).textContent ?? "";
      try {
        await navigator.clipboard.writeText(value);
        showToast(`Copiado: ${value}`, "success");
      } catch {
        showToast("No se pudo acceder al portapapeles", "warn");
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

  // Players actions
  $("btn-players-refresh").addEventListener("click", () =>
    void runApiAction(async (c) => {
      state.players = await c.refreshPlayers();
      renderPlayers();
      showToast("Lista de jugadores actualizada", "info");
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
      showToast(`${player} agregado a la whitelist`, "success");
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
      showToast(`OP otorgado a ${player}`, "success");
    });
  });

  // Mods & Properties
  $("mods-filter").addEventListener("input", renderMods);
  $("props-filter").addEventListener("input", renderProperties);

  const fileInput = $<HTMLInputElement>("mods-file-input");
  $("btn-upload-mod").addEventListener("click", () => fileInput.click());
  fileInput.addEventListener("change", async () => {
    if (!fileInput.files || fileInput.files.length === 0) return;
    const files = Array.from(fileInput.files);
    fileInput.value = "";
    await runApiAction(async (c) => {
      const res = await c.uploadMods(files);
      state.mods = await c.listMods();
      renderMods();
      showToast(`${res.uploaded.length} mod(s) subidos correctamente`, "success");
    });
  });

  $("btn-save-properties").addEventListener("click", () =>
    void runApiAction(async (c) => {
      await c.saveProperties(state.properties);
      state.propertiesDirty = false;
      renderProperties();
      showToast("server.properties guardado (comentarios preservados)", "success");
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
      showToast("Mods y server.properties recargados", "info");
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
      "Instalar / Actualizar servidor Fabric",
      `Se descargará Fabric MC ${mc} (Loader ${loader}, Installer ${installer}) en ${state.dataDir || "~/deneb/server"} y se reemplazará el JAR anterior.\n\nRuntime Java automático: ${predictJavaForMc(mc)}`,
      "Instalar / Actualizar",
    );
    if (!ok) return;

    await runApiAction(async (c) => {
      showToast("Descargando Fabric...", "info");
      const res = await c.updateFabric(mc, loader, installer);
      state.installedFabric = res.installed;
      state.serverJarPresent = Boolean(res.installed.jar_name);
      renderStatusAndControls();
      showToast(`Fabric instalado: ${res.jar_name}`, "success");
    });
  });
}

async function bootstrap(): Promise<void> {
  wireEvents();
  state.appSettings = await loadSettings();
  renderServerSelector();
  renderStatusAndControls();
  window.setInterval(renderAutoRestartBadge, 1000);
  await connectToDaemon();
}

void bootstrap();
