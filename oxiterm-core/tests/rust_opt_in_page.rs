//! 8.N slice 2: a page script may link `rust:` crates only when its own `<script lang="oxs" rust="...">`
//! names them (R2-02); the operator can forbid it; the same inline source under another policy is no cache hit.

use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use oxiterm_core::clock::FakeClock;
use oxiterm_core::event_loop::EventLoop;
use oxiterm_core::events::EventBus;
use oxiterm_core::loop_io::{LoopHandles, LoopHost, MemoryQueue};
use oxiterm_core::page_source::{MemPageSource, PageError, PageRef, PageSource};
use oxiterm_core::script::PageScriptEnv;
use oxiterm_core::session_state::{PtyDimensions, SessionState};
use oxiterm_proto::style::RenderMode;
use oxiterm_renderer::{CellBuffer, FrameSink, THTMLDocument};
use parking_lot::Mutex;

struct NoopHost;
impl LoopHost for NoopHost {
    fn touch_activity(&self) {}
    fn idle_for(&self) -> Duration {
        Duration::ZERO
    }
    fn loop_exited(&self) {}
}
struct NullSink;
impl FrameSink for NullSink {
    fn send_frame(&mut self, _b: &CellBuffer, _k: &CellBuffer) -> anyhow::Result<bool> {
        Ok(true)
    }
}
struct Src(StdMutex<MemPageSource>);
impl PageSource for Src {
    fn resolve(&self, base: Option<&PageRef>, target: &str, mobile: bool) -> Result<PageRef, PageError> {
        self.0.lock().unwrap().resolve(base, target, mobile)
    }
    fn load(&self, page: &PageRef, mode: RenderMode) -> Result<THTMLDocument, PageError> {
        self.0.lock().unwrap().load(page, mode)
    }
    fn page_at(&self, location: &Path) -> PageRef {
        self.0.lock().unwrap().page_at(location)
    }
    fn load_text_asset(&self, page: &PageRef, target: &str) -> Result<String, PageError> {
        self.0.lock().unwrap().load_text_asset(page, target)
    }
}

const OXS: &str = "import { Log } from \"host:log\";\nimport { isMatch } from \"rust:regex\";\nexport function main(log: Log): void {\n  const r = isMatch(\"^a+$\", \"aaa\");\n  switch (r.kind) {\n    case \"ok\":\n      log.write(2, `${r.value}`);\n    case \"err\":\n      log.write(2, r.error);\n  }\n}\n";

/// The page's error after loading `<script lang="oxs" {attrs}>` with OXS, under `env`.
fn load(attrs: &str, env: PageScriptEnv) -> Option<String> {
    load_src(attrs, OXS, env)
}

fn load_src(attrs: &str, oxs: &str, env: PageScriptEnv) -> Option<String> {
    let thtml = format!("<screen><script lang=\"oxs\" caps=\"log\" {attrs}>\n{oxs}</script><text>x</text></screen>");
    let src = Arc::new(Src(StdMutex::new(MemPageSource::with_dirs_and_assets([("p.thtml", thtml.as_str())], std::iter::empty::<&str>(), std::iter::empty::<(&str, &str)>()))));
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(1, Arc::new(clock.clone())));
    *session.dims.write() = PtyDimensions::clamped(80, 24);
    let p = src.resolve(None, "p.thtml", false).unwrap();
    let doc = src.load(&p, RenderMode::Tui).unwrap();
    let q = MemoryQueue::new(64);
    let handles = LoopHandles { state: session, events_in: Arc::new(Mutex::new(q.clone())), events_out: Arc::new(q), host: Arc::new(NoopHost) };
    let mut el = EventLoop::new(handles, Arc::new(EventBus::new()), Box::new(NullSink), src, doc);
    el.clock = Arc::new(clock);
    el.source_path = Some(p.actual);
    el.base_source_path = Some(p.base);
    el.script.set_env(env);
    el.prepare_session();
    el.script.last_error().map(str::to_string)
}

#[test]
fn page_without_the_attribute_is_refused() {
    let e = load("", PageScriptEnv::default()).expect("refused");
    assert!(e.contains("OXS-E0412") && e.contains("rust:regex"), "{e}");
}

/// Honoured only when the bridge is linked into this build (`rust-bridge`, on in `oxiterm-server`).
#[test]
#[cfg(feature = "rust-bridge")]
fn page_with_the_attribute_is_honoured_and_a_different_crate_is_not() {
    // the order matters for the cache: opted in first, then the same source without opt-in
    assert_eq!(load("rust=\"regex\"", PageScriptEnv::default()), None);
    let e = load("", PageScriptEnv::default()).expect("no cache hit across policies");
    assert!(e.contains("OXS-E0412"), "{e}");
    let e = load("rust=\"json\"", PageScriptEnv::default()).expect("another crate");
    assert!(e.contains("OXS-E0412"), "{e}");
}

/// Without the feature the explicit opt-in is honoured by the checker but cannot be linked: a deterministic E0604.
#[test]
#[cfg(not(feature = "rust-bridge"))]
fn without_the_bridge_feature_an_opted_in_page_says_it_cannot_link() {
    let e = load("rust=\"regex\"", PageScriptEnv::default()).expect("cannot link");
    assert!(e.contains("OXS-E0604") && e.contains("cannot link Rust crates"), "{e}");
    assert!(!e.contains("OXS-E0412"), "{e}");
}

#[test]
fn operator_forbid_wins_over_the_page() {
    let env = PageScriptEnv { forbid_rust: true, ..Default::default() };
    let e = load("rust=\"regex\"", env).expect("forbidden");
    assert!(e.contains("OXS-E0412") && e.contains("operator"), "{e}");
}

/// The attribute inside the untrusted script text is no opt-in on a page.
#[test]
fn the_source_cannot_grant_itself() {
    let src = OXS.replace("export function main", "@rust(\"regex\")\nexport function main");
    let e = load_src("", &src, PageScriptEnv::default()).expect("refused");
    assert!(e.contains("OXS-E0412"), "{e}");
    let e = load_src("rust=\"json\"", &src, PageScriptEnv::default()).expect("refused");
    assert!(e.contains("OXS-E0412"), "{e}");
}
