use crate::backups::sha256_file;
use crate::fabric::{
    validate_version_segment, GameVersion, InstallerVersion, LoaderVersion, FABRIC_META_BASE,
};
use crate::minecraft::{
    detect_server_software, is_fabric_supported_mc_version, read_engine_manifest,
    required_java_major_for_mc, select_java_for_mc, ServerManager, ENGINE_MANIFEST_FILENAME,
};
use crate::models::{
    EngineManifest, EngineType, LoaderVersionItem, PaperBuildItem, PaperBuildsResponse,
    ServerStatus, SoftwareInstallRequest, SoftwareInstallResponse, SoftwareUninstallResponse,
    SoftwareVersionItem, SoftwareVersionsResponse,
};
use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tracing::{info, warn};

const MOJANG_VERSION_MANIFEST_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const PAPER_API_BASE: &str = "https://fill.papermc.io/v3";

#[derive(Debug, Clone, Deserialize)]
struct MojangManifest {
    versions: Vec<MojangVersionEntry>,
}

#[derive(Debug, Clone, Deserialize)]
struct MojangVersionEntry {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    url: String,
}

#[derive(Debug, Clone, Deserialize)]
struct MojangVersionPackage {
    #[serde(default)]
    downloads: Option<MojangDownloads>,
}

#[derive(Debug, Clone, Deserialize)]
struct MojangDownloads {
    #[serde(default)]
    server: Option<MojangArtifact>,
}

#[derive(Debug, Clone, Deserialize)]
struct MojangArtifact {
    url: String,
}

#[derive(Debug, Clone, Deserialize)]
struct PaperBuildRaw {
    id: u64,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    downloads: HashMap<String, PaperDownloadRaw>,
}

#[derive(Debug, Clone, Deserialize)]
struct PaperDownloadRaw {
    name: String,
    url: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    checksums: Option<PaperChecksumsRaw>,
}

#[derive(Debug, Clone, Deserialize)]
struct PaperChecksumsRaw {
    #[serde(default)]
    sha256: Option<String>,
}

#[derive(Debug, Clone)]
struct ResolvedPaperBuild {
    build: u64,
    channel: String,
    filename: String,
    url: String,
    size_bytes: Option<u64>,
    sha256: Option<String>,
}

fn parse_paper_project_versions(value: &serde_json::Value) -> HashSet<String> {
    let mut set = HashSet::new();
    let Some(versions_val) = value.get("versions") else {
        return set;
    };

    match versions_val {
        serde_json::Value::Object(map) => {
            for arr_val in map.values() {
                if let Some(arr) = arr_val.as_array() {
                    for v in arr {
                        if let Some(s) = v.as_str() {
                            let trimmed = s.trim();
                            if !trimmed.is_empty() {
                                set.insert(trimmed.to_string());
                            }
                        }
                    }
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for v in arr {
                if let Some(s) = v.as_str() {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        set.insert(trimmed.to_string());
                    }
                }
            }
        }
        _ => {}
    }

    set
}

fn parse_paper_builds(raw_builds: Vec<PaperBuildRaw>) -> Vec<ResolvedPaperBuild> {
    let mut out = Vec::new();
    for b in raw_builds {
        let Some(dl) = b
            .downloads
            .get("server:default")
            .or_else(|| b.downloads.values().next())
        else {
            continue;
        };
        if dl.name.trim().is_empty() || dl.url.trim().is_empty() {
            continue;
        }
        out.push(ResolvedPaperBuild {
            build: b.id,
            channel: b
                .channel
                .unwrap_or_else(|| "STABLE".to_string())
                .to_uppercase(),
            filename: dl.name.trim().to_string(),
            url: dl.url.trim().to_string(),
            size_bytes: dl.size,
            sha256: dl
                .checksums
                .as_ref()
                .and_then(|c| c.sha256.as_deref())
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| s.len() == 64 && s.bytes().all(|byte| byte.is_ascii_hexdigit())),
        });
    }
    out.sort_by(|a, b| b.build.cmp(&a.build));
    out
}

fn merge_software_catalog(
    mojang_versions: &[MojangVersionEntry],
    paper_versions: &HashSet<String>,
    fabric_versions: &[GameVersion],
) -> Vec<SoftwareVersionItem> {
    let mut fabric_set: HashSet<&str> = HashSet::new();
    let mut fabric_stable: HashMap<&str, bool> = HashMap::new();
    for fv in fabric_versions {
        if is_fabric_supported_mc_version(&fv.version) {
            fabric_set.insert(fv.version.as_str());
            fabric_stable.insert(fv.version.as_str(), fv.stable);
        }
    }

    let mut seen: HashSet<String> = HashSet::new();
    let mut items: Vec<SoftwareVersionItem> = Vec::new();

    for mv in mojang_versions {
        if !seen.insert(mv.id.clone()) {
            continue;
        }
        let mut engines = vec![EngineType::Vanilla];
        if paper_versions.contains(&mv.id) {
            engines.push(EngineType::Paper);
        }
        if fabric_set.contains(mv.id.as_str()) {
            engines.push(EngineType::Fabric);
        }
        items.push(SoftwareVersionItem {
            version: mv.id.clone(),
            stable: mv.kind.eq_ignore_ascii_case("release"),
            engines,
        });
    }

    // Add any Fabric/Paper versions missing from Mojang manifest (e.g. edge cases)
    for fv in fabric_versions {
        if !is_fabric_supported_mc_version(&fv.version) || !seen.insert(fv.version.clone()) {
            continue;
        }
        let mut engines = Vec::new();
        if paper_versions.contains(&fv.version) {
            engines.push(EngineType::Paper);
        }
        engines.push(EngineType::Fabric);
        items.push(SoftwareVersionItem {
            version: fv.version.clone(),
            stable: *fabric_stable.get(fv.version.as_str()).unwrap_or(&fv.stable),
            engines,
        });
    }

    for pv in paper_versions {
        if !seen.insert(pv.clone()) {
            continue;
        }
        items.push(SoftwareVersionItem {
            version: pv.clone(),
            stable: true,
            engines: vec![EngineType::Paper],
        });
    }

    items
}

pub fn write_engine_manifest(data_dir: &Path, manifest: &EngineManifest) -> Result<()> {
    fs::create_dir_all(data_dir)
        .with_context(|| format!("Failed to create {}", data_dir.display()))?;
    let manifest_path = data_dir.join(ENGINE_MANIFEST_FILENAME);
    let tmp_path = data_dir.join(format!(".{}.tmp", ENGINE_MANIFEST_FILENAME));
    let serialized = serde_json::to_string_pretty(manifest)
        .context("Failed to serialize .deneb-engine.json")?;
    fs::write(&tmp_path, format!("{}\n", serialized))
        .with_context(|| format!("Failed to write {}", tmp_path.display()))?;
    fs::rename(&tmp_path, &manifest_path)
        .with_context(|| format!("Failed to save {}", manifest_path.display()))?;
    Ok(())
}

fn is_known_engine_jar_name(name: &str) -> bool {
    (name.starts_with("fabric-server-mc.") && name.ends_with(".jar"))
        || name == "fabric-server-launch.jar"
        || (name.starts_with("paper-") && name.ends_with(".jar"))
        || (name.starts_with("vanilla-server-") && name.ends_with(".jar"))
        || (name.starts_with("minecraft_server.") && name.ends_with(".jar"))
}

/// Removes engine JAR files (except `keep_jar`) and `.deneb-engine.json` when uninstalling.
/// Never touches `world/`, `mods/`, `plugins/`, `server.properties`, or backups.
pub fn remove_engine_files(data_dir: &Path, keep_jar: Option<&str>) -> Result<Option<String>> {
    let mut removed_primary: Option<String> = None;

    if let Some(manifest) = read_engine_manifest(data_dir) {
        if keep_jar != Some(manifest.jar_filename.as_str()) {
            let p = data_dir.join(&manifest.jar_filename);
            if p.is_file() {
                fs::remove_file(&p)
                    .with_context(|| format!("Failed to remove old engine JAR {}", p.display()))?;
                removed_primary = Some(manifest.jar_filename.clone());
            }
        }
    }

    if let Ok(entries) = fs::read_dir(data_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if keep_jar == Some(name.as_str()) {
                continue;
            }
            if is_known_engine_jar_name(&name) {
                let p = entry.path();
                if p.is_file() {
                    if let Err(e) = fs::remove_file(&p) {
                        warn!("Could not remove old engine JAR {}: {}", name, e);
                    } else if removed_primary.is_none() {
                        removed_primary = Some(name);
                    }
                }
            }
        }
    }

    if keep_jar.is_none() {
        let manifest_path = data_dir.join(ENGINE_MANIFEST_FILENAME);
        if manifest_path.is_file() {
            fs::remove_file(&manifest_path)
                .with_context(|| format!("Failed to remove {}", manifest_path.display()))?;
        }
    }

    Ok(removed_primary)
}

pub async fn fetch_software_versions(manager: &ServerManager) -> Result<SoftwareVersionsResponse> {
    let client = &manager.http_client;
    let mut warnings = Vec::new();

    let mojang_fut = async {
        client
            .get(MOJANG_VERSION_MANIFEST_URL)
            .send()
            .await?
            .error_for_status()?
            .json::<MojangManifest>()
            .await
    };
    let paper_fut = async {
        client
            .get(format!("{}/projects/paper", PAPER_API_BASE))
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await
    };
    let fabric_game_fut = async {
        client
            .get(format!("{}/game", FABRIC_META_BASE))
            .send()
            .await?
            .error_for_status()?
            .json::<Vec<GameVersion>>()
            .await
    };
    let fabric_loader_fut = async {
        client
            .get(format!("{}/loader", FABRIC_META_BASE))
            .send()
            .await?
            .error_for_status()?
            .json::<Vec<LoaderVersion>>()
            .await
    };
    let fabric_inst_fut = async {
        client
            .get(format!("{}/installer", FABRIC_META_BASE))
            .send()
            .await?
            .error_for_status()?
            .json::<Vec<InstallerVersion>>()
            .await
    };

    let (mojang_res, paper_res, fg_res, fl_res, fi_res) =
        tokio::join!(mojang_fut, paper_fut, fabric_game_fut, fabric_loader_fut, fabric_inst_fut);

    let mojang_versions = match mojang_res {
        Ok(m) => m.versions,
        Err(e) => {
            warnings.push(format!("Could not fetch Mojang Vanilla catalog: {}", e));
            Vec::new()
        }
    };
    let paper_versions = match paper_res {
        Ok(v) => parse_paper_project_versions(&v),
        Err(e) => {
            warnings.push(format!("Could not fetch PaperMC catalog: {}", e));
            HashSet::new()
        }
    };
    let fabric_games = match fg_res {
        Ok(g) => g,
        Err(e) => {
            warnings.push(format!("Could not fetch Fabric game versions: {}", e));
            Vec::new()
        }
    };
    let fabric_loader = match fl_res {
        Ok(list) => list
            .into_iter()
            .map(|l| LoaderVersionItem {
                version: l.version,
                stable: l.stable,
            })
            .collect(),
        Err(e) => {
            warnings.push(format!("Could not fetch Fabric loader versions: {}", e));
            Vec::new()
        }
    };
    let fabric_installer = match fi_res {
        Ok(list) => list
            .into_iter()
            .map(|i| LoaderVersionItem {
                version: i.version,
                stable: i.stable,
            })
            .collect(),
        Err(e) => {
            warnings.push(format!("Could not fetch Fabric installer versions: {}", e));
            Vec::new()
        }
    };

    let versions = merge_software_catalog(&mojang_versions, &paper_versions, &fabric_games);
    if versions.is_empty() {
        bail!(
            "Failed to retrieve any server software versions from upstream APIs: {}",
            warnings.join(" | ")
        );
    }

    let cfg = manager.get_config().await;
    Ok(SoftwareVersionsResponse {
        installed: detect_server_software(&cfg.minecraft),
        versions,
        fabric_loader,
        fabric_installer,
        warnings,
    })
}

async fn fetch_paper_builds_internal(
    manager: &ServerManager,
    mc_version: &str,
) -> Result<Vec<ResolvedPaperBuild>> {
    let url = format!("{}/projects/paper/versions/{}/builds", PAPER_API_BASE, mc_version);
    let raw: Vec<PaperBuildRaw> = manager
        .http_client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("Failed to query PaperMC builds for MC {}", mc_version))?
        .error_for_status()
        .with_context(|| format!("PaperMC API returned an error for MC {}", mc_version))?
        .json()
        .await
        .with_context(|| format!("Invalid PaperMC builds JSON for MC {}", mc_version))?;

    Ok(parse_paper_builds(raw))
}

pub async fn fetch_paper_builds(
    manager: &ServerManager,
    mc_version: &str,
) -> Result<PaperBuildsResponse> {
    let clean_mc = validate_version_segment(mc_version, "Minecraft")?;
    let builds = fetch_paper_builds_internal(manager, &clean_mc).await?;
    Ok(PaperBuildsResponse {
        mc_version: clean_mc,
        builds: builds
            .into_iter()
            .map(|b| PaperBuildItem {
                build: b.build,
                channel: b.channel,
                filename: b.filename,
                size_bytes: b.size_bytes,
            })
            .collect(),
    })
}

async fn download_and_validate_jar(
    client: &reqwest::Client,
    url: &str,
    tmp_path: &Path,
    expected_sha256: Option<&str>,
) -> Result<()> {
    let resp = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("Failed to download {}", url))?
        .error_for_status()
        .with_context(|| format!("Upstream server returned an error for {}", url))?;

    let bytes = resp.bytes().await.context("Failed to read JAR bytes")?;
    if bytes.len() < 1024 || &bytes[0..2] != b"PK" {
        bail!("Downloaded file from {} is not a valid JAR archive", url);
    }

    fs::write(tmp_path, &bytes)
        .with_context(|| format!("Failed to write temporary file {}", tmp_path.display()))?;

    if let Some(expected) = expected_sha256 {
        let actual = sha256_file(tmp_path)?;
        if actual != expected {
            let _ = fs::remove_file(tmp_path);
            bail!(
                "Downloaded JAR SHA-256 mismatch (expected {}, got {})",
                &expected[..12],
                &actual[..12]
            );
        }
    }

    Ok(())
}

pub async fn install_software(
    manager: &Arc<ServerManager>,
    req: SoftwareInstallRequest,
) -> Result<SoftwareInstallResponse> {
    let _guard = manager.lifecycle_lock.lock().await;

    let current_status = manager.runtime.read().await.status;
    if current_status != ServerStatus::Offline {
        bail!(
            "The server must be completely stopped (OFFLINE) before installing server software. Current status: {:?}",
            current_status
        );
    }

    let mc_version = validate_version_segment(&req.mc_version, "Minecraft")?;
    let cfg = manager.get_config().await;
    let data_dir = cfg.minecraft.data_dir.clone();
    fs::create_dir_all(&data_dir)
        .with_context(|| format!("Failed to ensure directory {}", data_dir.display()))?;

    let (jar_name, manifest, download_url, expected_sha256) = match req.engine {
        EngineType::Vanilla => {
            let manifest: MojangManifest = manager
                .http_client
                .get(MOJANG_VERSION_MANIFEST_URL)
                .send()
                .await
                .context("Failed to query Mojang version manifest")?
                .error_for_status()?
                .json()
                .await
                .context("Invalid Mojang version manifest JSON")?;

            let entry = manifest
                .versions
                .into_iter()
                .find(|v| v.id == mc_version)
                .ok_or_else(|| {
                    anyhow!(
                        "Minecraft version '{}' was not found in Mojang's official manifest.",
                        mc_version
                    )
                })?;

            let pkg: MojangVersionPackage = manager
                .http_client
                .get(&entry.url)
                .send()
                .await
                .with_context(|| format!("Failed to fetch metadata for MC {}", mc_version))?
                .error_for_status()?
                .json()
                .await
                .context("Invalid Mojang version package JSON")?;

            let server_url = pkg
                .downloads
                .and_then(|d| d.server)
                .map(|s| s.url)
                .ok_or_else(|| {
                    anyhow!(
                        "Mojang does not provide an official server JAR for Minecraft '{}'.",
                        mc_version
                    )
                })?;

            let jar_name = format!("vanilla-server-{}.jar", mc_version);
            let java_major = required_java_major_for_mc(Some(&mc_version));
            let m = EngineManifest {
                engine: EngineType::Vanilla,
                mc_version: mc_version.clone(),
                build: None,
                jar_filename: jar_name.clone(),
                java_major,
                loader_version: None,
                launcher_version: None,
            };
            (jar_name, m, server_url, None)
        }
        EngineType::Paper => {
            let builds = fetch_paper_builds_internal(manager, &mc_version).await?;
            if builds.is_empty() {
                bail!(
                    "PaperMC does not provide builds for Minecraft '{}'.",
                    mc_version
                );
            }

            let chosen = match req.build.as_deref().map(str::trim) {
                Some(raw) if !raw.is_empty() && !raw.eq_ignore_ascii_case("latest") => {
                    let wanted: u64 = raw.parse().map_err(|_| {
                        anyhow!("Invalid Paper build number '{}'.", raw)
                    })?;
                    builds.into_iter().find(|b| b.build == wanted).ok_or_else(|| {
                        anyhow!(
                            "Paper build #{} was not found for Minecraft '{}'.",
                            wanted,
                            mc_version
                        )
                    })?
                }
                _ => builds
                    .iter()
                    .find(|b| b.channel == "STABLE")
                    .cloned()
                    .unwrap_or_else(|| builds[0].clone()),
            };

            let jar_name = format!("paper-{}-{}.jar", mc_version, chosen.build);
            let java_major = required_java_major_for_mc(Some(&mc_version));
            let m = EngineManifest {
                engine: EngineType::Paper,
                mc_version: mc_version.clone(),
                build: Some(chosen.build.to_string()),
                jar_filename: jar_name.clone(),
                java_major,
                loader_version: None,
                launcher_version: None,
            };
            (jar_name, m, chosen.url, chosen.sha256)
        }
        EngineType::Fabric => {
            if !is_fabric_supported_mc_version(&mc_version) {
                bail!(
                    "Fabric is only supported for Minecraft 1.14 and newer (requested '{}').",
                    mc_version
                );
            }

            let loader_version = match req.loader_version.as_deref().map(str::trim) {
                Some(v) if !v.is_empty() => validate_version_segment(v, "Fabric Loader")?,
                _ => {
                    let loaders: Vec<LoaderVersion> = manager
                        .http_client
                        .get(format!("{}/loader", FABRIC_META_BASE))
                        .send()
                        .await
                        .context("Failed to query Fabric Loader versions")?
                        .error_for_status()?
                        .json()
                        .await?;
                    loaders
                        .iter()
                        .find(|l| l.stable)
                        .or_else(|| loaders.first())
                        .map(|l| l.version.clone())
                        .ok_or_else(|| anyhow!("No Fabric Loader versions found"))?
                }
            };

            let installer_version = match req.installer_version.as_deref().map(str::trim) {
                Some(v) if !v.is_empty() => validate_version_segment(v, "Fabric Installer")?,
                _ => {
                    let installers: Vec<InstallerVersion> = manager
                        .http_client
                        .get(format!("{}/installer", FABRIC_META_BASE))
                        .send()
                        .await
                        .context("Failed to query Fabric Installer versions")?
                        .error_for_status()?
                        .json()
                        .await?;
                    installers
                        .iter()
                        .find(|i| i.stable)
                        .or_else(|| installers.first())
                        .map(|i| i.version.clone())
                        .ok_or_else(|| anyhow!("No Fabric Installer versions found"))?
                }
            };

            let download_url = format!(
                "{}/loader/{}/{}/{}/server/jar",
                FABRIC_META_BASE, mc_version, loader_version, installer_version
            );
            let jar_name = format!(
                "fabric-server-mc.{}-loader.{}-launcher.{}.jar",
                mc_version, loader_version, installer_version
            );
            let java_major = required_java_major_for_mc(Some(&mc_version));
            let m = EngineManifest {
                engine: EngineType::Fabric,
                mc_version: mc_version.clone(),
                build: Some(loader_version.clone()),
                jar_filename: jar_name.clone(),
                java_major,
                loader_version: Some(loader_version),
                launcher_version: Some(installer_version),
            };
            (jar_name, m, download_url, None)
        }
    };

    manager
        .push_system_message(
            "INFO",
            format!(
                "Downloading {} {} ({})...",
                req.engine.display_name(),
                mc_version,
                jar_name
            ),
        )
        .await;

    let tmp_path = data_dir.join(format!(".{}.download", jar_name));
    download_and_validate_jar(
        &manager.http_client,
        &download_url,
        &tmp_path,
        expected_sha256.as_deref(),
    )
    .await?;

    let final_path = data_dir.join(&jar_name);
    fs::rename(&tmp_path, &final_path)
        .with_context(|| format!("Failed to save {}", final_path.display()))?;

    let _ = remove_engine_files(&data_dir, Some(&jar_name))?;
    write_engine_manifest(&data_dir, &manifest)?;

    let (_, java_label) = select_java_for_mc(Some(&mc_version), &cfg.minecraft);
    info!(
        "Installed {} {} ({}) — runtime: {}",
        req.engine.display_name(),
        mc_version,
        jar_name,
        java_label
    );
    manager
        .push_system_message(
            "INFO",
            format!(
                "Installed {} {} ({}; automatic runtime: {}).",
                req.engine.display_name(),
                mc_version,
                jar_name,
                java_label
            ),
        )
        .await;
    manager.broadcast_status().await;

    Ok(SoftwareInstallResponse {
        ok: true,
        engine: req.engine,
        jar_name,
        installed: detect_server_software(&cfg.minecraft),
    })
}

pub async fn uninstall_software(manager: &Arc<ServerManager>) -> Result<SoftwareUninstallResponse> {
    let _guard = manager.lifecycle_lock.lock().await;

    let current_status = manager.runtime.read().await.status;
    if current_status != ServerStatus::Offline {
        bail!(
            "The server must be completely stopped (OFFLINE) before uninstalling server software. Current status: {:?}",
            current_status
        );
    }

    let cfg = manager.get_config().await;
    let removed_jar = remove_engine_files(&cfg.minecraft.data_dir, None)?;

    manager
        .push_system_message(
            "INFO",
            match &removed_jar {
                Some(name) => format!(
                    "Uninstalled server software ({}) and removed {}. Worlds, addons, and configs were preserved.",
                    name, ENGINE_MANIFEST_FILENAME
                ),
                None => "Cleared server software manifest. Worlds, addons, and configs were preserved.".to_string(),
            },
        )
        .await;
    manager.broadcast_status().await;

    Ok(SoftwareUninstallResponse {
        ok: true,
        removed_jar,
        installed: detect_server_software(&cfg.minecraft),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("deneb_software_test_{}_{}", label, nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_is_fabric_supported_mc_version() {
        assert!(!is_fabric_supported_mc_version("1.12.2"));
        assert!(!is_fabric_supported_mc_version("1.13.2"));
        assert!(is_fabric_supported_mc_version("1.14"));
        assert!(is_fabric_supported_mc_version("1.14.4"));
        assert!(is_fabric_supported_mc_version("1.21.4"));
        assert!(is_fabric_supported_mc_version("26.1"));
    }

    #[test]
    fn test_merge_software_catalog_filters_engines_by_version() {
        let mojang = vec![
            MojangVersionEntry {
                id: "26.1".to_string(),
                kind: "release".to_string(),
                url: "https://example.invalid/26.1.json".to_string(),
            },
            MojangVersionEntry {
                id: "1.21.4".to_string(),
                kind: "release".to_string(),
                url: "https://example.invalid/1.21.4.json".to_string(),
            },
            MojangVersionEntry {
                id: "1.12.2".to_string(),
                kind: "release".to_string(),
                url: "https://example.invalid/1.12.2.json".to_string(),
            },
        ];
        let mut paper = HashSet::new();
        paper.insert("1.21.4".to_string());
        paper.insert("1.12.2".to_string());
        let fabric = vec![
            GameVersion {
                version: "26.1".to_string(),
                stable: true,
            },
            GameVersion {
                version: "1.21.4".to_string(),
                stable: true,
            },
            // Should be filtered out because < 1.14
            GameVersion {
                version: "1.12.2".to_string(),
                stable: true,
            },
        ];

        let catalog = merge_software_catalog(&mojang, &paper, &fabric);
        assert_eq!(catalog.len(), 3);

        let v26 = catalog.iter().find(|v| v.version == "26.1").unwrap();
        assert_eq!(v26.engines, vec![EngineType::Vanilla, EngineType::Fabric]);

        let v121 = catalog.iter().find(|v| v.version == "1.21.4").unwrap();
        assert_eq!(
            v121.engines,
            vec![EngineType::Vanilla, EngineType::Paper, EngineType::Fabric]
        );

        let v112 = catalog.iter().find(|v| v.version == "1.12.2").unwrap();
        assert_eq!(v112.engines, vec![EngineType::Vanilla, EngineType::Paper]);
        assert!(!v112.engines.contains(&EngineType::Fabric));
    }

    #[test]
    fn test_parse_paper_v3_project_and_builds_json() {
        let project_json = serde_json::json!({
            "project_id": "paper",
            "versions": {
                "1.21": ["1.21.11", "1.21.4"],
                "1.20": ["1.20.4"]
            }
        });
        let versions = parse_paper_project_versions(&project_json);
        assert!(versions.contains("1.21.11"));
        assert!(versions.contains("1.21.4"));
        assert!(versions.contains("1.20.4"));

        let sha = "a".repeat(64);
        let builds_json = serde_json::json!([
            {
                "id": 180,
                "channel": "EXPERIMENTAL",
                "downloads": {
                    "server:default": {
                        "name": "paper-1.21.4-180.jar",
                        "url": "https://fill-data.papermc.io/v1/objects/x/paper-1.21.4-180.jar",
                        "size": 50000000,
                        "checksums": { "sha256": sha }
                    }
                }
            },
            {
                "id": 185,
                "channel": "STABLE",
                "downloads": {
                    "server:default": {
                        "name": "paper-1.21.4-185.jar",
                        "url": "https://fill-data.papermc.io/v1/objects/y/paper-1.21.4-185.jar",
                        "size": 51000000
                    }
                }
            }
        ]);
        let raw: Vec<PaperBuildRaw> = serde_json::from_value(builds_json).unwrap();
        let parsed = parse_paper_builds(raw);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].build, 185);
        assert_eq!(parsed[0].channel, "STABLE");
        assert_eq!(parsed[1].build, 180);
        assert_eq!(parsed[1].sha256.as_deref(), Some(sha.as_str()));
    }

    #[test]
    fn test_manifest_write_and_uninstall_preserves_world_addons_and_properties() {
        let dir = make_temp_dir("uninstall");
        fs::create_dir_all(dir.join("world")).unwrap();
        fs::create_dir_all(dir.join("mods")).unwrap();
        fs::create_dir_all(dir.join("plugins")).unwrap();
        fs::write(dir.join("world/level.dat"), b"world").unwrap();
        fs::write(dir.join("mods/sodium.jar"), b"mod").unwrap();
        fs::write(dir.join("plugins/core.jar"), b"plugin").unwrap();
        fs::write(dir.join("server.properties"), b"motd=Keep\n").unwrap();
        fs::write(dir.join("paper-1.21.4-185.jar"), b"PKpaper").unwrap();

        let manifest = EngineManifest {
            engine: EngineType::Paper,
            mc_version: "1.21.4".to_string(),
            build: Some("185".to_string()),
            jar_filename: "paper-1.21.4-185.jar".to_string(),
            java_major: 21,
            loader_version: None,
            launcher_version: None,
        };
        write_engine_manifest(&dir, &manifest).unwrap();
        assert!(dir.join(ENGINE_MANIFEST_FILENAME).is_file());

        let removed = remove_engine_files(&dir, None).unwrap();
        assert_eq!(removed.as_deref(), Some("paper-1.21.4-185.jar"));
        assert!(!dir.join("paper-1.21.4-185.jar").exists());
        assert!(!dir.join(ENGINE_MANIFEST_FILENAME).exists());

        // Preserved data
        assert!(dir.join("world/level.dat").is_file());
        assert!(dir.join("mods/sodium.jar").is_file());
        assert!(dir.join("plugins/core.jar").is_file());
        assert!(dir.join("server.properties").is_file());

        let _ = fs::remove_dir_all(&dir);
    }
}
