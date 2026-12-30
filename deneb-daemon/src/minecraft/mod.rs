mod auto_restart;
mod fabric_detect;
mod lifecycle;
mod parser;

pub use auto_restart::spawn_auto_restart_task;
pub use fabric_detect::{
    detect_fabric_jar, detect_server_software, find_unix_args_file, is_eula_accepted,
    is_fabric_supported_mc_version, is_neoforge_supported_mc_version, java_major_from_label,
    read_engine_manifest, required_java_major_for_mc, select_java_for_mc,
    ENGINE_MANIFEST_FILENAME,
};
pub use parser::CONSOLE_BUFFER_CAPACITY;

use self::fabric_detect::accept_eula_in_dir;
use crate::backups;
use crate::config::{
    derive_instance_id, expand_tilde, generate_auth_token, host_total_ram_mb, relative_to_home,
    resolve_host_name, validate_auto_restart, validate_max_backups, validate_memory_setting,
    AppConfig,
};
use crate::ftp;
use crate::models::{
    ConsoleLine, DaemonConfigResponse, FtpInfo, InstalledFabricInfo, MetricsSnapshot, ServerStatus,
    StatusResponse, UpdateDaemonConfigRequest, WsEvent,
};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::ChildStdin;
use tokio::sync::{broadcast, oneshot, Mutex, Notify, RwLock};

pub const WS_TICKET_TTL_SECS: u64 = 25;
const MAX_PENDING_WS_TICKETS: usize = 64;

pub struct RuntimeState {
    pub status: ServerStatus,
    pub console_buffer: VecDeque<ConsoleLine>,
    pub next_line_id: u64,
    pub stdin: Option<ChildStdin>,
    pub pid: Option<u32>,
    pub active_java_major: Option<u8>,
    pub started_at: Option<DateTime<Utc>>,
    pub next_auto_restart_at: Option<u64>,
    pub restore_locked: bool,
    pub online_players: BTreeSet<String>,
    pub latest_metrics: MetricsSnapshot,
    pub kill_tx: Option<oneshot::Sender<()>>,
    pub exit_notify: Option<Arc<Notify>>,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self {
            status: ServerStatus::Offline,
            console_buffer: VecDeque::with_capacity(CONSOLE_BUFFER_CAPACITY),
            next_line_id: 1,
            stdin: None,
            pid: None,
            active_java_major: None,
            started_at: None,
            next_auto_restart_at: None,
            restore_locked: false,
            online_players: BTreeSet::new(),
            latest_metrics: MetricsSnapshot {
                timestamp: Utc::now(),
                ..Default::default()
            },
            kill_tx: None,
            exit_notify: None,
        }
    }
}

pub struct ServerManager {
    pub config_path: PathBuf,
    pub config: RwLock<AppConfig>,
    pub runtime: RwLock<RuntimeState>,
    pub ftp_available: RwLock<bool>,
    pub lifecycle_lock: Mutex<()>,
    pub java_install_lock: Mutex<()>,
    pub auto_restart_notify: Notify,
    pub ws_tx: broadcast::Sender<WsEvent>,
    pub ws_tickets: Mutex<HashMap<String, Instant>>,
    pub http_client: reqwest::Client,
}

impl ServerManager {
    pub async fn new(config_path: PathBuf, config: AppConfig) -> Arc<Self> {
        let (ws_tx, _) = broadcast::channel(1024);
        let ftp_avail = ftp::check_ftp_available(&config.ftp).await;
        let mut rt = RuntimeState::default();
        rt.restore_locked = backups::is_restore_locked(&config.minecraft.backups_dir);

        let http_client = reqwest::Client::builder()
            .user_agent("deneb-daemon/0.1.0 (https://github.com/DDiamir/deneb)")
            .timeout(Duration::from_secs(120))
            .build()
            .expect("failed to build reqwest client");

        Arc::new(Self {
            config_path,
            config: RwLock::new(config),
            runtime: RwLock::new(rt),
            ftp_available: RwLock::new(ftp_avail),
            lifecycle_lock: Mutex::new(()),
            java_install_lock: Mutex::new(()),
            auto_restart_notify: Notify::new(),
            ws_tx,
            ws_tickets: Mutex::new(HashMap::new()),
            http_client,
        })
    }

    /// Issues a short-lived, single-use random ticket for WebSocket handshakes.
    pub async fn issue_ws_ticket(&self) -> (String, u64) {
        let now = Instant::now();
        let expires_at = now + Duration::from_secs(WS_TICKET_TTL_SECS);
        let ticket = generate_auth_token();

        let mut tickets = self.ws_tickets.lock().await;
        tickets.retain(|_, exp| *exp > now);
        if tickets.len() >= MAX_PENDING_WS_TICKETS {
            if let Some(oldest_key) = tickets
                .iter()
                .min_by_key(|(_, exp)| *exp)
                .map(|(k, _)| k.clone())
            {
                tickets.remove(&oldest_key);
            }
        }
        tickets.insert(ticket.clone(), expires_at);
        (ticket, WS_TICKET_TTL_SECS)
    }

    /// Validates and consumes a WebSocket ticket (single-use, constant expiration check).
    pub async fn consume_ws_ticket(&self, ticket: &str) -> bool {
        let trimmed = ticket.trim();
        if trimmed.is_empty() {
            return false;
        }
        let now = Instant::now();
        let mut tickets = self.ws_tickets.lock().await;
        tickets.retain(|_, exp| *exp > now);
        match tickets.remove(trimmed) {
            Some(exp) => exp > now,
            None => false,
        }
    }

    pub async fn get_config(&self) -> AppConfig {
        self.config.read().await.clone()
    }

    pub async fn auth_token(&self) -> String {
        self.config.read().await.server.auth_token.clone()
    }

    pub async fn data_dir(&self) -> PathBuf {
        self.config.read().await.minecraft.data_dir.clone()
    }

    pub async fn refresh_ftp_available(&self) -> bool {
        let ftp_cfg = self.config.read().await.ftp.clone();
        let available = ftp::check_ftp_available(&ftp_cfg).await;
        *self.ftp_available.write().await = available;
        available
    }

    pub async fn detect_installed_fabric(&self) -> InstalledFabricInfo {
        let cfg = self.config.read().await;
        detect_fabric_jar(&cfg.minecraft)
    }

    pub(crate) fn build_ftp_info(cfg: &AppConfig, active: bool) -> FtpInfo {
        FtpInfo {
            active,
            port: cfg.ftp.ftp_port,
            user: cfg.ftp.ftp_user.clone(),
            root_dir: cfg.minecraft.data_dir.display().to_string(),
            relative_dir: relative_to_home(&cfg.minecraft.data_dir),
        }
    }

    pub async fn get_status_response(&self) -> StatusResponse {
        let cfg = self.get_config().await;
        let ftp_available = self.refresh_ftp_available().await;
        let rt = self.runtime.read().await;
        let installed = detect_fabric_jar(&cfg.minecraft);
        let server_jar_present = installed.is_installed();
        let eula_accepted = is_eula_accepted(&cfg.minecraft.data_dir);
        let total_ram_mb = host_total_ram_mb();
        let effective_memory = cfg.effective_memory();
        let next_auto_restart_at =
            if rt.status == ServerStatus::Online && cfg.minecraft.auto_restart_enabled {
                rt.next_auto_restart_at
            } else {
                None
            };

        StatusResponse {
            status: rt.status,
            installed_fabric: installed,
            metrics: rt.latest_metrics.clone(),
            online_players: rt.online_players.iter().cloned().collect(),
            ftp: Self::build_ftp_info(&cfg, rt.status == ServerStatus::MaintenanceFtp),
            memory: effective_memory,
            total_ram_mb,
            server_jar_present,
            eula_accepted,
            ftp_available,
            data_dir: cfg.minecraft.data_dir.display().to_string(),
            host_name: resolve_host_name(cfg.server.host_name.as_deref()),
            daemon_port: cfg.server.port,
            instance_id: derive_instance_id(&self.config_path, &cfg.minecraft.data_dir),
            auto_restart_enabled: cfg.minecraft.auto_restart_enabled,
            auto_restart_interval_minutes: cfg.minecraft.auto_restart_interval_minutes,
            auto_restart_backup: cfg.minecraft.auto_restart_backup,
            max_backups: cfg.minecraft.max_backups,
            next_auto_restart_at,
            restore_locked: rt.restore_locked,
        }
    }

    pub async fn build_ws_init(&self) -> WsEvent {
        let cfg = self.get_config().await;
        let ftp_available = *self.ftp_available.read().await;
        let rt = self.runtime.read().await;
        let installed = detect_fabric_jar(&cfg.minecraft);
        let server_jar_present = installed.is_installed();
        let eula_accepted = is_eula_accepted(&cfg.minecraft.data_dir);
        let total_ram_mb = host_total_ram_mb();
        let effective_memory = cfg.effective_memory();
        let next_auto_restart_at =
            if rt.status == ServerStatus::Online && cfg.minecraft.auto_restart_enabled {
                rt.next_auto_restart_at
            } else {
                None
            };

        WsEvent::Init {
            status: rt.status,
            installed_fabric: installed,
            metrics: rt.latest_metrics.clone(),
            online_players: rt.online_players.iter().cloned().collect(),
            ftp: Self::build_ftp_info(&cfg, rt.status == ServerStatus::MaintenanceFtp),
            memory: effective_memory,
            total_ram_mb,
            server_jar_present,
            eula_accepted,
            ftp_available,
            data_dir: cfg.minecraft.data_dir.display().to_string(),
            host_name: resolve_host_name(cfg.server.host_name.as_deref()),
            daemon_port: cfg.server.port,
            instance_id: derive_instance_id(&self.config_path, &cfg.minecraft.data_dir),
            auto_restart_enabled: cfg.minecraft.auto_restart_enabled,
            auto_restart_interval_minutes: cfg.minecraft.auto_restart_interval_minutes,
            auto_restart_backup: cfg.minecraft.auto_restart_backup,
            max_backups: cfg.minecraft.max_backups,
            next_auto_restart_at,
            restore_locked: rt.restore_locked,
            console_history: rt.console_buffer.iter().cloned().collect(),
        }
    }

    pub async fn get_daemon_config(&self) -> DaemonConfigResponse {
        let cfg = self.get_config().await;
        let total_ram_mb = host_total_ram_mb();
        let effective_memory = cfg.effective_memory();
        DaemonConfigResponse {
            memory: cfg.minecraft.memory.clone(),
            effective_memory,
            total_ram_mb,
            data_dir: cfg.minecraft.data_dir.display().to_string(),
            backups_dir: cfg.minecraft.backups_dir.display().to_string(),
            java_8_bin: cfg.minecraft.java_8_bin.display().to_string(),
            java_16_bin: cfg.minecraft.java_16_bin.display().to_string(),
            java_17_bin: cfg.minecraft.java_17_bin.display().to_string(),
            java_21_bin: cfg.minecraft.java_21_bin.display().to_string(),
            java_25_bin: cfg.minecraft.java_25_bin.display().to_string(),
            ftp_user: cfg.ftp.ftp_user.clone(),
            auto_restart_enabled: cfg.minecraft.auto_restart_enabled,
            auto_restart_interval_minutes: cfg.minecraft.auto_restart_interval_minutes,
            auto_restart_backup: cfg.minecraft.auto_restart_backup,
            max_backups: cfg.minecraft.max_backups,
        }
    }

    pub async fn update_daemon_config(
        &self,
        req: UpdateDaemonConfigRequest,
    ) -> Result<DaemonConfigResponse> {
        let validated_memory = validate_memory_setting(&req.memory)?;

        let data_dir_raw = req.data_dir.trim();
        let backups_dir_raw = req.backups_dir.trim();
        let java_8_raw = req.java_8_bin.as_deref().map(str::trim);
        let java_16_raw = req.java_16_bin.as_deref().map(str::trim);
        let java_17_raw = req.java_17_bin.trim();
        let java_21_raw = req.java_21_bin.trim();
        let java_25_raw = req.java_25_bin.as_deref().map(str::trim);
        let ftp_user_raw = req.ftp_user.trim();

        if data_dir_raw.is_empty() || backups_dir_raw.is_empty() {
            bail!("data_dir and backups_dir paths cannot be empty.");
        }
        if java_17_raw.is_empty() || java_21_raw.is_empty() {
            bail!("java_17_bin and java_21_bin paths cannot be empty.");
        }
        if let Some(j8) = java_8_raw {
            if j8.is_empty() {
                bail!("java_8_bin path cannot be empty.");
            }
        }
        if let Some(j16) = java_16_raw {
            if j16.is_empty() {
                bail!("java_16_bin path cannot be empty.");
            }
        }
        if let Some(j25) = java_25_raw {
            if j25.is_empty() {
                bail!("java_25_bin path cannot be empty.");
            }
        }

        let mut updated = self.get_config().await;
        let prev_auto_enabled = updated.minecraft.auto_restart_enabled;
        let prev_auto_interval = updated.minecraft.auto_restart_interval_minutes;

        let new_auto_enabled = req.auto_restart_enabled.unwrap_or(prev_auto_enabled);
        let new_auto_interval = req
            .auto_restart_interval_minutes
            .unwrap_or(prev_auto_interval);
        let validated_auto_interval =
            validate_auto_restart(new_auto_enabled, new_auto_interval)?;
        let validated_max_backups =
            validate_max_backups(req.max_backups.unwrap_or(updated.minecraft.max_backups))?;

        updated.minecraft.memory = validated_memory;
        updated.minecraft.data_dir = expand_tilde(Path::new(data_dir_raw));
        updated.minecraft.backups_dir = expand_tilde(Path::new(backups_dir_raw));
        if let Some(j8) = java_8_raw {
            updated.minecraft.java_8_bin = expand_tilde(Path::new(j8));
        }
        if let Some(j16) = java_16_raw {
            updated.minecraft.java_16_bin = expand_tilde(Path::new(j16));
        }
        updated.minecraft.java_17_bin = expand_tilde(Path::new(java_17_raw));
        updated.minecraft.java_21_bin = expand_tilde(Path::new(java_21_raw));
        if let Some(j25) = java_25_raw {
            updated.minecraft.java_25_bin = expand_tilde(Path::new(j25));
        }
        updated.minecraft.auto_restart_enabled = new_auto_enabled;
        updated.minecraft.auto_restart_interval_minutes = validated_auto_interval;
        if let Some(auto_backup) = req.auto_restart_backup {
            updated.minecraft.auto_restart_backup = auto_backup;
        }
        updated.minecraft.max_backups = validated_max_backups;
        if !ftp_user_raw.is_empty() {
            updated.ftp.ftp_user = ftp_user_raw.to_string();
        }

        updated.ensure_directories()?;
        updated.save_to(&self.config_path)?;
        let updated_backups_dir = updated.minecraft.backups_dir.clone();

        {
            let mut guard = self.config.write().await;
            *guard = updated;
        }

        if prev_auto_enabled != new_auto_enabled || prev_auto_interval != validated_auto_interval {
            self.recalculate_auto_restart_schedule().await;
        }

        // Prune immediately if existing backups exceed the newly configured limit
        let needs_prune = tokio::task::spawn_blocking({
            let dir = updated_backups_dir.clone();
            move || backups::list_backups(&dir).map(|items| items.len() > validated_max_backups)
        })
        .await
        .context("Failed to verify existing backups")??;

        if needs_prune {
            let _guard = self.lifecycle_lock.lock().await;
            let dir = updated_backups_dir.clone();
            let pruned = tokio::task::spawn_blocking(move || {
                backups::enforce_retention_limit(&dir, validated_max_backups)
            })
            .await
            .context("Failed to apply immediate backup retention")??;
            if !pruned.is_empty() {
                self.push_system_message(
                    "WARN",
                    format!(
                        "Backup retention limit reduced to {}: removed {} oldest backup(s) ({}).",
                        validated_max_backups,
                        pruned.len(),
                        pruned.join(", ")
                    ),
                )
                .await;
            }
        }

        self.refresh_ftp_available().await;
        self.push_system_message("INFO", "Daemon configuration updated in config.toml.")
            .await;
        self.broadcast_status().await;

        Ok(self.get_daemon_config().await)
    }

    pub async fn accept_eula(&self) -> Result<()> {
        let data_dir = self.data_dir().await;
        accept_eula_in_dir(&data_dir)?;
        self.push_system_message("INFO", "Minecraft EULA accepted (eula=true in eula.txt).")
            .await;
        self.broadcast_status().await;
        Ok(())
    }

    pub async fn broadcast_status(&self) {
        let cfg = self.get_config().await;
        let (status, next_raw, restore_locked) = {
            let rt = self.runtime.read().await;
            (rt.status, rt.next_auto_restart_at, rt.restore_locked)
        };
        let ftp_available = *self.ftp_available.read().await;
        let installed_fabric = detect_fabric_jar(&cfg.minecraft);
        let server_jar_present = installed_fabric.is_installed();
        let eula_accepted = is_eula_accepted(&cfg.minecraft.data_dir);
        let effective_memory = cfg.effective_memory();
        let next_auto_restart_at =
            if status == ServerStatus::Online && cfg.minecraft.auto_restart_enabled {
                next_raw
            } else {
                None
            };

        let _ = self.ws_tx.send(WsEvent::StatusChanged {
            status,
            installed_fabric,
            ftp: Self::build_ftp_info(&cfg, status == ServerStatus::MaintenanceFtp),
            memory: effective_memory,
            server_jar_present,
            eula_accepted,
            ftp_available,
            data_dir: cfg.minecraft.data_dir.display().to_string(),
            host_name: resolve_host_name(cfg.server.host_name.as_deref()),
            daemon_port: cfg.server.port,
            instance_id: derive_instance_id(&self.config_path, &cfg.minecraft.data_dir),
            auto_restart_enabled: cfg.minecraft.auto_restart_enabled,
            auto_restart_interval_minutes: cfg.minecraft.auto_restart_interval_minutes,
            auto_restart_backup: cfg.minecraft.auto_restart_backup,
            max_backups: cfg.minecraft.max_backups,
            next_auto_restart_at,
            restore_locked,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_ws_ticket_single_use_and_expiry() {
        let cfg = AppConfig::default_with_generated_token();
        let mgr = ServerManager::new(PathBuf::from("/tmp/deneb-ws-ticket-test.toml"), cfg).await;

        let (ticket, ttl) = mgr.issue_ws_ticket().await;
        assert_eq!(ttl, WS_TICKET_TTL_SECS);
        assert!(mgr.consume_ws_ticket(&ticket).await);
        // Single-use: consuming again must fail
        assert!(!mgr.consume_ws_ticket(&ticket).await);
        assert!(!mgr.consume_ws_ticket("").await);

        // Expired ticket must fail
        let (expired_ticket, _) = mgr.issue_ws_ticket().await;
        {
            let mut tickets = mgr.ws_tickets.lock().await;
            tickets.insert(
                expired_ticket.clone(),
                Instant::now() - Duration::from_secs(1),
            );
        }
        assert!(!mgr.consume_ws_ticket(&expired_ticket).await);
    }
}
