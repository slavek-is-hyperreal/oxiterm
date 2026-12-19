//! CLI entrypoint for OxiTerm.
//!
//! Provides the Serve, Demo, and Check commands for starting the TUI server and validating templates.

#![allow(clippy::all, clippy::pedantic)]

use clap::{Parser, Subcommand};
use anyhow::Result;
use tracing::{info, warn};
use std::path::PathBuf;
use notify_debouncer_mini::{new_debouncer, notify::RecursiveMode};
use std::time::Duration;
use oxiterm_proto::input::InputEvent;

/// CLI command line parser configuration.
#[derive(Parser)]
#[command(name = "oxiterm")]
#[command(about = "OxiTerm: Build TUI apps like web pages. Serve over SSH.", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

/// Commands supported by the CLI.
#[derive(Subcommand)]
enum Commands {
    /// Start an SSH server to serve a THTML application
    Serve {
        /// Path to the .thtml file
        file: String,
        /// Port to listen on
        #[arg(short, long, default_value_t = 2222)]
        port: u16,
        /// Listen address
        #[arg(long, default_value = "0.0.0.0")]
        host: String,
        /// Disable SSH authentication (for development): any client logs in with no
        /// credentials (OpenSSH shows no password prompt; any password or key is also accepted).
        /// Never use it on a reachable host.
        #[arg(long)]
        no_auth: bool,
        /// Web port to listen on
        #[arg(long, default_value_t = 8080)]
        web_port: u16,
        /// Enable accessible rendering via LinearFrameSink (linear text tree output).
        /// AT-SPI2/D-Bus transport is not yet implemented — no external connections are made.
        #[arg(long)]
        a11y: bool,
        /// Enable the browser local mode (`/?local=1`: the core runs in the page). Off by
        /// default; also `OXITERM_LOCAL_MODE=1`. Publishes the app's THTML pages to every
        /// visitor and proxies their actions to the App Server.
        #[arg(long)]
        local_mode: bool,
        /// Archaic terminal degradation policy (`auto` or forced `A0`..`A5`, O-25).
        #[arg(long, default_value = "auto")]
        archaic: oxiterm_proto::style::ArchaicPolicy,
        /// Show detailed script diagnostics in the page banner (also `OXITERM_DEV=1`).
        #[arg(long)]
        dev: bool,
    },
    /// Run the built-in weather dashboard demo
    Demo {
        /// Port to listen on
        #[arg(short, long, default_value_t = 2222)]
        port: u16,
        /// Web port to listen on
        #[arg(long, default_value_t = 8080)]
        web_port: u16,
        /// Enable accessibility mode
        #[arg(long)]
        a11y: bool,
        /// Archaic terminal degradation policy (`auto` or forced `A0`..`A5`, O-25).
        #[arg(long, default_value = "auto")]
        archaic: oxiterm_proto::style::ArchaicPolicy,
    },
    /// Validate a .thtml file for syntax errors
    Check {
        /// Path to the .thtml file
        file: String,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    let cli = Cli::parse();

    match cli.command {
        Commands::Serve { file, port, host, no_auth, web_port, a11y, local_mode, archaic, dev } => {
            if local_mode {
                // The web routes read the switch from the environment (like OXITERM_APP_SERVER).
                std::env::set_var("OXITERM_LOCAL_MODE", "1");
            }
            if dev {
                std::env::set_var("OXITERM_DEV", "1");
            }
            info!("Serving {} on {}:{} (web on port {}){}{}", file, host, port, web_port, if a11y { " [a11y mode]" } else { "" }, if archaic != oxiterm_proto::style::ArchaicPolicy::Auto { format!(" [archaic={archaic}]") } else { String::new() });
            
            let doc = oxiterm_server::loader::load_thtml_file(&file)?;
            
            let mut config = oxiterm_server::OxiTermConfig::default();
            config.server.host = host;
            config.server.port = port;
            config.server.web_port = web_port;
            config.server.a11y_mode = a11y;
            config.server.archaic_policy = archaic;
            // SSH sessions take the App Server URL from the config (web sessions read the env
            // var directly), so mirror OXITERM_APP_SERVER here or SSH actions never reach it.
            if let Ok(url) = std::env::var("OXITERM_APP_SERVER") {
                config.server.app_server_url = Some(url.clone());
                config.app_server_url = Some(url);
            }
            if no_auth {
                config.server.no_auth = true;
            }
            if dev || std::env::var("OXITERM_DEV").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")) {
                config.server.dev_mode = true;
            }
            if config.server.no_auth {
                warn!("⚠️ SECURITY WARNING: SSH authentication is disabled! Anyone can connect without a password.");
            }

            let prometheus_registry = std::sync::Arc::new(prometheus::Registry::new());
            let registry = std::sync::Arc::new(oxiterm_server::session::SessionRegistry::new(prometheus_registry.clone(), config.session.max_sessions));
            let rate_limiter = std::sync::Arc::new(oxiterm_server::ratelimit::RateLimiter::new(60));

            // Anchored by spec [SC-01]. Setup Hot Reload watcher.
            let registry_clone = registry.clone();
            let file_path = PathBuf::from(&file);
            let file_path_clone = file_path.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            match new_debouncer(Duration::from_millis(100), tx) {
                Ok(mut debouncer) => {
                    if let Err(e) = debouncer.watcher().watch(&file_path, RecursiveMode::NonRecursive) {
                        warn!("Failed to watch file for hot reload (OS limit reached?): {}", e);
                    } else {
                        for s in doc.scripts() {
                            if let Some(src) = s.src.as_deref() {
                                if let Some(base_dir) = file_path.parent().filter(|p| !p.as_os_str().is_empty()) {
                                    let script_path = base_dir.join(src);
                                    if script_path.is_file() {
                                        let _ = debouncer.watcher().watch(&script_path, RecursiveMode::NonRecursive);
                                    }
                                } else {
                                    let script_path = PathBuf::from(src);
                                    if script_path.is_file() {
                                        let _ = debouncer.watcher().watch(&script_path, RecursiveMode::NonRecursive);
                                    }
                                }
                            }
                        }
                        info!("Hot Reload active for {}", file);
                        tokio::spawn(async move {
                            while let Ok(events) = rx.recv() {
                                if let Ok(_evs) = events {
                                    info!("File change detected, broadcasting Reload signal...");
                                    registry_clone.broadcast_input_event(InputEvent::Reload);
                                }
                            }
                            let _ = debouncer;
                        });
                    }
                }
                Err(e) => {
                    warn!("Failed to create hot reload debouncer: {}", e);
                }
            }

            // Start Web/WebSocket server
            let web_host = config.server.host.clone();
            let web_registry = registry.clone();
            oxiterm_server::web::web_impl::start_web_server(web_host, web_port, web_registry, rate_limiter.clone(), Some(doc.clone()), Some(file_path_clone.clone()));

            oxiterm_server::ssh::run_server(config, registry, rate_limiter, Some(doc), Some(file_path_clone)).await?;
        }
        Commands::Demo { port, web_port, a11y, archaic } => {
            info!("Starting interactive demo on port {} (web on port {}){}{}", port, web_port, if a11y { " [a11y mode]" } else { "" }, if archaic != oxiterm_proto::style::ArchaicPolicy::Auto { format!(" [archaic={archaic}]") } else { String::new() });
            let mut config = oxiterm_server::OxiTermConfig::default();
            config.server.port = port;
            config.server.web_port = web_port;
            config.server.a11y_mode = a11y;
            config.server.archaic_policy = archaic;
            if let Ok(url) = std::env::var("OXITERM_APP_SERVER") {
                config.server.app_server_url = Some(url.clone());
                config.app_server_url = Some(url);
            }
            
            let prometheus_registry = std::sync::Arc::new(prometheus::Registry::new());
            let registry = std::sync::Arc::new(oxiterm_server::session::SessionRegistry::new(prometheus_registry.clone(), config.session.max_sessions));
            let rate_limiter = std::sync::Arc::new(oxiterm_server::ratelimit::RateLimiter::new(60));
            
            let doc_path = PathBuf::from("examples/index.thtml");
            let fallback_thtml = r#"<box style="width: 80; height: 24; bg: #080f1a; flex-direction: column; align-items: center; justify-content: center; padding: 2;"><text style="fg: #38bdf8; font-weight: bold; height: 1; margin-bottom: 1;">⬡ OxiTerm Demo Server</text><text style="fg: #94a3b8; wrap: word; margin-bottom: 2;">examples/index.thtml could not be found in the current working directory.</text><text style="fg: #4ade80; wrap: word;">Please run oxiterm serve from the repository root directory.</text></box>"#;
            let (doc, final_path) = if doc_path.exists() {
                match oxiterm_server::loader::load_thtml_file(&doc_path) {
                    Ok(d) => (Some(d), Some(doc_path)),
                    Err(e) => {
                        warn!("Failed to load examples/index.thtml: {}. Using embedded fallback.", e);
                        (oxiterm_server::loader::load_thtml_str(fallback_thtml).ok(), None)
                    }
                }
            } else {
                (oxiterm_server::loader::load_thtml_str(fallback_thtml).ok(), None)
            };

            // Start Web/WebSocket server
            let web_host = config.server.host.clone();
            let web_registry = registry.clone();
            oxiterm_server::web::web_impl::start_web_server(web_host, web_port, web_registry, rate_limiter.clone(), doc.clone(), final_path.clone());

            oxiterm_server::ssh::run_server(config, registry, rate_limiter, doc, final_path).await?;
        }
        Commands::Check { file } => {
            info!("Checking file: {}", file);
            match oxiterm_server::loader::load_thtml_file(&file) {
                Ok(_) => info!("File {:?} is valid THTML", file),
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
    }

    Ok(())
}
