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
use oxiscript_runtime::{CapabilityProvider, Error, Grants, Host, HostOptions, Limits, LimitsPolicy, NoticeLevel, PolicyMode, TrapCause};
use oxiscript_syntax::LineIndex;
use serde_json::{json, Value};
use std::sync::Arc;

/// Fuel the playground and `oxi run` grant when nothing else is asked for (the runtime default).
pub const DEFAULT_FUEL: u64 = 10_000_000;
/// Default module size ceiling for the playground (8 MiB, D-61).
pub use crate::DEFAULT_MAX_MODULE_BYTES;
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
#[allow(clippy::struct_excessive_bools)] // independent operator switches, set one by one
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
    /// Hard bound on the TOTAL wall time of the timer/operation loop in microseconds, waiting
    /// included (`oxi run --wall-limit`; `None`: off). Unlike `wall_micros` (running time only)
    /// this one counts every moment, so it is what stops a server that waits forever (D-63).
    pub wall_total_micros: Option<u64>,
    /// Called with each ready-to-print limits notice before the program starts (`oxi run` prints it).
    pub on_notice: Option<NoticeFn>,
    /// Extra capabilities a NATIVE embedder grants (stage 8.IO: `oxi run` puts `host:clock@1` and
    /// `host:fs@1` here). Registering a provider is the only way a capability is granted, so the
    /// playground (empty list, and no way to fill it from a page) and `OxiUI` page scripts (their own
    /// host, not this one) can never have these.
    pub extra_providers: Vec<Arc<dyn CapabilityProvider>>,
    /// Real-clock `host:timer@1` control for `oxi run` (`None` in the playground).
    pub timer_control: Option<oxiscript_runtime::caps::timer::TimerControl>,
    /// Run the scheduler of an `async` program after `main` when there is no `timer_control` (the playground has no
    /// timers; `run_json` sets it for a program that uses `async`). Off: nothing ticks, a task that did not finish
    /// in the first scheduler turn of `main` never runs.
    pub drain_scheduler: bool,
    /// Maximum `.wasm` size in bytes (`None` = no limit). `RunConfig::new` defaults to the
    /// playground's 8 MiB ceiling (`Some(DEFAULT_MAX_MODULE_BYTES)`) or whatever
    /// [`crate::configure_max_module_bytes`] set; `oxi run` defaults to `None`.
    pub max_module_bytes: Option<usize>,
    /// Host identity / switch hint shown in `OXS-E0409` when `max_module_bytes` is exceeded.
    pub module_limit_hint: Option<String>,
}

impl RunConfig {
    pub fn new(fuel: u64, max_target: Target) -> RunConfig {
        RunConfig {
            fuel,
            max_target,
            use_clock: false,
            unlimited_fuel: false,
            allow_unlimited: false,
            mode: PolicyMode::Refuse,
            max_memory_mib: None,
            wall_micros: None,
            wall_total_micros: None,
            on_notice: None,
            extra_providers: Vec::new(),
            timer_control: None,
            drain_scheduler: false,
            max_module_bytes: crate::default_max_module_bytes(),
            module_limit_hint: Some(
                "rejected by the OxiScript playground; raise or disable via `RunConfig::max_module_bytes` or `configure_max_module_bytes`".to_string(),
            ),
        }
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

/// Canvas size of a playground or `oxi run` program (`host:canvas@1`).
pub const DEFAULT_CANVAS: (u32, u32) = oxiscript_canvas::DEFAULT_SIZE;
/// Most scheduler turns the playground runs after `main` (each turn polls at most 64 tasks).
const MAX_SCHEDULER_TURNS: u32 = 100_000;
/// Most frames one `oxi run --frames` may ask for.
pub const MAX_RUN_FRAMES: u32 = 100_000;

type Notices = Arc<std::sync::Mutex<Vec<String>>>;

/// The limits and host options of a run under `cfg`, with the list its limits notices are collected in.
fn host_parts(cfg: &RunConfig) -> (Limits, HostOptions, Notices) {
    // A finite budget at or above the largest request (2^50) is unlimited in practice: it gets the
    // same treatment as `unlimited` (clock, forced wall cap, start-up notice), whoever set it.
    let huge = cfg.fuel >= oxiscript_abi::limits::MAX_REQUEST_FUEL;
    let mut limits = Limits {
        fuel_per_call: cfg.fuel.max(1),
        unlimited_fuel: cfg.unlimited_fuel || huge,
        max_module_bytes: cfg.max_module_bytes,
        ..Limits::default()
    };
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
    let notices: Notices = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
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
    let options = HostOptions {
        no_clock: !(cfg.use_clock || huge),
        max_target: cfg.max_target,
        limits_policy: Some(policy),
        notice_sink: Some(sink),
        module_limit_hint: cfg.module_limit_hint.clone(),
        ..HostOptions::default()
    };
    (limits, options, notices)
}

/// `host:log` and `host:state` for a run (one sink, one in-memory store), as providers.
fn builtin_providers() -> (Arc<LogSink>, Arc<dyn CapabilityProvider>, Arc<dyn CapabilityProvider>) {
    let sink = LogSink::new(MAX_LINES);
    let log_limits = LogLimits { max_line: MAX_LINE_BYTES + 4, max_lines_per_turn: MAX_LINES, max_bytes_per_turn: MAX_OUTPUT_BYTES };
    let store = StateStore::new(StateLimits::default());
    let log: Arc<dyn CapabilityProvider> = Arc::new(LogProvider::new(Arc::clone(&sink), log_limits));
    let state: Arc<dyn CapabilityProvider> = Arc::new(StateProvider::new(store));
    (sink, log, state)
}

/// What a NATIVE embedder needs to run a network of isolates (stage 8.4) with the limits, policy and
/// capabilities of `cfg`: the same limits and host options as a single run, the shared log sink, and
/// the providers `oxi run` would register for the root (`host:log`, `host:state`, then `cfg.extra_providers`),
/// plus `log` alone for isolates that only print. Not used by the playground or page scripts: nothing
/// here grants `host:iso`; the embedder does that, per isolate, in its own network configuration.
pub struct NetworkParts {
    pub limits: Limits,
    pub options: HostOptions,
    pub sink: Arc<LogSink>,
    pub notices: Arc<std::sync::Mutex<Vec<String>>>,
    pub root_providers: Vec<Arc<dyn CapabilityProvider>>,
    pub log_provider: Arc<dyn CapabilityProvider>,
}

pub fn network_parts(cfg: &RunConfig) -> NetworkParts {
    let (limits, options, notices) = host_parts(cfg);
    let (sink, log, state) = builtin_providers();
    let mut root_providers = vec![Arc::clone(&log), state];
    root_providers.extend(cfg.extra_providers.iter().cloned());
    NetworkParts { limits, options, sink, notices, root_providers, log_provider: log }
}

/// The retained log lines of a sink, long lines marked as cut (what a [`RunReport`] shows).
pub fn report_lines(sink: &LogSink) -> (Vec<Line>, u64) {
    (sink.lines().into_iter().map(|l| Line { level: l.level, msg: mark_cut(l.msg) }).collect(), sink.dropped())
}

/// The host for one run under `cfg`: the policy for resource requests (`oxi.manifest` `limits`,
/// stage 8.Lim) is built from it, `host:log` and `host:state` are registered. A program without a
/// request runs exactly as before.
fn make_host(cfg: &RunConfig) -> (Host, Arc<LogSink>, Notices) {
    let (limits, options, notices) = host_parts(cfg);
    let host = Host::with_options(limits, options);
    let sink = LogSink::new(MAX_LINES);
    let log_limits = LogLimits { max_line: MAX_LINE_BYTES + 4, max_lines_per_turn: MAX_LINES, max_bytes_per_turn: MAX_OUTPUT_BYTES };
    let store = StateStore::new(StateLimits::default());
    host.register(Arc::new(LogProvider::new(Arc::clone(&sink), log_limits))).expect("log registers once");
    host.register(Arc::new(StateProvider::new(store))).expect("state registers once");
    for p in &cfg.extra_providers {
        host.register(Arc::clone(p)).expect("an extra capability is registered once and is not a built-in one");
    }
    (host, sink, notices)
}

/// Run a module under `cfg` (no frames are delivered).
pub fn run_wasm_cfg(wasm: &[u8], cfg: &RunConfig) -> RunReport {
    run_wasm_cfg_canvas(wasm, cfg, 0, DEFAULT_CANVAS).0
}

/// Runs `main`, then delivers `frames` frame callbacks (`host:canvas@1`) when the program registered
/// one; returns the report and the canvas. Each frame is its own guest entry with `fuel` of budget.
/// A stop (trap) ends the run; the canvas keeps what was drawn before it.
pub fn run_wasm_canvas(wasm: &[u8], fuel: u64, max_target: Target, frames: u32, size: (u32, u32)) -> (RunReport, CanvasHandle) {
    run_wasm_cfg_canvas(wasm, &RunConfig::new(fuel, max_target), frames, size)
}

/// [`run_wasm_canvas`] under a full [`RunConfig`] (limits policy, notices).
pub fn run_wasm_cfg_canvas(wasm: &[u8], cfg: &RunConfig, frames: u32, size: (u32, u32)) -> (RunReport, CanvasHandle) {
    // the total wall bound starts before `main` runs (`--wall-limit`, D-63)
    let wall_deadline = cfg.wall_total_micros.map(|u| std::time::Instant::now() + std::time::Duration::from_micros(u.max(1)));
    let (w, h) = oxiscript_canvas::clamp_size(size.0, size.1);
    let canvas = CanvasHandle::new(w, h).expect("clamped size is valid");
    let mut sess = match CanvasSession::start_cfg(wasm, cfg, canvas.clone()) {
        Ok(s) => s,
        Err(report) => return (*report, canvas),
    };
    for _ in 0..frames.min(MAX_RUN_FRAMES) {
        if sess.stop.is_some() || !sess.step() {
            break;
        }
    }
    if let Some(ctrl) = &cfg.timer_control {
        let wall_cap_ms = cfg.wall_micros.map_or(60_000, |u| (u / 1000).max(1));
        let run_budget = std::time::Duration::from_millis(wall_cap_ms);
        let wall_secs = cfg.wall_total_micros.map(|u| u.div_ceil(1_000_000));
        sess.drive_timers(ctrl, run_budget, wall_deadline.map(|d| (d, wall_secs.unwrap_or(0))));
    }
    (sess.finish(), canvas)
}

/// Guest fuel (pump and tick together) up to which a loop turn that delivered and released nothing is
/// "idle": an empty tick enters the guest for a few instructions, that is still waiting.
const IDLE_TURN_FUEL: u64 = 100_000;
/// Short turns are free up to this fraction (1/N) of the elapsed time (BA-W-04; the same number as
/// `oxiscript_runtime::iso::IDLE_SHARE_DIV`).
const IDLE_SHARE_DIV: u32 = 10;

/// The run-time account of the timer / operation loop (D-63, "waiting is not running"): a turn that did
/// nothing but wait (no delivery, no release, no due timer, almost no fuel) is charged to `waited` WHOLE,
/// sleep and bookkeeping together, so a server parked for ever never uses up the run-time budget.
struct RunClock {
    started: std::time::Instant,
    waited: std::time::Duration,
    idle_run: std::time::Duration,
    budget: std::time::Duration,
}

impl RunClock {
    fn new(budget: std::time::Duration) -> RunClock {
        RunClock { started: std::time::Instant::now(), waited: std::time::Duration::ZERO, idle_run: std::time::Duration::ZERO, budget }
    }
    fn idle_turn(&mut self, turn: std::time::Duration) {
        self.waited += turn;
    }
    /// The running part of a short turn (already in `waited` with the whole turn): free up to a tenth of the
    /// elapsed time, running above it (BA-W-04, the rule of the isolate network: `IDLE_SHARE_DIV`).
    fn short_run(&mut self, running: std::time::Duration) {
        self.idle_run += running;
    }
    fn exhausted_at(&self, elapsed: std::time::Duration) -> bool {
        let excess = self.idle_run.saturating_sub(elapsed / IDLE_SHARE_DIV);
        elapsed.saturating_sub(self.waited) + excess >= self.budget
    }
    fn exhausted(&self) -> bool {
        self.exhausted_at(self.started.elapsed())
    }
}

/// A running program with a canvas: `main` has run, frames are delivered one `step` at a time.
/// This is what the playground page drives (one step per animation frame) and `oxi run --frames`.
pub struct CanvasSession {
    rt: Option<oxiscript_runtime::Runtime>,
    canvas: CanvasHandle,
    sink: Arc<LogSink>,
    notices: Notices,
    reported: usize,
    fuel_used: u64,
    pub stop: Option<StopReason>,
}

impl CanvasSession {
    /// Compiles nothing: `wasm` is a compiled module. On a trap in `main` the error carries the
    /// report (lines so far, stop reason) and the session is gone.
    pub fn start(wasm: &[u8], fuel: u64, max_target: Target, canvas: CanvasHandle) -> Result<CanvasSession, Box<RunReport>> {
        CanvasSession::start_cfg(wasm, &RunConfig::new(fuel, max_target), canvas)
    }

    /// [`CanvasSession::start`] under a full [`RunConfig`].
    pub fn start_cfg(wasm: &[u8], cfg: &RunConfig, canvas: CanvasHandle) -> Result<CanvasSession, Box<RunReport>> {
        let (host, sink, notices) = make_host(cfg);
        host.register(Arc::new(CanvasProvider::new(canvas.clone()))).expect("canvas registers once");
        match host.instantiate(wasm, Grants::all()) {
            Ok(rt) => {
                let used = rt.last_fuel_used();
                let mut sess = CanvasSession { rt: Some(rt), canvas, sink, notices, reported: 0, fuel_used: used, stop: None };
                // an `async` program leaves tasks behind `main` (one scheduler turn runs at most 64 polls): without
                // a timer loop (`run_wasm_cfg_canvas` drives one when `timer_control` is set) run them here
                if cfg.drain_scheduler && cfg.timer_control.is_none() {
                    sess.drain_scheduler(cfg.fuel);
                }
                Ok(sess)
            }
            Err(e) => {
                let used = match &e {
                    Error::Trap(t) => t.fuel_used,
                    _ => 0,
                };
                let report = report_of(&sink, &notices, used, Some(classify(&e)));
                Err(Box::new(report))
            }
        }
    }

    /// Run the scheduler of an `async` program until no task is ready (`oxi_tick` returns the next deadline: `0`
    /// while a task is ready at time 0, `-1` when nothing is left; the playground has no timers). A program whose
    /// tasks never end is stopped by the fuel budget: the ticks together may use `fuel` more instructions.
    fn drain_scheduler(&mut self, fuel: u64) {
        let Some(rt) = self.rt.as_mut() else { return };
        let mut spent: u64 = 0;
        for _ in 0..MAX_SCHEDULER_TURNS {
            match rt.tick(0) {
                Ok(next) => {
                    let used = rt.last_fuel_used();
                    self.fuel_used = self.fuel_used.saturating_add(used);
                    spent = spent.saturating_add(used);
                    if next != 0 {
                        return;
                    }
                    if spent > fuel {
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
                    return;
                }
            }
        }
        self.stop = Some(StopReason {
            reason: "out_of_fuel",
            code: "OXS-E0420".into(),
            detail: format!("the program's tasks were still running after {spent} more instructions (the budget of one run is {fuel}); an `async` program that never finishes is stopped here"),
        });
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
        report_of(&self.sink, &self.notices, self.fuel_used, self.stop.take())
    }

    /// Pumps timers and awaitable operations until none is left. D-63, "waiting is not running":
    /// `run_budget` (the `--time-limit`, default 60 s) is used up only by the time spent running guest
    /// code and the host loop, never by the sleeps in which the loop waits for a timer or an external
    /// operation (accept, recv, proc run, sleep), so a server parked in `accept_async` is not killed.
    /// `wall_limit` (deadline and its seconds, `--wall-limit`, off by default) is the separate hard bound on total time.
    fn drive_timers(&mut self, ctrl: &oxiscript_runtime::caps::timer::TimerControl, run_budget: std::time::Duration, wall_limit: Option<(std::time::Instant, u64)>) {
        let wall_deadline = wall_limit.map(|(d, _)| d);
        let wall_secs = wall_limit.map_or(0, |(_, s)| s);
        let run_secs = run_budget.as_secs().max(1);
        let mut clock = RunClock::new(run_budget);
        while self.stop.is_none() {
            let turn_start = std::time::Instant::now();
            if wall_deadline.is_some_and(|d| turn_start >= d) {
                self.stop = Some(StopReason {
                    reason: "time_limit",
                    code: "OXS-E0443".into(),
                    detail: format!("wall limit {wall_secs} s (--wall-limit) reached: the total time since the start, waiting included"),
                });
                break;
            }
            if clock.exhausted() {
                self.stop = Some(StopReason {
                    reason: "time_limit",
                    code: "OXS-E0443".into(),
                    detail: format!("run-time limit {run_secs} s (--time-limit) reached: time spent running, waiting for a timer or an operation is not counted"),
                });
                break;
            }
            let Some(rt) = self.rt.as_mut() else { break };
            match rt.pump() {
                Ok(st) => {
                    let mut turn_fuel = rt.last_fuel_used();
                    self.fuel_used = self.fuel_used.saturating_add(turn_fuel);
                    let now = ctrl.now_ms();
                    match rt.tick(i64::try_from(now).unwrap_or(i64::MAX)) {
                        Ok(next_tick) => {
                            turn_fuel = turn_fuel.saturating_add(rt.last_fuel_used());
                            self.fuel_used = self.fuel_used.saturating_add(rt.last_fuel_used());
                            let tick_ready_now = next_tick >= 0 && (next_tick as u64) <= now;
                            if st.released > 0 || st.delivered > 0 || tick_ready_now || ctrl.has_due() {
                                continue;
                            }
                            let timer_next = ctrl.next_deadline_ms();
                            let tick_next = if next_tick >= 0 { Some(next_tick as u64) } else { None };
                            let next_ms = match (timer_next, tick_next) {
                                (Some(a), Some(b)) => Some(a.min(b)),
                                (Some(a), None) => Some(a),
                                (None, Some(b)) => Some(b),
                                (None, None) => None,
                            };
                            match next_ms {
                                None => break,
                                Some(target_ms) => {
                                    // a virtual clock (tests, replay) jumps to the deadline instead of waiting for it
                                    if ctrl.advance_virtual_to(target_ms) {
                                        continue;
                                    }
                                    let now_inst = std::time::Instant::now();
                                    if wall_deadline.is_some_and(|d| now_inst >= d) {
                                        self.stop = Some(StopReason {
                                            reason: "time_limit",
                                            code: "OXS-E0443".into(),
                                            detail: format!("wall limit {wall_secs} s (--wall-limit) reached while waiting for a timer or an operation"),
                                        });
                                        break;
                                    }
                                    let wait_ms = target_ms.saturating_sub(ctrl.now_ms());
                                    let mut dur = std::time::Duration::from_millis(wait_ms.min(50));
                                    if let Some(d) = wall_deadline {
                                        dur = dur.min(d.saturating_duration_since(now_inst));
                                    }
                                    let slept_from = std::time::Instant::now();
                                    if !dur.is_zero() {
                                        std::thread::sleep(dur);
                                    }
                                    if turn_fuel <= IDLE_TURN_FUEL {
                                        let total = turn_start.elapsed();
                                        clock.idle_turn(total);
                                        clock.short_run(total.saturating_sub(slept_from.elapsed()));
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            let used = match &e {
                                Error::Trap(t) => t.fuel_used,
                                _ => 0,
                            };
                            self.fuel_used = self.fuel_used.saturating_add(used);
                            self.stop = Some(classify(&e));
                            break;
                        }
                    }
                }
                Err(e) => {
                    let used = match &e {
                        Error::Trap(t) => t.fuel_used,
                        _ => 0,
                    };
                    self.fuel_used = self.fuel_used.saturating_add(used);
                    self.stop = Some(classify(&e));
                    break;
                }
            }
        }
    }
}

fn report_of(sink: &LogSink, notices: &Notices, fuel_used: u64, stop: Option<StopReason>) -> RunReport {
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
    match compile_source_with_notes(
        src,
        &host_interfaces(),
        &Options {
            target: PLAYGROUND_TARGET,
            rust: crate::rust_policy(),
            inline_rust_unavailable_reason: Some(crate::INLINE_RUST_UNAVAILABLE.to_string()),
            ..Options::default()
        },
    ) {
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
    let mut cfg = RunConfig::new(fuel, PLAYGROUND_TARGET);
    cfg.drain_scheduler = oxiscript_syntax::uses_async(&oxiscript_syntax::parse_module(src).0);
    let r = run_wasm_cfg(&wasm, &cfg);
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
        Err(r) => {
            return json!({ "ok": true, "noMain": !has_main, "exported": exported.iter().map(|n| sanitize_terminal(n)).collect::<Vec<_>>(), "lines": lines_json(&r.lines), "dropped": r.dropped,
                "fuelUsed": r.fuel_used, "fuel": fuel, "stop": r.stop.as_ref().map(stop_json),
                "canvas": { "width": w, "height": h, "animated": false, "hash": format!("{:016x}", canvas.hash()) } })
            .to_string();
        }
    };
    let lines = sess.new_lines();
    let animated = sess.animated();
    let out = json!({ "ok": true, "noMain": !has_main,
        "exported": exported.iter().map(|n| sanitize_terminal(n)).collect::<Vec<_>>(),
        "lines": lines_json(&lines), "dropped": sess.sink.dropped(), "fuelUsed": sess.fuel_used(), "fuel": fuel, "stop": Value::Null,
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
    SESSION.with(|s| s.borrow().as_ref().map_or_else(Vec::new, |x| x.canvas().snapshot().into_rgba()))
}

/// Ends the session (the page also kills the worker).
pub fn canvas_stop() {
    SESSION.with(|s| *s.borrow_mut() = None);
}

#[cfg(test)]
mod run_clock_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn idle_turns_never_use_up_the_run_budget_but_busy_time_does() {
        let mut c = RunClock::new(Duration::from_secs(60));
        // an hour of idle turns (sleep plus bookkeeping, charged whole) is not running
        for _ in 0..36_000 {
            c.idle_turn(Duration::from_millis(100));
        }
        assert!(!c.exhausted_at(Duration::from_secs(3600)));
        // 61 s of work on top of the waiting is running
        assert!(c.exhausted_at(Duration::from_secs(3600 + 61)));
        assert!(!c.exhausted_at(Duration::from_secs(3600 + 59)));
    }

    /// BA-W-04: short turns are free only up to a tenth of the elapsed time; their running part above that share
    /// uses up the budget, however the turns are split.
    #[test]
    fn short_turns_above_a_tenth_of_the_time_are_running() {
        let mut c = RunClock::new(Duration::from_secs(1));
        // 10 000 turns of 0.9 ms running + 0.1 ms sleep: 10 s elapsed, 9 s of it running in short turns
        for _ in 0..10_000 {
            c.idle_turn(Duration::from_millis(1));
            c.short_run(Duration::from_micros(900));
        }
        assert!(c.exhausted_at(Duration::from_secs(10)), "8 s above the free share must use up a 1 s budget");
        // a polling server: 0.05 ms of running per 50 ms wait, an hour long, stays far below the share
        let mut c = RunClock::new(Duration::from_secs(1));
        for _ in 0..72_000 {
            c.idle_turn(Duration::from_micros(50_050));
            c.short_run(Duration::from_micros(50));
        }
        assert!(!c.exhausted_at(Duration::from_micros(72_000 * 50_050)));
    }
}
