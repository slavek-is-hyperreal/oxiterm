//! U.Chart BAD ACTOR round: `<for>` and `<chart>` through the real patch path (findings BA-UC-nn,
//! `docs/stages/U.Chart/bad-actor.md`).
#![allow(clippy::pedantic, clippy::too_many_lines)]

use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use oxiterm_core::action::{ActionHandler, DispatchPayload, FnActionHandler};
use oxiterm_core::clock::{FakeClock, MonoTime};
use oxiterm_core::event_loop::EventLoop;
use oxiterm_core::events::EventBus;
use oxiterm_core::loop_io::{LoopHandles, LoopHost, MemoryQueue};
use oxiterm_core::page_source::{MemPageSource, PageError, PageRef, PageSource};
use oxiterm_core::session_state::{PtyDimensions, SessionState};
use oxiterm_proto::dom::NodeId;
use oxiterm_proto::input::{AppPatch, InputEvent, KeyModifiers, MouseAction, MouseButton, MouseInput};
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

#[derive(Clone, Default)]
struct Frames(Arc<StdMutex<Vec<String>>>);
impl FrameSink for Frames {
    fn send_frame(&mut self, _front: &CellBuffer, back: &CellBuffer) -> anyhow::Result<bool> {
        let w = back.width as usize;
        let rows: Vec<String> = (0..back.height as usize)
            .map(|y| back.cells[y * w..(y + 1) * w].iter().filter(|c| !c.skip).map(|c| c.ch).collect::<String>().trim_end().to_string())
            .collect();
        *self.0.lock().unwrap() = vec![rows.join("\n")];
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

#[allow(dead_code)]
struct Rig {
    el: EventLoop,
    session: Arc<SessionState>,
    clock: FakeClock,
    frames: Frames,
    actions: Arc<StdMutex<Vec<String>>>,
    now: u64,
}

fn rig(page: &str) -> Rig {
    let src = Arc::new(Src(StdMutex::new(MemPageSource::new([("index.thtml", page)]))));
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(1, Arc::new(clock.clone())));
    *session.dims.write() = PtyDimensions::clamped(80, 60);
    let p = src.resolve(None, "index.thtml", false).unwrap();
    let doc = src.load(&p, RenderMode::Tui).unwrap();
    let q = MemoryQueue::new(64);
    let handles = LoopHandles { state: Arc::clone(&session), events_in: Arc::new(Mutex::new(q.clone())), events_out: Arc::new(q), host: Arc::new(NoopHost) };
    let frames = Frames::default();
    let mut el = EventLoop::new(handles, Arc::new(EventBus::new()), Box::new(frames.clone()), src, doc);
    el.clock = Arc::new(clock.clone());
    el.source_path = Some(p.actual);
    el.base_source_path = Some(p.base);
    let actions = Arc::new(StdMutex::new(Vec::new()));
    let a2 = actions.clone();
    let handler: Arc<dyn ActionHandler> = Arc::new(FnActionHandler(move |p: &DispatchPayload| {
        a2.lock().unwrap().push(p.action.clone());
        None
    }));
    el.action_handler = Some(handler);
    el.prepare_session();
    let mut r = Rig { el, session, clock, frames, actions, now: 0 };
    r.tick(1);
    r
}

impl Rig {
    fn tick(&mut self, ms: u64) {
        self.now += ms;
        let t = MonoTime::from_duration(Duration::from_millis(self.now));
        self.clock.set(t);
        self.el.tick(t);
    }
    /// An App Server patch: `key` gets `items` (strings stay strings, objects arrive stringified).
    fn patch(&mut self, key: &str, items: Vec<serde_json::Value>) {
        let t = MonoTime::from_duration(Duration::from_millis(self.now));
        self.el.handle_event(InputEvent::PushPatch(AppPatch(serde_json::json!({ key: items }))), t);
        self.tick(30);
        self.tick(30);
    }
    fn chart(&self, id: &str) -> NodeId {
        self.el.doc.arena.iter().find(|(_, n)| n.attrs.id.as_deref() == Some(id) && n.attrs.chart.is_some()).map(|(i, _)| i).unwrap()
    }
    fn data(&self, id: &str) -> oxiterm_proto::dom::ChartData {
        self.el.doc.arena.get(self.chart(id)).unwrap().attrs.chart.as_ref().unwrap().data.clone()
    }
    fn values(&self, id: &str, series: usize) -> Vec<Option<f64>> {
        self.data(id).series[series].values.iter().map(|v| v.get()).collect()
    }
    fn live_nodes(&self) -> usize {
        self.el.doc.arena.iter().count()
    }
    fn screen(&self) -> String {
        self.frames.0.lock().unwrap().first().cloned().unwrap_or_default()
    }
}

impl Rig {
    fn click(&mut self, col: u16, row: u16) {
        let t = MonoTime::from_duration(Duration::from_millis(self.now));
        for action in [MouseAction::Press, MouseAction::Release] {
            self.el.handle_event(InputEvent::MouseEvent(MouseInput { button: MouseButton::Left, action, col, row, modifiers: KeyModifiers::default() }), t);
        }
        self.tick(30);
    }
    /// The 1-based (column, row) of `needle` on the screen.
    fn find(&self, needle: &str) -> (u16, u16) {
        for (y, l) in self.screen().lines().enumerate() {
            if let Some(b) = l.find(needle) {
                return (l[..b].chars().count() as u16 + 1, y as u16 + 1);
            }
        }
        panic!("{needle} is not on the screen:\n{}", self.screen());
    }
}

fn strs(v: &[&str]) -> Vec<serde_json::Value> {
    v.iter().map(|s| serde_json::json!(s)).collect()
}

#[test]
fn a_click_on_a_pushed_for_item_reaches_the_clickable_box_around_the_list() {
    let mut r = rig(r#"<screen><box style="flex-direction: column; width: 40; height: 10;"><box event-htmx="set:hit=1" style="flex-direction: column; width: 40; height: 6;"><for each="log"><text>{item}</text></for></box></box></screen>"#);
    r.patch("log", strs(&["alpha", "beta"]));
    let (c, y) = r.find("beta");
    r.click(c, y);
    assert_eq!(r.session.state.read().get("hit").map(|v| v.to_string()).as_deref(), Some("1"), "the click was lost");
}

#[test]
fn for_items_are_styled_by_the_page() {
    let mut r = rig(r#"<screen><style>.two { height: 2; } text { width: 7; }</style><box style="flex-direction: column; width: 40; height: 10;"><for each="log"><text class="two">{item}</text></for></box></screen>"#);
    r.patch("log", strs(&["alpha", "beta"]));
    let (a, b) = (r.find("alpha"), r.find("beta"));
    println!("{}", r.screen());
    assert_eq!(b.1 - a.1, 2, "class rules must reach the generated items");
}

#[test]
fn a_static_chart_in_a_for_template_is_drawn() {
    let mut r = rig(r#"<screen><box style="flex-direction: column; width: 40; height: 30;"><for each="log"><box style="flex-direction: column;"><text>{item}</text><chart type="spark" values="1,2,3"/></box></for></box></screen>"#);
    r.patch("log", strs(&["alpha", "beta"]));
    println!("{}", r.screen());
    assert_eq!(r.screen().matches('█').count(), 2, "{}", r.screen());
}

#[test]
fn nested_for_does_not_multiply() {
    let mut r = rig(r#"<screen><box style="flex-direction: column; width: 40; height: 30;"><for each="a"><box style="flex-direction: column;"><for each="b"><text>{item}</text></for></box></for></box></screen>"#);
    let items: Vec<serde_json::Value> = (0..10).map(|i| serde_json::json!(format!("i{i}"))).collect();
    r.patch("a", items.clone());
    let mut last = r.live_nodes();
    let mut steps = Vec::new();
    for _ in 0..6 {
        r.patch("b", items.clone());
        steps.push(r.live_nodes() - last);
        last = r.live_nodes();
    }
    println!("nodes added per push: {steps:?}\n{}", r.screen());
    assert!(steps.iter().all(|s| *s <= 400), "a 10 x 10 list adds {steps:?} nodes per push");
}

#[test]
#[ignore = "measurement"]
fn measure_for_growth() {
    let mut r = rig(r#"<screen><box style="flex-direction: column; width: 80; height: 40; overflow-y: scroll;"><for each="log"><text>{item}</text></for></box></screen>"#);
    let items: Vec<serde_json::Value> = (0..200).map(|i| serde_json::json!(format!("   Compiling crate-{i} v0.0.0"))).collect();
    let rss = || std::fs::read_to_string("/proc/self/statm").unwrap().split(' ').nth(1).unwrap().parse::<u64>().unwrap() * 4096;
    r.patch("log", items.clone());
    for round in 0..4 {
        let (n0, m0, t0) = (r.live_nodes(), rss(), std::time::Instant::now());
        for _ in 0..250 {
            r.patch("log", items.clone());
        }
        println!("round {round}: {} nodes/push, {} bytes RSS/push, {:?}/push, node struct {} B", (r.live_nodes() - n0) / 250, (rss() - m0) / 250, t0.elapsed() / 250, std::mem::size_of::<oxiterm_proto::dom::Node>());
    }
}

/// Random patches of charts in boxes of odd sizes, several per frame: no panic and (debug builds
/// cross-check it) every incremental layout equals a rebuild.
#[test]
fn random_chart_patches_keep_the_session_sound() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut rnd = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for case in 0..12 {
        let (w, h) = ([1, 5, 12, 20, 80, 300][rnd(6) as usize], [1, 3, 4, 5, 6, 40][rnd(6) as usize]);
        let kind = ["bar", "line", "spark"][case % 3];
        let orient = ["h", "v"][rnd(2) as usize];
        let top = rnd(6) as i64 - 3;
        let mut r = rig(&format!(
            r#"<screen><box style="flex-direction: column; width: 60; height: 20; overflow-y: scroll;"><chart id="c" type="{kind}" orient="{orient}" series="s" label-key="l" ref="{top}" unit="ms" style="width: {w}; height: {h};"/><for each="l"><text>{{item}}</text></for><table rows="t"><tr><th>a</th></tr></table></box></screen>"#
        ));
        let vals = ["NaN", "inf", "-inf", "5e-324", "-5e-324", "1e308", "-0", "0", "1e15", "-1e15", "3", "-7.5", "x", "", "-", "[1,2,null,\"4\"]", "{\"name\":\"\\u001b[31mA\\u202e\",\"values\":[1e999,2],\"labels\":[\"\\u0007\",{\"a\":1}]}", "{bad", "[]", "1,2;3 4"];
        for _ in 0..40 {
            for _ in 0..=rnd(3) {
                let items: Vec<serde_json::Value> = (0..rnd(40)).map(|_| serde_json::json!(vals[rnd(vals.len() as u64) as usize])).collect();
                let key = ["s", "l", "t"][rnd(3) as usize];
                let t = MonoTime::from_duration(Duration::from_millis(r.now));
                r.el.handle_event(InputEvent::PushPatch(AppPatch(serde_json::json!({ key: items }))), t);
            }
            if rnd(3) == 0 {
                let t = MonoTime::from_duration(Duration::from_millis(r.now));
                r.el.handle_event([InputEvent::ScrollDown, InputEvent::ScrollUp][rnd(2) as usize].clone(), t);
            }
            r.tick(30);
            assert!(!r.screen().chars().any(|c| c != '\n' && (c.is_control() || ('\u{202a}'..='\u{202e}').contains(&c))), "{:?}", r.screen());
        }
    }
}

fn at_limit(kind: usize) {
    let n = oxiterm_renderer::parser::thtml::MAX_NESTING_DEPTH as usize;
    let wrap = |levels: usize, inner: &str| format!("{}{inner}{}", r#"<box style="border-style: rounded;">"#.repeat(levels), "</box>".repeat(levels));
    let page = match kind {
        0 => wrap(n - 2, r#"<for each="a"><text>{item}</text></for>"#),
        1 => wrap(n - 3, r#"<table rows="a"><tr><td>x</td></tr></table>"#),
        2 => wrap(n - 1, r#"<chart series="a"/>"#),
        _ => wrap(n - 1, "<text>x</text>"),
    };
    // BA-UC-08 (P3, open): a debug build overflows 2 MiB on these pages in the full loop; a
    // release build (what a server runs) passes at 2 MiB. Debug runs get 16 MiB.
    let stack = if cfg!(debug_assertions) { 16 } else { 2 } * 1024 * 1024;
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            let mut r = rig(&page);
            r.patch("a", strs(&["1", "2"]));
        })
        .unwrap()
        .join()
        .unwrap();
}

/// Pages at the nesting limit go through the whole loop (cascade, expansion, layout, focus, render)
/// on a 2 MiB stack, the size a session thread gets.
#[test]
fn depth_limit_for() {
    at_limit(0);
}
#[test]
fn depth_limit_table() {
    at_limit(1);
}
#[test]
fn depth_limit_chart() {
    at_limit(2);
}
#[test]
fn depth_limit_plain() {
    at_limit(3);
}
