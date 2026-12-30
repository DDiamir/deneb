use crate::backups::sha256_file;
use crate::config::is_executable_file;
use crate::fabric::{
    validate_version_segment, GameVersion, InstallerVersion, LoaderVersion, FABRIC_META_BASE,
};
use crate::minecraft::{
    detect_server_software, find_unix_args_file, is_fabric_supported_mc_version,
    is_neoforge_supported_mc_version, read_engine_manifest, required_java_major_for_mc,
    select_java_for_mc, ServerManager, ENGINE_MANIFEST_FILENAME,
};
use crate::models::{
    EngineBuildItem, EngineBuildsResponse, EngineManifest, EngineType, LaunchMode,
    LoaderVersionItem, PaperBuildItem, PaperBuildsResponse, ServerStatus, SoftwareInstallRequest,
    SoftwareInstallResponse, SoftwareUninstallResponse, SoftwareVersionItem,
    SoftwareVersionsResponse,
};
use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tracing::{info, warn};

const MOJANG_VERSION_MANIFEST_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const PAPER_API_BASE: &str = "https://fill.papermc.io/v3";
const FORGE_PROMOTIONS_URL: &str =
    "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json";
const FORGE_MAVEN_BASE: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge";
const NEOFORGE_MAVEN_BASE: &str = "https://maven.neoforged.net/releases/net/neoforged/neoforge";
const INSTALLER_TIMEOUT_SECS: u64 = 600;

#[derive(Debug, Clone, Default)]
struct ForgePromo {
    recommended: Option<String>,
    latest: Option<String>,
}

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

fn parse_maven_metadata_versions(xml: &str) -> Vec<String> {
    static VER_TAG_RE: OnceLock<Regex> = OnceLock::new();
    let re = VER_TAG_RE.get_or_init(|| Regex::new(r"<version>([^<]+)</version>").unwrap());
    re.captures_iter(xml)
        .filter_map(|c| c.get(1).map(|m| m.as_str().trim().to_string()))
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_forge_promotions(val: &serde_json::Value) -> HashMap<String, ForgePromo> {
    let mut map: HashMap<String, ForgePromo> = HashMap::new();
    let Some(promos) = val.get("promos").and_then(|p| p.as_object()) else {
        return map;
    };
    for (k, v) in promos {
        let Some(ver) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if let Some(mc) = k.strip_suffix("-recommended") {
            map.entry(mc.to_string()).or_default().recommended = Some(ver.to_string());
        } else if let Some(mc) = k.strip_suffix("-latest") {
            map.entry(mc.to_string()).or_default().latest = Some(ver.to_string());
        }
    }
    map
}

fn build_forge_builds_for_mc(
    mc_version: &str,
    promo: Option<&ForgePromo>,
    maven_versions: &[String],
) -> Vec<EngineBuildItem> {
    let prefix = format!("{}-", mc_version);
    let rec = promo.and_then(|p| p.recommended.as_deref());
    let lat = promo.and_then(|p| p.latest.as_deref());

    let matches_promo = |short_ver: &str, full_ver: &str, target: &str| -> bool {
        short_ver == target
            || short_ver.starts_with(&format!("{}-", target))
            || full_ver == format!("{}-{}", mc_version, target)
    };

    let mut seen: HashSet<String> = HashSet::new();
    let mut items: Vec<EngineBuildItem> = Vec::new();

    // Reverse Maven list so newest versions appear first
    for full in maven_versions.iter().rev() {
        let Some(rest) = full.strip_prefix(&prefix) else {
            continue;
        };
        if !seen.insert(full.clone()) {
            continue;
        }
        let channel = if let Some(r) = rec {
            if matches_promo(rest, full, r) {
                "RECOMMENDED"
            } else if lat.map(|l| matches_promo(rest, full, l)).unwrap_or(false) {
                "LATEST"
            } else {
                "BUILD"
            }
        } else if lat.map(|l| matches_promo(rest, full, l)).unwrap_or(false) {
            "LATEST"
        } else {
            "BUILD"
        };
        items.push(EngineBuildItem {
            version: rest.to_string(),
            channel: channel.to_string(),
            full_version: Some(full.clone()),
        });
    }

    // Fallback to promotions_slim.json entries if Maven metadata was unreachable or empty
    if items.is_empty() {
        if let Some(p) = promo {
            if let Some(r) = &p.recommended {
                let full = format!("{}-{}", mc_version, r);
                seen.insert(full.clone());
                items.push(EngineBuildItem {
                    version: r.clone(),
                    channel: "RECOMMENDED".to_string(),
                    full_version: Some(full),
                });
            }
            if let Some(l) = &p.latest {
                let full = format!("{}-{}", mc_version, l);
                if seen.insert(full.clone()) {
                    items.push(EngineBuildItem {
                        version: l.clone(),
                        channel: "LATEST".to_string(),
                        full_version: Some(full),
                    });
                }
            }
        }
    }

    // Float RECOMMENDED first, then LATEST, preserving newest-first order within groups
    items.sort_by_key(|b| match b.channel.as_str() {
        "RECOMMENDED" => 0u8,
        "LATEST" => 1u8,
        _ => 2u8,
    });
    items
}

/// Maps a NeoForge Maven version string to its corresponding Minecraft version.
/// Examples:
/// - `20.2.88` -> `1.20.2`
/// - `21.0.167` -> `1.21`
/// - `21.1.116` -> `1.21.1`
/// - `26.1.0.12-beta` -> `26.1`
/// - `26.1.1.3` -> `26.1.1`
/// - `26.1.5` -> `26.1`
pub fn neoforge_version_to_mc(nf_version: &str) -> Option<String> {
    let base = nf_version.split('-').next()?.trim();
    let nums: Vec<u32> = base
        .split('.')
        .map(|s| s.parse::<u32>().ok())
        .collect::<Option<Vec<_>>>()?;
    if nums.len() < 3 {
        return None;
    }
    let mc = if nums[0] >= 26 {
        if nums.len() >= 4 && nums[2] > 0 {
            format!("{}.{}.{}", nums[0], nums[1], nums[2])
        } else {
            format!("{}.{}", nums[0], nums[1])
        }
    } else if nums[0] >= 20 && (nums[0] > 20 || nums[1] >= 2) {
        if nums[1] == 0 {
            format!("1.{}", nums[0])
        } else {
            format!("1.{}.{}", nums[0], nums[1])
        }
    } else {
        return None;
    };

    if is_neoforge_supported_mc_version(&mc) {
        Some(mc)
    } else {
        None
    }
}

fn build_neoforge_builds_for_mc(mc_version: &str, maven_versions: &[String]) -> Vec<EngineBuildItem> {
    if !is_neoforge_supported_mc_version(mc_version) {
        return Vec::new();
    }
    let mut items = Vec::new();
    for ver in maven_versions.iter().rev() {
        if neoforge_version_to_mc(ver).as_deref() != Some(mc_version) {
            continue;
        }
        let lower = ver.to_lowercase();
        let channel = if lower.contains("alpha") {
            "ALPHA"
        } else if lower.contains("beta") {
            "BETA"
        } else {
            "STABLE"
        };
        items.push(EngineBuildItem {
            version: ver.clone(),
            channel: channel.to_string(),
            full_version: Some(ver.clone()),
        });
    }
    items
}

fn merge_software_catalog(
    mojang_versions: &[MojangVersionEntry],
    paper_versions: &HashSet<String>,
    fabric_versions: &[GameVersion],
    forge_mc_versions: &HashSet<String>,
    neoforge_mc_versions: &HashSet<String>,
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
        if forge_mc_versions.contains(&mv.id) {
            engines.push(EngineType::Forge);
        }
        if is_neoforge_supported_mc_version(&mv.id) && neoforge_mc_versions.contains(&mv.id) {
            engines.push(EngineType::NeoForge);
        }
        items.push(SoftwareVersionItem {
            version: mv.id.clone(),
            stable: mv.kind.eq_ignore_ascii_case("release"),
            engines,
        });
    }

    // Add any Fabric/Paper/Forge/NeoForge versions missing from Mojang manifest
    for fv in fabric_versions {
        if !is_fabric_supported_mc_version(&fv.version) || !seen.insert(fv.version.clone()) {
            continue;
        }
        let mut engines = Vec::new();
        if paper_versions.contains(&fv.version) {
            engines.push(EngineType::Paper);
        }
        engines.push(EngineType::Fabric);
        if forge_mc_versions.contains(&fv.version) {
            engines.push(EngineType::Forge);
        }
        if is_neoforge_supported_mc_version(&fv.version) && neoforge_mc_versions.contains(&fv.version)
        {
            engines.push(EngineType::NeoForge);
        }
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
        let mut engines = vec![EngineType::Paper];
        if forge_mc_versions.contains(pv) {
            engines.push(EngineType::Forge);
        }
        if is_neoforge_supported_mc_version(pv) && neoforge_mc_versions.contains(pv) {
            engines.push(EngineType::NeoForge);
        }
        items.push(SoftwareVersionItem {
            version: pv.clone(),
            stable: true,
            engines,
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
        || (name.starts_with("forge-") && name.ends_with(".jar"))
        || (name.starts_with("neoforge-") && name.ends_with(".jar"))
}

fn is_installer_log_name(name: &str) -> bool {
    name == "installer.log" || name.ends_with("-installer.jar.log")
}

/// Removes engine JAR files (except `keep_jar`), Forge/NeoForge loader artifacts
/// (`libraries/`, `run.sh`, `run.bat`, `user_jvm_args.txt`, installer logs),
/// and `.deneb-engine.json` when uninstalling.
/// Never touches `world/`, `mods/`, `plugins/`, `server.properties`, or backups.
pub fn remove_engine_files(
    data_dir: &Path,
    keep_jar: Option<&str>,
    clean_loader_artifacts: bool,
) -> Result<Option<String>> {
    let mut removed_primary: Option<String> = None;

    if let Some(manifest) = read_engine_manifest(data_dir) {
        if manifest.launch_mode == LaunchMode::Jar
            && !manifest.jar_filename.is_empty()
            && keep_jar != Some(manifest.jar_filename.as_str())
        {
            let p = data_dir.join(&manifest.jar_filename);
            if p.is_file() {
                fs::remove_file(&p)
                    .with_context(|| format!("Failed to remove old engine JAR {}", p.display()))?;
                removed_primary = Some(manifest.jar_filename.clone());
            }
        } else if manifest.launch_mode == LaunchMode::ArgsFile && removed_primary.is_none() {
            removed_primary = manifest.args_file.clone();
        }
    }

    if let Ok(entries) = fs::read_dir(data_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if keep_jar == Some(name.as_str()) {
                continue;
            }
            if is_known_engine_jar_name(&name) || (clean_loader_artifacts && is_installer_log_name(&name)) {
                let p = entry.path();
                if p.is_file() {
                    if let Err(e) = fs::remove_file(&p) {
                        warn!("Could not remove old engine file {}: {}", name, e);
                    } else if removed_primary.is_none() && is_known_engine_jar_name(&name) {
                        removed_primary = Some(name);
                    }
                }
            }
        }
    }

    if clean_loader_artifacts {
        let libraries_dir = data_dir.join("libraries");
        if libraries_dir.is_dir() {
            fs::remove_dir_all(&libraries_dir).with_context(|| {
                format!("Failed to remove {}", libraries_dir.display())
            })?;
        }
        for file_name in ["run.sh", "run.bat", "user_jvm_args.txt"] {
            let p = data_dir.join(file_name);
            if p.is_file() {
                fs::remove_file(&p)
                    .with_context(|| format!("Failed to remove {}", p.display()))?;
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

    let forge_promos_fut = async {
        client
            .get(FORGE_PROMOTIONS_URL)
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await
    };
    let neoforge_meta_fut = async {
        client
            .get(format!("{}/maven-metadata.xml", NEOFORGE_MAVEN_BASE))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await
    };

    let (mojang_res, paper_res, fg_res, fl_res, fi_res, forge_res, neoforge_res) = tokio::join!(
        mojang_fut,
        paper_fut,
        fabric_game_fut,
        fabric_loader_fut,
        fabric_inst_fut,
        forge_promos_fut,
        neoforge_meta_fut
    );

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
    let forge_mc_versions: HashSet<String> = match forge_res {
        Ok(val) => parse_forge_promotions(&val).into_keys().collect(),
        Err(e) => {
            warnings.push(format!("Could not fetch Minecraft Forge catalog: {}", e));
            HashSet::new()
        }
    };
    let neoforge_mc_versions: HashSet<String> = match neoforge_res {
        Ok(xml) => parse_maven_metadata_versions(&xml)
            .into_iter()
            .filter_map(|v| neoforge_version_to_mc(&v))
            .collect(),
        Err(e) => {
            warnings.push(format!("Could not fetch NeoForge catalog: {}", e));
            HashSet::new()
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

    let versions = merge_software_catalog(
        &mojang_versions,
        &paper_versions,
        &fabric_games,
        &forge_mc_versions,
        &neoforge_mc_versions,
    );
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

pub async fn fetch_forge_builds(
    manager: &ServerManager,
    mc_version: &str,
) -> Result<EngineBuildsResponse> {
    let clean_mc = validate_version_segment(mc_version, "Minecraft")?;
    let promos_fut = async {
        manager
            .http_client
            .get(FORGE_PROMOTIONS_URL)
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await
    };
    let maven_fut = async {
        manager
            .http_client
            .get(format!("{}/maven-metadata.xml", FORGE_MAVEN_BASE))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await
    };
    let (promos_res, maven_res) = tokio::join!(promos_fut, maven_fut);

    let promos_map = promos_res
        .ok()
        .map(|v| parse_forge_promotions(&v))
        .unwrap_or_default();
    let maven_versions = maven_res
        .ok()
        .map(|xml| parse_maven_metadata_versions(&xml))
        .unwrap_or_default();

    let builds = build_forge_builds_for_mc(&clean_mc, promos_map.get(&clean_mc), &maven_versions);
    if builds.is_empty() {
        bail!(
            "No Minecraft Forge builds found for Minecraft '{}'.",
            clean_mc
        );
    }

    Ok(EngineBuildsResponse {
        engine: EngineType::Forge,
        mc_version: clean_mc,
        builds,
    })
}

pub async fn fetch_neoforge_builds(
    manager: &ServerManager,
    mc_version: &str,
) -> Result<EngineBuildsResponse> {
    let clean_mc = validate_version_segment(mc_version, "Minecraft")?;
    if !is_neoforge_supported_mc_version(&clean_mc) {
        bail!(
            "NeoForge is only supported for Minecraft 1.20.2 and newer (requested '{}').",
            clean_mc
        );
    }

    let xml = manager
        .http_client
        .get(format!("{}/maven-metadata.xml", NEOFORGE_MAVEN_BASE))
        .send()
        .await
        .context("Failed to query NeoForge Maven metadata")?
        .error_for_status()?
        .text()
        .await
        .context("Failed to read NeoForge Maven metadata")?;

    let maven_versions = parse_maven_metadata_versions(&xml);
    let builds = build_neoforge_builds_for_mc(&clean_mc, &maven_versions);
    if builds.is_empty() {
        bail!("No NeoForge builds found for Minecraft '{}'.", clean_mc);
    }

    Ok(EngineBuildsResponse {
        engine: EngineType::NeoForge,
        mc_version: clean_mc,
        builds,
    })
}

async fn run_installer_with_console_streaming(
    manager: &Arc<ServerManager>,
    java_bin: &Path,
    installer_path: &Path,
    data_dir: &Path,
    engine: EngineType,
) -> Result<()> {
    manager
        .push_system_message(
            "INFO",
            format!(
                "Running {} installer (--installServer) with {}...",
                engine.display_name(),
                java_bin.display()
            ),
        )
        .await;

    let mut child = Command::new(java_bin)
        .current_dir(data_dir)
        .arg("-jar")
        .arg(installer_path)
        .arg("--installServer")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| {
            format!(
                "Failed to spawn {} installer with {}",
                engine.display_name(),
                java_bin.display()
            )
        })?;

    let stdout_task = child.stdout.take().map(|out| {
        let mgr = Arc::clone(manager);
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                mgr.push_console_line("stdout", line).await;
            }
        })
    });
    let stderr_task = child.stderr.take().map(|err| {
        let mgr = Arc::clone(manager);
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                mgr.push_console_line("stderr", line).await;
            }
        })
    });

    let wait_res = tokio::time::timeout(
        Duration::from_secs(INSTALLER_TIMEOUT_SECS),
        child.wait(),
    )
    .await;

    let exit_status = match wait_res {
        Ok(res) => res.context("Failed waiting for server installer process")?,
        Err(_) => {
            let _ = child.kill().await;
            bail!(
                "{} installer timed out after {}s.",
                engine.display_name(),
                INSTALLER_TIMEOUT_SECS
            );
        }
    };

    if let Some(t) = stdout_task {
        let _ = t.await;
    }
    if let Some(t) = stderr_task {
        let _ = t.await;
    }

    if !exit_status.success() {
        bail!(
            "{} installer exited with error status ({}). Check Console output for details.",
            engine.display_name(),
            exit_status
        );
    }

    Ok(())
}

fn find_classic_forge_jar(data_dir: &Path) -> Option<String> {
    let Ok(entries) = fs::read_dir(data_dir) else {
        return None;
    };
    let mut found: Vec<(String, std::time::SystemTime)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("forge-")
            && name.ends_with(".jar")
            && !name.ends_with("-installer.jar")
        {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                    found.push((name, mtime));
                }
            }
        }
    }
    found.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    found.into_iter().next().map(|(n, _)| n)
}

fn cleanup_installer_artifacts(data_dir: &Path, installer_name: &str) {
    let installer_path = data_dir.join(installer_name);
    if installer_path.is_file() {
        let _ = fs::remove_file(&installer_path);
    }
    if let Ok(entries) = fs::read_dir(data_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if is_installer_log_name(&name) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

async fn install_loader_with_installer(
    manager: &Arc<ServerManager>,
    req: &SoftwareInstallRequest,
    mc_version: &str,
    data_dir: &Path,
    cfg: &crate::config::AppConfig,
) -> Result<SoftwareInstallResponse> {
    let java_major = required_java_major_for_mc(Some(mc_version));
    let (java_bin, java_label) = select_java_for_mc(Some(mc_version), &cfg.minecraft);
    if !is_executable_file(&java_bin) {
        bail!(
            "Missing {} (required to run the {} installer for Minecraft {}). Install it from Settings -> Server (Daemon) -> Java Runtimes.",
            java_label,
            req.engine.display_name(),
            mc_version
        );
    }

    let (build_label, installer_name, download_url, expected_args_rel) = match req.engine {
        EngineType::Forge => {
            let resp = fetch_forge_builds(manager, mc_version).await?;
            let chosen = match req.build.as_deref().map(str::trim) {
                Some(raw) if !raw.is_empty() && !raw.eq_ignore_ascii_case("latest") => resp
                    .builds
                    .into_iter()
                    .find(|b| b.version == raw || b.full_version.as_deref() == Some(raw))
                    .ok_or_else(|| {
                        anyhow!(
                            "Forge build '{}' was not found for Minecraft '{}'.",
                            raw,
                            mc_version
                        )
                    })?,
                _ => resp.builds[0].clone(),
            };
            let full_ver = chosen
                .full_version
                .clone()
                .unwrap_or_else(|| format!("{}-{}", mc_version, chosen.version));
            let installer_name = format!("forge-{}-installer.jar", full_ver);
            let url = format!("{}/{}/{}", FORGE_MAVEN_BASE, full_ver, installer_name);
            let expected_args = format!(
                "libraries/net/minecraftforge/forge/{}/unix_args.txt",
                full_ver
            );
            (chosen.version, installer_name, url, expected_args)
        }
        EngineType::NeoForge => {
            if !is_neoforge_supported_mc_version(mc_version) {
                bail!(
                    "NeoForge is only supported for Minecraft 1.20.2 and newer (requested '{}').",
                    mc_version
                );
            }
            let resp = fetch_neoforge_builds(manager, mc_version).await?;
            let chosen = match req.build.as_deref().map(str::trim) {
                Some(raw) if !raw.is_empty() && !raw.eq_ignore_ascii_case("latest") => resp
                    .builds
                    .into_iter()
                    .find(|b| b.version == raw)
                    .ok_or_else(|| {
                        anyhow!(
                            "NeoForge build '{}' was not found for Minecraft '{}'.",
                            raw,
                            mc_version
                        )
                    })?,
                _ => resp
                    .builds
                    .iter()
                    .find(|b| b.channel == "STABLE")
                    .cloned()
                    .unwrap_or_else(|| resp.builds[0].clone()),
            };
            let installer_name = format!("neoforge-{}-installer.jar", chosen.version);
            let url = format!(
                "{}/{}/{}",
                NEOFORGE_MAVEN_BASE, chosen.version, installer_name
            );
            let expected_args = format!(
                "libraries/net/neoforged/neoforge/{}/unix_args.txt",
                chosen.version
            );
            (chosen.version, installer_name, url, expected_args)
        }
        _ => unreachable!(),
    };

    manager
        .push_system_message(
            "INFO",
            format!(
                "Downloading {} installer for MC {} ({})...",
                req.engine.display_name(),
                mc_version,
                installer_name
            ),
        )
        .await;

    let tmp_path = data_dir.join(format!(".{}.download", installer_name));
    download_and_validate_jar(&manager.http_client, &download_url, &tmp_path, None).await?;

    let installer_path = data_dir.join(&installer_name);
    fs::rename(&tmp_path, &installer_path)
        .with_context(|| format!("Failed to save {}", installer_path.display()))?;

    // Clean any previous engine files while preserving the downloaded installer
    let _ = remove_engine_files(data_dir, Some(&installer_name), true)?;

    if let Err(e) =
        run_installer_with_console_streaming(manager, &java_bin, &installer_path, data_dir, req.engine)
            .await
    {
        cleanup_installer_artifacts(data_dir, &installer_name);
        return Err(e);
    }

    // Determine launch method: modern @unix_args.txt or classic forge JAR
    let discovered_args = if data_dir.join(&expected_args_rel).is_file() {
        Some(expected_args_rel)
    } else {
        find_unix_args_file(data_dir, req.engine)
    };

    let (launch_mode, jar_filename, args_file) = if let Some(rel_args) = discovered_args {
        (LaunchMode::ArgsFile, String::new(), Some(rel_args))
    } else if req.engine == EngineType::Forge {
        let classic_jar = find_classic_forge_jar(data_dir).ok_or_else(|| {
            anyhow!(
                "Forge installer finished, but neither unix_args.txt nor a runnable forge-*.jar was found in {}.",
                data_dir.display()
            )
        })?;
        (LaunchMode::Jar, classic_jar, None)
    } else {
        cleanup_installer_artifacts(data_dir, &installer_name);
        bail!(
            "NeoForge installer finished, but unix_args.txt was not found under libraries/net/neoforged/neoforge/."
        );
    };

    cleanup_installer_artifacts(data_dir, &installer_name);

    let manifest = EngineManifest {
        engine: req.engine,
        mc_version: mc_version.to_string(),
        build: Some(build_label.clone()),
        jar_filename: jar_filename.clone(),
        launch_mode,
        args_file: args_file.clone(),
        java_major,
        loader_version: None,
        launcher_version: None,
    };
    write_engine_manifest(data_dir, &manifest)?;

    let target_desc = args_file
        .as_deref()
        .map(|a| format!("@{}", a))
        .unwrap_or_else(|| jar_filename.clone());
    info!(
        "Installed {} {} build {} ({}) — runtime: {}",
        req.engine.display_name(),
        mc_version,
        build_label,
        target_desc,
        java_label
    );
    manager
        .push_system_message(
            "INFO",
            format!(
                "Installed {} {} build {} ({}; automatic runtime: {}).",
                req.engine.display_name(),
                mc_version,
                build_label,
                target_desc,
                java_label
            ),
        )
        .await;
    manager.broadcast_status().await;

    Ok(SoftwareInstallResponse {
        ok: true,
        engine: req.engine,
        jar_name: jar_filename,
        args_file,
        installed: detect_server_software(&cfg.minecraft),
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

    if matches!(req.engine, EngineType::Forge | EngineType::NeoForge) {
        return install_loader_with_installer(manager, &req, &mc_version, &data_dir, &cfg).await;
    }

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
                launch_mode: LaunchMode::Jar,
                args_file: None,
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
                launch_mode: LaunchMode::Jar,
                args_file: None,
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
                launch_mode: LaunchMode::Jar,
                args_file: None,
                java_major,
                loader_version: Some(loader_version),
                launcher_version: Some(installer_version),
            };
            (jar_name, m, download_url, None)
        }
        EngineType::Forge | EngineType::NeoForge => unreachable!(),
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

    let _ = remove_engine_files(&data_dir, Some(&jar_name), true)?;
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
        args_file: None,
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
    let removed_jar = remove_engine_files(&cfg.minecraft.data_dir, None, true)?;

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

        let mut forge = HashSet::new();
        forge.insert("1.12.2".to_string());
        forge.insert("1.21.4".to_string());
        let mut neoforge = HashSet::new();
        neoforge.insert("1.12.2".to_string()); // should be filtered out (< 1.20.2)
        neoforge.insert("1.21.4".to_string());
        neoforge.insert("26.1".to_string());

        let catalog = merge_software_catalog(&mojang, &paper, &fabric, &forge, &neoforge);
        assert_eq!(catalog.len(), 3);

        let v26 = catalog.iter().find(|v| v.version == "26.1").unwrap();
        assert_eq!(
            v26.engines,
            vec![EngineType::Vanilla, EngineType::Fabric, EngineType::NeoForge]
        );

        let v121 = catalog.iter().find(|v| v.version == "1.21.4").unwrap();
        assert_eq!(
            v121.engines,
            vec![
                EngineType::Vanilla,
                EngineType::Paper,
                EngineType::Fabric,
                EngineType::Forge,
                EngineType::NeoForge,
            ]
        );

        let v112 = catalog.iter().find(|v| v.version == "1.12.2").unwrap();
        assert_eq!(
            v112.engines,
            vec![EngineType::Vanilla, EngineType::Paper, EngineType::Forge]
        );
        assert!(!v112.engines.contains(&EngineType::Fabric));
        assert!(!v112.engines.contains(&EngineType::NeoForge));
    }

    #[test]
    fn test_neoforge_version_to_mc_and_builds() {
        assert!(!is_neoforge_supported_mc_version("1.20.1"));
        assert!(is_neoforge_supported_mc_version("1.20.2"));
        assert!(is_neoforge_supported_mc_version("1.21.4"));
        assert!(is_neoforge_supported_mc_version("26.1"));

        assert_eq!(neoforge_version_to_mc("20.2.88").as_deref(), Some("1.20.2"));
        assert_eq!(neoforge_version_to_mc("20.4.237").as_deref(), Some("1.20.4"));
        assert_eq!(neoforge_version_to_mc("21.0.167").as_deref(), Some("1.21"));
        assert_eq!(neoforge_version_to_mc("21.1.116").as_deref(), Some("1.21.1"));
        assert_eq!(neoforge_version_to_mc("26.1.0.12-beta").as_deref(), Some("26.1"));
        assert_eq!(neoforge_version_to_mc("26.1.1.3").as_deref(), Some("26.1.1"));
        assert_eq!(neoforge_version_to_mc("26.1.5").as_deref(), Some("26.1"));

        let xml = r#"
<metadata><versioning><versions>
  <version>20.2.86</version>
  <version>21.1.115-beta</version>
  <version>21.1.116</version>
  <version>26.1.0.12-beta</version>
</versions></versioning></metadata>"#;
        let all = parse_maven_metadata_versions(xml);
        let builds = build_neoforge_builds_for_mc("1.21.1", &all);
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[0].version, "21.1.116");
        assert_eq!(builds[0].channel, "STABLE");
        assert_eq!(builds[1].version, "21.1.115-beta");
        assert_eq!(builds[1].channel, "BETA");
    }

    #[test]
    fn test_parse_forge_promotions_and_maven_builds() {
        let promos_json = serde_json::json!({
            "promos": {
                "1.12.2-recommended": "14.23.5.2859",
                "1.12.2-latest": "14.23.5.2860",
                "1.7.10-recommended": "10.13.4.1614"
            }
        });
        let promos = parse_forge_promotions(&promos_json);
        let maven = vec![
            "1.7.10-10.13.4.1614-1.7.10".to_string(),
            "1.12.2-14.23.5.2858".to_string(),
            "1.12.2-14.23.5.2859".to_string(),
            "1.12.2-14.23.5.2860".to_string(),
        ];

        let builds_112 = build_forge_builds_for_mc("1.12.2", promos.get("1.12.2"), &maven);
        assert_eq!(builds_112.len(), 3);
        assert_eq!(builds_112[0].version, "14.23.5.2859");
        assert_eq!(builds_112[0].channel, "RECOMMENDED");
        assert_eq!(builds_112[1].version, "14.23.5.2860");
        assert_eq!(builds_112[1].channel, "LATEST");
        assert_eq!(builds_112[2].version, "14.23.5.2858");

        let builds_1710 = build_forge_builds_for_mc("1.7.10", promos.get("1.7.10"), &maven);
        assert_eq!(builds_1710.len(), 1);
        assert_eq!(builds_1710[0].channel, "RECOMMENDED");
        assert_eq!(
            builds_1710[0].full_version.as_deref(),
            Some("1.7.10-10.13.4.1614-1.7.10")
        );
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
            launch_mode: LaunchMode::Jar,
            args_file: None,
            java_major: 21,
            loader_version: None,
            launcher_version: None,
        };
        write_engine_manifest(&dir, &manifest).unwrap();
        assert!(dir.join(ENGINE_MANIFEST_FILENAME).is_file());

        let removed = remove_engine_files(&dir, None, true).unwrap();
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

    #[test]
    fn test_uninstall_cleans_forge_neoforge_artifacts_and_preserves_data() {
        let dir = make_temp_dir("uninstall_forge");
        fs::create_dir_all(dir.join("world")).unwrap();
        fs::create_dir_all(dir.join("mods")).unwrap();
        fs::create_dir_all(dir.join("plugins")).unwrap();
        fs::create_dir_all(dir.join("libraries/net/neoforged/neoforge/21.4.120")).unwrap();
        fs::write(dir.join("world/level.dat"), b"world").unwrap();
        fs::write(dir.join("mods/create.jar"), b"mod").unwrap();
        fs::write(dir.join("plugins/core.jar"), b"plugin").unwrap();
        fs::write(dir.join("server.properties"), b"motd=Keep\n").unwrap();
        fs::write(
            dir.join("libraries/net/neoforged/neoforge/21.4.120/unix_args.txt"),
            b"-p libraries\n",
        )
        .unwrap();
        fs::write(dir.join("run.sh"), b"#!/bin/sh\n").unwrap();
        fs::write(dir.join("run.bat"), b"@echo off\n").unwrap();
        fs::write(dir.join("user_jvm_args.txt"), b"# args\n").unwrap();
        fs::write(dir.join("neoforge-21.4.120-installer.jar"), b"PKinst").unwrap();
        fs::write(dir.join("neoforge-21.4.120-installer.jar.log"), b"log").unwrap();

        let manifest = EngineManifest {
            engine: EngineType::NeoForge,
            mc_version: "1.21.4".to_string(),
            build: Some("21.4.120".to_string()),
            jar_filename: String::new(),
            launch_mode: LaunchMode::ArgsFile,
            args_file: Some("libraries/net/neoforged/neoforge/21.4.120/unix_args.txt".to_string()),
            java_major: 21,
            loader_version: None,
            launcher_version: None,
        };
        write_engine_manifest(&dir, &manifest).unwrap();

        let removed = remove_engine_files(&dir, None, true).unwrap();
        assert_eq!(
            removed.as_deref(),
            Some("libraries/net/neoforged/neoforge/21.4.120/unix_args.txt")
        );
        assert!(!dir.join("libraries").exists());
        assert!(!dir.join("run.sh").exists());
        assert!(!dir.join("run.bat").exists());
        assert!(!dir.join("user_jvm_args.txt").exists());
        assert!(!dir.join("neoforge-21.4.120-installer.jar").exists());
        assert!(!dir.join("neoforge-21.4.120-installer.jar.log").exists());
        assert!(!dir.join(ENGINE_MANIFEST_FILENAME).exists());

        // Preserved data
        assert!(dir.join("world/level.dat").is_file());
        assert!(dir.join("mods/create.jar").is_file());
        assert!(dir.join("plugins/core.jar").is_file());
        assert!(dir.join("server.properties").is_file());

        let _ = fs::remove_dir_all(&dir);
    }
}
