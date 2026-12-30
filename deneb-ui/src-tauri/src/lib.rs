use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
use tauri::Manager;
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerProfile {
    pub id: String,
    #[serde(default = "default_server_name")]
    pub server_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_name: Option<String>,
    #[serde(default)]
    pub primary_url: String,
    #[serde(default)]
    pub secondary_url: String,
    #[serde(default)]
    pub auth_token: String,
    #[serde(default)]
    pub ftp_user: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppSettings {
    #[serde(default)]
    pub active_server_id: String,
    #[serde(default)]
    pub servers: Vec<ServerProfile>,
}

#[derive(Debug, Clone, Deserialize)]
struct LegacyConnectionSettings {
    #[serde(default = "default_server_name")]
    server_name: String,
    #[serde(default, alias = "lan_url")]
    primary_url: String,
    #[serde(default, alias = "tailscale_url")]
    secondary_url: String,
    #[serde(default)]
    auth_token: String,
    #[serde(default)]
    ftp_user: String,
}

fn default_server_name() -> String {
    "Minecraft Server".to_string()
}

/// Normalizes an endpoint URL: prepends `http://` if missing scheme, appends `:8765`
/// if scheme is `http` and port is missing, and removes trailing slashes.
pub fn normalize_endpoint_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }

    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{}", trimmed)
    };

    if let Ok(mut parsed) = Url::parse(&with_scheme) {
        if parsed.scheme() == "http" && parsed.port().is_none() {
            let _ = parsed.set_port(Some(8765));
        }
        return parsed.to_string().trim_end_matches('/').to_string();
    }

    with_scheme.trim_end_matches('/').to_string()
}

fn normalize_profile(p: ServerProfile) -> ServerProfile {
    let name = p.server_name.trim();
    let id = p.id.trim();
    let host_name = p
        .host_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    ServerProfile {
        id: if id.is_empty() {
            "default".to_string()
        } else {
            id.to_string()
        },
        server_name: if name.is_empty() {
            default_server_name()
        } else {
            name.to_string()
        },
        host_name,
        primary_url: normalize_endpoint_url(&p.primary_url),
        secondary_url: normalize_endpoint_url(&p.secondary_url),
        auth_token: p.auth_token.trim().to_string(),
        ftp_user: p.ftp_user.trim().to_string(),
    }
}

fn normalize_app_settings(mut settings: AppSettings) -> AppSettings {
    settings.servers = settings
        .servers
        .into_iter()
        .map(normalize_profile)
        .collect();

    if settings.servers.is_empty() {
        settings.active_server_id.clear();
    } else if !settings
        .servers
        .iter()
        .any(|s| s.id == settings.active_server_id)
    {
        settings.active_server_id = settings.servers[0].id.clone();
    }
    settings
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EndpointProbeResult {
    pub connected: bool,
    pub mode: String, // "PRIMARY" | "SECONDARY" | "NONE"
    pub base_url: String,
    pub host: String,
    pub auth_ok: bool,
    pub latency_ms: Option<u64>,
    pub total_ram_mb: Option<u64>,
    pub server_jar_present: Option<bool>,
    pub eula_accepted: Option<bool>,
    pub ftp_available: Option<bool>,
    #[serde(default)]
    pub host_name: Option<String>,
    #[serde(default)]
    pub daemon_port: Option<u16>,
    #[serde(default)]
    pub instance_id: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HealthResponse {
    ok: bool,
    #[serde(default)]
    auth_ok: bool,
    #[serde(default)]
    total_ram_mb: Option<u64>,
    #[serde(default)]
    server_jar_present: Option<bool>,
    #[serde(default)]
    eula_accepted: Option<bool>,
    #[serde(default)]
    ftp_available: Option<bool>,
    #[serde(default)]
    host_name: Option<String>,
    #[serde(default)]
    daemon_port: Option<u16>,
    #[serde(default)]
    instance_id: Option<String>,
}

fn settings_file_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("Failed to resolve configuration directory: {}", e))?;
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create config directory: {}", e))?;
    Ok(dir.join("settings.json"))
}

fn write_settings_file(path: &PathBuf, settings: &AppSettings) -> Result<(), String> {
    use std::io::Write;

    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    let tmp_path = path.with_file_name(".settings.json.tmp");

    {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&tmp_path)
            .map_err(|e| format!("Failed to create temporary configuration: {}", e))?;
        file.write_all(json.as_bytes())
            .map_err(|e| format!("Failed to write temporary configuration: {}", e))?;
        file.sync_all()
            .map_err(|e| format!("Failed to sync temporary configuration: {}", e))?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Failed to set configuration permissions: {}", e))?;
    }

    fs::rename(&tmp_path, path)
        .map_err(|e| format!("Failed to save configuration: {}", e))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Failed to set configuration permissions: {}", e))?;
    }

    Ok(())
}

#[tauri::command]
fn get_settings(app: tauri::AppHandle) -> Result<AppSettings, String> {
    let path = settings_file_path(&app)?;
    if !path.exists() {
        let default_cfg = AppSettings::default();
        let _ = write_settings_file(&path, &default_cfg);
        return Ok(default_cfg);
    }

    let content = fs::read_to_string(&path).map_err(|e| e.to_string())?;

    // Check if already in multi-server AppSettings format
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) {
        if val.get("servers").and_then(|v| v.as_array()).is_some() {
            if let Ok(parsed) = serde_json::from_value::<AppSettings>(val) {
                return Ok(normalize_app_settings(parsed));
            }
        }
    }

    // Automatic migration from legacy single-server settings.json
    if let Ok(legacy) = serde_json::from_str::<LegacyConnectionSettings>(&content) {
        let primary = normalize_endpoint_url(&legacy.primary_url);
        let migrated = if !primary.is_empty() {
            let profile = normalize_profile(ServerProfile {
                id: "default".to_string(),
                server_name: legacy.server_name,
                host_name: None,
                primary_url: primary,
                secondary_url: legacy.secondary_url,
                auth_token: legacy.auth_token,
                ftp_user: legacy.ftp_user,
            });
            AppSettings {
                active_server_id: profile.id.clone(),
                servers: vec![profile],
            }
        } else {
            AppSettings::default()
        };
        let _ = write_settings_file(&path, &migrated);
        return Ok(migrated);
    }

    Ok(AppSettings::default())
}

#[tauri::command]
fn save_settings(app: tauri::AppHandle, settings: AppSettings) -> Result<AppSettings, String> {
    let path = settings_file_path(&app)?;
    let normalized = normalize_app_settings(settings);
    write_settings_file(&path, &normalized)?;
    Ok(normalized)
}

async fn probe_single(
    client: reqwest::Client,
    mode: &'static str,
    base_url: String,
    token: String,
) -> Result<EndpointProbeResult, String> {
    let trimmed = normalize_endpoint_url(&base_url);
    if trimmed.is_empty() {
        return Err(format!("Empty {} URL", mode));
    }

    let url = format!("{}/api/health", trimmed);
    let started = std::time::Instant::now();

    let mut req = client.get(&url);
    if !token.is_empty() {
        req = req.header("X-Auth-Token", &token);
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("{} unreachable: {}", mode, e))?;

    if !resp.status().is_success() {
        return Err(format!("{} returned HTTP {}", mode, resp.status()));
    }

    let health: HealthResponse = resp
        .json()
        .await
        .map_err(|e| format!("Invalid response from {}: {}", mode, e))?;

    if !health.ok {
        return Err(format!("{} reported ok=false", mode));
    }

    let host = Url::parse(&trimmed)
        .ok()
        .and_then(|u| u.host_str().map(String::from))
        .unwrap_or_else(|| trimmed.clone());

    Ok(EndpointProbeResult {
        connected: true,
        mode: mode.to_string(),
        base_url: trimmed,
        host,
        auth_ok: health.auth_ok,
        latency_ms: Some(started.elapsed().as_millis() as u64),
        total_ram_mb: health.total_ram_mb,
        server_jar_present: health.server_jar_present,
        eula_accepted: health.eula_accepted,
        ftp_available: health.ftp_available,
        host_name: health
            .host_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from),
        daemon_port: health.daemon_port,
        instance_id: health
            .instance_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from),
        error: None,
    })
}

fn failed_probe(error: String) -> EndpointProbeResult {
    EndpointProbeResult {
        connected: false,
        mode: "NONE".to_string(),
        base_url: String::new(),
        host: String::new(),
        auth_ok: false,
        latency_ms: None,
        total_ram_mb: None,
        server_jar_present: None,
        eula_accepted: None,
        ftp_available: None,
        host_name: None,
        daemon_port: None,
        instance_id: None,
        error: Some(error),
    }
}

/// Pings the primary endpoint (and optionally the secondary endpoint in parallel)
/// with an 800ms timeout and returns whichever responds successfully first.
#[tauri::command]
async fn detect_best_endpoint(
    primary_url: String,
    secondary_url: String,
    auth_token: String,
) -> EndpointProbeResult {
    let primary = normalize_endpoint_url(&primary_url);
    let secondary = normalize_endpoint_url(&secondary_url);

    if primary.is_empty() {
        return failed_probe(
            "Configure the primary endpoint to connect to deneb-daemon.".to_string(),
        );
    }

    let client = match reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .connect_timeout(Duration::from_millis(800))
        .build()
    {
        Ok(c) => c,
        Err(e) => return failed_probe(e.to_string()),
    };

    if secondary.is_empty() {
        return match probe_single(client, "PRIMARY", primary, auth_token).await {
            Ok(ok) => ok,
            Err(_) => failed_probe(
                "Could not connect to the primary endpoint within 800ms. Make sure deneb-daemon is running."
                    .to_string(),
            ),
        };
    }

    let mut primary_fut = tokio::spawn(probe_single(
        client.clone(),
        "PRIMARY",
        primary,
        auth_token.clone(),
    ));
    let mut secondary_fut = tokio::spawn(probe_single(client, "SECONDARY", secondary, auth_token));

    tokio::select! {
        res_primary = &mut primary_fut => {
            if let Ok(Ok(ok)) = res_primary {
                secondary_fut.abort();
                return ok;
            }
            if let Ok(Ok(ok)) = secondary_fut.await {
                return ok;
            }
        }
        res_secondary = &mut secondary_fut => {
            if let Ok(Ok(ok)) = res_secondary {
                primary_fut.abort();
                return ok;
            }
            if let Ok(Ok(ok)) = primary_fut.await {
                return ok;
            }
        }
    }

    failed_probe(
        "Could not connect to the primary or secondary endpoint within 800ms. Make sure deneb-daemon is running."
            .to_string(),
    )
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // Avoid WebKitGTK DMA-BUF rendering/repaint freezes under Wayland/KWin on Linux.
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            detect_best_endpoint
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
