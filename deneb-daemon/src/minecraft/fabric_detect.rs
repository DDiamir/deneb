use crate::config::{MinecraftConfig, SUPPORTED_JAVA_MAJORS};
use crate::models::{
    EngineManifest, EngineType, InstalledFabricInfo, InstalledSoftwareInfo, LaunchMode,
};
use anyhow::{Context, Result};
use chrono::Utc;
use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const ENGINE_MANIFEST_FILENAME: &str = ".deneb-engine.json";

pub fn is_eula_accepted(data_dir: &Path) -> bool {
    let eula_path = data_dir.join("eula.txt");
    let Ok(content) = fs::read_to_string(eula_path) else {
        return false;
    };
    content.lines().any(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return false;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            k.trim().eq_ignore_ascii_case("eula") && v.trim().eq_ignore_ascii_case("true")
        } else {
            false
        }
    })
}

pub fn accept_eula_in_dir(data_dir: &Path) -> Result<()> {
    fs::create_dir_all(data_dir)
        .with_context(|| format!("Failed to create {}", data_dir.display()))?;
    let eula_path = data_dir.join("eula.txt");
    let content = format!(
        "#By changing the setting below to TRUE you are indicating your agreement to our EULA (https://aka.ms/MinecraftEULA).\n#Accepted via Deneb on {}\neula=true\n",
        Utc::now().to_rfc3339()
    );
    fs::write(&eula_path, content)
        .with_context(|| format!("Failed to write {}", eula_path.display()))?;
    Ok(())
}

pub fn parse_mc_version_tuple(mc_version: &str) -> Option<(u32, u32, u32)> {
    static VER_RE: OnceLock<Regex> = OnceLock::new();
    let re = VER_RE.get_or_init(|| Regex::new(r"^(\d+)\.(\d+)(?:\.(\d+))?").unwrap());
    let caps = re.captures(mc_version)?;
    let major: u32 = caps.get(1)?.as_str().parse().ok()?;
    let minor: u32 = caps.get(2)?.as_str().parse().ok()?;
    let patch: u32 = caps
        .get(3)
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(0);
    Some((major, minor, patch))
}

pub fn java_major_from_label(label: &str) -> u8 {
    if label.contains("25") {
        25
    } else if label.contains("21") {
        21
    } else if label.contains("17") {
        17
    } else if label.contains("16") {
        16
    } else if label.contains("8") {
        8
    } else {
        21
    }
}

pub fn java_label_for_major(major: u8) -> &'static str {
    match major {
        8 => "Temurin 8 JRE",
        16 => "Temurin 16 JRE",
        17 => "Temurin 17 JRE",
        21 => "Temurin 21 JRE",
        25 => "Temurin 25 JRE",
        _ => "Temurin 21 JRE",
    }
}

/// Returns the required Eclipse Temurin major version for a given Minecraft version string.
/// - `1.0` – `1.16.5` -> Java 8
/// - `1.17` – `1.17.1` -> Java 16
/// - `1.18` – `1.20.4` -> Java 17
/// - `1.20.5` – `1.21.11` -> Java 21
/// - `26.1+` -> Java 25
pub fn required_java_major_for_mc(mc_version: Option<&str>) -> u8 {
    if let Some(ver_str) = mc_version {
        if let Some(tuple) = parse_mc_version_tuple(ver_str) {
            if tuple < (1, 17, 0) {
                return 8;
            } else if tuple < (1, 18, 0) {
                return 16;
            } else if tuple < (1, 20, 5) {
                return 17;
            } else if tuple < (26, 1, 0) {
                return 21;
            } else {
                return 25;
            }
        }
    }
    21
}

/// Filters JVM arguments for the selected Java major version (8, 16, 17, 21, 25).
/// - Always removes `-XX:+AlwaysPreTouch` (Deneb dynamic heap policy).
/// - Removes version-incompatible flags per HotSpot release.
/// - Ensures `-XX:+UnlockExperimentalVMOptions` precedes experimental G1GC options.
pub fn filter_jvm_args_for_java(jvm_args: &[String], java_major: u8) -> Vec<String> {
    let mut filtered: Vec<String> = jvm_args
        .iter()
        .filter(|arg| {
            let s = arg.trim();
            if s.is_empty() || s == "-XX:+AlwaysPreTouch" {
                return false;
            }
            if java_major == 8 {
                let incompatible_java8 = s.starts_with("--add-opens")
                    || s.starts_with("--add-exports")
                    || s.starts_with("--add-modules")
                    || s.starts_with("--enable-native-access")
                    || s == "--enable-preview"
                    || s.starts_with("-Xlog:")
                    || s == "-XX:+UseZGC"
                    || s == "-XX:+ZGenerational"
                    || s == "-XX:-ZGenerational"
                    || s == "-XX:+UseShenandoahGC"
                    || s.starts_with("-XX:SoftMaxHeapSize")
                    || s.starts_with("-XX:G1PeriodicGCInterval")
                    || s == "-XX:+UseCompactObjectHeaders";
                if incompatible_java8 {
                    return false;
                }
            }
            if java_major < 17 && s.starts_with("--enable-native-access") {
                return false;
            }
            if java_major < 21 && (s == "-XX:+ZGenerational" || s == "-XX:-ZGenerational") {
                return false;
            }
            if java_major < 24 && s == "-XX:+UseCompactObjectHeaders" {
                return false;
            }
            if java_major >= 16 {
                let removed_legacy = s == "-XX:+UseConcMarkSweepGC"
                    || s == "-XX:+CMSIncrementalMode"
                    || s == "-XX:+CMSParallelRemarkEnabled"
                    || s.starts_with("-XX:CMSInitiatingOccupancyFraction")
                    || s == "-XX:+UseCMSInitiatingOccupancyOnly"
                    || s == "-XX:+UseParNewGC"
                    || s == "-XX:+AggressiveOpts"
                    || s.starts_with("-XX:PermSize")
                    || s.starts_with("-XX:MaxPermSize");
                if removed_legacy {
                    return false;
                }
            }
            if java_major >= 18 && (s == "-XX:+UseBiasedLocking" || s == "-XX:-UseBiasedLocking") {
                return false;
            }
            if java_major >= 24 && (s == "-XX:+ZGenerational" || s == "-XX:-ZGenerational") {
                return false;
            }
            true
        })
        .cloned()
        .collect();

    let uses_experimental_g1 = filtered.iter().any(|s| {
        s.starts_with("-XX:G1NewSizePercent")
            || s.starts_with("-XX:G1MaxNewSizePercent")
            || s.starts_with("-XX:G1MixedGCLiveThresholdPercent")
    });
    if uses_experimental_g1 {
        let unlock_flag = "-XX:+UnlockExperimentalVMOptions";
        let unlock_pos = filtered.iter().position(|s| s == unlock_flag);
        let first_exp_pos = filtered.iter().position(|s| {
            s.starts_with("-XX:G1NewSizePercent")
                || s.starts_with("-XX:G1MaxNewSizePercent")
                || s.starts_with("-XX:G1MixedGCLiveThresholdPercent")
        });
        match (unlock_pos, first_exp_pos) {
            (None, Some(exp_idx)) => {
                filtered.insert(exp_idx, unlock_flag.to_string());
            }
            (Some(u_idx), Some(exp_idx)) if u_idx > exp_idx => {
                let item = filtered.remove(u_idx);
                filtered.insert(exp_idx, item);
            }
            _ => {}
        }
    }

    filtered
}

/// Selects the appropriate Eclipse Temurin runtime for the given Minecraft version:
/// - `1.0` – `1.16.5` -> Temurin 8
/// - `1.17` – `1.17.1` -> Temurin 16
/// - `1.18` – `1.20.4` -> Temurin 17
/// - `1.20.5` – `1.21.11` -> Temurin 21
/// - `26.1+` -> Temurin 25
pub fn select_java_for_mc(
    mc_version: Option<&str>,
    cfg: &MinecraftConfig,
) -> (PathBuf, &'static str) {
    let major = required_java_major_for_mc(mc_version);
    (cfg.resolve_java_bin(major), java_label_for_major(major))
}

pub fn parse_fabric_jar_metadata(
    filename: &str,
) -> (Option<String>, Option<String>, Option<String>) {
    static JAR_RE: OnceLock<Regex> = OnceLock::new();
    let re = JAR_RE.get_or_init(|| {
        Regex::new(
            r"^fabric-server-mc\.([0-9A-Za-z._+-]+)-loader\.([0-9A-Za-z._+-]+)-launcher\.([0-9A-Za-z._+-]+)\.jar$",
        )
        .unwrap()
    });

    if let Some(caps) = re.captures(filename) {
        return (
            Some(caps[1].to_string()),
            Some(caps[2].to_string()),
            Some(caps[3].to_string()),
        );
    }

    static MC_ONLY_RE: OnceLock<Regex> = OnceLock::new();
    let mc_re =
        MC_ONLY_RE.get_or_init(|| Regex::new(r"fabric-server-mc\.(\d+\.\d+(?:\.\d+)?)").unwrap());
    let mc = mc_re.captures(filename).map(|c| c[1].to_string());
    (mc, None, None)
}

/// Fabric is supported exclusively from Minecraft `1.14` onwards.
pub fn is_fabric_supported_mc_version(mc_version: &str) -> bool {
    parse_mc_version_tuple(mc_version)
        .map(|t| t >= (1, 14, 0))
        .unwrap_or(false)
}

/// NeoForge is supported exclusively from Minecraft `1.20.2` onwards.
pub fn is_neoforge_supported_mc_version(mc_version: &str) -> bool {
    parse_mc_version_tuple(mc_version)
        .map(|t| t >= (1, 20, 2))
        .unwrap_or(false)
}

pub fn is_safe_relative_args_file(rel: &str) -> bool {
    let trimmed = rel.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
        || !trimmed.ends_with("unix_args.txt")
    {
        return false;
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        return false;
    }
    !path.components().any(|c| {
        matches!(
            c,
            std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_)
        )
    })
}

pub fn is_safe_jar_filename(name: &str) -> bool {
    let jar = name.trim();
    !jar.is_empty()
        && !jar.starts_with('.')
        && !jar.contains('/')
        && !jar.contains('\\')
        && !jar.contains("..")
        && !jar.contains('\0')
        && jar.to_lowercase().ends_with(".jar")
}

pub fn read_engine_manifest(data_dir: &Path) -> Option<EngineManifest> {
    let manifest_path = data_dir.join(ENGINE_MANIFEST_FILENAME);
    let content = fs::read_to_string(manifest_path).ok()?;
    let manifest: EngineManifest = serde_json::from_str(&content).ok()?;
    match manifest.launch_mode {
        LaunchMode::Jar => {
            if !is_safe_jar_filename(&manifest.jar_filename) {
                return None;
            }
        }
        LaunchMode::ArgsFile => {
            let args_file = manifest.args_file.as_deref()?;
            if !is_safe_relative_args_file(args_file) {
                return None;
            }
        }
    }
    Some(manifest)
}

pub fn find_unix_args_file(data_dir: &Path, engine: EngineType) -> Option<String> {
    let rel_base = match engine {
        EngineType::Forge => "libraries/net/minecraftforge/forge",
        EngineType::NeoForge => "libraries/net/neoforged/neoforge",
        _ => return None,
    };
    let base_dir = data_dir.join(rel_base);
    let Ok(entries) = fs::read_dir(&base_dir) else {
        return None;
    };
    let mut found: Vec<(String, std::time::SystemTime)> = Vec::new();
    for entry in entries.flatten() {
        let ver_name = entry.file_name().to_string_lossy().to_string();
        if ver_name.starts_with('.') || ver_name.contains("..") {
            continue;
        }
        let candidate = entry.path().join("unix_args.txt");
        if let Ok(meta) = fs::metadata(&candidate) {
            if meta.is_file() {
                let rel = format!("{}/{}/unix_args.txt", rel_base, ver_name);
                if is_safe_relative_args_file(&rel) {
                    let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                    found.push((rel, mtime));
                }
            }
        }
    }
    found.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    found.into_iter().next().map(|(rel, _)| rel)
}

pub fn parse_forge_jar_metadata(filename: &str) -> (Option<String>, Option<String>) {
    static FORGE_RE: OnceLock<Regex> = OnceLock::new();
    let re = FORGE_RE.get_or_init(|| {
        Regex::new(r"^forge-([0-9]+\.[0-9]+(?:\.[0-9]+)?)-([0-9A-Za-z._+-]+?)(?:-universal)?\.jar$")
            .unwrap()
    });
    if let Some(caps) = re.captures(filename) {
        return (Some(caps[1].to_string()), Some(caps[2].to_string()));
    }
    (None, None)
}

pub fn parse_paper_jar_metadata(filename: &str) -> (Option<String>, Option<String>) {
    static PAPER_RE: OnceLock<Regex> = OnceLock::new();
    let re = PAPER_RE.get_or_init(|| {
        Regex::new(r"^paper-([0-9A-Za-z._+-]+)-(\d+)\.jar$").unwrap()
    });
    if let Some(caps) = re.captures(filename) {
        return (Some(caps[1].to_string()), Some(caps[2].to_string()));
    }
    (None, None)
}

pub fn parse_vanilla_jar_metadata(filename: &str) -> Option<String> {
    static VANILLA_RE: OnceLock<Regex> = OnceLock::new();
    let re = VANILLA_RE.get_or_init(|| {
        Regex::new(r"^(?:vanilla-server-|minecraft_server\.)([0-9A-Za-z._+-]+)\.jar$").unwrap()
    });
    re.captures(filename).map(|caps| caps[1].to_string())
}

pub fn detect_server_software(cfg: &MinecraftConfig) -> InstalledSoftwareInfo {
    // 1. Prefer explicit .deneb-engine.json manifest if its target file exists on disk
    if let Some(manifest) = read_engine_manifest(&cfg.data_dir) {
        let target_exists = match manifest.launch_mode {
            LaunchMode::Jar => cfg.data_dir.join(&manifest.jar_filename).is_file(),
            LaunchMode::ArgsFile => manifest
                .args_file
                .as_deref()
                .map(|rel| cfg.data_dir.join(rel).is_file())
                .unwrap_or(false),
        };
        if target_exists {
            let java_major = if SUPPORTED_JAVA_MAJORS.contains(&manifest.java_major) {
                manifest.java_major
            } else {
                required_java_major_for_mc(Some(&manifest.mc_version))
            };
            let java_bin = cfg.resolve_java_bin(java_major);
            let java_label = java_label_for_major(java_major);
            let build = manifest
                .build
                .or_else(|| manifest.loader_version.clone());

            let (jar_name, args_file) = match manifest.launch_mode {
                LaunchMode::Jar => (Some(manifest.jar_filename), None),
                LaunchMode::ArgsFile => (None, manifest.args_file),
            };

            return InstalledSoftwareInfo {
                engine: Some(manifest.engine),
                jar_name,
                launch_mode: manifest.launch_mode,
                args_file,
                mc_version: Some(manifest.mc_version),
                build,
                loader_version: manifest.loader_version,
                launcher_version: manifest.launcher_version,
                selected_java_major: java_major,
                selected_java_bin: java_bin.display().to_string(),
                selected_java_label: java_label.to_string(),
            };
        }
    }

    // 2. Fallback scan for legacy/manual installs without .deneb-engine.json
    if let Some(nf_args) = find_unix_args_file(&cfg.data_dir, EngineType::NeoForge) {
        let ver_dir = nf_args
            .split('/')
            .nth(4)
            .map(String::from);
        let mc_guess = ver_dir.as_deref().and_then(|v| {
            let parts: Vec<&str> = v.split('.').collect();
            if parts.len() >= 2 {
                let maj: u32 = parts[0].parse().ok()?;
                let min: u32 = parts[1].parse().ok()?;
                if maj >= 26 {
                    Some(format!("{}.{}", maj, min))
                } else if min == 0 {
                    Some(format!("1.{}", maj))
                } else {
                    Some(format!("1.{}.{}", maj, min))
                }
            } else {
                None
            }
        });
        let java_major = required_java_major_for_mc(mc_guess.as_deref());
        let (java_bin, java_label) = select_java_for_mc(mc_guess.as_deref(), cfg);
        return InstalledSoftwareInfo {
            engine: Some(EngineType::NeoForge),
            jar_name: None,
            launch_mode: LaunchMode::ArgsFile,
            args_file: Some(nf_args),
            mc_version: mc_guess,
            build: ver_dir,
            loader_version: None,
            launcher_version: None,
            selected_java_major: java_major,
            selected_java_bin: java_bin.display().to_string(),
            selected_java_label: java_label.to_string(),
        };
    }

    if let Some(fg_args) = find_unix_args_file(&cfg.data_dir, EngineType::Forge) {
        let ver_dir = fg_args.split('/').nth(4).map(String::from);
        let (mc_guess, build_guess) = match ver_dir.as_deref() {
            Some(v) => match v.split_once('-') {
                Some((mc, b)) => (Some(mc.to_string()), Some(b.to_string())),
                None => (None, Some(v.to_string())),
            },
            None => (None, None),
        };
        let java_major = required_java_major_for_mc(mc_guess.as_deref());
        let (java_bin, java_label) = select_java_for_mc(mc_guess.as_deref(), cfg);
        return InstalledSoftwareInfo {
            engine: Some(EngineType::Forge),
            jar_name: None,
            launch_mode: LaunchMode::ArgsFile,
            args_file: Some(fg_args),
            mc_version: mc_guess,
            build: build_guess,
            loader_version: None,
            launcher_version: None,
            selected_java_major: java_major,
            selected_java_bin: java_bin.display().to_string(),
            selected_java_label: java_label.to_string(),
        };
    }

    let mut fabric_candidates: Vec<(String, std::time::SystemTime)> = Vec::new();
    let mut paper_candidates: Vec<(String, std::time::SystemTime)> = Vec::new();
    let mut forge_candidates: Vec<(String, std::time::SystemTime)> = Vec::new();
    let mut vanilla_candidates: Vec<(String, std::time::SystemTime)> = Vec::new();
    let mut has_launch_jar = false;
    let mut has_server_jar = false;

    if let Ok(entries) = fs::read_dir(&cfg.data_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let meta = match entry.metadata() {
                Ok(m) if m.is_file() => m,
                _ => continue,
            };
            let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);

            if name.starts_with("fabric-server-mc.") && name.ends_with(".jar") {
                fabric_candidates.push((name, mtime));
            } else if name == "fabric-server-launch.jar" {
                has_launch_jar = true;
            } else if name.starts_with("paper-") && name.ends_with(".jar") {
                paper_candidates.push((name, mtime));
            } else if name.starts_with("forge-")
                && name.ends_with(".jar")
                && !name.ends_with("-installer.jar")
            {
                forge_candidates.push((name, mtime));
            } else if (name.starts_with("vanilla-server-") || name.starts_with("minecraft_server."))
                && name.ends_with(".jar")
            {
                vanilla_candidates.push((name, mtime));
            } else if name == "server.jar" {
                has_server_jar = true;
            }
        }
    }

    let sort_newest = |v: &mut Vec<(String, std::time::SystemTime)>| {
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    };
    sort_newest(&mut fabric_candidates);
    sort_newest(&mut paper_candidates);
    sort_newest(&mut forge_candidates);
    sort_newest(&mut vanilla_candidates);

    let (engine, jar_name, mc_version, build, loader_version, launcher_version) =
        if let Some((best, _)) = fabric_candidates.into_iter().next() {
            let (mc, loader, launcher) = parse_fabric_jar_metadata(&best);
            let build = loader.clone();
            (Some(EngineType::Fabric), Some(best), mc, build, loader, launcher)
        } else if has_launch_jar {
            (
                Some(EngineType::Fabric),
                Some("fabric-server-launch.jar".to_string()),
                None,
                None,
                None,
                None,
            )
        } else if let Some((best, _)) = paper_candidates.into_iter().next() {
            let (mc, b) = parse_paper_jar_metadata(&best);
            (Some(EngineType::Paper), Some(best), mc, b, None, None)
        } else if let Some((best, _)) = forge_candidates.into_iter().next() {
            let (mc, b) = parse_forge_jar_metadata(&best);
            (Some(EngineType::Forge), Some(best), mc, b, None, None)
        } else if let Some((best, _)) = vanilla_candidates.into_iter().next() {
            let mc = parse_vanilla_jar_metadata(&best);
            (Some(EngineType::Vanilla), Some(best), mc, None, None, None)
        } else if has_server_jar {
            (
                Some(EngineType::Vanilla),
                Some("server.jar".to_string()),
                None,
                None,
                None,
                None,
            )
        } else {
            (None, None, None, None, None, None)
        };

    let java_major = required_java_major_for_mc(mc_version.as_deref());
    let (java_bin, java_label) = select_java_for_mc(mc_version.as_deref(), cfg);

    InstalledSoftwareInfo {
        engine,
        jar_name,
        launch_mode: LaunchMode::Jar,
        args_file: None,
        mc_version,
        build,
        loader_version,
        launcher_version,
        selected_java_major: java_major,
        selected_java_bin: java_bin.display().to_string(),
        selected_java_label: java_label.to_string(),
    }
}

pub fn detect_fabric_jar(cfg: &MinecraftConfig) -> InstalledFabricInfo {
    detect_server_software(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_jvm_args;

    fn test_mc_cfg() -> MinecraftConfig {
        MinecraftConfig {
            data_dir: PathBuf::from("/tmp/deneb-test/server"),
            backups_dir: PathBuf::from("/tmp/deneb-test/backups"),
            java_8_bin: PathBuf::from("/opt/temurin-8-jre/bin/java"),
            java_16_bin: PathBuf::from("/opt/temurin-16-jre/bin/java"),
            java_17_bin: PathBuf::from("/opt/temurin-17-jre/bin/java"),
            java_21_bin: PathBuf::from("/opt/temurin-21-jre/bin/java"),
            java_25_bin: PathBuf::from("/opt/temurin-25-jre/bin/java"),
            memory: "auto".to_string(),
            stop_timeout_secs: 45,
            auto_restart_enabled: false,
            auto_restart_interval_minutes: 360,
            auto_restart_backup: false,
            max_backups: 2,
            jvm_args: default_jvm_args(),
        }
    }

    #[test]
    fn test_jvm_flags_filtering_all_versions() {
        let mut args = default_jvm_args();
        args.push("-XX:+AlwaysPreTouch".to_string());
        args.push("--add-modules=jdk.incubator.vector".to_string());
        args.push("--enable-native-access=ALL-UNNAMED".to_string());
        args.push("-Xlog:gc*:file=gc.log".to_string());
        args.push("-XX:+UseZGC".to_string());
        args.push("-XX:+ZGenerational".to_string());
        args.push("-XX:+UseConcMarkSweepGC".to_string());
        args.push("-XX:+UseBiasedLocking".to_string());
        args.push("-XX:+UseCompactObjectHeaders".to_string());

        let j8_args = filter_jvm_args_for_java(&args, 8);
        assert!(!j8_args.iter().any(|a| a == "-XX:+AlwaysPreTouch"));
        assert!(!j8_args.iter().any(|a| a.starts_with("--add-modules")));
        assert!(!j8_args.iter().any(|a| a.starts_with("--enable-native-access")));
        assert!(!j8_args.iter().any(|a| a.starts_with("-Xlog:")));
        assert!(!j8_args.iter().any(|a| a == "-XX:+UseZGC"));
        assert!(!j8_args.iter().any(|a| a == "-XX:+ZGenerational"));
        assert!(!j8_args.iter().any(|a| a == "-XX:+UseCompactObjectHeaders"));
        let unlock_idx = j8_args
            .iter()
            .position(|a| a == "-XX:+UnlockExperimentalVMOptions")
            .expect("UnlockExperimentalVMOptions should be present");
        let new_size_idx = j8_args
            .iter()
            .position(|a| a.starts_with("-XX:G1NewSizePercent"))
            .expect("G1NewSizePercent should be present");
        assert!(unlock_idx < new_size_idx);

        let j16_args = filter_jvm_args_for_java(&args, 16);
        assert!(!j16_args.iter().any(|a| a == "-XX:+AlwaysPreTouch"));
        assert!(!j16_args.iter().any(|a| a.starts_with("--enable-native-access")));
        assert!(!j16_args.iter().any(|a| a == "-XX:+ZGenerational"));
        assert!(!j16_args.iter().any(|a| a == "-XX:+UseConcMarkSweepGC"));
        assert!(!j16_args.iter().any(|a| a == "-XX:+UseCompactObjectHeaders"));
        assert!(j16_args.iter().any(|a| a == "-XX:+UseG1GC"));

        let j17_args = filter_jvm_args_for_java(&args, 17);
        assert!(j17_args.iter().any(|a| a.starts_with("--enable-native-access")));
        assert!(!j17_args.iter().any(|a| a == "-XX:+ZGenerational"));
        assert!(!j17_args.iter().any(|a| a == "-XX:+UseConcMarkSweepGC"));
        assert!(!j17_args.iter().any(|a| a == "-XX:+UseCompactObjectHeaders"));

        let j21_args = filter_jvm_args_for_java(&args, 21);
        assert!(j21_args.iter().any(|a| a == "-XX:+ZGenerational"));
        assert!(!j21_args.iter().any(|a| a == "-XX:+UseBiasedLocking"));
        assert!(!j21_args.iter().any(|a| a == "-XX:+UseCompactObjectHeaders"));

        let j25_args = filter_jvm_args_for_java(&args, 25);
        assert!(!j25_args.iter().any(|a| a == "-XX:+ZGenerational"));
        assert!(!j25_args.iter().any(|a| a == "-XX:+UseBiasedLocking"));
        assert!(!j25_args.iter().any(|a| a == "-XX:+UseConcMarkSweepGC"));
        assert!(j25_args.iter().any(|a| a == "-XX:+UseCompactObjectHeaders"));
        let j25_unlock = j25_args
            .iter()
            .position(|a| a == "-XX:+UnlockExperimentalVMOptions")
            .unwrap();
        let j25_exp = j25_args
            .iter()
            .position(|a| a.starts_with("-XX:G1NewSizePercent"))
            .unwrap();
        assert!(j25_unlock < j25_exp);
    }

    #[test]
    fn test_required_java_version_matrix() {
        assert_eq!(required_java_major_for_mc(Some("1.0")), 8);
        assert_eq!(required_java_major_for_mc(Some("1.7.10")), 8);
        assert_eq!(required_java_major_for_mc(Some("1.14")), 8);
        assert_eq!(required_java_major_for_mc(Some("1.14.4")), 8);
        assert_eq!(required_java_major_for_mc(Some("1.15.2")), 8);
        assert_eq!(required_java_major_for_mc(Some("1.16.5")), 8);
        assert_eq!(required_java_major_for_mc(Some("1.17")), 16);
        assert_eq!(required_java_major_for_mc(Some("1.17.1")), 16);
        assert_eq!(required_java_major_for_mc(Some("1.18")), 17);
        assert_eq!(required_java_major_for_mc(Some("1.20.4")), 17);
        assert_eq!(required_java_major_for_mc(Some("1.20.5")), 21);
        assert_eq!(required_java_major_for_mc(Some("1.21")), 21);
        assert_eq!(required_java_major_for_mc(Some("1.21.4")), 21);
        assert_eq!(required_java_major_for_mc(Some("1.21.11")), 21);
        assert_eq!(required_java_major_for_mc(Some("26.1")), 25);
        assert_eq!(required_java_major_for_mc(Some("26.1.1")), 25);
        assert_eq!(required_java_major_for_mc(Some("26.1-snapshot-1")), 25);
        assert_eq!(required_java_major_for_mc(Some("27.0")), 25);
        assert_eq!(required_java_major_for_mc(None), 21);

        let cfg = test_mc_cfg();
        assert_eq!(select_java_for_mc(Some("1.17.1"), &cfg).1, "Temurin 16 JRE");
        assert_eq!(select_java_for_mc(Some("26.1"), &cfg).1, "Temurin 25 JRE");
        assert_eq!(java_major_from_label("Temurin 8 JRE"), 8);
        assert_eq!(java_major_from_label("Temurin 16 JRE"), 16);
        assert_eq!(java_major_from_label("Temurin 17 JRE"), 17);
        assert_eq!(java_major_from_label("Temurin 21 JRE"), 21);
        assert_eq!(java_major_from_label("Temurin 25 JRE"), 25);
    }

    #[test]
    fn test_parse_fabric_jar_name() {
        let (mc, loader, launcher) =
            parse_fabric_jar_metadata("fabric-server-mc.1.17.1-loader.0.19.3-launcher.1.1.1.jar");
        assert_eq!(mc.as_deref(), Some("1.17.1"));
        assert_eq!(loader.as_deref(), Some("0.19.3"));
        assert_eq!(launcher.as_deref(), Some("1.1.1"));

        let (mc26, loader26, launcher26) =
            parse_fabric_jar_metadata("fabric-server-mc.26.1-loader.0.19.3-launcher.1.1.1.jar");
        assert_eq!(mc26.as_deref(), Some("26.1"));
        assert_eq!(loader26.as_deref(), Some("0.19.3"));
        assert_eq!(launcher26.as_deref(), Some("1.1.1"));
    }

    #[test]
    fn test_detect_server_software_manifest_and_legacy_fallback() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("deneb_detect_test_{}", nanos));
        fs::create_dir_all(&dir).unwrap();

        let mut cfg = test_mc_cfg();
        cfg.data_dir = dir.clone();

        // Empty directory
        let empty = detect_server_software(&cfg);
        assert_eq!(empty.engine, None);
        assert_eq!(empty.jar_name, None);
        assert_eq!(empty.selected_java_major, 21);

        // Legacy Paper JAR without manifest
        fs::write(dir.join("paper-1.20.4-496.jar"), b"PKpaper").unwrap();
        let paper = detect_server_software(&cfg);
        assert_eq!(paper.engine, Some(EngineType::Paper));
        assert_eq!(paper.mc_version.as_deref(), Some("1.20.4"));
        assert_eq!(paper.build.as_deref(), Some("496"));
        assert_eq!(paper.selected_java_major, 17);

        // Explicit Vanilla manifest overrides scan
        fs::write(dir.join("vanilla-server-1.12.2.jar"), b"PKvanilla").unwrap();
        let manifest = EngineManifest {
            engine: EngineType::Vanilla,
            mc_version: "1.12.2".to_string(),
            build: None,
            jar_filename: "vanilla-server-1.12.2.jar".to_string(),
            launch_mode: LaunchMode::Jar,
            args_file: None,
            java_major: 8,
            loader_version: None,
            launcher_version: None,
        };
        fs::write(
            dir.join(ENGINE_MANIFEST_FILENAME),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let vanilla = detect_server_software(&cfg);
        assert_eq!(vanilla.engine, Some(EngineType::Vanilla));
        assert_eq!(vanilla.mc_version.as_deref(), Some("1.12.2"));
        assert_eq!(vanilla.jar_name.as_deref(), Some("vanilla-server-1.12.2.jar"));
        assert_eq!(vanilla.selected_java_major, 8);
        assert_eq!(vanilla.selected_java_label, "Temurin 8 JRE");

        // Manifest pointing to missing JAR falls back to scanning
        fs::remove_file(dir.join("vanilla-server-1.12.2.jar")).unwrap();
        let fallback = detect_server_software(&cfg);
        assert_eq!(fallback.engine, Some(EngineType::Paper));
        assert_eq!(fallback.mc_version.as_deref(), Some("1.20.4"));

        // Legacy Fabric JAR
        fs::remove_file(dir.join(ENGINE_MANIFEST_FILENAME)).unwrap();
        fs::write(
            dir.join("fabric-server-mc.26.1-loader.0.19.3-launcher.1.1.1.jar"),
            b"PKfabric",
        )
        .unwrap();
        let fab = detect_server_software(&cfg);
        assert_eq!(fab.engine, Some(EngineType::Fabric));
        assert_eq!(fab.mc_version.as_deref(), Some("26.1"));
        assert_eq!(fab.loader_version.as_deref(), Some("0.19.3"));
        assert_eq!(fab.selected_java_major, 25);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_detect_forge_and_neoforge_args_file_and_classic_jar() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("deneb_detect_forge_test_{}", nanos));
        fs::create_dir_all(&dir).unwrap();

        let mut cfg = test_mc_cfg();
        cfg.data_dir = dir.clone();

        // NeoForge args_file manifest
        let nf_rel = "libraries/net/neoforged/neoforge/21.4.120/unix_args.txt";
        fs::create_dir_all(dir.join("libraries/net/neoforged/neoforge/21.4.120")).unwrap();
        fs::write(dir.join(nf_rel), b"-p libraries\n").unwrap();
        let nf_manifest = EngineManifest {
            engine: EngineType::NeoForge,
            mc_version: "1.21.4".to_string(),
            build: Some("21.4.120".to_string()),
            jar_filename: String::new(),
            launch_mode: LaunchMode::ArgsFile,
            args_file: Some(nf_rel.to_string()),
            java_major: 21,
            loader_version: None,
            launcher_version: None,
        };
        fs::write(
            dir.join(ENGINE_MANIFEST_FILENAME),
            serde_json::to_string_pretty(&nf_manifest).unwrap(),
        )
        .unwrap();

        let nf = detect_server_software(&cfg);
        assert!(nf.is_installed());
        assert_eq!(nf.engine, Some(EngineType::NeoForge));
        assert_eq!(nf.launch_mode, LaunchMode::ArgsFile);
        assert_eq!(nf.args_file.as_deref(), Some(nf_rel));
        assert_eq!(nf.jar_name, None);
        assert_eq!(nf.selected_java_major, 21);

        // Classic Forge JAR manifest (< 1.17)
        fs::write(dir.join("forge-1.12.2-14.23.5.2860.jar"), b"PKforge").unwrap();
        let fg_manifest = EngineManifest {
            engine: EngineType::Forge,
            mc_version: "1.12.2".to_string(),
            build: Some("14.23.5.2860".to_string()),
            jar_filename: "forge-1.12.2-14.23.5.2860.jar".to_string(),
            launch_mode: LaunchMode::Jar,
            args_file: None,
            java_major: 8,
            loader_version: None,
            launcher_version: None,
        };
        fs::write(
            dir.join(ENGINE_MANIFEST_FILENAME),
            serde_json::to_string_pretty(&fg_manifest).unwrap(),
        )
        .unwrap();

        let fg = detect_server_software(&cfg);
        assert!(fg.is_installed());
        assert_eq!(fg.engine, Some(EngineType::Forge));
        assert_eq!(fg.launch_mode, LaunchMode::Jar);
        assert_eq!(fg.selected_java_major, 8);
        assert_eq!(fg.build.as_deref(), Some("14.23.5.2860"));

        assert!(!is_safe_relative_args_file("../unix_args.txt"));
        assert!(!is_safe_relative_args_file("/etc/unix_args.txt"));
        assert!(!is_safe_relative_args_file("libraries/foo/bar.txt"));
        assert!(is_safe_relative_args_file(nf_rel));

        let _ = fs::remove_dir_all(&dir);
    }
}
