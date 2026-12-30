use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModItem {
    pub filename: String,
    pub display_name: String,
    pub enabled: bool,
    pub size_bytes: u64,
    pub modified_at: Option<DateTime<Utc>>,
}

pub fn validate_mod_filename(filename: &str) -> Result<String> {
    let trimmed = filename.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
    {
        bail!("Invalid mod filename");
    }
    if !(trimmed.ends_with(".jar") || trimmed.ends_with(".jar.disabled")) {
        bail!("Only .jar or .jar.disabled files are allowed");
    }
    Ok(trimmed.to_string())
}

pub fn list_mods(data_dir: &Path) -> Result<Vec<ModItem>> {
    let mods_dir = data_dir.join("mods");
    if !mods_dir.exists() {
        return Ok(vec![]);
    }

    let mut mods = Vec::new();
    for entry in fs::read_dir(&mods_dir)
        .with_context(|| format!("Failed to read {}", mods_dir.display()))?
    {
        let entry = entry?;
        let meta = entry.metadata()?;
        if !meta.is_file() {
            continue;
        }
        let filename = entry.file_name().to_string_lossy().to_string();
        let (enabled, display_name) = if filename.ends_with(".jar") {
            (true, filename.clone())
        } else if let Some(stripped) = filename.strip_suffix(".disabled") {
            if stripped.ends_with(".jar") {
                (false, stripped.to_string())
            } else {
                continue;
            }
        } else {
            continue;
        };

        let modified_at = meta.modified().ok().map(DateTime::<Utc>::from);
        mods.push(ModItem {
            filename,
            display_name,
            enabled,
            size_bytes: meta.len(),
            modified_at,
        });
    }

    mods.sort_by(|a, b| {
        a.display_name
            .to_lowercase()
            .cmp(&b.display_name.to_lowercase())
    });
    Ok(mods)
}

pub fn toggle_mod(data_dir: &Path, filename: &str) -> Result<ModItem> {
    let filename = validate_mod_filename(filename)?;
    let mods_dir = data_dir.join("mods");
    let src = mods_dir.join(&filename);
    if !src.exists() {
        bail!("Mod '{}' does not exist", filename);
    }

    let (new_filename, new_enabled, display_name) = if filename.ends_with(".jar") {
        (format!("{}.disabled", filename), false, filename.clone())
    } else {
        let base = filename
            .strip_suffix(".disabled")
            .unwrap_or(&filename)
            .to_string();
        (base.clone(), true, base)
    };

    let dst = mods_dir.join(&new_filename);
    if dst.exists() {
        bail!("A file named '{}' already exists", new_filename);
    }

    fs::rename(&src, &dst)
        .with_context(|| format!("Failed to rename {} -> {}", filename, new_filename))?;

    let meta = fs::metadata(&dst)?;
    Ok(ModItem {
        filename: new_filename,
        display_name,
        enabled: new_enabled,
        size_bytes: meta.len(),
        modified_at: meta.modified().ok().map(DateTime::<Utc>::from),
    })
}

/// Disables an active `.jar` mod by renaming it to `.jar.disabled`.
pub fn disable_mod(data_dir: &Path, filename: &str) -> Result<ModItem> {
    let trimmed = filename.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.starts_with('.')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
    {
        bail!("Invalid mod filename");
    }
    if !trimmed.to_lowercase().ends_with(".jar") {
        bail!("Only active .jar mod files can be disabled");
    }

    let mods_dir = data_dir.join("mods");
    let src = mods_dir.join(trimmed);
    let meta = fs::symlink_metadata(&src)
        .with_context(|| format!("Mod '{}' does not exist in mods/", trimmed))?;
    if meta.file_type().is_symlink() {
        bail!("Symlink mods cannot be modified");
    }
    if !meta.is_file() {
        bail!("Mod '{}' is not a regular file", trimmed);
    }

    let new_filename = format!("{}.disabled", trimmed);
    let dst = mods_dir.join(&new_filename);
    if dst.exists() {
        bail!("A file named '{}' already exists", new_filename);
    }

    fs::rename(&src, &dst)
        .with_context(|| format!("Failed to rename {} -> {}", trimmed, new_filename))?;

    let dst_meta = fs::symlink_metadata(&dst).ok();
    Ok(ModItem {
        filename: new_filename,
        display_name: trimmed.to_string(),
        enabled: false,
        size_bytes: meta.len(),
        modified_at: dst_meta.and_then(|m| m.modified().ok()).map(DateTime::<Utc>::from),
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
    fn test_disable_mod_validation_and_collision() {
        let data_dir = make_temp_dir("deneb_mods_disable_test");
        let mods_dir = data_dir.join("mods");
        fs::create_dir_all(&mods_dir).unwrap();

        fs::write(mods_dir.join("sodium.jar"), b"PKsodium").unwrap();
        let disabled = disable_mod(&data_dir, "sodium.jar").unwrap();
        assert!(!disabled.enabled);
        assert_eq!(disabled.filename, "sodium.jar.disabled");
        assert!(mods_dir.join("sodium.jar.disabled").exists());

        // Reject already disabled
        assert!(disable_mod(&data_dir, "sodium.jar.disabled").is_err());

        // Reject collision
        fs::write(mods_dir.join("sodium.jar"), b"PKdup").unwrap();
        assert!(disable_mod(&data_dir, "sodium.jar").is_err());

        // Reject traversal & hidden
        assert!(disable_mod(&data_dir, "../evil.jar").is_err());
        assert!(disable_mod(&data_dir, "sub/a.jar").is_err());
        assert!(disable_mod(&data_dir, ".hidden.jar").is_err());

        let _ = fs::remove_dir_all(&data_dir);
    }
}
