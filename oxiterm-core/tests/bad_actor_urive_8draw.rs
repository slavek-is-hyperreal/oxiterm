//! BAD ACTOR round of stages 8.Draw and U.Rive (OxiUI core side). Every finding test here failed
//! before its fix; see `docs/stages/8.Draw/bad-actor.md`.

#![allow(clippy::doc_markdown)]

use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use oxiterm_core::clock::{FakeClock, MonoTime};
use oxiterm_core::event_loop::EventLoop;
use oxiterm_core::events::EventBus;
use oxiterm_core::loop_io::{LoopHandles, LoopHost, MemoryQueue};
use oxiterm_core::page_source::{MemPageSource, PageError, PageRef, PageSource};
use oxiterm_core::session_state::{PtyDimensions, SessionState};
use oxiterm_proto::style::RenderMode;
use oxiterm_renderer::render::canvas::CanvasFrames;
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
    fn send_frame(&mut self, _buf: &CellBuffer, _back: &CellBuffer) -> anyhow::Result<bool> {
        Ok(true)
    }
}

struct Src {
    inner: StdMutex<MemPageSource>,
}

impl PageSource for Src {
    fn resolve(&self, base: Option<&PageRef>, target: &str, mobile: bool) -> Result<PageRef, PageError> {
        self.inner.lock().unwrap().resolve(base, target, mobile)
    }
    fn load(&self, page: &PageRef, mode: RenderMode) -> Result<THTMLDocument, PageError> {
        self.inner.lock().unwrap().load(page, mode)
    }
    fn page_at(&self, location: &Path) -> PageRef {
        self.inner.lock().unwrap().page_at(location)
    }
    fn load_text_asset(&self, page: &PageRef, target: &str) -> Result<String, PageError> {
        self.inner.lock().unwrap().load_text_asset(page, target)
    }
}

fn src(pages: &[(&str, &str)], scripts: &[(&str, &str)]) -> Src {
    Src {
        inner: StdMutex::new(MemPageSource::with_dirs_and_assets(
            pages.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>(),
            std::iter::empty::<&str>(),
            scripts.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>(),
        )),
    }
}

fn canvas_page(script: &str) -> String {
    format!(r#"<screen><script lang="oxs" src="{script}" caps="canvas" /><canvas width="16" height="12" alt="x" style="width: 8; height: 4;" /></screen>"#)
}

fn rig(id: u32, s: Src, page: &str) -> (EventLoop, Arc<Src>) {
    let s = Arc::new(s);
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(id as _, Arc::new(clock.clone())));
    *session.dims.write() = PtyDimensions::clamped(80, 24);
    let p = s.resolve(None, page, false).unwrap();
    let doc = s.load(&p, RenderMode::Tui).unwrap();
    let q = MemoryQueue::new(64);
    let handles = LoopHandles { state: Arc::clone(&session), events_in: Arc::new(Mutex::new(q.clone())), events_out: Arc::new(q), host: Arc::new(NoopHost) };
    let mut el = EventLoop::new(handles, Arc::new(EventBus::new()), Box::new(NullSink), s.clone(), doc);
    el.clock = Arc::new(clock.clone());
    el.source_path = Some(p.actual);
    el.base_source_path = Some(p.base);
    el.prepare_session();
    el.tick(MonoTime::from_duration(Duration::from_millis(1)));
    (el, s)
}

fn px(id: u32, x: u32, y: u32) -> [u8; 3] {
    match CanvasFrames::get().frame(u64::from(id)) {
        Some(f) => {
            let i = ((y * f.w + x) * 4) as usize;
            [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
        }
        None => [0, 0, 0],
    }
}

const SECRET: &str = r#"import { Canvas } from "host:canvas";
export function main(c: Canvas): void {
  c.clear(c.rgb(200, 10, 10));
  c.text(0, 0, "PIN 4711", c.rgb(255, 255, 255), 1);
}
"#;

const BLANK: &str = r#"import { Canvas } from "host:canvas";
export function main(c: Canvas): void { }
"#;

/// D-02 (core side): the canvas belongs to the page. Navigating from a page that drew something to
/// another page with a canvas of the same size showed the first page's picture there until the new
/// page drew over it (or forever, if it never draws). A reload of the same page keeps its picture
/// (`a_still_picture_survives_a_reload...` in `canvas_page.rs`).
#[test]
fn d02_another_page_never_shows_the_previous_pages_picture() {
    let s = src(&[("a.thtml", &canvas_page("a.oxs")), ("b.thtml", &canvas_page("b.oxs"))], &[("a.oxs", SECRET), ("b.oxs", BLANK)]);
    let (mut el, s) = rig(8_301, s, "a.thtml");
    assert_eq!(el.script.last_error(), None);
    assert_eq!(px(8_301, 15, 11), [200, 10, 10], "page a drew");
    let pb = s.resolve(None, "b.thtml", false).unwrap();
    let mut doc = s.load(&pb, RenderMode::Tui).unwrap();
    {
        let st = el.session.clone();
        let mut state = st.state.write();
        el.script.load_for_doc("b.thtml", Some(&pb), &*s, &mut doc, &mut state, 50);
    }
    el.tick(MonoTime::from_duration(Duration::from_millis(60)));
    assert_eq!(el.script.last_error(), None);
    assert_eq!(px(8_301, 15, 11), [0, 0, 0], "page b must not show page a's picture");
}

/// D-03: "at most one <canvas> per page" was checked at parse time only. A `<canvas>` inside a
/// `<for each>` template is cloned once per list item at run time; every clone is drawn with a full
/// downsample of the session canvas on every render. The template expansion refuses it now.
#[test]
fn d03_a_canvas_cannot_be_repeated_by_a_for_template() {
    let mut doc = oxiterm_renderer::parser::THTMLParser::parse(
        r#"<screen><for each="xs"><canvas width="640" height="480" style="width: 2; height: 1;" /></for></screen>"#,
    )
    .expect("one canvas in the source parses");
    let for_id = doc.arena.iter().find(|(_, n)| n.tag == oxiterm_proto::dom::NodeTag::For).map(|(id, _)| id).unwrap();
    let mut cache = std::collections::HashMap::new();
    let list: Vec<String> = (0..500).map(|i| i.to_string()).collect();
    let r = oxiterm_core::expand::expand_for_node(&mut doc, for_id, &list, &mut cache);
    let canvases = doc.arena.iter().filter(|(_, n)| n.attrs.src.as_deref() == Some(oxiterm_proto::dom::CANVAS_SRC)).count();
    assert!(r.is_err() && canvases <= 1, "a <for> template cloned the canvas {canvases} times");
}

/// D-10 (lead item 1): 8.Draw had widened the default capability set of a page script without a
/// `caps` attribute to `ui`, `log` and `canvas`. Capabilities are asked for, never taken: the default
/// is `ui` + `log` again and a page that draws names `canvas`.
#[test]
fn d10_canvas_is_not_in_the_default_capabilities() {
    let page = r#"<screen><script lang="oxs" src="p.oxs" /><canvas width="16" height="12" alt="x" style="width: 8; height: 4;" /></screen>"#;
    let (el, _) = rig(8_303, src(&[("p.thtml", page)], &[("p.oxs", SECRET)]), "p.thtml");
    let err = el.script.last_error().map(str::to_string).unwrap_or_default();
    assert!(err.contains("OXS-E0400") && err.contains("host:canvas"), "{err}");
}

/// D-11 (lead item 2): a second page script was reported as `OXS-E0000`, a code missing from the
/// append-only registry. It is `OXS-E0433` now, registered in `codes.txt`.
#[test]
fn d11_two_page_scripts_report_a_registered_code() {
    let page = r#"<screen><script lang="oxs" src="a.oxs" caps="canvas" /><script lang="oxs" src="b.oxs" caps="canvas" /><text>x</text></screen>"#;
    let (el, _) = rig(8_304, src(&[("p.thtml", page)], &[("a.oxs", BLANK), ("b.oxs", BLANK)]), "p.thtml");
    let err = el.script.last_error().map(str::to_string).unwrap_or_default();
    assert!(err.starts_with("OXS-E0433"), "{err}");
    let reg = include_str!("../../oxiscript/oxiscript-abi/registry/codes.txt");
    assert!(reg.contains("code OXS-E0433\n"), "the code is registered");
}
