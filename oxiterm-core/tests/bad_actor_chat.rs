#![allow(clippy::too_many_lines, dead_code)]
//! BAD ACTOR 2026-11-30 (U.Scroll / U.ChatDemo): the real chat demo, the allowlist and storage under attack.

#[path = "../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;
use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use oxiterm_core::clock::{FakeClock, MonoTime};
use oxiterm_core::event_loop::EventLoop;
use oxiterm_core::events::EventBus;
use oxiterm_core::loop_io::{LoopHandles, LoopHost, MemoryQueue};
use oxiterm_core::page_source::{MemPageSource, PageError, PageRef, PageSource};
use oxiterm_core::script::PageScriptEnv;
use oxiterm_core::script_net::{HttpIn, HttpOut, MemoryStorage, StorageBackend};
use oxiterm_core::session_state::{PtyDimensions, SessionState};
use oxiterm_core::state::StateValue;
use oxiterm_proto::dom::NodeId;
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

const CHAT_THTML: &str = include_str!("../../examples/demos/chat.thtml");
const CHAT_MOBILE: &str = include_str!("../../examples/demos/chat_mobile.thtml");
const CHAT_OXS: &str = include_str!("../../examples/demos/chat.oxs");
const G: &str = "generativelanguage.googleapis.com";
const KEY: &str = "AIzaSyTESTKEY_not_real_0123456789abc";

struct Rig {
    el: EventLoop,
    session: Arc<SessionState>,
    clock: FakeClock,
    storage: Arc<MemoryStorage>,
    now: u64,
}

fn rig(page: &str, env: Option<PageScriptEnv>, storage: Option<Arc<MemoryStorage>>) -> Rig {
    rig_custom(&[("chat.thtml", CHAT_THTML), ("chat_mobile.thtml", CHAT_MOBILE)], &[("chat.oxs", CHAT_OXS)], page, env, storage)
}

fn rig_custom(pages: &[(&str, &str)], scripts: &[(&str, &str)], page: &str, env: Option<PageScriptEnv>, storage: Option<Arc<MemoryStorage>>) -> Rig {
    let src = Arc::new(Src {
        inner: StdMutex::new(MemPageSource::with_dirs_and_assets(pages.iter().copied(), std::iter::empty::<&str>(), scripts.iter().copied())),
    });
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(1, Arc::new(clock.clone())));
    let mobile = page.contains("_mobile");
    *session.dims.write() = PtyDimensions::clamped(if mobile { 36 } else { 80 }, 24);
    let p = src.resolve(None, page, mobile).unwrap();
    let doc = src.load(&p, RenderMode::Tui).unwrap();
    let q = MemoryQueue::new(64);
    let handles = LoopHandles {
        state: Arc::clone(&session),
        events_in: Arc::new(Mutex::new(q.clone())),
        events_out: Arc::new(q),
        host: Arc::new(NoopHost),
    };
    let mut el = EventLoop::new(handles, Arc::new(EventBus::new()), Box::new(NullSink), src, doc);
    el.clock = Arc::new(clock.clone());
    el.source_path = Some(p.actual);
    el.base_source_path = Some(p.base);
    let storage = storage.unwrap_or_default();
    if let Some(mut e) = env {
        if e.storage.is_none() {
            e.storage = Some(storage.clone() as Arc<dyn StorageBackend>);
        }
        el.script.set_env(e);
    }
    el.prepare_session();
    Rig { el, session, clock, storage, now: 0 }
}

fn local_env() -> PageScriptEnv {
    PageScriptEnv { storage: None, http_allow: Some(vec![G.to_string()]), http_loopback_test: false, http_limits: None, forbid_rust: false, ..Default::default() }
}

impl Rig {
    fn s(&self, k: &str) -> String {
        match self.session.state.read().get(k) {
            Some(StateValue::Str(s)) => s.clone(),
            other => format!("<{other:?}>"),
        }
    }
    fn set(&self, k: &str, v: &str) {
        self.session.state.write().set(k.into(), StateValue::Str(v.into()));
    }
    fn tick(&mut self, ms: u64) {
        self.now += ms;
        let t = MonoTime::from_duration(Duration::from_millis(self.now));
        self.clock.set(t);
        self.el.tick(t);
    }
    fn act(&mut self, a: &str) {
        self.el.handle_htmx_target(NodeId(0), a);
        self.tick(1);
        self.tick(1);
    }
    /// Key entry, the `ListModels` round trip (answered with one model list, when a request was
    /// made), then "Start chat" with `gemini-test` typed in the model field.
    fn save_key(&mut self) {
        self.set("key_input", KEY);
        self.act("save_key");
        if let Some(HttpOut::Fetch { id, .. }) = self.el.script.take_http_outbox().into_iter().next() {
            self.serve(id, &models_page(&[("gemini-test", "Test", true)], None));
        }
        self.set("model_input", "gemini-test");
        self.act("start");
    }
    /// A complete 200 answer with `body`.
    fn serve(&mut self, id: u64, body: &str) {
        self.serve_chunks(id, body, usize::MAX);
    }
    /// The same answer delivered in pieces of about `size` bytes (cut on character boundaries),
    /// then enough ticks for the script to read it slice by slice.
    fn serve_chunks(&mut self, id: u64, body: &str, size: usize) {
        self.feed(id, HttpIn::Head { status: 200 });
        let mut rest = body;
        while !rest.is_empty() {
            let mut cut = size.min(rest.len());
            while !rest.is_char_boundary(cut) {
                cut += 1;
            }
            let (a, b) = rest.split_at(cut);
            assert!(self.el.script.http_deliver(id, HttpIn::Data(a.to_string())));
            self.tick(1);
            rest = b;
        }
        assert!(self.el.script.http_deliver(id, HttpIn::End));
        for _ in 0..(body.len() / 1500 + 12) {
            self.tick(5);
        }
    }
    fn list_fetch(&mut self) -> (u64, String, Vec<(String, String)>) {
        let mut out = self.el.script.take_http_outbox();
        assert_eq!(out.len(), 1, "{out:?} status={}", self.s("status"));
        match out.remove(0) {
            HttpOut::Fetch { id, url, headers, method, stream, .. } => {
                assert_eq!(method, "GET");
                assert!(stream, "the list is read slice by slice");
                (id, url, headers)
            }
            o @ HttpOut::Cancel { .. } => panic!("{o:?}"),
        }
    }
    fn ask(&mut self, text: &str) -> (u64, String, Vec<(String, String)>, String) {
        self.set("chat_input", text);
        self.act("send");
        let mut out = self.el.script.take_http_outbox();
        assert_eq!(out.len(), 1, "{out:?} status={}", self.s("status"));
        match out.remove(0) {
            HttpOut::Fetch { id, url, headers, body, stream, .. } => {
                assert!(stream);
                (id, url, headers, body)
            }
            o @ HttpOut::Cancel { .. } => panic!("{o:?}"),
        }
    }
    fn feed(&mut self, id: u64, ev: HttpIn) {
        assert!(self.el.script.http_deliver(id, ev));
        self.tick(1);
        self.tick(1);
    }
}

/// A `ListModels` page. `(name, displayName, streams)`; every model also lists `generateContent`.
fn models_page(models: &[(&str, &str, bool)], next: Option<&str>) -> String {
    let items: Vec<String> = models
        .iter()
        .map(|(n, d, st)| {
            let m = if *st { "\"generateContent\",\"countTokens\"" } else { "\"embedContent\"" };
            // a description that imitates members, to prove strings are parsed whole
            format!("{{\"name\":\"models/{n}\",\"version\":\"1\",\"displayName\":\"{d}\",\"description\":\"{} \\\"name\\\": \\\"models/trap\\\"\",\"inputTokenLimit\":1000,\"supportedGenerationMethods\":[{m}],\"temperature\":1}}", "x".repeat(900))
        })
        .collect();
    let tok = next.map(|t| format!(",\"nextPageToken\":\"{t}\"")).unwrap_or_default();
    format!("{{\"models\":[{}]{tok}}}", items.join(","))
}

fn sse(text: &str) -> String {
    format!("data: {{\"candidates\":[{{\"content\":{{\"parts\":[{{\"text\":\"{text}\"}}],\"role\":\"model\"}},\"index\":0}}]}}\r\n\r\n")
}

// ---------------------------------------------------------------------------------------------
// Chat script under hostile answers
// ---------------------------------------------------------------------------------------------

/// Held: the request body is capped at 64 KiB (`HttpLimits::max_request_body`); after four
/// ~21 KB answers the next message is still sent (the history stays under the cap).
#[test]
fn bad_actor_chat_long_answers_fit_the_body_cap() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    let long = "lorem ipsum dolor sit amet ".repeat(800); // ~21 KB per answer
    for i in 0..4 {
        let (id, ..) = r.ask(&format!("essay {i}"));
        let mut body = String::new();
        for part in long.as_bytes().chunks(2000) {
            body.push_str(&sse(std::str::from_utf8(part).unwrap()));
        }
        r.serve_chunks(id, &body, 4096);
        assert!(r.el.script.last_error().is_none(), "{:?}", r.el.script.last_error());
    }
    r.set("chat_input", "one more");
    r.act("send");
    let out = r.el.script.take_http_outbox();
    assert!(
        out.iter().any(|o| matches!(o, HttpOut::Fetch { .. })),
        "after 4 long answers the next message is refused: status = {:?}",
        r.s("status")
    );
}

/// S-01: an answer that is one 60 KB line without a newline (never a complete SSE event)
/// traps the chat script with `OutOfFuel` (OXS-E0420). The page is dead until reload, and
/// with the script poisoned every later `event-htmx` falls through to `try_dispatch` (the
/// App Server path) with the bound-state snapshot. Any upstream (or a proxy / captive portal
/// answering 200) can kill the chat with one response.
#[test]
fn bad_actor_chat_endless_line_without_newline() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    let (id, ..) = r.ask("hi");
    let junk = format!("data: {{\"x\":\"{}", "A".repeat(60_000));
    r.serve_chunks(id, &junk, 8192);
    assert!(r.el.script.last_error().is_none(), "{:?}", r.el.script.last_error());
    for i in 1..=100 {
        assert!(r.s(&format!("m{i}")).len() <= 40_000, "m{i} too big");
    }
    r.set("chat_input", "again");
    r.act("send");
    assert!(r.el.script.take_http_outbox().iter().any(|o| matches!(o, HttpOut::Fetch { .. })), "status {}", r.s("status"));
}

/// Held: 70 turns never trap; the 100 message slots stay the only `m*` keys and the
/// request body stays small (8-message history).
#[test]
fn bad_actor_chat_many_turns_stay_capped() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    for i in 0..70 {
        let (id, _, _, body) = r.ask(&format!("q{i}"));
        assert!(body.len() < 8 * 1024, "turn {i}: body {}", body.len());
        r.serve(id, &sse(&format!("a{i}")));
        r.tick(2_100); // stay under the 30 requests/minute rate limit
    }
    assert!(r.el.script.last_error().is_none(), "{:?}", r.el.script.last_error());
    let n = r.session.state.read().iter().filter(|(k, _)| k.starts_with('m') && k[1..].parse::<u32>().is_ok()).count();
    assert!(n <= 100, "{n} message keys");
}

/// S-03: a model answer carrying terminal controls (ESC, C1 CSI, bidi RLO) lands verbatim in
/// page state (`m2`), which also feeds the ARIA mirror and any App Server snapshot. Display
/// text from the network should have C0/C1 controls (except \n, \t) and bidi overrides removed.
#[test]
fn bad_actor_chat_answer_controls_reach_page_state() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    let (id, ..) = r.ask("hi");
    r.serve(id, &sse("x\\u001b]0;pwned\\u0007\\u001b[2J\\u009b31m\\u202egnp.exe"));
    let m2 = r.s("m2");
    assert!(
        !m2.chars().any(|c| (c.is_control() && c != '\n' && c != '\t') || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')),
        "controls in m2: {m2:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// Allowlist and storage
// ---------------------------------------------------------------------------------------------

use oxiterm_core::script_net::{storage_namespace, AppStorage, HttpPolicy};

/// Held: ~50k mutated URLs around the allowed host. Whenever `check_url` accepts one, the
/// normalised URL parsed by a WHATWG parser (the `url` crate, as the browser does) names
/// exactly the allowed origin.
#[test]
fn bad_actor_allowlist_fuzz_never_reaches_another_origin() {
    let (p, rej) = HttpPolicy::from_entries(&[G], false);
    assert!(rej.is_empty());
    let pieces = [
        "https://", "HTTPS://", "http://", "https:/", "//", G, "GENERATIVELANGUAGE.googleapis.com", "evil.com", ".", "..", ":443", ":0443",
        ":8443", ":", "@", "%40", "%2e", "/", "\\", "?", "#", "&", ";", "[::1]", "127.0.0.1", "xn--e1a", "\t", "\u{3002}", "\u{ff0e}", "a",
        "%00", "%2f", " ", "/@evil.com", "?@evil.com", "//evil.com", "/..", "/%2e%2e/", "\u{0130}",
    ];
    let mut seed: u64 = fuzz_seed::seed("bad_actor_allowlist_fuzz_never_reaches_another_origin", 0x1234_5678_9abc_def1);
    let mut rnd = |m: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % m as u64) as usize
    };
    let mut accepted = 0;
    for _ in 0..50_000 {
        let n = 1 + rnd(6);
        let mut u = String::new();
        if rnd(3) > 0 {
            u.push_str("https://");
        }
        for _ in 0..n {
            u.push_str(pieces[rnd(pieces.len())]);
        }
        if let Ok(norm) = p.check_url(&u) {
            accepted += 1;
            let parsed = url::Url::parse(&norm).unwrap_or_else(|e| panic!("{u:?} -> {norm:?} does not parse: {e}"));
            assert_eq!(parsed.scheme(), "https", "{u:?} -> {norm:?}");
            assert_eq!(parsed.host_str(), Some(G), "{u:?} -> {norm:?}");
            assert_eq!(parsed.port_or_known_default(), Some(443), "{u:?} -> {norm:?}");
            assert!(parsed.username().is_empty() && parsed.password().is_none(), "{u:?} -> {norm:?}");
        }
    }
    assert!(accepted > 50, "the fuzz must exercise accepted URLs too ({accepted})");
}

/// Held: entries that try to widen the list (wildcards, suffixes, IPs, userinfo, IDN,
/// trailing dots, http) are refused; the page list only narrows.
#[test]
fn bad_actor_allowlist_entries_cannot_widen() {
    let (p, _) = HttpPolicy::from_entries(
        &["*.googleapis.com", ".googleapis.com", "googleapis.com.", "a@googleapis.com", "127.0.0.1", "[::1]", "0x7f.1", "http://x.com", "ex\u{0430}mple.com", "x.com/path", "x.com:0", "x.com:65536"],
        false,
    );
    assert!(p.is_empty(), "{:?}", p.origins());
    let (op, _) = HttpPolicy::from_entries(&[G], false);
    assert!(op.intersect_page(&["evil.com", "googleapis.com"]).is_empty());
}

/// S-06: `storage_namespace` folds every character outside `[A-Za-z0-9_/-]` to `_`, so two
/// different apps share one storage namespace: `demos/my.chat` and `demos/my_chat` read and
/// write each other's keys (e.g. the saved Gemini key).
#[test]
fn bad_actor_storage_namespace_collision() {
    assert_ne!(storage_namespace("demos/my.chat.thtml"), storage_namespace("demos/my_chat.thtml"));
    let mem = Arc::new(MemoryStorage::new());
    let a = AppStorage::new(mem.clone(), &storage_namespace("demos/my.chat.thtml"));
    let b = AppStorage::new(mem, &storage_namespace("demos/my_chat.thtml"));
    a.set("gemini_key", "SECRET").unwrap();
    assert!(b.get("gemini_key").is_err(), "another app read the key");
}

/// Held: storage caps — key length/controls, value size, key count and app bytes, and one
/// app can never see another's prefix.
#[test]
fn bad_actor_storage_caps_hold() {
    use oxiterm_core::script_net::{STORAGE_MAX_APP_BYTES, STORAGE_MAX_KEY, STORAGE_MAX_KEYS, STORAGE_MAX_VALUE};
    let mem = Arc::new(MemoryStorage::new());
    let s = AppStorage::new(mem.clone(), "app");
    assert!(s.set("", "v").is_err());
    assert!(s.set(&"k".repeat(STORAGE_MAX_KEY + 1), "v").is_err());
    assert!(s.set("a\u{0}b", "v").is_err() && s.set("a\nb", "v").is_err() && s.set("a\u{9b}b", "v").is_err());
    assert!(s.set("big", &"v".repeat(STORAGE_MAX_VALUE + 1)).is_err());
    let mut total = 0;
    for i in 0..STORAGE_MAX_KEYS + 5 {
        if s.set(&format!("k{i}"), &"x".repeat(STORAGE_MAX_VALUE / 4)).is_ok() {
            total += 1;
        }
    }
    assert!(total <= STORAGE_MAX_KEYS);
    let bytes: usize = mem.snapshot().iter().map(|(k, v)| k.len() + v.len()).sum();
    assert!(bytes <= STORAGE_MAX_APP_BYTES + STORAGE_MAX_KEYS * 32, "{bytes}");
    let other = AppStorage::new(mem.clone(), "app2");
    assert!(other.get("k0").is_err());
    // prefix confusion: namespace "app" + key ":x" vs namespace "app:" impossible (no ':' in ns)
    assert!(!storage_namespace("app:").contains(':'));
}

// ---------------------------------------------------------------------------------------------
// What leaves the browser through the App Server path (local mode with an App Server configured)
// ---------------------------------------------------------------------------------------------

struct Capture(Arc<StdMutex<Vec<String>>>);
impl oxiterm_core::action::ActionHandler for Capture {
    fn dispatch(&self, payload: oxiterm_core::action::DispatchPayload, _reply: oxiterm_core::action::ActionReply) {
        self.0.lock().unwrap().push(serde_json::to_string(&payload).unwrap());
    }
}

/// Held: with a live script every chat action is claimed by the script; nothing is ever
/// dispatched to the App Server path (in local mode: POST /oxiui/local/events), so neither the
/// key nor the conversation leaves the browser that way.
#[test]
fn bad_actor_chat_live_script_never_dispatches() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    let seen = Arc::new(StdMutex::new(Vec::new()));
    r.el.action_handler = Some(Arc::new(Capture(seen.clone())));
    r.save_key();
    let (id, ..) = r.ask("my private question");
    r.serve(id, &sse("answer"));
    r.act("forget");
    assert!(seen.lock().unwrap().is_empty(), "{:?}", seen.lock().unwrap());
}

/// S-08: after a trap (S-01: one 60 KB line), `try_handle_action` returns `None` and every chat
/// action falls through to `try_dispatch`: the bound-state snapshot (the visitor's typed message,
/// the key hint `AIza...bc (36 characters)`, model, status) goes to the App Server path — in
/// local mode a POST to the OxiTerm origin — contrary to "sent only to Google". (Only with an App
/// Server configured for the deployment, `LocalConfig::actions`.) The key itself was not seen in
/// this run (the later `save_key` produced no dispatch), but `key_input` is in the snapshot
/// whenever it is non-empty (bind-value of the password input).
#[test]
fn bad_actor_chat_after_trap_actions_leak_to_the_app_server_path() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    let seen = Arc::new(StdMutex::new(Vec::new()));
    r.el.action_handler = Some(Arc::new(Capture(seen.clone())));
    r.save_key();
    let (id, ..) = r.ask("hi");
    let junk = format!("data: {{\"x\":\"{}", "A".repeat(60_000));
    r.serve_chunks(id, &junk, 8192);
    // Re-pointed by the lead (2026-12-01): after the S-01 fix this stream no longer traps the chat, so
    // the original precondition cannot hold. The test now checks both halves on the real chat page:
    // the hostile stream leaves the script alive (S-01) and nothing leaves via the App Server path
    // (S-08). The trapped-script half of S-08 is `fix_trapped_script_actions_fail_closed` /
    // `fix_script_dead_in_main_fails_closed` (a script that spins until it runs out of fuel).
    assert!(r.el.script.last_error().is_none() && !r.el.script.is_poisoned(), "S-01: the hostile stream must not kill the chat script: {:?}", r.el.script.last_error());
    r.set("chat_input", "my private question");
    r.act("send");
    r.set("key_input", KEY);
    r.act("save_key");
    let all = seen.lock().unwrap().join("\n");
    assert!(!all.contains("my private question") && !all.contains(KEY), "left the browser via the App Server path: {all}");
}

// ---------------------------------------------------------------------------------------------
// Fix tests (2026-11-30): a dead script fails closed; hostile streams of every shape survive
// ---------------------------------------------------------------------------------------------

const BOOM_PAGE: &str = r#"
<screen>
  <script lang="oxs">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void {
      ui.set_str("note", "mine");
      ui.on_action("boom", (_a: string) => {
        while (true) {}
      });
      ui.on_action("send", (_a: string) => {
        ui.set_str("note", "sent");
      });
    }
  </script>
  <input type="password" bind-value="pw"/>
  <input bind-value="msg"/>
  <text bind-state="note">x</text>
  <button event-htmx="send">go</button>
</screen>
"#;

/// S-08 general rule: once a page script trapped, none of its actions (nor any other non-navigation
/// action of that page) falls through to the App Server path; the banner stays.
#[test]
fn fix_trapped_script_actions_fail_closed() {
    let mut r = rig_custom(&[("boom.thtml", BOOM_PAGE)], &[], "boom.thtml", Some(local_env()), None);
    let seen = Arc::new(StdMutex::new(Vec::new()));
    r.el.action_handler = Some(Arc::new(Capture(seen.clone())));
    r.set("msg", "my private message");
    r.act("boom");
    assert!(r.el.script.is_poisoned());
    r.act("send");
    r.act("whatever_else");
    assert!(seen.lock().unwrap().is_empty(), "dispatched: {:?}", seen.lock().unwrap());
    assert!(r.el.doc.arena.iter().any(|(_, n)| n.attrs.id.as_deref() == Some("oxs-diagnostic-banner")));
}

/// A script that never finished `main` (trap in main) is dead too: nothing is dispatched.
#[test]
fn fix_script_dead_in_main_fails_closed() {
    let page = r#"<screen><script lang="oxs">
    import { Ui } from "host:ui";
    export function main(ui: Ui): void { while (true) {} }
  </script><input bind-value="msg"/><button event-htmx="send">go</button></screen>"#;
    let mut r = rig_custom(&[("dead.thtml", page)], &[], "dead.thtml", Some(local_env()), None);
    let seen = Arc::new(StdMutex::new(Vec::new()));
    r.el.action_handler = Some(Arc::new(Capture(seen.clone())));
    r.set("msg", "private");
    r.act("send");
    assert!(seen.lock().unwrap().is_empty(), "dispatched: {:?}", seen.lock().unwrap());
}

/// S-01: hostile answers of many shapes and sizes never trap the chat and leave it usable.
#[test]
fn fix_chat_survives_hostile_streams() {
    let shapes: Vec<(&str, String)> = vec![
        ("150k one line", format!("data: {{\"x\":\"{}", "B".repeat(150_000))),
        ("27k short lines", "data: {}\n".repeat(3_000)),
        ("20k newlines", "\n".repeat(20_000)),
        ("long text member", format!("data: {{\"text\":\"{}\"}}\n", "D".repeat(30_000))),
    ];
    for (name, body) in shapes {
        let mut r = rig("chat.thtml", Some(local_env()), None);
        r.save_key();
        let (id, ..) = r.ask("hi");
        r.serve_chunks(id, &body, 32_768);
        for _ in 0..(body.len() / 1500 + 40) {
            r.tick(5);
        }
        assert!(r.el.script.last_error().is_none(), "{name}: {:?}", r.el.script.last_error());
        for i in 1..=100 {
            assert!(r.s(&format!("m{i}")).len() <= 40_000, "{name}: m{i} too big");
        }
        r.set("chat_input", "again");
        r.act("send");
        assert!(r.el.script.take_http_outbox().iter().any(|o| matches!(o, HttpOut::Fetch { .. })), "{name}: not usable again, status {}", r.s("status"));
    }
}

/// A runaway answer is cut with a visible note.
#[test]
fn fix_chat_long_answer_gets_a_cut_note() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    let (id, ..) = r.ask("hi");
    let mut body = String::new();
    for _ in 0..40 {
        body.push_str(&sse(&"w".repeat(1000)));
    }
    r.serve_chunks(id, &body, 4096);
    assert!(r.el.script.last_error().is_none());
    assert!(r.s("m2").contains("was cut"), "no note: {}", &r.s("m2")[r.s("m2").len().saturating_sub(80)..]);
}

/// S-07 (browser side): with `redact_password_binds` (local mode) a forwarded action carries no
/// password-bound value, even when another node binds the same key for display; other keys stay.
#[test]
fn fix_password_bound_values_are_not_posted() {
    let page = r#"<screen><input type="password" bind-value="pw"/><text bind-state="pw">x</text><input bind-value="name"/><button event-htmx="go">go</button></screen>"#;
    for (redact, expect_pw) in [(true, false), (false, true)] {
        let mut r = rig_custom(&[("p.thtml", page)], &[], "p.thtml", None, None);
        let seen = Arc::new(StdMutex::new(Vec::new()));
        r.el.action_handler = Some(Arc::new(Capture(seen.clone())));
        r.el.redact_password_binds = redact;
        r.set("pw", "hunter2");
        r.set("name", "ann");
        r.act("go");
        let all = seen.lock().unwrap().join("\n");
        assert!(all.contains("ann"), "{all}");
        assert_eq!(all.contains("hunter2"), expect_pw, "redact={redact}: {all}");
    }
}

/// S-07 across pages: a key typed into a password input on page A stays out of the snapshot posted
/// from page B, which only displays it.
#[test]
fn fix_password_key_stays_secret_on_the_next_page() {
    let a = r#"<screen><input type="password" bind-value="api_key"/><button event-htmx="b.thtml">next</button></screen>"#;
    let b = r#"<screen><text bind-state="api_key">x</text><input bind-value="name"/><button event-htmx="go">go</button></screen>"#;
    let mut r = rig_custom(&[("a.thtml", a), ("b.thtml", b)], &[], "a.thtml", None, None);
    let seen = Arc::new(StdMutex::new(Vec::new()));
    r.el.action_handler = Some(Arc::new(Capture(seen.clone())));
    r.el.redact_password_binds = true;
    r.set("api_key", "hunter2");
    r.set("name", "ann");
    r.act("b.thtml");
    r.act("go");
    let all = seen.lock().unwrap().join("\n");
    assert!(all.contains("ann"), "no dispatch from page b: {all}");
    assert!(!all.contains("hunter2"), "{all}");
}

/// S-08 must not outlive the page: after a trapped script, navigating to a page WITHOUT a script
/// restores the normal App Server path.
#[test]
fn fix_dead_script_does_not_block_a_scriptless_page() {
    let plain = r#"<screen><input bind-value="msg"/><button event-htmx="go">go</button></screen>"#;
    let mut r = rig_custom(&[("boom.thtml", BOOM_PAGE), ("plain.thtml", plain)], &[], "boom.thtml", Some(local_env()), None);
    let seen = Arc::new(StdMutex::new(Vec::new()));
    r.el.action_handler = Some(Arc::new(Capture(seen.clone())));
    r.act("boom");
    assert!(r.el.script.is_poisoned());
    r.act("plain.thtml");
    r.set("msg", "hello");
    r.act("go");
    assert!(seen.lock().unwrap().join("\n").contains("hello"), "no dispatch from the scriptless page");
}
