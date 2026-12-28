use crate::properties;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DatapackItem {
    pub name: String,
    pub display_name: String,
    pub kind: String, // "zip" | "directory"
    pub enabled: bool,
    pub size_bytes: u64,
    pub modified_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatapacksListResponse {
    pub world_name: String,
    pub datapacks: Vec<DatapackItem>,
}

pub fn resolve_world_name(data_dir: &Path) -> Result<String> {
    let entries = properties::read_properties(data_dir).unwrap_or_default();
    let raw = entries
        .into_iter()
        .find(|e| e.key == "level-name")
        .map(|e| e.value)
        .unwrap_or_default();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok("world".to_string());
    }
    if trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
    {
        bail!("Invalid level-name in server.properties: '{}'", trimmed);
    }
    Ok(trimmed.to_string())
}

pub fn validate_datapack_name(name: &str) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.starts_with('.')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
    {
        bail!("Invalid datapack name");
    }
    Ok(trimmed.to_string())
}

fn dir_size_bytes(path: &Path) -> u64 {
    let mut total: u64 = 0;
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    for entry in entries.flatten() {
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            total = total.saturating_add(meta.len());
        } else if meta.is_dir() {
            total = total.saturating_add(dir_size_bytes(&entry.path()));
        }
    }
    total
}

fn scan_datapacks_dir(dir: &Path, default_enabled: bool, out: &mut Vec<DatapackItem>) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }

    for entry in fs::read_dir(dir).with_context(|| format!("Failed to read {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.file_type().is_symlink() {
            continue;
        }

        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }

        let modified_at = meta.modified().ok().map(DateTime::<Utc>::from);

        if meta.is_file() {
            let lower = name.to_lowercase();
            if lower.ends_with(".zip") {
                out.push(DatapackItem {
                    display_name: name.clone(),
                    name,
                    kind: "zip".to_string(),
                    enabled: default_enabled,
                    size_bytes: meta.len(),
                    modified_at,
                });
            } else if default_enabled && lower.ends_with(".zip.disabled") {
                let stripped = name
                    .get(..name.len().saturating_sub(".disabled".len()))
                    .unwrap_or(&name)
                    .to_string();
                out.push(DatapackItem {
                    display_name: stripped,
                    name,
                    kind: "zip".to_string(),
                    enabled: false,
                    size_bytes: meta.len(),
                    modified_at,
                });
            }
        } else if meta.is_dir() && path.join("pack.mcmeta").is_file() {
            out.push(DatapackItem {
                display_name: name.clone(),
                name,
                kind: "directory".to_string(),
                enabled: default_enabled,
                size_bytes: dir_size_bytes(&path),
                modified_at,
            });
        }
    }

    Ok(())
}

pub fn list_datapacks(data_dir: &Path) -> Result<DatapacksListResponse> {
    let world_name = resolve_world_name(data_dir)?;
    let world_dir = data_dir.join(&world_name);
    let datapacks_dir = world_dir.join("datapacks");
    let disabled_dir = world_dir.join("datapacks_disabled");

    let mut datapacks = Vec::new();
    scan_datapacks_dir(&datapacks_dir, true, &mut datapacks)?;
    scan_datapacks_dir(&disabled_dir, false, &mut datapacks)?;

    datapacks.sort_by(|a, b| {
        a.display_name
            .to_lowercase()
            .cmp(&b.display_name.to_lowercase())
            .then_with(|| b.enabled.cmp(&a.enabled))
    });

    Ok(DatapacksListResponse {
        world_name,
        datapacks,
    })
}

/// Disables a datapack by moving it from `<world>/datapacks` to `<world>/datapacks_disabled`.
/// This module intentionally exposes no enable, upload, or delete operations.
pub fn disable_datapack(data_dir: &Path, name: &str) -> Result<DatapackItem> {
    let name = validate_datapack_name(name)?;
    let world_name = resolve_world_name(data_dir)?;
    let world_dir = data_dir.join(&world_name);
    let datapacks_dir = world_dir.join("datapacks");
    let disabled_dir = world_dir.join("datapacks_disabled");

    let src = datapacks_dir.join(&name);
    let meta = fs::symlink_metadata(&src)
        .with_context(|| format!("Datapack '{}' does not exist in {}/datapacks", name, world_name))?;
    if meta.file_type().is_symlink() {
        bail!("Symlink datapacks cannot be modified");
    }

    let (kind, size_bytes) = if meta.is_file() {
        if !name.to_lowercase().ends_with(".zip") {
            bail!("Only .zip datapacks or folders containing pack.mcmeta can be disabled");
        }
        ("zip".to_string(), meta.len())
    } else if meta.is_dir() && src.join("pack.mcmeta").is_file() {
        ("directory".to_string(), dir_size_bytes(&src))
    } else {
        bail!("'{}' is not a valid datapack (.zip or folder with pack.mcmeta)", name);
    };

    fs::create_dir_all(&disabled_dir)
        .with_context(|| format!("Failed to create {}", disabled_dir.display()))?;

    let dst = disabled_dir.join(&name);
    if dst.exists() {
        bail!(
            "A disabled datapack named '{}' already exists in {}/datapacks_disabled",
            name,
            world_name
        );
    }

    fs::rename(&src, &dst)
        .with_context(|| format!("Failed to disable datapack '{}'", name))?;

    let dst_meta = fs::symlink_metadata(&dst).ok();
    let modified_at = dst_meta.and_then(|m| m.modified().ok()).map(DateTime::<Utc>::from);

    Ok(DatapackItem {
        display_name: name.clone(),
        name,
        kind,
        enabled: false,
        size_bytes,
        modified_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("{}_{}", prefix, nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_list_and_disable_zip_and_directory_datapacks() {
        let data_dir = make_temp_dir("deneb_dp_test");
        let dp_dir = data_dir.join("world/datapacks");
        fs::create_dir_all(&dp_dir).unwrap();

        fs::write(dp_dir.join("alpha.zip"), b"PK\x03\x04test").unwrap();
        fs::write(dp_dir.join("ignore.txt"), b"not a datapack").unwrap();

        let folder_dp = dp_dir.join("beta_pack");
        fs::create_dir_all(folder_dp.join("data")).unwrap();
        fs::write(folder_dp.join("pack.mcmeta"), br#"{"pack":{"pack_format":48,"description":"test"}}"#).unwrap();
        fs::write(folder_dp.join("data/x.mcfunction"), b"say hi").unwrap();

        let empty_folder = dp_dir.join("not_a_pack");
        fs::create_dir_all(&empty_folder).unwrap();

        let list = list_datapacks(&data_dir).unwrap();
        assert_eq!(list.world_name, "world");
        assert_eq!(list.datapacks.len(), 2);
        assert_eq!(list.datapacks[0].name, "alpha.zip");
        assert_eq!(list.datapacks[0].kind, "zip");
        assert!(list.datapacks[0].enabled);
        assert_eq!(list.datapacks[1].name, "beta_pack");
        assert_eq!(list.datapacks[1].kind, "directory");
        assert!(list.datapacks[1].enabled);
        assert!(list.datapacks[1].size_bytes > 0);

        let disabled_zip = disable_datapack(&data_dir, "alpha.zip").unwrap();
        assert!(!disabled_zip.enabled);
        assert!(!dp_dir.join("alpha.zip").exists());
        assert!(data_dir.join("world/datapacks_disabled/alpha.zip").exists());

        let disabled_dir = disable_datapack(&data_dir, "beta_pack").unwrap();
        assert!(!disabled_dir.enabled);
        assert!(!dp_dir.join("beta_pack").exists());
        assert!(data_dir.join("world/datapacks_disabled/beta_pack/pack.mcmeta").exists());

        let after = list_datapacks(&data_dir).unwrap();
        assert_eq!(after.datapacks.len(), 2);
        assert!(after.datapacks.iter().all(|d| !d.enabled));

        // Collision rejection
        fs::write(dp_dir.join("alpha.zip"), b"PK\x03\x04dup").unwrap();
        assert!(disable_datapack(&data_dir, "alpha.zip").is_err());

        let _ = fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn test_custom_level_name_and_traversal_rejection() {
        let data_dir = make_temp_dir("deneb_dp_level_test");
        fs::write(data_dir.join("server.properties"), "level-name=my_world\n").unwrap();
        let dp_dir = data_dir.join("my_world/datapacks");
        fs::create_dir_all(&dp_dir).unwrap();
        fs::write(dp_dir.join("custom.zip"), b"PK").unwrap();

        let list = list_datapacks(&data_dir).unwrap();
        assert_eq!(list.world_name, "my_world");
        assert_eq!(list.datapacks.len(), 1);
        assert_eq!(list.datapacks[0].name, "custom.zip");

        assert!(validate_datapack_name("../evil.zip").is_err());
        assert!(validate_datapack_name("sub/pack.zip").is_err());
        assert!(validate_datapack_name("sub\\pack.zip").is_err());
        assert!(validate_datapack_name(".hidden.zip").is_err());
        assert!(validate_datapack_name("").is_err());
        assert!(validate_datapack_name("..").is_err());

        fs::write(data_dir.join("server.properties"), "level-name=../escape\n").unwrap();
        assert!(resolve_world_name(&data_dir).is_err());

        let _ = fs::remove_dir_all(&data_dir);
    }
}
