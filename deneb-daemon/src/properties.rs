use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PropertyEntry {
    pub key: String,
    pub value: String,
}

pub fn read_properties(data_dir: &Path) -> Result<Vec<PropertyEntry>> {
    let path = data_dir.join("server.properties");
    if !path.exists() {
        return Ok(vec![]);
    }
    let content = fs::read_to_string(&path)
        .with_context(|| format!("Failed to read {}", path.display()))?;

    let mut entries = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            entries.push(PropertyEntry {
                key: key.trim().to_string(),
                value: value.to_string(),
            });
        }
    }
    Ok(entries)
}

fn validate_property_key(raw_key: &str) -> Result<&str> {
    let key = raw_key.trim();
    if key.is_empty() || key.contains(['\r', '\n', '=']) {
        bail!("Invalid property key: '{}'", raw_key.replace(['\r', '\n'], " "));
    }
    Ok(key)
}

/// Updates `server.properties` while preserving all comments, blank lines, and ordering.
pub fn write_properties(data_dir: &Path, entries: &[PropertyEntry]) -> Result<()> {
    for entry in entries {
        validate_property_key(&entry.key)?;
    }

    fs::create_dir_all(data_dir)
        .with_context(|| format!("Failed to create {}", data_dir.display()))?;
    let path = data_dir.join("server.properties");
    let existing = if path.exists() {
        fs::read_to_string(&path)
            .with_context(|| format!("Failed to read {}", path.display()))?
    } else {
        "#Minecraft server properties\n".to_string()
    };

    let updated = apply_properties_preserving_comments(&existing, entries);
    let tmp_path = data_dir.join("server.properties.tmp");
    fs::write(&tmp_path, updated)
        .with_context(|| format!("Failed to write {}", tmp_path.display()))?;
    fs::rename(&tmp_path, &path)
        .with_context(|| format!("Failed to replace {}", path.display()))?;
    Ok(())
}

pub fn apply_properties_preserving_comments(existing: &str, entries: &[PropertyEntry]) -> String {
    let updates: HashMap<&str, String> = entries
        .iter()
        .filter_map(|e| {
            validate_property_key(&e.key)
                .ok()
                .map(|k| (k, e.value.replace(['\r', '\n'], "")))
        })
        .collect();

    let mut written_keys: HashSet<String> = HashSet::new();
    let mut output_lines: Vec<String> = Vec::new();

    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
            output_lines.push(line.to_string());
            continue;
        }

        if let Some((raw_key, _)) = line.split_once('=') {
            let key = raw_key.trim();
            if let Some(new_val) = updates.get(key) {
                output_lines.push(format!("{}={}", key, new_val));
                written_keys.insert(key.to_string());
            } else {
                // Keep existing line untouched if not explicitly in updates
                output_lines.push(line.to_string());
            }
        } else {
            output_lines.push(line.to_string());
        }
    }

    // Append any new keys that were not present in the original file
    for entry in entries {
        let Ok(key) = validate_property_key(&entry.key) else {
            continue;
        };
        if !written_keys.contains(key) {
            let clean_val = entry.value.replace(['\r', '\n'], "");
            output_lines.push(format!("{}={}", key, clean_val));
            written_keys.insert(key.to_string());
        }
    }

    let mut result = output_lines.join("\n");
    if !result.ends_with('\n') {
        result.push('\n');
    }
    result
}

pub fn default_minecraft_properties() -> Vec<PropertyEntry> {
    const DEFAULTS: &[(&str, &str)] = &[
        ("accepts-transfers", "false"),
        ("allow-flight", "false"),
        ("allow-nether", "true"),
        ("broadcast-console-to-ops", "true"),
        ("broadcast-rcon-to-ops", "true"),
        ("bug-report-link", ""),
        ("difficulty", "easy"),
        ("enable-command-block", "false"),
        ("enable-jmx-monitoring", "false"),
        ("enable-query", "false"),
        ("enable-rcon", "false"),
        ("enable-status", "true"),
        ("enforce-secure-profile", "true"),
        ("enforce-whitelist", "false"),
        ("entity-broadcast-range-percentage", "100"),
        ("force-gamemode", "false"),
        ("function-permission-level", "2"),
        ("gamemode", "survival"),
        ("generate-structures", "true"),
        ("generator-settings", "{}"),
        ("hardcore", "false"),
        ("hide-online-players", "false"),
        ("initial-disabled-packs", ""),
        ("initial-enabled-packs", "vanilla"),
        ("level-name", "world"),
        ("level-seed", ""),
        ("level-type", r"minecraft\:normal"),
        ("log-ips", "true"),
        ("max-chained-neighbor-updates", "1000000"),
        ("max-players", "20"),
        ("max-tick-time", "60000"),
        ("max-world-size", "29999984"),
        ("motd", "A Minecraft Server"),
        ("network-compression-threshold", "256"),
        ("online-mode", "true"),
        ("op-permission-level", "4"),
        ("pause-when-empty-seconds", "60"),
        ("player-idle-timeout", "0"),
        ("prevent-proxy-connections", "false"),
        ("pvp", "true"),
        ("query.port", "25565"),
        ("rate-limit", "0"),
        ("rcon.password", ""),
        ("rcon.port", "25575"),
        ("region-file-compression", "deflate"),
        ("require-resource-pack", "false"),
        ("resource-pack", ""),
        ("resource-pack-id", ""),
        ("resource-pack-prompt", ""),
        ("resource-pack-sha1", ""),
        ("server-ip", ""),
        ("server-port", "25565"),
        ("simulation-distance", "10"),
        ("spawn-monsters", "true"),
        ("spawn-protection", "16"),
        ("sync-chunk-writes", "true"),
        ("text-filtering-config", ""),
        ("text-filtering-version", "0"),
        ("use-native-transport", "true"),
        ("view-distance", "10"),
        ("white-list", "false"),
    ];

    DEFAULTS
        .iter()
        .map(|(k, v)| PropertyEntry {
            key: (*k).to_string(),
            value: (*v).to_string(),
        })
        .collect()
}

/// Backs up the existing `server.properties` to `server.properties.bak` (if present)
/// and atomically replaces `server.properties` with standard Minecraft defaults.
pub fn reset_properties_to_defaults(data_dir: &Path) -> Result<Vec<PropertyEntry>> {
    let defaults = default_minecraft_properties();
    for entry in &defaults {
        validate_property_key(&entry.key)?;
    }

    fs::create_dir_all(data_dir)
        .with_context(|| format!("Failed to create {}", data_dir.display()))?;

    let path = data_dir.join("server.properties");
    if path.exists() {
        let backup_path = data_dir.join("server.properties.bak");
        fs::copy(&path, &backup_path)
            .with_context(|| format!("Failed to back up {}", path.display()))?;
    }

    let mut content = String::from("#Minecraft server properties\n");
    for entry in &defaults {
        content.push_str(&entry.key);
        content.push('=');
        content.push_str(&entry.value);
        content.push('\n');
    }

    let tmp_path = data_dir.join("server.properties.tmp");
    fs::write(&tmp_path, content)
        .with_context(|| format!("Failed to write {}", tmp_path.display()))?;
    fs::rename(&tmp_path, &path)
        .with_context(|| format!("Failed to replace {}", path.display()))?;

    Ok(defaults)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_preserves_comments_and_order() {
        let original = "#Minecraft server properties\n#Sat Nov 28 02:00:00 ART 2026\nmotd=Old MOTD\n\n# Gameplay\ndifficulty=normal\nmax-players=20\n";
        let updates = vec![
            PropertyEntry {
                key: "motd".into(),
                value: "Deneb Fabric".into(),
            },
            PropertyEntry {
                key: "difficulty".into(),
                value: "hard".into(),
            },
            PropertyEntry {
                key: "new-key".into(),
                value: "true".into(),
            },
        ];

        let out = apply_properties_preserving_comments(original, &updates);
        assert!(out.contains("#Minecraft server properties\n#Sat Nov 28 02:00:00 ART 2026\n"));
        assert!(out.contains("motd=Deneb Fabric\n"));
        assert!(out.contains("\n# Gameplay\ndifficulty=hard\nmax-players=20\nnew-key=true\n"));
    }

    #[test]
    fn test_rejects_invalid_property_keys() {
        assert!(validate_property_key("motd").is_ok());
        assert!(validate_property_key("").is_err());
        assert!(validate_property_key("bad\nkey").is_err());
        assert!(validate_property_key("bad\rkey").is_err());
        assert!(validate_property_key("bad=key").is_err());

        let out = apply_properties_preserving_comments(
            "motd=Hello\n",
            &[
                PropertyEntry {
                    key: "evil\nkey".into(),
                    value: "x".into(),
                },
                PropertyEntry {
                    key: "a=b".into(),
                    value: "y".into(),
                },
            ],
        );
        assert_eq!(out, "motd=Hello\n");
    }

    #[test]
    fn test_reset_properties_creates_backup_and_writes_defaults() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let data_dir = std::env::temp_dir().join(format!("deneb_props_reset_{}", nanos));
        fs::create_dir_all(&data_dir).unwrap();

        let original = "#Custom\nmotd=Custom MOTD\ndifficulty=hard\nserver-port=25599\n";
        fs::write(data_dir.join("server.properties"), original).unwrap();

        let defaults = reset_properties_to_defaults(&data_dir).unwrap();
        assert!(!defaults.is_empty());

        let backup = fs::read_to_string(data_dir.join("server.properties.bak")).unwrap();
        assert_eq!(backup, original);

        let read_back = read_properties(&data_dir).unwrap();
        assert_eq!(read_back, defaults);
        assert!(read_back
            .iter()
            .any(|e| e.key == "motd" && e.value == "A Minecraft Server"));
        assert!(read_back
            .iter()
            .any(|e| e.key == "server-port" && e.value == "25565"));
        assert!(read_back
            .iter()
            .any(|e| e.key == "difficulty" && e.value == "easy"));

        let _ = fs::remove_dir_all(&data_dir);
    }
}
