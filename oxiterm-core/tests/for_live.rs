//! Live `<for each>`: a list key that is absent, empty, then filled by App Server patches, inside a
//! scroll box, and repeated whole-list pushes (bug report: the template node showed as a literal
//! `{item}` and the items lay side by side).
#![allow(clippy::pedantic, clippy::too_many_lines)]

use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use oxiterm_core::clock::{FakeClock, MonoTime};
use oxiterm_core::event_loop::EventLoop;
use oxiterm_core::events::EventBus;
use oxiterm_core::loop_io::{LoopHandles, LoopHost, MemoryQueue};
use oxiterm_core::page_source::{MemPageSource, PageError, PageRef, PageSource};
use oxiterm_core::session_state::{PtyDimensions, SessionState};
use oxiterm_proto::input::{AppPatch, InputEvent};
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

struct Rig {
    el: EventLoop,
    clock: FakeClock,
    frames: Frames,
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
    el.prepare_session();
    let mut r = Rig { el, clock, frames, now: 0 };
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
    /// An App Server patch (a JSON object of state keys).
    fn patch(&mut self, p: serde_json::Value) {
        let t = MonoTime::from_duration(Duration::from_millis(self.now));
        self.el.handle_event(InputEvent::PushPatch(AppPatch(p)), t);
        self.tick(30);
        self.tick(30);
    }
    fn screen(&self) -> String {
        self.frames.0.lock().unwrap().first().cloned().unwrap_or_default()
    }
}

const PAGE: &str = r##"<screen>
<style>
.txt { fg: #d7dde5; height: 1; }
.dim { fg: #8492a3; height: 1; }
</style>
<box style="flex-direction: column; width: 80; height: 24;">
<box bind-show="screen=build" style="flex-direction: column; height: 20; padding-left: 1; padding-right: 1; padding-top: 1;">
  <text class="dim" bind-state="d_info"> </text>
  <box style="flex: 1; flex-direction: column; overflow-y: scroll; scroll-anchor: end; border-style: rounded; border-color: #3d5166; padding-left: 1;">
    <text class="dim" bind-show="log_note" bind-state="log_note"> </text>
    <for each="log"><text class="txt mono">{item}</text></for>
  </box>
</box>
</box>
</screen>"##;

fn lines(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("   Compiling crate-{i} v0.0.0")).collect()
}

/// The text rows inside the frame of the log box (border columns and blank rows dropped).
fn log_rows(r: &Rig) -> Vec<String> {
    r.screen()
        .lines()
        .filter_map(|l| l.trim().strip_prefix('│').and_then(|x| x.strip_suffix('│')).map(|x| x.trim().to_string()))
        .filter(|x| !x.is_empty())
        .collect()
}

#[test]
fn key_absent_then_empty_then_filled() {
    let mut r = rig(PAGE);
    // Key absent, `screen` not "build": the block is hidden.
    assert!(!r.screen().contains("{item}"), "{}", r.screen());

    // The /events response: the screen opens, the list is empty, a note shows.
    r.patch(serde_json::json!({"screen": "build", "log": [], "log_note": "Loading..."}));
    assert_eq!(log_rows(&r), ["Loading..."], "{}", r.screen());
    assert!(!r.screen().contains("{item}"));

    // The pushed log: one line per item, the note gone.
    r.patch(serde_json::json!({"log": lines(5), "log_note": ""}));
    let rows = log_rows(&r);
    assert_eq!(rows.len(), 5, "{}", r.screen());
    assert_eq!(rows[0], "Compiling crate-0 v0.0.0");
    assert_eq!(rows[4], "Compiling crate-4 v0.0.0");
    assert!(!r.screen().contains("{item}"));

    // Back to empty.
    r.patch(serde_json::json!({"log": []}));
    assert!(log_rows(&r).is_empty(), "{}", r.screen());
}

#[test]
fn filled_list_without_a_prior_empty_push() {
    let mut r = rig(PAGE);
    r.patch(serde_json::json!({"screen": "build", "log": lines(3)}));
    assert_eq!(log_rows(&r).len(), 3, "{}", r.screen());
    assert!(!r.screen().contains("{item}"));
}

#[test]
fn scroll_anchor_end_shows_the_newest_lines_one_per_row() {
    let mut r = rig(PAGE);
    r.patch(serde_json::json!({"screen": "build", "log": [], "log_note": "Loading..."}));
    r.patch(serde_json::json!({"log": lines(64), "log_note": ""}));
    let rows = log_rows(&r);
    assert!(rows.len() > 5, "many rows are visible, one per line: {}", r.screen());
    assert_eq!(rows.last().unwrap(), "Compiling crate-63 v0.0.0", "{}", r.screen());
    for w in rows.windows(2) {
        let n = |s: &str| s.split("crate-").nth(1).unwrap().split(' ').next().unwrap().parse::<u32>().unwrap();
        assert_eq!(n(&w[1]), n(&w[0]) + 1, "consecutive lines");
    }
    assert!(!r.screen().contains("{item}"));
}

#[test]
fn repeated_full_list_pushes_keep_the_same_screen() {
    let mut r = rig(PAGE);
    r.patch(serde_json::json!({"screen": "build", "log": [], "log_note": "Loading..."}));
    r.patch(serde_json::json!({"log": lines(64), "log_note": ""}));
    let first = r.screen();
    for _ in 0..6 {
        r.patch(serde_json::json!({"log": lines(64)}));
        assert_eq!(r.screen(), first);
    }
    // the list grows by one line per push
    for n in 65..70 {
        r.patch(serde_json::json!({"log": lines(n)}));
        assert_eq!(log_rows(&r).last().unwrap(), &format!("Compiling crate-{} v0.0.0", n - 1));
    }
}

#[test]
fn for_stacks_its_items_unless_the_page_says_row() {
    let page = r#"<screen><style>for { flex-direction: row; }</style><box style="width: 40; height: 3;"><for each="k"><text style="width: 4;">{item}</text></for></box></screen>"#;
    let mut r = rig(page);
    r.patch(serde_json::json!({"k": ["aa", "bb"]}));
    assert!(r.screen().contains("aa") && r.screen().lines().any(|l| l.contains("aa") && l.contains("bb")), "{}", r.screen());
}
