//! U.ChatDemo in the local mode glue (`LocalSession`, no browser): the chat page starts with the
//! browser environment, its requests come out of `take_http`, replies go in through `http_event`.
#![cfg(feature = "local")]

use std::sync::Arc;

use oxiterm_core::script::PageScriptEnv;
use oxiterm_core::script_net::{HttpIn, HttpOut, MemoryStorage, StorageBackend};
use oxiterm_web::local::{LocalConfig, LocalSession};

const THTML: &str = include_str!("../../examples/demos/chat.thtml");
const OXS: &str = include_str!("../../examples/demos/chat.oxs");

fn session(env: PageScriptEnv) -> LocalSession {
    let cfg = LocalConfig { start_page: "demos/chat.thtml".into(), cols: 80, rows: 30, mobile: false, actions: false, app_token: String::new() };
    LocalSession::new_with_env(&cfg, vec![("demos/chat.thtml".into(), THTML.into())], Vec::new(), vec![("demos/chat.oxs".into(), OXS.into())], env, 0.0).unwrap()
}

#[test]
fn starts_with_the_browser_environment_and_without_it() {
    let env = PageScriptEnv {
        storage: Some(Arc::new(MemoryStorage::new()) as Arc<dyn StorageBackend>),
        http_allow: Some(vec!["https://generativelanguage.googleapis.com".into()]),
        ..Default::default()
    };
    let mut s = session(env);
    s.pump(1.0);
    assert_eq!(s.script_error(), None);
    assert!(s.take_http().is_empty());
    // no environment (what the thin / default path gives): still starts, no error banner
    let mut s = session(PageScriptEnv::default());
    s.pump(1.0);
    assert_eq!(s.script_error(), None);
    assert!(s.take_http().is_empty());
    assert!(!s.http_event(1.0 as u64, HttpIn::End));
    let _ = HttpOut::Cancel { id: 0 };
}

#[test]
fn loopback_mock_variant_used_by_the_browser_test_starts() {
    let thtml = THTML.replace("http-hosts=\"generativelanguage.googleapis.com\"", "http-hosts=\"http://127.0.0.1:4321\"");
    let oxs = OXS.replace("\"https://generativelanguage.googleapis.com\"", "\"http://127.0.0.1:4321\"");
    let cfg = LocalConfig { start_page: "chat.thtml".into(), cols: 80, rows: 30, mobile: false, actions: false, app_token: String::new() };
    let env = PageScriptEnv {
        storage: Some(Arc::new(MemoryStorage::new()) as Arc<dyn StorageBackend>),
        http_allow: Some(vec!["http://127.0.0.1:4321".into()]),
        http_loopback_test: true,
        http_limits: None,
        forbid_rust: false,
        ..Default::default()
    };
    let mut s = LocalSession::new_with_env(&cfg, vec![("chat.thtml".into(), thtml)], Vec::new(), vec![("chat.oxs".into(), oxs)], env, 0.0).unwrap();
    s.pump(1.0);
    assert_eq!(s.script_error(), None);
}
