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
use oxiscript_runtime::caps::log::{LogLimits, LogProvider, LogSink};
use oxiscript_runtime::caps::state::{StateLimits, StateProvider, StateStore};
use oxiscript_runtime::{Error, Grants, Host, HostOptions, Limits, LimitsPolicy, NoticeLevel, PolicyMode, TrapCause};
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
    /// `memory_bounds`, `host_denied`, `host_bad_argument`, `host_error`, `rejected`, `limits_refused` (the
    /// program asked for more fuel or memory than this host allows, or for unlimited fuel: nothing ran), `limit`, `engine`.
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
    /// What the loader says about the limits (an `OXS-W0430` warning, the unlimited-fuel notice),
    /// as ready-to-print lines. Empty for the playground and for a program without a request.
    pub notices: Vec<String>,
}

/// Receives each limits notice line.
pub type NoticeFn = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

/// How a host runs a module (stage 8.Lim). `RunConfig::new` is the playground: no clock, the
/// budget `fuel` is also the maximum a program may request, unlimited fuel is never allowed.
#[derive(Clone)]
pub struct RunConfig {
    /// Fuel per guest call, and the maximum a program may ask for.
    pub fuel: u64,
    pub max_target: Target,
    /// Give the runtime a wall clock (needed for unlimited fuel; makes pump timing real).
    pub use_clock: bool,
    /// The operator switches fuel metering off for this run (`oxi run --fuel unlimited`).
    pub unlimited_fuel: bool,
    /// A program that asks for `fuel: "unlimited"` may get it (`oxi run --allow-unlimited`).
    pub allow_unlimited: bool,
    /// What happens to a request above the maxima.
    pub mode: PolicyMode,
    /// Largest memory a program may request, MiB (`None`: the runtime default of 16 MiB).
    pub max_memory_mib: Option<u32>,
    /// Wall-clock cap of one guest call in microseconds when fuel is unlimited (`None`: 60 s).
    pub wall_micros: Option<u64>,
    /// Called with each ready-to-print limits notice before the program starts (`oxi run` prints it).
    pub on_notice: Option<NoticeFn>,
}

impl RunConfig {
    pub fn new(fuel: u64, max_target: Target) -> RunConfig {
        RunConfig { fuel, max_target, use_clock: false, unlimited_fuel: false, allow_unlimited: false, mode: PolicyMode::Refuse, max_memory_mib: None, wall_micros: None, on_notice: None }
    }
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
        // a resource request above what the playground allows (stage 8.Lim): say so instead of
        // letting the program run into `out_of_fuel`
        Error::Rejected(r) if r.code == "OXS-E0432" => "limits_refused",
        Error::Rejected(_) => "rejected",
        Error::Limit(_) => "limit",
        Error::Poisoned | Error::BadCall(_) => "engine",
    };
    let detail = match e {
        Error::Rejected(r) if reason == "limits_refused" => r.message.clone(),
        _ => e.to_string(),
    };
    StopReason { reason, code: e.code().to_string(), detail: sanitize_terminal(&detail) }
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
    run_wasm_cfg(wasm, &RunConfig::new(fuel, max_target))
}

/// Run a module under `cfg`: the host policy for resource requests (`oxi.manifest` `limits`) is
/// built from it. A program without a request runs exactly as before.
pub fn run_wasm_cfg(wasm: &[u8], cfg: &RunConfig) -> RunReport {
    // A finite budget at or above the largest request (2^50) is unlimited in practice: it gets the
    // same treatment as `unlimited` (clock, forced wall cap, start-up notice), whoever set it.
    let huge = cfg.fuel >= oxiscript_abi::limits::MAX_REQUEST_FUEL;
    let mut limits = Limits { fuel_per_call: cfg.fuel.max(1), unlimited_fuel: cfg.unlimited_fuel || huge, ..Limits::default() };
    if let Some(w) = cfg.wall_micros {
        limits.unlimited_wall_micros = w.max(1);
    }
    let mut policy = LimitsPolicy::from_limits(&limits);
    policy.max_pump_fuel = policy.max_pump_fuel.max(limits.fuel_per_call);
    policy.allow_unlimited = cfg.allow_unlimited || cfg.unlimited_fuel || huge;
    policy.mode = cfg.mode;
    if let Some(m) = cfg.max_memory_mib {
        // the operator's maximum, in both directions: it bounds a program's request and, as the
        // host default, a program without one
        let pages = m.saturating_mul(oxiscript_abi::limits::PAGES_PER_MIB).min(65_536);
        policy.max_memory_pages = pages;
        limits.max_memory_pages = limits.max_memory_pages.min(pages);
    }
    let notices = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink: oxiscript_runtime::NoticeSink = {
        let notices = Arc::clone(&notices);
        let on_notice = cfg.on_notice.clone();
        Arc::new(move |n: &oxiscript_runtime::LimitNotice| {
            let line = match (n.level, n.code) {
                (NoticeLevel::Warning, Some(c)) => format!("warning[{c}]: {}", n.message),
                _ => format!("notice: {}", n.message),
            };
            if let Some(f) = &on_notice {
                f(&line);
            }
            notices.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(line);
        })
    };
    let host = Host::with_options(
        limits,
        HostOptions { no_clock: !(cfg.use_clock || huge), max_target: cfg.max_target, limits_policy: Some(policy), notice_sink: Some(sink), ..HostOptions::default() },
    );
    let sink = LogSink::new(MAX_LINES);
    let log_limits = LogLimits { max_line: MAX_LINE_BYTES + 4, max_lines_per_turn: MAX_LINES, max_bytes_per_turn: MAX_OUTPUT_BYTES };
    let store = StateStore::new(StateLimits::default());
    host.register(Arc::new(LogProvider::new(Arc::clone(&sink), log_limits))).expect("log registers once");
    host.register(Arc::new(StateProvider::new(store))).expect("state registers once");
    let (stop, fuel_used) = match host.instantiate(wasm, Grants::all()) {
        Ok(mut rt) => {
            let used = rt.last_fuel_used();
            let _ = rt.deinit();
            (None, used)
        }
        Err(e) => {
            let used = match &e {
                Error::Trap(t) => t.fuel_used,
                _ => 0,
            };
            (Some(classify(&e)), used)
        }
    };
    // The provider cuts at `MAX_LINE_BYTES + 4`, so a line over `MAX_LINE_BYTES` was (or may have been) cut: mark it.
    let lines = sink.lines().into_iter().map(|l| Line { level: l.level, msg: mark_cut(l.msg) }).collect();
    let notices = std::mem::take(&mut *notices.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    RunReport { lines, dropped: sink.dropped(), fuel_used, stop, notices }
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
    match compile_source_with_notes(src, &host_interfaces(), &Options { target: PLAYGROUND_TARGET, rust: crate::rust_policy(), ..Options::default() }) {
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
