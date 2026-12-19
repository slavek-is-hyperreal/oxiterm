//! Stage U.Chart: data-bound `<chart series="...">` through the real patch path (App Server
//! `PushPatch`): live append, replace, gaps, the item formats, limits, hostile data, update cost.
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
use oxiterm_proto::dom::{ChartKind, NodeId};
use oxiterm_proto::input::{AppPatch, InputEvent, MouseAction, MouseButton, MouseInput};
use oxiterm_proto::style::{AnsiColor, RenderMode};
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


const PAGE: &str = r#"<screen>
<style>chart { width: 80; } .col { flex-direction: column; }</style>
<box class="col">
<chart id="times" type="line" series="times" label-key="when" unit="s" style="height: 8;"/>
<chart id="bench" type="bar" orient="h" series="bench" names="A,B" ref="1" style="height: 34;"/>
<chart id="spark" type="spark" series="spark" style="width: 10;"/>
</box>
</screen>"#;

#[test]
fn live_line_chart_is_appended_replaced_and_emptied() {
    let mut r = rig(PAGE);
    assert!(r.screen().contains("no data"), "{}", r.screen());
    // one number per list item: a single series, the newest point last
    r.patch("times", ["3", "4", "3.5"].map(|v| serde_json::json!(v)).to_vec());
    assert_eq!(r.values("times", 0), vec![Some(3.0), Some(4.0), Some(3.5)]);
    assert!(r.screen().chars().any(|c| ('\u{2801}'..='\u{28ff}').contains(&c)), "the line is drawn: {}", r.screen());
    let nodes = r.live_nodes();
    for n in 0..20 {
        let items: Vec<serde_json::Value> = (0..4 + n).map(|i| serde_json::json!(format!("{}", 3 + i % 4))).collect();
        r.patch("times", items);
    }
    assert_eq!(r.values("times", 0).len(), 23);
    assert_eq!(r.live_nodes(), nodes, "a live chart never allocates nodes");
    // the same list again changes nothing
    let before = r.data("times");
    let same: Vec<serde_json::Value> = before.series[0].values.iter().map(|v| serde_json::json!(format!("{}", v.get().unwrap()))).collect();
    r.patch("times", same);
    assert_eq!(r.data("times"), before);
    r.patch("times", vec![]);
    assert!(r.screen().contains("no data"));
}

#[test]
fn series_items_in_all_formats_and_bad_items_are_visible() {
    let mut r = rig(PAGE);
    r.patch(
        "bench",
        vec![
            serde_json::json!({"name": "engine A", "values": [0.8, 0.94, 1.4], "labels": ["sort", "json", "matmul"]}),
            serde_json::json!([1.0, "1", null]),
            serde_json::json!("not json, 1 2 3"),
        ],
    );
    let d = r.data("bench");
    assert_eq!(d.series.len(), 3);
    assert_eq!(d.series[0].name, "engine A");
    assert_eq!(d.labels, vec!["sort", "json", "matmul"]);
    assert_eq!(r.values("bench", 1), vec![Some(1.0), Some(1.0), None], "a string number counts, null is a gap");
    assert_eq!(r.values("bench", 2), vec![None, None, Some(1.0), Some(2.0), Some(3.0)], "plain numbers; `not` and `json` are gaps");
    r.patch("bench", vec![serde_json::json!("{\"values\": [1,"), serde_json::json!([2, 3])]);
    assert_eq!(r.data("bench").series[0].name, "(bad item)", "a broken item is shown, not dropped");
    assert!(r.screen().contains("(bad item)"), "{}", r.screen());
}

#[test]
fn labels_come_from_the_item_or_from_label_key() {
    let mut r = rig(PAGE);
    r.patch("times", ["1", "2", "3"].map(|v| serde_json::json!(v)).to_vec());
    r.patch("when", ["09:00", "09:10", "09:20"].map(|v| serde_json::json!(v)).to_vec());
    assert_eq!(r.data("times").labels, vec!["09:00", "09:10", "09:20"]);
    assert!(r.screen().contains("09:00") && r.screen().contains("09:20"), "{}", r.screen());
}

#[test]
fn hostile_data_is_capped_and_cannot_inject_terminal_controls() {
    let mut r = rig(PAGE);
    // thousands of numbers in one item (the patch limit is 64 KiB per string), NaN and huge values, a hostile name and labels
    let big: Vec<String> = (0..4_000).map(|i| if i % 7 == 0 { "nan".to_string() } else { format!("{}e300", i) }).collect();
    let t = std::time::Instant::now();
    r.patch("bench", vec![serde_json::json!({"name": "a\u{1b}[2J\u{7}b", "values": big.iter().map(|s| serde_json::json!(s)).collect::<Vec<_>>(), "labels": ["x\u{1b}]0;pwn\u{7}"]}), serde_json::json!(big.join(" "))]);
    assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
    let d = r.data("bench");
    assert!(d.series.iter().all(|s| s.values.len() <= oxiterm_renderer::chart::MAX_POINTS));
    assert!(d.series[0].values.iter().all(|v| v.get().is_none()), "1e300 and NaN are gaps");
    assert!(!d.series[0].name.chars().any(char::is_control) && !d.labels.iter().any(|l| l.chars().any(char::is_control)));
    assert!(!r.screen().chars().any(|c| c.is_control() && c != '\n'), "{}", r.screen());
    // 1000 series items: eight are kept and the rest counted
    r.patch("bench", (0..1000).map(|i| serde_json::json!([i, i + 1])).collect());
    let d = r.data("bench");
    assert_eq!((d.series.len(), d.omitted_series), (8, 992));
}

#[test]
fn a_chart_with_a_series_key_inside_a_for_template_is_refused() {
    let page = r#"<screen><for each="k"><chart series="times"/></for></screen>"#;
    let mut r = rig(page);
    r.patch("k", vec![serde_json::json!("a"), serde_json::json!("b")]);
    // the expansion refuses the template (a clone per item would copy the binding): one chart stays, the page stays up
    assert_eq!(r.el.doc.arena.iter().filter(|(_, n)| n.attrs.chart.is_some()).count(), 1);
}

#[test]
fn the_page_reload_keeps_working_and_static_charts_are_untouched() {
    let page = r#"<screen><style>chart { width: 40; }</style><chart id="s" values="1,2,3" labels="a,b,c" style="height: 8;"/></screen>"#;
    let mut r = rig(page);
    let before = r.data("s");
    r.patch("anything", vec![serde_json::json!("1")]);
    assert_eq!(r.data("s"), before, "a chart without `series` ignores state patches");
    assert_eq!(before.series[0].values.len(), 3);
    assert!(r.el.doc.arena.get(r.chart("s")).unwrap().attrs.chart.as_ref().unwrap().kind == ChartKind::Bar);
}

#[test]
fn a_table_cell_can_hold_a_sparkline() {
    let page = r#"<screen><style>table { width: 40; }</style><table rows="b"><tr><th>id</th><th>last 10</th></tr></table></screen>"#;
    let mut r = rig(page);
    r.patch("b", vec![serde_json::json!({"cells": ["b-1", {"spark": [1, 5, 2, 9], "w": 10}]}), serde_json::json!({"cells": ["b-2", {"spark": [3, 3, "x", 3]}]})]);
    let s = r.screen();
    assert!(s.contains("▁▅▂█"), "{s}");
    assert!(s.contains("▄▄·▄"), "a flat series is half high, a gap is a dot: {s}");
}

/// Prints the cost of the two screens' worst case: a 300-point line chart live-appended (patch, expansion, layout,
/// render), and 30 benchmarks x 2 engines as horizontal bars. Run with `--release -- --nocapture` for the numbers
/// in the spec; the assertion only guards against a runaway.
#[test]
fn live_update_cost_of_300_points_and_30_by_2_bars() {
    let mut r = rig(PAGE);
    let pts = |n: usize| -> Vec<serde_json::Value> { (0..n).map(|i| serde_json::json!(format!("{:.1}", 20.0 + (i % 17) as f64 * 1.5 + (i / 50) as f64))).collect() };
    let bench = |shift: f64| -> Vec<serde_json::Value> {
        (0..2usize).map(|e| { let nm = ["engine A", "engine B"][e]; serde_json::json!({"name": nm, "values": (0..30).map(|i| 0.5 + ((i * 7 + e * 3) % 11) as f64 / 8.0 + shift).collect::<Vec<_>>(), "labels": (0..30).map(|i| format!("bench_{i}")).collect::<Vec<_>>()}) }).collect()
    };
    let time = |r: &mut Rig, label: &str, key: &str, items: Vec<serde_json::Value>| {
        let t = std::time::Instant::now();
        r.patch(key, items);
        let d = t.elapsed();
        eprintln!("U.Chart {label}: {d:?} (patch + 2 ticks, includes the render)");
        d
    };
    let a = time(&mut r, "300 points, first patch", "times", pts(300));
    let b = time(&mut r, "300 points, one more point appended", "times", pts(301));
    let c = time(&mut r, "30x2 bars, first patch", "bench", bench(0.0));
    let d = time(&mut r, "30x2 bars, one value changed", "bench", bench(0.01));
    let screen = r.screen();
    assert!(screen.contains("bench_29") && screen.contains("bench_0") && !screen.contains("more"), "all 30 benchmarks are visible:\n{screen}");
    assert!(a.as_secs() < 30 && b.as_secs() < 30 && c.as_secs() < 30 && d.as_secs() < 30);
    let t = std::time::Instant::now();
    r.patch("times", pts(301));
    eprintln!("U.Chart 300 points, unchanged list: {:?}", t.elapsed());
}

#[test]
fn the_demo_page_buttons_feed_the_live_chart_at_once() {
    const DEMO: &str = include_str!("../../examples/demos/chart.thtml");
    let mut r = rig(DEMO);
    let find = |r: &Rig, text: &str| r.el.doc.arena.iter().find(|(_, n)| n.text.as_deref() == Some(text)).map(|(i, n)| (i, n.attrs.event_htmx.clone().unwrap())).unwrap();
    assert_eq!(r.data("ratio").series[0].values.len(), 30);
    assert_eq!(r.data("ms").series.len(), 2);
    let (add, add_action) = find(&r, "[add 31 s]");
    let (gap, gap_action) = find(&r, "[add a gap]");
    let (clear, clear_action) = find(&r, "[clear]");
    r.el.handle_htmx_target(add, &add_action);
    r.el.handle_htmx_target(add, &add_action);
    r.el.handle_htmx_target(gap, &gap_action);
    r.el.handle_htmx_target(add, &add_action);
    assert_eq!(r.values("times", 0), vec![Some(31.0), Some(31.0), None, Some(31.0)], "an append: shows its point without waiting for a patch");
    r.el.handle_htmx_target(clear, &clear_action);
    assert!(r.data("times").series.iter().all(|s| s.values.is_empty()));
}
