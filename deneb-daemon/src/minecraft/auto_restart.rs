use super::ServerManager;
use crate::config::compute_next_restart_timestamp;
use crate::models::ServerStatus;
use chrono::Utc;
use std::sync::Arc;
use std::time::Duration;
use tracing::{error, info, warn};

pub const AUTO_RESTART_COUNTDOWN_STEPS: &[(u64, &str)] = &[
    (60, "say [Deneb] Automatic server restart in 1 minute."),
    (30, "say [Deneb] Automatic server restart in 30 seconds."),
    (15, "say [Deneb] Automatic server restart in 15 seconds."),
    (5, "say [Deneb] Automatic restart in 5..."),
    (4, "say [Deneb] Automatic restart in 4..."),
    (3, "say [Deneb] Automatic restart in 3..."),
    (2, "say [Deneb] Automatic restart in 2..."),
    (1, "say [Deneb] Automatic restart in 1..."),
];

pub const AUTO_RESTART_FINAL_CHAT_CMD: &str =
    "say [Deneb] Saving world and restarting server now...";

pub(crate) fn now_unix_secs() -> u64 {
    Utc::now().timestamp().max(0) as u64
}

fn now_unix_millis() -> u64 {
    Utc::now().timestamp_millis().max(0) as u64
}

impl ServerManager {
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
                "Automatic restart skipped because another lifecycle operation is already in progress."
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
            "Running scheduled automatic restart (save-all → stop → start)...",
        )
        .await;

        if let Err(e) = self.stop_server_locked().await {
            error!("Error stopping Minecraft during automatic restart: {}", e);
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
                error!("Error creating backup during automatic restart: {}", e);
                self.push_system_message(
                    "ERROR",
                    format!("Failed to create backup before automatic restart: {}", e),
                )
                .await;
            }
        }

        if let Err(e) = self.start_server_locked().await {
            error!(
                "Error starting Minecraft after scheduled automatic restart: {}",
                e
            );
            self.push_system_message(
                "ERROR",
                format!("Failed to automatically restart Minecraft: {}", e),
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
                    warn!("Could not send automatic restart warning: {}", e);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_auto_restart_countdown_sequence() {
        let secs: Vec<u64> = AUTO_RESTART_COUNTDOWN_STEPS.iter().map(|(s, _)| *s).collect();
        assert_eq!(secs, vec![60, 30, 15, 5, 4, 3, 2, 1]);
        assert_eq!(
            AUTO_RESTART_COUNTDOWN_STEPS[0].1,
            "say [Deneb] Automatic server restart in 1 minute."
        );
        assert_eq!(
            AUTO_RESTART_COUNTDOWN_STEPS[7].1,
            "say [Deneb] Automatic restart in 1..."
        );
        assert_eq!(
            AUTO_RESTART_FINAL_CHAT_CMD,
            "say [Deneb] Saving world and restarting server now..."
        );
    }
}
