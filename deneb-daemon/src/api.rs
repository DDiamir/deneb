use crate::config::{
    derive_instance_id, host_total_ram_mb, relative_to_home, resolve_host_name, verify_token,
};
use crate::datapacks;
use crate::fabric::{self, FabricUpdateRequest};
use crate::instances;
use crate::java_runtimes;
use crate::minecraft::{detect_fabric_jar, is_eula_accepted, ServerManager};
use crate::models::{
    CreateInstanceRequest, ServerStatus, SoftwareInstallRequest, UpdateDaemonConfigRequest, WsEvent,
};
use crate::mods;
use crate::players;
use crate::plugins;
use crate::properties::{self, PropertyEntry};
use crate::software;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, Query, Request, State};
use axum::http::header::{HeaderName, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tracing::debug;

pub type AppState = Arc<ServerManager>;

pub fn build_router(state: AppState) -> Router {
    let protected_api = Router::new()
        .route("/status", get(get_status))
        .route("/ws-ticket", post(create_ws_ticket))
        .route("/config", get(get_config).put(put_config))
        .route("/java", get(list_java_runtimes))
        .route("/java/{major}/install", post(install_java_runtime))
        .route("/java/{major}", delete(delete_java_runtime))
        .route("/instances", post(create_instance))
        .route("/eula/accept", post(accept_eula))
        .route("/server/start", post(start_server))
        .route("/server/stop", post(stop_server))
        .route("/server/restart", post(restart_server))
        .route("/server/stop-backup", post(stop_server_with_backup))
        .route("/server/restart-backup", post(restart_server_with_backup))
        .route("/server/command", post(send_command))
        .route("/backups", get(list_backups))
        .route("/backups/restore", post(restore_backup))
        .route("/backups/{filename}", delete(delete_backup))
        .route("/maintenance/enable", post(enable_maintenance))
        .route("/maintenance/disable", post(disable_maintenance))
        .route("/players", get(get_players))
        .route("/players/refresh", post(refresh_players))
        .route("/players/kick", post(kick_player))
        .route("/players/whitelist", post(manage_whitelist))
        .route("/players/op", post(manage_op))
        .route("/properties", get(get_properties).put(put_properties))
        .route("/properties/reset", post(reset_properties))
        .route("/mods", get(list_mods))
        .route("/mods/toggle", post(toggle_mod))
        .route("/mods/disable", post(disable_mod))
        .route("/plugins", get(list_plugins))
        .route("/plugins/disable", post(disable_plugin))
        .route("/datapacks", get(list_datapacks))
        .route("/datapacks/disable", post(disable_datapack))
        .route("/fabric/versions", get(get_fabric_versions))
        .route("/fabric/update", post(update_fabric))
        .route("/software/versions", get(get_software_versions))
        .route("/software/paper/{mc_version}/builds", get(get_paper_builds))
        .route("/software/forge/{mc_version}/builds", get(get_forge_builds))
        .route("/software/neoforge/{mc_version}/builds", get(get_neoforge_builds))
        .route("/software/install", post(install_software))
        .route("/software", delete(uninstall_software))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_auth_middleware,
        ));

    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list([
            HeaderValue::from_static("http://tauri.localhost"),
            HeaderValue::from_static("https://tauri.localhost"),
            HeaderValue::from_static("tauri://localhost"),
            HeaderValue::from_static("http://localhost:1420"),
            HeaderValue::from_static("http://127.0.0.1:1420"),
            HeaderValue::from_static("http://localhost:5173"),
            HeaderValue::from_static("http://127.0.0.1:5173"),
        ]))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([CONTENT_TYPE, HeaderName::from_static("x-auth-token")]);

    Router::new()
        .route("/api/health", get(health_check))
        .route("/ws", get(ws_handler))
        .nest("/api", protected_api)
        .layer(cors)
        .with_state(state)
}

async fn require_auth_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let provided = req
        .headers()
        .get("X-Auth-Token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    let expected = state.auth_token().await;
    if !verify_token(&expected, provided) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Invalid or missing authentication token" })),
        )
            .into_response();
    }

    next.run(req).await
}

fn api_error(status: StatusCode, err: impl std::fmt::Display) -> Response {
    (status, Json(json!({ "error": err.to_string() }))).into_response()
}

async fn health_check(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let provided = headers
        .get("X-Auth-Token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let cfg = state.get_config().await;
    let auth_ok = !provided.is_empty() && verify_token(&cfg.server.auth_token, provided);

    if !auth_ok {
        return Json(json!({
            "ok": true,
            "service": "deneb-daemon",
            "auth_ok": false,
        }));
    }

    let status = state.runtime.read().await.status;
    let installed = detect_fabric_jar(&cfg.minecraft);
    let server_jar_present = installed.is_installed();
    let eula_accepted = is_eula_accepted(&cfg.minecraft.data_dir);
    let ftp_available = *state.ftp_available.read().await;
    let total_ram_mb = host_total_ram_mb();

    Json(json!({
        "ok": true,
        "service": "deneb-daemon",
        "version": env!("CARGO_PKG_VERSION"),
        "auth_ok": true,
        "status": status,
        "total_ram_mb": total_ram_mb,
        "server_jar_present": server_jar_present,
        "eula_accepted": eula_accepted,
        "ftp_available": ftp_available,
        "data_dir": cfg.minecraft.data_dir.display().to_string(),
        "host_name": resolve_host_name(cfg.server.host_name.as_deref()),
        "daemon_port": cfg.server.port,
        "instance_id": derive_instance_id(&state.config_path, &cfg.minecraft.data_dir),
    }))
}

async fn get_status(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.get_status_response().await)
}

async fn get_config(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.get_daemon_config().await)
}

async fn put_config(
    State(state): State<AppState>,
    Json(body): Json<UpdateDaemonConfigRequest>,
) -> Response {
    match state.update_daemon_config(body).await {
        Ok(cfg) => Json(cfg).into_response(),
        Err(e) => api_error(StatusCode::BAD_REQUEST, e),
    }
}

async fn list_java_runtimes(State(state): State<AppState>) -> impl IntoResponse {
    Json(java_runtimes::list_java_runtimes(&state).await)
}

async fn install_java_runtime(
    State(state): State<AppState>,
    AxumPath(major): AxumPath<u8>,
) -> Response {
    match java_runtimes::install_java_runtime(&state, major).await {
        Ok(info) => Json(info).into_response(),
        Err(e) => {
            let msg = e.to_string();
            let code = if msg.contains("Unsupported Java") {
                StatusCode::BAD_REQUEST
            } else if msg.contains("Adoptium") || msg.contains("download") {
                StatusCode::BAD_GATEWAY
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            api_error(code, msg)
        }
    }
}

async fn delete_java_runtime(
    State(state): State<AppState>,
    AxumPath(major): AxumPath<u8>,
) -> Response {
    match java_runtimes::delete_java_runtime(&state, major).await {
        Ok(info) => Json(info).into_response(),
        Err(e) => {
            let msg = e.to_string();
            let code = if msg.contains("Unsupported Java") {
                StatusCode::BAD_REQUEST
            } else if msg.contains("in use") || msg.contains("externally") {
                StatusCode::CONFLICT
            } else if msg.contains("not installed") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            api_error(code, msg)
        }
    }
}

async fn create_instance(State(state): State<AppState>, body: axum::body::Bytes) -> Response {
    let req: CreateInstanceRequest = if body.is_empty() {
        CreateInstanceRequest::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(parsed) => parsed,
            Err(e) => return api_error(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {}", e)),
        }
    };
    match instances::create_new_instance(&state, req.server_name.as_deref()).await {
        Ok(resp) => (StatusCode::CREATED, Json(resp)).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn accept_eula(State(state): State<AppState>) -> Response {
    match state.accept_eula().await {
        Ok(()) => Json(json!({ "ok": true, "eula_accepted": true })).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn start_server(State(state): State<AppState>) -> Response {
    match state.start_server().await {
        Ok(()) => Json(json!({
            "ok": true,
            "status": state.runtime.read().await.status
        }))
        .into_response(),
        Err(e) => api_error(StatusCode::CONFLICT, e),
    }
}

async fn stop_server(State(state): State<AppState>) -> Response {
    match state.stop_server().await {
        Ok(()) => Json(json!({
            "ok": true,
            "status": state.runtime.read().await.status
        }))
        .into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn restart_server(State(state): State<AppState>) -> Response {
    match state.restart_server().await {
        Ok(()) => Json(json!({
            "ok": true,
            "status": state.runtime.read().await.status
        }))
        .into_response(),
        Err(e) => api_error(StatusCode::CONFLICT, e),
    }
}

async fn stop_server_with_backup(State(state): State<AppState>) -> Response {
    match state.stop_server_with_backup().await {
        Ok(backup) => Json(json!({
            "ok": true,
            "status": state.runtime.read().await.status,
            "backup": backup,
        }))
        .into_response(),
        Err(e) => api_error(StatusCode::CONFLICT, e),
    }
}

async fn restart_server_with_backup(State(state): State<AppState>) -> Response {
    match state.restart_server_with_backup().await {
        Ok(backup) => Json(json!({
            "ok": true,
            "status": state.runtime.read().await.status,
            "backup": backup,
        }))
        .into_response(),
        Err(e) => api_error(StatusCode::CONFLICT, e),
    }
}

async fn list_backups(State(state): State<AppState>) -> Response {
    match state.list_backups().await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct RestoreBackupBody {
    filename: String,
}

async fn restore_backup(
    State(state): State<AppState>,
    Json(body): Json<RestoreBackupBody>,
) -> Response {
    match state.restore_backup(&body.filename).await {
        Ok(()) => Json(json!({
            "ok": true,
            "restore_locked": true,
        }))
        .into_response(),
        Err(e) => {
            let msg = e.to_string();
            let code = if msg.contains("OFFLINE") || msg.contains("locked") {
                StatusCode::CONFLICT
            } else {
                StatusCode::BAD_REQUEST
            };
            api_error(code, msg)
        }
    }
}

async fn delete_backup(
    State(state): State<AppState>,
    AxumPath(filename): AxumPath<String>,
) -> Response {
    match state.delete_backup(&filename).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => api_error(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
struct CommandBody {
    command: String,
}

async fn send_command(State(state): State<AppState>, Json(body): Json<CommandBody>) -> Response {
    match state.send_command(&body.command).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => api_error(StatusCode::BAD_REQUEST, e),
    }
}

async fn enable_maintenance(State(state): State<AppState>) -> Response {
    match state.enable_maintenance_ftp().await {
        Ok(()) => {
            let cfg = state.get_config().await;
            Json(json!({
                "ok": true,
                "status": ServerStatus::MaintenanceFtp,
                "ftp": {
                    "active": true,
                    "port": cfg.ftp.ftp_port,
                    "user": cfg.ftp.ftp_user,
                    "root_dir": cfg.minecraft.data_dir.display().to_string(),
                    "relative_dir": relative_to_home(&cfg.minecraft.data_dir),
                }
            }))
            .into_response()
        }
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn disable_maintenance(State(state): State<AppState>) -> Response {
    match state.disable_maintenance_ftp().await {
        Ok(()) => {
            let cfg = state.get_config().await;
            Json(json!({
                "ok": true,
                "status": state.runtime.read().await.status,
                "ftp": {
                    "active": false,
                    "port": cfg.ftp.ftp_port,
                    "user": cfg.ftp.ftp_user,
                    "root_dir": cfg.minecraft.data_dir.display().to_string(),
                    "relative_dir": relative_to_home(&cfg.minecraft.data_dir),
                }
            }))
            .into_response()
        }
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn get_players(State(state): State<AppState>) -> impl IntoResponse {
    Json(players::get_players_overview(&state).await)
}

async fn refresh_players(State(state): State<AppState>) -> Response {
    let status = state.runtime.read().await.status;
    if status == ServerStatus::Online || status == ServerStatus::Starting {
        if let Err(e) = state.send_command("list").await {
            return api_error(StatusCode::BAD_REQUEST, e);
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
    Json(players::get_players_overview(&state).await).into_response()
}

#[derive(Deserialize)]
struct KickBody {
    player: String,
    reason: Option<String>,
}

async fn kick_player(State(state): State<AppState>, Json(body): Json<KickBody>) -> Response {
    match players::kick_player(&state, &body.player, body.reason.as_deref()).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => api_error(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
struct WhitelistBody {
    action: String,
    player: String,
}

async fn manage_whitelist(
    State(state): State<AppState>,
    Json(body): Json<WhitelistBody>,
) -> Response {
    match players::manage_whitelist(&state, &body.action, &body.player).await {
        Ok(overview) => Json(overview).into_response(),
        Err(e) => api_error(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
struct OpBody {
    action: String,
    player: String,
}

async fn manage_op(State(state): State<AppState>, Json(body): Json<OpBody>) -> Response {
    match players::manage_op(&state, &body.action, &body.player).await {
        Ok(overview) => Json(overview).into_response(),
        Err(e) => api_error(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Serialize, Deserialize)]
struct PropertiesPayload {
    entries: Vec<PropertyEntry>,
}

async fn get_properties(State(state): State<AppState>) -> Response {
    let data_dir = state.data_dir().await;
    match properties::read_properties(&data_dir) {
        Ok(entries) => Json(PropertiesPayload { entries }).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn put_properties(
    State(state): State<AppState>,
    Json(payload): Json<PropertiesPayload>,
) -> Response {
    let data_dir = state.data_dir().await;
    match properties::write_properties(&data_dir, &payload.entries) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => {
            let msg = e.to_string();
            let code = if msg.contains("Invalid property key") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            api_error(code, msg)
        }
    }
}

async fn reset_properties(State(state): State<AppState>) -> Response {
    let data_dir = state.data_dir().await;
    match properties::reset_properties_to_defaults(&data_dir) {
        Ok(entries) => Json(json!({ "ok": true, "entries": entries })).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn list_mods(State(state): State<AppState>) -> Response {
    let data_dir = state.data_dir().await;
    match mods::list_mods(&data_dir) {
        Ok(items) => Json(json!({ "mods": items })).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct ToggleModBody {
    filename: String,
}

async fn toggle_mod(State(state): State<AppState>, Json(body): Json<ToggleModBody>) -> Response {
    let data_dir = state.data_dir().await;
    match mods::toggle_mod(&data_dir, &body.filename) {
        Ok(item) => Json(item).into_response(),
        Err(e) => api_error(StatusCode::BAD_REQUEST, e),
    }
}

async fn disable_mod(State(state): State<AppState>, Json(body): Json<ToggleModBody>) -> Response {
    let data_dir = state.data_dir().await;
    match mods::disable_mod(&data_dir, &body.filename) {
        Ok(item) => Json(item).into_response(),
        Err(e) => api_error(StatusCode::BAD_REQUEST, e),
    }
}

async fn list_plugins(State(state): State<AppState>) -> Response {
    let data_dir = state.data_dir().await;
    match plugins::list_plugins(&data_dir) {
        Ok(items) => Json(json!({ "plugins": items })).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct DisablePluginBody {
    filename: String,
}

async fn disable_plugin(
    State(state): State<AppState>,
    Json(body): Json<DisablePluginBody>,
) -> Response {
    let data_dir = state.data_dir().await;
    match plugins::disable_plugin(&data_dir, &body.filename) {
        Ok(item) => Json(item).into_response(),
        Err(e) => api_error(StatusCode::BAD_REQUEST, e),
    }
}

async fn list_datapacks(State(state): State<AppState>) -> Response {
    let data_dir = state.data_dir().await;
    match datapacks::list_datapacks(&data_dir) {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct DisableDatapackBody {
    name: String,
}

async fn disable_datapack(
    State(state): State<AppState>,
    Json(body): Json<DisableDatapackBody>,
) -> Response {
    let data_dir = state.data_dir().await;
    match datapacks::disable_datapack(&data_dir, &body.name) {
        Ok(item) => Json(item).into_response(),
        Err(e) => api_error(StatusCode::BAD_REQUEST, e),
    }
}

async fn get_fabric_versions(State(state): State<AppState>) -> Response {
    match fabric::fetch_fabric_versions(&state).await {
        Ok(versions) => Json(versions).into_response(),
        Err(e) => api_error(StatusCode::BAD_GATEWAY, e),
    }
}

async fn update_fabric(
    State(state): State<AppState>,
    Json(req): Json<FabricUpdateRequest>,
) -> Response {
    match fabric::update_fabric_server(&state, req).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => {
            let msg = e.to_string();
            let code = if msg.contains("OFFLINE") {
                StatusCode::CONFLICT
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            api_error(code, msg)
        }
    }
}

async fn get_software_versions(State(state): State<AppState>) -> Response {
    match software::fetch_software_versions(&state).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => api_error(StatusCode::BAD_GATEWAY, e),
    }
}

async fn get_paper_builds(
    State(state): State<AppState>,
    AxumPath(mc_version): AxumPath<String>,
) -> Response {
    match software::fetch_paper_builds(&state, &mc_version).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => {
            let msg = e.to_string();
            let code = if msg.contains("Invalid") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::BAD_GATEWAY
            };
            api_error(code, msg)
        }
    }
}

async fn get_forge_builds(
    State(state): State<AppState>,
    AxumPath(mc_version): AxumPath<String>,
) -> Response {
    match software::fetch_forge_builds(&state, &mc_version).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => {
            let msg = e.to_string();
            let code = if msg.contains("Invalid") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::BAD_GATEWAY
            };
            api_error(code, msg)
        }
    }
}

async fn get_neoforge_builds(
    State(state): State<AppState>,
    AxumPath(mc_version): AxumPath<String>,
) -> Response {
    match software::fetch_neoforge_builds(&state, &mc_version).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => {
            let msg = e.to_string();
            let code = if msg.contains("Invalid") || msg.contains("only supported") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::BAD_GATEWAY
            };
            api_error(code, msg)
        }
    }
}

async fn install_software(
    State(state): State<AppState>,
    Json(req): Json<SoftwareInstallRequest>,
) -> Response {
    match software::install_software(&state, req).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => {
            let msg = e.to_string();
            let code = if msg.contains("OFFLINE") {
                StatusCode::CONFLICT
            } else if msg.contains("Invalid")
                || msg.contains("only supported")
                || msg.contains("not found")
                || msg.contains("does not provide")
                || msg.contains("Missing ")
            {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            api_error(code, msg)
        }
    }
}

async fn uninstall_software(State(state): State<AppState>) -> Response {
    match software::uninstall_software(&state).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => {
            let msg = e.to_string();
            let code = if msg.contains("OFFLINE") {
                StatusCode::CONFLICT
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            api_error(code, msg)
        }
    }
}

async fn create_ws_ticket(State(state): State<AppState>) -> impl IntoResponse {
    let (ticket, expires_in_secs) = state.issue_ws_ticket().await;
    Json(json!({
        "ticket": ticket,
        "expires_in_secs": expires_in_secs,
    }))
}

#[derive(Deserialize)]
struct WsQuery {
    ticket: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WsClientMsg {
    Ping,
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<WsQuery>,
    headers: HeaderMap,
    State(state): State<AppState>,
) -> Response {
    let authorized = if let Some(ticket) = query.ticket.as_deref() {
        state.consume_ws_ticket(ticket).await
    } else if let Some(header_token) = headers.get("X-Auth-Token").and_then(|v| v.to_str().ok()) {
        let expected = state.auth_token().await;
        verify_token(&expected, header_token)
    } else {
        false
    };

    if !authorized {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Invalid or expired WebSocket ticket or token" })),
        )
            .into_response();
    }

    ws.on_upgrade(move |socket| handle_ws_connection(socket, state))
}

async fn handle_ws_connection(socket: WebSocket, state: AppState) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.ws_tx.subscribe();
    let (direct_tx, mut direct_rx) = tokio::sync::mpsc::channel::<WsEvent>(16);

    // Immediately sync state + 500-line console history
    let init_event = state.build_ws_init().await;
    if let Ok(payload) = serde_json::to_string(&init_event) {
        if sender.send(Message::Text(payload.into())).await.is_err() {
            return;
        }
    }

    let send_state = state.clone();
    let mut send_task = tokio::spawn(async move {
        loop {
            let event = tokio::select! {
                direct = direct_rx.recv() => {
                    match direct {
                        Some(ev) => ev,
                        None => break,
                    }
                }
                bcast = rx.recv() => {
                    match bcast {
                        Ok(ev) => ev,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                            debug!("WS client lagged ({} events skipped); resending snapshot", skipped);
                            send_state.build_ws_init().await
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            };
            if let Ok(payload) = serde_json::to_string(&event) {
                if sender.send(Message::Text(payload.into())).await.is_err() {
                    break;
                }
            }
        }
    });

    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            match msg {
                Message::Text(text) => {
                    if let Ok(WsClientMsg::Ping) = serde_json::from_str::<WsClientMsg>(&text) {
                        if direct_tx.try_send(WsEvent::Pong).is_err() {
                            debug!("Unicast WS channel full or closed while replying to ping");
                        }
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });

    tokio::select! {
        _ = &mut send_task => {
            recv_task.abort();
        }
        _ = &mut recv_task => {
            send_task.abort();
        }
    }
}
