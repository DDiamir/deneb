use crate::minecraft::{
    required_java_major_for_mc, select_java_for_mc, ServerManager,
};
use crate::models::{EngineManifest, EngineType, InstalledFabricInfo, LaunchMode, ServerStatus};
use crate::software::write_engine_manifest;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::sync::Arc;

pub const FABRIC_META_BASE: &str = "https://meta.fabricmc.net/v2/versions";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameVersion {
    pub version: String,
    pub stable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoaderVersion {
    pub version: String,
    pub stable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallerVersion {
    pub version: String,
    pub stable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FabricVersionsResponse {
    pub installed: InstalledFabricInfo,
    pub game: Vec<GameVersion>,
    pub loader: Vec<LoaderVersion>,
    pub installer: Vec<InstallerVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FabricUpdateRequest {
    pub mc_version: String,
    pub loader_version: String,
    pub installer_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FabricUpdateResponse {
    pub ok: bool,
    pub jar_name: String,
    pub installed: InstalledFabricInfo,
}

pub fn validate_version_segment(s: &str, label: &str) -> Result<String> {
    let trimmed = s.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || trimmed.contains("..")
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
    {
        bail!("Invalid {} version: '{}'", label, s);
    }
    Ok(trimmed.to_string())
}

pub async fn fetch_fabric_versions(manager: &ServerManager) -> Result<FabricVersionsResponse> {
    let client = &manager.http_client;

    let (game_res, loader_res, installer_res) = tokio::try_join!(
        async {
            client
                .get(format!("{}/game", FABRIC_META_BASE))
                .send()
                .await?
                .error_for_status()?
                .json::<Vec<GameVersion>>()
                .await
        },
        async {
            client
                .get(format!("{}/loader", FABRIC_META_BASE))
                .send()
                .await?
                .error_for_status()?
                .json::<Vec<LoaderVersion>>()
                .await
        },
        async {
            client
                .get(format!("{}/installer", FABRIC_META_BASE))
                .send()
                .await?
                .error_for_status()?
                .json::<Vec<InstallerVersion>>()
                .await
        }
    )
    .context("Failed to query meta.fabricmc.net")?;

    Ok(FabricVersionsResponse {
        installed: manager.detect_installed_fabric().await,
        game: game_res,
        loader: loader_res,
        installer: installer_res,
    })
}

pub async fn update_fabric_server(
    manager: &Arc<ServerManager>,
    req: FabricUpdateRequest,
) -> Result<FabricUpdateResponse> {
    let _guard = manager.lifecycle_lock.lock().await;

    let current_status = manager.runtime.read().await.status;
    if current_status != ServerStatus::Offline {
        bail!(
            "The server must be completely stopped (OFFLINE) before updating Fabric. Current status: {:?}",
            current_status
        );
    }

    let mc_version = validate_version_segment(&req.mc_version, "Minecraft")?;
    let loader_version = validate_version_segment(&req.loader_version, "Fabric Loader")?;

    let installer_version = match req.installer_version {
        Some(v) if !v.trim().is_empty() => validate_version_segment(&v, "Installer")?,
        _ => {
            let installers = manager
                .http_client
                .get(format!("{}/installer", FABRIC_META_BASE))
                .send()
                .await
                .context("Failed to query Fabric installer versions")?
                .error_for_status()?
                .json::<Vec<InstallerVersion>>()
                .await?;
            installers
                .iter()
                .find(|i| i.stable)
                .or_else(|| installers.first())
                .map(|i| i.version.clone())
                .ok_or_else(|| anyhow!("No Fabric installer versions found"))?
        }
    };

    let cfg = manager.get_config().await;
    let data_dir = cfg.minecraft.data_dir.clone();

    // 1. Download self-contained Fabric server JAR
    let download_url = format!(
        "{}/loader/{}/{}/{}/server/jar",
        FABRIC_META_BASE, mc_version, loader_version, installer_version
    );
    let jar_name = format!(
        "fabric-server-mc.{}-loader.{}-launcher.{}.jar",
        mc_version, loader_version, installer_version
    );

    manager
        .push_system_message(
            "INFO",
            format!("Downloading {} from Fabric Meta...", jar_name),
        )
        .await;

    let resp = manager
        .http_client
        .get(&download_url)
        .send()
        .await
        .with_context(|| format!("Failed to download {}", download_url))?
        .error_for_status()
        .with_context(|| format!("Fabric Meta returned an error for {}", download_url))?;

    let bytes = resp.bytes().await.context("Failed to read JAR bytes")?;
    if bytes.len() < 1024 || &bytes[0..2] != b"PK" {
        bail!("Downloaded file from Fabric Meta is not a valid JAR");
    }

    fs::create_dir_all(&data_dir)
        .with_context(|| format!("Failed to ensure directory {}", data_dir.display()))?;

    let tmp_path = data_dir.join(format!(".{}.download", jar_name));
    fs::write(&tmp_path, &bytes)
        .with_context(|| format!("Failed to write temporary file {}", tmp_path.display()))?;

    // 3. Remove previous fabric-server-mc.*.jar files
    if let Ok(entries) = fs::read_dir(&data_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("fabric-server-mc.") && name.ends_with(".jar") {
                if let Err(e) = fs::remove_file(entry.path()) {
                    manager
                        .push_system_message(
                            "WARN",
                            format!("Could not remove old JAR {}: {}", name, e),
                        )
                        .await;
                }
            }
        }
    }

    // 4. Move new JAR into place and persist .deneb-engine.json manifest
    let final_path = data_dir.join(&jar_name);
    fs::rename(&tmp_path, &final_path)
        .with_context(|| format!("Failed to save {}", final_path.display()))?;

    let java_major = required_java_major_for_mc(Some(&mc_version));
    let manifest = EngineManifest {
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
    if let Err(e) = write_engine_manifest(&data_dir, &manifest) {
        manager
            .push_system_message(
                "WARN",
                format!("Could not write .deneb-engine.json manifest: {}", e),
            )
            .await;
    }

    let (_, java_label) = select_java_for_mc(Some(&mc_version), &cfg.minecraft);
    manager
        .push_system_message(
            "INFO",
            format!(
                "Fabric updated successfully to {} (automatic runtime: {}).",
                jar_name, java_label
            ),
        )
        .await;
    manager.broadcast_status().await;

    Ok(FabricUpdateResponse {
        ok: true,
        jar_name,
        installed: manager.detect_installed_fabric().await,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_version_segment() {
        assert_eq!(validate_version_segment("1.21.4", "Minecraft").unwrap(), "1.21.4");
        assert_eq!(validate_version_segment("0.16.10+build.1", "Fabric Loader").unwrap(), "0.16.10+build.1");
        assert!(validate_version_segment("..", "Minecraft").is_err());
        assert!(validate_version_segment("1.20..4", "Minecraft").is_err());
        assert!(validate_version_segment("../secret", "Minecraft").is_err());
        assert!(validate_version_segment("", "Minecraft").is_err());
    }
}
