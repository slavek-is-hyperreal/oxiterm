//! Stage U.Table: data-bound `<table rows="...">` through the real patch path (App Server
//! `PushPatch`), expansion, reuse of unchanged rows, freeing of removed rows, clicks on rows that
//! came with a patch, focus that follows a record, and what hostile row data can and cannot do.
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
use oxiterm_proto::dom::{NodeId, TableRole};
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

const PAGE: &str = r#"<screen>
<style>
.failed { background-color: #c0392b; color: #ffffff; }
.pass { color: #4ade80; }
.fail { color: #f87171; }
table { width: 50; }
</style>
<table rows="builds" row-action="open_build" max-col="12">
  <tr><th>id</th><th>status</th><th align="right">dur</th></tr>
</table>
</screen>"#;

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
    *session.dims.write() = PtyDimensions::clamped(80, 24);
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
    fn body(&self) -> NodeId {
        self.el.doc.arena.iter().find(|(_, n)| n.attrs.table_role == Some(TableRole::Body)).map(|(i, _)| i).unwrap()
    }
    /// Body rows: (id, texts of cells).
    fn rows(&self) -> Vec<(NodeId, Vec<String>)> {
        let doc = &self.el.doc;
        doc.arena.get(self.body()).unwrap().children.iter().map(|r| {
            let cells = doc.arena.get(*r).unwrap().children.iter().map(|c| {
                doc.arena.get(*c).unwrap().children.iter().filter_map(|k| doc.arena.get(*k).and_then(|n| n.text.clone())).collect::<Vec<_>>().join("")
            }).collect();
            (*r, cells)
        }).collect()
    }
    fn texts(&self) -> Vec<Vec<String>> {
        self.rows().into_iter().map(|r| r.1).collect()
    }
    fn live_nodes(&self) -> usize {
        self.el.doc.arena.iter().count()
    }
    fn screen(&self) -> String {
        self.frames.0.lock().unwrap().first().cloned().unwrap_or_default()
    }
    fn click_row(&mut self, row: NodeId) {
        self.tick(1000); // the loop throttles activations that follow each other too closely
        let layout = self.el.layout_engine.last_layout.clone().unwrap();
        let (ox, oy) = layout.get_centering_offset(&self.el.doc, 80, 24);
        let r = layout.nodes.get(&row).unwrap().cells();
        let t = MonoTime::from_duration(Duration::from_millis(self.now));
        // mouse cells are 1-based screen cells
        let (col, y) = (ox + r.x + 2, oy + r.y + 1);
        for action in [MouseAction::Press, MouseAction::Release] {
            self.el.handle_event(InputEvent::MouseEvent(MouseInput { col, row: y, button: MouseButton::Left, action, modifiers: Default::default() }), t);
        }
        self.tick(30);
    }
}

fn b(id: &str, status: &str, dur: &str) -> serde_json::Value {
    let class = match status { "failed" => "failed", "ok" => "pass", _ => "" };
    serde_json::json!({"id": id, "cells": [id, {"t": status, "c": class}, dur]})
}

#[test]
fn live_table_rows_replaced_appended_removed() {
    let mut r = rig(PAGE);
    assert!(r.rows().is_empty(), "no data yet: only the head row");
    r.patch("builds", vec![b("b-1", "queued", "-"), b("b-2", "running", "4s"), b("b-3", "ok", "1m 2s")]);
    assert_eq!(r.texts(), vec![vec!["b-1", "queued", "-"], vec!["b-2", "running", "4s"], vec!["b-3", "ok", "1m 2s"]]);
    let first = r.rows();
    let screen = r.screen();
    assert!(screen.contains("b-3") && screen.contains("1m 2s"), "{screen}");

    // A new build on top, and b-2 turns failed: b-1 and b-3 keep their nodes, b-2 is rebuilt with its class.
    r.patch("builds", vec![b("b-4", "queued", "-"), b("b-1", "queued", "-"), b("b-2", "failed", "9s"), b("b-3", "ok", "1m 2s")]);
    let second = r.rows();
    assert_eq!(second.iter().map(|x| x.1[0].as_str()).collect::<Vec<_>>(), ["b-4", "b-1", "b-2", "b-3"]);
    assert_eq!(second[1].0, first[0].0, "an unchanged row keeps its nodes");
    assert_eq!(second[3].0, first[2].0, "an unchanged row keeps its nodes");
    assert_ne!(second[2].0, first[1].0, "a changed row is rebuilt");
    let status_cell = r.el.doc.arena.get(second[2].0).unwrap().children[1];
    let cell = r.el.doc.arena.get(status_cell).unwrap();
    assert_eq!(cell.attrs.class, vec!["failed".to_string()]);
    assert_eq!(cell.style.bg, AnsiColor::TrueColor(0xc0, 0x39, 0x2b), "the class resolves against the page stylesheet");
    let text = r.el.doc.arena.get(cell.children[0]).unwrap();
    assert_eq!(text.style.fg, AnsiColor::TrueColor(255, 255, 255), "the cell colour reaches its text");

    // Removed.
    r.patch("builds", vec![b("b-3", "ok", "1m 2s")]);
    assert_eq!(r.texts().len(), 1);
    r.patch("builds", vec![]);
    assert!(r.rows().is_empty());
}

#[test]
fn live_updates_do_not_leak_arena_nodes() {
    let mut r = rig(PAGE);
    let items = |n: usize, tag: &str| (0..n).map(|i| b(&format!("b-{i}"), tag, &format!("{i}s"))).collect::<Vec<_>>();
    r.patch("builds", items(40, "queued"));
    let baseline = r.live_nodes();
    for round in 0..30 {
        r.patch("builds", items(40, if round % 2 == 0 { "running" } else { "ok" }));
    }
    assert_eq!(r.live_nodes(), baseline, "30 full rebuilds of 40 rows leave the arena where it was");
    r.patch("builds", vec![]);
    assert!(r.live_nodes() < baseline / 4, "an empty list frees the rows");
}

#[test]
fn a_click_on_a_row_that_came_with_a_patch_dispatches_its_action() {
    let mut r = rig(PAGE);
    r.patch("builds", vec![b("b-1", "ok", "1s")]);
    r.patch("builds", vec![b("b-9", "queued", "-"), b("b-1", "ok", "1s")]);
    let row = r.rows()[0].0;
    assert_eq!(r.el.doc.arena.get(row).unwrap().attrs.event_htmx.as_deref(), Some("open_build:b-9"));
    r.click_row(row);
    assert_eq!(r.actions.lock().unwrap().as_slice(), ["open_build:b-9"], "the parent map was rebuilt after the patch");
    let old = r.rows()[1].0;
    r.click_row(old);
    assert_eq!(r.actions.lock().unwrap().last().map(String::as_str), Some("open_build:b-1"));
}

#[test]
fn focus_follows_the_record_when_its_row_is_rebuilt() {
    let mut r = rig(PAGE);
    r.patch("builds", vec![b("b-1", "queued", "-"), b("b-2", "queued", "-")]);
    let second = r.rows()[1].0;
    r.el.focused_node = Some(second);
    r.patch("builds", vec![b("b-1", "queued", "-"), b("b-2", "ok", "3s")]);
    let now = r.rows()[1].0;
    assert_ne!(now, second);
    assert_eq!(r.el.focused_node, Some(now), "the focus moved to the rebuilt row of the same record");
    // A removed record: focus lands on a live focusable node, never on a freed or reused slot of another row by accident.
    r.patch("builds", vec![b("b-1", "queued", "-")]);
    let f = r.el.focused_node.unwrap();
    assert!(r.el.doc.arena.get(f).is_some());
    assert_eq!(r.el.doc.arena.get(f).unwrap().attrs.event_htmx.as_deref(), Some("open_build:b-1"));
}

#[test]
fn hostile_row_data_cannot_choose_an_action_or_a_style() {
    let mut r = rig(PAGE);
    r.patch(
        "builds",
        vec![
            serde_json::json!({"id": "x;set:admin=1", "cells": ["evil"]}),
            serde_json::json!({"id": "page.thtml", "cells": ["page"]}),
            serde_json::json!({"id": "open:http", "cells": ["open"]}),
            serde_json::json!({"id": "a,b", "cells": ["comma"]}),
            serde_json::json!({"id": "ok-1", "class": "a b c d e!", "cells": [{"t": "x", "c": "pass fail <script> x y"}]}),
        ],
    );
    for (row, cells) in r.rows().into_iter().take(4) {
        assert!(r.el.doc.arena.get(row).unwrap().attrs.event_htmx.is_none(), "{cells:?} is not clickable");
    }
    let (good, _) = r.rows()[4].clone();
    let g = r.el.doc.arena.get(good).unwrap();
    assert_eq!(g.attrs.event_htmx.as_deref(), Some("open_build:ok-1"));
    assert_eq!(g.attrs.class, vec!["a".to_string(), "b".to_string(), "c".to_string()], "at most 3 classes, only [A-Za-z0-9_-]");
    let cell = r.el.doc.arena.get(g.children[0]).unwrap();
    assert_eq!(cell.attrs.class, vec!["pass".to_string(), "fail".to_string(), "x".to_string()]);
    assert!(r.session.state.read().get("admin").is_none());
}

#[test]
fn item_formats_and_bad_items_are_visible() {
    let mut r = rig(PAGE);
    r.patch(
        "builds",
        vec![
            serde_json::json!("b-1\tcore\t3s"),            // plain tab separated
            serde_json::json!(["b-2", "core", 4, true, null]), // array: numbers, bools, null
            serde_json::json!({"id": 7, "cells": ["n", 1.5]}), // numeric id is not a valid action id? (digits are)
            serde_json::json!("{not json"),
            serde_json::json!("just text"),
        ],
    );
    let t = r.texts();
    assert_eq!(t[0], ["b-1", "core", "3s"]);
    assert_eq!(t[1], ["b-2", "core", "4", "true", ""]);
    assert_eq!(t[2], ["n", "1.5"]);
    assert_eq!(t[3], ["{not json"], "a bad item is shown, not dropped");
    assert_eq!(t[4], ["just text"]);
    assert_eq!(r.el.doc.arena.get(r.rows()[2].0).unwrap().attrs.event_htmx.as_deref(), Some("open_build:7"));
}

#[test]
fn duplicate_items_are_separate_rows() {
    let mut r = rig(PAGE);
    r.patch("builds", vec![b("b-1", "ok", "1s"), b("b-1", "ok", "1s"), b("b-1", "ok", "1s")]);
    let rows = r.rows();
    assert_eq!(rows.len(), 3);
    let ids: std::collections::HashSet<NodeId> = rows.iter().map(|x| x.0).collect();
    assert_eq!(ids.len(), 3, "three identical items are three distinct row nodes");
    let mut sorted: Vec<_> = r.el.doc.arena.get(r.body()).unwrap().children.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), 3, "no node appears twice in the body");
    r.patch("builds", vec![b("b-1", "ok", "1s")]);
    assert_eq!(r.rows().len(), 1);
}

#[test]
fn huge_lists_are_capped_and_say_so() {
    let mut r = rig(PAGE);
    // The patch limit is 1000 items; a state set around it (a script, an action) may be longer.
    let list: Vec<String> = (0..3000).map(|i| format!("r{i}\tx\ty")).collect();
    r.session.state.write().set("builds".into(), oxiterm_core::state::StateValue::List(list));
    let t = MonoTime::from_duration(Duration::from_millis(r.now));
    r.el.handle_event(InputEvent::StatePatched, t);
    r.tick(30);
    let rows = r.texts();
    assert_eq!(rows.len(), 1001, "1000 rows and the notice");
    assert_eq!(rows[1000], ["(+2000 rows not shown)"]);
    // 64 columns x 1000 rows = 64,000 cells is over the cell budget: rows stop at 20,000 cells.
    let wide: Vec<String> = (0..1000).map(|_| vec!["c"; 64].join("\t")).collect();
    r.session.state.write().set("builds".into(), oxiterm_core::state::StateValue::List(wide));
    r.el.handle_event(InputEvent::StatePatched, t);
    r.tick(30);
    let rows = r.texts();
    let cells: usize = rows.iter().map(Vec::len).sum();
    assert!(cells <= 20_000 + 1, "cell budget: {cells}");
    assert!(rows.last().unwrap()[0].contains("rows not shown"));
}

#[test]
fn very_long_and_wide_cells_are_cut() {
    let mut r = rig(PAGE);
    r.patch("builds", vec![serde_json::json!({"id": "w", "cells": ["x".repeat(5000), "日".repeat(100), "a\u{1b}[2Jb\u{202e}c"]})]);
    let t = &r.texts()[0];
    assert!(t[0].chars().count() <= 12 && t[0].ends_with('~'), "{:?}", t[0]);
    assert!(t[1].ends_with('~'));
    assert_eq!(t[2], "a [2Jbc", "control and bidi characters are neutralised");
}

#[test]
fn page_reload_resets_the_table_cache() {
    let mut r = rig(PAGE);
    r.patch("builds", vec![b("b-1", "ok", "1s")]);
    let doc = {
        let src = MemPageSource::new([("index.thtml", PAGE)]);
        let p = src.page_at(Path::new("index.thtml"));
        src.load(&p, RenderMode::Tui).unwrap()
    };
    r.el.update_doc(doc);
    assert!(r.rows().is_empty());
    r.patch("builds", vec![b("b-1", "ok", "1s")]);
    assert_eq!(r.rows().len(), 1, "a fresh document gets fresh rows");
}


#[test]
fn the_demo_page_buttons_show_their_rows_at_once() {
    const DEMO: &str = include_str!("../../examples/demos/table.thtml");
    let mut r = rig(DEMO);
    let doc = &r.el.doc;
    let find = |text: &str| doc.arena.iter().find(|(_, n)| n.text.as_deref() == Some(text)).map(|(i, n)| (i, n.attrs.event_htmx.clone().unwrap())).unwrap();
    let (add, add_action) = find("[add a build]");
    let (clear, clear_action) = find("[clear]");
    let generated = |r: &Rig| {
        let body = r.el.doc.arena.iter().find(|(_, n)| n.attrs.table_role == Some(TableRole::Table) && n.attrs.rows.is_some()).map(|(i, _)| i).unwrap();
        let body = r.el.doc.arena.get(body).unwrap().children.iter().copied().find(|c| r.el.doc.arena.get(*c).unwrap().attrs.table_role == Some(TableRole::Body)).unwrap();
        r.el.doc.arena.get(body).unwrap().children.len()
    };
    assert_eq!(generated(&r), 2, "the two static rows of the demo");
    r.el.handle_htmx_target(add, &add_action);
    assert_eq!(generated(&r), 3, "an append: shows its row without waiting for a patch");
    r.el.handle_htmx_target(add, &add_action);
    assert_eq!(generated(&r), 4);
    r.el.handle_htmx_target(clear, &clear_action);
    assert_eq!(generated(&r), 2, "clear: removes the generated rows");
}

#[test]
fn a_table_inside_a_for_template_is_refused() {
    let page = r#"<screen><for each="k"><table rows="builds"><tr><td>a</td></tr></table></for></screen>"#;
    let r = rig(page);
    // The expansion refuses the template (a clone per item would leak rows and cache entries): the page stays up.
    assert!(r.el.doc.arena.iter().filter(|(_, n)| n.attrs.table_role == Some(TableRole::Table)).count() <= 1);
}

#[test]
fn the_not_shown_notice_cannot_be_forged_by_an_item() {
    let mut r = rig(PAGE);
    let forged = "\u{0}more:5".to_string();
    r.patch("builds", vec![serde_json::json!(forged), serde_json::json!("b\tx\ty")]);
    assert_eq!(r.texts().len(), 2, "two ordinary items, no notice");
    let list: Vec<String> = (0..1005).map(|i| format!("r{i}")).collect();
    r.session.state.write().set("builds".into(), oxiterm_core::state::StateValue::List(list));
    let t = MonoTime::from_duration(Duration::from_millis(r.now));
    r.el.handle_event(InputEvent::StatePatched, t);
    r.tick(30);
    assert_eq!(r.texts().last().unwrap(), &vec!["(+5 rows not shown)".to_string()]);
    let n_before = r.live_nodes();
    r.el.handle_event(InputEvent::StatePatched, t);
    r.tick(30);
    assert_eq!(r.live_nodes(), n_before, "an unchanged list rebuilds nothing, notice included");
}

/// Prints the cost of the three screens' worst case (500 builds, 6 columns): the first patch, a status
/// change in one row, a new build on top. Run with `--release -- --nocapture` for the numbers in the spec;
/// the assertion only guards against a runaway.
#[test]
fn live_update_cost_of_a_500_row_build_list() {
    let mut r = rig(PAGE);
    let items = |n: usize, changed: Option<usize>| -> Vec<serde_json::Value> {
        (0..n)
            .map(|i| {
                let st = if Some(i) == changed { "failed" } else { "ok" };
                serde_json::json!({"id": format!("b-{}", 1000 + i), "cells": [format!("b-{}", 1000 + i), "core", "avx2", {"t": st, "c": "pass"}, format!("{}m {}s", i % 9, i % 60), "2026-12-18 09:41"]})
            })
            .collect()
    };
    let time = |r: &mut Rig, label: &str, items: Vec<serde_json::Value>| {
        let t = std::time::Instant::now();
        r.patch("builds", items);
        let d = t.elapsed();
        eprintln!("U.Table 500 rows, {label}: {d:?} (patch + 2 ticks, includes the render)");
        d
    };
    let first = time(&mut r, "first patch", items(500, None)); // the patch limit is 1000 items
    let one = time(&mut r, "one status changed", items(500, Some(250)));
    let top = {
        let mut v = items(500, Some(250));
        v.insert(0, serde_json::json!({"id": "b-9999", "cells": ["b-9999", "ui", "sse2", "queued", "-", "now"]}));
        time(&mut r, "a build added on top", v)
    };
    assert!(first.as_secs() < 30 && one.as_secs() < 30 && top.as_secs() < 30);
    let t = std::time::Instant::now();
    r.patch("builds", items(500, Some(250)));
    eprintln!("U.Table 500 rows, unchanged list: {:?}", t.elapsed());
}

// ---------------------------------------------------------------------------------------------
// BAD ACTOR round (docs/stages/U.Table/bad-actor.md)
// ---------------------------------------------------------------------------------------------

fn set_list_and_expand(r: &mut Rig, key: &str, list: Vec<String>) {
    r.session.state.write().set(key.into(), oxiterm_core::state::StateValue::List(list));
    let t = MonoTime::from_duration(Duration::from_millis(r.now));
    r.el.handle_event(InputEvent::StatePatched, t);
    r.tick(30);
}

/// Every child of the body is a live node and appears once.
fn assert_body_sound(r: &Rig) {
    let kids = r.el.doc.arena.get(r.body()).unwrap().children.clone();
    let mut uniq = kids.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), kids.len(), "a node is listed twice in the body");
    assert!(kids.iter().all(|k| r.el.doc.arena.get(*k).is_some()), "the body lists a freed node");
}

fn wide_page(cols: usize) -> String {
    let head: String = (0..cols).map(|i| format!("<th>h{i}</th>")).collect();
    format!("<screen><table rows=\"builds\" row-action=\"open_build\" max-col=\"4\"><tr>{head}</tr></table></screen>")
}

/// BA-UT-01: the cell budget of the next expansion counted the rows the previous expansion
/// generated, so a list of more than about 10,000 cells lost rows on every second patch (the
/// table flickered between two lengths and rebuilt hundreds of rows each time).
#[test]
fn bad_actor_cell_budget_does_not_count_generated_rows() {
    let mut r = rig(&wide_page(30));
    let list: Vec<String> = (0..500).map(|i| (0..30).map(|c| format!("{i}.{c}")).collect::<Vec<_>>().join("\t")).collect();
    for pass in 0..4 {
        set_list_and_expand(&mut r, "builds", list.clone());
        assert_eq!(r.rows().len(), 500, "pass {pass}: 15,000 cells fit the 20,000-cell budget");
        assert_body_sound(&r);
    }
}

/// BA-UT-01 (second half): a list over the budget shows the same rows and the same notice on every
/// pass; the notice never becomes a "static" row, and the body never lists a freed node.
#[test]
fn bad_actor_over_budget_list_is_stable_and_the_body_stays_sound() {
    let mut r = rig(&wide_page(20));
    let list: Vec<String> = (0..1000).map(|i| (0..20).map(|c| format!("{i}.{c}")).collect::<Vec<_>>().join("\t")).collect();
    let mut first = None;
    for pass in 0..5 {
        set_list_and_expand(&mut r, "builds", list.clone());
        assert_body_sound(&r);
        let n = r.rows().len();
        assert_eq!(*first.get_or_insert(n), n, "pass {pass}: the row count changed for the same list");
        assert!(r.texts().last().unwrap()[0].contains("rows not shown"));
    }
    set_list_and_expand(&mut r, "builds", vec!["x\ty".into()]);
    assert_body_sound(&r);
    assert_eq!(r.texts(), vec![vec!["x".to_string(), "y".to_string()]], "no stale notice is left behind");
}

/// BA-UT-02: two data-bound tables. The focused row of table A goes away in the same patch that
/// adds a row to table B; the arena hands A's freed ids to B's new row (the free list is LIFO, a
/// row of the same shape gets the very same ids), and the focus stayed on that id: Enter would
/// fire table B's action for a record the user never selected.
#[test]
fn bad_actor_focus_never_lands_on_another_tables_row_through_a_reused_id() {
    const TWO: &str = r#"<screen>
<button event-htmx="noop:x">first</button>
<table rows="a" row-action="open_a"><tr><th>a</th></tr></table>
<table rows="b" row-action="delete_b"><tr><th>b</th></tr></table>
</screen>"#;
    let mut r = rig(TWO);
    let t = |r: &Rig| MonoTime::from_duration(Duration::from_millis(r.now));
    let at = t(&r);
    r.el.handle_event(InputEvent::PushPatch(AppPatch(serde_json::json!({"a": [{"id": "a1", "cells": ["one"]}], "b": []}))), at);
    r.tick(30);
    let a_row = r.el.doc.arena.iter().find(|(_, n)| n.attrs.event_htmx.as_deref() == Some("open_a:a1")).map(|(i, _)| i).unwrap();
    r.el.focused_node = Some(a_row);
    let at = t(&r);
    r.el.handle_event(InputEvent::PushPatch(AppPatch(serde_json::json!({"a": [], "b": [{"id": "b1", "cells": ["two"]}]}))), at);
    r.tick(30);
    let f = r.el.focused_node.and_then(|f| r.el.doc.arena.get(f)).and_then(|n| n.attrs.event_htmx.clone());
    assert_ne!(f.as_deref(), Some("delete_b:b1"), "the focus moved to another table's row through a reused node id");
    assert_eq!(f.as_deref(), Some("noop:x"), "a removed record gives the focus back to the first focusable node");
}

/// BA-UT-03: `restore_baselines` of the animation controller writes the stored transition targets
/// of a freed node into whatever node later takes its id: a new cell inherited the width of the
/// row it replaced.
#[test]
fn bad_actor_a_reused_id_does_not_inherit_an_animated_style() {
    const PAGE_T: &str = r#"<screen><style>
td { transition: width 300ms; }
.dim { width: 3; }
</style>
<table rows="builds" row-action="open_build"><tr><th>a</th><th>b</th></tr></table>
</screen>"#;
    let mut r = rig(PAGE_T);
    let item = |id: &str, class: &str| serde_json::json!({"id": id, "cells": [{"t": id, "c": class}, "y"]});
    r.patch("builds", vec![item("a", "dim")]);
    r.tick(1000);
    r.patch("builds", vec![item("b", "")]);
    r.tick(1000);
    r.patch("builds", vec![item("b", ""), item("c", "")]);
    r.tick(1000);
    r.patch("builds", vec![item("b", ""), item("c", "")]);
    r.tick(1000);
    let animated: Vec<_> = r.el.doc.arena.iter().filter(|(_, n)| n.style.width.is_some()).map(|(i, n)| (i, n.attrs.class.clone(), n.style.width)).collect();
    assert!(animated.is_empty(), "no node has the `dim` class any more, yet some carry its width: {animated:?}");
}

/// A `<table rows>` anywhere inside a `<for>` template is refused when the template is expanded
/// (the original test never gave the `<for>` a list, so it never expanded).
#[test]
fn bad_actor_a_table_nested_in_a_for_template_is_refused_when_it_expands() {
    let page = r#"<screen><for each="k"><box><table rows="builds"><tr><td>a</td></tr></table></box></for></screen>"#;
    let mut r = rig(page);
    r.patch("k", vec![serde_json::json!("1"), serde_json::json!("2"), serde_json::json!("3")]);
    r.patch("builds", vec![serde_json::json!("x")]);
    let tables = r.el.doc.arena.iter().filter(|(_, n)| n.attrs.table_role == Some(TableRole::Table)).count();
    assert_eq!(tables, 1, "the template was not cloned per item");
}

/// Random patch sequences, several per frame (so freed ids are reused before the next layout, while
/// the Taffy tree still maps them to the old nodes), on two tables with hover styles. Debug builds
/// cross-check every incremental layout against a rebuild; the body must stay sound and no live
/// node may be lost or leaked.
#[test]
fn bad_actor_random_patches_between_frames_keep_layout_and_arena_sound() {
    const TWO: &str = r#"<screen><style>
tr:hover { background: #333333; }
.a { color: #ff0000; }
.w { width: 6; }
</style>
<table rows="a" row-action="open_a" max-col="8"><tr><th>x</th><th align="right">y</th></tr><tr><td>static</td><td>row</td></tr></table>
<table rows="b" row-action="set:pick={id}"><tr><th class="w">p</th></tr></table>
</screen>"#;
    let mut r = rig(TWO);
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let item = |next: &mut dyn FnMut(u64) -> u64| -> serde_json::Value {
        match next(5) {
            0 => serde_json::json!(format!("t{}\t{}", next(6), "日本".repeat(next(4) as usize))),
            1 => serde_json::json!(["c", {"t": "z".repeat(next(30) as usize), "c": if next(2) == 0 { "a" } else { "w" }}, next(100)]),
            2 => serde_json::json!({"id": format!("r{}", next(8)), "class": "a", "cells": (0..next(5)).map(|i| i.to_string()).collect::<Vec<_>>()}),
            3 => serde_json::json!("{broken"),
            _ => serde_json::json!({"id": format!("r{}", next(8)), "cells": ["\u{200d}\u{301}x", "e\u{301}"]}),
        }
    };
    let base = r.live_nodes();
    for round in 0..60 {
        for _ in 0..=next(3) {
            let a: Vec<_> = (0..next(12)).map(|_| item(&mut next)).collect();
            let b: Vec<_> = (0..next(6)).map(|_| item(&mut next)).collect();
            let t = MonoTime::from_duration(Duration::from_millis(r.now));
            r.el.handle_event(InputEvent::PushPatch(AppPatch(serde_json::json!({"a": a, "b": b}))), t);
        }
        // Move the pointer over some row now and then: hover swaps must survive freed ids.
        if round % 3 == 0 {
            let t = MonoTime::from_duration(Duration::from_millis(r.now));
            r.el.handle_event(InputEvent::MouseEvent(MouseInput { col: 3, row: 3 + (round % 7) as u16, button: MouseButton::None, action: MouseAction::Move, modifiers: Default::default() }), t);
        }
        r.tick(30);
        let bodies: Vec<NodeId> = r.el.doc.arena.iter().filter(|(_, n)| n.attrs.table_role == Some(TableRole::Body)).map(|(i, _)| i).collect();
        for b in bodies {
            let kids = r.el.doc.arena.get(b).unwrap().children.clone();
            assert!(kids.iter().all(|k| r.el.doc.arena.get(*k).is_some()), "round {round}: a body lists a freed node");
        }
        if let Some(f) = r.el.focused_node {
            assert!(r.el.doc.arena.get(f).is_some_and(|n| n.attrs.event_htmx.is_some()), "round {round}: focus on a dead or inert node");
        }
    }
    let t = MonoTime::from_duration(Duration::from_millis(r.now));
    r.el.handle_event(InputEvent::PushPatch(AppPatch(serde_json::json!({"a": [], "b": []}))), t);
    r.tick(30);
    assert_eq!(r.live_nodes(), base, "every generated node was freed");
}
