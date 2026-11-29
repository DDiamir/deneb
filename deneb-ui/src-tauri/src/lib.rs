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
}

fn settings_file_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("No se pudo resolver directorio de configuración: {}", e))?;
    fs::create_dir_all(&dir).map_err(|e| format!("Error creando directorio config: {}", e))?;
    Ok(dir.join("settings.json"))
}

fn write_settings_file(path: &PathBuf, settings: &AppSettings) -> Result<(), String> {
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("Error guardando configuración: {}", e))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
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
        return Err(format!("URL {} vacía", mode));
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
        .map_err(|e| format!("{} no responde: {}", mode, e))?;

    if !resp.status().is_success() {
        return Err(format!("{} devolvió HTTP {}", mode, resp.status()));
    }

    let health: HealthResponse = resp
        .json()
        .await
        .map_err(|e| format!("Respuesta inválida en {}: {}", mode, e))?;

    if !health.ok {
        return Err(format!("{} reportó ok=false", mode));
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
            "Configura el endpoint principal para conectar con deneb-daemon.".to_string(),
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
                "No se pudo conectar al endpoint principal en 800ms. Verifica que deneb-daemon esté activo."
                    .to_string(),
            ),
        };
    }

    let primary_fut = tokio::spawn(probe_single(
        client.clone(),
        "PRIMARY",
        primary,
        auth_token.clone(),
    ));
    let secondary_fut = tokio::spawn(probe_single(client, "SECONDARY", secondary, auth_token));

    tokio::pin!(primary_fut);
    tokio::pin!(secondary_fut);

    tokio::select! {
        res_primary = &mut primary_fut => {
            if let Ok(Ok(ok)) = res_primary {
                return ok;
            }
            if let Ok(Ok(ok)) = secondary_fut.await {
                return ok;
            }
        }
        res_secondary = &mut secondary_fut => {
            if let Ok(Ok(ok)) = res_secondary {
                return ok;
            }
            if let Ok(Ok(ok)) = primary_fut.await {
                return ok;
            }
        }
    }

    failed_probe(
        "No se pudo conectar al endpoint principal ni al secundario en 800ms. Verifica que deneb-daemon esté activo."
            .to_string(),
    )
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            detect_best_endpoint
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
