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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

/// Custom section naming the isolate entry points: one export name per line, entry index = line number.
pub const ISOLATES_SECTION: &str = "oxi.isolates";
/// Optional user export an isolate may provide: its result, read once the isolate went idle. Without it
/// the result is the value the entry export returned (0 for `void`).
pub const RESULT_EXPORT: &str = "iso_result";
/// Turns drain an isolate's own ready work this many times before yielding (a guest that always has
/// more work cannot starve the others).
const MAX_DRAIN: usize = 64;

/// Bounds of one network (every one of them is an isolate-escape boundary: forged handles, fork bombs
/// and unbounded queues are all stopped here).
#[derive(Clone, Debug)]
pub struct NetLimits {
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
    /// Interfaces the denied stubs can be built from (default: every bundled one).
    pub interfaces: Vec<Interface>,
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
            interfaces: bundled_interfaces(),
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

fn manifest_needs(wasm: &[u8]) -> Vec<String> {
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
}

impl IsolateError {
    pub fn status(self) -> i32 {
        match self {
            IsolateError::Trapped => ISO_TRAPPED,
            IsolateError::OutOfFuel => ISO_OUT_OF_FUEL,
            IsolateError::OutOfMemory => ISO_OUT_OF_MEMORY,
            IsolateError::TimeLimit => ISO_TIME_LIMIT,
            IsolateError::Cancelled => ISO_CANCELLED,
        }
    }

    pub fn from_status(s: i32) -> Option<IsolateError> {
        Some(match s {
            ISO_TRAPPED => IsolateError::Trapped,
            ISO_OUT_OF_FUEL => IsolateError::OutOfFuel,
            ISO_OUT_OF_MEMORY => IsolateError::OutOfMemory,
            ISO_TIME_LIMIT => IsolateError::TimeLimit,
            ISO_CANCELLED => IsolateError::Cancelled,
            _ => return None,
        })
    }

    fn classify(e: &Error) -> IsolateError {
        match e {
            Error::Trap(t) => match &t.cause {
                TrapCause::OutOfFuel => IsolateError::OutOfFuel,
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
}

struct Slot {
    meta: usize,
    finished: AtomicBool,
    inner: Mutex<SlotInner>,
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
}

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

#[derive(Clone, Debug)]
pub struct Outcome {
    pub stop: StopReason,
    /// The root isolate's result.
    pub root: Result<i32, IsolateError>,
    /// All isolates, sorted by path.
    pub isolates: Vec<IsolateSummary>,
    /// All channels, sorted by name.
    pub channels: Vec<ChannelSummary>,
    pub choice_log: ChoiceLog,
    /// Replay divergences and other notes about the run.
    pub notes: Vec<String>,
}

impl Outcome {
    /// `Some("OXS-E0880")` when the network stopped on a deadlock.
    pub fn code(&self) -> Option<&'static str> {
        matches!(self.stop, StopReason::Deadlock(_)).then_some("OXS-E0880")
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
}

/// A running network of isolates. `Send + Sync`: executors share it by reference.
pub struct Network {
    shared: Arc<NetShared>,
    slots: RwLock<Vec<Arc<Slot>>>,
    admit_lock: Mutex<()>,
    entries: Vec<EntryDef>,
    external: Arc<dyn External>,
    host_options: HostOptions,
    interfaces: Vec<Interface>,
    /// Isolates that never started: `(meta index, error text)`.
    start_failures: Mutex<Vec<(usize, String)>>,
}

impl Network {
    /// Build the network and its root isolate (slot 0): instantiates the root module, which runs its
    /// `oxi_init` (the root `main`). `arg` is passed to the root's entry export, if it has one.
    pub fn new(mut cfg: NetworkConfig, root: EntryDef, arg: i32) -> Result<Network, Error> {
        cfg.limits.entry_count = cfg.entries.len();
        // A replay always records too (so it can be compared); `choice_log = false` only turns off
        // plain recording.
        let choice = match &cfg.replay {
            Some(log) => ChoiceLog::replaying(log),
            None => ChoiceLog::new(cfg.choice_log),
        };
        let shared = Arc::new(NetShared {
            state: Mutex::new(NetState {
                channels: Vec::new(),
                isolates: vec![IsoMeta {
                    path: IsoPath::root(),
                    name: root.name.clone(),
                    state: IsoState::Running,
                    cancel: false,
                    children: 0,
                    channels_made: 0,
                    awaited_by: None,
                }],
                spawns: std::collections::VecDeque::new(),
                choice,
            }),
            epoch: std::sync::atomic::AtomicU64::new(1),
            cfg: cfg.limits.clone(),
        });
        let net = Network {
            shared,
            slots: RwLock::new(Vec::new()),
            admit_lock: Mutex::new(()),
            entries: cfg.entries,
            external: cfg.external,
            host_options: cfg.host_options,
            interfaces: cfg.interfaces,
            start_failures: Mutex::new(Vec::new()),
        };
        let rt = net.build_runtime(&root, 0, &IsoPath::root(), &[])?;
        net.slots.write().expect("slots").push(Arc::new(Slot {
            meta: 0,
            finished: AtomicBool::new(false),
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
            }),
        }));
        Ok(net)
    }

    fn build_runtime(&self, def: &EntryDef, meta: usize, path: &IsoPath, binds: &[(usize, i32)]) -> Result<Runtime, Error> {
        let host = Host::with_options(def.limits.clone(), self.host_options.clone());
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
        host.instantiate(&def.wasm, Grants::all())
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
        let _g = self.admit_lock.lock().expect("admit lock");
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
            match self.build_runtime(def, req.meta, &path, &req.binds) {
                Ok(rt) => {
                    self.slots.write().expect("slots").push(Arc::new(Slot {
                        meta: req.meta,
                        finished: AtomicBool::new(false),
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
                        }),
                    }));
                }
                Err(e) => {
                    // The isolate never started: the moved ends are closed (nobody holds them), and the
                    // parent hears `Trapped` (or `OutOfFuel`...) like for any other stop.
                    let err = IsolateError::classify(&e);
                    let mut st = self.shared.lock();
                    for &(c, end) in &req.binds {
                        let ch = &mut st.channels[c];
                        if end == 0 {
                            ch.tx_closed = true;
                        } else {
                            ch.rx_gone = true;
                            ch.queue.clear();
                        }
                        ch.settle();
                    }
                    st.isolates[req.meta].state = IsoState::Done { status: err.status(), value: 0 };
                    drop(st);
                    self.start_failures.lock().expect("failures").push((req.meta, e.to_string()));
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
        }
        inner.detail = detail;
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
            match slots.get(idx) {
                Some(s) => Arc::clone(s),
                None => return TurnOutcome { progress: false, finished: true },
            }
        };
        if slot.finished.load(Ordering::SeqCst) {
            return TurnOutcome { progress: false, finished: true };
        }
        let mut guard = slot.inner.lock().expect("slot");
        let inner = &mut *guard;
        if slot.finished.load(Ordering::SeqCst) {
            return TurnOutcome { progress: false, finished: true };
        }
        if self.shared.lock().isolates[slot.meta].cancel {
            self.finish_slot(&slot, inner, Err(IsolateError::Cancelled), None);
            return TurnOutcome { progress: true, finished: true };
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
                    let args: Vec<Value> = if nparams == 1 { vec![Value::I32(inner.arg)] } else { Vec::new() };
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
            let g = s.inner.lock().expect("slot");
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
        let stop = match stall {
            Stall::Deadlock(r) => StopReason::Deadlock(r),
            Stall::Finished => StopReason::Completed,
            Stall::RoundLimit | Stall::WaitExternal { .. } => StopReason::RoundLimit,
        };
        // Children first (in reverse admission order), the root last: order does not matter for the
        // result, but a stable one keeps reports stable.
        for s in slots.iter().rev() {
            if s.finished.load(Ordering::SeqCst) {
                continue;
            }
            let mut g = s.inner.lock().expect("slot");
            let inner = &mut *g;
            self.finish_slot(s, inner, Err(IsolateError::Cancelled), None);
        }
        let mut isolates = Vec::new();
        let mut root = Err(IsolateError::Cancelled);
        let mut by_meta: HashMap<usize, (u64, Option<String>)> = HashMap::new();
        for s in &slots {
            let g = s.inner.lock().expect("slot");
            by_meta.insert(s.meta, (g.fuel, g.detail.clone()));
        }
        let failures = self.start_failures.lock().expect("failures").clone();
        let st = self.shared.lock();
        for (i, m) in st.isolates.iter().enumerate() {
            let (result, fuel_detail) = match m.state {
                IsoState::Done { status, value } => (
                    if status == 0 { Ok(value) } else { Err(IsolateError::from_status(status).unwrap_or(IsolateError::Trapped)) },
                    by_meta.get(&i).cloned().unwrap_or_else(|| (0, failures.iter().find(|f| f.0 == i).map(|f| f.1.clone()))),
                ),
                _ => (Err(IsolateError::Cancelled), (0, None)),
            };
            if i == 0 {
                root = result;
            }
            isolates.push(IsolateSummary { path: m.path.to_string(), name: m.name.clone(), result, fuel: fuel_detail.0, detail: fuel_detail.1 });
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
        drop(st);
        Outcome { stop, root, isolates, channels, choice_log, notes }
    }
}
