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
        assert_eq!(s.get("running"), Some(&StateValue::Bool(true)));
        assert_eq!(s.get("status"), Some(&StateValue::Str("Timer: running".to_string())));
    }

    // Increment twice, decrement once.
    el.handle_htmx_target(NodeId(0), "inc");
    el.handle_htmx_target(NodeId(0), "inc");
    el.handle_htmx_target(NodeId(0), "dec");
    assert_eq!(session.state.read().get("count"), Some(&StateValue::Int(1)));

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

    // @host export `reset` resets count and ticks.
    el.handle_htmx_target(NodeId(0), "reset");
    {
        let s = session.state.read();
        assert_eq!(s.get("count"), Some(&StateValue::Int(0)));
        assert_eq!(s.get("ticks"), Some(&StateValue::Int(0)));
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
