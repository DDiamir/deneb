use crate::minecraft::ServerManager;
use crate::models::ServerStatus;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhitelistEntry {
    pub uuid: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpEntry {
    pub uuid: String,
    pub name: String,
    #[serde(default = "default_op_level")]
    pub level: u32,
    #[serde(rename = "bypassesPlayerLimit", default)]
    pub bypasses_player_limit: bool,
}

fn default_op_level() -> u32 {
    4
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayersOverview {
    pub online: Vec<String>,
    pub whitelist: Vec<WhitelistEntry>,
    pub ops: Vec<OpEntry>,
}

pub fn validate_player_name(name: &str) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 16 {
        bail!("Invalid player name (must be between 1 and 16 characters)");
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        bail!("Invalid player name (letters, numbers, and underscores only)");
    }
    Ok(trimmed.to_string())
}

pub fn read_whitelist(data_dir: &Path) -> Vec<WhitelistEntry> {
    let path = data_dir.join("whitelist.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn read_ops(data_dir: &Path) -> Vec<OpEntry> {
    let path = data_dir.join("ops.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub async fn get_players_overview(manager: &ServerManager) -> PlayersOverview {
    let online = manager
        .runtime
        .read()
        .await
        .online_players
        .iter()
        .cloned()
        .collect();
    let data_dir = manager.data_dir().await;
    let whitelist = read_whitelist(&data_dir);
    let ops = read_ops(&data_dir);
    PlayersOverview {
        online,
        whitelist,
        ops,
    }
}

pub async fn kick_player(
    manager: &ServerManager,
    player: &str,
    reason: Option<&str>,
) -> Result<()> {
    let player = validate_player_name(player)?;
    let cmd = match reason.map(|r| r.replace(['\r', '\n'], " ").trim().to_string()) {
        Some(r) if !r.is_empty() => format!("kick {} {}", player, r),
        _ => format!("kick {}", player),
    };
    manager.send_command(&cmd).await
}

pub async fn manage_whitelist(
    manager: &ServerManager,
    action: &str,
    player: &str,
) -> Result<PlayersOverview> {
    let player = validate_player_name(player)?;
    let status = manager.runtime.read().await.status;

    match action {
        "add" => {
            if status == ServerStatus::Online || status == ServerStatus::Starting {
                manager
                    .send_command(&format!("whitelist add {}", player))
                    .await?;
                tokio::time::sleep(Duration::from_millis(500)).await;
            } else {
                bail!("The server must be online to add players to the whitelist (Minecraft resolves their UUID automatically).");
            }
        }
        "remove" => {
            if status == ServerStatus::Online || status == ServerStatus::Starting {
                manager
                    .send_command(&format!("whitelist remove {}", player))
                    .await?;
                tokio::time::sleep(Duration::from_millis(400)).await;
            } else {
                let data_dir = manager.data_dir().await;
                let path = data_dir.join("whitelist.json");
                let mut entries = read_whitelist(&data_dir);
                entries.retain(|e| !e.name.eq_ignore_ascii_case(&player));
                let json = serde_json::to_string_pretty(&entries)?;
                fs::write(&path, json).context("Failed to update whitelist.json")?;
            }
        }
        _ => bail!("Invalid whitelist action: use 'add' or 'remove'"),
    }

    Ok(get_players_overview(manager).await)
}

pub async fn manage_op(
    manager: &ServerManager,
    action: &str,
    player: &str,
) -> Result<PlayersOverview> {
    let player = validate_player_name(player)?;
    let status = manager.runtime.read().await.status;

    match action {
        "op" => {
            if status == ServerStatus::Online || status == ServerStatus::Starting {
                manager.send_command(&format!("op {}", player)).await?;
                tokio::time::sleep(Duration::from_millis(400)).await;
            } else {
                bail!("The server must be online to grant OP to a player.");
            }
        }
        "deop" => {
            if status == ServerStatus::Online || status == ServerStatus::Starting {
                manager.send_command(&format!("deop {}", player)).await?;
                tokio::time::sleep(Duration::from_millis(400)).await;
            } else {
                let data_dir = manager.data_dir().await;
                let path = data_dir.join("ops.json");
                let mut entries = read_ops(&data_dir);
                entries.retain(|e| !e.name.eq_ignore_ascii_case(&player));
                let json = serde_json::to_string_pretty(&entries)?;
                fs::write(&path, json).context("Failed to update ops.json")?;
            }
        }
        _ => bail!("Invalid OP action: use 'op' or 'deop'"),
    }

    Ok(get_players_overview(manager).await)
}
