use crate::models::PluginItem;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use std::fs;
use std::path::Path;

pub fn validate_plugin_filename(filename: &str) -> Result<String> {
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
        bail!("Invalid plugin filename");
    }
    if !trimmed.to_lowercase().ends_with(".jar") {
        bail!("Only active .jar plugin files can be disabled");
    }
    Ok(trimmed.to_string())
}

fn scan_plugins_dir(dir: &Path, default_enabled: bool, out: &mut Vec<PluginItem>) -> Result<()> {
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
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }

        let filename = entry.file_name().to_string_lossy().to_string();
        if filename.starts_with('.') {
            continue;
        }

        let lower = filename.to_lowercase();
        let (enabled, display_name) = if lower.ends_with(".jar") {
            (default_enabled, filename.clone())
        } else if lower.ends_with(".jar.disabled") {
            let stripped = filename
                .get(..filename.len().saturating_sub(".disabled".len()))
                .unwrap_or(&filename)
                .to_string();
            (false, stripped)
        } else {
            continue;
        };

        let modified_at = meta.modified().ok().map(DateTime::<Utc>::from);
        out.push(PluginItem {
            filename,
            display_name,
            enabled,
            size_bytes: meta.len(),
            modified_at,
        });
    }

    Ok(())
}

pub fn list_plugins(data_dir: &Path) -> Result<Vec<PluginItem>> {
    let plugins_dir = data_dir.join("plugins");
    let disabled_dir = data_dir.join("plugins_disabled");

    let mut plugins = Vec::new();
    scan_plugins_dir(&plugins_dir, true, &mut plugins)?;
    scan_plugins_dir(&disabled_dir, false, &mut plugins)?;

    plugins.sort_by(|a, b| {
        a.display_name
            .to_lowercase()
            .cmp(&b.display_name.to_lowercase())
            .then_with(|| b.enabled.cmp(&a.enabled))
    });

    Ok(plugins)
}

/// Disables a plugin by renaming `<filename>.jar` to `<filename>.jar.disabled` in `plugins/`.
/// This module intentionally exposes no enable, upload, or delete operations.
pub fn disable_plugin(data_dir: &Path, filename: &str) -> Result<PluginItem> {
    let filename = validate_plugin_filename(filename)?;
    let plugins_dir = data_dir.join("plugins");
    let src = plugins_dir.join(&filename);
    let meta = fs::symlink_metadata(&src)
        .with_context(|| format!("Plugin '{}' does not exist in plugins/", filename))?;
    if meta.file_type().is_symlink() {
        bail!("Symlink plugins cannot be modified");
    }
    if !meta.is_file() {
        bail!("Plugin '{}' is not a regular file", filename);
    }

    let new_filename = format!("{}.disabled", filename);
    let dst = plugins_dir.join(&new_filename);
    if dst.exists() {
        bail!(
            "A disabled plugin named '{}' already exists in plugins/",
            new_filename
        );
    }

    fs::rename(&src, &dst)
        .with_context(|| format!("Failed to disable plugin '{}'", filename))?;

    let dst_meta = fs::symlink_metadata(&dst).ok();
    let modified_at = dst_meta.and_then(|m| m.modified().ok()).map(DateTime::<Utc>::from);

    Ok(PluginItem {
        filename: new_filename,
        display_name: filename,
        enabled: false,
        size_bytes: meta.len(),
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
    fn test_list_and_disable_plugins_and_disabled_dir() {
        let data_dir = make_temp_dir("deneb_plugins_test");
        let plugins_dir = data_dir.join("plugins");
        let disabled_dir = data_dir.join("plugins_disabled");
        fs::create_dir_all(&plugins_dir).unwrap();
        fs::create_dir_all(&disabled_dir).unwrap();

        fs::write(plugins_dir.join("Alpha.jar"), b"PKalpha").unwrap();
        fs::write(plugins_dir.join("Beta.jar.disabled"), b"PKbeta").unwrap();
        fs::write(plugins_dir.join("notes.txt"), b"ignore me").unwrap();
        fs::write(plugins_dir.join(".hidden.jar"), b"PKhidden").unwrap();
        fs::write(disabled_dir.join("Gamma.jar"), b"PKgamma").unwrap();

        let items = list_plugins(&data_dir).unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].display_name, "Alpha.jar");
        assert!(items[0].enabled);
        assert_eq!(items[1].display_name, "Beta.jar");
        assert!(!items[1].enabled);
        assert_eq!(items[2].display_name, "Gamma.jar");
        assert!(!items[2].enabled);

        let disabled = disable_plugin(&data_dir, "Alpha.jar").unwrap();
        assert!(!disabled.enabled);
        assert_eq!(disabled.filename, "Alpha.jar.disabled");
        assert!(!plugins_dir.join("Alpha.jar").exists());
        assert!(plugins_dir.join("Alpha.jar.disabled").exists());

        // Collision rejection
        fs::write(plugins_dir.join("Alpha.jar"), b"PKdup").unwrap();
        assert!(disable_plugin(&data_dir, "Alpha.jar").is_err());

        // Reject already-disabled and non-jar files
        assert!(disable_plugin(&data_dir, "Beta.jar.disabled").is_err());
        assert!(disable_plugin(&data_dir, "notes.txt").is_err());

        let _ = fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn test_plugin_traversal_and_symlink_rejection() {
        assert!(validate_plugin_filename("../evil.jar").is_err());
        assert!(validate_plugin_filename("sub/a.jar").is_err());
        assert!(validate_plugin_filename("sub\\a.jar").is_err());
        assert!(validate_plugin_filename(".hidden.jar").is_err());
        assert!(validate_plugin_filename("").is_err());
        assert!(validate_plugin_filename("..").is_err());

        #[cfg(unix)]
        {
            let data_dir = make_temp_dir("deneb_plugins_symlink_test");
            let plugins_dir = data_dir.join("plugins");
            fs::create_dir_all(&plugins_dir).unwrap();
            let target = data_dir.join("real.jar");
            fs::write(&target, b"PKreal").unwrap();
            std::os::unix::fs::symlink(&target, plugins_dir.join("link.jar")).unwrap();

            assert!(list_plugins(&data_dir).unwrap().is_empty());
            assert!(disable_plugin(&data_dir, "link.jar").is_err());

            let _ = fs::remove_dir_all(&data_dir);
        }
    }
}
