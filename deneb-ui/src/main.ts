import "./styles.css";
import { DaemonClient, detectBestEndpoint, loadSettings, saveSettings } from "./api";
import {
  renderAutoRestartBadge,
  renderAutoRestartTab,
  renderBackupsPanel,
  wireBackupsAndAutoRestartEvents,
} from "./backups";
import {
  appendConsoleLine,
  onConsoleTabActivated,
  renderConsoleFull,
  wireConsoleEvents,
} from "./console";
import { loadSoftwareVersions, wireSoftwareEvents } from "./software";
import { loadHistoryStore, recordHistory, renderHistory, wireHistoryEvents } from "./history";
import { hydrateIcons } from "./icons";
import {
  renderDatapacks,
  renderMods,
  renderPlugins,
  renderProperties,
  wireModsAndPropertiesEvents,
} from "./mods";
import {
  renderConnectionBadge,
  renderMetrics,
  renderStatusAndControls,
  renderStorageFreshness,
  resetMetricsDisplay,
  wireOverviewAndPowerEvents,
} from "./overview";
import { renderPlayers, wirePlayersEvents } from "./players";
import {
  openSettingsModal,
  registerSettingsCallbacks,
  renderServerSelector,
  wireSettingsEvents,
} from "./settings";
import { getActiveProfile, MAX_RENDERED_LINES, RECONNECT_BACKOFF_MS, state } from "./state";
import type { WsEvent } from "./types";
import {
  $,
  minutesToClockHours,
  registerRefreshAll,
  registerStatusRenderer,
  showToast,
  wireConfirmModal,
} from "./ui";

function switchMainTab(target: string): void {
  state.activeTab = target;
  document.querySelectorAll(".tab-btn").forEach((b) => {
    b.classList.toggle("active", (b as HTMLElement).dataset.tab === target);
  });
  document.querySelectorAll(".tab-panel").forEach((p) => {
    p.classList.toggle("active", p.id === `panel-${target}`);
  });

  if (target === "console") {
    onConsoleTabActivated();
  } else if (target === "history") {
    renderHistory();
  } else if (target === "players" && state.client) {
    void state.client.getPlayers().then((p) => {
      state.players = p;
      renderPlayers();
    });
  } else if (target === "addons" && state.client) {
    void Promise.all([
      state.client.listMods(),
      state.client.listPlugins().catch(() => []),
      state.client.listDatapacks().catch(() => ({ world_name: "world", datapacks: [] })),
    ]).then(([mods, plugins, dpRes]) => {
      state.mods = mods;
      state.plugins = plugins;
      state.datapacksWorldName = dpRes.world_name;
      state.datapacks = dpRes.datapacks;
      renderMods();
      renderPlugins();
      renderDatapacks();
    });
  } else if (target === "config" && state.client) {
    void state.client.getProperties().then((props) => {
      if (!state.propertiesDirty) state.properties = props;
      renderProperties();
    });
  } else if (target === "software" && !state.softwareVersions && state.client) {
    void loadSoftwareVersions();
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

function classifyRouteLabel(host: string, mode: "PRIMARY" | "SECONDARY"): string {
  const h = host.trim().toLowerCase();
  if (h.endsWith(".ts.net")) return "Tailscale";
  const m = h.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/);
  if (m) {
    const a = Number(m[1]);
    const b = Number(m[2]);
    if (a === 100 && b >= 64 && b <= 127) return "Tailscale";
    if (
      a === 192 && b === 168 ||
      a === 10 ||
      (a === 172 && b >= 16 && b <= 31) ||
      a === 127
    ) {
      return "LAN";
    }
  }
  if (h === "localhost" || h.endsWith(".local")) return "LAN";
  return mode === "PRIMARY" ? "Primary" : "Secondary";
}

function classifyDisconnectCause(errorText?: string | null): "network" | "service" {
  if (typeof navigator !== "undefined" && navigator.onLine === false) {
    return "network";
  }
  const msg = (errorText || "").toLowerCase();
  if (
    msg.includes("refused") ||
    msg.includes("http 5") ||
    msg.includes("http 4") ||
    msg.includes("ok=false") ||
    msg.includes("invalid response")
  ) {
    return "service";
  }
  return "network";
}

function cleanupWs(): void {
  if (state.reconnectTimer !== null) {
    window.clearTimeout(state.reconnectTimer);
    state.reconnectTimer = null;
  }
  if (state.wsPingTimer !== null) {
    window.clearInterval(state.wsPingTimer);
    state.wsPingTimer = null;
  }
  state.wsPingSentAt = null;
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
  state.lastObservedStatus = null;
  state.installedFabric = null;
  state.ftp = { active: false, port: 21, user: "", root_dir: "", relative_dir: "" };
  state.memory = "auto";
  state.totalRamMb = 0;
  state.serverJarPresent = true;
  state.eulaAccepted = true;
  state.ftpAvailable = true;
  state.dataDir = "";
  state.hostName = null;
  state.daemonPort = null;
  state.instanceId = null;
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
  state.plugins = [];
  state.datapacks = [];
  state.datapacksWorldName = "world";
  state.properties = [];
  state.propertiesDirty = false;
  state.fabricVersions = null;
  state.softwareVersions = null;
  state.paperBuildsCache = {};
  state.forgeBuildsCache = {};
  state.neoforgeBuildsCache = {};
  state.daemonConfig = null;
  state.javaRuntimes = [];
  state.javaBusyMajor = null;
  resetMetricsDisplay();
  renderConsoleFull({ resetScrollState: true });
  renderPlayers();
  renderMods();
  renderPlugins();
  renderDatapacks();
  renderProperties();
}

function scheduleReconnect(seq: number): void {
  if (seq !== state.connectSeq) return;
  if (state.reconnectTimer !== null) {
    window.clearTimeout(state.reconnectTimer);
  }
  const delayMs =
    RECONNECT_BACKOFF_MS[Math.min(state.reconnectAttempt, RECONNECT_BACKOFF_MS.length - 1)];
  state.reconnectAttempt = Math.min(state.reconnectAttempt + 1, RECONNECT_BACKOFF_MS.length - 1);
  state.reconnectTimer = window.setTimeout(() => {
    state.reconnectTimer = null;
    if (seq !== state.connectSeq) return;
    void connectToDaemon({ isReconnect: true });
  }, delayMs);
}

async function connectToDaemon(options?: { isReconnect?: boolean }): Promise<void> {
  const isReconnect = options?.isReconnect === true;
  if (!isReconnect) {
    state.reconnectAttempt = 0;
  }
  const seq = ++state.connectSeq;
  cleanupWs();

  const profile = getActiveProfile();
  if (!profile || !profile.primary_url.trim()) {
    state.connection = null;
    state.client = null;
    state.linkRouteLabel = null;
    state.linkLatencyMs = null;
    state.linkDisconnectCause = null;
    state.linkLastError = "No server configured";
    renderConnectionBadge("disconnected", null);
    renderStatusAndControls();
    openSettingsModal("add");
    return;
  }

  renderConnectionBadge("connecting");

  const probe = await detectBestEndpoint(profile);
  if (seq !== state.connectSeq || getActiveProfile()?.id !== profile.id) {
    return;
  }
  state.connection = probe;

  if (!probe.connected) {
    state.client = null;
    state.linkRouteLabel = null;
    state.linkLatencyMs = null;
    state.linkDisconnectCause = classifyDisconnectCause(probe.error);
    state.linkLastError = probe.error ?? "Could not connect to the server";
    renderConnectionBadge("disconnected", null);
    renderStatusAndControls();
    if (!isReconnect) {
      showToast(probe.error ?? "Could not connect to the server", "error");
    }
    scheduleReconnect(seq);
    return;
  }

  if (probe.total_ram_mb != null) state.totalRamMb = probe.total_ram_mb;
  if (probe.server_jar_present != null) state.serverJarPresent = probe.server_jar_present;
  if (probe.eula_accepted != null) state.eulaAccepted = probe.eula_accepted;
  if (probe.ftp_available != null) state.ftpAvailable = probe.ftp_available;

  const badgeMode = probe.mode === "PRIMARY" ? "primary" : "secondary";
  state.linkRouteLabel = classifyRouteLabel(probe.host, probe.mode === "PRIMARY" ? "PRIMARY" : "SECONDARY");
  state.linkLatencyMs = probe.latency_ms ?? null;

  if (!probe.auth_ok) {
    state.client = null;
    state.linkDisconnectCause = "auth";
    state.linkLastError = "Authentication token is invalid or empty.";
    renderConnectionBadge("disconnected", probe.latency_ms ?? null);
    renderStatusAndControls();
    if (!isReconnect) {
      showToast(
        "The server responded, but the authentication token is invalid or empty.",
        "warn",
      );
      openSettingsModal("edit", "connection");
    }
    return;
  }

  state.linkDisconnectCause = null;
  state.linkLastError = null;
  state.reconnectAttempt = 0;
  state.hostName = probe.host_name ?? null;
  state.daemonPort = probe.daemon_port ?? null;
  state.instanceId = probe.instance_id ?? null;
  if (probe.host_name && !profile.host_name?.trim()) {
    const updatedServers = state.appSettings.servers.map((s) =>
      s.id === profile.id ? { ...s, host_name: probe.host_name! } : s,
    );
    state.appSettings = await saveSettings({
      ...state.appSettings,
      servers: updatedServers,
    });
    if (seq !== state.connectSeq || getActiveProfile()?.id !== profile.id) {
      return;
    }
    renderServerSelector();
  }
  state.client = new DaemonClient(probe.base_url, profile.auth_token);
  renderConnectionBadge(badgeMode, probe.latency_ms);
  renderStatusAndControls();

  void openWebSocket(seq);
  void refreshAllAuxiliaryTabs();
}

async function openWebSocket(seq: number): Promise<void> {
  if (!state.client || seq !== state.connectSeq) return;
  cleanupWs();

  let ticket: string;
  try {
    const ticketStart = performance.now();
    const res = await state.client.createWsTicket();
    ticket = res.ticket;
    const ticketRtt = Math.round(performance.now() - ticketStart);
    if (seq === state.connectSeq && state.connection?.connected) {
      state.linkLatencyMs = ticketRtt;
      renderConnectionBadge(
        state.connection.mode === "PRIMARY" ? "primary" : "secondary",
        ticketRtt,
      );
    }
  } catch (err) {
    if (seq !== state.connectSeq) return;
    const msg = (err as Error).message || "Failed to obtain WebSocket ticket";
    state.linkDisconnectCause = classifyDisconnectCause(msg);
    state.linkLastError = msg;
    renderConnectionBadge("disconnected", null);
    renderBackupsPanel();
    scheduleReconnect(seq);
    return;
  }

  if (!state.client || seq !== state.connectSeq) return;
  const ws = new WebSocket(state.client.getWsUrl(ticket));
  state.ws = ws;

  ws.onopen = () => {
    if (seq !== state.connectSeq || state.ws !== ws) return;
    state.reconnectAttempt = 0;
    state.linkDisconnectCause = null;
    state.linkLastError = null;
    if (state.wsPingTimer !== null) {
      window.clearInterval(state.wsPingTimer);
    }
    state.wsPingTimer = window.setInterval(() => {
      if (state.ws !== ws || ws.readyState !== WebSocket.OPEN) return;
      state.wsPingSentAt = performance.now();
      ws.send(JSON.stringify({ type: "ping" }));
    }, 15000);
  };

  ws.onmessage = (ev) => {
    if (seq !== state.connectSeq || state.ws !== ws) return;
    try {
      const msg = JSON.parse(String(ev.data)) as WsEvent;
      handleWsEvent(msg);
    } catch {
      // ignore malformed event
    }
  };

  ws.onclose = () => {
    if (seq !== state.connectSeq || state.ws !== ws) return;
    if (state.wsPingTimer !== null) {
      window.clearInterval(state.wsPingTimer);
      state.wsPingTimer = null;
    }
    state.wsPingSentAt = null;
    state.ws = null;
    state.linkDisconnectCause = classifyDisconnectCause(null);
    state.linkLastError = "WebSocket connection closed unexpectedly.";
    renderConnectionBadge("disconnected", null);
    renderBackupsPanel();
    scheduleReconnect(seq);
  };

  ws.onerror = () => {
    ws.close();
  };
}

function handleWsEvent(ev: WsEvent): void {
  switch (ev.type) {
    case "init":
      state.status = ev.status;
      state.lastObservedStatus = ev.status;
      state.installedFabric = ev.installed_fabric;
      state.ftp = ev.ftp;
      state.memory = ev.memory;
      state.totalRamMb = ev.total_ram_mb;
      state.serverJarPresent = ev.server_jar_present;
      state.eulaAccepted = ev.eula_accepted;
      state.ftpAvailable = ev.ftp_available;
      state.dataDir = ev.data_dir;
      if (ev.host_name !== undefined) state.hostName = ev.host_name;
      if (typeof ev.daemon_port === "number" && ev.daemon_port > 0) {
        state.daemonPort = ev.daemon_port;
      }
      if (ev.instance_id) state.instanceId = ev.instance_id;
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
      renderConsoleFull({ resetScrollState: true });
      renderPlayers();
      break;
    case "console_line":
      appendConsoleLine(ev.line);
      break;
    case "status_changed":
      if (state.lastObservedStatus !== null && state.lastObservedStatus !== ev.status) {
        recordHistory(
          ev.status === "MAINTENANCE_FTP" || state.lastObservedStatus === "MAINTENANCE_FTP"
            ? "maintenance"
            : "power",
          "Status changed",
          `${state.lastObservedStatus} → ${ev.status}`,
          ev.status === "ONLINE" ? "success" : "info",
        );
      }
      state.lastObservedStatus = ev.status;
      state.status = ev.status;
      state.installedFabric = ev.installed_fabric;
      state.ftp = ev.ftp;
      state.memory = ev.memory;
      state.serverJarPresent = ev.server_jar_present;
      state.eulaAccepted = ev.eula_accepted;
      state.ftpAvailable = ev.ftp_available;
      state.dataDir = ev.data_dir;
      if (ev.host_name !== undefined) state.hostName = ev.host_name;
      if (typeof ev.daemon_port === "number" && ev.daemon_port > 0) {
        state.daemonPort = ev.daemon_port;
      }
      if (ev.instance_id) state.instanceId = ev.instance_id;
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
      if (state.wsPingSentAt !== null && state.connection?.connected) {
        const rtt = Math.max(0, Math.round(performance.now() - state.wsPingSentAt));
        state.wsPingSentAt = null;
        renderConnectionBadge(
          state.connection.mode === "PRIMARY" ? "primary" : "secondary",
          rtt,
        );
      }
      break;
  }
}

async function refreshAllAuxiliaryTabs(): Promise<void> {
  if (!state.client) return;
  try {
    const [status, players, mods, plugins, dpRes, props, backupsRes] = await Promise.all([
      state.client.getStatus(),
      state.client.getPlayers(),
      state.client.listMods(),
      state.client.listPlugins().catch(() => []),
      state.client.listDatapacks().catch(() => ({ world_name: "world", datapacks: [] })),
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
    if (status.host_name !== undefined) state.hostName = status.host_name;
    if (typeof status.daemon_port === "number" && status.daemon_port > 0) {
      state.daemonPort = status.daemon_port;
    }
    if (status.instance_id) state.instanceId = status.instance_id;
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
    state.plugins = plugins;
    state.datapacksWorldName = dpRes.world_name;
    state.datapacks = dpRes.datapacks;
    state.properties = props;
    state.propertiesDirty = false;
    renderStatusAndControls();
    renderPlayers();
    renderMods();
    renderPlugins();
    renderDatapacks();
    renderProperties();
  } catch (e) {
    showToast(`Failed to sync data: ${(e as Error).message}`, "error");
  }
}

function wireEvents(): void {
  document.querySelectorAll<HTMLButtonElement>(".tab-btn").forEach((btn) => {
    btn.addEventListener("click", () => switchMainTab(btn.dataset.tab!));
  });
  $("btn-goto-software").addEventListener("click", () => switchMainTab("software"));

  wireConfirmModal();
  wireOverviewAndPowerEvents(switchMainTab);
  wireHistoryEvents();
  wireSettingsEvents();
  wireBackupsAndAutoRestartEvents();
  wireConsoleEvents();
  wirePlayersEvents();
  wireModsAndPropertiesEvents();
  wireSoftwareEvents(switchMainTab);
}

async function bootstrap(): Promise<void> {
  registerStatusRenderer(renderStatusAndControls);
  registerRefreshAll(refreshAllAuxiliaryTabs);
  registerSettingsCallbacks({
    onResetView: resetServerRuntimeView,
    onReconnect: connectToDaemon,
  });

  void hydrateIcons();
  state.historyEntries = loadHistoryStore();
  wireEvents();
  state.appSettings = await loadSettings();
  renderServerSelector();
  renderStatusAndControls();
  renderHistory();
  window.setInterval(() => {
    renderAutoRestartBadge();
    renderStorageFreshness();
  }, 1000);
  await connectToDaemon();
}

void bootstrap();
