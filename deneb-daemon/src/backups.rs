use crate::models::BackupItem;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Datelike, Local, Timelike, Utc};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use tar::{Archive, Builder, EntryType};

pub const BACKUP_DIRS: &[&str] = &["mods", "world"];
pub const BACKUP_FILES: &[&str] = &[
    "usercache.json",
    "ops.json",
    "server.properties",
    "whitelist.json",
];
const RESTORE_LOCK_FILE: &str = ".restore_lock";

const ENGLISH_MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Formats a backup archive filename strictly as:
/// `Backup_<Day>_<EnglishMonth>_<Year>_<HH-MM>.tar.gz`
pub fn format_backup_filename(dt: DateTime<Local>) -> String {
    let month_idx = dt.month0() as usize;
    let month_name = ENGLISH_MONTHS.get(month_idx).copied().unwrap_or("January");
    format!(
        "Backup_{}_{}_{}_{:02}-{:02}.tar.gz",
        dt.day(),
        month_name,
        dt.year(),
        dt.hour(),
        dt.minute()
    )
}

/// Resolves a unique backup filename in `backups_dir`, adding incremental suffixes
/// (`_2`, `_3`, ...) if another archive already exists for the same minute.
pub fn resolve_unique_backup_filename(backups_dir: &Path, dt: DateTime<Local>) -> String {
    let base_full = format_backup_filename(dt);
    if !backups_dir.join(&base_full).exists() {
        return base_full;
    }

    let stem = base_full.strip_suffix(".tar.gz").unwrap_or(&base_full);
    let mut suffix: u32 = 2;
    loop {
        let candidate = format!("{}_{}.tar.gz", stem, suffix);
        if !backups_dir.join(&candidate).exists() {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

pub fn validate_backup_filename(filename: &str) -> Result<String> {
    let trimmed = filename.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
    {
        bail!("Nombre de archivo de backup inválido");
    }
    if !trimmed.starts_with("Backup_") || !trimmed.ends_with(".tar.gz") {
        bail!("Solo se permiten archivos Backup_*.tar.gz");
    }
    Ok(trimmed.to_string())
}

pub fn is_restore_locked(backups_dir: &Path) -> bool {
    backups_dir.join(RESTORE_LOCK_FILE).exists()
}

pub fn set_restore_lock(backups_dir: &Path) -> Result<()> {
    fs::create_dir_all(backups_dir)
        .with_context(|| format!("No se pudo crear {}", backups_dir.display()))?;
    let lock_path = backups_dir.join(RESTORE_LOCK_FILE);
    fs::write(&lock_path, format!("locked_at={}\n", Utc::now().to_rfc3339()))
        .with_context(|| format!("No se pudo escribir {}", lock_path.display()))?;
    Ok(())
}

pub fn clear_restore_lock(backups_dir: &Path) {
    let lock_path = backups_dir.join(RESTORE_LOCK_FILE);
    if lock_path.exists() {
        let _ = fs::remove_file(&lock_path);
    }
}

fn collect_backup_files(backups_dir: &Path) -> Result<Vec<(PathBuf, BackupItem, std::time::SystemTime)>> {
    if !backups_dir.exists() {
        return Ok(vec![]);
    }

    let mut items = Vec::new();
    for entry in fs::read_dir(backups_dir)
        .with_context(|| format!("No se pudo leer {}", backups_dir.display()))?
    {
        let entry = entry?;
        let meta = entry.metadata()?;
        if !meta.is_file() {
            continue;
        }
        let filename = entry.file_name().to_string_lossy().to_string();
        if !filename.starts_with("Backup_") || !filename.ends_with(".tar.gz") {
            continue;
        }
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        let created_at = DateTime::<Utc>::from(modified);
        items.push((
            entry.path(),
            BackupItem {
                filename,
                size_bytes: meta.len(),
                created_at,
                is_latest: false,
            },
            modified,
        ));
    }

    // Sort newest first (mtime desc, filename desc tie-breaker)
    items.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| b.1.filename.cmp(&a.1.filename))
    });

    Ok(items)
}

pub fn list_backups(backups_dir: &Path) -> Result<Vec<BackupItem>> {
    let mut items: Vec<BackupItem> = collect_backup_files(backups_dir)?
        .into_iter()
        .map(|(_, item, _)| item)
        .collect();
    if let Some(first) = items.first_mut() {
        first.is_latest = true;
    }
    Ok(items)
}

/// Removes oldest backups beyond `max_backups`, keeping only the newest ones.
pub fn enforce_retention_limit(backups_dir: &Path, max_backups: usize) -> Result<Vec<String>> {
    let items = collect_backup_files(backups_dir)?;
    let mut deleted = Vec::new();
    for (path, item, _) in items.into_iter().skip(max_backups) {
        fs::remove_file(&path)
            .with_context(|| format!("No se pudo eliminar backup antiguo {}", path.display()))?;
        deleted.push(item.filename);
    }
    Ok(deleted)
}

/// Creates a `.tar.gz` backup containing strictly:
/// - directories: `mods/`, `world/`
/// - files: `usercache.json`, `ops.json`, `server.properties`, `whitelist.json`
/// Missing optional items are skipped without error, and retention is enforced (up to `max_backups`).
pub fn create_backup_sync(
    data_dir: &Path,
    backups_dir: &Path,
    max_backups: usize,
) -> Result<BackupItem> {
    if !data_dir.exists() {
        bail!(
            "El directorio del servidor no existe: {}",
            data_dir.display()
        );
    }

    fs::create_dir_all(backups_dir)
        .with_context(|| format!("No se pudo crear {}", backups_dir.display()))?;

    let filename = resolve_unique_backup_filename(backups_dir, Local::now());
    let tmp_path = backups_dir.join(".backup-in-progress.tar.gz.tmp");
    if tmp_path.exists() {
        let _ = fs::remove_file(&tmp_path);
    }

    {
        let tar_gz = File::create(&tmp_path)
            .with_context(|| format!("No se pudo crear {}", tmp_path.display()))?;
        let enc = GzEncoder::new(tar_gz, Compression::default());
        let mut tar = Builder::new(enc);

        for dir_name in BACKUP_DIRS {
            let src_dir = data_dir.join(dir_name);
            if src_dir.is_dir() {
                tar.append_dir_all(dir_name, &src_dir)
                    .with_context(|| format!("Error empaquetando carpeta {}", src_dir.display()))?;
            }
        }

        for file_name in BACKUP_FILES {
            let src_file = data_dir.join(file_name);
            if src_file.is_file() {
                tar.append_path_with_name(&src_file, file_name)
                    .with_context(|| format!("Error empaquetando archivo {}", src_file.display()))?;
            }
        }

        let enc = tar.into_inner()?;
        enc.finish()?;
    }

    let final_path = backups_dir.join(&filename);
    fs::rename(&tmp_path, &final_path)
        .with_context(|| format!("No se pudo guardar backup {}", final_path.display()))?;

    enforce_retention_limit(backups_dir, max_backups)?;

    let meta = fs::metadata(&final_path)
        .with_context(|| format!("No se pudo leer metadata de {}", final_path.display()))?;
    let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);

    Ok(BackupItem {
        filename,
        size_bytes: meta.len(),
        created_at: DateTime::<Utc>::from(modified),
        is_latest: true,
    })
}

fn validate_archive_entry_path(raw_path: &Path, entry_type: EntryType) -> Result<PathBuf> {
    if matches!(entry_type, EntryType::Symlink | EntryType::Link) {
        bail!("El archivo de backup contiene enlaces simbólicos o duros no permitidos.");
    }

    let mut clean_parts: Vec<std::ffi::OsString> = Vec::new();
    for comp in raw_path.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => clean_parts.push(seg.to_os_string()),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!(
                    "Ruta insegura detectada en el backup: {}",
                    raw_path.display()
                );
            }
        }
    }

    if clean_parts.is_empty() {
        bail!("Entrada de backup con ruta vacía");
    }

    let first = clean_parts[0].to_string_lossy();
    let is_allowed_dir = BACKUP_DIRS.contains(&first.as_ref());
    let is_allowed_file = BACKUP_FILES.contains(&first.as_ref());

    if !is_allowed_dir && !is_allowed_file {
        bail!(
            "Elemento no permitido en el backup: '{}'",
            raw_path.display()
        );
    }

    if is_allowed_file && (clean_parts.len() > 1 || entry_type.is_dir()) {
        bail!(
            "Estructura inválida en el backup para '{}'",
            raw_path.display()
        );
    }

    let mut rel = PathBuf::new();
    for part in clean_parts {
        rel.push(part);
    }
    Ok(rel)
}

fn unique_restore_temp_name(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(".deneb-restore-{}-{}-{}", prefix, std::process::id(), nanos)
}

fn remove_path_if_exists(path: &Path) {
    if !path.exists() {
        return;
    }
    if path.is_dir() {
        let _ = fs::remove_dir_all(path);
    } else {
        let _ = fs::remove_file(path);
    }
}

/// Validates and restores a `.tar.gz` backup into `data_dir` using a staging directory
/// and rollback swap so partial extraction failures leave the previous server state intact.
pub fn restore_backup_sync(data_dir: &Path, backups_dir: &Path, filename: &str) -> Result<()> {
    let clean_name = validate_backup_filename(filename)?;
    let archive_path = backups_dir.join(&clean_name);
    if !archive_path.is_file() {
        bail!("El backup '{}' no existe", clean_name);
    }

    // Pass 1: Validate every entry in the archive before touching data_dir
    {
        let file = File::open(&archive_path)
            .with_context(|| format!("No se pudo abrir {}", archive_path.display()))?;
        let dec = GzDecoder::new(file);
        let mut archive = Archive::new(dec);
        for entry in archive.entries()? {
            let entry = entry.context("Entrada corrupta dentro del backup .tar.gz")?;
            let entry_type = entry.header().entry_type();
            let path = entry.path()?.into_owned();
            validate_archive_entry_path(&path, entry_type)?;
        }
    }

    fs::create_dir_all(data_dir)
        .with_context(|| format!("No se pudo crear {}", data_dir.display()))?;

    let staging_dir = data_dir.join(unique_restore_temp_name("staging"));
    let rollback_dir = data_dir.join(unique_restore_temp_name("prev"));

    fs::create_dir_all(&staging_dir)
        .with_context(|| format!("No se pudo crear staging {}", staging_dir.display()))?;

    // Pass 2: Extract validated archive completely inside staging_dir
    let extract_res: Result<()> = (|| {
        let file = File::open(&archive_path)
            .with_context(|| format!("No se pudo abrir {}", archive_path.display()))?;
        let dec = GzDecoder::new(file);
        let mut archive = Archive::new(dec);
        for entry in archive.entries()? {
            let mut entry = entry.context("Entrada corrupta dentro del backup .tar.gz")?;
            let entry_type = entry.header().entry_type();
            let raw_path = entry.path()?.into_owned();
            let rel_path = validate_archive_entry_path(&raw_path, entry_type)?;
            let dst = staging_dir.join(&rel_path);

            if entry_type.is_dir() {
                fs::create_dir_all(&dst)
                    .with_context(|| format!("No se pudo crear directorio {}", dst.display()))?;
            } else if entry_type.is_file() {
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent).with_context(|| {
                        format!("No se pudo crear directorio padre {}", parent.display())
                    })?;
                }
                let mut out = File::create(&dst)
                    .with_context(|| format!("No se pudo restaurar {}", dst.display()))?;
                io::copy(&mut entry, &mut out)
                    .with_context(|| format!("Error escribiendo {}", dst.display()))?;
            }
        }
        Ok(())
    })();

    if let Err(err) = extract_res {
        remove_path_if_exists(&staging_dir);
        return Err(err);
    }

    // Pass 3: Safe swap inside data_dir with rollback on rename failure
    if let Err(err) = fs::create_dir_all(&rollback_dir) {
        remove_path_if_exists(&staging_dir);
        return Err(err)
            .with_context(|| format!("No se pudo crear respaldo temporal {}", rollback_dir.display()));
    }

    let targets: Vec<&str> = BACKUP_DIRS
        .iter()
        .chain(BACKUP_FILES.iter())
        .copied()
        .collect();

    let mut backed_up: Vec<&str> = Vec::new();
    for name in &targets {
        let current = data_dir.join(name);
        if current.exists() {
            let saved = rollback_dir.join(name);
            if let Err(err) = fs::rename(&current, &saved) {
                for prev in backed_up.iter().rev() {
                    let _ = fs::rename(rollback_dir.join(prev), data_dir.join(prev));
                }
                remove_path_if_exists(&rollback_dir);
                remove_path_if_exists(&staging_dir);
                return Err(err).with_context(|| {
                    format!(
                        "No se pudo mover '{}' a respaldo temporal durante la restauración",
                        current.display()
                    )
                });
            }
            backed_up.push(name);
        }
    }

    let mut placed: Vec<&str> = Vec::new();
    for name in &targets {
        let staged = staging_dir.join(name);
        if staged.exists() {
            let dest = data_dir.join(name);
            if let Err(err) = fs::rename(&staged, &dest) {
                for new_name in placed.iter().rev() {
                    remove_path_if_exists(&data_dir.join(new_name));
                }
                for prev in backed_up.iter().rev() {
                    let _ = fs::rename(rollback_dir.join(prev), data_dir.join(prev));
                }
                remove_path_if_exists(&rollback_dir);
                remove_path_if_exists(&staging_dir);
                return Err(err).with_context(|| {
                    format!("No se pudo activar '{}' desde staging", dest.display())
                });
            }
            placed.push(name);
        }
    }

    // Ensure mods/ directory exists even if the backup omitted an empty mods folder
    let mods_dir = data_dir.join("mods");
    if let Err(err) = fs::create_dir_all(&mods_dir) {
        for new_name in placed.iter().rev() {
            remove_path_if_exists(&data_dir.join(new_name));
        }
        for prev in backed_up.iter().rev() {
            let _ = fs::rename(rollback_dir.join(prev), data_dir.join(prev));
        }
        remove_path_if_exists(&rollback_dir);
        remove_path_if_exists(&staging_dir);
        return Err(err).with_context(|| format!("No se pudo asegurar {}", mods_dir.display()));
    }

    remove_path_if_exists(&staging_dir);
    remove_path_if_exists(&rollback_dir);

    set_restore_lock(backups_dir)?;
    Ok(())
}

pub fn delete_backup(backups_dir: &Path, filename: &str) -> Result<()> {
    let clean_name = validate_backup_filename(filename)?;
    let target = backups_dir.join(&clean_name);
    if !target.is_file() {
        bail!("El backup '{}' no existe", clean_name);
    }
    fs::remove_file(&target)
        .with_context(|| format!("No se pudo eliminar {}", target.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::collections::BTreeSet;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("deneb-{}-{}", label, nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_format_backup_filename_english_month_and_24h() {
        let dt = Local
            .with_ymd_and_hms(2026, 12, 14, 0, 36, 12)
            .single()
            .unwrap();
        assert_eq!(
            format_backup_filename(dt),
            "Backup_14_December_2026_00-36.tar.gz"
        );

        let dt2 = Local
            .with_ymd_and_hms(2026, 1, 5, 21, 7, 0)
            .single()
            .unwrap();
        assert_eq!(
            format_backup_filename(dt2),
            "Backup_5_January_2026_21-07.tar.gz"
        );
    }

    #[test]
    fn test_validate_backup_filename() {
        assert!(validate_backup_filename("Backup_14_December_2026_00-36.tar.gz").is_ok());
        assert!(validate_backup_filename("../Backup_14_December_2026_00-36.tar.gz").is_err());
        assert!(validate_backup_filename("Backup_14_December_2026_00-36.zip").is_err());
        assert!(validate_backup_filename("other.tar.gz").is_err());
    }

    #[test]
    fn test_create_backup_whitelist_and_retention() {
        let root = make_temp_dir("backup-create");
        let data_dir = root.join("server");
        let backups_dir = root.join("backups");
        fs::create_dir_all(data_dir.join("mods")).unwrap();
        fs::create_dir_all(data_dir.join("world/region")).unwrap();
        fs::create_dir_all(data_dir.join("logs")).unwrap();

        fs::write(data_dir.join("mods/fabric-api.jar"), b"PKmod").unwrap();
        fs::write(data_dir.join("world/level.dat"), b"worlddata").unwrap();
        fs::write(data_dir.join("world/region/r.0.0.mca"), b"region").unwrap();
        fs::write(data_dir.join("server.properties"), b"motd=Deneb\n").unwrap();
        fs::write(data_dir.join("ops.json"), b"[]").unwrap();
        // Excluded files/dirs should NOT be backed up (whitelist.json & usercache.json omitted safely)
        fs::write(data_dir.join("fabric-server-mc.1.21.1.jar"), b"PKjar").unwrap();
        fs::write(data_dir.join("logs/latest.log"), b"log").unwrap();

        // Pre-seed two older backups so creating a new one must prune the oldest to keep max 2
        let old1 = backups_dir.join("Backup_1_January_2026_10-00.tar.gz");
        let old2 = backups_dir.join("Backup_2_January_2026_10-00.tar.gz");
        fs::create_dir_all(&backups_dir).unwrap();
        fs::write(&old1, b"old1").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&old2, b"old2").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));

        let created = create_backup_sync(&data_dir, &backups_dir, 2).unwrap();
        let listed = list_backups(&backups_dir).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].filename, created.filename);
        assert!(listed[0].is_latest);
        assert_eq!(listed[1].filename, "Backup_2_January_2026_10-00.tar.gz");
        assert!(!listed[1].is_latest);
        assert!(!old1.exists());

        // Inspect archive entries: only whitelisted paths
        let file = File::open(backups_dir.join(&created.filename)).unwrap();
        let dec = GzDecoder::new(file);
        let mut archive = Archive::new(dec);
        let entries: BTreeSet<String> = archive
            .entries()
            .unwrap()
            .map(|e| e.unwrap().path().unwrap().to_string_lossy().to_string())
            .collect();

        assert!(entries.contains("mods/fabric-api.jar"));
        assert!(entries.contains("world/level.dat"));
        assert!(entries.contains("world/region/r.0.0.mca"));
        assert!(entries.contains("server.properties"));
        assert!(entries.contains("ops.json"));
        assert!(!entries.iter().any(|p| p.contains("latest.log")));
        assert!(!entries.iter().any(|p| p.contains("fabric-server-mc")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_restore_backup_and_lock() {
        let root = make_temp_dir("backup-restore");
        let data_dir = root.join("server");
        let backups_dir = root.join("backups");
        fs::create_dir_all(data_dir.join("mods")).unwrap();
        fs::create_dir_all(data_dir.join("world")).unwrap();

        fs::write(data_dir.join("mods/original.jar"), b"orig-mod").unwrap();
        fs::write(data_dir.join("world/level.dat"), b"orig-world").unwrap();
        fs::write(data_dir.join("server.properties"), b"motd=Original\n").unwrap();
        fs::write(data_dir.join("whitelist.json"), b"[{\"name\":\"Steve\"}]").unwrap();

        let created = create_backup_sync(&data_dir, &backups_dir, 2).unwrap();

        // Mutate server state after backup
        fs::write(data_dir.join("mods/extra.jar"), b"extra").unwrap();
        fs::write(data_dir.join("world/level.dat"), b"mutated").unwrap();
        fs::write(data_dir.join("server.properties"), b"motd=Mutated\n").unwrap();
        fs::write(data_dir.join("usercache.json"), b"[]").unwrap();
        // Server JAR outside backup scope must remain untouched
        fs::write(data_dir.join("fabric-server-launch.jar"), b"keep-me").unwrap();

        assert!(!is_restore_locked(&backups_dir));
        restore_backup_sync(&data_dir, &backups_dir, &created.filename).unwrap();
        assert!(is_restore_locked(&backups_dir));

        assert!(!data_dir.join("mods/extra.jar").exists());
        assert_eq!(
            fs::read(data_dir.join("mods/original.jar")).unwrap(),
            b"orig-mod"
        );
        assert_eq!(
            fs::read(data_dir.join("world/level.dat")).unwrap(),
            b"orig-world"
        );
        assert_eq!(
            fs::read_to_string(data_dir.join("server.properties")).unwrap(),
            "motd=Original\n"
        );
        assert!(!data_dir.join("usercache.json").exists());
        assert_eq!(
            fs::read(data_dir.join("fabric-server-launch.jar")).unwrap(),
            b"keep-me"
        );

        clear_restore_lock(&backups_dir);
        assert!(!is_restore_locked(&backups_dir));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_restore_rejects_traversal_entries() {
        let root = make_temp_dir("backup-traversal");
        let data_dir = root.join("server");
        let backups_dir = root.join("backups");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&backups_dir).unwrap();

        let bad_name = "Backup_14_December_2026_00-36.tar.gz";
        let bad_path = backups_dir.join(bad_name);
        {
            let f = File::create(&bad_path).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut tar = Builder::new(enc);
            let mut header = tar::Header::new_gnu();
            let data = b"malicious";
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, "evil.txt", &data[..]).unwrap();
            tar.into_inner().unwrap().finish().unwrap();
        }

        assert!(restore_backup_sync(&data_dir, &backups_dir, bad_name).is_err());
        assert!(!is_restore_locked(&backups_dir));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_custom_max_backups_and_immediate_prune() {
        let root = make_temp_dir("backup-custom-retention");
        let data_dir = root.join("server");
        let backups_dir = root.join("backups");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&backups_dir).unwrap();
        fs::write(data_dir.join("server.properties"), b"motd=Custom\n").unwrap();

        let b1 = backups_dir.join("Backup_1_January_2026_10-00.tar.gz");
        let b2 = backups_dir.join("Backup_2_January_2026_10-00.tar.gz");
        let b3 = backups_dir.join("Backup_3_January_2026_10-00.tar.gz");
        fs::write(&b1, b"b1").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&b2, b"b2").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&b3, b"b3").unwrap();

        // Reducing limit from 3 -> 1 immediately deletes the 2 oldest backups
        let pruned = enforce_retention_limit(&backups_dir, 1).unwrap();
        assert_eq!(pruned.len(), 2);
        assert!(!b1.exists());
        assert!(!b2.exists());
        assert!(b3.exists());

        std::thread::sleep(std::time::Duration::from_millis(20));
        // Creating a new backup with max_backups = 1 keeps only the newly created backup
        let created = create_backup_sync(&data_dir, &backups_dir, 1).unwrap();
        let listed = list_backups(&backups_dir).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].filename, created.filename);
        assert!(!b3.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_same_minute_backup_collision_uses_incremental_suffix() {
        let root = make_temp_dir("backup-collision");
        let data_dir = root.join("server");
        let backups_dir = root.join("backups");
        fs::create_dir_all(&data_dir).unwrap();
        fs::write(data_dir.join("server.properties"), b"motd=One\n").unwrap();

        let b1 = create_backup_sync(&data_dir, &backups_dir, 5).unwrap();
        let b2 = create_backup_sync(&data_dir, &backups_dir, 5).unwrap();
        let b3 = create_backup_sync(&data_dir, &backups_dir, 5).unwrap();

        assert_ne!(b1.filename, b2.filename);
        assert_ne!(b2.filename, b3.filename);
        assert_ne!(b1.filename, b3.filename);
        assert!(b2.filename.ends_with("_2.tar.gz"));
        assert!(b3.filename.ends_with("_3.tar.gz"));

        let listed = list_backups(&backups_dir).unwrap();
        assert_eq!(listed.len(), 3);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_restore_staging_preserves_state_on_extraction_error() {
        let root = make_temp_dir("backup-staging-fail");
        let data_dir = root.join("server");
        let backups_dir = root.join("backups");
        fs::create_dir_all(data_dir.join("mods")).unwrap();
        fs::create_dir_all(data_dir.join("world")).unwrap();
        fs::create_dir_all(&backups_dir).unwrap();

        fs::write(data_dir.join("mods/keep.jar"), b"original-mod").unwrap();
        fs::write(data_dir.join("world/level.dat"), b"original-world").unwrap();
        fs::write(data_dir.join("server.properties"), b"motd=KeepMe\n").unwrap();

        let bad_name = "Backup_14_December_2026_00-36.tar.gz";
        let bad_path = backups_dir.join(bad_name);
        {
            let f = File::create(&bad_path).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut tar = Builder::new(enc);
            let mut header = tar::Header::new_gnu();
            let data = b"ok-data";
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, "server.properties", &data[..])
                .unwrap();
            tar.into_inner().unwrap().finish().unwrap();
        }
        // Truncate gzip stream so validation/extraction fails
        let mut raw = fs::read(&bad_path).unwrap();
        raw.truncate(raw.len() / 2);
        fs::write(&bad_path, raw).unwrap();

        assert!(restore_backup_sync(&data_dir, &backups_dir, bad_name).is_err());
        assert!(!is_restore_locked(&backups_dir));
        assert_eq!(
            fs::read(data_dir.join("mods/keep.jar")).unwrap(),
            b"original-mod"
        );
        assert_eq!(
            fs::read(data_dir.join("world/level.dat")).unwrap(),
            b"original-world"
        );
        assert_eq!(
            fs::read_to_string(data_dir.join("server.properties")).unwrap(),
            "motd=KeepMe\n"
        );
        let leftovers: Vec<String> = fs::read_dir(&data_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with(".deneb-restore-"))
            .collect();
        assert!(leftovers.is_empty());

        let _ = fs::remove_dir_all(&root);
    }
}
