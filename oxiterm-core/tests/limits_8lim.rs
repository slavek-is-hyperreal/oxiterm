//! Stage 8.Lim (D-44) in OxiUI: a page script is a shared-host program. It may ask for less than
//! the caps, never for more, never for unlimited fuel; a `limits` attribute on `<script>` raises
//! nothing. The operator's policy is the only thing that decides.
#![allow(clippy::doc_markdown, clippy::too_many_lines)]

use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use oxiterm_core::clock::FakeClock;
use oxiterm_core::event_loop::EventLoop;
use oxiterm_core::events::EventBus;
use oxiterm_core::loop_io::{LoopHandles, LoopHost, MemoryQueue};
use oxiterm_core::page_source::{MemPageSource, PageError, PageRef, PageSource};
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

/// Load a page with one script; returns (live instance?, last_error).
fn load(script: &str, script_attrs: &str) -> (bool, Option<String>) {
    let page = format!("<screen><script lang=\"oxs\" src=\"a.oxs\" {script_attrs} /><text>ok</text></screen>");
    let src: Arc<dyn PageSource> = Arc::new(Src(StdMutex::new(MemPageSource::with_dirs_and_assets(
        [("index.thtml", page.as_str())],
        std::iter::empty::<&str>(),
        [("a.oxs", script)],
    ))));
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(1, Arc::new(clock.clone())));
    *session.dims.write() = PtyDimensions::clamped(80, 24);
    let pr = src.resolve(None, "index.thtml", false).unwrap();
    let doc = match src.load(&pr, RenderMode::Tui) {
        Ok(d) => d,
        Err(e) => return (false, Some(e.to_string())),
    };
    let q = MemoryQueue::new(64);
    let handles = LoopHandles {
        state: Arc::clone(&session),
        events_in: Arc::new(Mutex::new(q.clone())),
        events_out: Arc::new(q),
        host: Arc::new(NoopHost),
    };
    let mut el = EventLoop::new(handles, Arc::new(EventBus::new()), Box::new(NullSink), src, doc);
    el.clock = Arc::new(clock);
    el.source_path = Some(pr.actual);
    el.base_source_path = Some(pr.base);
    el.prepare_session();
    (el.script.has_live_instance(), el.script.last_error().map(str::to_string))
}

fn script(attr: &str, body: &str) -> String {
    format!("import {{ Ui }} from \"host:ui\";\n\n{attr}\nexport function main(ui: Ui): void {{\n{body}\n}}\n")
}

const OK: &str = "  ui.set_i64(\"x\", 1i64);";
const SPIN: &str = "  let i: i64 = 0i64;\n  while (true) {\n    i = i +% 1i64;\n  }";

#[test]
fn a_page_script_without_a_request_is_unchanged() {
    let (live, err) = load(&script("", OK), "");
    assert!(live, "{err:?}");
    assert!(err.is_none());
}

#[test]
fn a_page_script_may_ask_for_less() {
    let (live, err) = load(&script("@limits(fuel: 100000, memory: 1)", OK), "");
    assert!(live, "{err:?}");
}

#[test]
fn a_page_script_asking_for_unlimited_fuel_is_refused() {
    let (live, err) = load(&script("@limits(fuel: \"unlimited\")", OK), "");
    assert!(!live);
    let e = err.expect("an error");
    assert!(e.contains("OXS-E0432") && e.contains("unlimited"), "{e}");
}

#[test]
fn a_page_script_asking_for_more_than_the_caps_is_refused() {
    for attr in ["@limits(fuel: 99999999)", "@limits(pump_fuel: 99999999999)", "@limits(memory: 64)", "@limits(fuel: 1125899906842624, memory: 4095)"] {
        let (live, err) = load(&script(attr, OK), "");
        assert!(!live, "{attr}");
        let e = err.expect("an error");
        assert!(e.contains("OXS-E0432") && e.contains("at most"), "{attr}: {e}");
    }
}

#[test]
fn a_limits_attribute_on_the_script_tag_raises_nothing() {
    // there is no tag-level request: the attribute is unknown, so the page does not load at all
    // (fail closed), and the script never runs with a bigger budget
    for attrs in ["limits=\"unlimited\"", "limits=\"fuel=unlimited\"", "fuel=\"unlimited\"", "limits=\"99999999999\""] {
        let (live, err) = load(&script("", SPIN), attrs);
        assert!(!live, "{attrs}");
        let e = err.expect("an error");
        assert!(e.contains("unknown attribute"), "{attrs}: {e}");
    }
    // and without the attribute a runaway page script runs out of its normal fuel
    let (live, err) = load(&script("", SPIN), "");
    assert!(!live);
    let e = err.expect("an error");
    assert!(e.contains("OutOfFuel") || e.contains("OXS-E0420"), "{e}");
}

#[test]
fn a_malformed_request_in_a_page_script_is_a_compile_error() {
    for attr in ["@limits(fuel: 0)", "@limits(fuel: \"unlimited\", pump_fuel: 5)", "@limits(wall: 5)"] {
        let (live, err) = load(&script(attr, OK), "");
        assert!(!live, "{attr}");
        assert!(err.is_some(), "{attr}");
    }
}

fn load_with_env(script: &str, env: oxiterm_core::script::PageScriptEnv) -> (bool, Option<String>, oxiterm_core::script::PageScriptController) {
    let page = "<screen><script lang=\"oxs\" src=\"a.oxs\" /><text>ok</text></screen>";
    let src: Arc<dyn PageSource> = Arc::new(Src(StdMutex::new(MemPageSource::with_dirs_and_assets(
        [("index.thtml", page)],
        std::iter::empty::<&str>(),
        [("a.oxs", script)],
    ))));
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(1, Arc::new(clock.clone())));
    *session.dims.write() = PtyDimensions::clamped(80, 24);
    let pr = src.resolve(None, "index.thtml", false).unwrap();
    let doc = src.load(&pr, RenderMode::Tui).unwrap();
    let q = MemoryQueue::new(64);
    let handles = LoopHandles {
        state: Arc::clone(&session),
        events_in: Arc::new(Mutex::new(q.clone())),
        events_out: Arc::new(q),
        host: Arc::new(NoopHost),
    };
    let mut el = EventLoop::new(handles, Arc::new(EventBus::new()), Box::new(NullSink), src, doc);
    el.clock = Arc::new(clock);
    el.source_path = Some(pr.actual);
    el.base_source_path = Some(pr.base);
    el.script.set_env(env);
    el.prepare_session();
    (el.script.has_live_instance(), el.script.last_error().map(str::to_string), el.script)
}

#[test]
fn page_script_module_limit_defaults_to_8mib_and_is_configurable() {
    use oxiterm_core::script::{parse_max_module_bytes_env, PageScriptEnv, DEFAULT_PAGE_MAX_MODULE_BYTES};

    assert_eq!(DEFAULT_PAGE_MAX_MODULE_BYTES, 8 << 20);
    assert_eq!(PageScriptEnv::default().max_module_bytes, Some(8 << 20));
    assert_eq!(parse_max_module_bytes_env("off"), Some(None));
    assert_eq!(parse_max_module_bytes_env("0"), Some(None));
    assert_eq!(parse_max_module_bytes_env("12"), Some(Some(12 << 20)));
    assert_eq!(parse_max_module_bytes_env(""), None);

    // Lowering the cap below the compiled size triggers OXS-E0409 naming the host & switches.
    let (live, err, ctrl) = load_with_env(
        &script("", OK),
        PageScriptEnv {
            max_module_bytes: Some(1024),
            ..Default::default()
        },
    );
    assert!(!live);
    assert_eq!(ctrl.effective_max_module_bytes(), Some(1024));
    let e = err.expect("expected OXS-E0409");
    assert!(e.contains("OXS-E0409") && e.contains("OxiUI page script") && e.contains("OXITERM_MAX_SCRIPT_MIB"), "{e}");

    // Turning the limit off (`None`) accepts the script again.
    let (live_off, err_off, ctrl_off) = load_with_env(
        &script("", OK),
        PageScriptEnv {
            max_module_bytes: None,
            ..Default::default()
        },
    );
    assert!(live_off, "{err_off:?}");
    assert_eq!(ctrl_off.effective_max_module_bytes(), None);
}
