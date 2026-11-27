#![allow(clippy::float_cmp, clippy::too_many_lines, clippy::doc_markdown, clippy::format_collect)]
//! BAD ACTOR for OxiUI stages U.Idle, U.Hover and 7.4 (touch, IME bridge, 0x38 text fields,
//! `page=` normalisation). Report: `docs/stages/7.4/bad-actor.md`.
//!
//! Convention (as in 7.6): a `#[ignore = "BAD ACTOR F-xx ..."]` test asserts the DESIRED
//! behaviour and fails today (`--ignored`); a `probe_*` test pins an attack that held and runs
//! in the normal gate. Heavy measurements are ignored in debug builds.
//!
//! `TMPDIR=/vectorlegis_ssd_pool/oxiterm/scratch/ba-oxiui cargo test --release -p oxiterm-server --test bad_actor_74`
//! (`-- --ignored` for the findings).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use oxiterm_core::event_loop::EventLoop;
use oxiterm_proto::input::{InputEvent, KeyEvent, KeyKind, KeyModifiers, MouseAction, MouseButton, MouseInput, PointerInput};
use oxiterm_proto::style::{AnsiColor, RenderMode};
use oxiterm_renderer::render::display_list::DisplayList;
use oxiterm_renderer::{CellBuffer, FrameSink, TextFieldRect};
use oxiterm_server::clock::MonoTime;
use oxiterm_server::session::{ClientSession, PtyDimensions, SessionRegistry};

const COLS: u16 = 80;
const ROWS: u16 = 24;

// ---------------------------------------------------------------------------------------------
// Harness: the real EventLoop driven through its step API, with a recording sink.
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Rec {
    frames: u64,
    lists: u64,
    back: Option<(Vec<oxiterm_renderer::render::buffer::Cell>, u16)>,
    list: Option<DisplayList>,
    aria: Option<String>,
    fields: Vec<Vec<TextFieldRect>>,
}

struct RecSink(Arc<Mutex<Rec>>);

impl FrameSink for RecSink {
    fn send_frame(&mut self, _front: &CellBuffer, back: &CellBuffer) -> anyhow::Result<bool> {
        let mut r = self.0.lock();
        r.frames += 1;
        r.back = Some((back.cells.clone(), back.width));
        Ok(true)
    }
    fn send_display_list(&mut self, list: &DisplayList) -> anyhow::Result<bool> {
        let mut r = self.0.lock();
        r.lists += 1;
        r.list = Some(list.clone());
        Ok(true)
    }
    fn send_a11y(&mut self, json: &[u8]) -> anyhow::Result<bool> {
        self.0.lock().aria = Some(String::from_utf8_lossy(json).into_owned());
        Ok(true)
    }
    fn send_text_fields(&mut self, fields: &[TextFieldRect]) -> anyhow::Result<bool> {
        self.0.lock().fields.push(fields.to_vec());
        Ok(true)
    }
}

struct Fx {
    el: EventLoop,
    s: Arc<ClientSession>,
    rec: Arc<Mutex<Rec>>,
    now: MonoTime,
}

fn session() -> Arc<ClientSession> {
    let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
    let s = reg.create_session().unwrap();
    std::mem::forget(reg);
    *s.dims.write() = PtyDimensions { cols: COLS, rows: ROWS };
    s
}

fn mk_with(thtml: &str, gui: bool, web: bool, state: &[(&str, &str)]) -> Fx {
    let s = session();
    s.display_list_client.store(gui, std::sync::atomic::Ordering::SeqCst);
    s.is_web_client.store(web, std::sync::atomic::Ordering::SeqCst);
    for (k, v) in state {
        s.state.write().set((*k).to_string(), oxiterm_server::state::StateValue::Str((*v).to_string()));
    }
    let mode = if gui { RenderMode::Gui } else { RenderMode::Tui };
    let doc = oxiterm_renderer::parser::thtml::THTMLParser::parse_with_mode(thtml, mode).unwrap();
    let (out, _rx) = oxiterm_server::backpressure::BoundedFrameChannel::new(10);
    let mut el = s.new_event_loop(Arc::new(oxiterm_server::events::EventBus::new()), out, doc, false);
    let rec = Arc::new(Mutex::new(Rec::default()));
    el.frame_sink = Box::new(RecSink(rec.clone()));
    el.prepare_session();
    let now = s.clock.now() + Duration::from_millis(100);
    el.tick(now);
    Fx { el, s, rec, now }
}

fn mk(thtml: &str, gui: bool) -> Fx {
    mk_with(thtml, gui, false, &[])
}

impl Fx {
    fn at(&mut self, ms: u64) -> MonoTime {
        self.now = self.now + Duration::from_millis(ms);
        self.now
    }
    fn feed(&mut self, ev: InputEvent) {
        let now = self.now;
        self.el.handle_event(ev, now);
    }
    /// What the real driver would do for `ms` with no further input: tick at every deadline.
    /// Returns the number of frames (cell or display list) rendered meanwhile.
    fn idle(&mut self, ms: u64) -> u64 {
        let before = self.frames();
        let end = self.now + Duration::from_millis(ms);
        let now = self.now;
        self.el.tick(now);
        while let Some(d) = self.el.next_deadline(self.now) {
            let d = if d <= self.now { self.now + Duration::from_millis(1) } else { d };
            if d > end {
                break;
            }
            self.now = d;
            let now = self.now;
            self.el.tick(now);
        }
        self.now = end;
        self.frames() - before
    }
    fn frames(&self) -> u64 {
        let r = self.rec.lock();
        r.frames + r.lists
    }
    /// Screen cell (0-based) of the centre-left of the node with class `class`.
    fn cell_of(&self, pred: impl Fn(&oxiterm_proto::dom::Node) -> bool) -> (u16, u16, oxiterm_proto::dom::NodeId) {
        let id = self.el.doc.arena.iter().find(|(_, n)| pred(n)).expect("node").0;
        let layout = self.el.layout_engine.last_layout.clone().unwrap();
        let (ox, oy) = layout.get_centering_offset(&self.el.doc, COLS, ROWS);
        let r = layout.nodes[&id].cells();
        (ox + r.x + 1, oy + r.y + 1, id)
    }
    fn bg_on_screen(&self, x: u16, y: u16) -> AnsiColor {
        let r = self.rec.lock();
        let b = r.back.as_ref().unwrap();
        b.0[usize::from(y) * usize::from(b.1) + usize::from(x)].bg
    }
}

fn mouse(col: u16, row: u16, button: MouseButton, action: MouseAction) -> InputEvent {
    InputEvent::MouseEvent(MouseInput { col, row, button, action, modifiers: KeyModifiers::default() })
}

fn pointer(x: f32, y: f32, button: MouseButton, action: MouseAction) -> InputEvent {
    InputEvent::PointerEvent(PointerInput { x, y, button, action, modifiers: KeyModifiers::default() })
}

fn key(c: char) -> InputEvent {
    InputEvent::KeyPress(KeyEvent { codepoint: c, kind: KeyKind::Press, modifiers: KeyModifiers::default() })
}

fn has_class(n: &oxiterm_proto::dom::Node, c: &str) -> bool {
    n.attrs.class.iter().any(|x| x == c)
}

const HOVER_PAGE: &str = r#"
    <style>
        .card { bg: #1e293b; width: 20; height: 3; }
        .card:hover { bg: #38bdf8; }
    </style>
    <box style="width: 40; height: 10; flex-direction: column;">
        <box class="card"><text>Hover me</text></box>
        <input bind-value="name" style="width: 20; height: 1;" />
    </box>
"#;

const DRAG_PAGE: &str = r#"
    <box style="width: 60; height: 20;">
        <box draggable="true" drag-state-x="wx" drag-state-y="wy"
             style="position: absolute; left: 10; top: 4; width: 12; height: 4;">
            <text>Drag</text>
        </box>
    </box>
"#;

const BASE_BG: AnsiColor = AnsiColor::TrueColor(0x1e, 0x29, 0x3b);
const HOVER_BG: AnsiColor = AnsiColor::TrueColor(0x38, 0xbd, 0xf8);

// ---------------------------------------------------------------------------------------------
// U.Hover x U.Idle: a hover change the INPUT bucket refused to paint is never painted.
// ---------------------------------------------------------------------------------------------

/// F-01. `update_hover` swaps the styles before the INPUT-bucket gate, so with an empty bucket
/// the leave (the honest client's off-grid move after a tap, or `mouseleave`) changes the DOM but
/// renders nothing, and nothing is owed: `next_deadline` is `None`, the loop sleeps, and the
/// client keeps showing `:hover` until some later input. Reachable by an honest client: the
/// bucket is 200 tokens (100/s); an IME paste or GBoard voice commit of 200+ characters (7.4
/// sends one 0x01 per code point) empties it, and the tap that follows leaves `:hover` stuck.
#[test]
#[ignore = "BAD ACTOR F-01: a throttled :hover leave is never painted (stale picture, loop asleep)"]
fn f01_throttled_hover_leave_is_eventually_painted() {
    let mut fx = mk(HOVER_PAGE, false);
    let (cx, cy, _) = fx.cell_of(|n| has_class(n, "card"));
    fx.at(50);
    fx.feed(mouse(cx + 1, cy + 1, MouseButton::None, MouseAction::Move));
    fx.idle(50);
    assert_eq!(fx.bg_on_screen(cx, cy), HOVER_BG, "hover enter painted");
    // An honest burst that empties the INPUT bucket: 250 printable keys (no field focused here,
    // the bucket is consumed the same way), all inside one millisecond.
    fx.at(20);
    for _ in 0..250 {
        fx.feed(key('x'));
    }
    fx.idle(0);
    // The tap's trailing off-grid move (index.html onTouchEnd / onMouseLeave).
    fx.feed(mouse(65535, 65535, MouseButton::None, MouseAction::Move));
    let painted = fx.idle(2000);
    eprintln!("frames after the leave: {painted}, deadline now: {:?}", fx.el.next_deadline(fx.now));
    assert_eq!(fx.bg_on_screen(cx, cy), BASE_BG, "the client still shows :hover 2 s after the pointer left (DOM has the base style)");
}

/// Probe: with tokens available, enter and leave both paint, and the loop then sleeps (U.Idle).
#[test]
fn probe_hover_enter_leave_paints_then_sleeps() {
    let mut fx = mk(HOVER_PAGE, false);
    let (cx, cy, _) = fx.cell_of(|n| has_class(n, "card"));
    fx.at(50);
    fx.feed(mouse(cx + 1, cy + 1, MouseButton::None, MouseAction::Move));
    fx.idle(50);
    assert_eq!(fx.bg_on_screen(cx, cy), HOVER_BG);
    fx.at(50);
    fx.feed(mouse(65535, 65535, MouseButton::None, MouseAction::Move));
    fx.idle(50);
    assert_eq!(fx.bg_on_screen(cx, cy), BASE_BG);
    assert_eq!(fx.el.next_deadline(fx.now), None, "an idle hover page must sleep");
    assert_eq!(fx.idle(5000), 0, "no frames while idle");
}

/// Probe: a hostile hover flood (20 000 alternating enter/leave moves in one instant) costs
/// bounded time and at most one frame per limiter slot; the loop is asleep afterwards.
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_hover_flood_is_bounded() {
    let mut fx = mk(HOVER_PAGE, false);
    let (cx, cy, _) = fx.cell_of(|n| has_class(n, "card"));
    fx.at(50);
    let t = std::time::Instant::now();
    let before = fx.frames();
    for i in 0..20_000u32 {
        let ev = if i % 2 == 0 { mouse(cx + 1, cy + 1, MouseButton::None, MouseAction::Move) } else { mouse(65535, 65535, MouseButton::None, MouseAction::Move) };
        fx.feed(ev);
        if i % 100 == 99 {
            let now = fx.now;
            fx.el.tick(now);
        }
    }
    let el = t.elapsed();
    let frames = fx.frames() - before;
    eprintln!("20k hover moves: {el:?}, {frames} frames");
    assert!(el < Duration::from_secs(2), "{el:?}");
    assert!(frames <= 2, "{frames} frames in one instant (limiter must cap)");
    fx.idle(200);
    assert_eq!(fx.el.next_deadline(fx.now), None);
}

/// Probe: a touch-scroll / wheel flood (20 000 notches in one instant, both wire forms) is
/// bounded: scrolling is clamped, one frame per limiter slot, asleep afterwards.
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_wheel_flood_is_bounded() {
    for gui in [false, true] {
        let mut fx = mk(HOVER_PAGE, gui);
        fx.at(50);
        let t = std::time::Instant::now();
        let before = fx.frames();
        for i in 0..20_000u32 {
            let b = if i % 3 == 0 { MouseButton::WheelUp } else { MouseButton::WheelDown };
            let ev = if gui { pointer(f32::MAX, -f32::MAX, b, MouseAction::Press) } else { mouse(65535, 0, b, MouseAction::Press) };
            fx.feed(ev);
            if i % 100 == 99 {
                let now = fx.now;
                fx.el.tick(now);
            }
        }
        let el = t.elapsed();
        assert!(el < Duration::from_secs(2), "{el:?}");
        assert!(fx.frames() - before <= 2, "gui={gui}: {} frames in one instant", fx.frames() - before);
        fx.idle(200);
        assert_eq!(fx.el.next_deadline(fx.now), None);
        assert!(fx.el.scroll_offset <= fx.el.total_height, "scroll {} past content {}", fx.el.scroll_offset, fx.el.total_height);
    }
}

// ---------------------------------------------------------------------------------------------
// Drags: a lost release, extreme coordinates.
// ---------------------------------------------------------------------------------------------

/// F-02. A press on a `draggable` with no release keeps `active_drag` set, `activity()` is
/// true and `tick` renders every 16 ms with no input at all (`cadence_active && !had_event`):
/// ~60 full renders per second per session until the next release or the 600 s idle death,
/// and one keep-alive event every 10 min extends it forever. Pre-existing on main (the drag
/// cadence predates U.Idle), but now reachable by an honest client through F-03 (release
/// outside the canvas) and a phone dropping mid long-press drag.
#[test]
#[ignore = "BAD ACTOR F-02: a held drag with no motion renders at 60 fps forever"]
fn f02_held_drag_without_motion_does_not_render_at_60fps() {
    let mut fx = mk(DRAG_PAGE, false);
    let (x, y, _) = fx.cell_of(|n| n.attrs.draggable == Some(true));
    fx.at(50);
    fx.feed(mouse(x + 1, y + 1, MouseButton::Left, MouseAction::Press));
    assert!(fx.el.active_drag.is_some());
    let frames = fx.idle(1000);
    eprintln!("frames in 1 s of a motionless held drag: {frames}");
    assert!(frames <= 2, "{frames} renders in 1 s without a single input event");
}

/// F-03. U.Hover regression. The web client clears `isMouseDown` on a `window` mouseup but sends
/// no release when the button goes up outside the canvas, and since U.Hover it sends button-less
/// moves (button 5 = None) whenever the pointer is over the canvas. The server's drag-move arm
/// ignores the button, so the dragged window follows the bare pointer after it comes back,
/// until the next click. Same with SSH now that `1003h` reports motion without a button.
#[test]
#[ignore = "BAD ACTOR F-03: a button-less hover move keeps dragging after a lost release"]
fn f03_hover_move_without_button_does_not_move_a_lost_drag() {
    let mut moved = Vec::new();
    for gui in [false, true] {
        let mut fx = mk(DRAG_PAGE, gui);
        let (x, y, id) = fx.cell_of(|n| n.attrs.draggable == Some(true));
        fx.at(50);
        if gui {
            fx.feed(pointer(f32::from(x) + 0.5, f32::from(y) + 0.5, MouseButton::Left, MouseAction::Press));
        } else {
            fx.feed(mouse(x + 1, y + 1, MouseButton::Left, MouseAction::Press));
        }
        let left0 = fx.el.doc.get_node(id).unwrap().style.left;
        // Release outside the canvas: nothing reaches the server. Later the pointer hovers back in.
        fx.at(500);
        if gui {
            fx.feed(pointer(f32::from(x) + 20.5, f32::from(y) + 5.5, MouseButton::None, MouseAction::Move));
        } else {
            fx.feed(mouse(x + 21, y + 6, MouseButton::None, MouseAction::Move));
        }
        let left1 = fx.el.doc.get_node(id).unwrap().style.left;
        if left1 != left0 {
            moved.push(format!("gui={gui}: {left0:?} -> {left1:?}"));
        }
    }
    assert!(moved.is_empty(), "the window followed a button-less hover move: {moved:?}");
}

/// F-04. Cell path: `(initial_left as i32 + dx).max(0) as i16` clamps before the cast, so a
/// 0x02 move far right wraps to a NEGATIVE `left` (and `drag-state-x`). Pre-existing on main.
/// A hostile client only moves its own window off-screen; listed for the cast, which also
/// reaches the App Server through `drag-state-x`.
#[test]
#[ignore = "BAD ACTOR F-04 (pre-existing): a far 0x02 drag wraps left/drag-state-x negative"]
fn f04_cell_drag_far_right_does_not_wrap_negative() {
    let mut fx = mk(DRAG_PAGE, false);
    let (x, y, id) = fx.cell_of(|n| n.attrs.draggable == Some(true));
    fx.at(50);
    fx.feed(mouse(x + 1, y + 1, MouseButton::Left, MouseAction::Press));
    fx.at(20);
    fx.feed(mouse(40000, y + 1, MouseButton::Left, MouseAction::Move));
    let left = fx.el.doc.get_node(id).unwrap().style.left.unwrap();
    let wx = fx.s.state.read().get("wx").cloned();
    eprintln!("left = {left}, wx = {wx:?}");
    assert!(left >= 0.0, "left wrapped to {left}");
}

/// F-09 (low). GUI drag to the largest finite f32 (NaN/inf are dropped by `decode_pointer`, huge
/// finite values are not): `style.left` becomes ~3.4e38 and the next render panics in a DEBUG build
/// (`attempt to add with overflow`, `CellSink::fill`, `rect.x as i32 + x`), killing the session's
/// loop thread. A release build wraps and the cells are clipped (passes `--release`), so only debug
/// servers (the owner's dev runs, the test harnesses) are affected; the unbounded `left` itself is
/// the bug: `drag-state-x` reports 32767 to the App Server.
#[test]
#[cfg_attr(debug_assertions, ignore = "BAD ACTOR F-09 (low): debug-build overflow panic on a drag to f32::MAX")]
fn f09_gui_drag_to_extreme_finite_coordinates() {
    let mut fx = mk(DRAG_PAGE, true);
    let (x, y, id) = fx.cell_of(|n| n.attrs.draggable == Some(true));
    fx.at(50);
    let (sx, sy) = (f32::from(x) + 0.5, f32::from(y) + 0.5);
    fx.feed(pointer(sx, sy, MouseButton::Left, MouseAction::Press));
    let t = std::time::Instant::now();
    for (px, py) in [(f32::MAX, f32::MAX), (-f32::MAX, -f32::MAX), (f32::MAX, 0.0), (1e30, 1e30), (sx + 1e-30, sy), (f32::MIN_POSITIVE, f32::MAX)] {
        fx.at(20);
        fx.feed(pointer(px, py, MouseButton::Left, MouseAction::Move));
        fx.idle(40);
        let n = fx.el.doc.get_node(id).unwrap();
        assert!(n.style.left.unwrap().is_finite() && n.style.top.unwrap().is_finite(), "{:?}", (n.style.left, n.style.top));
        let aria = fx.rec.lock().aria.clone().unwrap_or_default();
        assert!(serde_json::from_str::<serde_json::Value>(&aria).is_ok(), "ARIA JSON invalid: {}", &aria[..aria.len().min(200)]);
    }
    fx.at(20);
    fx.feed(pointer(f32::MAX, f32::MAX, MouseButton::Left, MouseAction::Release));
    fx.idle(40);
    // A press far away (where the window now is, if anywhere) must not hang either.
    fx.feed(pointer(f32::MAX, f32::MAX, MouseButton::Left, MouseAction::Press));
    fx.idle(40);
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    let wx = fx.s.state.read().get("wx").cloned();
    eprintln!("after extreme drags: left={:?} wx={wx:?}", fx.el.doc.get_node(id).unwrap().style.left);
}

/// Probe: a tap's off-grid sentinels end nothing they should not: release first, then the
/// off-grid move (index.html order) leaves the window where the drag put it.
#[test]
fn probe_touch_tap_sequence_keeps_drag_result() {
    let mut fx = mk(DRAG_PAGE, false);
    let (x, y, id) = fx.cell_of(|n| n.attrs.draggable == Some(true));
    fx.at(50);
    fx.feed(mouse(x + 1, y + 1, MouseButton::Left, MouseAction::Press));
    fx.at(20);
    fx.feed(mouse(x + 4, y + 2, MouseButton::Left, MouseAction::Move));
    let moved = fx.el.doc.get_node(id).unwrap().style.left;
    fx.feed(mouse(x + 4, y + 2, MouseButton::Left, MouseAction::Release));
    fx.feed(mouse(65535, 65535, MouseButton::None, MouseAction::Move));
    assert!(fx.el.active_drag.is_none());
    assert_eq!(fx.el.doc.get_node(id).unwrap().style.left, moved);
    fx.idle(100);
    assert_eq!(fx.el.next_deadline(fx.now), None, "the loop sleeps after the tap");
}

// ---------------------------------------------------------------------------------------------
// 7.4 IME bridge: one 0x01 per code point into a 128-slot drop-oldest queue.
// ---------------------------------------------------------------------------------------------

/// F-05. The IME bridge sends a committed text as one 0x01 per code point (`sendImeText`); the
/// WS reader `try_send`s each into the session's 128-slot queue, which DROPS THE OLDEST event when
/// full. A paste / GBoard clipboard chip / voice commit of a few hundred characters arrives
/// faster than the loop drains it (it renders between batches), so characters from the middle
/// of the text are silently lost. Here the real `run()` thread and the real queue, fed as fast
/// as the WS reader would.
#[test]
#[ignore = "BAD ACTOR F-05: a 1000-character IME commit loses characters (drop-oldest queue)"]
fn f05_ime_commit_of_1000_chars_arrives_whole() {
    let s = session();
    s.is_web_client.store(true, std::sync::atomic::Ordering::SeqCst);
    let doc = oxiterm_renderer::parser::thtml::THTMLParser::parse(
        r#"<box style="width: 60; height: 10;"><input bind-value="name" style="width: 40; height: 1;" /></box>"#,
    )
    .unwrap();
    let (out, _rx) = oxiterm_server::backpressure::BoundedFrameChannel::new(10);
    let mut el = s.new_event_loop(Arc::new(oxiterm_server::events::EventBus::new()), out, doc, false);
    let rec = Arc::new(Mutex::new(Rec::default()));
    el.frame_sink = Box::new(RecSink(rec));
    let h = std::thread::spawn(move || el.run());
    std::thread::sleep(Duration::from_millis(300));
    // Focus the field (Tab), like the tap that opened the keyboard.
    let _ = s.event_tx.try_send(key('\t'));
    std::thread::sleep(Duration::from_millis(100));
    let text: String = (0..1000).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
    let mut dropped = 0;
    for c in text.chars() {
        if s.event_tx.try_send(key(c)) != oxiterm_server::backpressure::SendResult::Sent {
            dropped += 1;
        }
    }
    std::thread::sleep(Duration::from_millis(1500));
    let got = match s.state.read().get("name") {
        Some(oxiterm_server::state::StateValue::Str(v)) => v.clone(),
        other => format!("{other:?}"),
    };
    s.close();
    let _ = h.join();
    eprintln!("queue reported {dropped} drops; field has {} of 1000 chars", got.chars().count());
    assert_eq!(got, text, "the field lost {} characters", 1000 - got.chars().count().min(1000));
}

// ---------------------------------------------------------------------------------------------
// 0x38 text-field geometry (real WsFrameSink): gating, hidden fields, password fields.
// ---------------------------------------------------------------------------------------------

type Rx = tokio::sync::mpsc::Receiver<Vec<u8>>;

/// A cell web session on the real `WsFrameSink`, caps as the 0x12 handler stores them.
fn mk_ws(thtml: &str, caps: u8, state: &[(&str, &str)]) -> (EventLoop, Arc<ClientSession>, Rx, MonoTime) {
    let s = session();
    s.is_web_client.store(true, std::sync::atomic::Ordering::SeqCst);
    let on = caps & 1 != 0;
    s.display_list_client.store(on, std::sync::atomic::Ordering::SeqCst);
    s.display_list_v3.store(on && caps & 2 != 0, std::sync::atomic::Ordering::SeqCst);
    s.text_fields_client.store(caps & 4 != 0, std::sync::atomic::Ordering::SeqCst);
    for (k, v) in state {
        s.state.write().set((*k).to_string(), oxiterm_server::state::StateValue::Str((*v).to_string()));
    }
    let (tx, rx) = tokio::sync::mpsc::channel(256);
    *s.web_frame_tx.write() = Some((1, tx));
    s.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
    let mode = if on { RenderMode::Gui } else { RenderMode::Tui };
    let doc = oxiterm_renderer::parser::thtml::THTMLParser::parse_with_mode(thtml, mode).unwrap();
    let (out, _o) = oxiterm_server::backpressure::BoundedFrameChannel::new(10);
    let mut el = s.new_event_loop(Arc::new(oxiterm_server::events::EventBus::new()), out, doc, false);
    el.frame_sink = Box::new(oxiterm_server::web::web_impl::WsFrameSink::new(s.clone(), None));
    el.prepare_session();
    let now = s.clock.now() + Duration::from_millis(100);
    el.tick(now);
    (el, s, rx, now)
}

fn text_field_frames(rx: &mut Rx) -> Vec<Vec<u8>> {
    let mut v = Vec::new();
    while let Ok(m) = rx.try_recv() {
        if m.first() == Some(&0x38) {
            v.push(m);
        }
    }
    v
}

fn decode_fields(m: &[u8]) -> Vec<(u16, u16, u16, u16, u8)> {
    let n = usize::from(u16::from_le_bytes([m[1], m[2]]));
    assert_eq!(m.len(), 3 + 9 * n, "0x38 length matches its count");
    (0..n)
        .map(|i| {
            let o = 3 + 9 * i;
            let g = |k: usize| u16::from_le_bytes([m[o + k], m[o + k + 1]]);
            (g(0), g(2), g(4), g(6), m[o + 8])
        })
        .collect()
}

const FIELD_PAGE: &str = r#"
    <box style="width: 60; height: 12; flex-direction: column;">
        <input bind-value="user" style="width: 30; height: 1;" />
        <input type="password" bind-value="pw" style="width: 30; height: 1;" />
        <box bind-show="secret_panel"><input bind-value="hidden_field" style="width: 30; height: 1;" /></box>
    </box>
"#;

/// Probe: 0x38 only for a cell web client that announced caps bit 2; never with the display
/// list on (bits 0|2), never without bit 2 (an old cached client), never for a non-web session.
#[test]
fn probe_text_fields_frame_is_gated_by_caps_bit2() {
    for (caps, want) in [(0u8, false), (4, true), (1 | 4, false), (1 | 2 | 4, false), (2, false), (0xFB, false), (0xFF, false)] {
        let (_el, _s, mut rx, _) = mk_ws(FIELD_PAGE, caps, &[("pw", "hunter2")]);
        let got = text_field_frames(&mut rx);
        assert_eq!(!got.is_empty(), want, "caps {caps:#x}: {got:?}");
    }
}

/// Probe: a field hidden by `bind-show` is not reported; the password field is geometry only
/// (no byte of its value); two visible fields, exact frame length.
#[test]
fn probe_hidden_and_password_fields_leak_nothing() {
    let (_el, _s, mut rx, _) = mk_ws(FIELD_PAGE, 4, &[("pw", "hunter2"), ("hidden_field", "TOPSECRET")]);
    let frames = text_field_frames(&mut rx);
    assert_eq!(frames.len(), 1, "{frames:?}");
    let f = decode_fields(&frames[0]);
    assert_eq!(f.len(), 2, "only the two visible fields: {f:?}");
    for m in &frames {
        assert!(!m.windows(7).any(|w| w == b"hunter2"));
        assert!(!m.windows(9).any(|w| w == b"TOPSECRET"));
    }
    for (x, y, w, h, focus) in f {
        assert!(x < COLS && y < ROWS && x + w <= COLS && y + h <= ROWS && focus <= 1);
    }
}

/// Probe: unchanged geometry is not resent (after one duplicate right after the connect: the
/// first frame's epoch reset in `send_frame` clears `last_text_fields` AFTER the 0x38 went out,
/// harmless); a focus change is resent.
#[test]
fn probe_text_fields_dedupe_and_focus() {
    let (mut el, _s, mut rx, now) = mk_ws(FIELD_PAGE, 4, &[]);
    assert_eq!(text_field_frames(&mut rx).len(), 1);
    el.handle_event(InputEvent::Refresh, now + Duration::from_millis(25));
    el.tick(now + Duration::from_millis(25));
    assert!(text_field_frames(&mut rx).len() <= 1);
    el.handle_event(InputEvent::Refresh, now + Duration::from_millis(50));
    el.tick(now + Duration::from_millis(50));
    assert!(text_field_frames(&mut rx).is_empty(), "unchanged geometry resent");
    el.handle_event(key('\t'), now + Duration::from_millis(100));
    el.tick(now + Duration::from_millis(100));
    let f = text_field_frames(&mut rx);
    assert_eq!(f.len(), 1);
    assert_eq!(decode_fields(&f[0]).iter().filter(|x| x.4 == 1).count(), 1, "one focused field");
}

/// F-06 (low). The 0x38 list is the ARIA tree filtered to the grid, not to what is visible: a
/// field covered by a window/overlay (higher in paint order) is still reported, and the client's
/// `textFieldAt` hit-tests the list without z-order, so a tap on the overlay over that spot opens
/// the soft keyboard (and the server focus is whatever the press hit). Geometry only, no content.
#[test]
#[ignore = "BAD ACTOR F-06 (low): a text field covered by an overlay is still in 0x38"]
fn f06_occluded_field_is_not_reported() {
    let page = r#"
        <box style="width: 60; height: 12;">
            <input bind-value="under" style="position: absolute; left: 2; top: 2; width: 30; height: 1;" />
            <box style="position: absolute; left: 0; top: 0; width: 50; height: 8; z-index: 5; bg: #222222;"><text>Modal</text></box>
        </box>
    "#;
    let (_el, _s, mut rx, _) = mk_ws(page, 4, &[]);
    let frames = text_field_frames(&mut rx);
    let fields: Vec<_> = frames.iter().flat_map(|m| decode_fields(m)).collect();
    assert!(fields.is_empty(), "a field under a modal is announced as tappable: {fields:?}");
}

/// F-07 (perf, low). The cell path builds the full ARIA tree on every frame of every cell web
/// session (`is_web_client`), uncached (the GUI path has `AriaCache`), before the sink decides it
/// does not want it: also for clients that never announced caps bit 2 (every old cached page), and
/// 60 times a second during a drag or transition. Synthetic 300-row form (about 1 200 nodes):
/// 1.11-1.39 ms per frame without the flag, 1.40-1.61 ms with it (+8 % to +44 % over runs).
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
#[cfg_attr(not(debug_assertions), ignore = "BAD ACTOR F-07 (perf, low): ARIA tree built per cell frame for clients that did not ask")]
fn f07_cell_frame_cost_without_caps_bit2() {
    // A long form: 300 rows of a label, a button and an input (about 1 000 nodes).
    let rows: String = (0..300)
        .map(|i| format!(r#"<box style="height: 1; flex-direction: row;"><text>Row {i}</text><button event-htmx="b{i}:x">Go</button><input bind-value="f{i}" style="width: 20; height: 1;" /></box>"#))
        .collect();
    let src = format!(r#"<box style="width: 70; flex-direction: column;">{rows}</box>"#);
    let cost = |web: bool| {
        let mut fx = mk_with(&src, false, web, &[]);
        let nodes = fx.el.doc.arena.iter().count();
        let fields_frames = fx.rec.lock().fields.len();
        let before = fx.frames();
        let t = std::time::Instant::now();
        for _ in 0..200 {
            fx.at(17);
            fx.feed(InputEvent::Refresh);
            let now = fx.now;
            fx.el.layout_engine.last_layout = None; // keep the work identical per frame
            fx.el.tick(now);
        }
        let el = t.elapsed() / 200;
        let rendered = fx.frames() - before;
        eprintln!("web={web}: {nodes} nodes, {rendered} frames rendered, ARIA path taken {} times", fx.rec.lock().fields.len() - fields_frames);
        assert!(nodes > 100, "the measured page is too small ({nodes} nodes)");
        assert_eq!(rendered, 200, "every iteration must render");
        el
    };
    let (_, _) = (cost(false), cost(true)); // warm-up
    let off = cost(false);
    let on = cost(true);
    eprintln!("per frame: non-web {off:?}, web cell session without caps bit 2 {on:?}");
    assert!(on.as_secs_f64() <= off.as_secs_f64() * 1.05, "web {on:?} vs non-web {off:?}");
}

// ---------------------------------------------------------------------------------------------
// page= normalisation and the page source.
// ---------------------------------------------------------------------------------------------

/// Probe: every escape stays refused after the 7.4 normalisation; the lexical `..` never reaches
/// the filesystem (the decoded page is clean).
#[test]
fn probe_page_param_corpus() {
    use oxiterm_server::web::web_impl::{decode_page_param, normalize_page_path};
    let refused = [
        "..", "../x.thtml", "%2e%2e/x", "%2E%2E%2Fx", "a/../../x", "a%2F..%2F..%2Fx", "/etc/passwd", "%2Fetc%2Fpasswd",
        "//etc/passwd", "a\\..\\x", "a%5c..%5cx", "a%00.thtml", "%00", "", "/", ".", "./", "a/..", "./..", "a/./../..",
        "%2e%2e", "%2e%2e%2f%2e%2e%2fetc%2fpasswd", "x/%2e%2e/%2e%2e/y",
    ];
    for r in refused {
        assert_eq!(decode_page_param(r), None, "{r:?}");
    }
    // Literal look-alikes stay literal names (nothing decodes twice).
    for (raw, want) in [("%252e%252e%252fx", "%2e%2e%2fx"), ("\u{ff0e}\u{ff0e}/x", "\u{ff0e}\u{ff0e}/x"), ("...", "..."), ("a/.../b", "a/.../b")] {
        assert_eq!(decode_page_param(raw).as_deref(), Some(want), "{raw:?}");
    }
    // Long inputs are linear.
    let long = "a/..//".repeat(200_000) + "x.thtml";
    let t = std::time::Instant::now();
    assert_eq!(normalize_page_path(&long).as_deref(), Some("x.thtml"));
    assert!(t.elapsed() < Duration::from_secs(2));
    let deep = "a/".repeat(200_000) + &"../".repeat(200_001);
    assert_eq!(normalize_page_path(&deep), None);
    // No output ever starts with `/`, contains `..`, `\`, NUL or an empty segment.
    for raw in ["a//b", "./a/./b/", "a/b/../c/./d//e/..", "x/./../y"] {
        let o = normalize_page_path(raw).unwrap();
        assert!(!o.starts_with('/') && !o.split('/').any(|s| s.is_empty() || s == "." || s == ".."), "{o:?}");
    }
}

struct Tmp(PathBuf);
impl Tmp {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("ba74_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const PAGE: &str = "<screen><text>x</text></screen>";

/// Probe: the `_mobile` variant cannot escape the root: a variant that is a symlink or a hard
/// link to a file outside, or a `_mobile` target named through `..`, is refused (the variant is
/// checked, not only the desktop page). A `page=x_mobile.thtml` names the same page.
#[cfg(unix)]
#[test]
fn probe_mobile_variant_cannot_escape_the_root() {
    use oxiterm_server::fs_page_source::FsPageSource;
    use oxiterm_server::page_source::PageSource;
    let t = Tmp::new("mob");
    let app = t.0.join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(t.0.join("secret_mobile.thtml"), "<screen><text>SECRET</text></screen>").unwrap();
    std::fs::write(t.0.join("hl.thtml"), "<screen><text>SECRET</text></screen>").unwrap();
    for p in ["a.thtml", "b.thtml", "c.thtml"] {
        std::fs::write(app.join(p), PAGE).unwrap();
    }
    std::os::unix::fs::symlink(t.0.join("secret_mobile.thtml"), app.join("a_mobile.thtml")).unwrap();
    std::fs::hard_link(t.0.join("hl.thtml"), app.join("b_mobile.thtml")).unwrap();
    let src = FsPageSource::new(app.clone());
    for target in ["a.thtml", "b.thtml"] {
        if let Ok(p) = src.resolve(None, target, true) {
            assert!(
                !p.actual.ends_with("a_mobile.thtml") && !p.actual.ends_with("b_mobile.thtml"),
                "{target}: mobile variant out of the base chosen: {:?}",
                p.actual
            );
        }
    }
    for target in ["../secret.thtml", "../secret_mobile.thtml", "%2e%2e/secret.thtml", "c/../../secret.thtml"] {
        assert!(src.resolve(None, target, true).is_err(), "{target}");
        assert!(src.resolve(None, target, false).is_err(), "{target}");
    }
}

/// F-08 (low, needs a symlinked directory inside the app). The page id is resolved by the OS
/// (`sub/../x.thtml` with `sub -> deep/inner` is `deep/x.thtml`) but 7.4 announces and stores
/// it LEXICALLY normalised (`x.thtml`): the address bar, a reload, a bookmark and back/forward
/// then open a different page than the one shown.
#[cfg(unix)]
#[test]
#[ignore = "BAD ACTOR F-08 (low): lexical page= normalisation disagrees with a symlinked directory"]
fn f08_announced_page_is_the_page_shown() {
    use oxiterm_server::fs_page_source::FsPageSource;
    use oxiterm_server::page_source::PageSource;
    use oxiterm_server::web::web_impl::normalize_page_path;
    let t = Tmp::new("symdir");
    let app = t.0.join("app");
    std::fs::create_dir_all(app.join("deep/inner")).unwrap();
    std::fs::write(app.join("x.thtml"), "<screen><text>ROOT</text></screen>").unwrap();
    std::fs::write(app.join("deep/x.thtml"), "<screen><text>DEEP</text></screen>").unwrap();
    std::fs::write(app.join("deep/inner/p.thtml"), PAGE).unwrap();
    std::os::unix::fs::symlink(app.join("deep/inner"), app.join("sub")).unwrap();
    let src = FsPageSource::new(app.clone());
    let p = src.resolve(None, "sub/p.thtml", false).unwrap();
    let shown = src.resolve(Some(&p), "../x.thtml", false).unwrap();
    let shown_file = std::fs::canonicalize(&shown.actual).unwrap();
    let announced = normalize_page_path(&shown.page).unwrap();
    let reloaded = src.resolve(None, &announced, false).unwrap();
    let reloaded_file = std::fs::canonicalize(&reloaded.actual).unwrap();
    eprintln!("session id {:?}, announced {announced:?}; shown {shown_file:?}, reload opens {reloaded_file:?}", shown.page);
    assert_eq!(reloaded_file, shown_file, "the address bar names another page than the one on screen");
}

// ---------------------------------------------------------------------------------------------
// U.Idle: nothing keeps an idle page awake; due work is not slept through.
// ---------------------------------------------------------------------------------------------

/// Probe: a focused `<input>`, a `:hover` page after leave, a finished wheel scroll, an off-grid
/// sentinel storm and a 0x12-style display-list flip all end with `next_deadline == None`; a
/// pending resize is never slept through (its deadline is the debounce expiry).
#[test]
fn probe_idle_after_every_input_kind() {
    let mut fx = mk(HOVER_PAGE, false);
    fx.at(50);
    fx.feed(key('\t'));
    fx.idle(100);
    for ev in [
        mouse(65535, 65535, MouseButton::None, MouseAction::Move),
        mouse(0, 0, MouseButton::None, MouseAction::Move),
        mouse(5, 5, MouseButton::WheelDown, MouseAction::Press),
        mouse(5, 5, MouseButton::WheelUp, MouseAction::Press),
        mouse(65535, 65535, MouseButton::Left, MouseAction::Release),
        mouse(65535, 65535, MouseButton::Left, MouseAction::Press),
        key('a'),
        InputEvent::Refresh,
    ] {
        fx.at(30);
        fx.feed(ev.clone());
        fx.idle(300);
        assert_eq!(fx.el.next_deadline(fx.now), None, "awake after {ev:?}");
    }
    // A resize pushed by the transport without an event (dropped try_send) is due, not slept through.
    let now = fx.now;
    fx.s.resize_debouncer.write().push(PtyDimensions { cols: 60, rows: 20 }, now);
    let d = fx.el.next_deadline(fx.now).expect("pending resize must be a deadline");
    assert!(d <= fx.now + Duration::from_millis(101));
    fx.idle(200);
    let d = *fx.s.dims.read();
    assert_eq!((d.cols, d.rows), (60, 20));
    assert_eq!(fx.el.next_deadline(fx.now), None);
}

/// Probe: a long-press drag that ends with touchcancel (index.html sends a release at the
/// off-grid point) ends the drag and the 16 ms cadence.
#[test]
fn probe_touchcancel_release_ends_the_cadence() {
    for gui in [false, true] {
        let mut fx = mk(DRAG_PAGE, gui);
        let (x, y, _) = fx.cell_of(|n| n.attrs.draggable == Some(true));
        fx.at(50);
        if gui {
            fx.feed(pointer(f32::from(x) + 0.5, f32::from(y) + 0.5, MouseButton::Left, MouseAction::Press));
            fx.at(400);
            fx.feed(pointer(-1.0, -1.0, MouseButton::Left, MouseAction::Release));
        } else {
            fx.feed(mouse(x + 1, y + 1, MouseButton::Left, MouseAction::Press));
            fx.at(400);
            fx.feed(mouse(65535, 65535, MouseButton::Left, MouseAction::Release));
        }
        fx.idle(100);
        assert!(fx.el.active_drag.is_none());
        assert_eq!(fx.el.next_deadline(fx.now), None, "gui={gui}");
    }
}
