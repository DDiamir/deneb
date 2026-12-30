use anyhow::{bail, Context, Result};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use sysinfo::{MemoryRefreshKind, RefreshKind, System};

pub const MIN_MEMORY_MB: u64 = 2048;
pub const MIN_AUTO_RESTART_MINUTES: u64 = 2;
pub const MAX_AUTO_RESTART_MINUTES: u64 = 525_600; // 1 year
pub const DEFAULT_AUTO_RESTART_MINUTES: u64 = 360; // 6 horas
pub const MIN_MAX_BACKUPS: usize = 1;
pub const DEFAULT_MAX_BACKUPS: usize = 2;
pub const MAX_MAX_BACKUPS: usize = 50;
pub const SUPPORTED_JAVA_MAJORS: [u8; 5] = [8, 16, 17, 21, 25];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub server: ServerConfig,
    pub minecraft: MinecraftConfig,
    #[serde(default)]
    pub ftp: FtpConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    #[serde(default = "default_bind_host")]
    pub bind_host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_name: Option<String>,
    pub auth_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MinecraftConfig {
    #[serde(default = "default_data_dir")]
    pub data_dir: PathBuf,
    #[serde(default = "default_backups_dir")]
    pub backups_dir: PathBuf,
    #[serde(default = "default_java_8", alias = "java8_path")]
    pub java_8_bin: PathBuf,
    #[serde(default = "default_java_16", alias = "java16_path")]
    pub java_16_bin: PathBuf,
    #[serde(default = "default_java_17", alias = "java17_path")]
    pub java_17_bin: PathBuf,
    #[serde(default = "default_java_21", alias = "java21_path")]
    pub java_21_bin: PathBuf,
    #[serde(default = "default_java_25", alias = "java25_path")]
    pub java_25_bin: PathBuf,
    #[serde(default = "default_memory")]
    pub memory: String,
    #[serde(default = "default_stop_timeout")]
    pub stop_timeout_secs: u64,
    #[serde(default)]
    pub auto_restart_enabled: bool,
    #[serde(default = "default_auto_restart_interval_minutes")]
    pub auto_restart_interval_minutes: u64,
    #[serde(default)]
    pub auto_restart_backup: bool,
    #[serde(default = "default_max_backups")]
    pub max_backups: usize,
    #[serde(default = "default_jvm_args")]
    pub jvm_args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FtpConfig {
    #[serde(default = "default_ftp_service")]
    pub service_name: String,
    #[serde(default = "default_systemctl_bin")]
    pub systemctl_bin: PathBuf,
    #[serde(default = "default_ftp_port")]
    pub ftp_port: u16,
    #[serde(default = "default_ftp_user")]
    pub ftp_user: String,
}

impl Default for FtpConfig {
    fn default() -> Self {
        Self {
            service_name: default_ftp_service(),
            systemctl_bin: default_systemctl_bin(),
            ftp_port: default_ftp_port(),
            ftp_user: default_ftp_user(),
        }
    }
}

fn default_bind_host() -> String {
    "0.0.0.0".to_string()
}

fn default_port() -> u16 {
    8765
}

pub fn expand_tilde(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if raw == "~" {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home);
        }
    } else if let Some(rest) = raw.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    path.to_path_buf()
}

pub fn relative_to_home(path: &Path) -> String {
    if let Ok(home) = std::env::var("HOME") {
        let home_path = Path::new(&home);
        if let Ok(rel) = path.strip_prefix(home_path) {
            let s = rel.display().to_string();
            if !s.is_empty() {
                return s;
            }
        }
    }
    path.display().to_string()
}

fn default_data_dir() -> PathBuf {
    expand_tilde(Path::new("~/deneb/server"))
}

fn default_backups_dir() -> PathBuf {
    expand_tilde(Path::new("~/deneb/backups"))
}

pub fn managed_java_base_dir() -> PathBuf {
    expand_tilde(Path::new("~/.local/share/deneb/java"))
}

pub fn managed_java_dir(major: u8) -> PathBuf {
    managed_java_base_dir().join(format!("temurin-{}-jre", major))
}

pub fn managed_java_bin(major: u8) -> PathBuf {
    managed_java_dir(major).join("bin").join("java")
}

pub fn system_java_bin(major: u8) -> PathBuf {
    PathBuf::from(format!("/opt/temurin-{}-jre/bin/java", major))
}

pub fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        return meta.permissions().mode() & 0o111 != 0;
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn default_java_8() -> PathBuf {
    managed_java_bin(8)
}

fn default_java_16() -> PathBuf {
    managed_java_bin(16)
}

fn default_java_17() -> PathBuf {
    managed_java_bin(17)
}

fn default_java_21() -> PathBuf {
    managed_java_bin(21)
}

fn default_java_25() -> PathBuf {
    managed_java_bin(25)
}

impl MinecraftConfig {
    pub fn java_bin_for_major(&self, major: u8) -> &Path {
        match major {
            8 => self.java_8_bin.as_path(),
            16 => self.java_16_bin.as_path(),
            17 => self.java_17_bin.as_path(),
            21 => self.java_21_bin.as_path(),
            25 => self.java_25_bin.as_path(),
            _ => self.java_21_bin.as_path(),
        }
    }

    pub fn set_java_bin_for_major(&mut self, major: u8, path: PathBuf) {
        match major {
            8 => self.java_8_bin = path,
            16 => self.java_16_bin = path,
            17 => self.java_17_bin = path,
            21 => self.java_21_bin = path,
            25 => self.java_25_bin = path,
            _ => self.java_21_bin = path,
        }
    }

    pub fn resolve_java_bin_with(
        &self,
        major: u8,
        managed_bin: &Path,
        system_bin: &Path,
    ) -> PathBuf {
        let configured = self.java_bin_for_major(major);
        if is_executable_file(configured) {
            return configured.to_path_buf();
        }
        if is_executable_file(managed_bin) {
            return managed_bin.to_path_buf();
        }
        if is_executable_file(system_bin) {
            return system_bin.to_path_buf();
        }
        configured.to_path_buf()
    }

    pub fn resolve_java_bin(&self, major: u8) -> PathBuf {
        self.resolve_java_bin_with(major, &managed_java_bin(major), &system_java_bin(major))
    }
}

fn default_memory() -> String {
    "auto".to_string()
}

fn default_stop_timeout() -> u64 {
    45
}

fn default_auto_restart_interval_minutes() -> u64 {
    DEFAULT_AUTO_RESTART_MINUTES
}

fn default_max_backups() -> usize {
    DEFAULT_MAX_BACKUPS
}

fn default_ftp_service() -> String {
    "vsftpd".to_string()
}

fn default_systemctl_bin() -> PathBuf {
    PathBuf::from("/usr/bin/systemctl")
}

fn default_ftp_port() -> u16 {
    21
}

fn default_ftp_user() -> String {
    std::env::var("USER")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "minecraft".to_string())
}

pub fn default_jvm_args() -> Vec<String> {
    [
        "-XX:+UseG1GC",
        "-XX:+ParallelRefProcEnabled",
        "-XX:MaxGCPauseMillis=200",
        "-XX:+UnlockExperimentalVMOptions",
        "-XX:+DisableExplicitGC",
        "-XX:G1NewSizePercent=30",
        "-XX:G1MaxNewSizePercent=40",
        "-XX:G1HeapRegionSize=8M",
        "-XX:G1ReservePercent=20",
        "-XX:G1HeapWastePercent=5",
        "-XX:G1MixedGCCountTarget=4",
        "-XX:InitiatingHeapOccupancyPercent=15",
        "-XX:G1MixedGCLiveThresholdPercent=90",
        "-XX:G1RSetUpdatingPauseTimePercent=5",
        "-XX:SurvivorRatio=32",
        "-XX:+PerfDisableSharedMem",
        "-XX:MaxTenuringThreshold=1",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// Resolves the machine hostname, preferring an explicit non-empty config override
/// and otherwise falling back to the OS hostname.
pub fn resolve_host_name(configured: Option<&str>) -> Option<String> {
    if let Some(raw) = configured {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    System::host_name().and_then(|raw| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

/// Sanitizes a server display name into a filesystem/shell-safe `<Name>-Deneb`
/// directory name while preserving original ASCII letter casing.
pub fn sanitize_instance_dir_name(server_name: &str) -> String {
    let mut sanitized = String::with_capacity(server_name.len() + 6);
    for ch in server_name.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            sanitized.push(ch);
        } else if !sanitized.ends_with('-') {
            sanitized.push('-');
        }
    }

    let mut prefix = sanitized.trim_matches('-');
    if prefix.len() > 6 && prefix[prefix.len() - 6..].eq_ignore_ascii_case("-deneb") {
        let stripped = prefix[..prefix.len() - 6].trim_end_matches('-');
        if stripped.chars().any(|c| c.is_ascii_alphanumeric()) {
            prefix = stripped;
        }
    }

    if prefix.len() > 64 {
        prefix = prefix[..64].trim_end_matches('-');
    }

    if !prefix.chars().any(|c| c.is_ascii_alphanumeric()) {
        prefix = "deneb";
    }

    format!("{}-Deneb", prefix)
}

/// Resolves a collision-free instance directory name by appending `-2`, `-3`, ...
/// when `base_name` is already in use.
pub fn resolve_unique_instance_dir_name<F>(base_name: &str, is_free: F) -> String
where
    F: Fn(&str) -> bool,
{
    if is_free(base_name) {
        return base_name.to_string();
    }

    let mut suffix: u32 = 2;
    loop {
        let candidate = format!("{}-{}", base_name, suffix);
        if is_free(&candidate) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

/// Derives a stable instance identifier (e.g. `deneb`, `deneb_2`, `Zurvival-Deneb`)
/// from `data_dir` when it matches a Deneb naming convention, or otherwise from the
/// config file name.
pub fn derive_instance_id(config_path: &Path, data_dir: &Path) -> String {
    let dir_label = if data_dir.file_name() == Some(std::ffi::OsStr::new("server")) {
        data_dir
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
    } else {
        data_dir.file_name().and_then(|s| s.to_str())
    };

    if let Some(label) = dir_label {
        if !label.is_empty()
            && (label.contains("-Deneb") || label == "deneb" || label.starts_with("deneb_"))
        {
            return label.to_string();
        }
    }

    if let Some(stem) = config_path.file_stem().and_then(|s| s.to_str()) {
        if stem == "config" {
            return "deneb".to_string();
        }
        if let Some(suffix) = stem.strip_prefix("config_") {
            if !suffix.is_empty() {
                return format!("deneb_{}", suffix);
            }
        }
    }

    if let Some(label) = dir_label {
        if !label.is_empty() {
            return label.to_string();
        }
    }

    "deneb".to_string()
}

/// Returns total physical host memory in MiB.
pub fn host_total_ram_mb() -> u64 {
    let sys = System::new_with_specifics(
        RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
    );
    let total_bytes = sys.total_memory();
    total_bytes / (1024 * 1024)
}

/// Computes ~70% of host physical RAM in MiB, clamped to at least 2048M.
pub fn calculate_auto_memory_mb(total_ram_mb: u64) -> u64 {
    let seventy_pct = ((total_ram_mb as f64) * 0.70).floor() as u64;
    let rounded = if seventy_pct >= MIN_MEMORY_MB {
        (seventy_pct / 256) * 256
    } else {
        seventy_pct
    };
    rounded.max(MIN_MEMORY_MB)
}

/// Resolves the effective JVM `-Xmx` value for a given config string and host RAM.
pub fn resolve_effective_memory(configured: &str, total_ram_mb: u64) -> String {
    let trimmed = configured.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        format!("{}M", calculate_auto_memory_mb(total_ram_mb))
    } else {
        trimmed.to_string()
    }
}

/// Validates and normalizes a memory setting (`auto`, `4G`, `4096M`, etc.) ensuring >= 2048M.
pub fn validate_memory_setting(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Ok("auto".to_string());
    }

    let (num_part, suffix) = trimmed.split_at(trimmed.len().saturating_sub(1));
    let value: u64 = num_part
        .parse()
        .map_err(|_| anyhow::anyhow!("Invalid memory format '{}'. Use values like 'auto', '4G', '8G', or '4096M'.", raw))?;

    let (mb, norm_suffix) = match suffix {
        "M" | "m" => (value, 'M'),
        "G" | "g" => (value.saturating_mul(1024), 'G'),
        _ => bail!(
            "Invalid memory suffix in '{}'. Use 'M' or 'G' (e.g. '4096M', '8G') or 'auto'.",
            raw
        ),
    };

    if mb < MIN_MEMORY_MB {
        bail!(
            "Maximum memory (-Xmx) must be at least {}M (2G) to be compatible with -Xms2G.",
            MIN_MEMORY_MB
        );
    }

    Ok(format!("{}{}", value, norm_suffix))
}

/// Validates auto-restart interval settings.
/// When enabled, the interval must be at least 2 minutes.
pub fn validate_auto_restart(enabled: bool, interval_minutes: u64) -> Result<u64> {
    if enabled {
        if interval_minutes < MIN_AUTO_RESTART_MINUTES {
            bail!(
                "Auto-restart interval must be at least {} minutes when enabled.",
                MIN_AUTO_RESTART_MINUTES
            );
        }
        if interval_minutes > MAX_AUTO_RESTART_MINUTES {
            bail!(
                "Auto-restart interval cannot exceed {} minutes.",
                MAX_AUTO_RESTART_MINUTES
            );
        }
        Ok(interval_minutes)
    } else if interval_minutes == 0 {
        Ok(DEFAULT_AUTO_RESTART_MINUTES)
    } else {
        Ok(interval_minutes.min(MAX_AUTO_RESTART_MINUTES))
    }
}

/// Computes the Unix timestamp (seconds) of the next scheduled restart given a base timestamp and interval in minutes.
pub fn compute_next_restart_timestamp(now_unix_secs: u64, interval_minutes: u64) -> u64 {
    now_unix_secs.saturating_add(interval_minutes.saturating_mul(60))
}

/// Validates maximum retained backups setting (between 1 and 50).
pub fn validate_max_backups(value: usize) -> Result<usize> {
    if !(MIN_MAX_BACKUPS..=MAX_MAX_BACKUPS).contains(&value) {
        bail!(
            "max_backups must be between {} and {}.",
            MIN_MAX_BACKUPS,
            MAX_MAX_BACKUPS
        );
    }
    Ok(value)
}

/// Generates a cryptographically random 48-character hex authentication token.
pub fn generate_auth_token() -> String {
    let mut bytes = [0u8; 24];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

impl AppConfig {
    pub fn default_with_generated_token() -> Self {
        let token = generate_auth_token();

        Self {
            server: ServerConfig {
                bind_host: default_bind_host(),
                port: default_port(),
                host_name: None,
                auth_token: token,
            },
            minecraft: MinecraftConfig {
                data_dir: default_data_dir(),
                backups_dir: default_backups_dir(),
                java_8_bin: default_java_8(),
                java_16_bin: default_java_16(),
                java_17_bin: default_java_17(),
                java_21_bin: default_java_21(),
                java_25_bin: default_java_25(),
                memory: default_memory(),
                stop_timeout_secs: default_stop_timeout(),
                auto_restart_enabled: false,
                auto_restart_interval_minutes: default_auto_restart_interval_minutes(),
                auto_restart_backup: false,
                max_backups: default_max_backups(),
                jvm_args: default_jvm_args(),
            },
            ftp: FtpConfig::default(),
        }
    }

    pub fn expand_paths(&mut self) {
        self.minecraft.data_dir = expand_tilde(&self.minecraft.data_dir);
        self.minecraft.backups_dir = expand_tilde(&self.minecraft.backups_dir);
        self.minecraft.java_8_bin = expand_tilde(&self.minecraft.java_8_bin);
        self.minecraft.java_16_bin = expand_tilde(&self.minecraft.java_16_bin);
        self.minecraft.java_17_bin = expand_tilde(&self.minecraft.java_17_bin);
        self.minecraft.java_21_bin = expand_tilde(&self.minecraft.java_21_bin);
        self.minecraft.java_25_bin = expand_tilde(&self.minecraft.java_25_bin);
        self.ftp.systemctl_bin = expand_tilde(&self.ftp.systemctl_bin);
    }

    pub fn ensure_directories(&self) -> Result<()> {
        fs::create_dir_all(&self.minecraft.data_dir).with_context(|| {
            format!(
                "Failed to create data directory {}",
                self.minecraft.data_dir.display()
            )
        })?;
        let mods_dir = self.minecraft.data_dir.join("mods");
        fs::create_dir_all(&mods_dir).with_context(|| {
            format!("Failed to create mods directory {}", mods_dir.display())
        })?;
        fs::create_dir_all(&self.minecraft.backups_dir).with_context(|| {
            format!(
                "Failed to create backups directory {}",
                self.minecraft.backups_dir.display()
            )
        })?;
        Ok(())
    }

    pub fn effective_memory(&self) -> String {
        resolve_effective_memory(&self.minecraft.memory, host_total_ram_mb())
    }

    pub fn resolve_config_path(cli_path: Option<&Path>) -> PathBuf {
        if let Some(p) = cli_path {
            return expand_tilde(p);
        }
        if let Ok(env_path) = std::env::var("DENEB_CONFIG") {
            let trimmed = env_path.trim();
            if !trimmed.is_empty() {
                return expand_tilde(Path::new(trimmed));
            }
        }
        let local = PathBuf::from("config.toml");
        if local.exists() {
            return local;
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".config")
                .join("deneb-daemon")
                .join("config.toml");
        }
        local
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).with_context(|| {
                    format!("Failed to create directory {}", parent.display())
                })?;
            }
        }

        let serialized = toml::to_string_pretty(self)?;
        let tmp_name = format!(
            ".{}.tmp",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("config.toml")
        );
        let tmp_path = path.with_file_name(tmp_name);
        {
            use std::io::Write;
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts
                .open(&tmp_path)
                .with_context(|| format!("Failed to create {}", tmp_path.display()))?;
            file.write_all(serialized.as_bytes())
                .with_context(|| format!("Failed to write {}", tmp_path.display()))?;
            file.sync_all()
                .with_context(|| format!("Failed to sync {}", tmp_path.display()))?;
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))
                .with_context(|| format!("Failed to set 0600 permissions on {}", tmp_path.display()))?;
        }

        fs::rename(&tmp_path, path)
            .with_context(|| format!("Failed to replace {}", path.display()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                .with_context(|| format!("Failed to set 0600 permissions on {}", path.display()))?;
        }

        Ok(())
    }

    pub fn load_or_create(path: &Path) -> Result<(Self, bool)> {
        if path.exists() {
            let content = fs::read_to_string(path)
                .with_context(|| format!("Failed to read {}", path.display()))?;
            let mut cfg: AppConfig = toml::from_str(&content)
                .with_context(|| format!("Invalid TOML syntax in {}", path.display()))?;
            cfg.expand_paths();
            Ok((cfg, false))
        } else {
            let mut cfg = Self::default_with_generated_token();
            cfg.expand_paths();
            cfg.save_to(path)?;
            Ok((cfg, true))
        }
    }
}

/// Constant-time token comparison to avoid timing side-channels.
pub fn verify_token(expected: &str, provided: &str) -> bool {
    let a = expected.as_bytes();
    let b = provided.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_auto_memory_calculation() {
        // 16 GiB host -> ~70% = 11468 MB -> rounded down to 256M multiple = 11264M
        assert_eq!(calculate_auto_memory_mb(16384), 11264);
        // Very small host -> clamped to 2048M
        assert_eq!(calculate_auto_memory_mb(2048), 2048);
        assert_eq!(calculate_auto_memory_mb(1024), 2048);
        assert_eq!(resolve_effective_memory("auto", 16384), "11264M");
        assert_eq!(resolve_effective_memory("", 16384), "11264M");
        assert_eq!(resolve_effective_memory("8G", 16384), "8G");
    }

    #[test]
    fn test_validate_memory_setting() {
        assert_eq!(validate_memory_setting("auto").unwrap(), "auto");
        assert_eq!(validate_memory_setting("AUTO").unwrap(), "auto");
        assert_eq!(validate_memory_setting("8g").unwrap(), "8G");
        assert_eq!(validate_memory_setting("4096m").unwrap(), "4096M");
        assert!(validate_memory_setting("1G").is_err());
        assert!(validate_memory_setting("1024M").is_err());
        assert!(validate_memory_setting("invalid").is_err());
    }

    #[test]
    fn test_expand_tilde() {
        let expanded = expand_tilde(Path::new("~/deneb/server"));
        if let Ok(home) = std::env::var("HOME") {
            assert_eq!(expanded, PathBuf::from(home).join("deneb/server"));
        }
        assert_eq!(
            expand_tilde(Path::new("/opt/temurin-21-jre/bin/java")),
            PathBuf::from("/opt/temurin-21-jre/bin/java")
        );
    }

    #[test]
    fn test_validate_auto_restart() {
        assert_eq!(validate_auto_restart(true, 2).unwrap(), 2);
        assert_eq!(validate_auto_restart(true, 360).unwrap(), 360);
        assert!(validate_auto_restart(true, 0).is_err());
        assert!(validate_auto_restart(true, 1).is_err());
        assert!(validate_auto_restart(true, MAX_AUTO_RESTART_MINUTES + 1).is_err());
        assert_eq!(
            validate_auto_restart(false, 0).unwrap(),
            DEFAULT_AUTO_RESTART_MINUTES
        );
        assert_eq!(validate_auto_restart(false, 120).unwrap(), 120);
    }

    #[test]
    fn test_compute_next_restart_timestamp() {
        assert_eq!(compute_next_restart_timestamp(1_700_000_000, 2), 1_700_000_120);
        assert_eq!(
            compute_next_restart_timestamp(1_700_000_000, 360),
            1_700_021_600
        );
    }

    #[test]
    fn test_legacy_config_defaults_auto_restart() {
        let legacy_toml = r#"
[server]
bind_host = "0.0.0.0"
port = 8765
auth_token = "test_token"

[minecraft]
data_dir = "~/deneb/server"
backups_dir = "~/deneb/backups"
"#;
        let cfg: AppConfig = toml::from_str(legacy_toml).expect("legacy toml should parse");
        assert!(!cfg.minecraft.auto_restart_enabled);
        assert_eq!(cfg.minecraft.auto_restart_interval_minutes, 360);
        assert!(!cfg.minecraft.auto_restart_backup);
        assert_eq!(cfg.minecraft.max_backups, 2);
        assert_eq!(cfg.minecraft.java_8_bin, managed_java_bin(8));
        assert_eq!(cfg.minecraft.java_16_bin, managed_java_bin(16));
        assert_eq!(cfg.minecraft.java_17_bin, managed_java_bin(17));
        assert_eq!(cfg.minecraft.java_21_bin, managed_java_bin(21));
        assert_eq!(cfg.minecraft.java_25_bin, managed_java_bin(25));
    }

    #[test]
    fn test_existing_opt_paths_preserved_with_new_defaults() {
        let existing_toml = r#"
[server]
bind_host = "0.0.0.0"
port = 8765
auth_token = "test_token"

[minecraft]
data_dir = "~/deneb/server"
backups_dir = "~/deneb/backups"
java_8_bin = "/opt/temurin-8-jre/bin/java"
java_17_bin = "/opt/temurin-17-jre/bin/java"
java_21_bin = "/opt/temurin-21-jre/bin/java"
"#;
        let cfg: AppConfig = toml::from_str(existing_toml).expect("existing toml should parse");
        assert_eq!(
            cfg.minecraft.java_8_bin,
            PathBuf::from("/opt/temurin-8-jre/bin/java")
        );
        assert_eq!(cfg.minecraft.java_16_bin, managed_java_bin(16));
        assert_eq!(
            cfg.minecraft.java_17_bin,
            PathBuf::from("/opt/temurin-17-jre/bin/java")
        );
        assert_eq!(
            cfg.minecraft.java_21_bin,
            PathBuf::from("/opt/temurin-21-jre/bin/java")
        );
        assert_eq!(cfg.minecraft.java_25_bin, managed_java_bin(25));
    }

    #[cfg(unix)]
    #[test]
    fn test_resolve_java_bin_precedence() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "deneb-java-resolve-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();

        let make_exec = |name: &str| {
            let p = dir.join(name);
            fs::write(&p, "#!/bin/sh\n").unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            p
        };

        let configured = make_exec("configured-java");
        let managed = make_exec("managed-java");
        let system = make_exec("system-java");
        let missing = dir.join("missing-java");

        let mut cfg = AppConfig::default_with_generated_token().minecraft;
        cfg.java_16_bin = configured.clone();
        assert_eq!(
            cfg.resolve_java_bin_with(16, &managed, &system),
            configured
        );

        cfg.java_16_bin = missing.clone();
        assert_eq!(cfg.resolve_java_bin_with(16, &managed, &system), managed);

        assert_eq!(cfg.resolve_java_bin_with(16, &missing, &system), system);

        assert_eq!(cfg.resolve_java_bin_with(16, &missing, &missing), missing);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_validate_max_backups() {
        assert!(validate_max_backups(0).is_err());
        assert_eq!(validate_max_backups(1).unwrap(), 1);
        assert_eq!(validate_max_backups(2).unwrap(), 2);
        assert_eq!(validate_max_backups(10).unwrap(), 10);
        assert_eq!(validate_max_backups(50).unwrap(), 50);
        assert!(validate_max_backups(51).is_err());
    }

    #[test]
    fn test_java8_path_alias() {
        let toml_with_alias = r#"
[server]
bind_host = "0.0.0.0"
port = 8765
auth_token = "test_token"

[minecraft]
java8_path = "/custom/java8/bin/java"
"#;
        let cfg: AppConfig = toml::from_str(toml_with_alias).expect("alias toml should parse");
        assert_eq!(
            cfg.minecraft.java_8_bin,
            PathBuf::from("/custom/java8/bin/java")
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_save_to_sets_0600_permissions() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("deneb-cfg-test-{}-{}", std::process::id(), nanos));
        let path = dir.join("config.toml");

        let cfg = AppConfig::default_with_generated_token();
        cfg.save_to(&path).expect("save_to should succeed");

        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn test_legacy_config_defaults_host_name_none() {
        let legacy_toml = r#"
[server]
bind_host = "0.0.0.0"
port = 8765
auth_token = "test_token"

[minecraft]
data_dir = "~/deneb/server"
backups_dir = "~/deneb/backups"
"#;
        let cfg: AppConfig = toml::from_str(legacy_toml).expect("legacy toml should parse");
        assert_eq!(cfg.server.host_name, None);
    }

    #[test]
    fn test_resolve_host_name_override() {
        assert_eq!(
            resolve_host_name(Some("  rigel  ")),
            Some("rigel".to_string())
        );
    }

    #[test]
    fn test_sanitize_instance_dir_name_preserves_casing_and_filters_unsafe() {
        assert_eq!(sanitize_instance_dir_name("Zurvival"), "Zurvival-Deneb");
        assert_eq!(
            sanitize_instance_dir_name("My Modded SMP (1.21) / Season 2!"),
            "My-Modded-SMP-1-21-Season-2-Deneb"
        );
        assert_eq!(sanitize_instance_dir_name("Zurvival-Deneb"), "Zurvival-Deneb");
        assert_eq!(sanitize_instance_dir_name("Zurvival-deneb"), "Zurvival-Deneb");
        assert_eq!(sanitize_instance_dir_name("Zurvival_SMP"), "Zurvival_SMP-Deneb");
        assert_eq!(sanitize_instance_dir_name("Café World"), "Caf-World-Deneb");
        assert_eq!(sanitize_instance_dir_name(""), "deneb-Deneb");
        assert_eq!(sanitize_instance_dir_name("   "), "deneb-Deneb");
        assert_eq!(sanitize_instance_dir_name("() / !!!"), "deneb-Deneb");
        assert_eq!(sanitize_instance_dir_name("___"), "deneb-Deneb");

        let long_name = format!("{}End", "A".repeat(80));
        let sanitized_long = sanitize_instance_dir_name(&long_name);
        assert_eq!(sanitized_long.len(), 64 + "-Deneb".len());
        assert!(sanitized_long.ends_with("-Deneb"));
        assert!(sanitized_long.starts_with("AAAA"));
    }

    #[test]
    fn test_resolve_unique_instance_dir_name_collisions() {
        assert_eq!(
            resolve_unique_instance_dir_name("Zurvival-Deneb", |_| true),
            "Zurvival-Deneb"
        );
        assert_eq!(
            resolve_unique_instance_dir_name("Zurvival-Deneb", |cand| {
                cand != "Zurvival-Deneb" && cand != "Zurvival-Deneb-2"
            }),
            "Zurvival-Deneb-3"
        );
    }

    #[test]
    fn test_derive_instance_id_variants() {
        assert_eq!(
            derive_instance_id(
                Path::new("/home/user/.config/deneb-daemon/config.toml"),
                Path::new("/home/user/deneb/server"),
            ),
            "deneb"
        );
        assert_eq!(
            derive_instance_id(
                Path::new("/home/user/.config/deneb-daemon/config_2.toml"),
                Path::new("/home/user/deneb_2/server"),
            ),
            "deneb_2"
        );
        assert_eq!(
            derive_instance_id(
                Path::new("/home/user/.config/deneb-daemon/config.toml"),
                Path::new("/home/user/Zurvival-Deneb/server"),
            ),
            "Zurvival-Deneb"
        );
        assert_eq!(
            derive_instance_id(
                Path::new("/home/user/.config/deneb-daemon/config_2.toml"),
                Path::new("/home/user/Zurvival-Deneb/server"),
            ),
            "Zurvival-Deneb"
        );
        assert_eq!(
            derive_instance_id(
                Path::new("/home/user/.config/deneb-daemon/config_3.toml"),
                Path::new("/home/user/Zurvival-Deneb-2/server"),
            ),
            "Zurvival-Deneb-2"
        );
        assert_eq!(
            derive_instance_id(
                Path::new("/etc/deneb/custom.toml"),
                Path::new("/home/user/deneb_3/server"),
            ),
            "deneb_3"
        );
    }
}
