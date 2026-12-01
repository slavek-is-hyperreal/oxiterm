//! Compile and run (feature `run`): the one execution path shared by the browser (the runner bundle in
//! a Web Worker) and `oxi run`. Same lowering, same `oxiscript-runtime` (wasmi) with fuel, ABI checks and
//! the `host:log` / `host:state` providers, so a program behaves identically in both places.
//!
//! Nothing here reads a clock: the wall-clock limit of the page lives in JavaScript (the worker is
//! terminated); the deterministic limit is fuel.

use crate::{check_json, host_interfaces, utf16_at};
use oxiscript_abi::sanitize::{sanitize_log, sanitize_terminal};
use oxiscript_abi::target::Target;
use oxiscript_lower::{compile_source_with_notes, Options};
use oxiscript_runtime::caps::canvas::{CanvasHandle, CanvasProvider};
use oxiscript_runtime::caps::log::{LogLimits, LogProvider, LogSink};
use oxiscript_runtime::caps::state::{StateLimits, StateProvider, StateStore};
use oxiscript_runtime::{Error, Grants, Host, HostOptions, Limits, TrapCause};
use oxiscript_syntax::LineIndex;
use serde_json::{json, Value};
use std::sync::Arc;

/// Fuel the playground and `oxi run` grant when nothing else is asked for (the runtime default).
pub const DEFAULT_FUEL: u64 = 10_000_000;
/// Most log lines and bytes one run may produce; more are dropped and counted.
pub const MAX_LINES: usize = 1000;
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;
/// A log line longer than this many bytes is cut and marked (`LINE_CUT_MARK`).
pub const MAX_LINE_BYTES: usize = 1024;
/// Appended to a cut log line.
pub const LINE_CUT_MARK: &str = " ... (line truncated at 1024 bytes)";

/// One line written through `host:log` (level 0 trace .. 4 error).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub level: u8,
    pub msg: String,
}

/// Why the program stopped before `main` returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StopReason {
    /// Stable id the page localises: `overflow`, `div_by_zero`, `bounds`, `bad_cast`, `null_deref`,
    /// `out_of_memory`, `assert`, `bad_utf8`, `panic`, `unreachable`, `out_of_fuel`, `stack_overflow`,
    /// `memory_bounds`, `host_denied`, `host_bad_argument`, `host_error`, `rejected`, `limit`, `engine`.
    pub reason: &'static str,
    /// Registry code (`OXS-E04xx`).
    pub code: String,
    /// The runtime's own wording (English, for the details line).
    pub detail: String,
}

/// The result of running a module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunReport {
    pub lines: Vec<Line>,
    /// Lines dropped by the output cap.
    pub dropped: u64,
    pub fuel_used: u64,
    pub stop: Option<StopReason>,
}

fn classify(e: &Error) -> StopReason {
    let reason = match e {
        Error::Trap(t) => match (t.guest_kind, &t.cause) {
            (Some(k), _) => k.name(),
            (None, TrapCause::OutOfFuel) => "out_of_fuel",
            (None, TrapCause::StackOverflow) => "stack_overflow",
            (None, TrapCause::MemoryOutOfBounds) => "memory_bounds",
            (None, TrapCause::Unreachable) => "unreachable",
            (None, TrapCause::HostDenied { .. }) => "host_denied",
            (None, TrapCause::HostBadArgument(_)) => "host_bad_argument",
            (None, TrapCause::HostFailure(_) | TrapCause::QueueFull(_)) => "host_error",
            (None, TrapCause::Engine(_)) => "engine",
        },
        Error::Rejected(_) => "rejected",
        Error::Limit(_) => "limit",
        Error::Poisoned | Error::BadCall(_) => "engine",
    };
    StopReason { reason, code: e.code().to_string(), detail: sanitize_terminal(&e.to_string()) }
}

/// Run a compiled module: `main` executes inside `oxi_init` with `fuel` instructions of budget.
/// Capabilities: `host:log@1` and `host:state@1` (in memory, private to this run).
pub fn run_wasm(wasm: &[u8], fuel: u64) -> RunReport {
    run_wasm_on(wasm, fuel, PLAYGROUND_TARGET)
}

/// The playground compiles for `web` and runs on a Web-configured runtime (the browser is its host).
pub const PLAYGROUND_TARGET: Target = Target::Web;

/// Like [`run_wasm`] on a host that accepts modules up to `max_target`.
pub fn run_wasm_on(wasm: &[u8], fuel: u64, max_target: Target) -> RunReport {
    run_wasm_canvas(wasm, fuel, max_target, 0, DEFAULT_CANVAS).0
}

/// Canvas size of a playground or `oxi run` program (`host:canvas@1`).
pub const DEFAULT_CANVAS: (u32, u32) = oxiscript_canvas::DEFAULT_SIZE;
/// Most frames one `oxi run --frames` may ask for.
pub const MAX_RUN_FRAMES: u32 = 100_000;

/// Runs `main`, then delivers `frames` frame callbacks (`host:canvas@1`) when the program registered
/// one; returns the report and the canvas. Each frame is its own guest entry with `fuel` of budget.
/// A stop (trap) ends the run; the canvas keeps what was drawn before it.
pub fn run_wasm_canvas(wasm: &[u8], fuel: u64, max_target: Target, frames: u32, size: (u32, u32)) -> (RunReport, CanvasHandle) {
    let (w, h) = oxiscript_canvas::clamp_size(size.0, size.1);
    let canvas = CanvasHandle::new(w, h).expect("clamped size is valid");
    let mut sess = match CanvasSession::start(wasm, fuel, max_target, canvas.clone()) {
        Ok(s) => s,
        Err((report, _)) => return (report, canvas),
    };
    for _ in 0..frames.min(MAX_RUN_FRAMES) {
        if sess.stop.is_some() || !sess.step() {
            break;
        }
    }
    (sess.finish(), canvas)
}

/// A running program with a canvas: `main` has run, frames are delivered one `step` at a time.
/// This is what the playground page drives (one step per animation frame) and `oxi run --frames`.
pub struct CanvasSession {
    rt: Option<oxiscript_runtime::Runtime>,
    canvas: CanvasHandle,
    sink: Arc<LogSink>,
    reported: usize,
    fuel_used: u64,
    pub stop: Option<StopReason>,
}

impl CanvasSession {
    /// Compiles nothing: `wasm` is a compiled module. On a trap in `main` the error carries the
    /// report (lines so far, stop reason) and the session is gone.
    pub fn start(wasm: &[u8], fuel: u64, max_target: Target, canvas: CanvasHandle) -> Result<CanvasSession, (RunReport, Arc<LogSink>)> {
        let limits = Limits { fuel_per_call: fuel.max(1), ..Limits::default() };
        let host = Host::with_options(limits, HostOptions { no_clock: true, max_target, ..HostOptions::default() });
        let sink = LogSink::new(MAX_LINES);
        let log_limits = LogLimits { max_line: MAX_LINE_BYTES + 4, max_lines_per_turn: MAX_LINES, max_bytes_per_turn: MAX_OUTPUT_BYTES };
        let store = StateStore::new(StateLimits::default());
        host.register(Arc::new(LogProvider::new(Arc::clone(&sink), log_limits))).expect("log registers once");
        host.register(Arc::new(StateProvider::new(store))).expect("state registers once");
        host.register(Arc::new(CanvasProvider::new(canvas.clone()))).expect("canvas registers once");
        match host.instantiate(wasm, Grants::all()) {
            Ok(rt) => {
                let used = rt.last_fuel_used();
                Ok(CanvasSession { rt: Some(rt), canvas, sink, reported: 0, fuel_used: used, stop: None })
            }
            Err(e) => {
                let used = match &e {
                    Error::Trap(t) => t.fuel_used,
                    _ => 0,
                };
                let report = report_of(&sink, 0, used, Some(classify(&e)));
                Err((report, sink))
            }
        }
    }

    /// Fuel used so far (`main` and every frame).
    pub fn fuel_used(&self) -> u64 {
        self.fuel_used
    }

    pub fn canvas(&self) -> &CanvasHandle {
        &self.canvas
    }

    /// True when the program registered a frame callback and is still running.
    pub fn animated(&self) -> bool {
        self.stop.is_none() && self.rt.is_some() && self.canvas.wants_frames()
    }

    /// Log lines written since the last call (capped by the sink).
    pub fn new_lines(&mut self) -> Vec<Line> {
        let all = self.sink.lines();
        let fresh: Vec<Line> = all.iter().skip(self.reported).map(|l| Line { level: l.level, msg: mark_cut(l.msg.clone()) }).collect();
        self.reported = all.len();
        fresh
    }

    /// Delivers one frame: `OnFrame(frame)` as its own guest entry. False when there is nothing to
    /// run (no callback registered, or the program stopped); a trap sets [`CanvasSession::stop`].
    pub fn step(&mut self) -> bool {
        if self.stop.is_some() || !self.canvas.request_frame() {
            return false;
        }
        let Some(rt) = self.rt.as_mut() else { return false };
        // Releases first, then the frame event (the runtime delivers one event per pump here).
        for _ in 0..4 {
            match rt.pump() {
                Ok(st) => {
                    self.fuel_used = self.fuel_used.saturating_add(rt.last_fuel_used());
                    if st.delivered > 0 {
                        break;
                    }
                }
                Err(e) => {
                    let used = match &e {
                        Error::Trap(t) => t.fuel_used,
                        _ => 0,
                    };
                    self.fuel_used = self.fuel_used.saturating_add(used);
                    self.stop = Some(classify(&e));
                    return false;
                }
            }
        }
        true
    }

    /// The final report (lines so far; `stop` when a frame trapped).
    pub fn finish(mut self) -> RunReport {
        if let Some(mut rt) = self.rt.take() {
            let _ = rt.deinit();
        }
        report_of(&self.sink, 0, self.fuel_used, self.stop.take())
    }
}

fn report_of(sink: &LogSink, _from: usize, fuel_used: u64, stop: Option<StopReason>) -> RunReport {
    // The provider cuts at `MAX_LINE_BYTES + 4`, so a line over `MAX_LINE_BYTES` was (or may have been) cut: mark it.
    let lines = sink.lines().into_iter().map(|l| Line { level: l.level, msg: mark_cut(l.msg) }).collect();
    RunReport { lines, dropped: sink.dropped(), fuel_used, stop }
}

fn mark_cut(mut msg: String) -> String {
    if msg.len() > MAX_LINE_BYTES {
        let mut at = MAX_LINE_BYTES;
        while !msg.is_char_boundary(at) {
            at -= 1;
        }
        msg.truncate(at);
        msg.push_str(LINE_CUT_MARK);
    }
    msg
}

/// Compile one source file with the playground's host interfaces. `Err` holds diagnostics in the JSON
/// shape of [`check_json`] (`{ ok: false, stage, diagnostics }`).
pub fn compile(src: &str) -> Result<Vec<u8>, String> {
    let checked: Value = serde_json::from_str(&check_json(src)).unwrap_or(Value::Null);
    if checked["ok"] != Value::Bool(true) {
        let mut v = checked;
        v["stage"] = json!("check");
        return Err(v.to_string());
    }
    match compile_source_with_notes(src, &host_interfaces(), &Options { target: PLAYGROUND_TARGET, ..Options::default() }) {
        Ok((wasm, _)) => Ok(wasm),
        Err(ds) => {
            let li = LineIndex::new(src);
            let list: Vec<Value> = ds
                .0
                .iter()
                .map(|d| {
                    let (lo, hi) = d.span.map_or((0, 0), |s| (s.lo, s.hi.max(s.lo)));
                    let (line, col) = li.line_col(src, lo);
                    let (el, ec) = li.line_col(src, hi);
                    let title = oxiscript_abi::codes::lookup(&d.code).map_or_else(Default::default, |c| sanitize_terminal(&c.title));
                    json!({ "code": d.code, "severity": "error", "title": title, "message": sanitize_terminal(&d.message),
                            "start": utf16_at(src, lo as usize), "end": utf16_at(src, hi as usize),
                            "line": line, "col": col, "endLine": el, "endCol": ec, "fixes": [] })
                })
                .collect();
            Err(json!({ "ok": false, "stage": "compile", "diagnostics": list }).to_string())
        }
    }
}

/// `(has main, exported names)` of the entry module.
fn exports_of(src: &str) -> (bool, Vec<String>) {
    let (module, _) = oxiscript_syntax::parse_module(src);
    let mut has_main = false;
    let mut exported: Vec<String> = Vec::new();
    for item in &module.items {
        if let oxiscript_syntax::ast::ItemKind::Fn(f) = &item.kind {
            if item.export {
                if f.name.name == "main" {
                    has_main = true;
                } else {
                    exported.push(f.name.name.clone());
                }
            }
        }
    }
    (has_main, exported)
}

/// Compile and run `src`. `{ ok: false, stage, diagnostics }` when it does not compile (exactly the
/// `check` shape); otherwise `{ ok: true, lines: [{level, msg}], dropped, fuelUsed, fuel, stop }` where
/// `stop` is `null` or `{ reason, code, detail }`.
pub fn run_json(src: &str, fuel: u64) -> String {
    let wasm = match compile(src) {
        Ok(w) => w,
        Err(j) => return j,
    };
    let r = run_wasm(&wasm, fuel);
    // A module without `export function main` compiles and "runs", but nothing is called: say so
    // instead of reporting an empty, successful run, and list what the module exports.
    let (has_main, exported) = exports_of(src);
    json!({
        "ok": true,
        "noMain": !has_main,
        "exported": exported.iter().map(|n| sanitize_terminal(n)).collect::<Vec<_>>(),
        "lines": r.lines.iter().map(|l| json!({ "level": l.level, "msg": sanitize_log(&l.msg) })).collect::<Vec<_>>(),
        "dropped": r.dropped,
        "fuelUsed": r.fuel_used,
        "fuel": fuel,
        "stop": r.stop.map(|s| json!({ "reason": s.reason, "code": s.code, "detail": s.detail })),
    })
    .to_string()
}

// ---------------------------------------------------------------------------------------------
// Canvas session (host:canvas@1) for the playground page: stateful, one per worker.
// ---------------------------------------------------------------------------------------------

std::thread_local! {
    static SESSION: std::cell::RefCell<Option<CanvasSession>> = const { std::cell::RefCell::new(None) };
}

fn lines_json(lines: &[Line]) -> Vec<Value> {
    lines.iter().map(|l| json!({ "level": l.level, "msg": sanitize_log(&l.msg) })).collect()
}

fn stop_json(s: &StopReason) -> Value {
    json!({ "reason": s.reason, "code": s.code, "detail": s.detail })
}

/// Compile `src` and run `main` with a canvas of `size` (clamped). Same JSON as [`run_json`] plus
/// `canvas: { width, height, animated, hash }`; when the program registered a frame callback the
/// session stays alive (also for a still picture) for [`canvas_step_json`] / [`canvas_pixels`] until [`canvas_stop`].
pub fn canvas_start_json(src: &str, fuel: u64, size: (u32, u32)) -> String {
    canvas_stop();
    let wasm = match compile(src) {
        Ok(w) => w,
        Err(j) => return j,
    };
    let (w, h) = oxiscript_canvas::clamp_size(size.0, size.1);
    let canvas = CanvasHandle::new(w, h).expect("clamped size is valid");
    let (has_main, exported) = exports_of(src);
    let mut sess = match CanvasSession::start(&wasm, fuel, PLAYGROUND_TARGET, canvas.clone()) {
        Ok(s) => s,
        Err((r, _)) => {
            return json!({ "ok": true, "noMain": !has_main, "exported": exported, "lines": lines_json(&r.lines), "dropped": r.dropped,
                "fuelUsed": r.fuel_used, "fuel": fuel, "stop": r.stop.as_ref().map(stop_json),
                "canvas": { "width": w, "height": h, "animated": false, "hash": format!("{:016x}", canvas.hash()) } })
            .to_string();
        }
    };
    let lines = sess.new_lines();
    let animated = sess.animated();
    let out = json!({ "ok": true, "noMain": !has_main,
        "exported": exported.iter().map(|n| sanitize_terminal(n)).collect::<Vec<_>>(),
        "lines": lines_json(&lines), "dropped": 0, "fuelUsed": sess.fuel_used(), "fuel": fuel, "stop": Value::Null,
        "canvas": { "width": w, "height": h, "animated": animated, "hash": format!("{:016x}", canvas.hash()) } });
    // Kept even when not animated: the page reads the pixels of a still picture the same way.
    SESSION.with(|s| *s.borrow_mut() = Some(sess));
    out.to_string()
}

/// Delivers up to `n` frames (at most 16 per call). `{ ok, ran, animated, lines: [new], stop, hash }`.
pub fn canvas_step_json(n: u32) -> String {
    SESSION.with(|cell| {
        let mut slot = cell.borrow_mut();
        let Some(sess) = slot.as_mut() else {
            return json!({ "ok": false, "ran": 0, "animated": false, "lines": [], "stop": Value::Null }).to_string();
        };
        let mut ran = 0;
        for _ in 0..n.min(16) {
            if !sess.step() {
                break;
            }
            ran += 1;
        }
        let lines = sess.new_lines();
        let stop = sess.stop.clone();
        let animated = sess.animated();
        let hash = format!("{:016x}", sess.canvas().hash());
        let out = json!({ "ok": true, "ran": ran, "animated": animated, "lines": lines_json(&lines), "stop": stop.as_ref().map(stop_json), "hash": hash });
        if stop.is_some() {
            *slot = None;
        }
        out.to_string()
    })
}

/// The live canvas as RGBA bytes (`width * height * 4`), empty when no session runs.
pub fn canvas_pixels() -> Vec<u8> {
    SESSION.with(|s| s.borrow().as_ref().map(|x| x.canvas().snapshot().rgba().to_vec()).unwrap_or_default())
}

/// Ends the session (the page also kills the worker).
pub fn canvas_stop() {
    SESSION.with(|s| *s.borrow_mut() = None);
}
