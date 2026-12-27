use crate::config::FtpConfig;
use anyhow::{bail, Context, Result};
use std::path::Path;
use tokio::process::Command;

/// Checks if the configured FTP service unit exists and can be started/stopped
/// without a password via `sudo -n -l`.
pub async fn check_ftp_available(cfg: &FtpConfig) -> bool {
    if !cfg.systemctl_bin.exists() {
        return false;
    }

    // 1. Check that the systemd unit exists (and binary exists if vsftpd)
    let unit_ok = Command::new(&cfg.systemctl_bin)
        .arg("cat")
        .arg(&cfg.service_name)
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    if !unit_ok {
        return false;
    }

    if cfg.service_name == "vsftpd" {
        let has_bin = Path::new("/usr/sbin/vsftpd").exists()
            || Path::new("/usr/bin/vsftpd").exists()
            || Path::new("/sbin/vsftpd").exists();
        if !has_bin {
            return false;
        }
    }

    // 2. Check passwordless sudoers permission for both start and stop without side effects
    let start_allowed = Command::new("sudo")
        .arg("-n")
        .arg("-l")
        .arg(&cfg.systemctl_bin)
        .arg("start")
        .arg(&cfg.service_name)
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    if !start_allowed {
        return false;
    }

    let stop_allowed = Command::new("sudo")
        .arg("-n")
        .arg("-l")
        .arg(&cfg.systemctl_bin)
        .arg("stop")
        .arg(&cfg.service_name)
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);

    stop_allowed
}

pub async fn start_ftp(cfg: &FtpConfig) -> Result<()> {
    let output = Command::new("sudo")
        .arg("-n")
        .arg(&cfg.systemctl_bin)
        .arg("start")
        .arg(&cfg.service_name)
        .output()
        .await
        .context("Failed to run sudo systemctl start for FTP service")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        bail!(
            "Failed to start {} (exit {:?}): {} {}",
            cfg.service_name,
            output.status.code(),
            stderr.trim(),
            stdout.trim()
        );
    }

    Ok(())
}

pub async fn stop_ftp(cfg: &FtpConfig) -> Result<()> {
    let output = Command::new("sudo")
        .arg("-n")
        .arg(&cfg.systemctl_bin)
        .arg("stop")
        .arg(&cfg.service_name)
        .output()
        .await
        .context("Failed to run sudo systemctl stop for FTP service")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        bail!(
            "Failed to stop {} (exit {:?}): {} {}",
            cfg.service_name,
            output.status.code(),
            stderr.trim(),
            stdout.trim()
        );
    }

    Ok(())
}
