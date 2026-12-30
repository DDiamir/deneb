use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ServerStatus {
    Offline,
    Starting,
    Online,
    Stopping,
    MaintenanceFtp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsoleLine {
    pub id: u64,
    pub timestamp: DateTime<Utc>,
    pub level: String,
    pub stream: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MetricsSnapshot {
    pub timestamp: DateTime<Utc>,
    pub host_cpu_percent: f32,
    pub host_ram_total_bytes: u64,
    pub host_ram_used_bytes: u64,
    pub java_pid: Option<u32>,
    pub java_rss_bytes: u64,
    pub mc_uptime_secs: u64,
    pub host_uptime_secs: u64,
    #[serde(default)]
    pub instance_disk_bytes: u64,
    #[serde(default)]
    pub host_disk_total_bytes: u64,
    #[serde(default)]
    pub host_disk_used_bytes: u64,
    #[serde(default)]
    pub storage_updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineType {
    Vanilla,
    Paper,
    Fabric,
    Forge,
    NeoForge,
}

impl EngineType {
    pub fn display_name(self) -> &'static str {
        match self {
            EngineType::Vanilla => "Vanilla",
            EngineType::Paper => "Paper",
            EngineType::Fabric => "Fabric",
            EngineType::Forge => "Forge",
            EngineType::NeoForge => "NeoForge",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchMode {
    #[default]
    Jar,
    ArgsFile,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EngineManifest {
    pub engine: EngineType,
    pub mc_version: String,
    #[serde(default)]
    pub build: Option<String>,
    #[serde(default)]
    pub jar_filename: String,
    #[serde(default)]
    pub launch_mode: LaunchMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args_file: Option<String>,
    pub java_major: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launcher_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledFabricInfo {
    #[serde(default)]
    pub engine: Option<EngineType>,
    pub jar_name: Option<String>,
    #[serde(default)]
    pub launch_mode: LaunchMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args_file: Option<String>,
    pub mc_version: Option<String>,
    #[serde(default)]
    pub build: Option<String>,
    pub loader_version: Option<String>,
    pub launcher_version: Option<String>,
    #[serde(default)]
    pub selected_java_major: u8,
    pub selected_java_bin: String,
    pub selected_java_label: String,
}

impl InstalledFabricInfo {
    pub fn is_installed(&self) -> bool {
        self.jar_name.is_some() || self.args_file.is_some()
    }
}

pub type InstalledSoftwareInfo = InstalledFabricInfo;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoftwareVersionItem {
    pub version: String,
    pub stable: bool,
    pub engines: Vec<EngineType>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoaderVersionItem {
    pub version: String,
    pub stable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoftwareVersionsResponse {
    pub installed: InstalledSoftwareInfo,
    pub versions: Vec<SoftwareVersionItem>,
    pub fabric_loader: Vec<LoaderVersionItem>,
    pub fabric_installer: Vec<LoaderVersionItem>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperBuildItem {
    pub build: u64,
    pub channel: String,
    pub filename: String,
    #[serde(default)]
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaperBuildsResponse {
    pub mc_version: String,
    pub builds: Vec<PaperBuildItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineBuildItem {
    pub version: String,
    pub channel: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineBuildsResponse {
    pub engine: EngineType,
    pub mc_version: String,
    pub builds: Vec<EngineBuildItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoftwareInstallRequest {
    pub engine: EngineType,
    pub mc_version: String,
    #[serde(default)]
    pub build: Option<String>,
    #[serde(default)]
    pub loader_version: Option<String>,
    #[serde(default)]
    pub installer_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoftwareInstallResponse {
    pub ok: bool,
    pub engine: EngineType,
    pub jar_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args_file: Option<String>,
    pub installed: InstalledSoftwareInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoftwareUninstallResponse {
    pub ok: bool,
    pub removed_jar: Option<String>,
    pub installed: InstalledSoftwareInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FtpInfo {
    pub active: bool,
    pub port: u16,
    pub user: String,
    pub root_dir: String,
    pub relative_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupItem {
    pub filename: String,
    pub size_bytes: u64,
    pub created_at: DateTime<Utc>,
    pub is_latest: bool,
    #[serde(default)]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupsListResponse {
    pub backups: Vec<BackupItem>,
    pub restore_locked: bool,
    pub max_backups: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusResponse {
    pub status: ServerStatus,
    pub installed_fabric: InstalledFabricInfo,
    pub metrics: MetricsSnapshot,
    pub online_players: Vec<String>,
    pub ftp: FtpInfo,
    pub memory: String,
    pub total_ram_mb: u64,
    pub server_jar_present: bool,
    pub eula_accepted: bool,
    pub ftp_available: bool,
    pub data_dir: String,
    #[serde(default)]
    pub host_name: Option<String>,
    #[serde(default)]
    pub daemon_port: u16,
    #[serde(default)]
    pub instance_id: String,
    pub auto_restart_enabled: bool,
    pub auto_restart_interval_minutes: u64,
    pub auto_restart_backup: bool,
    pub max_backups: usize,
    pub next_auto_restart_at: Option<u64>,
    pub restore_locked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonConfigResponse {
    pub memory: String,
    pub effective_memory: String,
    pub total_ram_mb: u64,
    pub data_dir: String,
    pub backups_dir: String,
    pub java_8_bin: String,
    pub java_16_bin: String,
    pub java_17_bin: String,
    pub java_21_bin: String,
    pub java_25_bin: String,
    pub ftp_user: String,
    pub auto_restart_enabled: bool,
    pub auto_restart_interval_minutes: u64,
    pub auto_restart_backup: bool,
    pub max_backups: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateDaemonConfigRequest {
    pub memory: String,
    pub data_dir: String,
    pub backups_dir: String,
    #[serde(default, alias = "java8_path")]
    pub java_8_bin: Option<String>,
    #[serde(default, alias = "java16_path")]
    pub java_16_bin: Option<String>,
    #[serde(alias = "java17_path")]
    pub java_17_bin: String,
    #[serde(alias = "java21_path")]
    pub java_21_bin: String,
    #[serde(default, alias = "java25_path")]
    pub java_25_bin: Option<String>,
    pub ftp_user: String,
    #[serde(default)]
    pub auto_restart_enabled: Option<bool>,
    #[serde(default)]
    pub auto_restart_interval_minutes: Option<u64>,
    #[serde(default)]
    pub auto_restart_backup: Option<bool>,
    #[serde(default)]
    pub max_backups: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateInstanceRequest {
    #[serde(default)]
    pub server_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateInstanceResponse {
    pub instance_number: u32,
    pub port: u16,
    pub auth_token: String,
    pub data_dir: String,
    pub backups_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JavaRuntimeInfo {
    pub major: u8,
    pub installed: bool,
    pub managed: bool,
    pub path: String,
    pub version: Option<String>,
    pub size_bytes: Option<u64>,
    pub in_use: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JavaRuntimesResponse {
    pub runtimes: Vec<JavaRuntimeInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginItem {
    pub filename: String,
    pub display_name: String,
    pub enabled: bool,
    pub size_bytes: u64,
    pub modified_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsEvent {
    Init {
        status: ServerStatus,
        installed_fabric: InstalledFabricInfo,
        metrics: MetricsSnapshot,
        online_players: Vec<String>,
        ftp: FtpInfo,
        memory: String,
        total_ram_mb: u64,
        server_jar_present: bool,
        eula_accepted: bool,
        ftp_available: bool,
        data_dir: String,
        #[serde(default)]
        host_name: Option<String>,
        #[serde(default)]
        daemon_port: u16,
        #[serde(default)]
        instance_id: String,
        auto_restart_enabled: bool,
        auto_restart_interval_minutes: u64,
        auto_restart_backup: bool,
        max_backups: usize,
        next_auto_restart_at: Option<u64>,
        restore_locked: bool,
        console_history: Vec<ConsoleLine>,
    },
    ConsoleLine {
        line: ConsoleLine,
    },
    StatusChanged {
        status: ServerStatus,
        installed_fabric: InstalledFabricInfo,
        ftp: FtpInfo,
        memory: String,
        server_jar_present: bool,
        eula_accepted: bool,
        ftp_available: bool,
        data_dir: String,
        #[serde(default)]
        host_name: Option<String>,
        #[serde(default)]
        daemon_port: u16,
        #[serde(default)]
        instance_id: String,
        auto_restart_enabled: bool,
        auto_restart_interval_minutes: u64,
        auto_restart_backup: bool,
        max_backups: usize,
        next_auto_restart_at: Option<u64>,
        restore_locked: bool,
    },
    Metrics {
        metrics: MetricsSnapshot,
    },
    PlayersUpdated {
        online_players: Vec<String>,
    },
    Pong,
}
