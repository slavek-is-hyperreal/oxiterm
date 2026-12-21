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
    async fn check_server_key(&mut self, _: &russh::keys::PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

async fn connect(no_auth: bool) -> russh::client::Handle<Client> {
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
    let registry = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 4));
    let handler = OxiServer::new(
        config,
        registry,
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
    russh::client::connect_stream(Arc::new(russh::client::Config::default()), b, Client).await.unwrap()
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
