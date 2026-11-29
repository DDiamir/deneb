use crate::minecraft::ServerManager;
use crate::models::{MetricsSnapshot, WsEvent};
use chrono::Utc;
use std::sync::Arc;
use std::time::Duration;
use sysinfo::{Pid, ProcessesToUpdate, System};

pub fn spawn_monitor_task(manager: Arc<ServerManager>) {
    tokio::spawn(async move {
        let mut sys = System::new_all();
        sys.refresh_cpu_usage();
        sys.refresh_memory();

        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;

            sys.refresh_cpu_usage();
            sys.refresh_memory();

            let (java_pid, started_at) = {
                let rt = manager.runtime.read().await;
                (rt.pid, rt.started_at)
            };

            let java_rss_bytes = if let Some(pid_u32) = java_pid {
                let pid = Pid::from_u32(pid_u32);
                sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
                sys.process(pid).map(|p| p.memory()).unwrap_or(0)
            } else {
                0
            };

            let now = Utc::now();
            let mc_uptime_secs = started_at
                .map(|start| (now - start).num_seconds().max(0) as u64)
                .unwrap_or(0);

            let snapshot = MetricsSnapshot {
                timestamp: now,
                host_cpu_percent: sys.global_cpu_usage(),
                host_ram_total_bytes: sys.total_memory(),
                host_ram_used_bytes: sys.used_memory(),
                java_pid,
                java_rss_bytes,
                mc_uptime_secs,
                host_uptime_secs: System::uptime(),
            };

            {
                let mut rt = manager.runtime.write().await;
                rt.latest_metrics = snapshot.clone();
            }

            let _ = manager.ws_tx.send(WsEvent::Metrics { metrics: snapshot });
        }
    });
}
