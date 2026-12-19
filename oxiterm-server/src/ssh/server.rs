//! russh-based SSH session server implementation.
//!
//! Implements authentication hooks, PTY initialization, terminal dimensions tracking,
//! input stream forwarding, and cleanup procedures on channel closure.

use std::sync::Arc;
use std::collections::HashMap;
use std::path::PathBuf;
use russh::{server, server::{Session, Handler, ChannelOpenHandle, PublicKeyOffer, VerifiedPublicKey}, ChannelId, Channel};
use tracing::{info, warn};
use crate::session::{SessionRegistry, SessionId, THTMLDocument};
use crate::ssh::keys::AuthorizedKeys;

/// Session channels one SSH connection may hold at once.
pub const MAX_CHANNELS_PER_CONNECTION: usize = 4;

/// SSH Handler managing channel open, input loop coordination, and auth states.
#[derive(Clone)]
pub struct OxiServer {
    /// Global application configurations.
    pub config: crate::config::OxiTermConfig,
    /// Shared sessions registry.
    pub registry: Arc<SessionRegistry>,
    /// Authorized public keys list.
    pub auth_keys: Arc<AuthorizedKeys>,
    /// System rate limiter.
    pub rate_limiter: Arc<crate::ratelimit::RateLimiter>,
    /// Socket address of the connected client.
    pub peer_addr: std::net::SocketAddr,
    /// Map correlating SSH ChannelIds with internal OxiTerm SessionIds.
    pub channels: Arc<parking_lot::Mutex<HashMap<ChannelId, SessionId>>>,
    /// Initial THTML document.
    pub initial_document: Option<THTMLDocument>,
    /// Option source template file path to support hot reloads.
    pub source_path: Option<PathBuf>,
    /// Username captured at successful authentication.
    pub authenticated_user: Arc<parking_lot::Mutex<Option<String>>>,
    /// True if the session was authenticated via password (not public key).
    pub used_password: Arc<std::sync::atomic::AtomicBool>,
}

impl OxiServer {
    /// Creates a new connection-specific OxiServer handler.
    ///
    /// Instantiates fresh, isolated Arcs for authentication tracking (C1).
    pub fn new(
        config: crate::config::OxiTermConfig,
        registry: Arc<SessionRegistry>,
        auth_keys: Arc<AuthorizedKeys>,
        rate_limiter: Arc<crate::ratelimit::RateLimiter>,
        peer_addr: std::net::SocketAddr,
        initial_document: Option<THTMLDocument>,
        source_path: Option<PathBuf>,
    ) -> Self {
        Self {
            config,
            registry,
            auth_keys,
            rate_limiter,
            peer_addr,
            channels: Arc::new(parking_lot::Mutex::new(HashMap::new())),
            initial_document,
            source_path,
            authenticated_user: Arc::new(parking_lot::Mutex::new(None)),
            used_password: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }
}


impl Handler for OxiServer {
    type Error = anyhow::Error;

    async fn auth_publickey_offered(&mut self, user: &str, offer: PublicKeyOffer<'_>) -> Result<server::Auth, Self::Error> {
        // Pre-check: spare the signature round for keys that can never be authorized.
        if self.auth_keys.verify(offer.public_key) {
            Ok(server::Auth::Accept)
        } else {
            warn!("Rejected unauthorized key offer for user: {user}");
            Ok(server::Auth::reject())
        }
    }

    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<server::Auth, Self::Error> {
        let public_key = key.public_key;
        info!("Auth attempt for user: {user} with key: {public_key:?}");
        if self.auth_keys.verify(public_key) {
            *self.authenticated_user.lock() = Some(user.to_string());
            Ok(server::Auth::Accept)
        } else {
            warn!("Rejected unauthorized key for user: {user}");
            Ok(server::Auth::reject())
        }
    }

    /// The SSH `none` method: accepted only in `--no-auth` mode, so OpenSSH logs in without
    /// a password prompt. In normal mode `none` stays rejected (and is not even advertised,
    /// see `ssh::auth_methods`).
    async fn auth_none(&mut self, user: &str) -> Result<server::Auth, Self::Error> {
        if self.config.server.no_auth {
            warn!("NO-AUTH MODE: accepting user {user} without credentials");
            *self.authenticated_user.lock() = Some(user.to_string());
            return Ok(server::Auth::Accept);
        }
        Ok(server::Auth::reject())
    }

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<russh::server::Auth, Self::Error> {
        if self.config.server.no_auth {
            warn!("╔══════════════════════════════════════════════════╗");
            warn!("║  ⚠️  NO-AUTH MODE: accepting without credentials  ║");
            warn!("║  NEVER USE THIS IN PRODUCTION ENVIRONMENTS!      ║");
            warn!("╚══════════════════════════════════════════════════╝");
            *self.authenticated_user.lock() = Some(_user.to_string());
            return Ok(russh::server::Auth::Accept);
        }

        if let Some(ref required_password) = self.config.server.password {
            use subtle::ConstantTimeEq;
            let password_bytes = password.as_bytes();
            let required_bytes = required_password.as_bytes();
            let len_match = password_bytes.len() == required_bytes.len();
            let (to_compare_a, to_compare_b) = if len_match {
                (password_bytes, required_bytes)
            } else {
                (required_bytes, required_bytes)
            };
            let match_bytes = to_compare_a.ct_eq(to_compare_b).unwrap_u8() == 1;
            if !password.is_empty() && len_match && match_bytes {
                *self.authenticated_user.lock() = Some(_user.to_string());
                self.used_password.store(true, std::sync::atomic::Ordering::SeqCst);
                return Ok(russh::server::Auth::Accept);
            }
        }
        
        warn!("Auth rejected for {} (unauthorized or missing password)", self.peer_addr);
        Ok(russh::server::Auth::reject())
    }

    async fn channel_open_session(&mut self, channel: Channel<russh::server::Msg>, reply: ChannelOpenHandle, _session: &mut Session) -> Result<(), Self::Error> {
        info!("Opening session on channel: {}", channel.id());
        
        // Rate limit checks are delegated to the TCP connection listener layer to reject overloads early.
        // One connection holds at most MAX_CHANNELS_PER_CONNECTION sessions, so a single client
        // cannot fill the registry over one TCP connection.
        if self.channels.lock().len() >= MAX_CHANNELS_PER_CONNECTION {
            warn!("Rejecting SSH channel from {}: {} channels already open on this connection", self.peer_addr, MAX_CHANNELS_PER_CONNECTION);
            drop(reply);
            return Ok(());
        }
        if let Some(client_session) = self.registry.create_session() {
            client_session
                .terminal_profile
                .write()
                .resolve_archaic(None, None, self.config.server.archaic_policy);
            self.channels.lock().insert(channel.id(), client_session.id);
            reply.accept().await;
        } else {
            warn!("Rejecting SSH channel: session registry full");
            // Dropping the handle rejects the channel (AdministrativelyProhibited).
            drop(reply);
        }
        Ok(())
    }

    async fn env_request(
        &mut self,
        channel: ChannelId,
        variable_name: &str,
        variable_value: &str,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if variable_name == "COLORTERM" {
            let sid = self.channels.lock().get(&channel).copied();
            if let Some(sid) = sid {
                if let Some(session) = self.registry.sessions.read().get(&sid) {
                    session.terminal_profile.write().resolve_archaic(
                        None,
                        Some(variable_value),
                        self.config.server.archaic_policy,
                    );
                }
            }
        }
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        term: &str,
        width: u32,
        height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        info!("PTY request for channel {channel:?}: {width}x{height} (term: {})", term.escape_debug());
        let sid = self.channels.lock().get(&channel).copied();
        if let Some(sid) = sid {
            if let Some(session) = self.registry.sessions.read().get(&sid) {
                session.terminal_profile.write().resolve_archaic(
                    Some(term),
                    None,
                    self.config.server.archaic_policy,
                );
                // The client chooses these numbers: clamp them (65535x65535 aborts the process).
                let (cols, rows) = oxiterm_proto::input::wire::clamp_dims_u32(width, height);
                let new_dims = crate::session::PtyDimensions { cols, rows };
                *session.dims.write() = new_dims;
                { let now = session.clock.now(); session.resize_debouncer.write().push(new_dims, now); }
                let _ = session.raw_input_tx.send(crate::ssh::reactor::ReactorMessage::Resize(new_dims.cols, new_dims.rows));
            }
        }
        Ok(())
    }

    async fn shell_request(&mut self, channel: ChannelId, session: &mut Session) -> Result<(), Self::Error> {
        info!("Shell request on channel: {channel:?}");
        let sid = self.channels.lock().get(&channel).copied();
        let profile_for_neg = sid
            .and_then(|id| self.registry.sessions.read().get(&id).map(|s| s.terminal_profile.read().clone()))
            .unwrap_or_else(|| {
                let mut p = oxiterm_proto::style::TerminalProfile::default();
                p.resolve_archaic(None, None, self.config.server.archaic_policy);
                p
            });
        crate::ssh::negotiator::negotiate_capabilities_for(channel, session, &profile_for_neg)?;
        if let Some(sid) = sid {
            let client_session = self.registry.sessions.read().get(&sid).cloned();
            // One event loop (and its threads) per channel: a repeated shell request is ignored.
            let client_session = client_session.filter(|s| {
                let again = s.event_loop_running.swap(true, std::sync::atomic::Ordering::SeqCst);
                if again {
                    warn!("Ignoring a repeated shell request on channel {channel:?}");
                }
                !again
            });
            if let Some(client_session) = client_session {
                // Determine identity
                let identity = {
                    let user_lock = self.authenticated_user.lock();
                    let uname = user_lock.clone().unwrap_or_else(|| "unknown".to_string());
                    if self.config.server.no_auth {
                        crate::identity::UserIdentity::ssh_no_auth(&uname)
                    } else if self.used_password.load(std::sync::atomic::Ordering::SeqCst) {
                        crate::identity::UserIdentity::ssh_password(&uname)
                    } else {
                        crate::identity::UserIdentity::ssh_key(&uname)
                    }
                };
                client_session.attach_identity(identity);

                // Same app base dir as web sessions: the start page's directory. It scopes page
                // containment checks and app-relative navigation (`navigate` patches); without it
                // SSH sessions fell back to the process working directory.
                let mut app_base_dir: Option<std::path::PathBuf> = None;
                if let Some(ref path) = self.source_path {
                    if let Some(dir) = path.parent() {
                        let dir = if dir.as_os_str().is_empty() { std::path::Path::new(".") } else { dir };
                        *client_session.app_base_dir.write() = Some(dir.to_path_buf());
                        app_base_dir = Some(dir.to_path_buf());
                    }
                }

                let handle = session.handle();
                let (output_tx, mut output_rx) = crate::backpressure::BoundedFrameChannel::<Vec<u8>>::new(32);
                
                let event_bus = Arc::new(crate::events::EventBus::new());
                let dims = *client_session.dims.read();
                let doc = if let Some(ref path) = self.source_path {
                    match crate::loader::load_thtml_file(path) {
                        Ok(d) => d,
                        Err(e) => {
                            warn!("Failed to load document from source path {:?}: {}, falling back to initial_document", path, e);
                            if let Some(ref initial) = self.initial_document {
                                initial.clone()
                            } else {
                                crate::placeholder::build_placeholder_doc(dims.cols, dims.rows)
                            }
                        }
                    }
                } else if let Some(ref initial) = self.initial_document {
                    initial.clone()
                } else {
                    crate::placeholder::build_placeholder_doc(dims.cols, dims.rows)
                };

                client_session.dev_mode.store(self.config.server.dev_mode, std::sync::atomic::Ordering::SeqCst);
                let mut event_loop = client_session.new_event_loop(event_bus, output_tx, doc, self.config.server.a11y_mode);
                event_loop.source_path = self.source_path.clone();
                if let Some(dir) = app_base_dir {
                    event_loop.page_source = std::sync::Arc::new(crate::fs_page_source::FsPageSource::new(dir));
                }
                if let Some(ref url) = self.config.server.app_server_url {
                    event_loop.action_handler = Some(std::sync::Arc::new(crate::dispatcher::HttpActionHandler::new(url.clone())));
                }

                std::thread::spawn(move || {
                    event_loop.run();
                });
                
                tokio::spawn(async move {
                    while let Some(data) = output_rx.recv().await {
                        let _ = handle.data(channel, data).await;
                    }
                });
            }
        }
        Ok(())
    }

    async fn exec_request(&mut self, channel: ChannelId, data: &[u8], session: &mut Session) -> Result<(), Self::Error> {
        warn!("Blocking exec request on channel {channel:?}: {}", String::from_utf8_lossy(data));
        session.request_failure();
        Ok(())
    }

    async fn subsystem_request(&mut self, channel: ChannelId, name: &str, session: &mut Session) -> Result<(), Self::Error> {
        warn!("Blocking subsystem request on channel {channel:?}: {name}");
        session.request_failure();
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        channel: ChannelId,
        width: u32,
        height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        info!("Window change request for channel {channel:?}: {width}x{height}");
        let sid = self.channels.lock().get(&channel).copied();
        if let Some(sid) = sid {
            if let Some(session) = self.registry.sessions.read().get(&sid) {
                // The client chooses these numbers: clamp them (65535x65535 aborts the process).
                let (cols, rows) = oxiterm_proto::input::wire::clamp_dims_u32(width, height);
                let new_dims = crate::session::PtyDimensions { cols, rows };
                { let now = session.clock.now(); session.resize_debouncer.write().push(new_dims, now); }
                // Trigger a resize event through the reactor channel to dynamically adapt cell buffer layout grids.
                let _ = session.raw_input_tx.send(crate::ssh::reactor::ReactorMessage::Resize(new_dims.cols, new_dims.rows));
            }
        }
        Ok(())
    }

    async fn channel_close(
        &mut self,
        channel: ChannelId,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        info!("Channel {channel:?} closed");
        let sid = self.channels.lock().remove(&channel);
        if let Some(sid) = sid {
            info!("Removing session {sid} from registry");
            self.registry.remove_session(sid);
        }
        Ok(())
    }

    async fn data(&mut self, channel: ChannelId, data: &[u8], _session: &mut Session) -> Result<(), Self::Error> {
        let sid = self.channels.lock().get(&channel).copied();
        info!("SSH Data received on channel {:?}: len={}", channel, data.len());
        if let Some(sid) = sid {
            if let Some(session) = self.registry.sessions.read().get(&sid) {
                if let Err(e) = session.raw_input_tx.send(crate::ssh::reactor::ReactorMessage::Raw(data.to_vec())) {
                    warn!("Failed to send data to reactor for session {sid}: {e:?}");
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::OxiTermConfig;
    use crate::ssh::keys::AuthorizedKeys;
    use crate::ratelimit::RateLimiter;
    use std::net::SocketAddr;

    #[test]
    fn test_38_ssh_identity_arcs_isolated() {
        let config = OxiTermConfig::default();
        let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
        let auth_keys = Arc::new(AuthorizedKeys { keys: Vec::new() });
        let rate_limiter = Arc::new(RateLimiter::new(60));
        let addr: SocketAddr = "127.0.0.1:2222".parse().unwrap();

        let s1 = OxiServer::new(
            config.clone(),
            reg.clone(),
            auth_keys.clone(),
            rate_limiter.clone(),
            addr,
            None,
            None,
        );

        let s2 = OxiServer::new(
            config.clone(),
            reg.clone(),
            auth_keys.clone(),
            rate_limiter.clone(),
            addr,
            None,
            None,
        );

        *s1.authenticated_user.lock() = Some("user1".to_string());
        s1.used_password.store(true, std::sync::atomic::Ordering::SeqCst);

        assert_eq!(*s2.authenticated_user.lock(), None);
        assert_eq!(s2.used_password.load(std::sync::atomic::Ordering::SeqCst), false);
    }
}
