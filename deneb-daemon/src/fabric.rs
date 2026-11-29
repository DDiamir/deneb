use crate::minecraft::{select_java_for_mc, ServerManager};
use crate::models::{InstalledFabricInfo, ServerStatus};
use anyhow::{anyhow, bail, Context, Result};
use chrono::Local;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tar::Builder;
use tracing::info;

const FABRIC_META_BASE: &str = "https://meta.fabricmc.net/v2/versions";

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
    pub backup_path: Option<String>,
    pub installed: InstalledFabricInfo,
}

fn validate_version_segment(s: &str, label: &str) -> Result<String> {
    let trimmed = s.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
    {
        bail!("Versión de {} inválida: '{}'", label, s);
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
    .context("Error consultando meta.fabricmc.net")?;

    Ok(FabricVersionsResponse {
        installed: manager.detect_installed_fabric().await,
        game: game_res,
        loader: loader_res,
        installer: installer_res,
    })
}

fn create_world_backup_sync(data_dir: &Path, backups_dir: &Path) -> Result<Option<PathBuf>> {
    let world_dir = data_dir.join("world");
    if !world_dir.exists() {
        return Ok(None);
    }

    fs::create_dir_all(backups_dir)
        .with_context(|| format!("No se pudo crear {}", backups_dir.display()))?;

    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let archive_path = backups_dir.join(format!("world-backup-{}.tar.gz", stamp));

    let tar_gz = File::create(&archive_path)
        .with_context(|| format!("No se pudo crear {}", archive_path.display()))?;
    let enc = GzEncoder::new(tar_gz, Compression::default());
    let mut tar = Builder::new(enc);
    tar.append_dir_all("world", &world_dir)
        .with_context(|| format!("Error empaquetando {}", world_dir.display()))?;
    let enc = tar.into_inner()?;
    enc.finish()?;

    Ok(Some(archive_path))
}

pub async fn update_fabric_server(
    manager: &Arc<ServerManager>,
    req: FabricUpdateRequest,
) -> Result<FabricUpdateResponse> {
    let _guard = manager.lifecycle_lock.lock().await;

    let current_status = manager.runtime.read().await.status;
    if current_status != ServerStatus::Offline {
        bail!(
            "El servidor debe estar completamente detenido (OFFLINE) antes de actualizar Fabric. Estado actual: {:?}",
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
                .context("Error consultando instaladores de Fabric")?
                .error_for_status()?
                .json::<Vec<InstallerVersion>>()
                .await?;
            installers
                .iter()
                .find(|i| i.stable)
                .or_else(|| installers.first())
                .map(|i| i.version.clone())
                .ok_or_else(|| anyhow!("No se encontraron versiones de Fabric Installer"))?
        }
    };

    let cfg = manager.get_config().await;
    let data_dir = cfg.minecraft.data_dir.clone();
    let backups_dir = cfg.minecraft.backups_dir.clone();

    // 1. Backup world/ -> <backups_dir>/world-backup-*.tar.gz
    manager
        .push_system_message("INFO", "Creando backup comprimido de world/ antes de actualizar...")
        .await;

    let data_dir_clone = data_dir.clone();
    let backups_dir_clone = backups_dir.clone();
    let backup_path =
        tokio::task::spawn_blocking(move || create_world_backup_sync(&data_dir_clone, &backups_dir_clone))
            .await
            .context("Error en hilo de backup")??;

    if let Some(ref bp) = backup_path {
        info!("Backup creado en {}", bp.display());
        manager
            .push_system_message("INFO", format!("Backup completado: {}", bp.display()))
            .await;
    } else {
        manager
            .push_system_message("WARN", "No se encontró carpeta world/, omitiendo backup.")
            .await;
    }

    // 2. Download self-contained Fabric server JAR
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
            format!("Descargando {} desde Fabric Meta...", jar_name),
        )
        .await;

    let resp = manager
        .http_client
        .get(&download_url)
        .send()
        .await
        .with_context(|| format!("Error descargando {}", download_url))?
        .error_for_status()
        .with_context(|| format!("Fabric Meta devolvió error para {}", download_url))?;

    let bytes = resp.bytes().await.context("Error leyendo bytes del JAR")?;
    if bytes.len() < 1024 || &bytes[0..2] != b"PK" {
        bail!("El archivo descargado desde Fabric Meta no es un JAR válido");
    }

    fs::create_dir_all(&data_dir)
        .with_context(|| format!("No se pudo asegurar directorio {}", data_dir.display()))?;

    let tmp_path = data_dir.join(format!(".{}.download", jar_name));
    fs::write(&tmp_path, &bytes)
        .with_context(|| format!("No se pudo escribir archivo temporal {}", tmp_path.display()))?;

    // 3. Remove previous fabric-server-mc.*.jar files
    if let Ok(entries) = fs::read_dir(&data_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("fabric-server-mc.") && name.ends_with(".jar") {
                if let Err(e) = fs::remove_file(entry.path()) {
                    manager
                        .push_system_message(
                            "WARN",
                            format!("No se pudo eliminar JAR antiguo {}: {}", name, e),
                        )
                        .await;
                }
            }
        }
    }

    // 4. Move new JAR into place
    let final_path = data_dir.join(&jar_name);
    fs::rename(&tmp_path, &final_path)
        .with_context(|| format!("No se pudo guardar {}", final_path.display()))?;

    let (_, java_label) = select_java_for_mc(Some(&mc_version), &cfg.minecraft);
    manager
        .push_system_message(
            "INFO",
            format!(
                "Fabric actualizado correctamente a {} (runtime automático: {}).",
                jar_name, java_label
            ),
        )
        .await;
    manager.broadcast_status().await;

    Ok(FabricUpdateResponse {
        ok: true,
        jar_name,
        backup_path: backup_path.map(|p| p.display().to_string()),
        installed: manager.detect_installed_fabric().await,
    })
}
