mod api;
mod backups;
mod config;
mod fabric;
mod ftp;
mod instances;
mod minecraft;
mod models;
mod mods;
mod monitor;
mod players;
mod properties;

use crate::config::AppConfig;
use crate::minecraft::ServerManager;
use anyhow::{bail, Result};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

fn parse_cli_config_arg() -> Result<Option<PathBuf>> {
    let mut args = std::env::args().skip(1);
    let mut config_path: Option<PathBuf> = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!(
                    "deneb-daemon {}\n\nUso:\n  deneb-daemon [--config <ruta>]\n\nOpciones:\n  -c, --config <ruta>  Ruta al archivo config.toml (por defecto: ~/.config/deneb-daemon/config.toml)\n  -h, --help           Muestra esta ayuda",
                    env!("CARGO_PKG_VERSION")
                );
                std::process::exit(0);
            }
            "-c" | "--config" => {
                let val = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("Falta el valor para {}", arg))?;
                config_path = Some(PathBuf::from(val));
            }
            other if other.starts_with("--config=") => {
                let val = other.trim_start_matches("--config=");
                if val.is_empty() {
                    bail!("La ruta proporcionada en --config= está vacía");
                }
                config_path = Some(PathBuf::from(val));
            }
            other => {
                bail!("Argumento desconocido: '{}'. Usa --help para ver las opciones.", other);
            }
        }
    }

    Ok(config_path)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli_cfg = parse_cli_config_arg()?;

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("deneb_daemon=info,tower_http=warn")),
        )
        .init();

    let cfg_path = AppConfig::resolve_config_path(cli_cfg.as_deref());
    let (config, created) = AppConfig::load_or_create(&cfg_path)?;

    if let Err(e) = config.ensure_directories() {
        warn!("No se pudieron crear todos los directorios iniciales: {}", e);
    }

    if created {
        info!(
            "Se generó una configuración inicial en {}",
            cfg_path.display()
        );
        info!(
            "Token de autenticación generado: {} (guárdalo en deneb-ui)",
            config.server.auth_token
        );
    } else {
        info!("Configuración cargada desde {}", cfg_path.display());
    }

    let bind_addr: SocketAddr = format!("{}:{}", config.server.bind_host, config.server.port)
        .parse()
        .expect("Dirección bind_host:port inválida");
    let effective_mem = config.effective_memory();

    let manager = ServerManager::new(cfg_path, config).await;
    let detected = manager.detect_installed_fabric().await;
    let ftp_available = *manager.ftp_available.read().await;
    let data_dir = manager.data_dir().await;

    info!(
        "Directorio Minecraft: {} | RAM efectiva: -Xms2G -Xmx{} | JAR detectado: {:?} | Runtime: {} | FTP disponible: {}",
        data_dir.display(),
        effective_mem,
        detected.jar_name,
        detected.selected_java_label,
        ftp_available
    );

    monitor::spawn_monitor_task(Arc::clone(&manager));
    minecraft::spawn_auto_restart_task(Arc::clone(&manager));

    let app = api::build_router(Arc::clone(&manager));
    let listener = TcpListener::bind(bind_addr).await?;
    info!("deneb-daemon escuchando en http://{}", bind_addr);

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal(Arc::clone(&manager)))
        .await?;

    Ok(())
}

async fn shutdown_signal(manager: Arc<ServerManager>) {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    warn!("Señal de apagado recibida en deneb-daemon. Cerrando servidor Minecraft limpiamente si está activo...");
    if let Err(e) = manager.stop_server().await {
        warn!("Error cerrando Minecraft durante shutdown del daemon: {}", e);
    }
}
