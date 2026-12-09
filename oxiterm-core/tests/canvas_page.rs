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
    let src = Arc::new(Src { inner: StdMutex::new(MemPageSource::with_dirs_and_assets([("p.thtml", thtml)], std::iter::empty::<&str>(), [("p.oxs", oxs), ("canvas-ball.oxs", oxs)])) });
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
    // The budget drops the calls (each call costs a full canvas and the frame allows 16 of them) and
    // the fuel ends the program: the page says so, and nothing hangs.
    let err = r.err().expect("2 million full-canvas rects cannot finish within the fuel");
    assert!(err.to_lowercase().contains("fuel") || err.contains("OXS-E04"), "{err}");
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

const BALL_OXS: &str = include_str!("../../examples/canvas-ball.oxs");
const BALL_THTML: &str = include_str!("../../examples/canvas-ball.thtml");
const SITE_BALL: &str = include_str!("../../sites/oxiscript/examples/ball.oxs");
const GOLDENS: &str = include_str!("../../oxiscript/oxiscript-playground/tests/golden_draw/goldens.txt");

fn golden(name: &str, frames: u32) -> u64 {
    let l = GOLDENS.lines().find(|l| l.starts_with(&format!("{name} {frames} "))).unwrap();
    u64::from_str_radix(l.rsplit(' ').next().unwrap(), 16).unwrap()
}

fn frame_hash(id: u32) -> u64 {
    let f = CanvasFrames::get().frame(u64::from(id)).unwrap();
    oxiscript_canvas::Canvas::from_rgba(f.w, f.h, f.rgba.clone()).unwrap().hash()
}

#[test]
fn the_demo_script_is_the_site_example() {
    assert_eq!(BALL_OXS, SITE_BALL, "examples/canvas-ball.oxs must stay a byte copy of sites/oxiscript/examples/ball.oxs");
}

#[test]
fn page_host_draws_the_same_pixels_as_the_playground_goldens() {
    // 320 x 200 like the playground: same program, same pixels (the playground hash is in goldens.txt)
    let mut r = rig(8_208, BALL_THTML, BALL_OXS);
    assert_eq!(r.err(), None);
    assert_eq!(frame_hash(8_208), golden("ball", 0), "after main");
    // the page frame clock asks for one frame per 33 ms: after n ticks exactly n frames ran, so
    // the picture is the playground's frame n, bit for bit
    for _ in 0..40 {
        r.tick(33);
    }
    assert_eq!(r.err(), None);
    assert_eq!(frame_hash(8_208), golden("ball", 40), "frame 40 of the page host is frame 40 of the playground");
}

#[test]
fn a_still_picture_survives_a_reload_and_a_page_without_canvas_has_no_clock() {
    let mut r = rig(8_210, &page(r#"width="16" height="12""#), STILL);
    assert_eq!(r.px(3, 3), Some([200, 100, 50]));
    // reload the same page (hot reload / render-mode switch path): same size, the script runs again
    // and the picture is there either way; a size-only rebind must not blank it
    let src = r#"import { Canvas } from "host:canvas";
export function main(c: Canvas): void { }
"#;
    let s2 = Src { inner: StdMutex::new(MemPageSource::with_dirs_and_assets([("p.thtml", page(r#"width="16" height="12""#))], std::iter::empty::<&str>(), [("p.oxs", src.to_string())])) };
    let pr = s2.resolve(None, "p.thtml", false).unwrap();
    let mut doc = s2.load(&pr, RenderMode::Tui).unwrap();
    {
        let st = r.el.session.clone();
        let mut state = st.state.write();
        r.el.script.load_for_doc("p.thtml", Some(&pr), &s2, &mut doc, &mut *state, r.now as i64);
    }
    assert_eq!(r.err(), None);
    assert_eq!(r.px(3, 3), Some([200, 100, 50]), "a script that draws nothing keeps the old picture");
    // a page that has a script with on_frame but no <canvas> never wakes the loop for frames
    let mut n = rig(8_211, r#"<screen><script lang="oxs" src="p.oxs" caps="canvas" /><text>x</text></screen>"#, MOVING);
    assert_eq!(n.el.script.next_deadline_ms(), None);
    n.tick(100);
    assert_eq!(n.el.script.next_deadline_ms(), None);
}

#[test]
fn a_failed_reload_keeps_the_animation_running() {
    let mut r = rig(8_209, &page(r#"width="64" height="8""#), MOVING);
    for _ in 0..4 {
        r.tick(33);
    }
    let before = (0..64).find(|x| r.px(*x, 1) == Some([255, 255, 255])).unwrap();
    // reload the same page with a script whose main traps: the old instance must keep going
    let bad = Src {
        inner: StdMutex::new(MemPageSource::with_dirs_and_assets(
            [("p.thtml", page(r#"width="64" height="8""#))],
            std::iter::empty::<&str>(),
            [("p.oxs", "import { Canvas } from \"host:canvas\";\nexport function main(c: Canvas): void {\n  const a: i32[] = [1];\n  const i = a.length + 4;\n  c.clear(a[i]);\n}\n".to_string())],
        )),
    };
    let pr = bad.resolve(None, "p.thtml", false).unwrap();
    let mut doc = bad.load(&pr, RenderMode::Tui).unwrap();
    {
        let st = r.el.session.clone();
        let mut state = st.state.write();
        r.el.script.load_for_doc("p.thtml", Some(&pr), &bad, &mut doc, &mut *state, r.now as i64);
    }
    assert!(r.err().is_some(), "the new version's main trapped");
    for _ in 0..4 {
        r.tick(33);
    }
    let after = (0..64).find(|x| r.px(*x, 1) == Some([255, 255, 255])).unwrap_or(0);
    assert!(after > before, "frames keep advancing after a failed reload ({before} -> {after})");
}

/// The documented terminal downsampling, pinned: frame 40 of the bouncing ball reduced to the
/// 64 x 25 cell box (64 x 50 half-block pixels) by the integer box filter. The golden holds the
/// FNV-1a hash of the 64 x 50 RGB pixels and a viewable luminance sketch, one character per cell.
#[test]
fn terminal_downsampling_golden() {
    let mut r = rig(8_212, BALL_THTML, BALL_OXS);
    for _ in 0..40 {
        r.tick(33);
    }
    let (w, h, px) = oxiterm_renderer::render::canvas::cell_pixels(8_212, 64, 25, false).unwrap();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for p in &px {
        for b in p {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    let ramp = b" .:-=+*#%@";
    let mut text = format!("# ball@40 as 64x25 cells ({w}x{h} half-block pixels); fnv1a64 of the RGB bytes\nhash {hash:016x}\n");
    for row in 0..25usize {
        for col in 0..64usize {
            let a = px[(row * 2) * 64 + col];
            let b = px[(row * 2 + 1) * 64 + col];
            let l = (u32::from(a[0]) + u32::from(a[1]) + u32::from(a[2]) + u32::from(b[0]) + u32::from(b[1]) + u32::from(b[2])) / 6;
            text.push(ramp[(l * 9 / 255) as usize] as char);
        }
        text.push('\n');
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden_canvas/ball-40-64x25.txt");
    if std::env::var("OXI_BLESS").is_ok() {
        std::fs::write(&path, &text).unwrap();
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "terminal downsampling changed (OXI_BLESS=1 to accept)");
}

#[test]
fn oxiui_page_scripts_refuse_host_timer() {
    let src = "import { Timer } from \"host:timer\";\nexport function main(t: Timer): void {}\n";
    let err = rig(8_299, &page(r#"width="8" height="8""#), src)
        .err()
        .expect("OxiUI page scripts must refuse host:timer");
    assert!(err.contains("OXS-E0"), "{err}");
}
