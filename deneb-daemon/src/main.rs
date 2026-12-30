mod api;
mod backups;
mod config;
mod datapacks;
mod fabric;
mod ftp;
mod instances;
mod java_runtimes;
mod minecraft;
mod models;
mod mods;
mod monitor;
mod players;
mod plugins;
mod properties;
mod software;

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
                    "deneb-daemon {}\n\nUsage:\n  deneb-daemon [--config <path>]\n\nOptions:\n  -c, --config <path>  Path to config.toml (default: ~/.config/deneb-daemon/config.toml)\n  -h, --help           Show this help message",
                    env!("CARGO_PKG_VERSION")
                );
                std::process::exit(0);
            }
            "-c" | "--config" => {
                let val = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("Missing value for {}", arg))?;
                config_path = Some(PathBuf::from(val));
            }
            other if other.starts_with("--config=") => {
                let val = other.trim_start_matches("--config=");
                if val.is_empty() {
                    bail!("Empty path provided for --config=");
                }
                config_path = Some(PathBuf::from(val));
            }
            other => {
                bail!("Unknown argument: '{}'. Use --help to see available options.", other);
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
        warn!("Failed to create some initial directories: {}", e);
    }

    if created {
        info!(
            "Generated initial configuration (0600) at {}. Read auth_token from that file to connect from deneb-ui.",
            cfg_path.display()
        );
    } else {
        info!("Configuration loaded from {}", cfg_path.display());
    }

    let bind_addr: SocketAddr = format!("{}:{}", config.server.bind_host, config.server.port)
        .parse()
        .expect("Invalid bind_host:port address");
    let effective_mem = config.effective_memory();

    let manager = ServerManager::new(cfg_path, config).await;
    let detected = manager.detect_installed_fabric().await;
    let ftp_available = *manager.ftp_available.read().await;
    let data_dir = manager.data_dir().await;

    info!(
        "Minecraft dir: {} | Effective RAM: -Xms2G -Xmx{} | Detected JAR: {:?} | Runtime: {} | FTP available: {}",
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
    info!("deneb-daemon listening on http://{}", bind_addr);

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

    warn!("Shutdown signal received by deneb-daemon. Gracefully stopping Minecraft if running...");
    if let Err(e) = manager.stop_server().await {
        warn!("Failed to stop Minecraft during daemon shutdown: {}", e);
    }
}
