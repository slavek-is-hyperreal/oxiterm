//! `--no-auth` over real SSH: the `none` method logs in without a password prompt, and normal
//! mode neither offers nor accepts it.
use std::sync::Arc;
use std::time::Duration;

use oxiterm_server::config::OxiTermConfig;
use oxiterm_server::ratelimit::RateLimiter;
use oxiterm_server::session::SessionRegistry;
use oxiterm_server::ssh::keys::AuthorizedKeys;
use oxiterm_server::ssh::server::OxiServer;

struct Client;
impl russh::client::Handler for Client {
    type Error = russh::Error;
    fn check_server_key(&mut self, _: &russh::keys::PublicKeyOrCertificate) -> impl std::future::Future<Output = Result<bool, Self::Error>> + Send {
        std::future::ready(Ok(true))
    }
}

async fn connect(no_auth: bool) -> russh::client::Handle<Client> {
    connect_with_registry(no_auth, 4).await.0
}

async fn connect_with_registry(no_auth: bool, max_sessions: usize) -> (russh::client::Handle<Client>, Arc<SessionRegistry>) {
    let mut config = OxiTermConfig::default();
    config.server.no_auth = no_auth;
    let mut sc = russh::server::Config {
        auth_rejection_time: Duration::from_millis(10),
        auth_rejection_time_initial: Some(Duration::from_millis(10)),
        methods: oxiterm_server::ssh::auth_methods(no_auth),
        ..Default::default()
    };
    sc.keys.push(
        russh::keys::PrivateKey::random(&mut russh::keys::key::safe_rng(), russh::keys::Algorithm::Ed25519).unwrap(),
    );
    let registry = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), max_sessions));
    let handler = OxiServer::new(
        config,
        registry.clone(),
        Arc::new(AuthorizedKeys { keys: Vec::new() }),
        Arc::new(RateLimiter::new(60)),
        "127.0.0.1:1".parse().unwrap(),
        None,
        None,
    );
    let (a, b) = tokio::io::duplex(65536);
    tokio::spawn(async move {
        if let Ok(s) = russh::server::run_stream(Arc::new(sc), a, handler).await {
            let _ = s.await;
        }
    });
    (russh::client::connect_stream(Arc::new(russh::client::Config::default()), b, Client).await.unwrap(), registry)
}

#[tokio::test]
async fn no_auth_accepts_none_method() {
    let mut c = connect(true).await;
    assert!(c.authenticate_none("guest").await.unwrap().success());
}

#[tokio::test]
async fn no_auth_still_accepts_any_password() {
    let mut c = connect(true).await;
    assert!(c.authenticate_password("guest", "").await.unwrap().success());
}

#[tokio::test]
async fn normal_mode_rejects_none_and_empty_password() {
    let mut c = connect(false).await;
    assert!(!c.authenticate_none("guest").await.unwrap().success());
    assert!(!c.authenticate_password("guest", "").await.unwrap().success());
}

#[test]
fn none_is_advertised_only_in_no_auth_mode() {
    assert!(oxiterm_server::ssh::auth_methods(true).contains(&russh::MethodKind::None));
    assert!(!oxiterm_server::ssh::auth_methods(false).contains(&russh::MethodKind::None));
}

/// BAD ACTOR U.Chart round, target C: a session opened with the `none` method is a guest, whatever
/// user name the client sends, and it counts against the session and channel limits.
#[tokio::test]
async fn a_none_session_is_a_guest_and_respects_the_session_limits() {
    let (mut c, reg) = connect_with_registry(true, 2).await;
    assert!(c.authenticate_none("root").await.unwrap().success());
    let ch = c.channel_open_session().await.unwrap();
    ch.request_pty(true, "xterm", 80, 24, 0, 0, &[]).await.unwrap();
    ch.request_shell(true).await.unwrap();
    let state = |key: &str| reg.sessions.read().values().next().and_then(|s| s.state.read().get(key).map(ToString::to_string));
    for _ in 0..200 {
        if state("_auth_method").is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(state("_auth_method").as_deref(), Some("Guest"), "never SshKey or SshPassword");
    assert_eq!(state("_username").as_deref(), Some("root"), "the name the client claims, for display only");
    let _second = c.channel_open_session().await.unwrap();
    assert!(c.channel_open_session().await.is_err(), "the registry limit holds for none sessions");
    assert_eq!(reg.sessions.read().len(), 2);
}

#[tokio::test]
async fn one_none_connection_holds_at_most_the_channel_limit() {
    let (mut c, reg) = connect_with_registry(true, 100).await;
    assert!(c.authenticate_none("guest").await.unwrap().success());
    let mut open = Vec::new();
    for _ in 0..oxiterm_server::ssh::server::MAX_CHANNELS_PER_CONNECTION {
        open.push(c.channel_open_session().await.unwrap());
    }
    assert!(c.channel_open_session().await.is_err());
    assert_eq!(reg.sessions.read().len(), open.len());
}

/// A rejected `none` in normal mode leaves nothing behind: no user, no session, no way to open a channel.
#[tokio::test]
async fn a_rejected_none_cannot_open_a_channel() {
    let (mut c, reg) = connect_with_registry(false, 4).await;
    for _ in 0..3 {
        assert!(!c.authenticate_none("root").await.unwrap().success());
    }
    let opened = tokio::time::timeout(Duration::from_secs(2), c.channel_open_session()).await;
    assert!(!matches!(opened, Ok(Ok(_))), "an unauthenticated channel was opened");
    assert!(reg.sessions.read().is_empty());
}
