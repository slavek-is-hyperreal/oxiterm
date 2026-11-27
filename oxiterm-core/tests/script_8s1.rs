#![allow(clippy::too_many_lines)]

use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use oxiscript_abi::idl::STATUS_DENIED;
use oxiterm_core::clock::{FakeClock, MonoTime};
use oxiterm_core::event_loop::EventLoop;
use oxiterm_core::events::EventBus;
use oxiterm_core::loop_io::{LoopHandles, LoopHost, MemoryQueue};
use oxiterm_core::page_source::{MemPageSource, PageError, PageRef, PageSource};
use oxiterm_core::script::{STATUS_NOT_SET, STATUS_TYPE_MISMATCH};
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

struct NullSink;
impl FrameSink for NullSink {
    fn send_frame(&mut self, _buf: &CellBuffer, _back: &CellBuffer) -> anyhow::Result<bool> {
        Ok(true)
    }
}

/// Mutable in-memory page source for testing hot reload.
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

fn make_loop(
    source: Arc<dyn PageSource>,
    start_page: &str,
) -> (EventLoop, Arc<SessionState>, FakeClock) {
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(1, Arc::new(clock.clone())));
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
    let mut el = EventLoop::new(handles, Arc::new(EventBus::new()), Box::new(NullSink), source, doc);
    el.clock = Arc::new(clock.clone());
    el.source_path = Some(page.actual);
    el.base_source_path = Some(page.base);
    el.prepare_session();
    (el, session, clock)
}

fn advance(el: &mut EventLoop, clock: &FakeClock, ms: u64) {
    let t = MonoTime::from_duration(Duration::from_millis(ms));
    clock.set(t);
    el.tick(t);
}

#[test]
fn demo_oxs_counter_works_end_to_end() {
    let thtml = include_str!("../../examples/oxs-counter.thtml");
    let oxs = include_str!("../../examples/oxs-counter.oxs");
    let src = Arc::new(MutablePageSource::new(
        &[("oxs-counter.thtml", thtml)],
        &[("oxs-counter.oxs", oxs)],
    ));
    let (mut el, session, clock) = make_loop(src, "oxs-counter.thtml");
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    assert!(el.script.has_live_instance());

    {
        let s = session.state.read();
        assert_eq!(s.get("count"), Some(&StateValue::Int(0)));
        assert_eq!(s.get("ticks"), Some(&StateValue::Int(0)));
        assert_eq!(s.get("step"), Some(&StateValue::Int(1)));
        assert_eq!(s.get("step_label"), Some(&StateValue::Str("Step: +1".to_string())));
        assert_eq!(s.get("running"), Some(&StateValue::Bool(true)));
        assert_eq!(s.get("status"), Some(&StateValue::Str("Timer: running".to_string())));
    }

    // Increment twice, decrement once.
    el.handle_htmx_target(NodeId(0), "inc");
    el.handle_htmx_target(NodeId(0), "inc");
    el.handle_htmx_target(NodeId(0), "dec");
    assert_eq!(session.state.read().get("count"), Some(&StateValue::Int(1)));

    // Built-in `event-htmx="inc:step"` mutates `step` in StateManager; script reacts via `on_change`.
    el.handle_htmx_target(NodeId(0), "inc:step");
    // `on_change` is queued for between-turns delivery on the next tick.
    assert_eq!(session.state.read().get("step"), Some(&StateValue::Int(2)));
    assert_eq!(session.state.read().get("step_label"), Some(&StateValue::Str("Step: +1".to_string())));
    advance(&mut el, &clock, 10);
    assert_eq!(session.state.read().get("step_label"), Some(&StateValue::Str("Step: +2".to_string())));

    // Subsequent `inc` now uses step=2.
    el.handle_htmx_target(NodeId(0), "inc");
    assert_eq!(session.state.read().get("count"), Some(&StateValue::Int(3)));

    // Timer deadline should be 500ms.
    assert!(el.next_deadline(MonoTime::ZERO).is_some());
    advance(&mut el, &clock, 500);
    assert_eq!(session.state.read().get("ticks"), Some(&StateValue::Int(1)));
    advance(&mut el, &clock, 1000);
    assert_eq!(session.state.read().get("ticks"), Some(&StateValue::Int(2)));

    // Toggle pauses the timer and updates status text.
    el.handle_htmx_target(NodeId(0), "toggle");
    {
        let s = session.state.read();
        assert_eq!(s.get("running"), Some(&StateValue::Bool(false)));
        assert_eq!(s.get("status"), Some(&StateValue::Str("Timer: paused".to_string())));
    }
    advance(&mut el, &clock, 2000);
    assert_eq!(session.state.read().get("ticks"), Some(&StateValue::Int(2)));

    // @host export `reset` resets count, ticks, and step.
    el.handle_htmx_target(NodeId(0), "reset");
    {
        let s = session.state.read();
        assert_eq!(s.get("count"), Some(&StateValue::Int(0)));
        assert_eq!(s.get("ticks"), Some(&StateValue::Int(0)));
        assert_eq!(s.get("step"), Some(&StateValue::Int(1)));
        assert_eq!(s.get("step_label"), Some(&StateValue::Str("Step: +1".to_string())));
    }
}

#[test]
fn hot_reload_keeps_host_state_drops_old_callbacks_and_handles_failure() {
    let page_v1 = r#"
<screen>
  <script lang="oxs">
    import { Ui, Timer } from "host:ui";
    let local_rev: i32 = 1;
    export function main(ui: Ui): void {
      if (ui.get_i64("count").kind === "err") {
        ui.set_i64("count", 10i64);
      }
      ui.set_i64("rev", local_rev as i64);
      ui.set_interval(200u32, (_t: Timer, _now: i64) => {
        const cur = ui.get_i64("count");
        if (cur.kind === "ok") {
          ui.set_i64("count", cur.value + 1i64);
        }
      });
      ui.on_action("bump", (_a: string) => {
        const cur = ui.get_i64("count");
        if (cur.kind === "ok") {
          ui.set_i64("count", cur.value + 1i64);
        }
      });
    }
  </script>
  <text bind-state="count">0</text>
</screen>
"#;
    let page_v2 = r#"
<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    let local_rev: i32 = 2;
    export function main(ui: Ui): void {
      ui.set_i64("rev", local_rev as i64);
      ui.on_action("bump", (_a: string) => {
        const cur = ui.get_i64("count");
        if (cur.kind === "ok") {
          ui.set_i64("count", cur.value + 5i64);
        }
      });
    }
  </script>
  <text bind-state="count">0</text>
</screen>
"#;
    let page_bad_compile = r#"
<screen>
  <script lang="oxs">
    export function main(): void { const x: number = 1; }
  </script>
  <text bind-state="count">0</text>
</screen>
"#;
    let page_bad_trap = r#"
<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void {
      while (true) {
        ui.set_i64("count", 999i64);
      }
    }
  </script>
  <text bind-state="count">0</text>
</screen>
"#;

    let src = Arc::new(MutablePageSource::new(&[("index.thtml", page_v1)], &[]));
    let (mut el, session, clock) = make_loop(src.clone(), "index.thtml");
    assert_eq!(session.state.read().get("count"), Some(&StateValue::Int(10)));
    assert_eq!(session.state.read().get("rev"), Some(&StateValue::Int(1)));

    advance(&mut el, &clock, 200);
    assert_eq!(session.state.read().get("count"), Some(&StateValue::Int(11)));
    el.handle_htmx_target(NodeId(0), "bump");
    assert_eq!(session.state.read().get("count"), Some(&StateValue::Int(12)));

    // Failing compile reload keeps v1 running (timer + bump callback still active) and adds banner!
    src.replace(&[("index.thtml", page_bad_compile)], &[]);
    el.handle_event(InputEvent::Reload, MonoTime::from_duration(Duration::from_millis(250)));
    assert!(el.script.last_error().is_some());
    let has_banner = el
        .doc
        .arena
        .iter()
        .any(|(_, n)| n.attrs.id.as_deref() == Some("oxs-diagnostic-banner"));
    assert!(has_banner, "diagnostic banner must appear on compile error");
    // Old callback still handles `bump` (+1)!
    el.handle_htmx_target(NodeId(0), "bump");
    assert_eq!(session.state.read().get("count"), Some(&StateValue::Int(13)));

    // Failing runtime reload (fuel exhaustion in main) ALSO keeps v1 running!
    src.replace(&[("index.thtml", page_bad_trap)], &[]);
    el.handle_event(InputEvent::Reload, MonoTime::from_duration(Duration::from_millis(260)));
    assert!(el.script.last_error().is_some());
    assert!(!el.script.is_poisoned(), "old v1 must stay unpoisoned on failed reload");
    el.handle_htmx_target(NodeId(0), "bump");
    assert_eq!(session.state.read().get("count"), Some(&StateValue::Int(14)));

    // Valid v2 hot reload clears banner, swaps module-local rev 1->2, keeps host count=14,
    // drops v1's timer (advancing time no longer bumps count), and replaces bump (+5).
    src.replace(&[("index.thtml", page_v2)], &[]);
    el.handle_event(InputEvent::Reload, MonoTime::from_duration(Duration::from_millis(300)));
    assert!(el.script.last_error().is_none());
    let has_banner = el
        .doc
        .arena
        .iter()
        .any(|(_, n)| n.attrs.id.as_deref() == Some("oxs-diagnostic-banner"));
    assert!(!has_banner, "diagnostic banner must clear once script fixes reload");
    assert_eq!(session.state.read().get("rev"), Some(&StateValue::Int(2)));
    assert_eq!(session.state.read().get("count"), Some(&StateValue::Int(14)));

    // Old v1 timer must NOT fire at 400ms or 1000ms.
    advance(&mut el, &clock, 1000);
    assert_eq!(session.state.read().get("count"), Some(&StateValue::Int(14)));

    // New v2 `bump` adds 5.
    el.handle_htmx_target(NodeId(0), "bump");
    assert_eq!(session.state.read().get("count"), Some(&StateValue::Int(19)));
}

#[test]
fn capability_enforcement_and_page_scope_isolation() {
    // 1. Page A sets `_username` (host metadata) + page-scoped `secret`, page B cannot see either.
    let page_a = r#"
<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void {
      ui.set_str("secret", "alpha");
      // Attempt to read/write reserved `_` keys must return STATUS_DENIED (2).
      const r1 = ui.set_str("_username", "pwn");
      if (r1.kind === "err") {
        ui.set_i64("underscore_write_status", r1.error as i64);
      }
      const r2 = ui.get_str("_username");
      if (r2.kind === "err") {
        ui.set_i64("underscore_read_status", r2.error as i64);
      }
      // Attempt wrong type read on "secret" returns 17, missing key returns 16.
      const r3 = ui.get_i64("secret");
      if (r3.kind === "err") {
        ui.set_i64("mismatch_status", r3.error as i64);
      }
      const r4 = ui.get_bool("missing");
      if (r4.kind === "err") {
        ui.set_i64("missing_status", r4.error as i64);
      }
    }
  </script>
  <text bind-state="secret">none</text>
  <text event-htmx="b.thtml">Go B</text>
</screen>
"#;
    let page_b = r#"
<screen>
  <script lang="oxs" caps="ui">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void {
      const s = ui.get_str("secret");
      if (s.kind === "err") {
        ui.set_i64("b_saw_secret_status", s.error as i64);
      } else {
        ui.set_str("b_saw_secret", s.value);
      }
    }
  </script>
  <text bind-state="b_saw_secret_status">0</text>
</screen>
"#;
    let page_cap_denied = r#"
<screen>
  <script lang="oxs" caps="ui">
    import { Log } from "host:log";
    import { Ui } from "host:ui";
    export function main(log: Log, ui: Ui): void {
      log.write(1u8, "nope");
      ui.set_i64("ok", 1i64);
    }
  </script>
  <text>Denied</text>
</screen>
"#;
    let page_state_cap_forbidden = r#"
<screen>
  <script lang="oxs">
    import { State } from "host:state";
    export function main(s: State): void {
      const _ = s.open("x");
    }
  </script>
  <text>No state cap</text>
</screen>
"#;

    let src = Arc::new(MutablePageSource::new(
        &[
            ("a.thtml", page_a),
            ("b.thtml", page_b),
            ("denied.thtml", page_cap_denied),
            ("nostate.thtml", page_state_cap_forbidden),
        ],
        &[],
    ));
    let (mut el, session, _clock) = make_loop(src, "a.thtml");
    session
        .state
        .write()
        .set("_username".to_string(), StateValue::Str("alice".to_string()));
    // Re-trigger prepare/script? Run check directly: A's main already ran, verify `_` refusal!
    {
        let s = session.state.read();
        assert_eq!(s.get("_username"), Some(&StateValue::Str("alice".to_string())));
        assert_eq!(
            s.get("underscore_write_status"),
            Some(&StateValue::Int(i64::from(STATUS_DENIED)))
        );
        assert_eq!(
            s.get("underscore_read_status"),
            Some(&StateValue::Int(i64::from(STATUS_DENIED)))
        );
        assert_eq!(
            s.get("mismatch_status"),
            Some(&StateValue::Int(i64::from(STATUS_TYPE_MISMATCH)))
        );
        assert_eq!(
            s.get("missing_status"),
            Some(&StateValue::Int(i64::from(STATUS_NOT_SET)))
        );
    }

    // Navigate to B: B must NOT see A's `secret`, and `_username` must remain intact.
    el.handle_htmx_target(NodeId(0), "b.thtml");
    {
        let s = session.state.read();
        assert_eq!(s.get("secret"), None);
        assert_eq!(s.get("b_saw_secret"), None);
        assert_eq!(
            s.get("b_saw_secret_status"),
            Some(&StateValue::Int(i64::from(STATUS_NOT_SET)))
        );
        assert_eq!(s.get("_username"), Some(&StateValue::Str("alice".to_string())));
    }

    // Navigate back to A: A's `secret` is restored.
    el.handle_htmx_target(NodeId(0), "a.thtml");
    assert_eq!(
        session.state.read().get("secret"),
        Some(&StateValue::Str("alpha".to_string()))
    );

    // Script requesting `Log` when `caps="ui"` fails with OXS-E0400 banner, no crash.
    el.handle_htmx_target(NodeId(0), "denied.thtml");
    let err = el.script.last_error().expect("expected capability refusal");
    assert!(err.contains("OXS-E0400"), "unexpected error: {err}");

    // Script importing `host:state` fails compilation, never instantiates, shows diagnostic.
    el.handle_htmx_target(NodeId(0), "nostate.thtml");
    assert!(el.script.last_error().is_some());
    assert!(!el.script.has_live_instance());
}

#[test]
fn runtime_trap_on_event_shows_banner_without_crashing_session() {
    let page = r#"
<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void {
      ui.set_i64("ok", 1i64);
      ui.on_action("boom", (_a: string) => {
        while (true) {}
      });
    }
  </script>
  <text bind-state="ok">0</text>
</screen>
"#;
    let src = Arc::new(MutablePageSource::new(&[("boom.thtml", page)], &[]));
    let (mut el, session, _clock) = make_loop(src, "boom.thtml");
    assert!(el.script.last_error().is_none());
    el.handle_htmx_target(NodeId(0), "boom");
    assert!(el.script.is_poisoned());
    let err = el.script.last_error().expect("expected trap diagnostic");
    assert!(err.contains("trap") || err.contains("fuel"), "{err}");
    let has_banner = el
        .doc
        .arena
        .iter()
        .any(|(_, n)| n.attrs.id.as_deref() == Some("oxs-diagnostic-banner"));
    assert!(has_banner);
    // Session itself still accepts events safely.
    assert_eq!(session.state.read().get("ok"), Some(&StateValue::Int(1)));
}

#[test]
fn cycle_collection_runs_between_events_and_reload_during_events_is_safe() {
    let page_v1 = r#"
<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    class Node {
      peer: Node | null = null;
    }
    export function main(ui: Ui): void {
      if (ui.get_i64("done").kind === "err") {
        ui.set_i64("done", 0i64);
      }
      ui.on_action("alloc", (_a: string) => {
        for (const _i of range(0, 40)) {
          const a = new Node();
          const b = new Node();
          a.peer = b;
          b.peer = a;
        }
        const cur = ui.get_i64("done");
        let next: i64 = 1i64;
        if (cur.kind === "ok") {
          next = cur.value + 1i64;
        }
        ui.set_i64("done", next);
      });
    }
  </script>
  <text bind-state="done">0</text>
</screen>
"#;
    let src = Arc::new(MutablePageSource::new(&[("gc.thtml", page_v1)], &[]));
    let (mut el, session, clock) = make_loop(src.clone(), "gc.thtml");
    for i in 1..=25u64 {
        el.handle_htmx_target(NodeId(0), "alloc");
        if i == 10 {
            // Interleave hot reload mid-stream alongside queued events/ticks.
            el.handle_event(
                InputEvent::Reload,
                MonoTime::from_duration(Duration::from_millis(i * 10)),
            );
        }
        advance(&mut el, &clock, i * 10 + 5);
    }
    assert!(el.script.last_error().is_none());
    assert!(el.script.has_live_instance());
    assert_eq!(session.state.read().get("done"), Some(&StateValue::Int(25)));
}

#[test]
fn on_change_fires_between_turns_for_external_mutations_only() {
    use oxiterm_proto::input::{AppPatch, KeyEvent, KeyKind, KeyModifiers};
    let page = r#"
<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    let changes: i64 = 0i64;
    export function main(ui: Ui): void {
      ui.set_str("mode", "init");
      ui.set_i64("changes", 0i64);
      ui.on_change("mode", (_k: string) => {
        changes = changes + 1i64;
        ui.set_i64("changes", changes);
        const v = ui.get_str("mode");
        if (v.kind === "ok") {
          ui.set_str("seen_mode", v.value);
        }
      });
      ui.on_change("query", (_k: string) => {
        changes = changes + 1i64;
        ui.set_i64("changes", changes);
        const q = ui.get_str("query");
        if (q.kind === "ok") {
          ui.set_str("seen_query", q.value);
        }
      });
      ui.on_action("self_write", (_a: string) => {
        ui.set_str("mode", "from_script");
      });
    }
  </script>
  <input bind-value="query" />
  <text bind-state="seen_mode">none</text>
  <text bind-state="seen_query">none</text>
  <text bind-state="changes">0</text>
</screen>
"#;
    let src = Arc::new(MutablePageSource::new(&[("index.thtml", page)], &[]));
    let (mut el, session, clock) = make_loop(src, "index.thtml");
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    assert_eq!(session.state.read().get("changes"), Some(&StateValue::Int(0)));
    advance(&mut el, &clock, 0);
    assert_eq!(el.next_deadline(MonoTime::ZERO), None);

    // 1. Script writing `mode` itself must NOT trigger `on_change`.
    el.handle_htmx_target(NodeId(0), "self_write");
    advance(&mut el, &clock, 10);
    assert_eq!(session.state.read().get("mode"), Some(&StateValue::Str("from_script".into())));
    assert_eq!(session.state.read().get("changes"), Some(&StateValue::Int(0)));

    // 2. App Server PushPatch changes `mode`: queued during `handle_event`, delivered on `tick`.
    let t20 = MonoTime::from_duration(Duration::from_millis(20));
    clock.set(t20);
    el.handle_event(
        InputEvent::PushPatch(AppPatch(serde_json::json!({ "mode": "server_v1" }))),
        t20,
    );
    assert_eq!(
        session.state.read().get("changes"),
        Some(&StateValue::Int(0)),
        "on_change must be delivered between turns (on tick), not mid-handle_event"
    );
    assert!(el.next_deadline(t20).is_some(), "pending on_change pulls deadline");
    el.tick(t20);
    assert_eq!(session.state.read().get("changes"), Some(&StateValue::Int(1)));
    assert_eq!(session.state.read().get("seen_mode"), Some(&StateValue::Str("server_v1".into())));

    // 3. Built-in `event-htmx` action `set:mode=htmx_v2` triggers `on_change` on next tick.
    let t30 = MonoTime::from_duration(Duration::from_millis(30));
    clock.set(t30);
    el.handle_htmx_target(NodeId(0), "set:mode=htmx_v2");
    assert_eq!(session.state.read().get("changes"), Some(&StateValue::Int(1)));
    el.tick(t30);
    assert_eq!(session.state.read().get("changes"), Some(&StateValue::Int(2)));
    assert_eq!(session.state.read().get("seen_mode"), Some(&StateValue::Str("htmx_v2".into())));

    // 4. DOM `<input bind-value="query">` keystroke triggers `on_change("query")` on next tick.
    let t40 = MonoTime::from_duration(Duration::from_millis(40));
    clock.set(t40);
    el.handle_event(
        InputEvent::KeyPress(KeyEvent {
            codepoint: 'x',
            modifiers: KeyModifiers::default(),
            kind: KeyKind::Press,
        }),
        t40,
    );
    assert_eq!(session.state.read().get("changes"), Some(&StateValue::Int(2)));
    el.tick(t40);
    assert_eq!(session.state.read().get("changes"), Some(&StateValue::Int(3)));
    assert_eq!(session.state.read().get("seen_query"), Some(&StateValue::Str("x".into())));

    // 5. AppResponse patch changes `mode` too.
    let t50 = MonoTime::from_duration(Duration::from_millis(50));
    clock.set(t50);
    el.handle_event(
        InputEvent::AppResponse(AppPatch(serde_json::json!({ "mode": "resp_v3" }))),
        t50,
    );
    el.tick(t50);
    assert_eq!(session.state.read().get("changes"), Some(&StateValue::Int(4)));
    assert_eq!(session.state.read().get("seen_mode"), Some(&StateValue::Str("resp_v3".into())));
}

#[test]
fn concurrent_write_ordering_last_write_wins() {
    use oxiterm_proto::input::AppPatch;
    let page = r#"
<screen>
  <script lang="oxs" state-keys="shared, ticks">
    import { Ui, Timer } from "host:ui";
    export function main(ui: Ui): void {
      ui.set_str("shared", "init");
      ui.set_i64("ticks", 0i64);
      ui.on_action("write_script", (_a: string) => {
        ui.set_str("shared", "from_action");
      });
      ui.set_interval(100u32, (_t: Timer, _now: i64) => {
        const cur = ui.get_i64("ticks");
        let next: i64 = 1i64;
        if (cur.kind === "ok") {
          next = cur.value + 1i64;
        }
        ui.set_i64("ticks", next);
      });
    }
  </script>
  <text bind-state="shared">init</text>
  <text bind-state="ticks">0</text>
</screen>
"#;
    let src = Arc::new(MutablePageSource::new(&[("index.thtml", page)], &[]));
    let (mut el, session, clock) = make_loop(src, "index.thtml");

    // A: Script writes `shared`, then App Server PushPatch writes `shared` -> App Server wins.
    // Subsequent timer tick writes `ticks` only and must NOT clobber App Server's `shared`.
    el.handle_htmx_target(NodeId(0), "write_script");
    assert_eq!(session.state.read().get("shared"), Some(&StateValue::Str("from_action".into())));
    let t50 = MonoTime::from_duration(Duration::from_millis(50));
    clock.set(t50);
    el.handle_event(
        InputEvent::PushPatch(AppPatch(serde_json::json!({ "shared": "from_server" }))),
        t50,
    );
    el.tick(t50);
    assert_eq!(session.state.read().get("shared"), Some(&StateValue::Str("from_server".into())));

    advance(&mut el, &clock, 100);
    assert_eq!(session.state.read().get("ticks"), Some(&StateValue::Int(1)));
    assert_eq!(
        session.state.read().get("shared"),
        Some(&StateValue::Str("from_server".into())),
        "unrelated timer turn must not clobber App Server value"
    );

    // B: App Server writes `shared` first, then script `on_action` writes `shared` -> script wins.
    let t120 = MonoTime::from_duration(Duration::from_millis(120));
    clock.set(t120);
    el.handle_event(
        InputEvent::PushPatch(AppPatch(serde_json::json!({ "shared": "server_first" }))),
        t120,
    );
    el.handle_htmx_target(NodeId(0), "write_script");
    el.tick(t120);
    assert_eq!(session.state.read().get("shared"), Some(&StateValue::Str("from_action".into())));
}

#[test]
fn explicit_key_visibility_and_page_state_keys_attribute() {
    use oxiterm_proto::input::{AppPatch, KeyEvent, KeyKind, KeyModifiers};
    let page_declared = r#"
<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void {
      ui.set_str("priv", "mine");
      ui.watch("watched_ext");
      const under_w = ui.watch("_username");
      if (under_w.kind === "err") {
        ui.set_i64("under_watch_err", under_w.error as i64);
      }
      const under_c = ui.on_change("_is_web", (_k: string) => {});
      if (under_c.kind === "err") {
        ui.set_i64("under_change_err", under_c.error as i64);
      }
      ui.on_action("probe", (_a: string) => {
        const sec = ui.get_str("secret_ext");
        ui.set_i64("sec_err", sec.kind === "err" ? (sec.error as i64) : 0i64);
        const inp = ui.get_str("hidden_input");
        ui.set_i64("inp_err", inp.kind === "err" ? (inp.error as i64) : 0i64);
        const priv = ui.get_str("priv");
        if (priv.kind === "ok") {
          ui.set_str("seen_priv", priv.value);
        }
        const wat = ui.get_str("watched_ext");
        if (wat.kind === "ok") {
          ui.set_str("seen_wat", wat.value);
        }
      });
    }
  </script>
  <input bind-value="hidden_input" />
  <text bind-state="seen_wat">none</text>
</screen>
"#;
    let page_granted = r#"
<screen>
  <script lang="oxs" state-keys="granted_a, _username, seen_granted, unlisted_watch_err, under_get_err, unlisted_set_err">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void {
      const a = ui.get_str("granted_a");
      if (a.kind === "ok") {
        ui.set_str("seen_granted", a.value);
      }
      const denied_watch = ui.watch("other_ext");
      if (denied_watch.kind === "err") {
        ui.set_i64("unlisted_watch_err", denied_watch.error as i64);
      }
      const denied_set = ui.set_str("other_ext", "nope");
      if (denied_set.kind === "err") {
        ui.set_i64("unlisted_set_err", denied_set.error as i64);
      }
      const denied_under = ui.get_str("_username");
      if (denied_under.kind === "err") {
        ui.set_i64("under_get_err", denied_under.error as i64);
      }
    }
  </script>
  <text bind-state="seen_granted">none</text>
</screen>
"#;
    let src = Arc::new(MutablePageSource::new(
        &[("declared.thtml", page_declared), ("granted.thtml", page_granted)],
        &[],
    ));
    let (mut el, session, clock) = make_loop(src, "declared.thtml");
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
    {
        let s = session.state.read();
        assert_eq!(s.get("under_watch_err"), Some(&StateValue::Int(i64::from(STATUS_DENIED))));
        assert_eq!(s.get("under_change_err"), Some(&StateValue::Int(i64::from(STATUS_DENIED))));
    }

    // Type into <input bind-value="hidden_input"> and push external patches.
    let t10 = MonoTime::from_duration(Duration::from_millis(10));
    clock.set(t10);
    el.handle_event(
        InputEvent::KeyPress(KeyEvent {
            codepoint: 'z',
            modifiers: KeyModifiers::default(),
            kind: KeyKind::Press,
        }),
        t10,
    );
    el.handle_event(
        InputEvent::PushPatch(AppPatch(serde_json::json!({
            "secret_ext": "top_secret",
            "watched_ext": "visible_val",
            "priv": "external_overwrite",
            "granted_a": "hello_grant",
            "other_ext": "forbidden"
        }))),
        t10,
    );
    el.tick(t10);

    el.handle_htmx_target(NodeId(0), "probe");
    {
        let s = session.state.read();
        assert_eq!(s.get("sec_err"), Some(&StateValue::Int(i64::from(STATUS_NOT_SET))));
        assert_eq!(s.get("inp_err"), Some(&StateValue::Int(i64::from(STATUS_NOT_SET))));
        assert_eq!(
            s.get("seen_priv"),
            Some(&StateValue::Str("mine".into())),
            "touching `priv` must not implicitly mirror external writes to `priv`"
        );
        assert_eq!(s.get("seen_wat"), Some(&StateValue::Str("visible_val".into())));
    }

    // Navigate to `granted.thtml` which specifies `state-keys="granted_a, _username"`.
    session.state.write().set("_username".into(), StateValue::Str("alice".into()));
    el.handle_htmx_target(NodeId(0), "granted.thtml");
    {
        let s = session.state.read();
        assert_eq!(s.get("seen_granted"), Some(&StateValue::Str("hello_grant".into())));
        assert_eq!(s.get("unlisted_watch_err"), Some(&StateValue::Int(i64::from(STATUS_DENIED))));
        assert_eq!(s.get("unlisted_set_err"), Some(&StateValue::Int(i64::from(STATUS_DENIED))));
        assert_eq!(s.get("under_get_err"), Some(&StateValue::Int(i64::from(STATUS_DENIED))));
        assert_eq!(s.get("_username"), Some(&StateValue::Str("alice".into())));
    }
}

#[test]
fn serialized_frames_never_contain_inline_script_with_closing_tag_literal() {
    use oxiterm_renderer::render::display_list::DisplayList;
    use oxiterm_renderer::render::wire;

    #[derive(Clone, Default)]
    struct WireCaptureSink {
        frames: Arc<StdMutex<Vec<Vec<u8>>>>,
        cells: Arc<StdMutex<String>>,
    }
    impl FrameSink for WireCaptureSink {
        fn send_frame(&mut self, _f: &CellBuffer, back: &CellBuffer) -> anyhow::Result<bool> {
            let txt: String = back.cells.iter().map(|c| c.ch).collect();
            *self.cells.lock().unwrap() = txt;
            Ok(true)
        }
        fn send_display_list(&mut self, list: &DisplayList) -> anyhow::Result<bool> {
            self.frames.lock().unwrap().push(wire::encode_for(list, 3));
            Ok(true)
        }
    }

    let page = r#"<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    const CLOSE: string = "</script>";
    const SECRET: string = "hunter2-inline-secret";
    export function main(ui: Ui): void {
      ui.set_str("tag_len", `${CLOSE.byteLength}`);
    }
  </script>
  <text>public-ui-only</text>
</screen>"#;

    for gui in [false, true] {
        let sink = WireCaptureSink::default();
        let src = Arc::new(MutablePageSource::new(&[("index.thtml", page)], &[]));
        let clock = FakeClock::new();
        let session = Arc::new(SessionState::new(1, Arc::new(clock.clone())));
        session.display_list_client.store(gui, std::sync::atomic::Ordering::SeqCst);
        *session.dims.write() = PtyDimensions::clamped(80, 24);
        let pr = src.resolve(None, "index.thtml", false).unwrap();
        let doc = src.load(&pr, if gui { RenderMode::Gui } else { RenderMode::Tui }).unwrap();
        let q = MemoryQueue::new(64);
        let handles = LoopHandles {
            state: Arc::clone(&session),
            events_in: Arc::new(Mutex::new(q.clone())),
            events_out: Arc::new(q),
            host: Arc::new(NoopHost),
        };
        let mut el = EventLoop::new(handles, Arc::new(EventBus::new()), Box::new(sink.clone()), src, doc);
        el.clock = Arc::new(clock.clone());
        el.source_path = Some(pr.actual);
        el.base_source_path = Some(pr.base);
        el.prepare_session();
        assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());
        assert_eq!(session.state.read().get("tag_len"), Some(&StateValue::Str("9".into())));
        advance(&mut el, &clock, 10);

        let cell_text = sink.cells.lock().unwrap().clone();
        assert!(!cell_text.contains("hunter2") && !cell_text.contains("SECRET"));
        for frame in sink.frames.lock().unwrap().iter() {
            let lossy = String::from_utf8_lossy(frame);
            assert!(!lossy.contains("hunter2"), "display list frame leaked script source");
            assert!(!lossy.contains("SECRET"), "display list frame leaked script source");
        }
    }
}

#[test]
fn navigation_state_ownership_both_orders_and_htmx_overwrite() {
    use oxiterm_proto::input::AppPatch;
    let a = r#"<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void {
      if (ui.get_str("msg").kind === "err") {
        ui.set_str("msg", "from script");
      }
      ui.on_action("write_again", (_a: string) => {
        ui.set_str("msg", "from script 2");
      });
    }
  </script>
  <text bind-state="msg">-</text>
</screen>"#;
    let b = r#"<screen><text bind-state="msg">-</text></screen>"#;
    let src = Arc::new(MutablePageSource::new(&[("a.thtml", a), ("b.thtml", b)], &[]));

    // Order 1: script writes `msg`, App Server writes `msg`, navigate to B, then back to A.
    let (mut el, session, clock) = make_loop(src.clone(), "a.thtml");
    assert_eq!(session.state.read().get("msg"), Some(&StateValue::Str("from script".into())));
    let t = MonoTime::from_duration(Duration::from_millis(5));
    clock.set(t);
    el.handle_event(InputEvent::PushPatch(AppPatch(serde_json::json!({ "msg": "from server" }))), t);
    el.tick(t);
    el.handle_htmx_target(NodeId(0), "b.thtml");
    assert_eq!(session.state.read().get("msg"), Some(&StateValue::Str("from server".into())));
    el.handle_htmx_target(NodeId(0), "a.thtml");
    assert_eq!(
        session.state.read().get("msg"),
        Some(&StateValue::Str("from server".into())),
        "returning to A must not restore stale script value over App Server's value"
    );

    // Order 2: App Server writes `msg`, then script writes `msg`, then navigate to B -> cleared.
    el.handle_htmx_target(NodeId(0), "write_again");
    assert_eq!(session.state.read().get("msg"), Some(&StateValue::Str("from script 2".into())));
    el.handle_htmx_target(NodeId(0), "b.thtml");
    assert_eq!(session.state.read().get("msg"), None);

    // Order 3: script writes `msg`, built-in `event-htmx` overwrites `msg`, navigate to B -> kept.
    el.handle_htmx_target(NodeId(0), "a.thtml");
    el.handle_htmx_target(NodeId(0), "write_again");
    el.handle_htmx_target(NodeId(0), "set:msg=from_htmx");
    el.handle_htmx_target(NodeId(0), "b.thtml");
    assert_eq!(session.state.read().get("msg"), Some(&StateValue::Str("from_htmx".into())));
}

#[test]
fn on_change_reregister_and_on_action_reregister_purge_stale_closures() {
    use oxiterm_proto::input::AppPatch;
    let page = r#"<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void {
      ui.on_change("k", (_k: string) => {
        ui.set_i64("old_change_ran", 1i64);
      });
      ui.on_action("swap", (_a: string) => {
        // Replace on_change("k") while an OnChange("k") event for the old closure is already queued.
        ui.on_change("k", (_k2: string) => {
          ui.set_i64("new_change_ran", 1i64);
        });
      });
      ui.on_action("act", (_a: string) => {
        ui.set_i64("old_act", 1i64);
      });
      ui.on_action("act", (_a: string) => {
        ui.set_i64("new_act", 1i64);
      });
    }
  </script>
  <text>x</text>
</screen>"#;
    let src = Arc::new(MutablePageSource::new(&[("index.thtml", page)], &[]));
    let (mut el, session, clock) = make_loop(src, "index.thtml");
    assert!(el.script.last_error().is_none(), "{:?}", el.script.last_error());

    // Queue OnChange("k") for the old closure, then trigger `swap` before `tick`.
    let t = MonoTime::from_duration(Duration::from_millis(10));
    clock.set(t);
    el.handle_event(InputEvent::PushPatch(AppPatch(serde_json::json!({ "k": "v1" }))), t);
    el.handle_htmx_target(NodeId(0), "swap");
    el.tick(t);
    assert!(!el.script.is_poisoned(), "{:?}", el.script.last_error());
    assert_eq!(session.state.read().get("old_change_ran"), None);

    el.handle_htmx_target(NodeId(0), "act");
    assert_eq!(session.state.read().get("old_act"), None);
    assert_eq!(session.state.read().get("new_act"), Some(&StateValue::Int(1)));
}

#[test]
fn diagnostic_banner_hides_details_in_production_and_sanitizes_in_dev_mode() {
    let bad_page = "<screen><script lang=\"oxs\" src=\"\u{1b}]0;evil\u{7}\u{1b}[2J\u{009b}bad.oxs\" /><text>ok</text></screen>";
    let src = Arc::new(MutablePageSource::new(&[("index.thtml", bad_page)], &[]));

    // Production default (`dev_mode = false`): generic "Script error" banner, details only in last_error/log.
    let (el_prod, _s_prod, _c_prod) = make_loop(src.clone(), "index.thtml");
    let prod_texts: Vec<String> = el_prod
        .doc
        .arena
        .iter()
        .filter_map(|(_, n)| n.text.clone())
        .collect();
    assert!(prod_texts.iter().any(|t| t == "Script error"), "{prod_texts:?}");
    assert!(!prod_texts.iter().any(|t| t.contains("evil") || t.contains("bad.oxs")), "{prod_texts:?}");
    assert!(el_prod.script.last_error().unwrap_or("").contains("bad.oxs"));

    // Dev mode (`dev_mode = true`): detailed banner with control characters escaped.
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(2, Arc::new(clock.clone())));
    session.dev_mode.store(true, std::sync::atomic::Ordering::SeqCst);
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
    let mut el_dev = EventLoop::new(handles, Arc::new(EventBus::new()), Box::new(NullSink), src, doc);
    el_dev.clock = Arc::new(clock);
    el_dev.source_path = Some(pr.actual);
    el_dev.base_source_path = Some(pr.base);
    el_dev.prepare_session();

    let dev_texts: Vec<String> = el_dev
        .doc
        .arena
        .iter()
        .filter_map(|(_, n)| n.text.clone())
        .collect();
    assert!(dev_texts.iter().any(|t| t.contains("bad.oxs")), "{dev_texts:?}");
    assert!(dev_texts.iter().any(|t| t.contains("\\x1b")), "{dev_texts:?}");
    for t in &dev_texts {
        assert!(!t.chars().any(|c| c.is_control() && c != '\n'), "raw control char in {t:?}");
    }
}
