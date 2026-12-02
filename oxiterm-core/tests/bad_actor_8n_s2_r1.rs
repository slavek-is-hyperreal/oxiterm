//! BAD ACTOR round 1 on 8.N slice 2 (`docs/stages/8.N/bad-actor-slice2.md`), page scripts. `n2_*` reproduce a
//! finding (they failed before its fix); `probe_*` are attacks that held.

#![cfg_attr(not(feature = "rust-bridge"), allow(unused_imports, dead_code))]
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

fn thtml(attrs: &str) -> String {
    format!("<screen><script lang=\"oxs\" caps=\"log\" {attrs}>\n{OXS}</script><text>x</text></screen>")
}

fn source(attrs: &str) -> Arc<Src> {
    let t = thtml(attrs);
    Arc::new(Src(StdMutex::new(MemPageSource::with_dirs_and_assets([("p.thtml", t.as_str())], std::iter::empty::<&str>(), std::iter::empty::<(&str, &str)>()))))
}

/// A session on `p.thtml` with `<script ... {attrs}>`, scripts loaded under `env`.
#[cfg(feature = "rust-bridge")]
fn session(attrs: &str, env: PageScriptEnv) -> EventLoop {
    let src = source(attrs);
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
    el
}

/// N2-02: the operator forbids linked crates while a page that links one is live; the next (hot) reload of the
/// same page reports the refusal, and before the fix kept the old, Rust-linked instance running.
#[test]
#[cfg(feature = "rust-bridge")]
fn n2_02_forbid_then_reload_drops_the_rust_instance() {
    let mut el = session("rust=\"regex\"", PageScriptEnv::default());
    assert_eq!(el.script.last_error(), None);
    assert!(el.script.has_live_instance(), "opted-in page runs");
    el.script.set_env(PageScriptEnv { forbid_rust: true, ..Default::default() });
    el.prepare_session();
    let e = el.script.last_error().expect("refused now");
    assert!(e.contains("OXS-E0412") && e.contains("operator"), "{e}");
    assert!(!el.script.has_live_instance(), "the instance that links regex must not keep running after the forbid");
}

/// The boundary of the N2-02 fix: without an operator forbid, a failed reload keeps the previous instance (the
/// designed hot-reload rule), even when it fails because the author removed the `rust` attribute.
#[test]
#[cfg(feature = "rust-bridge")]
fn probe_reload_failure_without_forbid_keeps_the_instance() {
    let mut el = session("rust=\"regex\"", PageScriptEnv::default());
    assert!(el.script.has_live_instance());
    // same page, same policy: the cached module is reused, the instance stays
    el.prepare_session();
    assert!(el.script.has_live_instance());
    assert_eq!(el.script.last_error(), None);
    // the author drops `rust="regex"`: the reload is refused with E0412, the running instance stays
    let src = source("");
    let p = src.resolve(None, "p.thtml", false).unwrap();
    el.doc = src.load(&p, RenderMode::Tui).unwrap();
    el.prepare_session();
    let e = el.script.last_error().expect("refused");
    assert!(e.contains("OXS-E0412") && !e.contains("operator"), "{e}");
    assert!(el.script.has_live_instance(), "an ordinary failed reload keeps the previous instance");
}

/// N2-03: crate names on the tag are validated like `oxi.toml` entries.
#[test]
fn n2_03_rust_attribute_entries_must_be_crate_names() {
    for bad in ["regex json", "re\u{0}gex", "regex;json", "*", "rust:", "re\"gex"] {
        let attr = format!("rust=\"{}\"", bad.replace('"', "&quot;"));
        let src = source(&attr);
        let p = src.resolve(None, "p.thtml", false).unwrap();
        assert!(src.load(&p, RenderMode::Tui).is_err(), "{bad:?} accepted");
    }
    for good in ["regex", " regex , json ", "rust:miniz", "", ","] {
        let src = source(&format!("rust=\"{good}\""));
        let p = src.resolve(None, "p.thtml", false).unwrap();
        assert!(src.load(&p, RenderMode::Tui).is_ok(), "{good:?} refused");
    }
}

/// Attribute name case and duplicates: the parser lower-cases names, the last duplicate wins. Neither grants more
/// than what the page author wrote; a wrong-case crate name is no opt-in.
#[test]
fn probe_attribute_case_and_duplicates() {
    for (attrs, ok) in [("RUST=\"Regex\"", false), ("rust=\"json\" rust=\"miniz\"", false)] {
        let src = source(attrs);
        let p = src.resolve(None, "p.thtml", false).unwrap();
        let doc = src.load(&p, RenderMode::Tui).unwrap_or_else(|e| panic!("{attrs}: {e:?}"));
        let tag = &doc.scripts()[0];
        assert_eq!(tag.rust.as_ref().is_some_and(|l| l.iter().any(|c| c == "regex")), ok, "{attrs}: {:?}", tag.rust);
    }
}
