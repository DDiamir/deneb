import type { DaemonClient } from "./api";
import type {
  AppSettings,
  BackupItem,
  ConsoleLine,
  DaemonConfigResponse,
  DatapackItem,
  EndpointProbeResult,
  EngineBuildItem,
  FabricVersionsResponse,
  FtpInfo,
  HistoryEntry,
  InstalledFabricInfo,
  JavaRuntimeInfo,
  MetricsSnapshot,
  ModItem,
  PaperBuildItem,
  PlayersOverview,
  PluginItem,
  PropertyEntry,
  ServerProfile,
  ServerStatus,
  SoftwareVersionsResponse,
} from "./types";

export interface AppState {
  appSettings: AppSettings;
  connection: EndpointProbeResult | null;
  client: DaemonClient | null;
  ws: WebSocket | null;
  reconnectTimer: number | null;
  reconnectAttempt: number;
  connectSeq: number;
  wsPingTimer: number | null;
  wsPingSentAt: number | null;
  linkLatencyMs: number | null;
  linkRouteLabel: string | null;
  linkDisconnectCause: "network" | "service" | "auth" | null;
  linkLastError: string | null;
  status: ServerStatus;
  installedFabric: InstalledFabricInfo | null;
  ftp: FtpInfo;
  memory: string;
  totalRamMb: number;
  serverJarPresent: boolean;
  eulaAccepted: boolean;
  ftpAvailable: boolean;
  dataDir: string;
  hostName: string | null;
  daemonPort: number | null;
  instanceId: string | null;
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
  plugins: PluginItem[];
  datapacks: DatapackItem[];
  datapacksWorldName: string;
  properties: PropertyEntry[];
  propertiesDirty: boolean;
  fabricVersions: FabricVersionsResponse | null;
  softwareVersions: SoftwareVersionsResponse | null;
  paperBuildsCache: Record<string, PaperBuildItem[]>;
  forgeBuildsCache: Record<string, EngineBuildItem[]>;
  neoforgeBuildsCache: Record<string, EngineBuildItem[]>;
  daemonConfig: DaemonConfigResponse | null;
  javaRuntimes: JavaRuntimeInfo[];
  javaBusyMajor: number | null;
  busyAction: boolean;
  settingsMode: "edit" | "add";
  addServerMode: "instance" | "external";
  creatingInstance: boolean;
  activeTab: string;
  consoleLevels: { INFO: boolean; WARN: boolean; ERROR: boolean };
  consoleHideNoise: boolean;
  historyEntries: HistoryEntry[];
  lastObservedStatus: ServerStatus | null;
  latestMetrics: MetricsSnapshot | null;
}

export const state: AppState = {
  appSettings: {
    active_server_id: "",
    servers: [],
  },
  connection: null,
  client: null,
  ws: null,
  reconnectTimer: null,
  reconnectAttempt: 0,
  connectSeq: 0,
  wsPingTimer: null,
  wsPingSentAt: null,
  linkLatencyMs: null,
  linkRouteLabel: null,
  linkDisconnectCause: null,
  linkLastError: null,
  status: "OFFLINE",
  installedFabric: null,
  ftp: { active: false, port: 21, user: "", root_dir: "", relative_dir: "" },
  memory: "auto",
  totalRamMb: 0,
  serverJarPresent: true,
  eulaAccepted: true,
  ftpAvailable: true,
  dataDir: "",
  hostName: null,
  daemonPort: null,
  instanceId: null,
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
  plugins: [],
  datapacks: [],
  datapacksWorldName: "world",
  properties: [],
  propertiesDirty: false,
  fabricVersions: null,
  softwareVersions: null,
  paperBuildsCache: {},
  forgeBuildsCache: {},
  neoforgeBuildsCache: {},
  daemonConfig: null,
  javaRuntimes: [],
  javaBusyMajor: null,
  busyAction: false,
  settingsMode: "edit",
  addServerMode: "instance",
  creatingInstance: false,
  activeTab: "overview",
  consoleLevels: { INFO: true, WARN: true, ERROR: true },
  consoleHideNoise: false,
  historyEntries: [],
  lastObservedStatus: null,
  latestMetrics: null,
};

export const MAX_RENDERED_LINES = 600;
export const RECONNECT_BACKOFF_MS = [3000, 5000, 10000, 30000] as const;
export const HISTORY_STORAGE_KEY = "deneb_ui_history_v1";
export const MAX_HISTORY_PER_SERVER = 500;
export const MAX_HISTORY_TOTAL = 2000;

export const CONSOLE_NOISE_PATTERNS: RegExp[] = [
  /Can't keep up!/i,
  /moved wrongly!/i,
  /moved too quickly!/i,
  /Fetching packet for removed entity/i,
  /Mismatch in destroy block pos/i,
  /Ignoring unknown attribute/i,
  /Keeping entity .* that already exists/i,
  /lost connection:\s*Disconnected/i,
  /HandleDisconnection/i,
];

export function getActiveProfile(): ServerProfile | null {
  if (state.appSettings.servers.length === 0) return null;
  return (
    state.appSettings.servers.find((s) => s.id === state.appSettings.active_server_id) ??
    state.appSettings.servers[0]
  );
}
