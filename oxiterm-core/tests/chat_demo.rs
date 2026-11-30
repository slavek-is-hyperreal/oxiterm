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
    let src = Arc::new(Src {
        inner: StdMutex::new(MemPageSource::with_dirs_and_assets(
            [("chat.thtml", CHAT_THTML), ("chat_mobile.thtml", CHAT_MOBILE)],
            std::iter::empty::<&str>(),
            [("chat.oxs", CHAT_OXS)],
        )),
    });
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(1, Arc::new(clock.clone())));
    *session.dims.write() = PtyDimensions::clamped(80, 24);
    let p = src.resolve(None, page, false).unwrap();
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
    PageScriptEnv { storage: None, http_allow: Some(vec![G.to_string()]), http_loopback_test: false, http_limits: None }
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
        self.feed(id, HttpIn::Head { status: 200 });
        self.feed(id, HttpIn::Data(body.to_string()));
        self.feed(id, HttpIn::End);
    }
    fn list_fetch(&mut self) -> (u64, String, Vec<(String, String)>) {
        let mut out = self.el.script.take_http_outbox();
        assert_eq!(out.len(), 1, "{out:?} status={}", self.s("status"));
        match out.remove(0) {
            HttpOut::Fetch { id, url, headers, method, stream, .. } => {
                assert_eq!(method, "GET");
                assert!(!stream);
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
            let m = if *st { "\"generateContent\",\"streamGenerateContent\"" } else { "\"embedContent\"" };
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
    assert_eq!(r.s("m5"), "You: Say \"hi\"\nand more \u{105}");

    // the answer streams in: chunks split mid-line and mid-escape
    r.feed(id, HttpIn::Head { status: 200 });
    let a = sse("Hel");
    let b = sse("lo \\u0105 \\ud83d\\ude00 \\\"q\\\" \\\\ \\n\u{15b}");
    let whole = format!("{a}{b}");
    let cut1 = a.len() - 7;
    r.feed(id, HttpIn::Data(whole[..cut1].to_string()));
    assert_eq!(r.s("m6"), "AI: ", "no complete line yet");
    let cut2 = a.len() + 30;
    r.feed(id, HttpIn::Data(whole[cut1..cut2].to_string()));
    assert_eq!(r.s("m6"), "AI: Hel", "first line complete, streamed");
    r.feed(id, HttpIn::Data(whole[cut2..].to_string()));
    assert_eq!(r.s("m6"), "AI: Hello \u{105} \u{1F600} \"q\" \\ \n\u{15b}");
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
    assert_eq!(r.s("m5"), "");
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
        assert_eq!(r.s("m5"), "");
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
