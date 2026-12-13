#![allow(clippy::too_many_lines)]
//! U.ChatDemo: the real `examples/demos/chat.{thtml,oxs}` against a fake HTTP transport.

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

#[test]
fn server_driven_mode_has_no_capabilities_and_shows_the_notice_state() {
    let mut r = rig("chat.thtml", None, None);
    assert!(r.el.script.last_error().is_none(), "{:?}", r.el.script.last_error());
    assert_eq!(r.s("mode"), "unavailable");
    assert!(r.s("screen").starts_with("<None"), "no key form state in server mode");
    r.set("chat_input", "hello");
    r.act("send");
    assert!(r.el.script.take_http_outbox().is_empty());
    assert!(r.storage.snapshot().is_empty());
}

#[test]
fn http_without_an_operator_allowlist_is_unavailable() {
    let env = PageScriptEnv { storage: None, http_allow: None, ..Default::default() };
    let mut r = rig("chat.thtml", Some(env), None);
    assert_eq!(r.s("mode"), "local", "storage works");
    r.save_key();
    r.set("chat_input", "x");
    r.act("send");
    assert!(r.el.script.take_http_outbox().is_empty());
    assert!(r.s("status").contains("not available"), "{}", r.s("status"));
}

#[test]
fn page_hosts_and_operator_list_must_both_name_the_host() {
    let env = PageScriptEnv { http_allow: Some(vec!["other.example.com".into()]), ..local_env() };
    let mut r = rig("chat.thtml", Some(env), None);
    r.save_key();
    r.set("chat_input", "x");
    r.act("send");
    assert!(r.el.script.take_http_outbox().is_empty());
    assert!(r.s("status").contains("refused"), "{}", r.s("status"));
    assert_eq!(r.s("chat_input"), "x", "the text is given back");
}

#[test]
fn key_entry_storage_streaming_answer_and_forget() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    assert!(r.el.script.last_error().is_none(), "{:?}", r.el.script.last_error());
    assert_eq!(r.s("mode"), "local");
    assert_eq!(r.s("screen"), "setup");
    assert_eq!(r.s("model_input"), "", "no hard-coded default model");

    // a malformed key is refused and never kept in page state
    r.set("key_input", "short");
    r.act("save_key");
    assert!(r.s("status").contains("does not look like"), "{}", r.s("status"));
    assert_eq!(r.s("key_input"), "");
    assert!(r.storage.snapshot().is_empty());

    r.save_key();
    assert_eq!(r.s("screen"), "chat");
    assert_eq!(r.s("key_input"), "", "the key is blanked in page state");
    let hint = r.s("key_hint");
    assert!(hint.contains("AIza") && !hint.contains(KEY) && hint.contains("gemini-test"), "{hint}");
    let stored = r.storage.snapshot();
    assert_eq!(stored.len(), 2, "{stored:?}");
    assert!(stored.keys().all(|k| k.starts_with("oxiterm.oxs.chat:")), "{stored:?}");
    assert!(stored.values().any(|v| v == KEY));
    for (k, v) in r.session.state.read().iter() {
        if let StateValue::Str(s) = v {
            assert!(!s.contains(KEY), "key leaked into state key {k}");
        }
    }

    let (id, url, headers, body) = r.ask("Say \"hi\"\nand more \u{105}");
    assert_eq!(url, format!("https://{G}/v1beta/models/gemini-test:streamGenerateContent?alt=sse"));
    assert!(headers.iter().any(|(n, v)| n == "x-goog-api-key" && v == KEY), "{headers:?}");
    assert!(!url.contains(KEY) && !body.contains(KEY));
    assert_eq!(body, "{\"contents\":[{\"role\":\"user\",\"parts\":[{\"text\":\"Say \\\"hi\\\"\\nand more \u{105}\"}]}]}");
    assert_eq!(r.s("chat_input"), "");
    assert_eq!(r.s("m1"), "You: Say \"hi\"\nand more \u{105}");

    // the answer streams in: chunks split mid-line and mid-escape
    r.feed(id, HttpIn::Head { status: 200 });
    let a = sse("Hel");
    let b = sse("lo \\u0105 \\ud83d\\ude00 \\\"q\\\" \\\\ \\n\u{15b}");
    let whole = format!("{a}{b}");
    let cut1 = a.len() - 7;
    r.feed(id, HttpIn::Data(whole[..cut1].to_string()));
    assert_eq!(r.s("m2"), "AI: ", "no complete line yet");
    let cut2 = a.len() + 30;
    r.feed(id, HttpIn::Data(whole[cut1..cut2].to_string()));
    assert_eq!(r.s("m2"), "AI: Hel", "first line complete, streamed");
    r.feed(id, HttpIn::Data(whole[cut2..].to_string()));
    assert_eq!(r.s("m2"), "AI: Hello \u{105} \u{1F600} \"q\" \\ \n\u{15b}");
    r.feed(id, HttpIn::End);
    assert_eq!(r.s("status"), "Ready.");

    // the second turn carries the history (and not the key in the body)
    let (_, _, _, body2) = r.ask("again");
    assert!(body2.contains("\"role\":\"model\"") && body2.contains("Hello") && body2.contains("again"), "{body2}");
    assert!(!body2.contains(KEY));

    // forget: key gone from storage and state, in-flight request cancelled
    r.act("forget");
    assert_eq!(r.s("screen"), "setup");
    assert!(r.storage.snapshot().values().all(|v| v != KEY), "{:?}", r.storage.snapshot());
    assert!(r.el.script.take_http_outbox().iter().any(|o| matches!(o, HttpOut::Cancel { .. })));
    assert_eq!(r.s("m1"), "");
}

#[test]
fn a_stored_key_is_used_on_the_next_visit_by_either_variant() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    let r2 = rig("chat_mobile.thtml", Some(local_env()), Some(r.storage.clone()));
    assert_eq!(r2.s("screen"), "chat", "{:?}", r2.el.script.last_error());
    assert_eq!(r2.s("model_input"), "gemini-test");
}

#[test]
fn api_errors_are_shown_cleanly_and_never_echo_the_key() {
    let cases: &[(u16, &str, &str)] = &[
        (400, "{\"error\":{\"code\":400,\"message\":\"API key not valid. Please pass a valid API key.\",\"status\":\"INVALID_ARGUMENT\"}}", "API key was rejected"),
        (429, "{\"error\":{\"code\":429,\"message\":\"Quota exceeded for metric\",\"status\":\"RESOURCE_EXHAUSTED\"}}", "Quota used up"),
        (404, "{\"error\":{\"code\":404,\"message\":\"models/x is not found\"}}", "Model not found"),
        (503, "{\"error\":{\"message\":\"overloaded\"}}", "having trouble"),
    ];
    for (status, body, want) in cases {
        let mut r = rig("chat.thtml", Some(local_env()), None);
        r.save_key();
        let (id, ..) = r.ask("hello");
        r.feed(id, HttpIn::Head { status: *status });
        let (a, b) = body.split_at(body.len() / 2);
        r.feed(id, HttpIn::Data(a.to_string()));
        r.feed(id, HttpIn::Data(b.to_string()));
        r.feed(id, HttpIn::End);
        let st = r.s("status");
        assert!(st.contains(want), "{status}: {st}");
        assert_eq!(r.s("chat_input"), "hello", "text returned for a retry");
        assert_eq!(r.s("m1"), "");
    }
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    let (id, ..) = r.ask("hello");
    r.feed(id, HttpIn::Head { status: 400 });
    r.feed(id, HttpIn::Data(format!("{{\"error\":{{\"message\":\"bad {KEY} here\"}}}}")));
    r.feed(id, HttpIn::End);
    assert!(!r.s("status").contains(KEY) && r.s("status").contains("[key]"), "{}", r.s("status"));
}

#[test]
fn network_errors_timeouts_and_redirects() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    let (id, ..) = r.ask("hello");
    r.feed(id, HttpIn::Error(1));
    assert!(r.s("status").contains("No connection"), "{}", r.s("status"));
    assert_eq!(r.s("chat_input"), "hello");

    let (id, ..) = r.ask("hello");
    r.feed(id, HttpIn::Head { status: 302 });
    assert!(r.s("status").contains("redirected"), "{}", r.s("status"));
    assert!(r.el.script.take_http_outbox().iter().any(|o| matches!(o, HttpOut::Cancel { id: i } if *i == id)));

    // no answer at all: the host times the request out (120 s) with no help from the embedder
    let _ = r.ask("hello");
    r.tick(121_000);
    r.tick(1);
    assert!(r.s("status").contains("timed out"), "{}", r.s("status"));
}

#[test]
fn navigation_aborts_in_flight_requests_and_drops_late_answers() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    let (id, ..) = r.ask("hello");
    r.feed(id, HttpIn::Head { status: 200 });
    r.el.handle_htmx_target(NodeId(0), "chat_mobile.thtml");
    r.tick(1);
    let outs = r.el.script.take_http_outbox();
    assert!(outs.iter().any(|o| matches!(o, HttpOut::Cancel { id: i } if *i == id)), "{outs:?}");
    assert!(!r.el.script.http_deliver(id, HttpIn::Data(sse("late"))), "a late answer of the old instance is ignored");
}

#[test]
fn model_list_pages_filtering_default_pick_and_storage() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.set("key_input", KEY);
    r.act("save_key");
    assert_eq!(r.s("screen"), "models");
    assert_eq!(r.s("key_input"), "");
    let (id, url, headers) = r.list_fetch();
    assert_eq!(url, format!("https://{G}/v1beta/models?pageSize=100"));
    assert!(headers.iter().any(|(n, v)| n == "x-goog-api-key" && v == KEY));
    assert!(!url.contains(KEY));
    // page 1: an embedding model (filtered), a pro model; a next page token that needs encoding
    r.serve(id, &models_page(&[("text-embedding-x", "Embed", false), ("gemini-mock-pro", "Mock Pro", true)], Some("T/+=")));
    assert_eq!(r.s("status"), "Loading the model list...", "waits for the next page");
    let (id2, url2, _) = r.list_fetch();
    assert_eq!(url2, format!("https://{G}/v1beta/models?pageSize=100&pageToken=T%2f%2b%3d"));
    r.serve(id2, &models_page(&[("gemini-mock-flash", "Mock Flash", true)], None));
    assert_eq!(r.s("ml1"), "  Mock Pro (gemini-mock-pro)");
    assert_eq!(r.s("ml2"), "* Mock Flash (gemini-mock-flash)", "first flash preselected");
    assert_eq!(r.s("ml3"), "");
    assert_eq!(r.s("model_input"), "gemini-mock-flash");
    assert_eq!(r.s("models_more"), "");
    assert!(!r.s("ml1").contains("Embed") && !r.s("ml2").contains("trap"));
    // pick the first one, start
    r.act("pick1");
    assert_eq!(r.s("model_input"), "gemini-mock-pro");
    assert!(r.s("ml1").starts_with("* "));
    // a bad typed name is refused, a good one starts the chat and is remembered
    r.set("model_input", "../x?key=1");
    r.act("start");
    assert_eq!(r.s("screen"), "models");
    r.set("model_input", "gemini-mock-pro");
    r.act("start");
    assert_eq!(r.s("screen"), "chat");
    assert!(r.s("key_hint").contains("model gemini-mock-pro"));
    assert!(r.storage.snapshot().iter().any(|(k, v)| k.ends_with(":gemini_model") && v == "gemini-mock-pro"));
    let (_, url, _, _) = r.ask("hi");
    assert!(url.contains("/models/gemini-mock-pro:streamGenerateContent"), "{url}");
    // "Change model" lists again and preselects the stored/typed model
    r.act("change_model");
    assert_eq!(r.s("screen"), "models");
    let mut out = r.el.script.take_http_outbox();
    let fid = out.iter().find_map(|o| if let HttpOut::Fetch { id, .. } = o { Some(*id) } else { None }).expect("list request");
    out.clear();
    r.serve(fid, &models_page(&[("a-model", "A", true), ("gemini-mock-pro", "Mock Pro", true)], None));
    assert_eq!(r.s("model_input"), "gemini-mock-pro");
    assert!(r.s("ml2").starts_with("* "));
}

#[test]
fn model_list_more_button_and_many_models() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.set("key_input", KEY);
    r.act("save_key");
    let (id, ..) = r.list_fetch();
    let names: Vec<String> = (0..8).map(|i| format!("m{i}")).collect();
    let list: Vec<(&str, &str, bool)> = names.iter().map(|n| (n.as_str(), "M", true)).collect();
    r.serve(id, &models_page(&list, None));
    assert_eq!(r.s("models_more"), "yes");
    assert_eq!(r.s("model_input"), "m0", "no flash: the first");
    assert_eq!(r.s("ml6"), "  M (m5)");
    r.act("models_more");
    assert_eq!(r.s("ml1"), "  M (m6)");
    assert_eq!(r.s("ml3"), "");
    r.act("pick2");
    assert_eq!(r.s("model_input"), "m7");
    r.act("models_more");
    assert_eq!(r.s("ml1"), "  M (m0)", "wraps to the first page");
}

#[test]
fn model_list_errors_are_clean_and_the_text_field_stays() {
    for (status, body, want) in [
        (400u16, "{\"error\":{\"message\":\"API key not valid. Please pass a valid API key.\"}}", "API key was rejected"),
        (429, "{\"error\":{\"message\":\"quota\"}}", "Quota used up"),
        (404, "{}", "model list was not found"),
    ] {
        let mut r = rig("chat.thtml", Some(local_env()), None);
        r.set("key_input", KEY);
        r.act("save_key");
        let (id, ..) = r.list_fetch();
        r.feed(id, HttpIn::Head { status });
        r.feed(id, HttpIn::Data(body.to_string()));
        r.feed(id, HttpIn::End);
        for _ in 0..10 {
            r.tick(5);
        }
        let st = r.s("status");
        assert!(st.contains(want) && st.contains("type a model name"), "{status}: {st}");
        assert_eq!(r.s("screen"), "models");
        assert_eq!(r.s("ml1"), "");
        // the free-text fallback still starts the chat
        r.set("model_input", "gemini-typed");
        r.act("start");
        assert_eq!(r.s("screen"), "chat");
    }
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.set("key_input", KEY);
    r.act("save_key");
    let (id, ..) = r.list_fetch();
    r.feed(id, HttpIn::Error(1));
    assert!(r.s("status").contains("No connection"), "{}", r.s("status"));
}

#[test]
fn a_stored_key_without_a_stored_model_opens_the_model_list() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    // drop the stored model, keep the key
    let model_key = r.storage.snapshot().keys().find(|k| k.ends_with(":gemini_model")).cloned().unwrap();
    r.storage.remove(&model_key).unwrap();
    let mut r2 = rig("chat.thtml", Some(local_env()), Some(r.storage.clone()));
    assert_eq!(r2.s("screen"), "models");
    assert_eq!(r2.list_fetch().1, format!("https://{G}/v1beta/models?pageSize=100"));
}

const REAL_LIST: &str = include_str!("fixtures/gemini_models_real.json");

fn start_listing(r: &mut Rig) -> u64 {
    r.set("key_input", KEY);
    r.act("save_key");
    r.list_fetch().0
}

fn names(r: &Rig) -> Vec<String> {
    // every model slot of every page
    (1..=6).map(|i| r.s(&format!("ml{i}"))).collect()
}

#[test]
fn the_real_gemini_list_loads_in_slices_without_a_trap() {
    // 65 models, 31 KB, pretty printed, `generateContent` only (no `streamGenerateContent`).
    for size in [usize::MAX, 3000, 200] {
        let mut r = rig("chat.thtml", Some(local_env()), None);
        let id = start_listing(&mut r);
        r.serve_chunks(id, REAL_LIST, size);
        assert!(r.el.script.last_error().is_none(), "size {size}: {:?}", r.el.script.last_error());
        assert_eq!(r.s("model_input"), "gemini-2.5-flash", "size {size}: {}", r.s("status"));
        assert!(r.s("status").starts_with("Pick a model"), "{}", r.s("status"));
        assert_eq!(r.s("models_more"), "yes");
        let first = names(&r);
        assert_eq!(first[0], "* Gemini 2.5 Flash (gemini-2.5-flash)", "{first:?}");
        assert_eq!(first[1], "  Gemini 2.5 Pro (gemini-2.5-pro)");
        // page through: no text/image/audio-only model, no duplicates
        let mut seen: Vec<String> = Vec::new();
        for _ in 0..12 {
            for l in names(&r).into_iter().filter(|l| !l.is_empty()) {
                if !seen.contains(&l) {
                    seen.push(l);
                }
            }
            r.act("models_more");
        }
        assert!(seen.len() >= 15 && seen.len() <= 40, "{} models: {seen:?}", seen.len());
        for bad in ["tts", "image", "banana", "lyria", "embedding", "transcribe"] {
            assert!(!seen.iter().any(|l| l.contains(bad)), "{bad} in {seen:?}");
        }
    }
}

#[test]
fn a_very_big_multi_page_list_never_traps_and_caps_the_models() {
    // 3 pages of 100 models, descriptions of 600 characters with quotes, braces and fake members:
    // about 270 KB in all, far more than the real API sends.
    let mut r = rig("chat.thtml", Some(local_env()), None);
    let mut id = start_listing(&mut r);
    for page in 0..3 {
        let items: Vec<String> = (0..100)
            .map(|i| {
                let n = page * 100 + i;
                format!(
                    "{{\"name\":\"models/gemini-big-{n}-flash\",\"version\":\"001\",\"displayName\":\"Big Model {n}\",\"description\":\"{} \\\"name\\\": \\\"models/trap\\\", \\\"nextPageToken\\\": \\\"evil\\\" {{}} [] \",\"inputTokenLimit\":1,\"outputTokenLimit\":2,\"supportedGenerationMethods\":[\"generateContent\",\"countTokens\"],\"temperature\":1,\"topP\":0.95,\"topK\":64,\"thinking\":true}}",
                    "lorem ipsum ą ".repeat(30)
                )
            })
            .collect();
        let next = if page < 2 { format!(",\"nextPageToken\":\"tok{page}\"") } else { String::new() };
        let body = format!("{{\"models\":[{}]{next}}}", items.join(","));
        assert!(body.len() > 70_000, "{}", body.len());
        r.serve_chunks(id, &body, 5000);
        assert!(r.el.script.last_error().is_none(), "page {page}: {:?}", r.el.script.last_error());
        if page < 2 {
            let (nid, url, _) = r.list_fetch();
            assert!(url.ends_with(&format!("&pageToken=tok{page}")), "{url}");
            id = nid;
        }
    }
    assert_eq!(r.s("model_input"), "gemini-big-0-flash", "{}", r.s("status"));
    assert!(r.s("status").starts_with("Pick a model"), "{}", r.s("status"));
    // the models are capped at 200 (3 pages x 100 = 300 offered)
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..40 {
        for l in names(&r).into_iter().filter(|l| !l.is_empty()) {
            seen.insert(l);
        }
        r.act("models_more");
    }
    assert_eq!(seen.len(), 200, "capped");
    assert!(!seen.iter().any(|l| l.contains("trap")));
}

#[test]
fn a_broken_list_answer_shows_a_message_and_keeps_the_text_field() {
    for body in ["", "not json at all", "{\"models\":[{\"name\":\"models/x", "{\"models\":[]}"] {
        let mut r = rig("chat.thtml", Some(local_env()), None);
        let id = start_listing(&mut r);
        r.serve(id, body);
        assert!(r.el.script.last_error().is_none(), "{body:?}: {:?}", r.el.script.last_error());
        assert_eq!(r.s("screen"), "models");
        let st = r.s("status");
        assert!(st.contains("type a model name") || st.contains("Type a model name"), "{body:?}: {st}");
        r.set("model_input", "gemini-typed");
        r.act("start");
        assert_eq!(r.s("screen"), "chat", "{body:?}");
    }
}

/// A page whose script traps on an action (endless loop = out of fuel).
const TRAP_THTML: &str = "<style>.b{border-style: single;}</style><script lang=\"oxs\" src=\"t.oxs\" caps=\"ui,storage\"/><box style=\"flex-direction: column; width: 40; height: 10;\"><text>page</text><box class=\"b\" event-htmx=\"boom\"><text>boom</text></box></box>";
const TRAP_OXS: &str = "import { Ui } from \"host:ui\";\nimport { Storage } from \"host:storage\";\nexport function main(ui: Ui, _s: Storage): void {\n  ui.on_action(\"boom\", (_a: string) => {\n    let t: i64 = 0;\n    for (const i of range(0, 2000000000)) {\n      t += i as i64;\n    }\n    ui.set_i64(\"t\", t);\n  });\n}\n";

fn banner(r: &Rig) -> Option<(String, Option<f32>, oxiterm_proto::style::Position)> {
    let doc = &r.el.doc;
    doc.arena.iter().find(|(_, n)| n.attrs.id.as_deref() == Some("oxs-diagnostic-banner")).map(|(_, n)| {
        let text = n.children.iter().filter_map(|&c| doc.arena.get(c)).filter_map(|c| c.text.clone()).collect::<Vec<_>>().join(" | ");
        (text, n.style.width, n.style.position)
    })
}

#[test]
fn a_trap_in_the_local_mode_is_explained_and_the_banner_stays_inside_the_page() {
    let mut r = rig_custom(&[("t.thtml", TRAP_THTML)], &[("t.oxs", TRAP_OXS)], "t.thtml", Some(local_env()), None);
    assert!(banner(&r).is_none());
    r.act("boom");
    let (text, width, pos) = banner(&r).expect("banner after the trap");
    assert!(text.contains("OxiScript trap") && text.contains("fuel"), "the reason is shown in the local mode: {text}");
    assert_eq!(pos, oxiterm_proto::style::Position::Absolute, "out of the flow: it cannot push the page aside");
    assert_eq!(width, Some(40.0), "as wide as the page, not wider");
    // the same trap WITHOUT the local environment (server-driven / SSH): generic, no details
    let mut r = rig_custom(&[("t.thtml", TRAP_THTML)], &[("t.oxs", TRAP_OXS)], "t.thtml", None, None);
    r.act("boom");
    let (text, ..) = banner(&r).expect("banner");
    assert!(text.contains("Script error") && !text.contains("fuel"), "generic outside the local mode: {text}");
}

// ---- U.Scroll: the conversation is a scroll box that follows a streamed answer -------------------

impl Rig {
    /// The screen rows (the front buffer after the last frame), trailing blanks cut.
    fn rows(&self) -> Vec<String> {
        let b = &self.el.buffer.front;
        (0..b.height as usize)
            .map(|y| b.cells[y * b.width as usize..(y + 1) * b.width as usize].iter().filter(|c| !c.skip).map(|c| c.ch).collect::<String>().trim_end().to_string())
            .collect()
    }
    /// A frame is drawn once the limiter lets it through.
    fn settle(&mut self) {
        for _ in 0..4 {
            self.tick(40);
        }
    }
    fn wheel(&mut self, down: bool, n: usize) {
        for _ in 0..n {
            let now = MonoTime::from_duration(Duration::from_millis(self.now));
            self.el.handle_event(
                oxiterm_proto::input::InputEvent::MouseEvent(oxiterm_proto::input::MouseInput {
                    col: 10,
                    row: 10,
                    button: if down { oxiterm_proto::input::MouseButton::WheelDown } else { oxiterm_proto::input::MouseButton::WheelUp },
                    action: oxiterm_proto::input::MouseAction::Press,
                    modifiers: oxiterm_proto::input::KeyModifiers::default(),
                }),
                now,
            );
        }
        self.settle();
    }
    /// The visible rows of the conversation box (screen rows 5..=17 on the desktop page).
    fn conversation(&self) -> Vec<String> {
        self.rows()[5..18].to_vec()
    }
}

fn answer_line(i: usize) -> String {
    sse(&format!("line {i}\\n"))
}

#[test]
fn a_long_streamed_answer_stays_at_the_bottom_and_the_whole_text_is_reachable() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    r.settle();
    let (id, ..) = r.ask("go");
    r.feed(id, HttpIn::Head { status: 200 });
    for i in 1..=200 {
        r.feed(id, HttpIn::Data(answer_line(i)));
        r.settle();
        // The script closes an SSE event when the next one starts, so the newest complete line
        // is the previous one.
        if i >= 2 {
            let conv = r.conversation();
            let want = format!("line {}", i - 1);
            assert!(conv.iter().any(|l| l.contains(&want)), "{want} must be visible while streaming:\n{}", r.rows().join("\n"));
        }
    }
    // The page never scrolled; the input bar is still on its rows.
    assert_eq!(r.el.scroll_offset, 0.0);
    assert!(r.rows()[22].contains("Send"), "{:?}", r.rows());
    // The bar and the header are intact (the box does not paint over them).
    assert!(r.rows()[1].contains("AI Chat"));

    // Scroll up two notches: the view stays while more text arrives.
    r.wheel(false, 2);
    let before = r.conversation();
    assert!(!before.iter().any(|l| l.contains("line 199")), "scrolled up: the end is out of view");
    for i in 201..=230 {
        r.feed(id, HttpIn::Data(answer_line(i)));
    }
    r.settle();
    assert_eq!(r.conversation(), before, "new text does not move a view that was scrolled up");

    // The whole answer is reachable: all the way up shows its first line, with the question above.
    r.wheel(false, 200);
    let top = r.conversation();
    assert!(top[0].contains("You: go"), "{top:?}");
    assert!(top.iter().any(|l| l.contains("AI: line 1")), "{top:?}");
    // And all the way down shows the end again, and the box follows again.
    r.wheel(true, 400);
    assert!(r.conversation().iter().any(|l| l.contains("line 229")));
    r.feed(id, HttpIn::Data(answer_line(231)));
    r.settle();
    assert!(r.conversation().iter().any(|l| l.contains("line 230")), "at the bottom again: follows the stream");
    r.feed(id, HttpIn::End);
}

#[test]
fn the_conversation_keeps_every_message_up_to_the_caps() {
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    // 70 turns of two messages: the window keeps the newest 100.
    for i in 1..=70 {
        // The page may start 30 requests a minute.
        r.tick(3000);
        let (id, ..) = r.ask(&format!("question {i}"));
        r.serve(id, &sse(&format!("answer {i}")));
    }
    assert!(r.s("m1").starts_with("You: question 21") || r.s("m1").starts_with("AI: answer 20"), "oldest kept: {}", r.s("m1"));
    assert_eq!(r.s("m100"), "AI: answer 70");
    assert_eq!(r.s("m99"), "You: question 70");
    // A message longer than 15000 bytes is cut for display, never refused by the page state.
    let mut r = rig("chat.thtml", Some(local_env()), None);
    r.save_key();
    let (id, ..) = r.ask("long");
    r.feed(id, HttpIn::Head { status: 200 });
    for _ in 0..6 {
        r.feed(id, HttpIn::Data(sse(&"x".repeat(3000))));
    }
    r.feed(id, HttpIn::End);
    assert!(r.s("m2").len() > 9000 && r.s("m2").len() <= 16 * 1024, "{}", r.s("m2").len());
    assert!(r.el.script.last_error().is_none());
}

#[test]
fn the_mobile_page_scrolls_too() {
    let mut r = rig("chat_mobile.thtml", Some(local_env()), None);
    r.save_key();
    let (id, ..) = r.ask("go");
    r.feed(id, HttpIn::Head { status: 200 });
    for i in 1..=60 {
        r.feed(id, HttpIn::Data(answer_line(i)));
    }
    r.settle();
    let rows = r.rows();
    assert!(rows[6..17].iter().any(|l| l.contains("line 59")), "{rows:?}");
    assert!(rows[22].contains("Send"), "{rows:?}");
    assert_eq!(r.el.scroll_offset, 0.0);
}
