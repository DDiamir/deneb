use crate::minecraft::ServerManager;
use crate::models::{MetricsSnapshot, WsEvent};
use chrono::Utc;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use sysinfo::{CpuRefreshKind, Disks, MemoryRefreshKind, Pid, ProcessesToUpdate, RefreshKind, System};

const STORAGE_REFRESH_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct DiskEntry {
    pub name: String,
    pub mount_point: PathBuf,
    pub fs_type: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
}

/// Recursively calculates the total size in bytes of regular files inside `root`,
/// without following symlinks and safely ignoring transient missing/unreadable entries.
pub fn calculate_dir_size_bytes(root: &Path) -> u64 {
    if !root.exists() {
        return 0;
    }

    let mut total: u64 = 0;
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() {
                stack.push(path);
            }
        }
    }

    total
}

fn is_ignored_disk(entry: &DiskEntry) -> bool {
    if entry.total_bytes == 0 {
        return true;
    }

    let fs_lower = entry.fs_type.to_ascii_lowercase();
    if matches!(
        fs_lower.as_str(),
        "tmpfs"
            | "devtmpfs"
            | "squashfs"
            | "overlay"
            | "ramfs"
            | "efivarfs"
            | "iso9660"
            | "udf"
            | "proc"
            | "sysfs"
            | "devpts"
            | "cgroup"
            | "cgroup2"
            | "autofs"
            | "mqueue"
            | "hugetlbfs"
            | "debugfs"
            | "tracefs"
            | "securityfs"
            | "pstore"
            | "configfs"
            | "fusectl"
            | "bpf"
            | "rpc_pipefs"
            | "nfsd"
    ) {
        return true;
    }

    matches!(
        entry.mount_point.to_string_lossy().as_ref(),
        "/boot/efi" | "/efi"
    )
}

/// Computes `(total_bytes, used_bytes)` across local server storage, deduplicating
/// repeated block devices (such as Btrfs subvolumes or bind mounts) and excluding
/// virtual/pseudo filesystems and EFI system partitions.
pub fn compute_host_disk_usage(disks: &[DiskEntry], target_path: &Path) -> (u64, u64) {
    let mut dedup: HashMap<String, (u64, u64)> = HashMap::new();

    for entry in disks {
        if is_ignored_disk(entry) {
            continue;
        }
        let used = entry.total_bytes.saturating_sub(entry.available_bytes);
        let key = if !entry.name.is_empty() {
            entry.name.clone()
        } else {
            entry.mount_point.display().to_string()
        };

        dedup
            .entry(key)
            .and_modify(|existing| {
                if entry.total_bytes > existing.0 {
                    *existing = (entry.total_bytes, used);
                }
            })
            .or_insert((entry.total_bytes, used));
    }

    if !dedup.is_empty() {
        let mut total_sum: u64 = 0;
        let mut used_sum: u64 = 0;
        for (total, used) in dedup.values() {
            total_sum = total_sum.saturating_add(*total);
            used_sum = used_sum.saturating_add(*used);
        }
        return (total_sum, used_sum);
    }

    // Fallback (e.g. containerized overlay rootfs): pick longest mount prefix matching target_path or `/`
    let canonical_target = fs::canonicalize(target_path).unwrap_or_else(|_| target_path.to_path_buf());
    let fallback = disks
        .iter()
        .filter(|d| d.total_bytes > 0 && canonical_target.starts_with(&d.mount_point))
        .max_by_key(|d| d.mount_point.as_os_str().len())
        .or_else(|| {
            disks
                .iter()
                .find(|d| d.total_bytes > 0 && d.mount_point == Path::new("/"))
        })
        .or_else(|| disks.iter().find(|d| d.total_bytes > 0));

    match fallback {
        Some(d) => (d.total_bytes, d.total_bytes.saturating_sub(d.available_bytes)),
        None => (0, 0),
    }
}

fn collect_storage_metrics(disks: &mut Disks, data_dir: &Path) -> (u64, u64, u64) {
    let instance_disk_bytes = calculate_dir_size_bytes(data_dir);
    disks.refresh(true);
    let entries: Vec<DiskEntry> = disks
        .list()
        .iter()
        .map(|d| DiskEntry {
            name: d.name().to_string_lossy().to_string(),
            mount_point: d.mount_point().to_path_buf(),
            fs_type: d.file_system().to_string_lossy().to_string(),
            total_bytes: d.total_space(),
            available_bytes: d.available_space(),
        })
        .collect();
    let (host_disk_total_bytes, host_disk_used_bytes) =
        compute_host_disk_usage(&entries, data_dir);

    (
        instance_disk_bytes,
        host_disk_total_bytes,
        host_disk_used_bytes,
    )
}

pub fn spawn_monitor_task(manager: Arc<ServerManager>) {
    tokio::spawn(async move {
        let mut sys = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything()),
        );
        sys.refresh_cpu_usage();
        sys.refresh_memory();

        let mut disks_slot: Option<Disks> = Some(Disks::new_with_refreshed_list());
        let mut pending_storage: Option<
            tokio::task::JoinHandle<(Disks, PathBuf, (u64, u64, u64))>,
        > = None;

        let mut cached_storage: (u64, u64, u64) = (0, 0, 0);
        let mut last_storage_refresh: Option<Instant> = None;
        let mut last_storage_updated_at: Option<chrono::DateTime<Utc>> = None;
        let mut last_data_dir: Option<PathBuf> = None;

        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;

            sys.refresh_cpu_usage();
            sys.refresh_memory();

            if pending_storage
                .as_ref()
                .is_some_and(|handle| handle.is_finished())
            {
                if let Some(handle) = pending_storage.take() {
                    match handle.await {
                        Ok((disks, scanned_dir, measured)) => {
                            disks_slot = Some(disks);
                            cached_storage = measured;
                            last_storage_refresh = Some(Instant::now());
                            last_storage_updated_at = Some(Utc::now());
                            last_data_dir = Some(scanned_dir);
                        }
                        Err(_) => {
                            disks_slot = Some(Disks::new_with_refreshed_list());
                        }
                    }
                }
            }

            let data_dir = manager.data_dir().await;
            let should_refresh_storage = last_storage_refresh
                .map(|t| t.elapsed() >= STORAGE_REFRESH_INTERVAL)
                .unwrap_or(true)
                || last_data_dir.as_ref() != Some(&data_dir);

            if should_refresh_storage && pending_storage.is_none() {
                if let Some(mut disks) = disks_slot.take() {
                    let dir_clone = data_dir.clone();
                    pending_storage = Some(tokio::task::spawn_blocking(move || {
                        let measured = collect_storage_metrics(&mut disks, &dir_clone);
                        (disks, dir_clone, measured)
                    }));
                }
            }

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
                instance_disk_bytes: cached_storage.0,
                host_disk_total_bytes: cached_storage.1,
                host_disk_used_bytes: cached_storage.2,
                storage_updated_at: last_storage_updated_at,
            };

            {
                let mut rt = manager.runtime.write().await;
                rt.latest_metrics = snapshot.clone();
            }

            let _ = manager.ws_tx.send(WsEvent::Metrics { metrics: snapshot });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "deneb-monitor-{}-{}-{}",
            label,
            std::process::id(),
            nanos
        ))
    }

    #[test]
    fn test_calculate_dir_size_bytes_nested_and_missing() {
        let missing = unique_temp_dir("missing");
        assert_eq!(calculate_dir_size_bytes(&missing), 0);

        let root = unique_temp_dir("nested");
        let nested = root.join("world").join("region");
        fs::create_dir_all(&nested).unwrap();

        fs::write(root.join("server.properties"), vec![b'a'; 120]).unwrap();
        fs::write(nested.join("r.0.0.mca"), vec![b'b'; 2048]).unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(nested.join("r.0.0.mca"), root.join("link.mca")).unwrap();
        }

        assert_eq!(calculate_dir_size_bytes(&root), 120 + 2048);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_compute_host_disk_usage_deduplicates_btrfs_and_filters_pseudo() {
        let gib = 1024_u64.pow(3);
        let disks = vec![
            DiskEntry {
                name: "/dev/nvme0n1p2".to_string(),
                mount_point: PathBuf::from("/"),
                fs_type: "btrfs".to_string(),
                total_bytes: 500 * gib,
                available_bytes: 300 * gib,
            },
            DiskEntry {
                name: "/dev/nvme0n1p2".to_string(),
                mount_point: PathBuf::from("/home"),
                fs_type: "btrfs".to_string(),
                total_bytes: 500 * gib,
                available_bytes: 300 * gib,
            },
            DiskEntry {
                name: "/dev/sda1".to_string(),
                mount_point: PathBuf::from("/mnt/storage"),
                fs_type: "ext4".to_string(),
                total_bytes: 1000 * gib,
                available_bytes: 400 * gib,
            },
            DiskEntry {
                name: "/dev/nvme0n1p1".to_string(),
                mount_point: PathBuf::from("/boot/efi"),
                fs_type: "vfat".to_string(),
                total_bytes: 1 * gib,
                available_bytes: gib / 2,
            },
            DiskEntry {
                name: "tmpfs".to_string(),
                mount_point: PathBuf::from("/tmp"),
                fs_type: "tmpfs".to_string(),
                total_bytes: 16 * gib,
                available_bytes: 15 * gib,
            },
            DiskEntry {
                name: "/dev/loop0".to_string(),
                mount_point: PathBuf::from("/snap/core"),
                fs_type: "squashfs".to_string(),
                total_bytes: 2 * gib,
                available_bytes: 0,
            },
        ];

        let (total, used) = compute_host_disk_usage(&disks, Path::new("/home/user/deneb/server"));
        assert_eq!(total, 1500 * gib);
        assert_eq!(used, 800 * gib);

        // Fallback when only overlay root exists (e.g. container environment)
        let overlay_only = vec![DiskEntry {
            name: "overlay".to_string(),
            mount_point: PathBuf::from("/"),
            fs_type: "overlay".to_string(),
            total_bytes: 100 * gib,
            available_bytes: 25 * gib,
        }];
        let (fb_total, fb_used) =
            compute_host_disk_usage(&overlay_only, Path::new("/home/user/deneb/server"));
        assert_eq!(fb_total, 100 * gib);
        assert_eq!(fb_used, 75 * gib);
    }
}
