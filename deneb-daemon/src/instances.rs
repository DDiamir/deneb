use crate::config::{
    default_jvm_args, generate_auth_token, resolve_unique_instance_dir_name,
    sanitize_instance_dir_name, AppConfig, FtpConfig, MinecraftConfig, ServerConfig,
    DEFAULT_AUTO_RESTART_MINUTES, DEFAULT_MAX_BACKUPS,
};
use crate::minecraft::ServerManager;
use crate::models::CreateInstanceResponse;
use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use std::collections::HashSet;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::Mutex;
use tracing::{info, warn};

const BASE_PORT: u32 = 8765;
const FIRST_ADDITIONAL_INSTANCE: u32 = 2;
const HEALTH_POLL_ATTEMPTS: usize = 20;
const HEALTH_POLL_INTERVAL_MS: u64 = 500;

static INSTANCE_CREATE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn instance_create_lock() -> &'static Mutex<()> {
    INSTANCE_CREATE_LOCK.get_or_init(|| Mutex::new(()))
}

#[derive(Debug, Deserialize)]
struct HealthCheckPayload {
    #[serde(default)]
    ok: bool,
}

fn extract_port_from_toml(content: &str) -> Option<u16> {
    if let Ok(val) = toml::from_str::<toml::Value>(content) {
        if let Some(port) = val
            .get("server")
            .and_then(|s| s.get("port"))
            .and_then(|p| p.as_integer())
        {
            if let Ok(p) = u16::try_from(port) {
                return Some(p);
            }
        }
    }

    for line in content.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if let Some(rest) = trimmed.strip_prefix("port") {
            let rest = rest.trim_start();
            if let Some(val_part) = rest.strip_prefix('=') {
                if let Ok(p) = val_part.trim().parse::<u16>() {
                    return Some(p);
                }
            }
        }
    }

    None
}

/// Scans `cfg_dir` for `config*.toml` files and collects all configured `server.port` values.
pub fn collect_configured_ports(cfg_dir: &Path) -> HashSet<u16> {
    let mut ports = HashSet::new();
    let Ok(entries) = fs::read_dir(cfg_dir) else {
        return ports;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("config") || !name.ends_with(".toml") {
            continue;
        }
        if let Ok(content) = fs::read_to_string(&path) {
            if let Some(port) = extract_port_from_toml(&content) {
                ports.insert(port);
            }
        }
    }

    ports
}

/// Finds the next available isolated instance number `N >= 2` and free port `8765 + N - 1`.
pub fn find_next_free_instance<F>(cfg_dir: &Path, is_port_free: F) -> Result<(u32, u16)>
where
    F: Fn(u16) -> bool,
{
    let used_ports = collect_configured_ports(cfg_dir);
    let mut n = FIRST_ADDITIONAL_INSTANCE;

    loop {
        let port_u32 = BASE_PORT + (n - 1);
        let port = u16::try_from(port_u32).map_err(|_| {
            anyhow!("No free TCP ports remaining for new Deneb instances above 65535")
        })?;

        let cfg_exists = cfg_dir.join(format!("config_{}.toml", n)).exists();
        if !cfg_exists && !used_ports.contains(&port) && is_port_free(port) {
            return Ok((n, port));
        }

        n = n
            .checked_add(1)
            .ok_or_else(|| anyhow!("Instance index overflow"))?;
    }
}

/// Builds an isolated `AppConfig` for `dir_name`, inheriting Java & FTP settings.
pub fn build_instance_config(
    active_cfg: &AppConfig,
    dir_name: &str,
    port: u16,
    auth_token: String,
) -> AppConfig {
    let bind_host = if active_cfg.server.bind_host.trim().is_empty() {
        "0.0.0.0".to_string()
    } else {
        active_cfg.server.bind_host.clone()
    };

    AppConfig {
        server: ServerConfig {
            bind_host,
            port,
            host_name: active_cfg.server.host_name.clone(),
            auth_token,
        },
        minecraft: MinecraftConfig {
            data_dir: PathBuf::from(format!("~/{}/server", dir_name)),
            backups_dir: PathBuf::from(format!("~/{}/backups", dir_name)),
            java_8_bin: active_cfg.minecraft.java_8_bin.clone(),
            java_16_bin: active_cfg.minecraft.java_16_bin.clone(),
            java_17_bin: active_cfg.minecraft.java_17_bin.clone(),
            java_21_bin: active_cfg.minecraft.java_21_bin.clone(),
            java_25_bin: active_cfg.minecraft.java_25_bin.clone(),
            memory: "auto".to_string(),
            stop_timeout_secs: active_cfg.minecraft.stop_timeout_secs,
            auto_restart_enabled: false,
            auto_restart_interval_minutes: DEFAULT_AUTO_RESTART_MINUTES,
            auto_restart_backup: false,
            max_backups: DEFAULT_MAX_BACKUPS,
            jvm_args: default_jvm_args(),
        },
        ftp: FtpConfig {
            service_name: active_cfg.ftp.service_name.clone(),
            systemctl_bin: active_cfg.ftp.systemctl_bin.clone(),
            ftp_port: active_cfg.ftp.ftp_port,
            ftp_user: active_cfg.ftp.ftp_user.clone(),
        },
    }
}

fn resolve_daemon_executable() -> Result<PathBuf> {
    let exe = std::env::current_exe()
        .context("Failed to determine current deneb-daemon executable path")?;
    let raw = exe.to_string_lossy();
    let cleaned = if let Some(stripped) = raw.strip_suffix(" (deleted)") {
        let candidate = PathBuf::from(stripped);
        if candidate.exists() {
            candidate
        } else {
            exe
        }
    } else {
        exe
    };

    if cleaned.as_os_str().is_empty() {
        bail!("Resolved deneb-daemon executable path is empty");
    }

    Ok(cleaned)
}

fn quote_systemd_path(path: &Path) -> String {
    let s = path.display().to_string();
    if s.chars().any(|c| c.is_whitespace()) {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s
    }
}

/// Renders a user `systemd` unit file matching `deploy/deneb-daemon.service` for instance `N`.
pub fn render_systemd_unit(exe_path: &Path, instance_number: u32, instance_label: &str) -> String {
    let working_dir = exe_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "%h/deneb-daemon".to_string());

    let exec_bin = quote_systemd_path(exe_path);
    let cfg_spec = format!("%h/.config/deneb-daemon/config_{}.toml", instance_number);

    format!(
        "[Unit]\n\
Description=Deneb Minecraft Fabric Remote Management Daemon (Instance {label})\n\
After=network-online.target\n\
Wants=network-online.target\n\
\n\
[Service]\n\
Type=simple\n\
WorkingDirectory={wd}\n\
Environment=DENEB_CONFIG={cfg}\n\
Environment=RUST_LOG=deneb_daemon=info,tower_http=warn\n\
ExecStart={bin} --config {cfg}\n\
Restart=on-failure\n\
RestartSec=5\n\
TimeoutStopSec=60\n\
KillMode=mixed\n\
\n\
[Install]\n\
WantedBy=default.target\n",
        label = instance_label,
        wd = working_dir,
        cfg = cfg_spec,
        bin = exec_bin,
    )
}

fn write_unit_atomically(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!("Failed to create systemd user directory {}", parent.display())
        })?;
    }

    let tmp_name = format!(
        ".{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("deneb-daemon.service")
    );
    let tmp_path = path.with_file_name(tmp_name);
    fs::write(&tmp_path, content)
        .with_context(|| format!("Failed to write temporary unit file {}", tmp_path.display()))?;
    fs::rename(&tmp_path, path)
        .with_context(|| format!("Failed to write systemd unit file {}", path.display()))?;
    Ok(())
}

async fn run_systemctl_user(systemctl_bin: &Path, args: &[&str]) -> Result<()> {
    let bin = if systemctl_bin.exists() {
        systemctl_bin.as_os_str()
    } else {
        std::ffi::OsStr::new("systemctl")
    };

    let output = Command::new(bin)
        .arg("--user")
        .args(args)
        .output()
        .await
        .with_context(|| {
            format!(
                "Failed to execute 'systemctl --user {}' (is systemd user session available?)",
                args.join(" ")
            )
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let details = [stderr, stdout]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" | ");
        bail!(
            "'systemctl --user {}' failed (exit {:?}): {}",
            args.join(" "),
            output.status.code(),
            if details.is_empty() {
                "no output (ensure user systemd/D-Bus session and linger are active)".to_string()
            } else {
                details
            }
        );
    }

    Ok(())
}

async fn poll_instance_health(port: u16, auth_token: &str, service_name: &str) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .connect_timeout(Duration::from_secs(2))
        .build()
        .context("Failed to build HTTP client for health polling")?;

    let url = format!("http://127.0.0.1:{}/api/health", port);
    let mut last_err = String::from("no response yet");

    for _ in 0..HEALTH_POLL_ATTEMPTS {
        match client
            .get(&url)
            .header("X-Auth-Token", auth_token)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                match resp.json::<HealthCheckPayload>().await {
                    Ok(payload) if payload.ok => return Ok(()),
                    Ok(_) => last_err = "health endpoint returned ok=false".to_string(),
                    Err(e) => last_err = format!("invalid health JSON: {}", e),
                }
            }
            Ok(resp) => {
                last_err = format!("HTTP {}", resp.status());
            }
            Err(e) => {
                last_err = e.to_string();
            }
        }

        tokio::time::sleep(Duration::from_millis(HEALTH_POLL_INTERVAL_MS)).await;
    }

    bail!(
        "New instance did not become healthy on http://127.0.0.1:{}/api/health within {}s ({}). Check logs with: journalctl --user -u {} -n 50 --no-pager",
        port,
        (HEALTH_POLL_ATTEMPTS as u64 * HEALTH_POLL_INTERVAL_MS) / 1000,
        last_err,
        service_name
    );
}

async fn rollback_instance_creation(
    systemctl_bin: &Path,
    config_path: &Path,
    unit_path: &Path,
    service_name: &str,
    stop_service: bool,
) {
    if stop_service {
        let _ = run_systemctl_user(systemctl_bin, &["disable", "--now", service_name]).await;
    }
    let _ = fs::remove_file(unit_path);
    let _ = fs::remove_file(config_path);
    let _ = run_systemctl_user(systemctl_bin, &["daemon-reload"]).await;
}

/// Creates, configures, starts via `systemd --user`, and verifies a new isolated `deneb-daemon` instance.
pub async fn create_new_instance(
    manager: &ServerManager,
    server_name: Option<&str>,
) -> Result<CreateInstanceResponse> {
    let _guard = instance_create_lock().lock().await;

    let home = std::env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .ok_or_else(|| anyhow!("HOME environment variable is not set"))?;
    let home_dir = PathBuf::from(&home);
    let cfg_dir = home_dir.join(".config").join("deneb-daemon");
    let unit_dir = home_dir.join(".config").join("systemd").join("user");

    fs::create_dir_all(&cfg_dir)
        .with_context(|| format!("Failed to create config directory {}", cfg_dir.display()))?;
    fs::create_dir_all(&unit_dir).with_context(|| {
        format!(
            "Failed to create systemd user directory {}",
            unit_dir.display()
        )
    })?;

    let (instance_number, port) = find_next_free_instance(&cfg_dir, |candidate_port| {
        TcpListener::bind(("127.0.0.1", candidate_port)).is_ok()
    })?;

    let dir_name = if let Some(raw_name) = server_name {
        let base = sanitize_instance_dir_name(raw_name);
        resolve_unique_instance_dir_name(&base, |cand| !home_dir.join(cand).exists())
    } else {
        format!("deneb_{}", instance_number)
    };

    let data_dir_display = format!("~/{}/server", dir_name);
    let backups_dir_display = format!("~/{}/backups", dir_name);
    let data_dir_fs = home_dir.join(&dir_name).join("server");
    let mods_dir_fs = data_dir_fs.join("mods");
    let backups_dir_fs = home_dir.join(&dir_name).join("backups");

    fs::create_dir_all(&data_dir_fs).with_context(|| {
        format!(
            "Failed to create instance server directory {}",
            data_dir_fs.display()
        )
    })?;
    fs::create_dir_all(&mods_dir_fs).with_context(|| {
        format!(
            "Failed to create instance mods directory {}",
            mods_dir_fs.display()
        )
    })?;
    fs::create_dir_all(&backups_dir_fs).with_context(|| {
        format!(
            "Failed to create instance backups directory {}",
            backups_dir_fs.display()
        )
    })?;

    let active_cfg = manager.get_config().await;
    let auth_token = generate_auth_token();
    let mut new_cfg = build_instance_config(&active_cfg, &dir_name, port, auth_token.clone());
    new_cfg.expand_paths();

    let config_path = cfg_dir.join(format!("config_{}.toml", instance_number));
    new_cfg.save_to(&config_path)?;

    let exe_path = match resolve_daemon_executable() {
        Ok(p) => p,
        Err(e) => {
            let _ = fs::remove_file(&config_path);
            return Err(e);
        }
    };

    let service_name = format!("deneb-daemon-{}.service", instance_number);
    let unit_path = unit_dir.join(&service_name);
    let unit_content = render_systemd_unit(&exe_path, instance_number, &dir_name);
    if let Err(e) = write_unit_atomically(&unit_path, &unit_content) {
        let _ = fs::remove_file(&config_path);
        return Err(e);
    }

    let systemctl_bin = active_cfg.ftp.systemctl_bin.clone();
    if let Err(e) = run_systemctl_user(&systemctl_bin, &["daemon-reload"]).await {
        rollback_instance_creation(&systemctl_bin, &config_path, &unit_path, &service_name, false)
            .await;
        return Err(e);
    }

    if let Err(e) = run_systemctl_user(&systemctl_bin, &["enable", "--now", &service_name]).await {
        rollback_instance_creation(&systemctl_bin, &config_path, &unit_path, &service_name, false)
            .await;
        return Err(e);
    }

    if let Err(e) = poll_instance_health(port, &auth_token, &service_name).await {
        warn!(
            "New instance {} failed health check on port {}: {}",
            service_name, port, e
        );
        rollback_instance_creation(&systemctl_bin, &config_path, &unit_path, &service_name, true)
            .await;
        return Err(e);
    }

    info!(
        "Created and started new instance {} on port {} ({})",
        dir_name, port, service_name
    );

    Ok(CreateInstanceResponse {
        instance_number,
        port,
        auth_token,
        data_dir: data_dir_display,
        backups_dir: backups_dir_display,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "deneb_instances_test_{}_{}_{}",
            label,
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).expect("temp dir should be created");
        dir
    }

    #[test]
    fn test_find_next_free_instance_skips_existing_configs_and_busy_ports() {
        let cfg_dir = make_temp_dir("next_free");
        fs::write(
            cfg_dir.join("config.toml"),
            "[server]\nport = 8765\nauth_token = \"a\"\n",
        )
        .unwrap();
        fs::write(
            cfg_dir.join("config_2.toml"),
            "[server]\nport = 8766\nauth_token = \"b\"\n",
        )
        .unwrap();
        // Custom port collision in another config file on 8767 -> skips N=3
        fs::write(
            cfg_dir.join("config_custom.toml"),
            "[server]\nport = 8767\nauth_token = \"c\"\n",
        )
        .unwrap();

        // Simulate OS port 8768 already bound by another process -> skips N=4, picks N=5 (8769)
        let (n, port) = find_next_free_instance(&cfg_dir, |p| p != 8768).unwrap();
        assert_eq!(n, 5);
        assert_eq!(port, 8769);

        let _ = fs::remove_dir_all(&cfg_dir);
    }

    #[test]
    fn test_build_instance_config_inherits_java_and_ftp() {
        let mut active = AppConfig::default_with_generated_token();
        active.server.bind_host = "127.0.0.1".to_string();
        active.minecraft.java_8_bin = PathBuf::from("/custom/j8/bin/java");
        active.minecraft.java_16_bin = PathBuf::from("/custom/j16/bin/java");
        active.minecraft.java_17_bin = PathBuf::from("/custom/j17/bin/java");
        active.minecraft.java_21_bin = PathBuf::from("/custom/j21/bin/java");
        active.minecraft.java_25_bin = PathBuf::from("/custom/j25/bin/java");
        active.minecraft.memory = "12G".to_string();
        active.minecraft.max_backups = 9;
        active.minecraft.auto_restart_enabled = true;
        active.ftp.ftp_user = "mcadmin".to_string();

        let new_cfg = build_instance_config(&active, "deneb_3", 8767, "new_secret_token".to_string());
        assert_eq!(new_cfg.server.bind_host, "127.0.0.1");
        assert_eq!(new_cfg.server.port, 8767);
        assert_eq!(new_cfg.server.auth_token, "new_secret_token");
        assert_eq!(new_cfg.minecraft.data_dir, PathBuf::from("~/deneb_3/server"));
        assert_eq!(
            new_cfg.minecraft.backups_dir,
            PathBuf::from("~/deneb_3/backups")
        );
        assert_eq!(
            new_cfg.minecraft.java_8_bin,
            PathBuf::from("/custom/j8/bin/java")
        );
        assert_eq!(
            new_cfg.minecraft.java_16_bin,
            PathBuf::from("/custom/j16/bin/java")
        );
        assert_eq!(
            new_cfg.minecraft.java_17_bin,
            PathBuf::from("/custom/j17/bin/java")
        );
        assert_eq!(
            new_cfg.minecraft.java_21_bin,
            PathBuf::from("/custom/j21/bin/java")
        );
        assert_eq!(
            new_cfg.minecraft.java_25_bin,
            PathBuf::from("/custom/j25/bin/java")
        );
        assert_eq!(new_cfg.minecraft.memory, "auto");
        assert_eq!(new_cfg.minecraft.max_backups, 2);
        assert!(!new_cfg.minecraft.auto_restart_enabled);
        assert!(!new_cfg.minecraft.auto_restart_backup);
        assert_eq!(new_cfg.ftp.ftp_user, "mcadmin");
    }

    #[test]
    fn test_build_instance_config_named_deneb_dir() {
        let active = AppConfig::default_with_generated_token();
        let new_cfg = build_instance_config(&active, "Zurvival-Deneb", 8766, "tok".to_string());
        assert_eq!(
            new_cfg.minecraft.data_dir,
            PathBuf::from("~/Zurvival-Deneb/server")
        );
        assert_eq!(
            new_cfg.minecraft.backups_dir,
            PathBuf::from("~/Zurvival-Deneb/backups")
        );
    }

    #[test]
    fn test_render_systemd_unit_format() {
        let unit = render_systemd_unit(
            Path::new("/home/user/deneb-daemon/deneb-daemon"),
            4,
            "Zurvival-Deneb",
        );
        assert!(unit.contains(
            "Description=Deneb Minecraft Fabric Remote Management Daemon (Instance Zurvival-Deneb)"
        ));
        assert!(unit.contains("WorkingDirectory=/home/user/deneb-daemon"));
        assert!(unit.contains("Environment=DENEB_CONFIG=%h/.config/deneb-daemon/config_4.toml"));
        assert!(unit.contains(
            "ExecStart=/home/user/deneb-daemon/deneb-daemon --config %h/.config/deneb-daemon/config_4.toml"
        ));
        assert!(unit.contains("WantedBy=default.target"));
    }
}
