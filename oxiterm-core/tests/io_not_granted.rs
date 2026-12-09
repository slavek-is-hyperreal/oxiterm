//! Stage 8.IO: an OxiUI page script never gets `host:fs@1` or `host:clock@1`, whatever its `caps`
//! attribute says (they are native-operator capabilities of `oxi run`; see `oxiscript-hostio`).

#![allow(clippy::doc_markdown)]

use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use oxiterm_core::clock::{FakeClock, MonoTime};
use oxiterm_core::event_loop::EventLoop;
use oxiterm_core::events::EventBus;
use oxiterm_core::loop_io::{LoopHandles, LoopHost, MemoryQueue};
use oxiterm_core::page_source::{MemPageSource, PageError, PageRef, PageSource};
use oxiterm_core::session_state::{PtyDimensions, SessionState};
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

fn src(pages: &[(&str, &str)], scripts: &[(&str, &str)]) -> Src {
    Src {
        inner: StdMutex::new(MemPageSource::with_dirs_and_assets(
            pages.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>(),
            std::iter::empty::<&str>(),
            scripts.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>(),
        )),
    }
}

fn rig(id: u32, s: Src, page: &str) -> (EventLoop, Arc<Src>) {
    let s = Arc::new(s);
    let clock = FakeClock::new();
    let session = Arc::new(SessionState::new(id as _, Arc::new(clock.clone())));
    *session.dims.write() = PtyDimensions::clamped(80, 24);
    let p = s.resolve(None, page, false).unwrap();
    let doc = s.load(&p, RenderMode::Tui).unwrap();
    let q = MemoryQueue::new(64);
    let handles = LoopHandles { state: Arc::clone(&session), events_in: Arc::new(Mutex::new(q.clone())), events_out: Arc::new(q), host: Arc::new(NoopHost) };
    let mut el = EventLoop::new(handles, Arc::new(EventBus::new()), Box::new(NullSink), s.clone(), doc);
    el.clock = Arc::new(clock.clone());
    el.source_path = Some(p.actual);
    el.base_source_path = Some(p.base);
    el.prepare_session();
    el.tick(MonoTime::from_duration(Duration::from_millis(1)));
    (el, s)
}


const FS_SCRIPT: &str = r#"import { Fs } from "host:fs";
export function main(fs: Fs): void { }
"#;

const CLOCK_SCRIPT: &str = r#"import { Clock } from "host:clock";
export function main(c: Clock): void { }
"#;

const PROC_SCRIPT: &str = r#"import { Proc } from "host:proc";
export function main(p: Proc): void { }
"#;

const NET_SCRIPT: &str = r#"import { Net } from "host:net";
export function main(n: Net): void { }
"#;

fn page(caps: &str) -> String {
    format!(r#"<screen><script lang="oxs" src="p.oxs" caps="{caps}" /><text>x</text></screen>"#)
}

#[test]
fn page_scripts_never_get_fs_or_clock_whatever_caps_say() {
    for (script, what) in [(FS_SCRIPT, "host:fs"), (CLOCK_SCRIPT, "host:clock"), (PROC_SCRIPT, "host:proc"), (NET_SCRIPT, "host:net")] {
        for caps in ["fs", "Fs", "host:fs", "host:fs@1", "clock", "host:clock@1", "ui, log, fs, clock", "*", "all", "ui,log,host:fs@1,host:clock@1", "proc", "host:proc@1", "net", "host:net@1", "listen", "ui,proc,net"] {
            let (el, _) = rig(8_401, src(&[("p.thtml", &page(caps))], &[("p.oxs", script)]), "p.thtml");
            let err = el.script.last_error().map(str::to_string).unwrap_or_default();
            assert!(!err.is_empty(), "a page script with caps=\"{caps}\" importing {what} must fail, but ran");
            assert!(err.contains(what), "caps=\"{caps}\": the error should name {what}: {err}");
        }
    }
}
