use crate::config::{
    is_executable_file, managed_java_base_dir, managed_java_bin, managed_java_dir,
    MinecraftConfig, SUPPORTED_JAVA_MAJORS,
};
use crate::minecraft::{detect_fabric_jar, java_major_from_label, ServerManager};
use crate::models::{JavaRuntimeInfo, JavaRuntimesResponse, ServerStatus};
use anyhow::{anyhow, bail, Context, Result};
use flate2::read::GzDecoder;
use futures_util::StreamExt;
use regex::Regex;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tar::{Archive, EntryType};
use tokio::process::Command;
use tracing::{info, warn};

const DOWNLOAD_CONNECT_TIMEOUT_SECS: u64 = 30;
const DOWNLOAD_TOTAL_TIMEOUT_SECS: u64 = 600;
const VERSION_PROBE_TIMEOUT_SECS: u64 = 3;

pub fn validate_java_major(major: u8) -> Result<u8> {
    if SUPPORTED_JAVA_MAJORS.contains(&major) {
        Ok(major)
    } else {
        bail!(
            "Unsupported Java major version: {}. Supported versions are 8, 16, 17, 21, and 25.",
            major
        )
    }
}

pub fn adoptium_arch() -> Result<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Ok("x64"),
        "aarch64" => Ok("aarch64"),
        other => bail!("Unsupported CPU architecture for Eclipse Temurin: {}", other),
    }
}

pub fn adoptium_download_url(major: u8, arch: &str, image_type: &str) -> String {
    format!(
        "https://api.adoptium.net/v3/binary/latest/{}/ga/linux/{}/{}/hotspot/normal/eclipse",
        major, arch, image_type
    )
}

pub fn parse_java_version_output(output: &str) -> Option<String> {
    static VER_RE: OnceLock<Regex> = OnceLock::new();
    let re = VER_RE.get_or_init(|| Regex::new(r#"version\s+"([^"]+)""#).unwrap());
    re.captures(output)
        .and_then(|caps| caps.get(1))
        .map(|m| m.as_str().trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn probe_java_version(java_bin: &Path) -> Option<String> {
    let child = Command::new(java_bin)
        .arg("-version")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output();

    let output = tokio::time::timeout(Duration::from_secs(VERSION_PROBE_TIMEOUT_SECS), child)
        .await
        .ok()?
        .ok()?;

    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let combined = format!("{}\n{}", stderr, stdout);
    parse_java_version_output(&combined)
}

fn dir_size_recursive(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            total = total.saturating_add(meta.len());
        } else if meta.is_dir() {
            total = total.saturating_add(dir_size_recursive(&entry.path()));
        }
    }
    total
}

async fn compute_runtime_size_bytes(java_bin: &Path) -> Option<u64> {
    let bin_dir = java_bin.parent()?;
    let root = bin_dir.parent()?.to_path_buf();
    let root_str = root.to_string_lossy();
    let managed_base = managed_java_base_dir();

    let safe_to_walk = root.starts_with(&managed_base)
        || root_str.starts_with("/opt/temurin-")
        || (root.join("release").is_file()
            && !matches!(root_str.as_ref(), "/" | "/usr" | "/usr/local" | "/opt"));

    if !safe_to_walk {
        return None;
    }

    tokio::task::spawn_blocking(move || dir_size_recursive(&root))
        .await
        .ok()
        .filter(|&sz| sz > 0)
}

async fn is_java_major_in_use(manager: &ServerManager, major: u8, cfg: &MinecraftConfig) -> bool {
    let rt = manager.runtime.read().await;
    if !matches!(
        rt.status,
        ServerStatus::Online | ServerStatus::Starting | ServerStatus::Stopping
    ) {
        return false;
    }
    let active_major = rt
        .active_java_major
        .unwrap_or_else(|| java_major_from_label(&detect_fabric_jar(cfg).selected_java_label));
    active_major == major
}

pub async fn inspect_java_runtime(manager: &ServerManager, major: u8) -> JavaRuntimeInfo {
    let cfg = manager.get_config().await;
    let active_bin = cfg.minecraft.resolve_java_bin(major);
    let installed = is_executable_file(&active_bin);
    let managed_dir = managed_java_dir(major);
    let managed = installed && active_bin.starts_with(&managed_dir);
    let in_use = is_java_major_in_use(manager, major, &cfg.minecraft).await;

    let (version, size_bytes) = if installed {
        let ver = probe_java_version(&active_bin).await;
        let sz = compute_runtime_size_bytes(&active_bin).await;
        (ver, sz)
    } else {
        (None, None)
    };

    JavaRuntimeInfo {
        major,
        installed,
        managed,
        path: active_bin.display().to_string(),
        version,
        size_bytes,
        in_use,
    }
}

pub async fn list_java_runtimes(manager: &ServerManager) -> JavaRuntimesResponse {
    let mut runtimes = Vec::with_capacity(SUPPORTED_JAVA_MAJORS.len());
    for major in SUPPORTED_JAVA_MAJORS {
        runtimes.push(inspect_java_runtime(manager, major).await);
    }
    JavaRuntimesResponse { runtimes }
}

fn validate_and_strip_first_component(raw_path: &Path) -> Result<Option<PathBuf>> {
    let mut stripped = PathBuf::new();
    let mut skipped_first = false;

    for comp in raw_path.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("Unsafe archive entry path rejected: {}", raw_path.display());
            }
            Component::CurDir => continue,
            Component::Normal(seg) => {
                if !skipped_first {
                    skipped_first = true;
                } else {
                    stripped.push(seg);
                }
            }
        }
    }

    if !skipped_first || stripped.as_os_str().is_empty() {
        Ok(None)
    } else {
        Ok(Some(stripped))
    }
}

fn validate_symlink_stays_inside(rel_link_dir: &Path, target: &Path) -> Result<()> {
    if target.is_absolute() {
        bail!("Absolute symlink rejected in archive: {}", target.display());
    }

    let mut depth: isize = 0;
    for comp in rel_link_dir.components() {
        match comp {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            _ => bail!("Invalid relative path in archive: {}", rel_link_dir.display()),
        }
    }

    for comp in target.components() {
        match comp {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    bail!(
                        "Symlink escapes extraction directory: {}",
                        target.display()
                    );
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                bail!("Unsafe symlink target rejected: {}", target.display());
            }
        }
    }

    Ok(())
}

pub fn extract_tar_gz_strip_first(archive_path: &Path, staging_dir: &Path) -> Result<()> {
    fs::create_dir_all(staging_dir)
        .with_context(|| format!("Failed to create staging dir {}", staging_dir.display()))?;

    let file = File::open(archive_path)
        .with_context(|| format!("Failed to open archive {}", archive_path.display()))?;
    let gz = GzDecoder::new(file);
    let mut archive = Archive::new(gz);
    archive.set_preserve_permissions(true);

    let entries = archive
        .entries()
        .context("Failed to read entries from Java runtime tarball")?;

    for entry_res in entries {
        let mut entry = entry_res.context("Failed to read tarball entry")?;
        let entry_path = entry
            .path()
            .context("Invalid path in tarball entry")?
            .into_owned();
        let entry_type = entry.header().entry_type();

        let Some(rel_path) = validate_and_strip_first_component(&entry_path)? else {
            continue;
        };
        let dest = staging_dir.join(&rel_path);

        match entry_type {
            EntryType::Directory => {
                fs::create_dir_all(&dest)
                    .with_context(|| format!("Failed to create directory {}", dest.display()))?;
            }
            EntryType::Regular | EntryType::GNUSparse => {
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent).with_context(|| {
                        format!("Failed to create parent directory {}", parent.display())
                    })?;
                }
                entry
                    .unpack(&dest)
                    .with_context(|| format!("Failed to extract file {}", dest.display()))?;
            }
            EntryType::Symlink => {
                let target = entry
                    .link_name()
                    .context("Failed to read symlink target")?
                    .ok_or_else(|| anyhow!("Missing symlink target for {}", rel_path.display()))?
                    .into_owned();
                let rel_parent = rel_path.parent().unwrap_or_else(|| Path::new(""));
                validate_symlink_stays_inside(rel_parent, &target)?;

                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent).with_context(|| {
                        format!("Failed to create parent directory {}", parent.display())
                    })?;
                }
                if dest.symlink_metadata().is_ok() {
                    let _ = fs::remove_file(&dest);
                }
                #[cfg(unix)]
                {
                    std::os::unix::fs::symlink(&target, &dest).with_context(|| {
                        format!(
                            "Failed to create symlink {} -> {}",
                            dest.display(),
                            target.display()
                        )
                    })?;
                }
                #[cfg(not(unix))]
                {
                    bail!("Symlink extraction is not supported on this platform");
                }
            }
            EntryType::Link => {
                let raw_target = entry
                    .link_name()
                    .context("Failed to read hardlink target")?
                    .ok_or_else(|| anyhow!("Missing hardlink target for {}", rel_path.display()))?
                    .into_owned();
                let Some(rel_target) = validate_and_strip_first_component(&raw_target)? else {
                    bail!("Invalid hardlink target: {}", raw_target.display());
                };
                let full_target = staging_dir.join(rel_target);
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent).with_context(|| {
                        format!("Failed to create parent directory {}", parent.display())
                    })?;
                }
                fs::hard_link(&full_target, &dest).with_context(|| {
                    format!(
                        "Failed to create hardlink {} -> {}",
                        dest.display(),
                        full_target.display()
                    )
                })?;
            }
            other => {
                warn!(
                    "Skipping unsupported tar entry type {:?} at {}",
                    other,
                    rel_path.display()
                );
            }
        }
    }

    let java_bin = staging_dir.join("bin").join("java");
    if !java_bin.is_file() {
        bail!(
            "Extracted archive does not contain an executable bin/java at {}",
            java_bin.display()
        );
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(&java_bin)?;
        let mode = meta.permissions().mode();
        if mode & 0o111 == 0 {
            fs::set_permissions(&java_bin, fs::Permissions::from_mode(0o755))
                .with_context(|| format!("Failed to mark {} executable", java_bin.display()))?;
        }
    }

    Ok(())
}

async fn download_temurin_archive(
    major: u8,
    arch: &str,
    archive_path: &Path,
) -> Result<&'static str> {
    let client = reqwest::Client::builder()
        .user_agent("deneb-daemon/0.1.0")
        .connect_timeout(Duration::from_secs(DOWNLOAD_CONNECT_TIMEOUT_SECS))
        .timeout(Duration::from_secs(DOWNLOAD_TOTAL_TIMEOUT_SECS))
        .build()
        .context("Failed to create HTTP client for Eclipse Temurin download")?;

    let mut chosen_resp = None;
    let mut chosen_kind = "jre";
    let mut last_err = String::new();

    for kind in ["jre", "jdk"] {
        let url = adoptium_download_url(major, arch, kind);
        match client.get(&url).send().await {
            Ok(resp) if resp.status().is_success() => {
                chosen_resp = Some(resp);
                chosen_kind = kind;
                break;
            }
            Ok(resp) => {
                let status = resp.status();
                last_err = format!("{} returned HTTP {}", kind.to_uppercase(), status);
                if kind == "jre" {
                    warn!(
                        "Adoptium Temurin {} JRE ({}) unavailable ({}); falling back to JDK.",
                        major, arch, status
                    );
                }
            }
            Err(e) => {
                last_err = format!("{} request failed: {}", kind.to_uppercase(), e);
                if kind == "jre" {
                    warn!(
                        "Adoptium Temurin {} JRE ({}) request error ({}); falling back to JDK.",
                        major, arch, e
                    );
                }
            }
        }
    }

    let resp = chosen_resp.ok_or_else(|| {
        anyhow!(
            "Failed to download Eclipse Temurin {} ({}) from Adoptium API (tried JRE and JDK): {}",
            major,
            arch,
            last_err
        )
    })?;

    let mut file = File::create(archive_path)
        .with_context(|| format!("Failed to create temporary archive {}", archive_path.display()))?;
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.context("Error streaming Eclipse Temurin archive")?;
        file.write_all(&chunk)
            .with_context(|| format!("Failed writing to {}", archive_path.display()))?;
    }
    file.flush()
        .with_context(|| format!("Failed flushing {}", archive_path.display()))?;

    Ok(chosen_kind)
}

pub async fn install_java_runtime(
    manager: &Arc<ServerManager>,
    major: u8,
) -> Result<JavaRuntimeInfo> {
    validate_java_major(major)?;
    let _guard = manager.java_install_lock.lock().await;

    let managed_dir = managed_java_dir(major);
    let managed_bin = managed_java_bin(major);

    let mut cfg = manager.get_config().await;
    let configured_bin = cfg.minecraft.java_bin_for_major(major).to_path_buf();

    // Respect an already-valid external/system path (e.g. /opt/temurin-<major>-jre/bin/java)
    if is_executable_file(&configured_bin) && !configured_bin.starts_with(&managed_dir) {
        info!(
            "Java {} is already available at configured external path {}; skipping download.",
            major,
            configured_bin.display()
        );
        return Ok(inspect_java_runtime(manager, major).await);
    }

    // If managed runtime is already installed, ensure config points to it when configured path is missing
    if is_executable_file(&managed_bin) {
        if !is_executable_file(&configured_bin) {
            cfg.minecraft.set_java_bin_for_major(major, managed_bin.clone());
            cfg.save_to(&manager.config_path)?;
            *manager.config.write().await = cfg;
            manager.broadcast_status().await;
        }
        return Ok(inspect_java_runtime(manager, major).await);
    }

    let arch = adoptium_arch()?;
    let base_dir = managed_java_base_dir();
    fs::create_dir_all(&base_dir)
        .with_context(|| format!("Failed to create Java runtimes dir {}", base_dir.display()))?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = std::process::id();
    let archive_path = base_dir.join(format!(".temurin-{}-{}-{}.tar.gz", major, pid, stamp));
    let staging_dir = base_dir.join(format!(".staging-temurin-{}-{}-{}", major, pid, stamp));
    let backup_dir = base_dir.join(format!(".old-temurin-{}-{}-{}", major, pid, stamp));

    manager
        .push_system_message(
            "INFO",
            format!(
                "Downloading Eclipse Temurin {} ({}) from Adoptium...",
                major, arch
            ),
        )
        .await;

    let download_res = download_temurin_archive(major, arch, &archive_path).await;
    let image_kind = match download_res {
        Ok(k) => k,
        Err(e) => {
            let _ = fs::remove_file(&archive_path);
            return Err(e);
        }
    };

    manager
        .push_system_message(
            "INFO",
            format!(
                "Extracting Eclipse Temurin {} {} into {}...",
                major,
                image_kind.to_uppercase(),
                managed_dir.display()
            ),
        )
        .await;

    let extract_res = tokio::task::spawn_blocking({
        let arch_p = archive_path.clone();
        let stage_p = staging_dir.clone();
        move || extract_tar_gz_strip_first(&arch_p, &stage_p)
    })
    .await
    .context("Extraction task panicked")?;

    let _ = fs::remove_file(&archive_path);

    if let Err(e) = extract_res {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(e);
    }

    // Atomic swap with rollback if target directory already exists (e.g. broken prior install)
    let had_old = managed_dir.exists();
    if had_old {
        if let Err(e) = fs::rename(&managed_dir, &backup_dir) {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(e).with_context(|| {
                format!(
                    "Failed to move previous runtime dir {} aside",
                    managed_dir.display()
                )
            });
        }
    }

    if let Err(e) = fs::rename(&staging_dir, &managed_dir) {
        if had_old {
            let _ = fs::rename(&backup_dir, &managed_dir);
        }
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(e).with_context(|| {
            format!(
                "Failed to install runtime into {}",
                managed_dir.display()
            )
        });
    }

    if had_old {
        let _ = fs::remove_dir_all(&backup_dir);
    }

    // Persist managed path in config.toml only if the configured path doesn't exist
    let mut updated_cfg = manager.get_config().await;
    let cur_bin = updated_cfg.minecraft.java_bin_for_major(major).to_path_buf();
    if !is_executable_file(&cur_bin) {
        updated_cfg
            .minecraft
            .set_java_bin_for_major(major, managed_bin.clone());
        updated_cfg.save_to(&manager.config_path)?;
        *manager.config.write().await = updated_cfg;
    }

    info!(
        "Installed Eclipse Temurin {} {} at {}",
        major,
        image_kind.to_uppercase(),
        managed_dir.display()
    );
    manager
        .push_system_message(
            "INFO",
            format!(
                "Eclipse Temurin {} {} installed at {}.",
                major,
                image_kind.to_uppercase(),
                managed_bin.display()
            ),
        )
        .await;
    manager.broadcast_status().await;

    Ok(inspect_java_runtime(manager, major).await)
}

pub async fn delete_java_runtime(
    manager: &Arc<ServerManager>,
    major: u8,
) -> Result<JavaRuntimeInfo> {
    validate_java_major(major)?;
    let _guard = manager.java_install_lock.lock().await;

    let cfg = manager.get_config().await;
    if is_java_major_in_use(manager, major, &cfg.minecraft).await {
        bail!(
            "Java {} is currently in use by the running server. Stop the server first.",
            major
        );
    }

    let managed_dir = managed_java_dir(major);
    if !managed_dir.exists() {
        let resolved = cfg.minecraft.resolve_java_bin(major);
        if is_executable_file(&resolved) {
            bail!(
                "Java {} is managed externally at {} and cannot be removed from Deneb.",
                major,
                resolved.display()
            );
        }
        bail!("Java {} is not installed.", major);
    }

    tokio::task::spawn_blocking({
        let dir = managed_dir.clone();
        move || fs::remove_dir_all(&dir)
    })
    .await
    .context("Remove runtime task panicked")?
    .with_context(|| format!("Failed to remove {}", managed_dir.display()))?;

    info!("Removed managed Java {} runtime at {}", major, managed_dir.display());
    manager
        .push_system_message(
            "INFO",
            format!("Removed managed Eclipse Temurin {} runtime.", major),
        )
        .await;
    manager.broadcast_status().await;

    Ok(inspect_java_runtime(manager, major).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use tar::Builder;

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "deneb-java-test-{}-{}-{}",
            label,
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_validate_java_major() {
        for v in [8, 16, 17, 21, 25] {
            assert_eq!(validate_java_major(v).unwrap(), v);
        }
        for v in [0, 7, 11, 18, 22, 24, 99] {
            assert!(validate_java_major(v).is_err());
        }
    }

    #[test]
    fn test_parse_java_version_output() {
        let j8 = r#"openjdk version "1.8.0_432"
OpenJDK Runtime Environment (Temurin)(build 1.8.0_432-b06)"#;
        assert_eq!(parse_java_version_output(j8).as_deref(), Some("1.8.0_432"));

        let j21 = r#"openjdk version "21.0.5" 2024-10-15 LTS
OpenJDK Runtime Environment Temurin-21.0.5+11 (build 21.0.5+11-LTS)"#;
        assert_eq!(parse_java_version_output(j21).as_deref(), Some("21.0.5"));

        let j25 = r#"openjdk version "25.0.1" 2025-10-21"#;
        assert_eq!(parse_java_version_output(j25).as_deref(), Some("25.0.1"));

        assert_eq!(parse_java_version_output("no version here"), None);
    }

    #[test]
    fn test_extract_tar_gz_strip_first_and_rejects_traversal() {
        let work = make_temp_dir("extract");
        let good_archive = work.join("good.tar.gz");
        {
            let f = File::create(&good_archive).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut tar = Builder::new(enc);

            let java_bytes = b"#!/bin/sh\necho ok\n";
            let mut header = tar::Header::new_gnu();
            header.set_size(java_bytes.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tar.append_data(&mut header, "jdk-21.0.5+11-jre/bin/java", &java_bytes[..])
                .unwrap();

            let release_bytes = b"JAVA_VERSION=\"21.0.5\"\n";
            let mut rheader = tar::Header::new_gnu();
            rheader.set_size(release_bytes.len() as u64);
            rheader.set_mode(0o644);
            rheader.set_cksum();
            tar.append_data(&mut rheader, "jdk-21.0.5+11-jre/release", &release_bytes[..])
                .unwrap();

            tar.into_inner().unwrap().finish().unwrap();
        }

        let staging = work.join("staging");
        extract_tar_gz_strip_first(&good_archive, &staging).expect("valid archive should extract");
        assert!(is_executable_file(&staging.join("bin").join("java")));
        assert!(staging.join("release").is_file());

        // Path traversal archive must be rejected
        let bad_archive = work.join("bad.tar.gz");
        {
            let f = File::create(&bad_archive).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut tar = Builder::new(enc);
            let data = b"evil";
            let mut header = tar::Header::new_gnu();
            let raw_name = b"jdk/../../escape";
            header.as_gnu_mut().unwrap().name[..raw_name.len()].copy_from_slice(raw_name);
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append(&header, &data[..]).unwrap();
            tar.into_inner().unwrap().finish().unwrap();
        }

        let bad_staging = work.join("bad_staging");
        assert!(extract_tar_gz_strip_first(&bad_archive, &bad_staging).is_err());

        // Escaping symlink must be rejected
        assert!(validate_symlink_stays_inside(Path::new("bin"), Path::new("../lib/foo")).is_ok());
        assert!(
            validate_symlink_stays_inside(Path::new("bin"), Path::new("../../etc/passwd")).is_err()
        );
        assert!(validate_symlink_stays_inside(Path::new("bin"), Path::new("/etc/passwd")).is_err());

        let _ = fs::remove_dir_all(&work);
    }
}
