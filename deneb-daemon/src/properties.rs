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
        .with_context(|| format!("No se pudo leer {}", path.display()))?;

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
        bail!("Clave de propiedad inválida: '{}'", raw_key.replace(['\r', '\n'], " "));
    }
    Ok(key)
}

/// Updates `server.properties` while preserving all comments, blank lines, and ordering.
pub fn write_properties(data_dir: &Path, entries: &[PropertyEntry]) -> Result<()> {
    for entry in entries {
        validate_property_key(&entry.key)?;
    }

    fs::create_dir_all(data_dir)
        .with_context(|| format!("No se pudo crear {}", data_dir.display()))?;
    let path = data_dir.join("server.properties");
    let existing = if path.exists() {
        fs::read_to_string(&path)
            .with_context(|| format!("No se pudo leer {}", path.display()))?
    } else {
        "#Minecraft server properties\n".to_string()
    };

    let updated = apply_properties_preserving_comments(&existing, entries);
    let tmp_path = data_dir.join("server.properties.tmp");
    fs::write(&tmp_path, updated)
        .with_context(|| format!("No se pudo escribir {}", tmp_path.display()))?;
    fs::rename(&tmp_path, &path)
        .with_context(|| format!("No se pudo reemplazar {}", path.display()))?;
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
}
