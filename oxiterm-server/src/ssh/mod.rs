//! SSH server module for OxiTerm.
//!
//! Exposes host key loaders, handshake negotiators, and the main TCP listener loop
//! spawning connection reactors under rate limiter bounds.

pub mod keys;
pub mod reactor;
pub mod negotiator;
pub mod server;
pub use server::OxiServer;

use std::sync::Arc;
use std::path::PathBuf;
use anyhow::Result;
use crate::config::OxiTermConfig;
use crate::session::{SessionRegistry, THTMLDocument};
use crate::ratelimit::RateLimiter;
use tracing::{info, warn};

/// Authentication methods the SSH server offers. `none` (log in with no credentials, so
/// OpenSSH shows no password prompt) is offered only in `--no-auth` mode; password and
/// public key stay available in both modes so existing clients keep working.
pub fn auth_methods(no_auth: bool) -> russh::MethodSet {
    if no_auth {
        russh::MethodSet::from(&[russh::MethodKind::None, russh::MethodKind::PublicKey, russh::MethodKind::Password][..])
    } else {
        russh::MethodSet::from(&[russh::MethodKind::PublicKey, russh::MethodKind::Password][..])
    }
}

/// Runs the main TCP listener loop for incoming SSH connection streams.
///
/// Binds to the configured address/port, loads keys, and registers active client handles.
pub async fn run_server(
    config: OxiTermConfig, 
    registry: Arc<SessionRegistry>,
    rate_limiter: Arc<RateLimiter>,
    initial_document: Option<THTMLDocument>,
    source_path: Option<PathBuf>,
) -> Result<()> {
    let mut ssh_config = russh::server::Config {
        auth_rejection_time_initial: Some(std::time::Duration::from_secs(3)),
        methods: auth_methods(config.server.no_auth),
        ..Default::default()
    };
    ssh_config.keys.push(keys::load_host_key(&config.server.host_key_path)?);

    let auth_keys = Arc::new(keys::AuthorizedKeys::load(std::path::Path::new("authorized_keys")).unwrap_or_else(|e| {
        warn!("Failed to load authorized_keys: {e:?}. Starting with empty list.");
        keys::AuthorizedKeys { keys: Vec::new() }
    }));

    let ssh_config = Arc::new(ssh_config);
    let addr = format!("{}:{}", config.server.host, config.server.port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    info!("SSH server listening on {addr}");

    loop {
        let (stream, peer_addr) = listener.accept().await?;
        
        // Rate limiting checks, anchored by spec [QUAL-004]
        match rate_limiter.check_and_record(peer_addr.ip()) {
            crate::ratelimit::RateResult::Allow => {
                let russh_config_ref = ssh_config.clone();
                let handler = OxiServer::new(
                    config.clone(),
                    registry.clone(),
                    auth_keys.clone(),
                    rate_limiter.clone(),
                    peer_addr,
                    initial_document.clone(),
                    source_path.clone(),
                );
                let session_registry = registry.clone();
                let session_channels = handler.channels.clone();
                tokio::spawn(async move {
                    // `run_stream` returns a RunningSession future that must be awaited to drive the connection.
                    let result = match russh::server::run_stream(russh_config_ref, stream, handler).await {
                        Ok(running) => running.await,
                        Err(e) => Err(e),
                    };
                    if let Err(e) = result {
                        warn!("SSH session error for {peer_addr}: {e:?}");
                    }
                    // Anchored by spec [QUAL-006]. Ensure all session handles are removed from the registry on abrupt disconnect.
                    let mut channels = session_channels.lock();
                    for (_, sid) in channels.drain() {
                        info!("Cleanup: Removing session {sid} from registry");
                        session_registry.remove_session(sid);
                    }
                });
            }
            crate::ratelimit::RateResult::Deny => {
                warn!("Rate limit exceeded for {peer_addr}");
            }
            crate::ratelimit::RateResult::Throttle(delay) => {
                warn!("Throttling {peer_addr} for {delay:?}");
                let russh_config_ref = ssh_config.clone();
                let handler = OxiServer::new(
                    config.clone(),
                    registry.clone(),
                    auth_keys.clone(),
                    rate_limiter.clone(),
                    peer_addr,
                    initial_document.clone(),
                    source_path.clone(),
                );
                let session_registry = registry.clone();
                let session_channels = handler.channels.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(delay).await;
                    // `run_stream` returns a RunningSession future that must be awaited to drive the connection.
                    let result = match russh::server::run_stream(russh_config_ref, stream, handler).await {
                        Ok(running) => running.await,
                        Err(e) => Err(e),
                    };
                    if let Err(e) = result {
                        warn!("SSH session error for {peer_addr}: {e:?}");
                    }
                    // Anchored by spec [QUAL-006]. Ensure all session handles are removed from the registry on abrupt disconnect.
                    let mut channels = session_channels.lock();
                    for (_, sid) in channels.drain() {
                        info!("Cleanup: Removing session {sid} from registry");
                        session_registry.remove_session(sid);
                    }
                });
            }
        }
    }
}
