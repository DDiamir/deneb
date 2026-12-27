import "./styles.css";
import { DaemonClient, detectBestEndpoint, loadSettings } from "./api";
import {
  renderAutoRestartBadge,
  renderAutoRestartTab,
  renderBackupsPanel,
  wireBackupsAndAutoRestartEvents,
} from "./backups";
import { appendConsoleLine, renderConsoleFull, wireConsoleEvents } from "./console";
import { loadFabricVersions, wireFabricEvents } from "./fabric";
import { loadHistoryStore, recordHistory, renderHistory, wireHistoryEvents } from "./history";
import { hydrateIcons } from "./icons";
import { renderMods, renderProperties, wireModsAndPropertiesEvents } from "./mods";
import {
  renderConnectionBadge,
  renderMetrics,
  renderStatusAndControls,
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

  if (target === "history") {
    renderHistory();
  } else if (target === "players" && state.client) {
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
  state.lastObservedStatus = null;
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
    renderConnectionBadge("disconnected");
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
    renderConnectionBadge("disconnected");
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

  if (!probe.auth_ok) {
    state.client = null;
    renderConnectionBadge(badgeMode, probe.latency_ms);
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

  state.reconnectAttempt = 0;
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
    const res = await state.client.createWsTicket();
    ticket = res.ticket;
  } catch {
    if (seq !== state.connectSeq) return;
    renderConnectionBadge("disconnected");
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
    state.ws = null;
    renderConnectionBadge("disconnected");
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

function wireEvents(): void {
  document.querySelectorAll<HTMLButtonElement>(".tab-btn").forEach((btn) => {
    btn.addEventListener("click", () => switchMainTab(btn.dataset.tab!));
  });
  $("btn-goto-fabric").addEventListener("click", () => switchMainTab("fabric"));

  wireConfirmModal();
  wireOverviewAndPowerEvents(switchMainTab);
  wireHistoryEvents();
  wireSettingsEvents();
  wireBackupsAndAutoRestartEvents();
  wireConsoleEvents();
  wirePlayersEvents();
  wireModsAndPropertiesEvents();
  wireFabricEvents();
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
  window.setInterval(renderAutoRestartBadge, 1000);
  await connectToDaemon();
}

void bootstrap();
