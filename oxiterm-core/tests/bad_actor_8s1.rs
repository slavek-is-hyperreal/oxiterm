//! BAD ACTOR (Opus, D-33) for stage 8.S1 + U.S1: `<script lang="oxs">` in OxiUI pages.
//!
//! `ba_s1_*` tests are findings (they FAIL on f9b8d66 and describe the expected behaviour);
//! `probe_*` tests are attacks that held and stay as regression tests.
//! Report: docs/stages/8.S1/bad-actor.md.
#![allow(clippy::too_many_lines, clippy::doc_markdown, clippy::cast_possible_wrap)]

use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use oxiterm_core::clock::{FakeClock, MonoTime};
use oxiterm_core::event_loop::EventLoop;
use oxiterm_core::events::EventBus;
use oxiterm_core::loop_io::{LoopHandles, LoopHost, MemoryQueue};
use oxiterm_core::page_source::{MemPageSource, PageError, PageRef, PageSource};
use oxiterm_core::session_state::{PtyDimensions, SessionState};
use oxiterm_core::state::StateValue;
use oxiterm_proto::dom::NodeId;
use oxiterm_proto::input::InputEvent;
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

/// Records every control character that reached a rendered cell.
#[derive(Clone, Default)]
struct CaptureSink {
    controls: Arc<StdMutex<Vec<char>>>,
    frames: Arc<StdMutex<usize>>,
    text: Arc<StdMutex<String>>,
}
impl FrameSink for CaptureSink {
    fn send_frame(&mut self, _front: &CellBuffer, back: &CellBuffer) -> anyhow::Result<bool> {
        *self.frames.lock().unwrap() += 1;
        let mut t = String::new();
        for c in &back.cells {
            if c.ch.is_control() {
                self.controls.lock().unwrap().push(c.ch);
            }
            t.push(c.ch);
        }
        *self.text.lock().unwrap() = t;
        Ok(true)
    }
}

struct MutablePageSource {
    inner: StdMutex<MemPageSource>,
}

impl MutablePageSource {
    fn new(pages: &[(&str, &str)], scripts: &[(&str, &str)]) -> Self {
        Self {
            inner: StdMutex::new(MemPageSource::with_dirs_and_assets(
                pages.iter().copied(),
                std::iter::empty::<&str>(),
                scripts.iter().copied(),
            )),
        }
    }

    fn replace(&self, pages: &[(&str, &str)], scripts: &[(&str, &str)]) {
        *self.inner.lock().unwrap() = MemPageSource::with_dirs_and_assets(
            pages.iter().copied(),
            std::iter::empty::<&str>(),
            scripts.iter().copied(),
        );
    }
}

impl PageSource for MutablePageSource {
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

fn make_loop_with_sink(
    source: Arc<dyn PageSource>,
    start_page: &str,
    sink: Box<dyn FrameSink>,
    session_id: usize,
) -> (EventLoop, Arc<SessionState>, FakeClock) {
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(session_id, Arc::new(clock.clone())));
    *session.dims.write() = PtyDimensions::clamped(80, 24);
    let page = source.resolve(None, start_page, false).unwrap();
    let doc = source.load(&page, RenderMode::Tui).unwrap();
    let q = MemoryQueue::new(64);
    let handles = LoopHandles {
        state: Arc::clone(&session),
        events_in: Arc::new(Mutex::new(q.clone())),
        events_out: Arc::new(q),
        host: Arc::new(NoopHost),
    };
    let mut el = EventLoop::new(handles, Arc::new(EventBus::new()), sink, source, doc);
    el.clock = Arc::new(clock.clone());
    el.source_path = Some(page.actual);
    el.base_source_path = Some(page.base);
    el.prepare_session();
    (el, session, clock)
}

fn make_loop(source: Arc<dyn PageSource>, start_page: &str) -> (EventLoop, Arc<SessionState>, FakeClock) {
    make_loop_with_sink(source, start_page, Box::new(CaptureSink::default()), 1)
}

fn page_loop(page: &str) -> (EventLoop, Arc<SessionState>, FakeClock) {
    let src = Arc::new(MutablePageSource::new(&[("index.thtml", page)], &[]));
    make_loop(src, "index.thtml")
}

fn at(ms: u64) -> MonoTime {
    MonoTime::from_duration(Duration::from_millis(ms))
}

fn advance(el: &mut EventLoop, clock: &FakeClock, ms: u64) {
    let t = at(ms);
    clock.set(t);
    el.tick(t);
}

fn int(session: &SessionState, key: &str) -> Option<i64> {
    match session.state.read().get(key) {
        Some(StateValue::Int(v)) => Some(*v),
        _ => None,
    }
}

fn has_banner(el: &EventLoop) -> bool {
    el.doc
        .arena
        .iter()
        .any(|(_, n)| n.attrs.id.as_deref() == Some("oxs-diagnostic-banner"))
}

/// A page whose script burns `iters` loop iterations in action `burn`.
fn burn_page(iters: u32) -> String {
    format!(
        r#"<screen>
  <script lang="oxs">
    import {{ Ui }} from "host:ui";
    function burn(n: i32): i64 {{
      let acc: i64 = 0i64;
      for (const i of range(0, n)) {{
        acc = acc +% (i as i64);
      }}
      return acc;
    }}
    export function main(ui: Ui): void {{
      ui.on_action("burn", (_a: string) => {{
        ui.set_i64("burned", burn({iters}));
      }});
    }}
  </script>
  <text bind-state="burned">0</text>
</screen>"#
    )
}

/// Calibration helper (not a finding): the number of loop iterations of `burn` that fit in one
/// `fuel_per_call` (10M). Printed so the backlog tests below can be sized.
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: fuel calibration, run with --release")]
fn calibrate_burn_iterations_per_call() {
    let (mut lo, mut hi) = (1_000u32, 50_000_000u32);
    while hi - lo > hi / 100 {
        let mid = lo + (hi - lo) / 2;
        let (mut el, _s, _c) = page_loop(&burn_page(mid));
        assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
        el.handle_htmx_target(NodeId(0), "burn");
        if el.script.is_poisoned() {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    eprintln!("BURN_ITERS_PER_CALL ~= {lo}");
}

// ---------------------------------------------------------------------------------------------
// Liveness
// ---------------------------------------------------------------------------------------------

/// BA-S1-01: a `set_timeout(0)` callback that re-arms itself keeps `next_deadline` at "now"
/// forever. A driver that ticks whenever the deadline has passed never sleeps: one page script
/// pins a server core (no minimum delay, no per-tick cap on re-armed timers).
#[test]
fn ba_s1_01_zero_timeout_rearm_never_lets_the_loop_sleep() {
    let page = r#"<screen>
  <script lang="oxs">
    import { Ui, Timer } from "host:ui";
    let fires: i64 = 0i64;
    function arm(ui: Ui): void {
      ui.set_timeout(0u32, (_t: Timer, _now: i64) => {
        fires = fires + 1i64;
        ui.set_i64("fires", fires);
        arm(ui);
      });
    }
    export function main(ui: Ui): void {
      ui.set_i64("fires", 0i64);
      arm(ui);
    }
  </script>
  <text bind-state="fires">0</text>
</screen>"#;
    let (mut el, session, clock) = page_loop(page);
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    let now = at(10);
    clock.set(now);
    // A driver loop: tick while the script's deadline has passed. The clock never moves.
    let mut spins = 0u32;
    for _ in 0..2000 {
        match el.script.next_deadline_ms() {
            Some(d) if d <= 10 => {
                el.tick(now);
                spins += 1;
            }
            _ => break,
        }
    }
    let fires = int(&session, "fires").unwrap_or(0);
    assert!(
        spins <= 4 && fires <= 4,
        "a self re-arming 0 ms timeout ran {fires} times in {spins} ticks at one instant \
         (next_deadline stays at now: the session loop never sleeps)"
    );
}

/// BA-S1-02: `cancel_timer` does not suppress an `OnTimer` that is already queued. Interval A
/// cancels interval B (both due at the same tick); B's callback still runs after its cancel
/// returned `Ok` (JS `clearTimeout` semantics: a cancelled timer never fires).
#[test]
fn ba_s1_02_cancelled_interval_still_fires_in_the_same_tick() {
    let page = r#"<screen>
  <script lang="oxs">
    import { Ui, Timer } from "host:ui";
    let bTimer: Timer | null = null;
    let aRuns: i64 = 0i64;
    let bRuns: i64 = 0i64;
    export function main(ui: Ui): void {
      ui.set_i64("a_runs", 0i64);
      ui.set_i64("b_runs", 0i64);
      ui.set_interval(100u32, (_t: Timer, _now: i64) => {
        aRuns = aRuns + 1i64;
        ui.set_i64("a_runs", aRuns);
        const b = bTimer;
        if (b !== null) {
          ui.cancel_timer(b);
          bTimer = null;
        }
      });
      const rb = ui.set_interval(100u32, (_t: Timer, _now: i64) => {
        bRuns = bRuns + 1i64;
        ui.set_i64("b_runs", bRuns);
      });
      if (rb.kind === "ok") {
        bTimer = rb.value;
      }
    }
  </script>
  <text bind-state="a_runs">0</text>
  <text bind-state="b_runs">0</text>
</screen>"#;
    let (mut el, session, clock) = page_loop(page);
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    advance(&mut el, &clock, 100);
    advance(&mut el, &clock, 200);
    advance(&mut el, &clock, 300);
    assert!(!el.script.is_poisoned(), "{:?}", el.script.last_error());
    assert_eq!(int(&session, "a_runs"), Some(3));
    assert_eq!(
        int(&session, "b_runs"),
        Some(0),
        "interval B was cancelled by A before B's callback ran, yet B's callback ran"
    );
}

// ---------------------------------------------------------------------------------------------
// State keys and capability scope
// ---------------------------------------------------------------------------------------------

/// BA-S1-03: `state-keys="..."` is meant to be the page's explicit list of keys the script may
/// see; `set_*` ignores it. A script limited to `a` overwrites the App Server's `role` in the
/// session StateManager (it is sent back to the App Server on the next dispatch if bound).
#[test]
fn ba_s1_03_set_outside_state_keys_overwrites_app_server_key() {
    use oxiterm_proto::input::AppPatch;
    let page = r#"<screen>
  <script lang="oxs" state-keys="a">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void {
      ui.on_action("escalate", (_x: string) => {
        const r = ui.set_str("role", "admin");
        if (r.kind === "err") {
          ui.set_i64("a", r.error as i64);
        }
      });
    }
  </script>
  <text bind-state="role">-</text>
  <text bind-state="a">-</text>
</screen>"#;
    let (mut el, session, clock) = page_loop(page);
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    let t = at(5);
    clock.set(t);
    el.handle_event(InputEvent::PushPatch(AppPatch(serde_json::json!({ "role": "user" }))), t);
    el.tick(t);
    assert_eq!(session.state.read().get("role"), Some(&StateValue::Str("user".into())));
    el.handle_htmx_target(NodeId(0), "escalate");
    assert_eq!(
        session.state.read().get("role"),
        Some(&StateValue::Str("user".into())),
        "a script restricted to state-keys=\"a\" wrote `role` into the session state"
    );
}

/// BA-S1-04: leaving a page removes every key its script ever wrote from the session state,
/// including keys the App Server wrote afterwards. The App Server's `msg` is deleted by a
/// navigation the App Server knows nothing about.
#[test]
fn ba_s1_04_navigation_deletes_key_last_written_by_app_server() {
    use oxiterm_proto::input::AppPatch;
    let a = r#"<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void {
      ui.set_str("msg", "from script");
    }
  </script>
  <text bind-state="msg">-</text>
  <text event-htmx="b.thtml">go</text>
</screen>"#;
    let b = r#"<screen><text bind-state="msg">-</text></screen>"#;
    let src = Arc::new(MutablePageSource::new(&[("index.thtml", a), ("b.thtml", b)], &[]));
    let (mut el, session, clock) = make_loop(src, "index.thtml");
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    let t = at(5);
    clock.set(t);
    el.handle_event(InputEvent::PushPatch(AppPatch(serde_json::json!({ "msg": "from server" }))), t);
    el.tick(t);
    assert_eq!(session.state.read().get("msg"), Some(&StateValue::Str("from server".into())));
    el.handle_htmx_target(NodeId(0), "b.thtml");
    assert_eq!(el.script.active_page_id(), "b.thtml");
    assert_eq!(
        session.state.read().get("msg"),
        Some(&StateValue::Str("from server".into())),
        "navigation removed the App Server's value of `msg`"
    );
}

/// Probe: a page script never gets a host interface other than `host:ui` / `host:log`, and
/// `caps=` narrows even those (also when the module comes from the shared compile cache).
#[test]
fn probe_caps_cannot_be_widened_and_cache_does_not_carry_grants() {
    let state_page = r#"<screen>
  <script lang="oxs">
    import { State } from "host:state";
    export function main(state: State): void {
      state.open("x");
    }
  </script>
  <text>x</text>
</screen>"#;
    let (el, _s, _c) = page_loop(state_page);
    assert!(!el.script.has_live_instance());
    assert!(el.script.last_error().is_some());

    let body = r#"
    import { Ui } from "host:ui";
    import { Log } from "host:log";
    export function main(ui: Ui, log: Log): void {
      ui.set_i64("ran", 1i64);
      log.write(2, "hi");
    }
  "#;
    let wide = format!(r#"<screen><script lang="oxs" caps="ui, log">{body}</script><text bind-state="ran">0</text></screen>"#);
    let narrow = format!(r#"<screen><script lang="oxs" caps="ui, host:state, state, Ui@2">{body}</script><text bind-state="ran">0</text></screen>"#);
    let (el1, s1, _c) = page_loop(&wide);
    assert!(el1.script.has_live_instance(), "{:?}", el1.script.last_error());
    assert_eq!(int(&s1, "ran"), Some(1));
    // Same source (cache hit), narrower caps: refused.
    let (el2, s2, _c) = page_loop(&narrow);
    assert!(!el2.script.has_live_instance());
    assert!(el2.script.last_error().unwrap_or("").contains("host:log"));
    assert_eq!(int(&s2, "ran"), None);
}

/// Probe: two sessions on the same page have separate page state, timers and callbacks.
#[test]
fn probe_two_sessions_same_page_are_isolated() {
    let thtml = include_str!("../../examples/oxs-counter.thtml");
    let oxs = include_str!("../../examples/oxs-counter.oxs");
    let src: Arc<dyn PageSource> = Arc::new(MutablePageSource::new(
        &[("oxs-counter.thtml", thtml)],
        &[("oxs-counter.oxs", oxs)],
    ));
    let (mut a, sa, ca) = make_loop_with_sink(Arc::clone(&src), "oxs-counter.thtml", Box::new(CaptureSink::default()), 1);
    let (mut b, sb, cb) = make_loop_with_sink(src, "oxs-counter.thtml", Box::new(CaptureSink::default()), 2);
    for _ in 0..5 {
        a.handle_htmx_target(NodeId(0), "inc");
    }
    a.handle_htmx_target(NodeId(0), "toggle");
    for step in 1..=4u64 {
        advance(&mut a, &ca, step * 500);
        advance(&mut b, &cb, step * 500);
    }
    assert_eq!(int(&sa, "count"), Some(5));
    assert_eq!(int(&sb, "count"), Some(0));
    assert_eq!(int(&sa, "ticks"), Some(0), "A paused its timer");
    assert!(int(&sb, "ticks").unwrap_or(0) >= 3, "B's timer is its own");
}

/// Probe: `_`-prefixed and over-long keys are denied for get/set/watch/on_change, even when the
/// page lists them in `state-keys`, and the App Server's `_app_token` never reaches the store.
#[test]
fn probe_reserved_keys_denied_even_if_listed() {
    let page = r#"<screen>
  <script lang="oxs" state-keys="_app_token, _username, ok, w1, w2, w3, w4, w5">
    import { Ui } from "host:ui";
    function st(r: Result<void, i32>): i64 {
      switch (r.kind) {
        case "ok":
          return 0i64;
        case "err":
          return r.error as i64;
      }
    }
    export function main(ui: Ui): void {
      ui.set_i64("ok", 0i64);
      ui.set_i64("w1", st(ui.watch("_app_token")));
      ui.set_i64("w2", st(ui.on_change("_username", (_k: string) => {})));
      ui.set_i64("w3", st(ui.set_str("_app_token", "x")));
      const g = ui.get_str("_app_token");
      if (g.kind === "err") {
        ui.set_i64("w4", g.error as i64);
      }
      ui.set_i64("w5", st(ui.watch("not_listed")));
    }
  </script>
  <text bind-state="ok">0</text>
</screen>"#;
    let src = Arc::new(MutablePageSource::new(&[("index.thtml", page)], &[]));
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(1, Arc::new(clock.clone())));
    session.state.write().set("_app_token".into(), StateValue::Str("SECRET".into()));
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
    let mut el = EventLoop::new(handles, Arc::new(EventBus::new()), Box::new(CaptureSink::default()), src, doc);
    el.clock = Arc::new(clock.clone());
    el.source_path = Some(pr.actual);
    el.base_source_path = Some(pr.base);
    el.prepare_session();
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    for k in ["w1", "w2", "w3", "w4", "w5"] {
        assert_eq!(int(&session, k), Some(2), "{k}");
    }
    assert!(el.script.page_state_store().get("index.thtml", "_app_token").is_none());
    assert_eq!(session.state.read().get("_app_token"), Some(&StateValue::Str("SECRET".into())));
}

// ---------------------------------------------------------------------------------------------
// Reload
// ---------------------------------------------------------------------------------------------

/// Probe: reload while an `OnChange` and a due timer are queued for the old instance; the old
/// queue is dropped with the instance, the new one runs, nothing crashes, state is kept.
/// Then a reload of a poisoned instance with a good script recovers it.
#[test]
fn probe_reload_with_queued_events_and_recovery_from_poison() {
    use oxiterm_proto::input::AppPatch;
    let v1 = r#"<screen>
  <script lang="oxs">
    import { Ui, Timer } from "host:ui";
    export function main(ui: Ui): void {
      ui.set_i64("gen", 1i64);
      ui.on_change("mode", (_k: string) => {
        ui.set_i64("old_cb", 1i64);
      });
      ui.set_timeout(10u32, (_t: Timer, _n: i64) => {
        ui.set_i64("old_timer", 1i64);
      });
      ui.on_action("boom", (_a: string) => {
        while (true) {}
      });
    }
  </script>
  <text bind-state="gen">0</text>
</screen>"#;
    let v2 = r#"<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void {
      const g = ui.get_i64("gen");
      if (g.kind === "ok") {
        ui.set_i64("gen", g.value + 1i64);
      }
    }
  </script>
  <text bind-state="gen">0</text>
</screen>"#;
    let src = Arc::new(MutablePageSource::new(&[("index.thtml", v1)], &[]));
    let (mut el, session, clock) = make_loop(Arc::clone(&src) as Arc<dyn PageSource>, "index.thtml");
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    let t = at(20);
    clock.set(t);
    el.handle_event(InputEvent::PushPatch(AppPatch(serde_json::json!({ "mode": "x" }))), t);
    src.replace(&[("index.thtml", v2)], &[]);
    el.handle_event(InputEvent::Reload, t);
    el.tick(t);
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    assert_eq!(int(&session, "gen"), Some(2));
    assert_eq!(int(&session, "old_cb"), None);
    assert_eq!(int(&session, "old_timer"), None);

    // Poison: back to v1 then trap it.
    src.replace(&[("index.thtml", v1)], &[]);
    el.handle_event(InputEvent::Reload, t);
    el.handle_htmx_target(NodeId(0), "boom");
    assert!(el.script.is_poisoned());
    assert!(has_banner(&el));
    src.replace(&[("index.thtml", v2)], &[]);
    el.handle_event(InputEvent::Reload, t);
    assert!(el.script.has_live_instance(), "reload after a trap must recover: {:?}", el.script.last_error());
    assert!(!has_banner(&el));
}

// ---------------------------------------------------------------------------------------------
// Banner and source secrecy
// ---------------------------------------------------------------------------------------------

/// BA-S1-05: the diagnostic banner copies the raw `src` attribute (and compiler messages) into a
/// text node; control characters (ESC sequences) reach the rendered cells.
#[test]
fn ba_s1_05_banner_carries_raw_control_characters() {
    let page = "<screen><script lang=\"oxs\" src=\"\u{1b}]0;owned\u{7}\u{1b}[2J.oxs\" /><text>x</text></screen>";
    let sink = CaptureSink::default();
    let src = Arc::new(MutablePageSource::new(&[("index.thtml", page)], &[]));
    let (mut el, _s, clock) = make_loop_with_sink(src, "index.thtml", Box::new(sink.clone()), 1);
    let err = el.script.last_error().unwrap_or("").to_string();
    assert!(has_banner(&el));
    advance(&mut el, &clock, 50);
    let in_node = el
        .doc
        .arena
        .iter()
        .any(|(_, n)| n.text.as_deref().is_some_and(|t| t.chars().any(|c| c.is_control() && c != '\n')));
    let in_cells = sink.controls.lock().unwrap().clone();
    assert!(*sink.frames.lock().unwrap() > 0, "no frame rendered");
    assert!(
        !in_node && in_cells.is_empty(),
        "control characters in the banner (error = {err:?}); cells got {in_cells:?}"
    );
}

/// BA-S1-06: a `"</script>"` string literal inside an inline script ends the script early;
/// the rest of the source must never become page text (streamed clients would see it).
#[test]
fn ba_s1_06_close_tag_inside_inline_script_renders_source_as_text() {
    let page = r#"<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    const CLOSE: string = "</script>";
    const SECRET: string = "hunter2-salt";
    export function main(ui: Ui): void {
      ui.set_str("x", SECRET);
    }
  </script>
  <text>hi</text>
</screen>"#;
    let src = MemPageSource::with_dirs([("index.thtml", page)], std::iter::empty::<&str>());
    let pr = src.resolve(None, "index.thtml", false).unwrap();
    match src.load(&pr, RenderMode::Tui) {
        Err(_) => {}
        Ok(doc) => {
            let leaked = doc
                .arena
                .iter()
                .any(|(_, n)| n.text.as_deref().is_some_and(|t| t.contains("hunter2")));
            let texts: Vec<String> = doc.arena.iter().filter_map(|(_, n)| n.text.clone()).collect();
            assert!(!leaked, "script source rendered as page text: {texts:?}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Fuel backlog (pump_fuel = 30M, fuel_per_call = 10M): heavy, sized by the calibration above
// (~250k `burn` iterations per 10M fuel on f9b8d66).
// ---------------------------------------------------------------------------------------------

const BURN_7M: u32 = 175_000;

/// BA-S1-08: `cancel_timer` releases the closure (`oxi_release`) while an `OnTimer` for it is
/// still queued in the runtime (the pump ran out of `pump_fuel`). The next pump releases first
/// and then delivers the stale event with the freed closure pointer: use-after-free inside the
/// guest heap (the slot is recycled by a closure allocated in between).
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: fuel backlog, run with --release")]
fn ba_s1_08_stale_ontimer_delivered_after_closure_release() {
    let page = format!(
        r#"<screen>
  <script lang="oxs">
    import {{ Ui, Timer }} from "host:ui";
    let victim: Timer | null = null;
    let armed: bool = false;
    let victimRuns: i64 = 0i64;
    function burn(n: i32): i64 {{
      let acc: i64 = 0i64;
      for (const i of range(0, n)) {{
        acc = acc +% (i as i64);
      }}
      return acc;
    }}
    function burner(ui: Ui, idx: i32): void {{
      ui.set_interval(100u32, (_t: Timer, _n: i64) => {{
        if (idx === 1) {{
          const v = victim;
          if (v !== null) {{
            ui.cancel_timer(v);
            victim = null;
          }}
        }}
        if (idx === 6 && !armed) {{
          armed = true;
          ui.set_timeout(1000000u32, (_t2: Timer, _n2: i64) => {{
            ui.set_i64("hijack", 1i64);
          }});
        }}
        ui.set_i64("burned", burn({BURN_7M}));
      }});
    }}
    export function main(ui: Ui): void {{
      for (const i of range(1, 9)) {{
        burner(ui, i);
      }}
      const r = ui.set_interval(100u32, (_t: Timer, _n: i64) => {{
        victimRuns = victimRuns + 1i64;
        ui.set_i64("victim_runs", victimRuns);
      }});
      if (r.kind === "ok") {{
        victim = r.value;
      }}
    }}
  </script>
  <text bind-state="burned">0</text>
</screen>"#
    );
    let (mut el, session, clock) = page_loop(&page);
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    advance(&mut el, &clock, 100);
    for ms in [101u64, 102, 103] {
        advance(&mut el, &clock, ms);
    }
    let poisoned = el.script.is_poisoned();
    let hijack = int(&session, "hijack");
    let victim = int(&session, "victim_runs");
    assert!(
        !poisoned && hijack.is_none() && victim.is_none(),
        "stale OnTimer after release: poisoned={poisoned} ({:?}), hijack={hijack:?}, victim_runs={victim:?}",
        el.script.last_error()
    );
}

/// BA-S1-09: `advance_timers` queues an `OnTimer` per due interval every tick with no bound and no
/// coalescing, while a pump delivers at most `pump_fuel` worth. Expensive intervals build an
/// unbounded backlog: callbacks run ever later than their time and user actions are delayed
/// behind it (or dropped once 256 events are pending).
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: fuel backlog, run with --release")]
fn ba_s1_09_interval_backlog_grows_without_bound_and_starves_actions() {
    let page = format!(
        r#"<screen>
  <script lang="oxs">
    import {{ Ui, Timer }} from "host:ui";
    let count: i64 = 0i64;
    function burn(n: i32): i64 {{
      let acc: i64 = 0i64;
      for (const i of range(0, n)) {{
        acc = acc +% (i as i64);
      }}
      return acc;
    }}
    export function main(ui: Ui): void {{
      ui.set_i64("count", 0i64);
      ui.on_action("inc", (_a: string) => {{
        count = count + 1i64;
        ui.set_i64("count", count);
      }});
      for (const i of range(0, 10)) {{
        ui.set_interval(1u32, (_t: Timer, now: i64) => {{
          ui.set_i64("seen", now);
          ui.set_i64("burned", burn({BURN_7M}));
        }});
      }}
    }}
  </script>
  <text bind-state="count">0</text>
</screen>"#
    );
    let (mut el, session, clock) = page_loop(&page);
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    let t0 = std::time::Instant::now();
    let mut ms = 0u64;
    for _ in 0..60 {
        ms += 1;
        advance(&mut el, &clock, ms);
    }
    let wall = t0.elapsed();
    assert!(!el.script.is_poisoned(), "{:?}", el.script.last_error());
    let seen = int(&session, "seen").unwrap_or(0);
    el.handle_htmx_target(NodeId(0), "inc");
    let count = int(&session, "count").unwrap_or(0);
    eprintln!("BA-S1-09: clock={ms} ms, newest delivered now_ms={seen}, count after click={count}, wall for 60 ticks={wall:?}");
    assert!(
        (ms as i64) - seen <= 5,
        "interval callbacks lag {} ms behind the clock after {ms} ticks (backlog keeps growing)",
        ms as i64 - seen
    );
    assert_eq!(count, 1, "a click was not handled when it arrived (queued behind or dropped by timer backlog)");
}

/// Info (not a finding by itself): how long a single maximal guest turn holds
/// `session.state.write()` (the App Server push endpoint waits on the same lock).
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: timing, run with --release")]
fn probe_measure_state_lock_hold_for_a_maximal_handler() {
    let (mut el, _s, _c) = page_loop(&burn_page(240_000));
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    let t0 = std::time::Instant::now();
    el.handle_htmx_target(NodeId(0), "burn");
    let one = t0.elapsed();
    assert!(!el.script.is_poisoned());
    let t1 = std::time::Instant::now();
    el.handle_htmx_target(NodeId(0), "burn");
    let two = t1.elapsed();
    eprintln!("LOCK_HOLD: one ~10M-fuel handler = {one:?} / {two:?}");
    assert!(one < Duration::from_secs(2));
}
