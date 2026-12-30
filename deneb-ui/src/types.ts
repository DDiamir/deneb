export type ServerStatus =
  | "OFFLINE"
  | "STARTING"
  | "ONLINE"
  | "STOPPING"
  | "MAINTENANCE_FTP";

export interface ServerProfile {
  id: string;
  server_name: string;
  host_name?: string;
  primary_url: string;
  secondary_url: string;
  auth_token: string;
  ftp_user: string;
}

export interface AppSettings {
  active_server_id: string;
  servers: ServerProfile[];
}

export interface EndpointProbeResult {
  connected: boolean;
  mode: "PRIMARY" | "SECONDARY" | "NONE";
  base_url: string;
  host: string;
  auth_ok: boolean;
  latency_ms: number | null;
  total_ram_mb: number | null;
  server_jar_present: boolean | null;
  eula_accepted: boolean | null;
  ftp_available: boolean | null;
  host_name?: string | null;
  daemon_port?: number | null;
  instance_id?: string | null;
  error: string | null;
}

export interface ConsoleLine {
  id: number;
  timestamp: string;
  level: string;
  stream: string;
  text: string;
}

export interface MetricsSnapshot {
  timestamp: string;
  host_cpu_percent: number;
  host_ram_total_bytes: number;
  host_ram_used_bytes: number;
  java_pid: number | null;
  java_rss_bytes: number;
  mc_uptime_secs: number;
  host_uptime_secs: number;
  instance_disk_bytes?: number;
  host_disk_total_bytes?: number;
  host_disk_used_bytes?: number;
  storage_updated_at?: string | null;
}

export type EngineType = "vanilla" | "paper" | "fabric" | "forge" | "neoforge";

export type LaunchMode = "jar" | "args_file";

export interface InstalledFabricInfo {
  engine?: EngineType | null;
  jar_name: string | null;
  launch_mode?: LaunchMode;
  args_file?: string | null;
  mc_version: string | null;
  build?: string | null;
  loader_version: string | null;
  launcher_version: string | null;
  selected_java_major?: number;
  selected_java_bin: string;
  selected_java_label: string;
}

export type InstalledSoftwareInfo = InstalledFabricInfo;

export interface FtpInfo {
  active: boolean;
  port: number;
  user: string;
  root_dir?: string;
  relative_dir?: string;
}

export interface BackupItem {
  filename: string;
  size_bytes: number;
  created_at: string;
  is_latest: boolean;
  sha256?: string | null;
}

export interface BackupsListResponse {
  backups: BackupItem[];
  restore_locked: boolean;
  max_backups: number;
}

export interface StatusResponse {
  status: ServerStatus;
  installed_fabric: InstalledFabricInfo;
  metrics: MetricsSnapshot;
  online_players: string[];
  ftp: FtpInfo;
  memory: string;
  total_ram_mb: number;
  server_jar_present: boolean;
  eula_accepted: boolean;
  ftp_available: boolean;
  data_dir: string;
  host_name?: string | null;
  daemon_port?: number;
  instance_id?: string;
  auto_restart_enabled: boolean;
  auto_restart_interval_minutes: number;
  auto_restart_backup: boolean;
  max_backups: number;
  next_auto_restart_at: number | null;
  restore_locked: boolean;
}

export interface DaemonConfigResponse {
  memory: string;
  effective_memory: string;
  total_ram_mb: number;
  data_dir: string;
  backups_dir: string;
  java_8_bin: string;
  java_16_bin: string;
  java_17_bin: string;
  java_21_bin: string;
  java_25_bin: string;
  ftp_user: string;
  auto_restart_enabled: boolean;
  auto_restart_interval_minutes: number;
  auto_restart_backup: boolean;
  max_backups: number;
}

export interface UpdateDaemonConfigRequest {
  memory: string;
  data_dir: string;
  backups_dir: string;
  java_8_bin: string;
  java_16_bin: string;
  java_17_bin: string;
  java_21_bin: string;
  java_25_bin: string;
  ftp_user: string;
  auto_restart_enabled?: boolean;
  auto_restart_interval_minutes?: number;
  auto_restart_backup?: boolean;
  max_backups?: number;
}

export interface JavaRuntimeInfo {
  major: number;
  installed: boolean;
  managed: boolean;
  path: string;
  version: string | null;
  size_bytes: number | null;
  in_use: boolean;
}

export interface JavaRuntimesResponse {
  runtimes: JavaRuntimeInfo[];
}

export type WsEvent =
  | {
      type: "init";
      status: ServerStatus;
      installed_fabric: InstalledFabricInfo;
      metrics: MetricsSnapshot;
      online_players: string[];
      ftp: FtpInfo;
      memory: string;
      total_ram_mb: number;
      server_jar_present: boolean;
      eula_accepted: boolean;
      ftp_available: boolean;
      data_dir: string;
      host_name?: string | null;
      daemon_port?: number;
      instance_id?: string;
      auto_restart_enabled: boolean;
      auto_restart_interval_minutes: number;
      auto_restart_backup: boolean;
      max_backups: number;
      next_auto_restart_at: number | null;
      restore_locked: boolean;
      console_history: ConsoleLine[];
    }
  | {
      type: "console_line";
      line: ConsoleLine;
    }
  | {
      type: "status_changed";
      status: ServerStatus;
      installed_fabric: InstalledFabricInfo;
      ftp: FtpInfo;
      memory: string;
      server_jar_present: boolean;
      eula_accepted: boolean;
      ftp_available: boolean;
      data_dir: string;
      host_name?: string | null;
      daemon_port?: number;
      instance_id?: string;
      auto_restart_enabled: boolean;
      auto_restart_interval_minutes: number;
      auto_restart_backup: boolean;
      max_backups: number;
      next_auto_restart_at: number | null;
      restore_locked: boolean;
    }
  | {
      type: "metrics";
      metrics: MetricsSnapshot;
    }
  | {
      type: "players_updated";
      online_players: string[];
    }
  | {
      type: "pong";
    };

export interface WhitelistEntry {
  uuid: string;
  name: string;
}

export interface OpEntry {
  uuid: string;
  name: string;
  level: number;
  bypassesPlayerLimit: boolean;
}

export interface PlayersOverview {
  online: string[];
  whitelist: WhitelistEntry[];
  ops: OpEntry[];
}

export interface PropertyEntry {
  key: string;
  value: string;
}

export interface ModItem {
  filename: string;
  display_name: string;
  enabled: boolean;
  size_bytes: number;
  modified_at: string | null;
}

export interface PluginItem {
  filename: string;
  display_name: string;
  enabled: boolean;
  size_bytes: number;
  modified_at: string | null;
}

export interface DatapackItem {
  name: string;
  display_name: string;
  kind: "zip" | "directory" | string;
  enabled: boolean;
  size_bytes: number;
  modified_at: string | null;
}

export interface DatapacksListResponse {
  world_name: string;
  datapacks: DatapackItem[];
}

export interface FabricVersionItem {
  version: string;
  stable: boolean;
}

export interface FabricVersionsResponse {
  installed: InstalledFabricInfo;
  game: FabricVersionItem[];
  loader: FabricVersionItem[];
  installer: FabricVersionItem[];
}

export interface FabricUpdateResponse {
  ok: boolean;
  jar_name: string;
  installed: InstalledFabricInfo;
}

export interface SoftwareVersionItem {
  version: string;
  stable: boolean;
  engines: EngineType[];
}

export interface PaperBuildItem {
  build: number;
  channel: string;
  filename: string;
  size_bytes?: number | null;
}

export interface PaperBuildsResponse {
  mc_version: string;
  builds: PaperBuildItem[];
}

export interface EngineBuildItem {
  version: string;
  channel: string;
  full_version?: string | null;
}

export interface EngineBuildsResponse {
  engine: EngineType;
  mc_version: string;
  builds: EngineBuildItem[];
}

export interface SoftwareVersionsResponse {
  installed: InstalledSoftwareInfo;
  versions: SoftwareVersionItem[];
  fabric_loader: FabricVersionItem[];
  fabric_installer: FabricVersionItem[];
  warnings?: string[];
}

export interface SoftwareInstallRequest {
  engine: EngineType;
  mc_version: string;
  build?: string | null;
  loader_version?: string | null;
  installer_version?: string | null;
}

export interface SoftwareInstallResponse {
  ok: boolean;
  engine: EngineType;
  jar_name: string;
  args_file?: string | null;
  installed: InstalledSoftwareInfo;
}

export interface SoftwareUninstallResponse {
  ok: boolean;
  removed_jar: string | null;
  installed: InstalledSoftwareInfo;
}

export interface CreateInstanceResponse {
  instance_number: number;
  port: number;
  auth_token: string;
  data_dir: string;
  backups_dir: string;
}

export type HistoryCategory =
  | "power"
  | "maintenance"
  | "backup"
  | "instance"
  | "config"
  | "players"
  | "fabric"
  | "console";

export type HistoryOutcome = "success" | "info" | "warn" | "error";

export interface HistoryEntry {
  id: string;
  timestamp: string;
  server_id: string;
  server_name: string;
  category: HistoryCategory;
  action: string;
  detail: string;
  outcome: HistoryOutcome;
}
