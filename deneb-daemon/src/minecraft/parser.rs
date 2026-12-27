use super::auto_restart::now_unix_secs;
use super::ServerManager;
use crate::backups;
use crate::config::compute_next_restart_timestamp;
use crate::models::{ConsoleLine, ServerStatus, WsEvent};
use chrono::Utc;
use regex::Regex;
use std::sync::OnceLock;

pub const CONSOLE_BUFFER_CAPACITY: usize = 500;

#[derive(Debug, PartialEq, Eq)]
pub enum PlayerLogEvent {
    Joined(String),
    Left(String),
    List(Vec<String>),
}

impl ServerManager {
    pub async fn push_console_line(&self, stream: &str, text: String) {
        let level = detect_log_level(stream, &text);
        let line = {
            let mut rt = self.runtime.write().await;
            let id = rt.next_line_id;
            rt.next_line_id += 1;
            let line = ConsoleLine {
                id,
                timestamp: Utc::now(),
                level,
                stream: stream.to_string(),
                text: text.clone(),
            };
            if rt.console_buffer.len() >= CONSOLE_BUFFER_CAPACITY {
                rt.console_buffer.pop_front();
            }
            rt.console_buffer.push_back(line.clone());
            line
        };

        let _ = self.ws_tx.send(WsEvent::ConsoleLine { line });
        self.inspect_minecraft_log_line(&text).await;
    }

    pub async fn push_system_message(&self, level: &str, message: impl Into<String>) {
        let text = format!("[deneb-daemon/{}] {}", level, message.into());
        let line = {
            let mut rt = self.runtime.write().await;
            let id = rt.next_line_id;
            rt.next_line_id += 1;
            let line = ConsoleLine {
                id,
                timestamp: Utc::now(),
                level: level.to_string(),
                stream: "system".to_string(),
                text,
            };
            if rt.console_buffer.len() >= CONSOLE_BUFFER_CAPACITY {
                rt.console_buffer.pop_front();
            }
            rt.console_buffer.push_back(line.clone());
            line
        };
        let _ = self.ws_tx.send(WsEvent::ConsoleLine { line });
    }

    async fn inspect_minecraft_log_line(&self, line: &str) {
        // Detect server finished booting
        if line.contains("Done (") && line.contains("For help, type \"help\"") {
            let cfg = self.get_config().await;
            let changed = {
                let mut rt = self.runtime.write().await;
                if rt.status == ServerStatus::Starting {
                    rt.status = ServerStatus::Online;
                    rt.restore_locked = false;
                    if cfg.minecraft.auto_restart_enabled {
                        rt.next_auto_restart_at = Some(compute_next_restart_timestamp(
                            now_unix_secs(),
                            cfg.minecraft.auto_restart_interval_minutes,
                        ));
                    } else {
                        rt.next_auto_restart_at = None;
                    }
                    true
                } else {
                    false
                }
            };
            if changed {
                backups::clear_restore_lock(&cfg.minecraft.backups_dir);
                self.auto_restart_notify.notify_one();
                self.broadcast_status().await;
            }
        }

        // Parse player join / leave / list
        if let Some(event) = parse_player_event(line) {
            let players = {
                let mut rt = self.runtime.write().await;
                match event {
                    PlayerLogEvent::Joined(name) => {
                        rt.online_players.insert(name);
                    }
                    PlayerLogEvent::Left(name) => {
                        rt.online_players.remove(&name);
                    }
                    PlayerLogEvent::List(names) => {
                        rt.online_players = names.into_iter().collect();
                    }
                }
                rt.online_players.iter().cloned().collect::<Vec<_>>()
            };
            let _ = self
                .ws_tx
                .send(WsEvent::PlayersUpdated { online_players: players });
        }
    }
}

pub fn parse_player_event(line: &str) -> Option<PlayerLogEvent> {
    static JOIN_RE: OnceLock<Regex> = OnceLock::new();
    static LEAVE_RE: OnceLock<Regex> = OnceLock::new();
    static LIST_RE: OnceLock<Regex> = OnceLock::new();

    let join_re = JOIN_RE
        .get_or_init(|| Regex::new(r"\]:\s+([A-Za-z0-9_]{1,16}) joined the game\s*$").unwrap());
    if let Some(caps) = join_re.captures(line) {
        return Some(PlayerLogEvent::Joined(caps[1].to_string()));
    }

    let leave_re = LEAVE_RE
        .get_or_init(|| Regex::new(r"\]:\s+([A-Za-z0-9_]{1,16}) left the game\s*$").unwrap());
    if let Some(caps) = leave_re.captures(line) {
        return Some(PlayerLogEvent::Left(caps[1].to_string()));
    }

    let list_re = LIST_RE.get_or_init(|| {
        Regex::new(r"\]:\s+There are \d+ of a max of \d+ players online:\s*(.*)$").unwrap()
    });
    if let Some(caps) = list_re.captures(line) {
        let raw = caps[1].trim();
        let names = if raw.is_empty() {
            vec![]
        } else {
            raw.split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        };
        return Some(PlayerLogEvent::List(names));
    }

    None
}

pub fn detect_log_level(stream: &str, line: &str) -> String {
    if line.contains("/ERROR]") || line.contains("/FATAL]") || line.contains("Exception") {
        "ERROR".to_string()
    } else if line.contains("/WARN]") {
        "WARN".to_string()
    } else if line.contains("/INFO]") {
        "INFO".to_string()
    } else if line.contains("/DEBUG]") {
        "DEBUG".to_string()
    } else if stream == "stderr" {
        "ERROR".to_string()
    } else {
        "INFO".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_player_events() {
        assert_eq!(
            parse_player_event("[12:34:56] [Server thread/INFO]: Steve joined the game"),
            Some(PlayerLogEvent::Joined("Steve".into()))
        );
        assert_eq!(
            parse_player_event("[12:35:00] [Server thread/INFO]: Steve left the game"),
            Some(PlayerLogEvent::Left("Steve".into()))
        );
        assert_eq!(
            parse_player_event(
                "[12:35:05] [Server thread/INFO]: There are 2 of a max of 20 players online: Steve, Alex"
            ),
            Some(PlayerLogEvent::List(vec!["Steve".into(), "Alex".into()]))
        );
    }
}
