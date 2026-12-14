use crate::backups;
use crate::config::{
    compute_next_restart_timestamp, expand_tilde, host_total_ram_mb, relative_to_home,
    validate_auto_restart, validate_max_backups, validate_memory_setting, AppConfig,
    MinecraftConfig,
};
use crate::ftp;
use crate::models::{
    BackupItem, BackupsListResponse, ConsoleLine, DaemonConfigResponse, FtpInfo,
    InstalledFabricInfo, MetricsSnapshot, ServerStatus, StatusResponse,
    UpdateDaemonConfigRequest, WsEvent,
};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use regex::Regex;
use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::{broadcast, oneshot, Mutex, Notify, RwLock};
use tracing::{error, info, warn};

pub const CONSOLE_BUFFER_CAPACITY: usize = 500;

pub const AUTO_RESTART_COUNTDOWN_STEPS: &[(u64, &str)] = &[
    (60, "say [Deneb] Reinicio automatico del servidor en 1 minuto."),
    (30, "say [Deneb] Reinicio automatico del servidor en 30 segundos."),
    (15, "say [Deneb] Reinicio automatico del servidor en 15 segundos."),
    (5, "say [Deneb] Reinicio automatico en 5..."),
    (4, "say [Deneb] Reinicio automatico en 4..."),
    (3, "say [Deneb] Reinicio automatico en 3..."),
    (2, "say [Deneb] Reinicio automatico en 2..."),
    (1, "say [Deneb] Reinicio automatico en 1..."),
];

pub const AUTO_RESTART_FINAL_CHAT_CMD: &str =
    "say [Deneb] Guardando mundo y reiniciando servidor ahora...";

fn now_unix_secs() -> u64 {
    Utc::now().timestamp().max(0) as u64
}

fn now_unix_millis() -> u64 {
    Utc::now().timestamp_millis().max(0) as u64
}

pub struct RuntimeState {
    pub status: ServerStatus,
    pub console_buffer: VecDeque<ConsoleLine>,
    pub next_line_id: u64,
    pub stdin: Option<ChildStdin>,
    pub pid: Option<u32>,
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
    pub auto_restart_notify: Notify,
    pub ws_tx: broadcast::Sender<WsEvent>,
    pub http_client: reqwest::Client,
}

impl ServerManager {
    pub async fn new(config_path: PathBuf, config: AppConfig) -> Arc<Self> {
        let (ws_tx, _) = broadcast::channel(1024);
        let ftp_avail = ftp::check_ftp_available(&config.ftp).await;
        let mut rt = RuntimeState::default();
        rt.restore_locked = backups::is_restore_locked(&config.minecraft.backups_dir);

        let http_client = reqwest::Client::builder()
            .user_agent("deneb-daemon/0.1.0")
            .timeout(Duration::from_secs(120))
            .build()
            .expect("failed to build reqwest client");

        Arc::new(Self {
            config_path,
            config: RwLock::new(config),
            runtime: RwLock::new(rt),
            ftp_available: RwLock::new(ftp_avail),
            lifecycle_lock: Mutex::new(()),
            auto_restart_notify: Notify::new(),
            ws_tx,
            http_client,
        })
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

    fn build_ftp_info(cfg: &AppConfig, active: bool) -> FtpInfo {
        FtpInfo {
            active,
            port: cfg.ftp.ftp_port,
            user: cfg.ftp.ftp_user.clone(),
            root_dir: cfg.minecraft.data_dir.display().to_string(),
            relative_dir: relative_to_home(&cfg.minecraft.data_dir),
        }
    }

    pub async fn recalculate_auto_restart_schedule(&self) {
        let cfg = self.get_config().await;
        {
            let mut rt = self.runtime.write().await;
            if rt.status == ServerStatus::Online && cfg.minecraft.auto_restart_enabled {
                rt.next_auto_restart_at = Some(compute_next_restart_timestamp(
                    now_unix_secs(),
                    cfg.minecraft.auto_restart_interval_minutes,
                ));
            } else {
                rt.next_auto_restart_at = None;
            }
        }
        self.auto_restart_notify.notify_one();
    }

    pub async fn get_status_response(&self) -> StatusResponse {
        let cfg = self.get_config().await;
        let ftp_available = self.refresh_ftp_available().await;
        let rt = self.runtime.read().await;
        let installed = detect_fabric_jar(&cfg.minecraft);
        let server_jar_present = installed.jar_name.is_some();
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
        let server_jar_present = installed.jar_name.is_some();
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
            java_17_bin: cfg.minecraft.java_17_bin.display().to_string(),
            java_21_bin: cfg.minecraft.java_21_bin.display().to_string(),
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
        let java_17_raw = req.java_17_bin.trim();
        let java_21_raw = req.java_21_bin.trim();
        let ftp_user_raw = req.ftp_user.trim();

        if data_dir_raw.is_empty() || backups_dir_raw.is_empty() {
            bail!("Las rutas data_dir y backups_dir no pueden estar vacías.");
        }
        if java_17_raw.is_empty() || java_21_raw.is_empty() {
            bail!("Las rutas java_17_bin y java_21_bin no pueden estar vacías.");
        }
        if let Some(j8) = java_8_raw {
            if j8.is_empty() {
                bail!("La ruta java_8_bin no puede estar vacía.");
            }
        }

        let mut updated = self.get_config().await;
        let prev_auto_enabled = updated.minecraft.auto_restart_enabled;
        let prev_auto_interval = updated.minecraft.auto_restart_interval_minutes;
        let prev_max_backups = updated.minecraft.max_backups;

        let new_auto_enabled = req.auto_restart_enabled.unwrap_or(prev_auto_enabled);
        let new_auto_interval = req
            .auto_restart_interval_minutes
            .unwrap_or(prev_auto_interval);
        let validated_auto_interval =
            validate_auto_restart(new_auto_enabled, new_auto_interval)?;
        let validated_max_backups =
            validate_max_backups(req.max_backups.unwrap_or(prev_max_backups))?;

        updated.minecraft.memory = validated_memory;
        updated.minecraft.data_dir = expand_tilde(Path::new(data_dir_raw));
        updated.minecraft.backups_dir = expand_tilde(Path::new(backups_dir_raw));
        if let Some(j8) = java_8_raw {
            updated.minecraft.java_8_bin = expand_tilde(Path::new(j8));
        }
        updated.minecraft.java_17_bin = expand_tilde(Path::new(java_17_raw));
        updated.minecraft.java_21_bin = expand_tilde(Path::new(java_21_raw));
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
        .context("Error verificando copias de seguridad existentes")??;

        if needs_prune {
            let _guard = self.lifecycle_lock.lock().await;
            let dir = updated_backups_dir.clone();
            let pruned = tokio::task::spawn_blocking(move || {
                backups::enforce_retention_limit(&dir, validated_max_backups)
            })
            .await
            .context("Error aplicando retención inmediata de backups")??;
            if !pruned.is_empty() {
                self.push_system_message(
                    "WARN",
                    format!(
                        "Límite de copias de seguridad reducido a {}: eliminadas {} copia(s) más antigua(s) ({}).",
                        validated_max_backups,
                        pruned.len(),
                        pruned.join(", ")
                    ),
                )
                .await;
            }
        }

        self.refresh_ftp_available().await;
        self.push_system_message(
            "INFO",
            "Configuración del daemon actualizada en config.toml.",
        )
        .await;
        self.broadcast_status().await;

        Ok(self.get_daemon_config().await)
    }

    pub async fn accept_eula(&self) -> Result<()> {
        let data_dir = self.data_dir().await;
        accept_eula_in_dir(&data_dir)?;
        self.push_system_message("INFO", "EULA de Minecraft aceptado (eula=true en eula.txt).")
            .await;
        self.broadcast_status().await;
        Ok(())
    }

    pub async fn push_console_line(&self, stream: &str, text: String) {
        let level = detect_log_level(stream, &text);
        let line = {
            let mut rt = self.runtime.write().await;
            let id = rt.next_line_id;
            rt.next_line_id += 1;
            let line = ConsoleLine {
                id,
                timestamp: Utc::now(),
                level,
                stream: stream.to_string(),
                text: text.clone(),
            };
            if rt.console_buffer.len() >= CONSOLE_BUFFER_CAPACITY {
                rt.console_buffer.pop_front();
            }
            rt.console_buffer.push_back(line.clone());
            line
        };

        let _ = self.ws_tx.send(WsEvent::ConsoleLine { line });
        self.inspect_minecraft_log_line(&text).await;
    }

    pub async fn push_system_message(&self, level: &str, message: impl Into<String>) {
        let text = format!("[deneb-daemon/{}] {}", level, message.into());
        let line = {
            let mut rt = self.runtime.write().await;
            let id = rt.next_line_id;
            rt.next_line_id += 1;
            let line = ConsoleLine {
                id,
                timestamp: Utc::now(),
                level: level.to_string(),
                stream: "system".to_string(),
                text,
            };
            if rt.console_buffer.len() >= CONSOLE_BUFFER_CAPACITY {
                rt.console_buffer.pop_front();
            }
            rt.console_buffer.push_back(line.clone());
            line
        };
        let _ = self.ws_tx.send(WsEvent::ConsoleLine { line });
    }

    async fn inspect_minecraft_log_line(&self, line: &str) {
        // Detect server finished booting
        if line.contains("Done (") && line.contains("For help, type \"help\"") {
            let cfg = self.get_config().await;
            let changed = {
                let mut rt = self.runtime.write().await;
                if rt.status == ServerStatus::Starting {
                    rt.status = ServerStatus::Online;
                    rt.restore_locked = false;
                    if cfg.minecraft.auto_restart_enabled {
                        rt.next_auto_restart_at = Some(compute_next_restart_timestamp(
                            now_unix_secs(),
                            cfg.minecraft.auto_restart_interval_minutes,
                        ));
                    } else {
                        rt.next_auto_restart_at = None;
                    }
                    true
                } else {
                    false
                }
            };
            if changed {
                backups::clear_restore_lock(&cfg.minecraft.backups_dir);
                self.auto_restart_notify.notify_one();
                self.broadcast_status().await;
            }
        }

        // Parse player join / leave / list
        if let Some(event) = parse_player_event(line) {
            let players = {
                let mut rt = self.runtime.write().await;
                match event {
                    PlayerLogEvent::Joined(name) => {
                        rt.online_players.insert(name);
                    }
                    PlayerLogEvent::Left(name) => {
                        rt.online_players.remove(&name);
                    }
                    PlayerLogEvent::List(names) => {
                        rt.online_players = names.into_iter().collect();
                    }
                }
                rt.online_players.iter().cloned().collect::<Vec<_>>()
            };
            let _ = self
                .ws_tx
                .send(WsEvent::PlayersUpdated { online_players: players });
        }
    }

    pub async fn broadcast_status(&self) {
        let cfg = self.get_config().await;
        let (status, next_raw, restore_locked) = {
            let rt = self.runtime.read().await;
            (rt.status, rt.next_auto_restart_at, rt.restore_locked)
        };
        let ftp_available = *self.ftp_available.read().await;
        let installed_fabric = detect_fabric_jar(&cfg.minecraft);
        let server_jar_present = installed_fabric.jar_name.is_some();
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
            auto_restart_enabled: cfg.minecraft.auto_restart_enabled,
            auto_restart_interval_minutes: cfg.minecraft.auto_restart_interval_minutes,
            auto_restart_backup: cfg.minecraft.auto_restart_backup,
            max_backups: cfg.minecraft.max_backups,
            next_auto_restart_at,
            restore_locked,
        });
    }

    pub async fn start_server(self: &Arc<Self>) -> Result<()> {
        let _guard = self.lifecycle_lock.lock().await;
        self.start_server_locked().await
    }

    async fn start_server_locked(self: &Arc<Self>) -> Result<()> {
        {
            let rt = self.runtime.read().await;
            match rt.status {
                ServerStatus::Online | ServerStatus::Starting => {
                    bail!("El servidor ya está encendido o iniciando");
                }
                ServerStatus::Stopping => {
                    bail!("El servidor se está deteniendo, espera un momento");
                }
                ServerStatus::MaintenanceFtp => {
                    bail!("El modo Mantenimiento (FTP) está activo. Desactívalo primero para iniciar Minecraft.");
                }
                ServerStatus::Offline => {}
            }
        }

        let cfg = self.get_config().await;
        cfg.ensure_directories()?;
        let data_dir = &cfg.minecraft.data_dir;

        let fabric_info = detect_fabric_jar(&cfg.minecraft);
        let jar_name = fabric_info.jar_name.clone().ok_or_else(|| {
            anyhow!(
                "No se encontró ningún JAR de Fabric (fabric-server-mc.*.jar o fabric-server-launch.jar) en {}. Instálalo primero desde la pestaña Versiones Fabric.",
                data_dir.display()
            )
        })?;
        let jar_path = data_dir.join(&jar_name);
        let java_bin = PathBuf::from(&fabric_info.selected_java_bin);
        let java_major = java_major_from_label(&fabric_info.selected_java_label);

        if !java_bin.exists() {
            let requirement = match java_major {
                8 => "Eclipse Temurin 8 JRE (requerido para Minecraft 1.14 – 1.16.5)",
                17 => "Eclipse Temurin 17 JRE (requerido para Minecraft 1.17 – 1.20.4)",
                _ => "Eclipse Temurin 21 JRE (requerido para Minecraft >= 1.20.5)",
            };
            bail!(
                "Falta {}: no se encontró el ejecutable de Java en {}. Instálalo en el servidor o ajusta la ruta en Ajustes → Servidor (Daemon).",
                requirement,
                java_bin.display()
            );
        }

        let mem = cfg.effective_memory();
        let jvm_args = filter_jvm_args_for_java(&cfg.minecraft.jvm_args, java_major);
        let mut cmd = Command::new(&java_bin);
        cmd.current_dir(data_dir)
            .arg("-Xms2G")
            .arg(format!("-Xmx{}", mem))
            .args(&jvm_args)
            .arg("-jar")
            .arg(&jar_path)
            .arg("nogui")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(false);

        info!(
            "Iniciando Fabric ({}) con {} ({}) y memoria -Xms2G -Xmx{}",
            jar_name,
            fabric_info.selected_java_label,
            java_bin.display(),
            mem
        );

        let mut child = cmd.spawn().with_context(|| {
            format!(
                "Error al lanzar Java ({}) con {}",
                java_bin.display(),
                jar_path.display()
            )
        })?;

        let pid = child.id();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (kill_tx, mut kill_rx) = oneshot::channel::<()>();
        let exit_notify = Arc::new(Notify::new());

        {
            let mut rt = self.runtime.write().await;
            rt.status = ServerStatus::Starting;
            rt.stdin = stdin;
            rt.pid = pid;
            rt.started_at = Some(Utc::now());
            rt.next_auto_restart_at = None;
            rt.online_players.clear();
            rt.kill_tx = Some(kill_tx);
            rt.exit_notify = Some(exit_notify.clone());
        }
        self.auto_restart_notify.notify_one();

        self.push_system_message(
            "INFO",
            format!(
                "Lanzando {} con {} (RAM -Xms2G -Xmx{}, PID {:?})",
                jar_name, fabric_info.selected_java_label, mem, pid
            ),
        )
        .await;
        self.broadcast_status().await;

        if let Some(out) = stdout {
            let mgr = Arc::clone(self);
            tokio::spawn(async move {
                let mut reader = BufReader::new(out).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    mgr.push_console_line("stdout", line).await;
                }
            });
        }

        if let Some(err) = stderr {
            let mgr = Arc::clone(self);
            tokio::spawn(async move {
                let mut reader = BufReader::new(err).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    mgr.push_console_line("stderr", line).await;
                }
            });
        }

        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            let exit_status = tokio::select! {
                res = child.wait() => res,
                _ = &mut kill_rx => {
                    warn!("Forzando cierre (SIGKILL) del proceso Minecraft PID {:?}", pid);
                    let _ = child.kill().await;
                    child.wait().await
                }
            };

            match &exit_status {
                Ok(status) => {
                    info!("Proceso Minecraft terminó con estado: {}", status);
                    mgr.push_system_message(
                        "INFO",
                        format!("Proceso Minecraft finalizado ({}).", status),
                    )
                    .await;
                }
                Err(e) => {
                    error!("Error esperando al proceso Minecraft: {}", e);
                    mgr.push_system_message(
                        "ERROR",
                        format!("Error en el proceso Minecraft: {}", e),
                    )
                    .await;
                }
            }

            {
                let mut rt = mgr.runtime.write().await;
                rt.stdin = None;
                rt.pid = None;
                rt.started_at = None;
                rt.next_auto_restart_at = None;
                rt.kill_tx = None;
                rt.online_players.clear();
                rt.latest_metrics.java_pid = None;
                rt.latest_metrics.java_rss_bytes = 0;
                rt.latest_metrics.mc_uptime_secs = 0;
                if rt.status != ServerStatus::MaintenanceFtp {
                    rt.status = ServerStatus::Offline;
                }
                rt.exit_notify = None;
            }

            mgr.auto_restart_notify.notify_one();
            exit_notify.notify_waiters();
            mgr.broadcast_status().await;
            let _ = mgr
                .ws_tx
                .send(WsEvent::PlayersUpdated { online_players: vec![] });
        });

        Ok(())
    }

    pub async fn send_command(&self, raw_cmd: &str) -> Result<()> {
        let clean = raw_cmd.replace(['\r', '\n'], "").trim().to_string();
        if clean.is_empty() {
            bail!("Comando vacío");
        }

        let mut rt = self.runtime.write().await;
        let stdin = rt
            .stdin
            .as_mut()
            .ok_or_else(|| anyhow!("El servidor no está ejecutándose"))?;
        stdin
            .write_all(format!("{}\n", clean).as_bytes())
            .await
            .context("Error escribiendo comando en stdin de Java")?;
        stdin.flush().await.ok();
        drop(rt);

        self.push_system_message("INFO", format!("> {}", clean))
            .await;
        Ok(())
    }

    pub async fn stop_server(self: &Arc<Self>) -> Result<()> {
        let _guard = self.lifecycle_lock.lock().await;
        self.stop_server_locked().await
    }

    async fn stop_server_locked(self: &Arc<Self>) -> Result<()> {
        let exit_notify = {
            let mut rt = self.runtime.write().await;
            match rt.status {
                ServerStatus::Offline | ServerStatus::MaintenanceFtp => {
                    return Ok(());
                }
                ServerStatus::Starting | ServerStatus::Online | ServerStatus::Stopping => {
                    rt.status = ServerStatus::Stopping;
                    rt.next_auto_restart_at = None;
                    rt.exit_notify.clone()
                }
            }
        };
        self.auto_restart_notify.notify_one();

        let stop_timeout_secs = self.config.read().await.minecraft.stop_timeout_secs;

        self.broadcast_status().await;
        self.push_system_message(
            "INFO",
            "Iniciando apagado limpio: enviando save-all y stop...",
        )
        .await;

        let _ = self.send_command_internal("save-all").await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let _ = self.send_command_internal("stop").await;

        if let Some(notify) = exit_notify {
            let timeout = Duration::from_secs(stop_timeout_secs);
            if tokio::time::timeout(timeout, notify.notified())
                .await
                .is_err()
            {
                self.push_system_message(
                    "WARN",
                    format!(
                        "Timeout de {}s superado esperando cierre limpio. Forzando cierre de Java...",
                        stop_timeout_secs
                    ),
                )
                .await;
                let kill_tx = self.runtime.write().await.kill_tx.take();
                if let Some(tx) = kill_tx {
                    let _ = tx.send(());
                }
                let _ = tokio::time::timeout(Duration::from_secs(10), notify.notified()).await;
            }
        }

        Ok(())
    }

    async fn send_command_internal(&self, cmd: &str) -> Result<()> {
        let mut rt = self.runtime.write().await;
        if let Some(stdin) = rt.stdin.as_mut() {
            stdin.write_all(format!("{}\n", cmd).as_bytes()).await?;
            stdin.flush().await.ok();
        }
        Ok(())
    }

    pub async fn restart_server(self: &Arc<Self>) -> Result<()> {
        let _guard = self.lifecycle_lock.lock().await;
        let status = self.runtime.read().await.status;
        if status == ServerStatus::MaintenanceFtp {
            bail!("El modo Mantenimiento (FTP) está activo. Desactívalo para reiniciar Minecraft.");
        }
        if status != ServerStatus::Offline {
            self.stop_server_locked().await?;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        self.start_server_locked().await
    }

    async fn create_backup_locked(&self) -> Result<BackupItem> {
        let status = self.runtime.read().await.status;
        if status != ServerStatus::Offline {
            bail!(
                "El servidor debe estar completamente detenido (OFFLINE) para crear una copia de seguridad. Estado actual: {:?}",
                status
            );
        }

        let cfg = self.get_config().await;
        let data_dir = cfg.minecraft.data_dir.clone();
        let backups_dir = cfg.minecraft.backups_dir.clone();
        let max_backups = cfg.minecraft.max_backups;

        self.push_system_message(
            "INFO",
            "Creando copia de seguridad (.tar.gz) con el servidor detenido...",
        )
        .await;

        let item = tokio::task::spawn_blocking(move || {
            backups::create_backup_sync(&data_dir, &backups_dir, max_backups)
        })
        .await
        .context("Error en el hilo de compresión de copia de seguridad")??;

        self.push_system_message(
            "INFO",
            format!("Copia de seguridad completada: {}", item.filename),
        )
        .await;

        Ok(item)
    }

    pub async fn stop_server_with_backup(self: &Arc<Self>) -> Result<BackupItem> {
        let _guard = self.lifecycle_lock.lock().await;
        let status = self.runtime.read().await.status;
        if status == ServerStatus::MaintenanceFtp {
            bail!("El modo Mantenimiento (FTP) está activo. Desactívalo primero.");
        }
        if status != ServerStatus::Offline {
            self.stop_server_locked().await?;
        }
        let item = self.create_backup_locked().await?;
        self.broadcast_status().await;
        Ok(item)
    }

    pub async fn restart_server_with_backup(self: &Arc<Self>) -> Result<BackupItem> {
        let _guard = self.lifecycle_lock.lock().await;
        let status = self.runtime.read().await.status;
        if status == ServerStatus::MaintenanceFtp {
            bail!("El modo Mantenimiento (FTP) está activo. Desactívalo para reiniciar Minecraft.");
        }
        if status != ServerStatus::Offline {
            self.stop_server_locked().await?;
        }
        let item = self.create_backup_locked().await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
        self.start_server_locked().await?;
        Ok(item)
    }

    pub async fn list_backups(&self) -> Result<BackupsListResponse> {
        let cfg = self.get_config().await;
        let backups_dir = cfg.minecraft.backups_dir.clone();
        let restore_locked = self.runtime.read().await.restore_locked;
        let backups = tokio::task::spawn_blocking(move || backups::list_backups(&backups_dir))
            .await
            .context("Error listando copias de seguridad")??;
        Ok(BackupsListResponse {
            backups,
            restore_locked,
            max_backups: cfg.minecraft.max_backups,
        })
    }

    pub async fn restore_backup(self: &Arc<Self>, filename: &str) -> Result<()> {
        let _guard = self.lifecycle_lock.lock().await;
        let (status, restore_locked) = {
            let rt = self.runtime.read().await;
            (rt.status, rt.restore_locked)
        };

        if status != ServerStatus::Offline {
            bail!("El servidor debe estar completamente apagado (OFFLINE) para restaurar una copia de seguridad.");
        }
        if restore_locked {
            bail!("Restauración bloqueada: debes iniciar el servidor al menos una vez antes de poder restaurar otra copia de seguridad.");
        }

        let cfg = self.get_config().await;
        let data_dir = cfg.minecraft.data_dir.clone();
        let backups_dir = cfg.minecraft.backups_dir.clone();
        let fname = filename.to_string();

        self.push_system_message(
            "WARN",
            format!("Restaurando copia de seguridad {}...", fname),
        )
        .await;

        tokio::task::spawn_blocking(move || {
            backups::restore_backup_sync(&data_dir, &backups_dir, &fname)
        })
        .await
        .context("Error en el hilo de restauración")??;

        {
            let mut rt = self.runtime.write().await;
            rt.restore_locked = true;
            rt.online_players.clear();
        }

        self.push_system_message(
            "INFO",
            format!(
                "Copia de seguridad {} restaurada. Botón de restauración bloqueado hasta el próximo encendido del servidor.",
                filename
            ),
        )
        .await;
        self.broadcast_status().await;
        Ok(())
    }

    pub async fn delete_backup(&self, filename: &str) -> Result<()> {
        let _guard = self.lifecycle_lock.lock().await;
        let cfg = self.get_config().await;
        let backups_dir = cfg.minecraft.backups_dir.clone();
        let fname = filename.to_string();

        tokio::task::spawn_blocking(move || backups::delete_backup(&backups_dir, &fname))
            .await
            .context("Error eliminando copia de seguridad")??;

        self.push_system_message(
            "INFO",
            format!("Copia de seguridad eliminada: {}", filename),
        )
        .await;
        Ok(())
    }

    pub async fn enable_maintenance_ftp(self: &Arc<Self>) -> Result<()> {
        let _guard = self.lifecycle_lock.lock().await;

        if !self.refresh_ftp_available().await {
            bail!("Modo Mantenimiento no disponible: falta instalar vsftpd o configurar la regla NOPASSWD en sudoers en el servidor.");
        }

        let status = self.runtime.read().await.status;
        if status == ServerStatus::MaintenanceFtp {
            return Ok(());
        }

        // Only stops THIS instance's child Java process without touching other Deneb instances
        if status != ServerStatus::Offline {
            self.push_system_message(
                "WARN",
                "Modo Mantenimiento FTP solicitado: deteniendo únicamente esta instancia de Minecraft limpiamente...",
            )
            .await;
            self.stop_server_locked().await?;
        }

        let cfg = self.get_config().await;
        self.push_system_message("INFO", format!("Iniciando servicio {}...", cfg.ftp.service_name))
            .await;
        ftp::start_ftp(&cfg.ftp).await?;

        {
            let mut rt = self.runtime.write().await;
            rt.status = ServerStatus::MaintenanceFtp;
            rt.next_auto_restart_at = None;
        }
        self.auto_restart_notify.notify_one();

        self.push_system_message(
            "INFO",
            format!(
                "Modo Mantenimiento FTP ACTIVO (puerto {}, usuario {}, carpeta {}).",
                cfg.ftp.ftp_port,
                cfg.ftp.ftp_user,
                relative_to_home(&cfg.minecraft.data_dir)
            ),
        )
        .await;
        self.broadcast_status().await;

        Ok(())
    }

    pub async fn disable_maintenance_ftp(self: &Arc<Self>) -> Result<()> {
        let _guard = self.lifecycle_lock.lock().await;

        let cfg = self.get_config().await;
        self.push_system_message("INFO", format!("Deteniendo servicio {}...", cfg.ftp.service_name))
            .await;
        ftp::stop_ftp(&cfg.ftp).await?;

        {
            let mut rt = self.runtime.write().await;
            if rt.status == ServerStatus::MaintenanceFtp {
                rt.status = ServerStatus::Offline;
            }
        }
        self.broadcast_status().await;

        let installed = detect_fabric_jar(&cfg.minecraft);
        let eula_ok = is_eula_accepted(&cfg.minecraft.data_dir);

        if installed.jar_name.is_some() && eula_ok {
            self.push_system_message(
                "INFO",
                "FTP desactivado. Iniciando automáticamente servidor Minecraft Fabric...",
            )
            .await;
            self.start_server_locked().await?;
        } else {
            self.push_system_message(
                "INFO",
                "FTP desactivado. Instala Fabric y acepta el EULA antes de encender Minecraft.",
            )
            .await;
        }

        Ok(())
    }

    async fn is_auto_restart_target_valid(&self, expected_target: u64) -> bool {
        let cfg = self.get_config().await;
        if !cfg.minecraft.auto_restart_enabled {
            return false;
        }
        let rt = self.runtime.read().await;
        rt.status == ServerStatus::Online && rt.next_auto_restart_at == Some(expected_target)
    }

    async fn execute_scheduled_restart(self: &Arc<Self>, expected_target: u64) {
        // Avoid overlapping with any manual stop, restart, Fabric update, or Maintenance FTP
        let Ok(_guard) = self.lifecycle_lock.try_lock() else {
            info!(
                "Reinicio automático omitido porque ya hay una operación de ciclo de vida en curso."
            );
            return;
        };

        if !self.is_auto_restart_target_valid(expected_target).await {
            return;
        }

        {
            let mut rt = self.runtime.write().await;
            rt.next_auto_restart_at = None;
        }

        let _ = self.send_command(AUTO_RESTART_FINAL_CHAT_CMD).await;
        tokio::time::sleep(Duration::from_millis(350)).await;

        self.push_system_message(
            "INFO",
            "Ejecutando reinicio automático programado (save-all → stop → inicio)...",
        )
        .await;

        if let Err(e) = self.stop_server_locked().await {
            error!("Error deteniendo Minecraft durante reinicio automático: {}", e);
            return;
        }

        tokio::time::sleep(Duration::from_secs(1)).await;

        // Abort restart if server entered MaintenanceFtp meanwhile
        if self.runtime.read().await.status != ServerStatus::Offline {
            return;
        }

        let cfg = self.get_config().await;
        if cfg.minecraft.auto_restart_backup {
            if let Err(e) = self.create_backup_locked().await {
                error!(
                    "Error creando copia de seguridad durante reinicio automático: {}",
                    e
                );
                self.push_system_message(
                    "ERROR",
                    format!(
                        "Error creando copia de seguridad antes del reinicio automático: {}",
                        e
                    ),
                )
                .await;
            }
        }

        if let Err(e) = self.start_server_locked().await {
            error!(
                "Error iniciando Minecraft tras reinicio automático programado: {}",
                e
            );
            self.push_system_message(
                "ERROR",
                format!("No se pudo reiniciar Minecraft automáticamente: {}", e),
            )
            .await;
        }
    }
}

/// Spawns the per-instance background scheduler for scheduled automatic restarts.
pub fn spawn_auto_restart_task(manager: Arc<ServerManager>) {
    tokio::spawn(async move {
        loop {
            let (status, enabled, next_at) = {
                let cfg = manager.get_config().await;
                let rt = manager.runtime.read().await;
                (
                    rt.status,
                    cfg.minecraft.auto_restart_enabled,
                    rt.next_auto_restart_at,
                )
            };

            let Some(target_secs) = next_at else {
                manager.auto_restart_notify.notified().await;
                continue;
            };

            if status != ServerStatus::Online || !enabled {
                manager.auto_restart_notify.notified().await;
                continue;
            }

            let target_ms = target_secs.saturating_mul(1000);
            let countdown_start_ms = target_secs.saturating_sub(60).saturating_mul(1000);
            let now_ms = now_unix_millis();

            // Sleep until T - 60s, waking immediately on any config or status change
            if now_ms < countdown_start_ms {
                let wait = Duration::from_millis(countdown_start_ms - now_ms);
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = manager.auto_restart_notify.notified() => {
                        continue;
                    }
                }
                continue;
            }

            // Inside final 60-second countdown sequence
            let mut aborted = false;
            for &(secs_before, chat_cmd) in AUTO_RESTART_COUNTDOWN_STEPS {
                let step_ms = target_secs.saturating_sub(secs_before).saturating_mul(1000);
                let cur_ms = now_unix_millis();
                if cur_ms < step_ms {
                    let wait = Duration::from_millis(step_ms - cur_ms);
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = manager.auto_restart_notify.notified() => {
                            aborted = true;
                            break;
                        }
                    }
                }

                if !manager.is_auto_restart_target_valid(target_secs).await {
                    aborted = true;
                    break;
                }

                if let Err(e) = manager.send_command(chat_cmd).await {
                    warn!("No se pudo enviar aviso de reinicio automático: {}", e);
                    aborted = true;
                    break;
                }
            }

            if aborted {
                continue;
            }

            // Wait until T = 0s
            let cur_ms = now_unix_millis();
            if cur_ms < target_ms {
                let wait = Duration::from_millis(target_ms - cur_ms);
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = manager.auto_restart_notify.notified() => {
                        continue;
                    }
                }
            }

            if !manager.is_auto_restart_target_valid(target_secs).await {
                continue;
            }

            manager.execute_scheduled_restart(target_secs).await;
        }
    });
}

pub fn is_eula_accepted(data_dir: &Path) -> bool {
    let eula_path = data_dir.join("eula.txt");
    let Ok(content) = fs::read_to_string(eula_path) else {
        return false;
    };
    content.lines().any(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return false;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            k.trim().eq_ignore_ascii_case("eula") && v.trim().eq_ignore_ascii_case("true")
        } else {
            false
        }
    })
}

pub fn accept_eula_in_dir(data_dir: &Path) -> Result<()> {
    fs::create_dir_all(data_dir)
        .with_context(|| format!("No se pudo crear {}", data_dir.display()))?;
    let eula_path = data_dir.join("eula.txt");
    let content = format!(
        "#By changing the setting below to TRUE you are indicating your agreement to our EULA (https://aka.ms/MinecraftEULA).\n#Accepted via Deneb on {}\neula=true\n",
        Utc::now().to_rfc3339()
    );
    fs::write(&eula_path, content)
        .with_context(|| format!("No se pudo escribir {}", eula_path.display()))?;
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum PlayerLogEvent {
    Joined(String),
    Left(String),
    List(Vec<String>),
}

pub fn parse_player_event(line: &str) -> Option<PlayerLogEvent> {
    static JOIN_RE: OnceLock<Regex> = OnceLock::new();
    static LEAVE_RE: OnceLock<Regex> = OnceLock::new();
    static LIST_RE: OnceLock<Regex> = OnceLock::new();

    let join_re = JOIN_RE
        .get_or_init(|| Regex::new(r"\]:\s+([A-Za-z0-9_]{1,16}) joined the game\s*$").unwrap());
    if let Some(caps) = join_re.captures(line) {
        return Some(PlayerLogEvent::Joined(caps[1].to_string()));
    }

    let leave_re = LEAVE_RE
        .get_or_init(|| Regex::new(r"\]:\s+([A-Za-z0-9_]{1,16}) left the game\s*$").unwrap());
    if let Some(caps) = leave_re.captures(line) {
        return Some(PlayerLogEvent::Left(caps[1].to_string()));
    }

    let list_re = LIST_RE.get_or_init(|| {
        Regex::new(r"\]:\s+There are \d+ of a max of \d+ players online:\s*(.*)$").unwrap()
    });
    if let Some(caps) = list_re.captures(line) {
        let raw = caps[1].trim();
        let names = if raw.is_empty() {
            vec![]
        } else {
            raw.split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        };
        return Some(PlayerLogEvent::List(names));
    }

    None
}

pub fn detect_log_level(stream: &str, line: &str) -> String {
    if line.contains("/ERROR]") || line.contains("/FATAL]") || line.contains("Exception") {
        "ERROR".to_string()
    } else if line.contains("/WARN]") {
        "WARN".to_string()
    } else if line.contains("/INFO]") {
        "INFO".to_string()
    } else if line.contains("/DEBUG]") {
        "DEBUG".to_string()
    } else if stream == "stderr" {
        "ERROR".to_string()
    } else {
        "INFO".to_string()
    }
}

pub fn parse_mc_version_tuple(mc_version: &str) -> Option<(u32, u32, u32)> {
    static VER_RE: OnceLock<Regex> = OnceLock::new();
    let re = VER_RE.get_or_init(|| Regex::new(r"^(\d+)\.(\d+)(?:\.(\d+))?").unwrap());
    let caps = re.captures(mc_version)?;
    let major: u32 = caps.get(1)?.as_str().parse().ok()?;
    let minor: u32 = caps.get(2)?.as_str().parse().ok()?;
    let patch: u32 = caps
        .get(3)
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(0);
    Some((major, minor, patch))
}

pub fn java_major_from_label(label: &str) -> u8 {
    if label.contains("8") {
        8
    } else if label.contains("17") {
        17
    } else {
        21
    }
}

/// Filters JVM arguments for the selected Java major version.
/// - Always removes `-XX:+AlwaysPreTouch` (Deneb dynamic heap policy).
/// - For Java 8, removes Java 9+ options that would abort HotSpot 8 with `Unrecognized VM option`
///   and ensures `-XX:+UnlockExperimentalVMOptions` precedes experimental G1GC options.
pub fn filter_jvm_args_for_java(jvm_args: &[String], java_major: u8) -> Vec<String> {
    let mut filtered: Vec<String> = jvm_args
        .iter()
        .filter(|arg| {
            let s = arg.trim();
            if s.is_empty() || s == "-XX:+AlwaysPreTouch" {
                return false;
            }
            if java_major == 8 {
                let incompatible_java8 = s.starts_with("--add-opens")
                    || s.starts_with("--add-exports")
                    || s.starts_with("--add-modules")
                    || s.starts_with("--enable-native-access")
                    || s == "--enable-preview"
                    || s.starts_with("-Xlog:")
                    || s == "-XX:+UseZGC"
                    || s == "-XX:+ZGenerational"
                    || s == "-XX:+UseShenandoahGC"
                    || s.starts_with("-XX:SoftMaxHeapSize")
                    || s.starts_with("-XX:G1PeriodicGCInterval");
                if incompatible_java8 {
                    return false;
                }
            }
            true
        })
        .cloned()
        .collect();

    if java_major == 8 {
        let uses_experimental_g1 = filtered.iter().any(|s| {
            s.starts_with("-XX:G1NewSizePercent")
                || s.starts_with("-XX:G1MaxNewSizePercent")
                || s.starts_with("-XX:G1MixedGCLiveThresholdPercent")
        });
        if uses_experimental_g1 {
            let unlock_flag = "-XX:+UnlockExperimentalVMOptions";
            let unlock_pos = filtered.iter().position(|s| s == unlock_flag);
            let first_exp_pos = filtered.iter().position(|s| {
                s.starts_with("-XX:G1NewSizePercent")
                    || s.starts_with("-XX:G1MaxNewSizePercent")
                    || s.starts_with("-XX:G1MixedGCLiveThresholdPercent")
            });
            match (unlock_pos, first_exp_pos) {
                (None, Some(exp_idx)) => {
                    filtered.insert(exp_idx, unlock_flag.to_string());
                }
                (Some(u_idx), Some(exp_idx)) if u_idx > exp_idx => {
                    let item = filtered.remove(u_idx);
                    filtered.insert(exp_idx, item);
                }
                _ => {}
            }
        }
    }

    filtered
}

/// Selects Temurin 8 for MC 1.14–1.16.x, Temurin 17 for MC 1.17–1.20.4,
/// and Temurin 21 for MC >= 1.20.5.
pub fn select_java_for_mc<'a>(
    mc_version: Option<&str>,
    cfg: &'a MinecraftConfig,
) -> (&'a Path, &'static str) {
    if let Some(ver_str) = mc_version {
        if let Some(tuple) = parse_mc_version_tuple(ver_str) {
            if tuple < (1, 17, 0) {
                return (cfg.java_8_bin.as_path(), "Temurin 8 JRE");
            } else if tuple < (1, 20, 5) {
                return (cfg.java_17_bin.as_path(), "Temurin 17 JRE");
            } else {
                return (cfg.java_21_bin.as_path(), "Temurin 21 JRE");
            }
        }
    }
    // Default to Java 21 when unknown (modern Fabric)
    (cfg.java_21_bin.as_path(), "Temurin 21 JRE")
}

pub fn parse_fabric_jar_metadata(
    filename: &str,
) -> (Option<String>, Option<String>, Option<String>) {
    static JAR_RE: OnceLock<Regex> = OnceLock::new();
    let re = JAR_RE.get_or_init(|| {
        Regex::new(
            r"^fabric-server-mc\.([0-9A-Za-z._+-]+)-loader\.([0-9A-Za-z._+-]+)-launcher\.([0-9A-Za-z._+-]+)\.jar$",
        )
        .unwrap()
    });

    if let Some(caps) = re.captures(filename) {
        return (
            Some(caps[1].to_string()),
            Some(caps[2].to_string()),
            Some(caps[3].to_string()),
        );
    }

    static MC_ONLY_RE: OnceLock<Regex> = OnceLock::new();
    let mc_re =
        MC_ONLY_RE.get_or_init(|| Regex::new(r"fabric-server-mc\.(\d+\.\d+(?:\.\d+)?)").unwrap());
    let mc = mc_re.captures(filename).map(|c| c[1].to_string());
    (mc, None, None)
}

pub fn detect_fabric_jar(cfg: &MinecraftConfig) -> InstalledFabricInfo {
    let mut candidates: Vec<(String, std::time::SystemTime)> = Vec::new();
    let mut has_launch_jar = false;

    if let Ok(entries) = fs::read_dir(&cfg.data_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("fabric-server-mc.") && name.ends_with(".jar") {
                let mtime = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                candidates.push((name, mtime));
            } else if name == "fabric-server-launch.jar" {
                has_launch_jar = true;
            }
        }
    }

    candidates.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));

    let jar_name = if let Some((best, _)) = candidates.into_iter().next() {
        Some(best)
    } else if has_launch_jar {
        Some("fabric-server-launch.jar".to_string())
    } else {
        None
    };

    let (mc_version, loader_version, launcher_version) = match &jar_name {
        Some(name) => parse_fabric_jar_metadata(name),
        None => (None, None, None),
    };

    let (java_bin, java_label) = select_java_for_mc(mc_version.as_deref(), cfg);

    InstalledFabricInfo {
        jar_name,
        mc_version,
        loader_version,
        launcher_version,
        selected_java_bin: java_bin.display().to_string(),
        selected_java_label: java_label.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_jvm_args;

    fn test_mc_cfg() -> MinecraftConfig {
        MinecraftConfig {
            data_dir: PathBuf::from("/tmp/deneb-test/server"),
            backups_dir: PathBuf::from("/tmp/deneb-test/backups"),
            java_8_bin: PathBuf::from("/opt/temurin-8-jre/bin/java"),
            java_17_bin: PathBuf::from("/opt/temurin-17-jre/bin/java"),
            java_21_bin: PathBuf::from("/opt/temurin-21-jre/bin/java"),
            memory: "auto".to_string(),
            stop_timeout_secs: 45,
            auto_restart_enabled: false,
            auto_restart_interval_minutes: 360,
            auto_restart_backup: false,
            max_backups: 2,
            jvm_args: default_jvm_args(),
        }
    }

    #[test]
    fn test_java_8_jvm_flags_filtering() {
        let mut args = default_jvm_args();
        args.push("-XX:+AlwaysPreTouch".to_string());
        args.push("--add-modules=jdk.incubator.vector".to_string());
        args.push("-Xlog:gc*:file=gc.log".to_string());
        args.push("-XX:+UseZGC".to_string());

        let j8_args = filter_jvm_args_for_java(&args, 8);
        assert!(!j8_args.iter().any(|a| a == "-XX:+AlwaysPreTouch"));
        assert!(!j8_args.iter().any(|a| a.starts_with("--add-modules")));
        assert!(!j8_args.iter().any(|a| a.starts_with("-Xlog:")));
        assert!(!j8_args.iter().any(|a| a == "-XX:+UseZGC"));

        let unlock_idx = j8_args
            .iter()
            .position(|a| a == "-XX:+UnlockExperimentalVMOptions")
            .expect("UnlockExperimentalVMOptions should be present");
        let new_size_idx = j8_args
            .iter()
            .position(|a| a.starts_with("-XX:G1NewSizePercent"))
            .expect("G1NewSizePercent should be present");
        assert!(unlock_idx < new_size_idx);
    }

    #[test]
    fn test_auto_restart_countdown_sequence() {
        let secs: Vec<u64> = AUTO_RESTART_COUNTDOWN_STEPS.iter().map(|(s, _)| *s).collect();
        assert_eq!(secs, vec![60, 30, 15, 5, 4, 3, 2, 1]);
        assert_eq!(
            AUTO_RESTART_COUNTDOWN_STEPS[0].1,
            "say [Deneb] Reinicio automatico del servidor en 1 minuto."
        );
        assert_eq!(
            AUTO_RESTART_COUNTDOWN_STEPS[7].1,
            "say [Deneb] Reinicio automatico en 1..."
        );
        assert_eq!(
            AUTO_RESTART_FINAL_CHAT_CMD,
            "say [Deneb] Guardando mundo y reiniciando servidor ahora..."
        );
    }

    #[test]
    fn test_java_version_selection() {
        let cfg = test_mc_cfg();

        assert_eq!(
            select_java_for_mc(Some("1.14"), &cfg).0,
            Path::new("/opt/temurin-8-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.14.4"), &cfg).0,
            Path::new("/opt/temurin-8-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.15.2"), &cfg).0,
            Path::new("/opt/temurin-8-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.16.5"), &cfg).0,
            Path::new("/opt/temurin-8-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.17"), &cfg).0,
            Path::new("/opt/temurin-17-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.17.1"), &cfg).0,
            Path::new("/opt/temurin-17-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.20.4"), &cfg).0,
            Path::new("/opt/temurin-17-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.20.5"), &cfg).0,
            Path::new("/opt/temurin-21-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.21"), &cfg).0,
            Path::new("/opt/temurin-21-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.21.4"), &cfg).0,
            Path::new("/opt/temurin-21-jre/bin/java")
        );
    }

    #[test]
    fn test_parse_fabric_jar_name() {
        let (mc, loader, launcher) =
            parse_fabric_jar_metadata("fabric-server-mc.1.17.1-loader.0.19.3-launcher.1.1.1.jar");
        assert_eq!(mc.as_deref(), Some("1.17.1"));
        assert_eq!(loader.as_deref(), Some("0.19.3"));
        assert_eq!(launcher.as_deref(), Some("1.1.1"));
    }

    #[test]
    fn test_parse_player_events() {
        assert_eq!(
            parse_player_event("[12:34:56] [Server thread/INFO]: Steve joined the game"),
            Some(PlayerLogEvent::Joined("Steve".into()))
        );
        assert_eq!(
            parse_player_event("[12:35:00] [Server thread/INFO]: Steve left the game"),
            Some(PlayerLogEvent::Left("Steve".into()))
        );
        assert_eq!(
            parse_player_event(
                "[12:35:05] [Server thread/INFO]: There are 2 of a max of 20 players online: Steve, Alex"
            ),
            Some(PlayerLogEvent::List(vec!["Steve".into(), "Alex".into()]))
        );
    }
}
