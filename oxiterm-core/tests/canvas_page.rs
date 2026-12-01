//! 8.Draw: a page script draws on the page's `<canvas>` (`host:canvas@1`): the controller sizes the
//! surface from the element, runs `main`, delivers `on_frame` at about 30 per second with a frame
//! counter, publishes the pixels for the renderer under the session scope, and keeps sessions apart.
//! Adversarial: draw floods, NaN, huge coordinates, text injection, a second canvas.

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

struct Rig {
    el: EventLoop,
    clock: FakeClock,
    id: u32,
    now: u64,
}

fn page(canvas_attrs: &str) -> String {
    format!(r#"<screen><script lang="oxs" src="p.oxs" caps="canvas" /><canvas {canvas_attrs} alt="x" style="width: 8; height: 4;" /></screen>"#)
}

fn rig(id: u32, thtml: &str, oxs: &str) -> Rig {
    let src = Arc::new(Src { inner: StdMutex::new(MemPageSource::with_dirs_and_assets([("p.thtml", thtml)], std::iter::empty::<&str>(), [("p.oxs", oxs)])) });
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(id as _, Arc::new(clock.clone())));
    *session.dims.write() = PtyDimensions::clamped(80, 24);
    let p = src.resolve(None, "p.thtml", false).unwrap();
    let doc = src.load(&p, RenderMode::Tui).unwrap();
    let q = MemoryQueue::new(64);
    let handles = LoopHandles { state: Arc::clone(&session), events_in: Arc::new(Mutex::new(q.clone())), events_out: Arc::new(q), host: Arc::new(NoopHost) };
    let mut el = EventLoop::new(handles, Arc::new(EventBus::new()), Box::new(NullSink), src, doc);
    el.clock = Arc::new(clock.clone());
    el.source_path = Some(p.actual);
    el.base_source_path = Some(p.base);
    el.prepare_session();
    Rig { el, clock, id, now: 0 }
}

impl Rig {
    fn tick(&mut self, ms: u64) {
        self.now += ms;
        let t = MonoTime::from_duration(Duration::from_millis(self.now));
        self.clock.set(t);
        self.el.tick(t);
    }
    fn px(&self, x: u32, y: u32) -> Option<[u8; 3]> {
        let f = CanvasFrames::get().frame(u64::from(self.id))?;
        let i = ((y * f.w + x) * 4) as usize;
        Some([f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]])
    }
    fn err(&self) -> Option<String> {
        self.el.script.last_error().map(str::to_string)
    }
}

const STILL: &str = r#"import { Canvas } from "host:canvas";
export function main(c: Canvas): void {
  c.clear(c.rgb(1, 2, 3));
  c.rect(2, 2, 4, 4, c.rgb(200, 100, 50), true);
}
"#;

const MOVING: &str = r#"import { Canvas } from "host:canvas";
class Dot {
  c: Canvas;
  constructor(c: Canvas) { this.c = c; }
  draw(frame: i64): void {
    this.c.clear(0);
    this.c.rect((frame * 2) as f64, 1, 2, 2, 0xFFFFFF, true);
  }
}
export function main(c: Canvas): void {
  const d = new Dot(c);
  d.draw(0i64);
  c.on_frame((frame: i64) => { d.draw(frame + 1i64); });
}
"#;

#[test]
fn main_draws_and_the_size_comes_from_the_element() {
    let r = rig(8_201, &page(r#"width="16" height="12""#), STILL);
    assert_eq!(r.err(), None);
    let f = CanvasFrames::get().frame(8_201).expect("frame published on load");
    assert_eq!((f.w, f.h), (16, 12));
    assert_eq!(r.px(0, 0), Some([1, 2, 3]));
    assert_eq!(r.px(3, 3), Some([200, 100, 50]));
    assert_eq!(r.px(6, 6), Some([1, 2, 3]));
}

#[test]
fn frames_advance_with_a_frame_counter_not_the_time() {
    let mut r = rig(8_202, &page(r#"width="64" height="8""#), MOVING);
    assert_eq!(r.err(), None);
    assert_eq!(r.px(0, 1), Some([255, 255, 255]));
    for _ in 0..10 {
        r.tick(33);
    }
    assert_eq!(r.err(), None);
    let moved = (0..64).find(|x| r.px(*x, 1) == Some([255, 255, 255])).expect("a dot is on the canvas");
    assert!(moved > 0 && moved % 2 == 0, "dot at {moved}: it moved in whole 2 px steps");
    // the dot is where the frame counter says: x = 2 * frames delivered
    let frames = moved / 2;
    assert!((5..=12).contains(&frames), "about one frame per 33 ms tick, got {frames}");
}

#[test]
fn sessions_do_not_share_a_canvas() {
    let a = rig(8_203, &page(r#"width="8" height="8""#), STILL);
    let b = rig(
        8_204,
        &page(r#"width="8" height="8""#),
        "import { Canvas } from \"host:canvas\";\nexport function main(c: Canvas): void { c.clear(c.rgb(9, 9, 9)); }\n",
    );
    assert_eq!(a.px(0, 0), Some([1, 2, 3]));
    assert_eq!(b.px(0, 0), Some([9, 9, 9]));
}

#[test]
fn draw_floods_end_by_budget_or_fuel_and_never_hang() {
    let src = r#"import { Canvas } from "host:canvas";
export function main(c: Canvas): void {
  for (let i = 0; i < 2000000; i++) {
    c.rect(0, 0, 100000, 100000, 0xFF0000, true);
  }
}
"#;
    let r = rig(8_205, &page(r#"width="64" height="64""#), src);
    // reaching this line at all means no hang; the page reports the fuel stop or drops the calls
    assert!(r.err().is_some() || CanvasFrames::get().frame(8_205).is_some());
}

#[test]
fn nan_huge_coordinates_and_hostile_text_only_draw_pixels() {
    let src = r#"import { Canvas } from "host:canvas";
export function main(c: Canvas): void {
  const nan = 0.0 / 0.0;
  c.pixel(nan, nan, 0xFFFFFF);
  c.line(-1e300, 1e300, nan, 1.0, 0xFFFFFF);
  c.circle(1e300, 1e300, 1e300, 0xFFFFFF, true);
  c.text(1.0, 1.0, "\u{1b}[2J\u{1b}]0;x\u{7}", 0x00FF00, 1);
  c.text(1e30, 1e30, "far", 0xFFFFFF, 8);
  c.rect(1e300, 1e300, 1e300, 1e300, 0xFFFFFF, true);
}
"#;
    let r = rig(8_206, &page(r#"width="64" height="32""#), src);
    assert_eq!(r.err(), None);
    assert!(CanvasFrames::get().frame(8_206).is_some());
}

#[test]
fn a_page_without_the_canvas_cap_is_refused() {
    let thtml = r#"<screen><script lang="oxs" src="p.oxs" caps="ui" /><canvas width="8" height="8" alt="x" style="width: 8; height: 4;" /></screen>"#;
    let r = rig(8_207, thtml, STILL);
    assert!(r.err().unwrap().contains("OXS-E0400"), "{:?}", r.err());
}

#[test]
fn page_and_oxiscript_canvas_size_rules_agree() {
    for (w, h) in [(0u32, 0u32), (1, 1), (160, 100), (640, 640), (99_999, 3), (3, 99_999), (641, 481), (500, 700)] {
        assert_eq!(oxiterm_proto::dom::canvas_px(Some(w), Some(h)), oxiscript_canvas::clamp_size(w, h), "{w}x{h}");
    }
}
