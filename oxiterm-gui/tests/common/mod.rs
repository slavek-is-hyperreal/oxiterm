//! Shared helpers: an in-process OxiTerm web server on a free high port, and polling helpers.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use oxiterm_gui::client::Client;
use oxiterm_renderer::render::display_list::DisplayList;

pub struct TestServer {
    pub port: u16,
}

pub fn examples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples")
}

/// A port nobody listens on, in the ephemeral range (never 8080, 8095, 2223, 8087 or the like).
fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let p = l.local_addr().unwrap().port();
    assert!(p > 20000, "unexpected low port {p}");
    p
}

/// Starts the web server (the same `start_web_server` the `oxiterm-cli serve` binary calls) for
/// `examples/<page>` on a background runtime that lives until the test process exits.
pub fn start_server(page: &str) -> TestServer {
    start_server_file(examples_dir().join(page))
}

/// Same for any THTML file on disk (its directory is the app base).
pub fn start_server_file(path: PathBuf) -> TestServer {
    // Guests are allowed by default; make it explicit so a stray environment cannot change it.
    std::env::set_var("OXITERM_ALLOW_GUEST", "true");
    std::env::remove_var("OXITERM_TRUSTED_PROXY");
    let doc = oxiterm_server::loader::load_thtml_file(&path).expect("load page");
    let port = free_port();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        rt.block_on(async move {
            let reg = Arc::new(oxiterm_server::session::SessionRegistry::new(
                Arc::new(prometheus::Registry::new()),
                20,
            ));
            let rl = Arc::new(oxiterm_server::ratelimit::RateLimiter::new(600));
            oxiterm_server::web::web_impl::start_web_server(
                "127.0.0.1".into(),
                port,
                reg,
                rl,
                Some(doc),
                Some(path),
            );
            tx.send(()).unwrap();
            std::future::pending::<()>().await;
        });
    });
    rx.recv().unwrap();
    // wait until it accepts
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(Instant::now() < deadline, "server did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    TestServer { port }
}

impl TestServer {
    pub fn url(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }
}

/// Pumps `client` until `cond` holds for the latest list.
pub fn wait_for(client: &mut Client, what: &str, timeout: Duration, cond: impl Fn(&DisplayList) -> bool) {
    let deadline = Instant::now() + timeout;
    loop {
        client.pump();
        if let Some(l) = client.list() {
            if cond(l) {
                return;
            }
        }
        assert!(client.closed().is_none(), "{what}: session closed: {:?}", client.closed());
        assert!(
            Instant::now() < deadline,
            "{what}: timed out; texts = {:?}",
            client.list().map(oxiterm_gui::client::texts)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
