use crate::config::MinecraftConfig;
use crate::models::InstalledFabricInfo;
use anyhow::{Context, Result};
use chrono::Utc;
use regex::Regex;
use std::fs;
use std::path::Path;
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
        .with_context(|| format!("No se pudo crear {}", data_dir.display()))?;
    let eula_path = data_dir.join("eula.txt");
    let content = format!(
        "#By changing the setting below to TRUE you are indicating your agreement to our EULA (https://aka.ms/MinecraftEULA).\n#Accepted via Deneb on {}\neula=true\n",
        Utc::now().to_rfc3339()
    );
    fs::write(&eula_path, content)
        .with_context(|| format!("No se pudo escribir {}", eula_path.display()))?;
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
    if label.contains("8") {
        8
    } else if label.contains("17") {
        17
    } else {
        21
    }
}

/// Filters JVM arguments for the selected Java major version.
/// - Always removes `-XX:+AlwaysPreTouch` (Deneb dynamic heap policy).
/// - For Java 8, removes Java 9+ options that would abort HotSpot 8 with `Unrecognized VM option`
///   and ensures `-XX:+UnlockExperimentalVMOptions` precedes experimental G1GC options.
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
                    || s == "-XX:+UseShenandoahGC"
                    || s.starts_with("-XX:SoftMaxHeapSize")
                    || s.starts_with("-XX:G1PeriodicGCInterval");
                if incompatible_java8 {
                    return false;
                }
            }
            true
        })
        .cloned()
        .collect();

    if java_major == 8 {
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
    }

    filtered
}

/// Selects Temurin 8 for MC 1.14–1.16.x, Temurin 17 for MC 1.17–1.20.4,
/// and Temurin 21 for MC >= 1.20.5.
pub fn select_java_for_mc<'a>(
    mc_version: Option<&str>,
    cfg: &'a MinecraftConfig,
) -> (&'a Path, &'static str) {
    if let Some(ver_str) = mc_version {
        if let Some(tuple) = parse_mc_version_tuple(ver_str) {
            if tuple < (1, 17, 0) {
                return (cfg.java_8_bin.as_path(), "Temurin 8 JRE");
            } else if tuple < (1, 20, 5) {
                return (cfg.java_17_bin.as_path(), "Temurin 17 JRE");
            } else {
                return (cfg.java_21_bin.as_path(), "Temurin 21 JRE");
            }
        }
    }
    // Default to Java 21 when unknown (modern Fabric)
    (cfg.java_21_bin.as_path(), "Temurin 21 JRE")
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
    use std::path::PathBuf;

    fn test_mc_cfg() -> MinecraftConfig {
        MinecraftConfig {
            data_dir: PathBuf::from("/tmp/deneb-test/server"),
            backups_dir: PathBuf::from("/tmp/deneb-test/backups"),
            java_8_bin: PathBuf::from("/opt/temurin-8-jre/bin/java"),
            java_17_bin: PathBuf::from("/opt/temurin-17-jre/bin/java"),
            java_21_bin: PathBuf::from("/opt/temurin-21-jre/bin/java"),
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
    fn test_java_8_jvm_flags_filtering() {
        let mut args = default_jvm_args();
        args.push("-XX:+AlwaysPreTouch".to_string());
        args.push("--add-modules=jdk.incubator.vector".to_string());
        args.push("-Xlog:gc*:file=gc.log".to_string());
        args.push("-XX:+UseZGC".to_string());

        let j8_args = filter_jvm_args_for_java(&args, 8);
        assert!(!j8_args.iter().any(|a| a == "-XX:+AlwaysPreTouch"));
        assert!(!j8_args.iter().any(|a| a.starts_with("--add-modules")));
        assert!(!j8_args.iter().any(|a| a.starts_with("-Xlog:")));
        assert!(!j8_args.iter().any(|a| a == "-XX:+UseZGC"));

        let unlock_idx = j8_args
            .iter()
            .position(|a| a == "-XX:+UnlockExperimentalVMOptions")
            .expect("UnlockExperimentalVMOptions should be present");
        let new_size_idx = j8_args
            .iter()
            .position(|a| a.starts_with("-XX:G1NewSizePercent"))
            .expect("G1NewSizePercent should be present");
        assert!(unlock_idx < new_size_idx);
    }

    #[test]
    fn test_java_version_selection() {
        let cfg = test_mc_cfg();

        assert_eq!(
            select_java_for_mc(Some("1.14"), &cfg).0,
            Path::new("/opt/temurin-8-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.14.4"), &cfg).0,
            Path::new("/opt/temurin-8-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.15.2"), &cfg).0,
            Path::new("/opt/temurin-8-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.16.5"), &cfg).0,
            Path::new("/opt/temurin-8-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.17"), &cfg).0,
            Path::new("/opt/temurin-17-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.17.1"), &cfg).0,
            Path::new("/opt/temurin-17-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.20.4"), &cfg).0,
            Path::new("/opt/temurin-17-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.20.5"), &cfg).0,
            Path::new("/opt/temurin-21-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.21"), &cfg).0,
            Path::new("/opt/temurin-21-jre/bin/java")
        );
        assert_eq!(
            select_java_for_mc(Some("1.21.4"), &cfg).0,
            Path::new("/opt/temurin-21-jre/bin/java")
        );
    }

    #[test]
    fn test_parse_fabric_jar_name() {
        let (mc, loader, launcher) =
            parse_fabric_jar_metadata("fabric-server-mc.1.17.1-loader.0.19.3-launcher.1.1.1.jar");
        assert_eq!(mc.as_deref(), Some("1.17.1"));
        assert_eq!(loader.as_deref(), Some("0.19.3"));
        assert_eq!(launcher.as_deref(), Some("1.1.1"));
    }
}
