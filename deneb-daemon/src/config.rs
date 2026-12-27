use anyhow::{bail, Context, Result};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use sysinfo::{MemoryRefreshKind, RefreshKind, System};

pub const MIN_MEMORY_MB: u64 = 2048;
pub const MIN_AUTO_RESTART_MINUTES: u64 = 2;
pub const MAX_AUTO_RESTART_MINUTES: u64 = 525_600; // 1 año
pub const DEFAULT_AUTO_RESTART_MINUTES: u64 = 360; // 6 horas
pub const MIN_MAX_BACKUPS: usize = 1;
pub const DEFAULT_MAX_BACKUPS: usize = 2;
pub const MAX_MAX_BACKUPS: usize = 50;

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
    #[serde(default = "default_java_17", alias = "java17_path")]
    pub java_17_bin: PathBuf,
    #[serde(default = "default_java_21", alias = "java21_path")]
    pub java_21_bin: PathBuf,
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

fn default_java_8() -> PathBuf {
    PathBuf::from("/opt/temurin-8-jre/bin/java")
}

fn default_java_17() -> PathBuf {
    PathBuf::from("/opt/temurin-17-jre/bin/java")
}

fn default_java_21() -> PathBuf {
    PathBuf::from("/opt/temurin-21-jre/bin/java")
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
        .map_err(|_| anyhow::anyhow!("Formato de memoria inválido '{}'. Usa valores como 'auto', '4G', '8G' o '4096M'.", raw))?;

    let (mb, norm_suffix) = match suffix {
        "M" | "m" => (value, 'M'),
        "G" | "g" => (value.saturating_mul(1024), 'G'),
        _ => bail!(
            "Sufijo de memoria inválido en '{}'. Usa 'M' o 'G' (ej. '4096M', '8G') o 'auto'.",
            raw
        ),
    };

    if mb < MIN_MEMORY_MB {
        bail!(
            "La memoria máxima (-Xmx) debe ser al menos {}M (2G) para ser compatible con -Xms2G.",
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
                "El intervalo de reinicio automático debe ser de al menos {} minutos cuando está activado.",
                MIN_AUTO_RESTART_MINUTES
            );
        }
        if interval_minutes > MAX_AUTO_RESTART_MINUTES {
            bail!(
                "El intervalo de reinicio automático no puede superar {} minutos.",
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
            "El máximo de copias de seguridad (max_backups) debe estar entre {} y {}.",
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
                auth_token: token,
            },
            minecraft: MinecraftConfig {
                data_dir: default_data_dir(),
                backups_dir: default_backups_dir(),
                java_8_bin: default_java_8(),
                java_17_bin: default_java_17(),
                java_21_bin: default_java_21(),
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
        self.minecraft.java_17_bin = expand_tilde(&self.minecraft.java_17_bin);
        self.minecraft.java_21_bin = expand_tilde(&self.minecraft.java_21_bin);
        self.ftp.systemctl_bin = expand_tilde(&self.ftp.systemctl_bin);
    }

    pub fn ensure_directories(&self) -> Result<()> {
        fs::create_dir_all(&self.minecraft.data_dir).with_context(|| {
            format!(
                "No se pudo crear el directorio de datos {}",
                self.minecraft.data_dir.display()
            )
        })?;
        let mods_dir = self.minecraft.data_dir.join("mods");
        fs::create_dir_all(&mods_dir).with_context(|| {
            format!("No se pudo crear el directorio de mods {}", mods_dir.display())
        })?;
        fs::create_dir_all(&self.minecraft.backups_dir).with_context(|| {
            format!(
                "No se pudo crear el directorio de backups {}",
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
                    format!("No se pudo crear directorio {}", parent.display())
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
                .with_context(|| format!("No se pudo crear {}", tmp_path.display()))?;
            file.write_all(serialized.as_bytes())
                .with_context(|| format!("No se pudo escribir {}", tmp_path.display()))?;
            file.sync_all()
                .with_context(|| format!("No se pudo sincronizar {}", tmp_path.display()))?;
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))
                .with_context(|| format!("No se pudo fijar permisos 0600 en {}", tmp_path.display()))?;
        }

        fs::rename(&tmp_path, path)
            .with_context(|| format!("No se pudo reemplazar {}", path.display()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                .with_context(|| format!("No se pudo fijar permisos 0600 en {}", path.display()))?;
        }

        Ok(())
    }

    pub fn load_or_create(path: &Path) -> Result<(Self, bool)> {
        if path.exists() {
            let content = fs::read_to_string(path)
                .with_context(|| format!("No se pudo leer {}", path.display()))?;
            let mut cfg: AppConfig = toml::from_str(&content)
                .with_context(|| format!("Error de sintaxis TOML en {}", path.display()))?;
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
        assert_eq!(
            cfg.minecraft.java_8_bin,
            PathBuf::from("/opt/temurin-8-jre/bin/java")
        );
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
}
