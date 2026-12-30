use crate::models::BackupItem;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Datelike, Local, Timelike, Utc};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use tar::{Archive, Builder, EntryType};

pub const BACKUP_DIRS: &[&str] = &["mods", "plugins", "world"];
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

// FIPS 180-4 SHA-256 constants (first 32 bits of fractional parts of cube roots of first 64 primes)
const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    bit_len: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            bit_len: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.bit_len = self.bit_len.wrapping_add((data.len() as u64).wrapping_mul(8));
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                Self::compress(&mut self.state, &self.buf);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: &[u8; 64] = data[..64].try_into().unwrap();
            Self::compress(&mut self.state, block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        let bit_len = self.bit_len;
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            Self::compress(&mut self.state, &self.buf);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        Self::compress(&mut self.state, &self.buf);

        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        hex::encode(out)
    }
}

#[cfg(test)]
fn sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize_hex()
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file =
        File::open(path).with_context(|| format!("Failed to open {} for SHA-256", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .with_context(|| format!("Failed to read {} for SHA-256", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}

pub fn sha256_sidecar_path(archive_path: &Path) -> PathBuf {
    let name = archive_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("backup.tar.gz");
    archive_path.with_file_name(format!("{}.sha256", name))
}

fn write_sha256_sidecar(archive_path: &Path, filename: &str, digest: &str) -> Result<()> {
    let sidecar = sha256_sidecar_path(archive_path);
    let tmp = sidecar.with_file_name(format!(".{}.sha256.tmp", filename));
    fs::write(&tmp, format!("{}  {}\n", digest, filename))
        .with_context(|| format!("Failed to write checksum sidecar {}", tmp.display()))?;
    fs::rename(&tmp, &sidecar)
        .with_context(|| format!("Failed to save checksum sidecar {}", sidecar.display()))?;
    Ok(())
}

fn read_sha256_sidecar(archive_path: &Path) -> Result<Option<String>> {
    let sidecar = sha256_sidecar_path(archive_path);
    if !sidecar.is_file() {
        return Ok(None);
    }
    let content = fs::read_to_string(&sidecar)
        .with_context(|| format!("Failed to read checksum sidecar {}", sidecar.display()))?;
    let digest = content
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("Invalid SHA-256 sidecar format in {}", sidecar.display());
    }
    Ok(Some(digest))
}

fn remove_sha256_sidecar(archive_path: &Path) {
    let sidecar = sha256_sidecar_path(archive_path);
    if sidecar.exists() {
        let _ = fs::remove_file(&sidecar);
    }
}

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
        bail!("Invalid backup filename");
    }
    if !trimmed.starts_with("Backup_") || !trimmed.ends_with(".tar.gz") {
        bail!("Only Backup_*.tar.gz files are allowed");
    }
    Ok(trimmed.to_string())
}

pub fn is_restore_locked(backups_dir: &Path) -> bool {
    backups_dir.join(RESTORE_LOCK_FILE).exists()
}

pub fn set_restore_lock(backups_dir: &Path) -> Result<()> {
    fs::create_dir_all(backups_dir)
        .with_context(|| format!("Failed to create {}", backups_dir.display()))?;
    let lock_path = backups_dir.join(RESTORE_LOCK_FILE);
    fs::write(&lock_path, format!("locked_at={}\n", Utc::now().to_rfc3339()))
        .with_context(|| format!("Failed to write {}", lock_path.display()))?;
    Ok(())
}

pub fn clear_restore_lock(backups_dir: &Path) {
    let lock_path = backups_dir.join(RESTORE_LOCK_FILE);
    if lock_path.exists() {
        let _ = fs::remove_file(&lock_path);
    }
}

fn collect_backup_files(
    backups_dir: &Path,
) -> Result<Vec<(PathBuf, BackupItem, std::time::SystemTime)>> {
    if !backups_dir.exists() {
        return Ok(vec![]);
    }

    let mut items = Vec::new();
    for entry in fs::read_dir(backups_dir)
        .with_context(|| format!("Failed to read {}", backups_dir.display()))?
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
        let path = entry.path();
        let sha256 = read_sha256_sidecar(&path).ok().flatten();
        items.push((
            path,
            BackupItem {
                filename,
                size_bytes: meta.len(),
                created_at,
                is_latest: false,
                sha256,
            },
            modified,
        ));
    }

    // Sort newest first (mtime desc, filename desc tie-breaker)
    items.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.filename.cmp(&a.1.filename)));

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

/// Removes oldest backups (and their `.sha256` sidecars) beyond `max_backups`.
pub fn enforce_retention_limit(backups_dir: &Path, max_backups: usize) -> Result<Vec<String>> {
    let items = collect_backup_files(backups_dir)?;
    let mut deleted = Vec::new();
    for (path, item, _) in items.into_iter().skip(max_backups) {
        fs::remove_file(&path)
            .with_context(|| format!("Failed to delete old backup {}", path.display()))?;
        remove_sha256_sidecar(&path);
        deleted.push(item.filename);
    }
    Ok(deleted)
}

/// Creates a `.tar.gz` backup and its `.sha256` sidecar containing strictly:
/// - directories: `mods/`, `plugins/`, `world/`
/// - files: `usercache.json`, `ops.json`, `server.properties`, `whitelist.json`
/// Missing optional items are skipped without error, and retention is enforced (up to `max_backups`).
pub fn create_backup_sync(
    data_dir: &Path,
    backups_dir: &Path,
    max_backups: usize,
) -> Result<BackupItem> {
    if !data_dir.exists() {
        bail!("Server directory does not exist: {}", data_dir.display());
    }

    fs::create_dir_all(backups_dir)
        .with_context(|| format!("Failed to create {}", backups_dir.display()))?;

    let filename = resolve_unique_backup_filename(backups_dir, Local::now());
    let tmp_path = backups_dir.join(".backup-in-progress.tar.gz.tmp");
    if tmp_path.exists() {
        let _ = fs::remove_file(&tmp_path);
    }

    {
        let tar_gz = File::create(&tmp_path)
            .with_context(|| format!("Failed to create {}", tmp_path.display()))?;
        let enc = GzEncoder::new(tar_gz, Compression::default());
        let mut tar = Builder::new(enc);

        for dir_name in BACKUP_DIRS {
            let src_dir = data_dir.join(dir_name);
            if src_dir.is_dir() {
                tar.append_dir_all(dir_name, &src_dir)
                    .with_context(|| format!("Failed to archive directory {}", src_dir.display()))?;
            }
        }

        for file_name in BACKUP_FILES {
            let src_file = data_dir.join(file_name);
            if src_file.is_file() {
                tar.append_path_with_name(&src_file, file_name)
                    .with_context(|| format!("Failed to archive file {}", src_file.display()))?;
            }
        }

        let enc = tar.into_inner()?;
        enc.finish()?;
    }

    let final_path = backups_dir.join(&filename);
    fs::rename(&tmp_path, &final_path)
        .with_context(|| format!("Failed to save backup {}", final_path.display()))?;

    let digest = sha256_file(&final_path)?;
    write_sha256_sidecar(&final_path, &filename, &digest)?;

    enforce_retention_limit(backups_dir, max_backups)?;

    let meta = fs::metadata(&final_path)
        .with_context(|| format!("Failed to read metadata for {}", final_path.display()))?;
    let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);

    Ok(BackupItem {
        filename,
        size_bytes: meta.len(),
        created_at: DateTime::<Utc>::from(modified),
        is_latest: true,
        sha256: Some(digest),
    })
}

fn validate_archive_entry_path(raw_path: &Path, entry_type: EntryType) -> Result<PathBuf> {
    if matches!(entry_type, EntryType::Symlink | EntryType::Link) {
        bail!("Backup archive contains disallowed symbolic or hard links.");
    }

    let mut clean_parts: Vec<std::ffi::OsString> = Vec::new();
    for comp in raw_path.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => clean_parts.push(seg.to_os_string()),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("Unsafe path detected in backup archive: {}", raw_path.display());
            }
        }
    }

    if clean_parts.is_empty() {
        bail!("Backup archive contains an empty path entry");
    }

    let first = clean_parts[0].to_string_lossy();
    let is_allowed_dir = BACKUP_DIRS.contains(&first.as_ref());
    let is_allowed_file = BACKUP_FILES.contains(&first.as_ref());

    if !is_allowed_dir && !is_allowed_file {
        bail!("Disallowed item in backup archive: '{}'", raw_path.display());
    }

    if is_allowed_file && (clean_parts.len() > 1 || entry_type.is_dir()) {
        bail!(
            "Invalid backup archive structure for '{}'",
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

/// Validates checksum (when a `.sha256` sidecar exists), performs a full dry-run read
/// of the `.tar.gz` archive, extracts into a staging directory inside `data_dir`, and
/// swaps with rollback so failures preserve the previous server state untouched.
/// Returns `Ok(true)` if a `.sha256` checksum was verified, or `Ok(false)` for legacy backups.
pub fn restore_backup_sync(data_dir: &Path, backups_dir: &Path, filename: &str) -> Result<bool> {
    let clean_name = validate_backup_filename(filename)?;
    let archive_path = backups_dir.join(&clean_name);
    if !archive_path.is_file() {
        bail!("Backup '{}' does not exist", clean_name);
    }

    // Pass 0: Verify SHA-256 sidecar if present (legacy backups without sidecar remain compatible)
    let checksum_verified = match read_sha256_sidecar(&archive_path)? {
        Some(expected_digest) => {
            let actual_digest = sha256_file(&archive_path)?;
            if actual_digest != expected_digest {
                bail!(
                    "Backup checksum mismatch for '{}' (expected {}, got {})",
                    clean_name,
                    &expected_digest[..12],
                    &actual_digest[..12]
                );
            }
            true
        }
        None => false,
    };

    // Pass 1: Full dry-run validation (paths, entry types, and complete decompression stream)
    {
        let file = File::open(&archive_path)
            .with_context(|| format!("Failed to open {}", archive_path.display()))?;
        let dec = GzDecoder::new(file);
        let mut archive = Archive::new(dec);
        let mut entry_count: usize = 0;
        for entry in archive
            .entries()
            .context("Corrupt backup archive header")?
        {
            let mut entry = entry.context("Corrupt entry inside .tar.gz backup")?;
            let entry_type = entry.header().entry_type();
            let path = entry.path()?.into_owned();
            validate_archive_entry_path(&path, entry_type)?;
            if entry_type.is_file() {
                io::copy(&mut entry, &mut io::sink())
                    .with_context(|| format!("Corrupt or truncated file '{}' in backup archive", path.display()))?;
            }
            entry_count += 1;
        }
        if entry_count == 0 {
            bail!("Backup archive '{}' is empty", clean_name);
        }
    }

    fs::create_dir_all(data_dir)
        .with_context(|| format!("Failed to create {}", data_dir.display()))?;

    let staging_dir = data_dir.join(unique_restore_temp_name("staging"));
    let rollback_dir = data_dir.join(unique_restore_temp_name("prev"));

    fs::create_dir_all(&staging_dir)
        .with_context(|| format!("Failed to create staging directory {}", staging_dir.display()))?;

    // Pass 2: Extract validated archive completely inside staging_dir
    let extract_res: Result<()> = (|| {
        let file = File::open(&archive_path)
            .with_context(|| format!("Failed to open {}", archive_path.display()))?;
        let dec = GzDecoder::new(file);
        let mut archive = Archive::new(dec);
        for entry in archive.entries()? {
            let mut entry = entry.context("Corrupt entry inside .tar.gz backup")?;
            let entry_type = entry.header().entry_type();
            let raw_path = entry.path()?.into_owned();
            let rel_path = validate_archive_entry_path(&raw_path, entry_type)?;
            let dst = staging_dir.join(&rel_path);

            if entry_type.is_dir() {
                fs::create_dir_all(&dst)
                    .with_context(|| format!("Failed to create directory {}", dst.display()))?;
            } else if entry_type.is_file() {
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent).with_context(|| {
                        format!("Failed to create parent directory {}", parent.display())
                    })?;
                }
                let mut out = File::create(&dst)
                    .with_context(|| format!("Failed to restore {}", dst.display()))?;
                io::copy(&mut entry, &mut out)
                    .with_context(|| format!("Failed to write {}", dst.display()))?;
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
        return Err(err).with_context(|| {
            format!(
                "Failed to create rollback directory {}",
                rollback_dir.display()
            )
        });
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
                        "Failed to move '{}' to temporary rollback directory during restore",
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
                    format!("Failed to activate '{}' from staging directory", dest.display())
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
        return Err(err).with_context(|| format!("Failed to ensure {}", mods_dir.display()));
    }

    remove_path_if_exists(&staging_dir);
    remove_path_if_exists(&rollback_dir);

    set_restore_lock(backups_dir)?;
    Ok(checksum_verified)
}

pub fn delete_backup(backups_dir: &Path, filename: &str) -> Result<()> {
    let clean_name = validate_backup_filename(filename)?;
    let target = backups_dir.join(&clean_name);
    if !target.is_file() {
        bail!("Backup '{}' does not exist", clean_name);
    }
    fs::remove_file(&target)
        .with_context(|| format!("Failed to delete {}", target.display()))?;
    remove_sha256_sidecar(&target);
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
    fn test_sha256_nist_vectors() {
        assert_eq!(
            sha256_bytes(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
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
        fs::create_dir_all(data_dir.join("plugins")).unwrap();
        fs::create_dir_all(data_dir.join("world/region")).unwrap();
        fs::create_dir_all(data_dir.join("logs")).unwrap();

        fs::write(data_dir.join("mods/fabric-api.jar"), b"PKmod").unwrap();
        fs::write(data_dir.join("plugins/essentials.jar"), b"PKplugin").unwrap();
        fs::write(data_dir.join("world/level.dat"), b"worlddata").unwrap();
        fs::write(data_dir.join("world/region/r.0.0.mca"), b"region").unwrap();
        fs::write(data_dir.join("server.properties"), b"motd=Deneb\n").unwrap();
        fs::write(data_dir.join("ops.json"), b"[]").unwrap();
        fs::write(data_dir.join("fabric-server-mc.1.21.1.jar"), b"PKjar").unwrap();
        fs::write(data_dir.join("logs/latest.log"), b"log").unwrap();

        let old1 = backups_dir.join("Backup_1_January_2026_10-00.tar.gz");
        let old2 = backups_dir.join("Backup_2_January_2026_10-00.tar.gz");
        fs::create_dir_all(&backups_dir).unwrap();
        fs::write(&old1, b"old1").unwrap();
        fs::write(sha256_sidecar_path(&old1), format!("{}  Backup_1_January_2026_10-00.tar.gz\n", sha256_bytes(b"old1"))).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&old2, b"old2").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));

        let created = create_backup_sync(&data_dir, &backups_dir, 2).unwrap();
        assert!(created.sha256.is_some());
        let listed = list_backups(&backups_dir).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].filename, created.filename);
        assert!(listed[0].is_latest);
        assert_eq!(listed[0].sha256, created.sha256);
        assert_eq!(listed[1].filename, "Backup_2_January_2026_10-00.tar.gz");
        assert!(!listed[1].is_latest);
        assert!(!old1.exists());
        assert!(!sha256_sidecar_path(&old1).exists());

        let file = File::open(backups_dir.join(&created.filename)).unwrap();
        let dec = GzDecoder::new(file);
        let mut archive = Archive::new(dec);
        let entries: BTreeSet<String> = archive
            .entries()
            .unwrap()
            .map(|e| e.unwrap().path().unwrap().to_string_lossy().to_string())
            .collect();

        assert!(entries.contains("mods/fabric-api.jar"));
        assert!(entries.contains("plugins/essentials.jar"));
        assert!(entries.contains("world/level.dat"));
        assert!(entries.contains("world/region/r.0.0.mca"));
        assert!(entries.contains("server.properties"));
        assert!(entries.contains("ops.json"));
        assert!(!entries.iter().any(|p| p.contains("latest.log")));
        assert!(!entries.iter().any(|p| p.contains("fabric-server-mc")));

        delete_backup(&backups_dir, &created.filename).unwrap();
        assert!(!sha256_sidecar_path(&backups_dir.join(&created.filename)).exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_restore_backup_and_lock() {
        let root = make_temp_dir("backup-restore");
        let data_dir = root.join("server");
        let backups_dir = root.join("backups");
        fs::create_dir_all(data_dir.join("mods")).unwrap();
        fs::create_dir_all(data_dir.join("plugins")).unwrap();
        fs::create_dir_all(data_dir.join("world")).unwrap();

        fs::write(data_dir.join("mods/original.jar"), b"orig-mod").unwrap();
        fs::write(data_dir.join("plugins/orig-plugin.jar"), b"orig-plugin").unwrap();
        fs::write(data_dir.join("world/level.dat"), b"orig-world").unwrap();
        fs::write(data_dir.join("server.properties"), b"motd=Original\n").unwrap();
        fs::write(data_dir.join("whitelist.json"), b"[{\"name\":\"Steve\"}]").unwrap();

        let created = create_backup_sync(&data_dir, &backups_dir, 2).unwrap();

        fs::write(data_dir.join("mods/extra.jar"), b"extra").unwrap();
        fs::write(data_dir.join("plugins/extra-plugin.jar"), b"extra-plugin").unwrap();
        fs::write(data_dir.join("world/level.dat"), b"mutated").unwrap();
        fs::write(data_dir.join("server.properties"), b"motd=Mutated\n").unwrap();
        fs::write(data_dir.join("usercache.json"), b"[]").unwrap();
        fs::write(data_dir.join("fabric-server-launch.jar"), b"keep-me").unwrap();

        assert!(!is_restore_locked(&backups_dir));
        let verified = restore_backup_sync(&data_dir, &backups_dir, &created.filename).unwrap();
        assert!(verified);
        assert!(is_restore_locked(&backups_dir));

        assert!(!data_dir.join("mods/extra.jar").exists());
        assert!(!data_dir.join("plugins/extra-plugin.jar").exists());
        assert_eq!(
            fs::read(data_dir.join("mods/original.jar")).unwrap(),
            b"orig-mod"
        );
        assert_eq!(
            fs::read(data_dir.join("plugins/orig-plugin.jar")).unwrap(),
            b"orig-plugin"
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
    fn test_restore_rejects_sha256_mismatch_without_touching_data_dir() {
        let root = make_temp_dir("backup-sha-mismatch");
        let data_dir = root.join("server");
        let backups_dir = root.join("backups");
        fs::create_dir_all(&data_dir).unwrap();
        fs::write(data_dir.join("server.properties"), b"motd=Original\n").unwrap();

        let created = create_backup_sync(&data_dir, &backups_dir, 2).unwrap();
        fs::write(data_dir.join("server.properties"), b"motd=KeepIntact\n").unwrap();

        // Tamper with sidecar checksum
        let sidecar = sha256_sidecar_path(&backups_dir.join(&created.filename));
        fs::write(&sidecar, format!("{}  {}\n", "0".repeat(64), created.filename)).unwrap();

        let err = restore_backup_sync(&data_dir, &backups_dir, &created.filename)
            .unwrap_err()
            .to_string();
        assert!(err.contains("checksum mismatch"));
        assert!(!is_restore_locked(&backups_dir));
        assert_eq!(
            fs::read_to_string(data_dir.join("server.properties")).unwrap(),
            "motd=KeepIntact\n"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_restore_allows_legacy_backup_without_sha256_sidecar() {
        let root = make_temp_dir("backup-legacy-no-sha");
        let data_dir = root.join("server");
        let backups_dir = root.join("backups");
        fs::create_dir_all(&data_dir).unwrap();
        fs::write(data_dir.join("server.properties"), b"motd=Legacy\n").unwrap();

        let created = create_backup_sync(&data_dir, &backups_dir, 2).unwrap();
        remove_sha256_sidecar(&backups_dir.join(&created.filename));
        fs::write(data_dir.join("server.properties"), b"motd=Changed\n").unwrap();

        let verified = restore_backup_sync(&data_dir, &backups_dir, &created.filename).unwrap();
        assert!(!verified);
        assert_eq!(
            fs::read_to_string(data_dir.join("server.properties")).unwrap(),
            "motd=Legacy\n"
        );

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

        let pruned = enforce_retention_limit(&backups_dir, 1).unwrap();
        assert_eq!(pruned.len(), 2);
        assert!(!b1.exists());
        assert!(!b2.exists());
        assert!(b3.exists());

        std::thread::sleep(std::time::Duration::from_millis(20));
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
