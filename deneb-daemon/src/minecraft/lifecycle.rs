use super::fabric_detect::{
    detect_server_software, filter_jvm_args_for_java, is_safe_relative_args_file,
    java_major_from_label,
};
use super::ServerManager;
use crate::backups;
use crate::config::relative_to_home;
use crate::ftp;
use crate::models::{BackupItem, BackupsListResponse, LaunchMode, ServerStatus, WsEvent};
use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{oneshot, Notify};
use tracing::{error, info, warn};

impl ServerManager {
    pub async fn start_server(self: &Arc<Self>) -> Result<()> {
        let _guard = self.lifecycle_lock.lock().await;
        self.start_server_locked().await
    }

    pub(crate) async fn start_server_locked(self: &Arc<Self>) -> Result<()> {
        {
            let rt = self.runtime.read().await;
            match rt.status {
                ServerStatus::Online | ServerStatus::Starting => {
                    bail!("Server is already running or starting");
                }
                ServerStatus::Stopping => {
                    bail!("Server is currently stopping; please wait a moment");
                }
                ServerStatus::MaintenanceFtp => {
                    bail!("FTP Maintenance Mode is active. Disable it first to start Minecraft.");
                }
                ServerStatus::Offline => {}
            }
        }

        let cfg = self.get_config().await;
        cfg.ensure_directories()?;
        let data_dir = &cfg.minecraft.data_dir;

        let software_info = detect_server_software(&cfg.minecraft);
        if !software_info.is_installed() {
            bail!(
                "No server software found in {}. Install Vanilla, Paper, Fabric, Forge, or NeoForge from the Server Software tab.",
                data_dir.display()
            );
        }
        let engine_label = software_info
            .engine
            .map(|e| e.display_name())
            .unwrap_or("Minecraft");
        let java_bin = PathBuf::from(&software_info.selected_java_bin);
        let java_major = if software_info.selected_java_major > 0 {
            software_info.selected_java_major
        } else {
            java_major_from_label(&software_info.selected_java_label)
        };

        if !java_bin.exists() {
            let requirement = match java_major {
                8 => "Eclipse Temurin 8 (required for Minecraft 1.0 - 1.16.5)",
                16 => "Eclipse Temurin 16 (required for Minecraft 1.17 - 1.17.1)",
                17 => "Eclipse Temurin 17 (required for Minecraft 1.18 - 1.20.4)",
                25 => "Eclipse Temurin 25 (required for Minecraft 26.1+)",
                _ => "Eclipse Temurin 21 (required for Minecraft 1.20.5 - 1.21.11)",
            };
            bail!(
                "Missing {}: Java executable not found at {}. Install it on demand from Settings -> Server (Daemon) -> Java Runtimes.",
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
            .args(&jvm_args);

        let launch_target_desc = match software_info.launch_mode {
            LaunchMode::ArgsFile => {
                let rel_args = software_info
                    .args_file
                    .clone()
                    .ok_or_else(|| anyhow!("Missing unix_args.txt path in engine manifest"))?;
                if !is_safe_relative_args_file(&rel_args) {
                    bail!("Unsafe unix_args.txt path in engine manifest: '{}'", rel_args);
                }
                let full_args_path = data_dir.join(&rel_args);
                if !full_args_path.is_file() {
                    bail!(
                        "Expected launch args file not found at {}. Reinstall from the Server Software tab.",
                        full_args_path.display()
                    );
                }
                cmd.arg(format!("@{}", rel_args)).arg("nogui");
                format!("@{}", rel_args)
            }
            LaunchMode::Jar => {
                let jar_name = software_info.jar_name.clone().ok_or_else(|| {
                    anyhow!(
                        "No server JAR found in {}. Install Vanilla, Paper, Fabric, Forge, or NeoForge from the Server Software tab.",
                        data_dir.display()
                    )
                })?;
                let jar_path = data_dir.join(&jar_name);
                cmd.arg("-jar").arg(&jar_path).arg("nogui");
                jar_name
            }
        };

        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(false);

        info!(
            "Starting {} ({}) with {} ({}) and memory -Xms2G -Xmx{}",
            engine_label,
            launch_target_desc,
            software_info.selected_java_label,
            java_bin.display(),
            mem
        );

        let mut child = cmd.spawn().with_context(|| {
            format!(
                "Failed to spawn Java ({}) with {}",
                java_bin.display(),
                launch_target_desc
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
            rt.active_java_major = Some(java_major);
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
                "Launching {} ({}) with {} (RAM -Xms2G -Xmx{}, PID {:?})",
                engine_label, launch_target_desc, software_info.selected_java_label, mem, pid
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
                    warn!("Force-killing (SIGKILL) Minecraft process PID {:?}", pid);
                    let _ = child.kill().await;
                    child.wait().await
                }
            };

            match &exit_status {
                Ok(status) => {
                    info!("Minecraft process exited with status: {}", status);
                    mgr.push_system_message(
                        "INFO",
                        format!("Minecraft process exited ({}).", status),
                    )
                    .await;
                }
                Err(e) => {
                    error!("Error waiting for Minecraft process: {}", e);
                    mgr.push_system_message("ERROR", format!("Minecraft process error: {}", e))
                        .await;
                }
            }

            {
                let mut rt = mgr.runtime.write().await;
                rt.stdin = None;
                rt.pid = None;
                rt.active_java_major = None;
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
            bail!("Command cannot be empty");
        }

        let mut rt = self.runtime.write().await;
        let stdin = rt
            .stdin
            .as_mut()
            .ok_or_else(|| anyhow!("Server is not running"))?;
        stdin
            .write_all(format!("{}\n", clean).as_bytes())
            .await
            .context("Failed to write command to Java stdin")?;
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

    pub(crate) async fn stop_server_locked(self: &Arc<Self>) -> Result<()> {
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
            "Starting clean shutdown: sending save-all and stop...",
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
                        "Shutdown timeout of {}s exceeded waiting for clean exit. Force-killing Java...",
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
            bail!("FTP Maintenance Mode is active. Disable it to restart Minecraft.");
        }
        if status != ServerStatus::Offline {
            self.stop_server_locked().await?;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        self.start_server_locked().await
    }

    pub(crate) async fn create_backup_locked(&self) -> Result<BackupItem> {
        let status = self.runtime.read().await.status;
        if status != ServerStatus::Offline {
            bail!(
                "Server must be completely stopped (OFFLINE) to create a backup. Current status: {:?}",
                status
            );
        }

        let cfg = self.get_config().await;
        let data_dir = cfg.minecraft.data_dir.clone();
        let backups_dir = cfg.minecraft.backups_dir.clone();
        let max_backups = cfg.minecraft.max_backups;

        self.push_system_message(
            "INFO",
            "Creating backup (.tar.gz + SHA-256) while server is stopped...",
        )
        .await;

        let item = tokio::task::spawn_blocking(move || {
            backups::create_backup_sync(&data_dir, &backups_dir, max_backups)
        })
        .await
        .context("Backup compression task failed")??;

        self.push_system_message("INFO", format!("Backup completed: {}", item.filename))
            .await;

        Ok(item)
    }

    pub async fn stop_server_with_backup(self: &Arc<Self>) -> Result<BackupItem> {
        let _guard = self.lifecycle_lock.lock().await;
        let status = self.runtime.read().await.status;
        if status == ServerStatus::MaintenanceFtp {
            bail!("FTP Maintenance Mode is active. Disable it first.");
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
            bail!("FTP Maintenance Mode is active. Disable it to restart Minecraft.");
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
            .context("Failed to list backups")??;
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
            bail!("Server must be completely stopped (OFFLINE) to restore a backup.");
        }
        if restore_locked {
            bail!("Restore is locked: start and run the server at least once before restoring another backup.");
        }

        let cfg = self.get_config().await;
        let data_dir = cfg.minecraft.data_dir.clone();
        let backups_dir = cfg.minecraft.backups_dir.clone();
        let fname = filename.to_string();

        self.push_system_message("WARN", format!("Restoring backup {}...", fname))
            .await;

        let checksum_verified = tokio::task::spawn_blocking(move || {
            backups::restore_backup_sync(&data_dir, &backups_dir, &fname)
        })
        .await
        .context("Backup restore task failed")??;

        {
            let mut rt = self.runtime.write().await;
            rt.restore_locked = true;
            rt.online_players.clear();
        }

        if checksum_verified {
            self.push_system_message(
                "INFO",
                format!(
                    "Backup {} verified (SHA-256) and restored. Restore button locked until the next server startup.",
                    filename
                ),
            )
            .await;
        } else {
            self.push_system_message(
                "WARN",
                format!(
                    "Backup {} restored without .sha256 sidecar (legacy archive). Restore button locked until the next server startup.",
                    filename
                ),
            )
            .await;
        }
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
            .context("Failed to delete backup")??;

        self.push_system_message("INFO", format!("Backup deleted: {}", filename))
            .await;
        Ok(())
    }

    pub async fn enable_maintenance_ftp(self: &Arc<Self>) -> Result<()> {
        let _guard = self.lifecycle_lock.lock().await;

        if !self.refresh_ftp_available().await {
            bail!("FTP Maintenance Mode is unavailable: install vsftpd and configure the NOPASSWD sudoers rule on the server.");
        }

        let status = self.runtime.read().await.status;
        if status == ServerStatus::MaintenanceFtp {
            return Ok(());
        }

        // Only stops THIS instance's child Java process without touching other Deneb instances
        if status != ServerStatus::Offline {
            self.push_system_message(
                "WARN",
                "FTP Maintenance Mode requested: cleanly stopping only this Minecraft instance...",
            )
            .await;
            self.stop_server_locked().await?;
        }

        let cfg = self.get_config().await;
        self.push_system_message("INFO", format!("Starting {} service...", cfg.ftp.service_name))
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
                "FTP Maintenance Mode ACTIVE (port {}, user {}, folder {}).",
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
        self.push_system_message("INFO", format!("Stopping {} service...", cfg.ftp.service_name))
            .await;
        ftp::stop_ftp(&cfg.ftp).await?;

        {
            let mut rt = self.runtime.write().await;
            if rt.status == ServerStatus::MaintenanceFtp {
                rt.status = ServerStatus::Offline;
            }
            rt.next_auto_restart_at = None;
        }
        self.auto_restart_notify.notify_one();

        self.push_system_message(
            "INFO",
            "FTP Maintenance Mode closed (vsftpd stopped). Server remains OFFLINE until manually started with Start.",
        )
        .await;
        self.broadcast_status().await;

        Ok(())
    }
}
