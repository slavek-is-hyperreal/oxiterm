//! The network: the isolates, their channels, one turn of an isolate, quiescence and deadlock.
//!
//! See `executor.rs` for the contract with executors. Everything here is schedule-independent in the
//! sense of AS-58 for Kahn-clean programs: an isolate's turn depends only on its own state and on the
//! channel state it reads through its capabilities, and channel state evolves by [`Channel::settle`].

use super::caps::{DeniedProvider, IsoProvider, RxProvider, TxProvider};
use super::choice::ChoiceLog;
use super::executor::TurnOutcome;
use super::report;
use super::state::*;
use crate::capability::{CapabilityProvider, Grants, Value};
use crate::error::{Error, TrapCause};
use crate::limits::Limits;
use crate::runtime::{Host, HostOptions, Runtime};
use oxiscript_abi::idl::{self, Interface};
use oxiscript_abi::trap::TrapKind;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

/// Custom section naming the isolate entry points: one export name per line, entry index = line number.
pub const ISOLATES_SECTION: &str = "oxi.isolates";
/// Optional user export an isolate may provide: its result, read once the isolate went idle. Without it
/// the result is the value the entry export returned (0 for `void`).
pub const RESULT_EXPORT: &str = "iso_result";
/// Turns drain an isolate's own ready work this many times before yielding (a guest that always has
/// more work cannot starve the others).
const MAX_DRAIN: usize = 64;
/// A turn that used at most this much fuel only looked at its queue: it is waiting, not running (the single-run loop
/// of `oxi run` uses the same number).
const IDLE_TURN_FUEL: u64 = 100_000;
/// Short turns (under [`IDLE_TURN_FUEL`]) are waiting only while they take at most `1/IDLE_SHARE_DIV` of the wall
/// time: a server that polls its queue every few milliseconds stays free (D-63), a program that splits its work into
/// many short turns (with 1 ms sleeps, or two isolates bouncing a channel item without any wait) does not escape the
/// run-time limits (BA-W-04). The single-run loop of `oxi run` uses the same rule.
pub const IDLE_SHARE_DIV: u32 = 10;

/// The part of `idle` (short-turn time) above the free share of `wall`, which counts as running.
fn idle_excess(idle_us: u64, wall: std::time::Duration) -> u64 {
    let free = u64::try_from(wall.as_micros() / u128::from(IDLE_SHARE_DIV)).unwrap_or(u64::MAX);
    idle_us.saturating_sub(free)
}

/// Bounds of one network (every one of them is an isolate-escape boundary: forged handles, fork bombs
/// and unbounded queues are all stopped here).
#[derive(Clone, Debug)]
pub struct NetLimits {
    /// Isolates ALIVE at once (finished ones do not count: a server starts one per connection for ever).
    pub max_isolates: usize,
    pub max_channels: usize,
    /// Largest declared channel capacity.
    pub max_capacity: usize,
    /// Most bytes one channel may hold (queued, waiting to be queued, or received but not taken).
    pub max_channel_bytes: usize,
    /// Pending operations per capability instance.
    pub max_pending_ops: usize,
    /// Number of entries (set from the entry table).
    pub entry_count: usize,
    /// The names of the entries (set from the entry table): `iso.entry(name)` answers the position.
    pub entry_names: Vec<String>,
    /// How many finished isolates (that started no children and whose end the parent took) keep their full
    /// record for the report; older ones are only counted (`Outcome::pruned`). A server's table, and every walk
    /// over it, is bounded by `max_isolates` + this, whatever the age of the server.
    pub retain_finished: usize,
    /// Where the embedder saves the choice log of this run when an isolate fails (Q4): reported as
    /// `IsolateFailed.report` (`failure_log`); `None` = nothing is saved and `report` is `null`. The runtime
    /// only reports the path, the embedder writes the file when the run ends.
    pub failure_log: Option<String>,
}

impl Default for NetLimits {
    fn default() -> Self {
        NetLimits {
            max_isolates: 64,
            max_channels: 256,
            max_capacity: 1024,
            max_channel_bytes: 4 * 1024 * 1024,
            max_pending_ops: 256,
            entry_count: 0,
            entry_names: Vec::new(),
            retain_finished: 1024,
            failure_log: None,
        }
    }
}

/// Where an isolate's code comes from and what it may hold.
#[derive(Clone)]
pub struct EntryDef {
    /// Printed in reports.
    pub name: String,
    pub wasm: Arc<Vec<u8>>,
    /// The export the isolate runs after `oxi_init`; `None` = `oxi_init` is the whole program (a root
    /// `main`).
    pub export: Option<String>,
    /// The isolate's own fuel, memory and time limits (AS-64).
    pub limits: Limits,
    /// Whether the isolate gets `host:iso` (it can then create channels and start isolates). A child
    /// never has it unless this is set: no fork bombs by accident.
    pub grant_iso: bool,
    /// Capabilities moved into the isolate (log, state, timer, ...). The isolate gets exactly these and
    /// its channel ends; a `needs` line without a provider is a denied stub.
    pub providers: Vec<Arc<dyn CapabilityProvider>>,
}

/// What happens outside the network: time, and operations that complete without any isolate.
pub trait External: Send + Sync {
    /// The clock `oxi_tick` sees (milliseconds).
    fn now_ms(&self) -> i64;
    /// Something outside can still complete an operation (a timer is armed, a socket is open).
    fn pending(&self) -> bool {
        false
    }
    /// Called when every isolate is idle but something outside is pending: let time pass (a virtual
    /// clock jumps to the next deadline or `wake_at_ms`, a real one sleeps).
    fn advance(&self, wake_at_ms: Option<i64>);
}

/// No outside world: time stands at 0.
pub struct NoExternal;

impl External for NoExternal {
    fn now_ms(&self) -> i64 {
        0
    }
    fn advance(&self, _wake_at_ms: Option<i64>) {
        std::thread::yield_now();
    }
}

/// Deterministic outside world: a virtual clock shared with `host:timer@1` (`--sched=det`).
pub struct VirtualExternal {
    clock: crate::caps::timer::VirtualClock,
    timers: crate::caps::timer::TimerControl,
}

impl VirtualExternal {
    pub fn new(clock: crate::caps::timer::VirtualClock, timers: crate::caps::timer::TimerControl) -> VirtualExternal {
        VirtualExternal { clock, timers }
    }
}

impl External for VirtualExternal {
    fn now_ms(&self) -> i64 {
        i64::try_from(self.clock.now_ms()).unwrap_or(i64::MAX)
    }
    fn pending(&self) -> bool {
        self.timers.pending_count() > 0
    }
    fn advance(&self, wake_at_ms: Option<i64>) {
        let timer = self.timers.next_deadline_ms();
        let wake = wake_at_ms.and_then(|w| u64::try_from(w).ok());
        match (timer, wake) {
            (Some(a), Some(b)) => self.clock.advance_to(a.min(b)),
            (Some(a), None) | (None, Some(a)) => self.clock.advance_to(a),
            (None, None) => std::thread::yield_now(),
        }
    }
}

/// The real clock: time passes by itself, `advance` sleeps a little.
pub struct SystemExternal {
    start: std::time::Instant,
}

impl SystemExternal {
    pub fn new() -> SystemExternal {
        SystemExternal { start: std::time::Instant::now() }
    }
}

impl Default for SystemExternal {
    fn default() -> Self {
        SystemExternal::new()
    }
}

impl External for SystemExternal {
    fn now_ms(&self) -> i64 {
        i64::try_from(self.start.elapsed().as_millis()).unwrap_or(i64::MAX)
    }
    fn pending(&self) -> bool {
        false
    }
    fn advance(&self, wake_at_ms: Option<i64>) {
        let wait = wake_at_ms.map_or(2, |w| (w - self.now_ms()).clamp(0, 5));
        std::thread::sleep(std::time::Duration::from_millis(wait as u64));
    }
}

pub struct NetworkConfig {
    pub limits: NetLimits,
    pub entries: Vec<EntryDef>,
    /// Record the choice log (default on; `[runtime] choice_log = false` turns it off).
    pub choice_log: bool,
    /// Force the choices of an earlier run.
    pub replay: Option<ChoiceLog>,
    pub external: Arc<dyn External>,
    pub host_options: HostOptions,
    /// The options child isolates are built with (`None`: [`NetworkConfig::host_options`]). `oxi run` sets it for
    /// `[limits.connection]`, where children ignore the program's own resource request.
    pub child_host_options: Option<HostOptions>,
    /// The most time one child isolate may spend running (inside its turns; waiting is not running, D-63). A child
    /// over it stops with `TimeLimit` like any isolate that ran out of a limit (supervised: its parent is told).
    pub child_run_limit: Option<std::time::Duration>,
    /// Interfaces the denied stubs can be built from (default: every bundled one).
    pub interfaces: Vec<Interface>,
    /// Stop the network when all its isolates together have spent this long inside turns (`oxi run
    /// --time-limit`: time the program RUNS; waiting is not running, D-63). Checked between rounds.
    pub run_limit: Option<std::time::Duration>,
    /// Stop the network after this much wall time since it was built, waiting included (`--wall-limit`).
    pub wall_limit: Option<std::time::Duration>,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        NetworkConfig {
            limits: NetLimits::default(),
            entries: Vec::new(),
            choice_log: true,
            replay: None,
            external: Arc::new(NoExternal),
            host_options: HostOptions::default(),
            child_host_options: None,
            child_run_limit: None,
            interfaces: bundled_interfaces(),
            run_limit: None,
            wall_limit: None,
        }
    }
}

/// All bundled `host:` interfaces (for denied stubs).
pub fn bundled_interfaces() -> Vec<Interface> {
    let mut v = Vec::new();
    for src in [
        idl::EXAMPLE_LOG_IDL,
        idl::EXAMPLE_STATE_IDL,
        idl::CANVAS_IDL,
        idl::CLOCK_IDL,
        idl::FS_IDL,
        idl::PROC_IDL,
        idl::NET_IDL,
        idl::TIMER_IDL,
        idl::TX_IDL,
        idl::RX_IDL,
        idl::ISO_IDL,
    ] {
        if let Ok(is) = idl::parse(src) {
            v.extend(is);
        }
    }
    v
}

/// The entry names of a module's `oxi.isolates` section (empty if absent).
pub fn isolate_entry_names(wasm: &[u8]) -> Vec<String> {
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let Ok(payload) = payload else { return Vec::new() };
        if let wasmparser::Payload::CustomSection(c) = payload {
            if c.name() == ISOLATES_SECTION {
                let Ok(t) = std::str::from_utf8(c.data()) else { return Vec::new() };
                return t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
            }
        }
    }
    Vec::new()
}

/// The `needs` of a module's manifest section as `host:name@version` (empty if absent or malformed).
pub fn manifest_needs(wasm: &[u8]) -> Vec<String> {
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let Ok(payload) = payload else { return Vec::new() };
        if let wasmparser::Payload::CustomSection(c) = payload {
            if c.name() == oxiscript_abi::manifest::MANIFEST_SECTION {
                let Ok(text) = std::str::from_utf8(c.data()) else { return Vec::new() };
                let Ok(m) = oxiscript_abi::manifest::Manifest::parse(text) else { return Vec::new() };
                return m.needs.iter().map(|n| format!("{}@{}", n.module, n.version)).collect();
            }
        }
    }
    Vec::new()
}

/// Why an isolate stopped (AS-71). Delivered to the parent as the status of its start operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IsolateError {
    Trapped,
    OutOfFuel,
    OutOfMemory,
    TimeLimit,
    Cancelled,
    /// The start failed before the child ran anything (status 24, `FailureReason.Refused`).
    Refused,
}

impl IsolateError {
    pub fn status(self) -> i32 {
        match self {
            IsolateError::Trapped => ISO_TRAPPED,
            IsolateError::OutOfFuel => ISO_OUT_OF_FUEL,
            IsolateError::OutOfMemory => ISO_OUT_OF_MEMORY,
            IsolateError::TimeLimit => ISO_TIME_LIMIT,
            IsolateError::Cancelled => ISO_CANCELLED,
            IsolateError::Refused => ISO_REFUSED,
        }
    }

    /// The wording of reports.
    pub fn name(self) -> &'static str {
        match self {
            IsolateError::Trapped => "trapped",
            IsolateError::OutOfFuel => "out of fuel",
            IsolateError::OutOfMemory => "out of memory",
            IsolateError::TimeLimit => "time limit",
            IsolateError::Cancelled => "cancelled",
            IsolateError::Refused => "refused",
        }
    }

    pub fn from_status(s: i32) -> Option<IsolateError> {
        Some(match s {
            ISO_TRAPPED => IsolateError::Trapped,
            ISO_OUT_OF_FUEL => IsolateError::OutOfFuel,
            ISO_OUT_OF_MEMORY => IsolateError::OutOfMemory,
            ISO_TIME_LIMIT => IsolateError::TimeLimit,
            ISO_CANCELLED => IsolateError::Cancelled,
            ISO_REFUSED => IsolateError::Refused,
            _ => return None,
        })
    }

    fn classify(e: &Error) -> IsolateError {
        match e {
            Error::Trap(t) => match &t.cause {
                TrapCause::OutOfFuel => IsolateError::OutOfFuel,
                // the wall-clock limit of one call (`[limits.connection] time_ms`) is a time limit
                TrapCause::HostFailure(m) if m.contains("wall-clock limit") => IsolateError::TimeLimit,
                _ if t.guest_kind == Some(TrapKind::OutOfMemory) => IsolateError::OutOfMemory,
                _ => IsolateError::Trapped,
            },
            _ => IsolateError::Trapped,
        }
    }
}

struct SlotInner {
    rt: Option<Runtime>,
    export: Option<String>,
    arg: i32,
    entry_done: bool,
    entry_ret: i32,
    tick_due: bool,
    next_wake: i64,
    fuel: u64,
    detail: Option<String>,
    /// Memory pages when the isolate ended (wasm memory only grows, so this is its peak).
    peak_pages: usize,
}

struct Slot {
    meta: usize,
    finished: AtomicBool,
    inner: Mutex<SlotInner>,
    /// Counters for the run report (D-64): turns taken, microseconds spent inside turns.
    turns: AtomicU64,
    time_us: AtomicU64,
    /// The part of `time_us` that counts as RUNNING for the run-time limit (`--time-limit`, `[limits.connection]
    /// time_ms`): turns that used more than [`IDLE_TURN_FUEL`] of fuel or ended the isolate. A turn that only looked
    /// at its queue is waiting (D-63): it is in `time_us` for the report and in `idle_us`, never here.
    run_us: AtomicU64,
    /// Time of the turns under [`IDLE_TURN_FUEL`]: free up to [`IDLE_SHARE_DIV`] of the wall time, running above it
    /// (BA-W-04; see [`idle_excess`]).
    idle_us: AtomicU64,
    /// When the slot was admitted (the wall time its `[limits.connection] time_ms` share is taken of).
    born: std::time::Instant,
}

/// A turn's wall time goes to the slot's counter however the turn ends.
struct TurnTimer<'a> {
    slot: &'a Slot,
    start: std::time::Instant,
}

impl Drop for TurnTimer<'_> {
    fn drop(&mut self) {
        let us = u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.slot.time_us.fetch_add(us, Ordering::Relaxed);
    }
}

/// A slot's lock after a panic in a turn: the isolate is beyond use, but the network must still be
/// able to stop it (a poisoned lock must not turn one panic into a second one in `finish`).
fn lock_slot(m: &Mutex<SlotInner>) -> std::sync::MutexGuard<'_, SlotInner> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the network knows about one isolate when it ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsolateSummary {
    pub path: String,
    pub name: String,
    /// `Ok(result)` or why it stopped.
    pub result: Result<i32, IsolateError>,
    /// Fuel consumed by every guest entry of the isolate (0 when unmetered).
    pub fuel: u64,
    /// The error text of a trap, for diagnostics.
    pub detail: Option<String>,
    /// Started with `start_supervised`.
    pub supervised: bool,
    /// Counters of the run report (D-64). `turns` and `time_us` depend on the schedule and the machine:
    /// never compare them across runs.
    pub turns: u64,
    /// Memory the isolate held when it ended (peak: wasm memory does not shrink), in bytes.
    pub peak_memory_bytes: u64,
    /// Wall time spent inside the isolate's turns, microseconds.
    pub time_us: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelSummary {
    pub name: String,
    pub capacity: usize,
    pub declared: Option<u64>,
    /// Items that entered the channel.
    pub sent: u64,
    pub received: u64,
    /// Hash of the whole token history (lengths and bytes in order).
    pub history: u64,
    pub closed: bool,
}

/// Why the run stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopReason {
    /// The root isolate finished.
    Completed,
    /// `OXS-E0880`.
    Deadlock(DeadlockReport),
    /// The executor gave up after its round limit.
    RoundLimit,
    /// `OXS-E0889`: an unsupervised isolate stopped, so the whole network stopped (D-63 kill switch).
    IsolateFailed(IsolateFailure),
    /// `OXS-E0424`: the run-time or wall-clock limit of the whole network was reached (`oxi run`).
    TimeLimit(String),
}

/// The one trap of the kill switch (D-63): which isolate stopped and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsolateFailure {
    /// The full text, printed after `error[OXS-E0889]`.
    pub text: String,
    /// Path of the isolate (`0.2`).
    pub isolate: String,
    pub name: String,
    pub reason: IsolateError,
    /// The engine's error text of the stop (a trap message), if there was one.
    pub detail: Option<String>,
}

/// Code of [`StopReason::IsolateFailed`].
pub const CODE_ISOLATE_FAILED: &str = "OXS-E0889";
/// Code of [`StopReason::Deadlock`].
pub const CODE_DEADLOCK: &str = "OXS-E0880";

/// The wait-for picture at a deadlock (AS-80, AS-81).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadlockReport {
    /// The full text, printed after `error[OXS-E0880]`.
    pub text: String,
    /// `(isolate path, what it waits for)`, sorted by path.
    pub waits: Vec<(String, String)>,
    /// Paths of the isolates on a wait-for cycle, if there is one.
    pub cycle: Vec<String>,
}

/// What the isolates whose record was dropped add up to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrunedSummary {
    pub isolates: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub fuel: u64,
    pub turns: u64,
    pub time_us: u64,
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub stop: StopReason,
    /// The root isolate's result.
    pub root: Result<i32, IsolateError>,
    /// All isolates, sorted by path (the ones whose record was dropped are only in `pruned`).
    pub isolates: Vec<IsolateSummary>,
    /// The isolates dropped from the table (a long-running server): counts, and the fuel, turns and time they spent.
    pub pruned: PrunedSummary,
    /// All channels, sorted by name.
    pub channels: Vec<ChannelSummary>,
    pub choice_log: ChoiceLog,
    /// Replay divergences and other notes about the run.
    pub notes: Vec<String>,
}

impl Outcome {
    /// `OXS-E0880` for a deadlock, `OXS-E0889` when an unsupervised isolate stopped the network.
    pub fn code(&self) -> Option<&'static str> {
        match self.stop {
            StopReason::Deadlock(_) => Some(CODE_DEADLOCK),
            StopReason::IsolateFailed(_) => Some(CODE_ISOLATE_FAILED),
            StopReason::TimeLimit(_) => Some("OXS-E0424"),
            _ => None,
        }
    }
}

/// The decision [`Network::stall`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stall {
    Finished,
    /// Something outside the network can still wake an isolate.
    WaitExternal { wake_at_ms: Option<i64> },
    Deadlock(DeadlockReport),
    /// Passed to `finish` by an executor that stopped without a verdict.
    RoundLimit,
    /// An unsupervised isolate stopped ([`Network::kill_requested`]); `finish` names it.
    Killed,
    /// [`Network::limit_hit`] said so; the text says which limit.
    TimeLimit(String),
}

/// What `finish` collects about one slot besides its result.
struct Counters {
    fuel: u64,
    detail: Option<String>,
    peak_pages: usize,
    turns: u64,
    time_us: u64,
}

/// The text of the kill switch's report (D-63). It names the isolate and the reason and nothing that
/// depends on the schedule (no fuel counters, no times).
fn failure_report(f: &Failure) -> IsolateFailure {
    use std::fmt::Write as _;
    let root = f.path == IsoPath::root();
    let who = if root {
        "the root isolate (the program's `main`)".to_string()
    } else if f.name.is_empty() {
        format!("isolate #{}", f.path)
    } else {
        format!("isolate #{} ({})", f.path, f.name)
    };
    let mut text = String::new();
    let _ = writeln!(text, "error[{CODE_ISOLATE_FAILED}]: {who} stopped ({}) and with it the whole network", f.error.name());
    if let Some(d) = &f.detail {
        let _ = writeln!(text, "  reason: {}", d.lines().next().unwrap_or(""));
    }
    if root {
        // `main` cannot be supervised: it is the program itself, there is no parent to take the error
        let _ = write!(text, "  every isolate it started was stopped; what was already sent outside the network (files, sockets) is not undone");
    } else {
        let _ = writeln!(text, "  every other isolate was stopped; what was already sent outside the network (files, sockets) is not undone");
        let _ = write!(text, "  help: an isolate started with `supervised` (`start_supervised_async`) does not stop the network: its parent gets an error and goes on");
    }
    IsolateFailure { text, isolate: f.path.to_string(), name: f.name.clone(), reason: f.error, detail: f.detail.clone() }
}

/// A running network of isolates. `Send + Sync`: executors share it by reference.
pub struct Network {
    shared: Arc<NetShared>,
    slots: RwLock<Vec<Arc<Slot>>>,
    admit_lock: Mutex<()>,
    entries: Vec<EntryDef>,
    external: Arc<dyn External>,
    host_options: HostOptions,
    child_host_options: Option<HostOptions>,
    child_run_limit: Option<std::time::Duration>,
    interfaces: Vec<Interface>,
    run_limit: Option<std::time::Duration>,
    wall_limit: Option<std::time::Duration>,
    started: std::time::Instant,
    /// The providers of the root isolate: what a handle moved into a child (`start_conn_supervised`) is claimed from.
    root_providers: Vec<Arc<dyn CapabilityProvider>>,
}

impl Network {
    /// Build the network and its root isolate (slot 0): instantiates the root module, which runs its
    /// `oxi_init` (the root `main`). `arg` is passed to the root's entry export, if it has one.
    pub fn new(mut cfg: NetworkConfig, root: EntryDef, arg: i32) -> Result<Network, Error> {
        cfg.limits.entry_count = cfg.entries.len();
        cfg.limits.entry_names = cfg.entries.iter().map(|e| e.name.clone()).collect();
        // A replay always records too (so it can be compared); `choice_log = false` only turns off
        // plain recording.
        let choice = match &cfg.replay {
            Some(log) => ChoiceLog::replaying(log),
            None => ChoiceLog::new(cfg.choice_log),
        };
        let shared = Arc::new(NetShared {
            state: Mutex::new(NetState {
                channels: Vec::new(),
                isolates: IsoTable::new(IsoMeta {
                    path: IsoPath::root(),
                    name: root.name.clone(),
                    state: IsoState::Running,
                    cancel: false,
                    children: 0,
                    channels_made: 0,
                    awaited_by: None,
                    supervised: false,
                    failed: false,
                    detail: None,
                }),
                pruned: Pruned::default(),
                spawns: std::collections::VecDeque::new(),
                choice,
                failures: Vec::new(),
            }),
            epoch: std::sync::atomic::AtomicU64::new(1),
            killed: AtomicBool::new(false),
            cfg: cfg.limits.clone(),
        });
        let net = Network {
            shared,
            slots: RwLock::new(Vec::new()),
            admit_lock: Mutex::new(()),
            entries: cfg.entries,
            external: cfg.external,
            host_options: cfg.host_options,
            child_host_options: cfg.child_host_options,
            child_run_limit: cfg.child_run_limit,
            interfaces: cfg.interfaces,
            run_limit: cfg.run_limit,
            wall_limit: cfg.wall_limit,
            started: std::time::Instant::now(),
            root_providers: root.providers.clone(),
        };
        let rt = net.build_runtime(&root, 0, &IsoPath::root(), &[], false, None)?;
        net.slots.write().expect("slots").push(Arc::new(Slot {
            meta: 0,
            finished: AtomicBool::new(false),
            turns: AtomicU64::new(0),
            time_us: AtomicU64::new(0),
            run_us: AtomicU64::new(0),
            idle_us: AtomicU64::new(0),
            born: std::time::Instant::now(),
            inner: Mutex::new(SlotInner {
                rt: Some(rt),
                export: root.export.clone(),
                arg,
                entry_done: false,
                entry_ret: 0,
                tick_due: false,
                next_wake: -1,
                fuel: 0,
                detail: None,
                peak_pages: 0,
            }),
        }));
        Ok(net)
    }

    fn build_runtime(&self, def: &EntryDef, meta: usize, path: &IsoPath, binds: &[(usize, i32)], child: bool, moved: Option<&Arc<dyn CapabilityProvider>>) -> Result<Runtime, Error> {
        let options = if child { self.child_host_options.clone().unwrap_or_else(|| self.host_options.clone()) } else { self.host_options.clone() };
        let host = Host::with_options(def.limits.clone(), options);
        let tx_chan = binds.iter().find(|b| b.1 == 0).map(|b| b.0);
        let rx_chan = binds.iter().find(|b| b.1 == 1).map(|b| b.0);
        let mut registered: Vec<String> = Vec::new();
        for key in manifest_needs(&def.wasm) {
            if registered.contains(&key) {
                continue;
            }
            let provider: Option<Arc<dyn CapabilityProvider>> = match key.as_str() {
                "host:tx@1" => Some(Arc::new(TxProvider::new(Arc::clone(&self.shared), path.clone(), tx_chan))),
                "host:rx@1" => Some(Arc::new(RxProvider::new(Arc::clone(&self.shared), rx_chan))),
                "host:iso@1" if def.grant_iso => Some(Arc::new(IsoProvider::new(Arc::clone(&self.shared), meta))),
                // what the parent moved into this child replaces the entry's own provider of that interface
                _ if moved.is_some_and(|m| m.interface().import_module() == key) => moved.cloned(),
                _ => def
                    .providers
                    .iter()
                    .find(|p| p.interface().import_module() == key)
                    .cloned()
                    .or_else(|| {
                        self.interfaces
                            .iter()
                            .find(|i| i.import_module() == key)
                            .map(|i| Arc::new(DeniedProvider::new(i.clone())) as Arc<dyn CapabilityProvider>)
                    }),
            };
            if let Some(p) = provider {
                // `register` only fails on a duplicate key, which `registered` rules out.
                let _ = host.register(p);
                registered.push(key);
            }
        }
        if child {
            host.instantiate_child(&def.wasm, Grants::all())
        } else {
            host.instantiate(&def.wasm, Grants::all())
        }
    }

    // ------------------------------------------------------------------------------------ queries

    /// Number of slots admitted so far (slot 0 is the root).
    pub fn slot_count(&self) -> usize {
        self.slots.read().expect("slots").len()
    }

    pub fn is_finished(&self, slot: usize) -> bool {
        self.slots.read().expect("slots").get(slot).is_none_or(|s| s.finished.load(Ordering::SeqCst))
    }

    pub fn root_finished(&self) -> bool {
        self.is_finished(0)
    }

    /// Grows whenever anything observable changed (channel operations, spawns, closes, finished isolates).
    pub fn epoch(&self) -> u64 {
        self.shared.epoch.load(Ordering::SeqCst)
    }

    // ------------------------------------------------------------------------------------ admit

    /// Instantiate the isolates guests have asked for; returns the slot count afterwards.
    pub fn admit(&self) -> usize {
        let _g = self.admit_lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            let req = {
                let mut st = self.shared.lock();
                st.spawns.pop_front()
            };
            let Some(req) = req else { break };
            let (path, def) = {
                let mut st = self.shared.lock();
                let def = &self.entries[req.entry];
                st.isolates[req.meta].name.clone_from(&def.name);
                st.isolates[req.meta].state = IsoState::Running;
                (st.isolates[req.meta].path.clone(), def)
            };
            // A handle moved into the child is claimed here, once: a ticket nobody parked fails the start.
            let moved = match req.moved {
                None => Ok(None),
                Some(t) => self.root_providers.iter().find_map(|p| p.claim_moved(t)).map(Some).ok_or_else(|| Error::BadCall("the handle to move into the isolate was not parked (or was already taken)".to_string())),
            };
            // nothing of the child ran when the claim failed: `Refused`, not `Trapped` (BA-W-03, G2's rule)
            let refused = moved.is_err();
            match moved.and_then(|m| self.build_runtime(def, req.meta, &path, &req.binds, true, m.as_ref())) {
                Ok(rt) => {
                    self.slots.write().expect("slots").push(Arc::new(Slot {
                        meta: req.meta,
                        finished: AtomicBool::new(false),
                        turns: AtomicU64::new(0),
                        time_us: AtomicU64::new(0),
                        run_us: AtomicU64::new(0),
                        idle_us: AtomicU64::new(0),
                        born: std::time::Instant::now(),
                        inner: Mutex::new(SlotInner {
                            rt: Some(rt),
                            export: def.export.clone(),
                            arg: req.arg,
                            entry_done: false,
                            entry_ret: 0,
                            tick_due: false,
                            next_wake: -1,
                            fuel: 0,
                            detail: None,
                            peak_pages: 0,
                        }),
                    }));
                }
                Err(e) => {
                    // The isolate never started: the moved ends are closed (nobody holds them), and the
                    // parent hears `Trapped` (or `OutOfFuel`...) like for any other stop.
                    let err = if refused { IsolateError::Refused } else { IsolateError::classify(&e) };
                    let mut st = self.shared.lock();
                    for &(c, end) in &req.binds {
                        let ch = &mut st.channels[c];
                        if end == 0 {
                            ch.tx_closed = true;
                            ch.tx_failed = true;
                        } else {
                            ch.rx_gone = true;
                            ch.queue.clear();
                        }
                        ch.settle();
                    }
                    st.isolates[req.meta].state = IsoState::Done { status: err.status(), value: 0 };
                    st.isolates[req.meta].failed = true;
                    st.isolates[req.meta].detail = Some(e.to_string());
                    if !st.isolates[req.meta].supervised {
                        let m = &st.isolates[req.meta];
                        let rec = Failure { path: m.path.clone(), name: m.name.clone(), error: err, detail: Some(e.to_string()) };
                        st.failures.push(rec);
                        self.shared.killed.store(true, Ordering::SeqCst);
                    }
                    drop(st);
                }
            }
            self.shared.bump();
        }
        self.slot_count()
    }

    // -------------------------------------------------------------------------------------- turn

    fn finish_slot(&self, slot: &Slot, inner: &mut SlotInner, result: Result<i32, IsolateError>, detail: Option<String>) {
        if let Some(rt) = inner.rt.as_ref() {
            inner.fuel = rt.total_fuel_used();
            inner.peak_pages = inner.peak_pages.max(rt.memory_pages());
        }
        inner.detail = detail;
        {
            // D-63: an isolate that stops by itself (not cancelled) and was not started `supervised`
            // stops the whole network. The failure is recorded before the capabilities drop, and
            // `failed` tells a sending end that the stream did not end with a `close`.
            let mut st = self.shared.lock();
            let failed = result.is_err();
            st.isolates[slot.meta].failed = failed;
            st.isolates[slot.meta].detail.clone_from(&inner.detail);
            if let Err(e) = result {
                if e != IsolateError::Cancelled && !st.isolates[slot.meta].supervised {
                    let m = &st.isolates[slot.meta];
                    let rec = Failure { path: m.path.clone(), name: m.name.clone(), error: e, detail: inner.detail.clone() };
                    st.failures.push(rec);
                    self.shared.killed.store(true, Ordering::SeqCst);
                }
            }
        }
        // Dropping the runtime drops its capabilities: sending ends close their stream, receiving ends
        // mark the channel's receiver gone. Done before the parent can see the end.
        inner.rt = None;
        let (status, value) = match result {
            Ok(v) => (0, v),
            Err(e) => (e.status(), 0),
        };
        self.shared.lock().isolates[slot.meta].state = IsoState::Done { status, value };
        slot.finished.store(true, Ordering::SeqCst);
        self.shared.bump();
    }

    /// One turn of isolate `idx`: the first turn runs the entry; every turn delivers what its
    /// capabilities have ready (`pump`) and runs the guest scheduler (`tick`), repeating while that
    /// produced more work for itself. See `executor.rs`.
    pub fn turn(&self, idx: usize) -> TurnOutcome {
        let slot = {
            let slots = self.slots.read().expect("slots");
            slots.get(idx).map(Arc::clone)
        };
        let Some(slot) = slot else { return TurnOutcome { progress: false, finished: true } };
        let fuel_of = |s: &Slot| {
            let g = lock_slot(&s.inner);
            g.rt.as_ref().map_or(g.fuel, Runtime::total_fuel_used)
        };
        let (t0, f0) = (std::time::Instant::now(), fuel_of(&slot));
        let out = self.turn_inner(idx);
        let used = fuel_of(&slot).saturating_sub(f0);
        let us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX);
        if out.finished || used > IDLE_TURN_FUEL {
            slot.run_us.fetch_add(us, Ordering::Relaxed);
        } else {
            slot.idle_us.fetch_add(us, Ordering::Relaxed);
        }
        out
    }

    fn turn_inner(&self, idx: usize) -> TurnOutcome {
        let slot = {
            let slots = self.slots.read().expect("slots");
            match slots.get(idx) {
                Some(s) => Arc::clone(s),
                None => return TurnOutcome { progress: false, finished: true },
            }
        };
        if slot.finished.load(Ordering::SeqCst) {
            return TurnOutcome { progress: false, finished: true };
        }
        let mut guard = lock_slot(&slot.inner);
        let inner = &mut *guard;
        if slot.finished.load(Ordering::SeqCst) {
            return TurnOutcome { progress: false, finished: true };
        }
        slot.turns.fetch_add(1, Ordering::Relaxed);
        let _timer = TurnTimer { slot: &slot, start: std::time::Instant::now() };
        if self.shared.lock().isolates[slot.meta].cancel {
            self.finish_slot(&slot, inner, Err(IsolateError::Cancelled), None);
            return TurnOutcome { progress: true, finished: true };
        }
        // `[limits.connection]` time: the total running time of a child isolate (never the root)
        if let (Some(limit), true) = (self.child_run_limit, slot.meta != 0) {
            let ran = slot.run_us.load(Ordering::Relaxed).saturating_add(idle_excess(slot.idle_us.load(Ordering::Relaxed), slot.born.elapsed()));
            if std::time::Duration::from_micros(ran) >= limit {
                let detail = format!("the isolate ran for {} ms, over its time limit of {} ms (`[limits.connection] time_ms`)", ran / 1000, limit.as_millis());
                self.finish_slot(&slot, inner, Err(IsolateError::TimeLimit), Some(detail));
                return TurnOutcome { progress: true, finished: true };
            }
        }
        let now = self.external.now_ms();
        let mut progress = false;
        let mut drained = false;
        for _ in 0..MAX_DRAIN {
            let mut did = false;
            if !inner.entry_done {
                inner.entry_done = true;
                did = true;
                inner.tick_due = true;
                if let Some(name) = inner.export.clone() {
                    let rt = inner.rt.as_mut().expect("running");
                    let nparams = rt.export_type(&name).map_or(0, |t| t.0.len());
                    // An entry compiled from OxiScript takes one `i32` per `needs` line (this isolate's
                    // capability handles, in `oxi_init` order) and the start argument; a hand-written entry takes
                    // the argument only (or nothing).
                    let caps = rt.cap_handle_values();
                    let args: Vec<Value> = if !caps.is_empty() && nparams == caps.len() + 1 {
                        caps.into_iter().map(Value::I32).chain(std::iter::once(Value::I32(inner.arg))).collect()
                    } else if nparams == 1 {
                        vec![Value::I32(inner.arg)]
                    } else {
                        Vec::new()
                    };
                    match rt.call_export(&name, &args) {
                        Ok(vals) => {
                            if let Some(Value::I32(v)) = vals.first() {
                                inner.entry_ret = *v;
                            }
                        }
                        Err(e) => {
                            let err = IsolateError::classify(&e);
                            self.finish_slot(&slot, inner, Err(err), Some(e.to_string()));
                            return TurnOutcome { progress: true, finished: true };
                        }
                    }
                }
            }
            let rt = inner.rt.as_mut().expect("running");
            match rt.pump() {
                Ok(st) => {
                    if st.delivered + st.released + st.dropped > 0 {
                        did = true;
                        inner.tick_due = true;
                    }
                }
                Err(e) => {
                    let err = IsolateError::classify(&e);
                    self.finish_slot(&slot, inner, Err(err), Some(e.to_string()));
                    return TurnOutcome { progress: true, finished: true };
                }
            }
            if inner.tick_due || (inner.next_wake >= 0 && inner.next_wake <= now) {
                inner.tick_due = false;
                did = true;
                match rt.tick(now) {
                    Ok(w) => inner.next_wake = w,
                    Err(e) => {
                        let err = IsolateError::classify(&e);
                        self.finish_slot(&slot, inner, Err(err), Some(e.to_string()));
                        return TurnOutcome { progress: true, finished: true };
                    }
                }
            }
            progress |= did;
            if !did {
                drained = true;
                break;
            }
        }
        // Idle? Then the isolate is finished: it has nothing in flight and nothing scheduled.
        let rt = inner.rt.as_mut().expect("running");
        let idle = drained
            && inner.entry_done
            && !inner.tick_due
            && inner.next_wake < 0
            && !rt.has_network_pending()
            && !rt.has_external_pending();
        if idle {
            let result = if rt.user_exports().iter().any(|e| e == RESULT_EXPORT) {
                match rt.call_export(RESULT_EXPORT, &[]) {
                    Ok(v) => Ok(match v.first() {
                        Some(Value::I32(x)) => *x,
                        _ => 0,
                    }),
                    Err(e) => Err((IsolateError::classify(&e), e.to_string())),
                }
            } else {
                Ok(inner.entry_ret)
            };
            match result {
                Ok(v) => self.finish_slot(&slot, inner, Ok(v), None),
                Err((err, detail)) => self.finish_slot(&slot, inner, Err(err), Some(detail)),
            }
            return TurnOutcome { progress: true, finished: true };
        }
        TurnOutcome { progress, finished: false }
    }

    /// An unsupervised isolate stopped by itself (D-63). Executors look at this at the end of a round
    /// (never in the middle of one, so the set of failures a round records does not depend on how
    /// the round's turns were spread over threads) and finish with [`Stall::Killed`].
    pub fn kill_requested(&self) -> bool {
        self.shared.killed.load(Ordering::SeqCst)
    }

    /// The network's own time limits (set in [`NetworkConfig`]): the time all isolates together spent
    /// running (inside turns) and the wall time since the network was built. `Some(why)` ends the run
    /// with [`Stall::TimeLimit`]. Executors ask at the end of a round; it is the only place a clock
    /// decides anything, and the answer never reaches a program (no determinism claim covers it).
    pub fn limit_hit(&self) -> Option<String> {
        if let Some(w) = self.wall_limit {
            if self.started.elapsed() >= w {
                return Some(format!("wall limit {} s (--wall-limit) reached: the total time since the start, waiting included", w.as_secs()));
            }
        }
        if let Some(r) = self.run_limit {
            let slots = self.slots.read().expect("slots");
            let run: u64 = slots.iter().map(|s| s.run_us.load(Ordering::Relaxed)).fold(0, u64::saturating_add);
            let idle: u64 = slots.iter().map(|s| s.idle_us.load(Ordering::Relaxed)).fold(0, u64::saturating_add);
            drop(slots);
            let us = run.saturating_add(idle_excess(idle, self.started.elapsed()));
            if std::time::Duration::from_micros(us) >= r {
                return Some(format!("run-time limit {} s (--time-limit) reached: the time all isolates together spent running; waiting for a timer or an operation is not counted", r.as_secs()));
            }
        }
        None
    }

    // ------------------------------------------------------------------------------------ stall

    /// Decide what a quiescent network is doing. Valid only when no turn is in flight and every
    /// unfinished isolate's last turn had no progress (see `executor.rs`).
    pub fn stall(&self) -> Stall {
        if self.root_finished() {
            return Stall::Finished;
        }
        if !self.shared.lock().spawns.is_empty() {
            return Stall::WaitExternal { wake_at_ms: None };
        }
        let mut external = self.external.pending();
        let mut wake: Option<i64> = None;
        let slots: Vec<Arc<Slot>> = self.slots.read().expect("slots").clone();
        for s in &slots {
            if s.finished.load(Ordering::SeqCst) {
                continue;
            }
            let g = lock_slot(&s.inner);
            if g.next_wake >= 0 {
                external = true;
                wake = Some(wake.map_or(g.next_wake, |w| w.min(g.next_wake)));
            }
            if g.rt.as_ref().is_some_and(Runtime::has_external_pending) {
                external = true;
            }
        }
        if external {
            return Stall::WaitExternal { wake_at_ms: wake };
        }
        let st = self.shared.lock();
        Stall::Deadlock(report::build(&st))
    }

    /// Let outside time pass (see [`External::advance`]).
    pub fn wait_external(&self, wake_at_ms: Option<i64>) {
        self.external.advance(wake_at_ms);
    }

    // ------------------------------------------------------------------------------------ finish

    /// Stop every isolate still running and collect the result.
    pub fn finish(&self, stall: Stall) -> Outcome {
        let slots: Vec<Arc<Slot>> = self.slots.read().expect("slots").clone();
        let mut stop = match stall {
            Stall::Deadlock(r) => StopReason::Deadlock(r),
            Stall::Finished => StopReason::Completed,
            Stall::TimeLimit(why) => StopReason::TimeLimit(why),
            Stall::RoundLimit | Stall::WaitExternal { .. } | Stall::Killed => StopReason::RoundLimit,
        };
        // Children first (in reverse admission order), the root last: order does not matter for the
        // result, but a stable one keeps reports stable.
        for s in slots.iter().rev() {
            if s.finished.load(Ordering::SeqCst) {
                continue;
            }
            let mut g = lock_slot(&s.inner);
            let inner = &mut *g;
            self.finish_slot(s, inner, Err(IsolateError::Cancelled), None);
        }
        let mut isolates = Vec::new();
        let mut root = Err(IsolateError::Cancelled);
        let mut by_meta: HashMap<usize, Counters> = HashMap::new();
        for s in &slots {
            let g = lock_slot(&s.inner);
            by_meta.insert(
                s.meta,
                Counters { fuel: g.fuel, detail: g.detail.clone(), peak_pages: g.peak_pages, turns: s.turns.load(Ordering::Relaxed), time_us: s.time_us.load(Ordering::Relaxed) },
            );
        }
        let st = self.shared.lock();
        for (i, m) in st.isolates.iter_ids() {
            let (result, c) = match m.state {
                IsoState::Done { status, value } => (
                    if status == 0 { Ok(value) } else { Err(IsolateError::from_status(status).unwrap_or(IsolateError::Trapped)) },
                    by_meta.remove(&i).unwrap_or_else(|| Counters {
                        fuel: 0,
                        detail: m.detail.clone(),
                        peak_pages: 0,
                        turns: 0,
                        time_us: 0,
                    }),
                ),
                _ => (Err(IsolateError::Cancelled), Counters { fuel: 0, detail: None, peak_pages: 0, turns: 0, time_us: 0 }),
            };
            if i == 0 {
                root = result;
            }
            isolates.push(IsolateSummary {
                path: m.path.to_string(),
                name: m.name.clone(),
                result,
                fuel: c.fuel,
                detail: c.detail,
                supervised: m.supervised,
                turns: c.turns,
                peak_memory_bytes: (c.peak_pages as u64) * 65_536,
                time_us: c.time_us,
            });
        }
        // what is left in `by_meta` after the present records were visited belongs to isolates whose record was dropped
        let mut pruned = PrunedSummary { isolates: st.pruned.isolates, failed: st.pruned.failed, cancelled: st.pruned.cancelled, ..PrunedSummary::default() };
        for c in by_meta.values() {
            pruned.fuel = pruned.fuel.saturating_add(c.fuel);
            pruned.turns = pruned.turns.saturating_add(c.turns);
            pruned.time_us = pruned.time_us.saturating_add(c.time_us);
        }
        isolates.sort_by_key(|i| super::choice::path_key(&i.path));
        let mut channels: Vec<ChannelSummary> = st
            .channels
            .iter()
            .map(|c| ChannelSummary {
                name: c.name.clone(),
                capacity: c.capacity,
                declared: c.declared,
                sent: c.sent,
                received: c.received,
                history: c.history,
                closed: c.tx_closed,
            })
            .collect();
        channels.sort_by(|a, b| a.name.cmp(&b.name));
        let choice_log = st.choice.clone();
        let notes = st.choice.finish_divergences();
        // The kill switch (D-63): the isolate with the smallest path among those that stopped by
        // themselves is named; the result of the network is that isolate's stop.
        if let Some(f) = st.failures.iter().min_by(|a, b| a.path.cmp(&b.path)) {
            let failure = failure_report(f);
            root = Err(failure.reason);
            stop = StopReason::IsolateFailed(failure);
        }
        drop(st);
        Outcome { stop, root, isolates, pruned, channels, choice_log, notes }
    }
}

#[cfg(test)]
mod idle_share_tests {
    use super::idle_excess;
    use std::time::Duration;

    /// BA-W-04: short-turn time is free up to a tenth of the wall time, running above it.
    #[test]
    fn short_turn_time_above_a_tenth_of_the_wall_time_is_running() {
        assert_eq!(idle_excess(50_000, Duration::from_secs(1)), 0);
        assert_eq!(idle_excess(100_000, Duration::from_secs(1)), 0);
        assert_eq!(idle_excess(900_000, Duration::from_secs(1)), 800_000);
        assert_eq!(idle_excess(u64::MAX, Duration::ZERO), u64::MAX);
    }
}
