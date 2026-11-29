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
        bail!("Nombre de archivo de mod inválido");
    }
    if !(trimmed.ends_with(".jar") || trimmed.ends_with(".jar.disabled")) {
        bail!("Solo se permiten archivos .jar o .jar.disabled");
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
        .with_context(|| format!("No se pudo leer {}", mods_dir.display()))?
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
        bail!("El mod '{}' no existe", filename);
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
        bail!("Ya existe un archivo llamado '{}'", new_filename);
    }

    fs::rename(&src, &dst)
        .with_context(|| format!("No se pudo renombrar {} -> {}", filename, new_filename))?;

    let meta = fs::metadata(&dst)?;
    Ok(ModItem {
        filename: new_filename,
        display_name,
        enabled: new_enabled,
        size_bytes: meta.len(),
        modified_at: meta.modified().ok().map(DateTime::<Utc>::from),
    })
}

pub fn save_uploaded_mod(data_dir: &Path, raw_filename: &str, bytes: &[u8]) -> Result<ModItem> {
    let clean_name = Path::new(raw_filename)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .trim()
        .to_string();

    if clean_name.is_empty() || !clean_name.ends_with(".jar") {
        bail!("Solo se pueden subir archivos con extensión .jar");
    }
    let clean_name = validate_mod_filename(&clean_name)?;

    if bytes.len() < 4 || &bytes[0..2] != b"PK" {
        bail!("El archivo subido no parece ser un JAR/ZIP válido");
    }

    let mods_dir = data_dir.join("mods");
    fs::create_dir_all(&mods_dir)
        .with_context(|| format!("No se pudo crear {}", mods_dir.display()))?;

    let dst = mods_dir.join(&clean_name);
    fs::write(&dst, bytes).with_context(|| format!("Error guardando {}", dst.display()))?;

    let meta = fs::metadata(&dst)?;
    Ok(ModItem {
        filename: clean_name.clone(),
        display_name: clean_name,
        enabled: true,
        size_bytes: meta.len(),
        modified_at: meta.modified().ok().map(DateTime::<Utc>::from),
    })
}

pub fn delete_mod(data_dir: &Path, filename: &str) -> Result<()> {
    let filename = validate_mod_filename(filename)?;
    let target = data_dir.join("mods").join(&filename);
    if !target.exists() {
        bail!("El mod '{}' no existe", filename);
    }
    fs::remove_file(&target)
        .with_context(|| format!("No se pudo eliminar {}", target.display()))?;
    Ok(())
}
