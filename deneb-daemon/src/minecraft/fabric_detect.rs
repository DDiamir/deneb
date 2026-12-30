use crate::config::MinecraftConfig;
use crate::models::InstalledFabricInfo;
use anyhow::{Context, Result};
use chrono::Utc;
use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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

pub fn detect_fabric_jar(cfg: &MinecraftConfig) -> InstalledFabricInfo {
    let mut candidates: Vec<(String, std::time::SystemTime)> = Vec::new();
    let mut has_launch_jar = false;

    if let Ok(entries) = fs::read_dir(&cfg.data_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("fabric-server-mc.") && name.ends_with(".jar") {
                let mtime = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                candidates.push((name, mtime));
            } else if name == "fabric-server-launch.jar" {
                has_launch_jar = true;
            }
        }
    }

    candidates.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));

    let jar_name = if let Some((best, _)) = candidates.into_iter().next() {
        Some(best)
    } else if has_launch_jar {
        Some("fabric-server-launch.jar".to_string())
    } else {
        None
    };

    let (mc_version, loader_version, launcher_version) = match &jar_name {
        Some(name) => parse_fabric_jar_metadata(name),
        None => (None, None, None),
    };

    let (java_bin, java_label) = select_java_for_mc(mc_version.as_deref(), cfg);

    InstalledFabricInfo {
        jar_name,
        mc_version,
        loader_version,
        launcher_version,
        selected_java_bin: java_bin.display().to_string(),
        selected_java_label: java_label.to_string(),
    }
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
}
