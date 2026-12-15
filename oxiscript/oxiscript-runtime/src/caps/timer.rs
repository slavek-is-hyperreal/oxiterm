//! `host:timer@1`: awaitable timer capability with cancellation and virtual or
//! real clock backing (stage 8.4a step A1).
//!
//! Status codes (host-defined, `>= 16`): `18` limit exceeded (`max_pending_ops`).
//! Invalid or already-cancelled/forged unknown handles return status `2`
//! (`HostError::Denied`). Calling `op_cancel` on a timer that has already
//! completed or been cancelled is an idempotent no-op (`Ok(None)`, spec AS-22).

use crate::capability::{
    CallbackEvent, Capability, CapabilityProvider, HostError, InstanceCtx, Value,
};
use crate::caps::asyncop::OpGauge;
use crate::handle::HandleTable;
use oxiscript_abi::idl::{self, IdlFn, Interface};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Host-defined status code returned when `max_pending_ops` is exceeded.
pub const STATUS_LIMIT: i32 = 18;

#[derive(Clone, Copy, Debug)]
pub struct TimerLimits {
    /// Maximum concurrent active timer ops per instance.
    pub max_pending_ops: usize,
    /// Maximum callback closures queued for `oxi_release`.
    pub max_pending_releases: usize,
    /// Bounded history of finished/cancelled handles for idempotent `op_cancel`.
    pub max_finished_ops: usize,
}

impl Default for TimerLimits {
    fn default() -> Self {
        Self {
            max_pending_ops: 256,
            max_pending_releases: 1024,
            max_finished_ops: 1024,
        }
    }
}

/// Deterministic virtual clock shared between the host driver and `host:timer@1`.
/// Starts at `0 ms` and advances only explicitly via [`VirtualClock::advance_to`].
#[derive(Clone, Debug)]
pub struct VirtualClock {
    now_ms: Arc<AtomicU64>,
}

impl VirtualClock {
    pub fn new(initial_ms: u64) -> Self {
        Self {
            now_ms: Arc::new(AtomicU64::new(initial_ms)),
        }
    }

    pub fn now_ms(&self) -> u64 {
        self.now_ms.load(Ordering::SeqCst)
    }

    /// Monotonically advance clock to `ms` (ignores backward timestamps).
    pub fn advance_to(&self, ms: u64) {
        let mut cur = self.now_ms.load(Ordering::SeqCst);
        while ms > cur {
            match self
                .now_ms
                .compare_exchange(cur, ms, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }
}

impl Default for VirtualClock {
    fn default() -> Self {
        Self::new(0)
    }
}

#[derive(Clone, Debug)]
enum TimerClock {
    Virtual(VirtualClock),
    Real(Instant),
}

impl TimerClock {
    fn now_ms(&self) -> u64 {
        match self {
            TimerClock::Virtual(vc) => vc.now_ms(),
            TimerClock::Real(t0) => u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX),
        }
    }
}

#[derive(Default)]
struct TimerShared {
    next_cap_id: u64,
    deadlines: HashMap<(u64, u32), u64>,
    /// Other awaitable operations the host loop must keep pumping for (`host:net`, `host:proc`,
    /// `host:fs` of `oxi run`, A4): see [`TimerControl::watch`].
    gauges: Vec<Arc<OpGauge>>,
}

/// How often (ms) the host loop looks at operations that are polled rather than timed (A4).
pub const OP_POLL_MS: u64 = 2;

/// Read-only inspection handle for host event loops (`drive_virtual_clock` / `oxi run`).
#[derive(Clone)]
pub struct TimerControl {
    clock: TimerClock,
    shared: Arc<Mutex<TimerShared>>,
}

impl TimerControl {
    pub fn now_ms(&self) -> u64 {
        self.clock.now_ms()
    }

    /// Also keep the host loop going while the operations counted by `gauge` are in flight (8.4 A4).
    /// The loop that drives a runtime with this control (`oxi run`, the playground's timer loop) sleeps
    /// at most [`OP_POLL_MS`] between pumps while an operation runs and pumps at once when one has
    /// completed; it stops only when no timer and no operation is left. Idempotent.
    pub fn watch(&self, gauge: Arc<OpGauge>) {
        let mut sh = self.shared.lock().unwrap();
        if !sh.gauges.iter().any(|g| Arc::ptr_eq(g, &gauge)) {
            sh.gauges.push(gauge);
        }
    }

    /// Timers armed plus operations in flight (running or completed and not yet delivered).
    pub fn pending_count(&self) -> usize {
        let sh = self.shared.lock().unwrap();
        sh.deadlines.len() + sh.gauges.iter().map(|g| g.running() + g.ready()).sum::<usize>()
    }

    /// When the loop should look again: the earliest timer, `now` for a completed operation, and
    /// `now + OP_POLL_MS` while an operation is still running.
    pub fn next_deadline_ms(&self) -> Option<u64> {
        let now = self.now_ms();
        let sh = self.shared.lock().unwrap();
        let mut next = sh.deadlines.values().copied().min();
        let mut note = |t: u64| next = Some(next.map_or(t, |n| n.min(t)));
        if sh.gauges.iter().any(|g| g.ready() > 0) {
            note(now);
        } else if sh.gauges.iter().any(|g| g.running() > 0) {
            note(now.saturating_add(OP_POLL_MS));
        }
        next
    }

    /// On a virtual clock: jump to `ms` (never backwards) and return `true`; on the real clock do nothing and
    /// return `false`. A host loop that has nothing to run calls this instead of sleeping until the next deadline,
    /// so a run on a `VirtualClock` takes no real time and its order of events is deterministic (8.4 F2).
    pub fn advance_virtual_to(&self, ms: u64) -> bool {
        match &self.clock {
            TimerClock::Virtual(vc) => {
                vc.advance_to(ms);
                true
            }
            TimerClock::Real(_) => false,
        }
    }

    pub fn has_due(&self) -> bool {
        let now = self.now_ms();
        let polled_due = self.shared.lock().unwrap().gauges.iter().any(|g| g.ready() > 0);
        polled_due || self.shared.lock().unwrap().deadlines.values().copied().min().is_some_and(|d| d <= now)
    }
}

/// Capability provider for `host:timer@1`.
pub struct TimerProvider {
    itf: Interface,
    clock: TimerClock,
    limits: TimerLimits,
    shared: Arc<Mutex<TimerShared>>,
}

impl TimerProvider {
    /// Deterministic virtual-clock timer provider (for tests / replay).
    pub fn virtual_clock(clock: VirtualClock) -> Self {
        let itf = idl::parse(idl::TIMER_IDL)
            .expect("bundled timer.idl parses")
            .remove(0);
        Self {
            itf,
            clock: TimerClock::Virtual(clock),
            limits: TimerLimits::default(),
            shared: Arc::new(Mutex::new(TimerShared::default())),
        }
    }

    /// Wall-clock monotonic timer provider (for `oxi run`).
    pub fn real_clock() -> Self {
        let itf = idl::parse(idl::TIMER_IDL)
            .expect("bundled timer.idl parses")
            .remove(0);
        Self {
            itf,
            clock: TimerClock::Real(Instant::now()),
            limits: TimerLimits::default(),
            shared: Arc::new(Mutex::new(TimerShared::default())),
        }
    }

    #[must_use]
    pub fn with_limits(mut self, limits: TimerLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn control(&self) -> TimerControl {
        TimerControl {
            clock: self.clock.clone(),
            shared: Arc::clone(&self.shared),
        }
    }
}

impl CapabilityProvider for TimerProvider {
    fn interface(&self) -> &Interface {
        &self.itf
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn Capability> {
        let cap_id = {
            let mut sh = self.shared.lock().unwrap();
            sh.next_cap_id += 1;
            sh.next_cap_id
        };
        Box::new(TimerCap {
            cap_id,
            clock: self.clock.clone(),
            limits: self.limits,
            shared: Arc::clone(&self.shared),
            ops: HandleTable::new(self.limits.max_pending_ops.max(1) * 4, ctx.seed ^ 0x71_3E),
            active_handles: Vec::new(),
            finished_ops: VecDeque::new(),
            releases: VecDeque::new(),
            next_seq: 0,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TimerState {
    Pending,
    Inflight,
}

struct TimerEntry {
    state: TimerState,
    deadline_ms: u64,
    seq: u64,
    closure: u32,
}

struct TimerCap {
    cap_id: u64,
    clock: TimerClock,
    limits: TimerLimits,
    shared: Arc<Mutex<TimerShared>>,
    ops: HandleTable<TimerEntry>,
    active_handles: Vec<u32>,
    finished_ops: VecDeque<u32>,
    releases: VecDeque<u32>,
    next_seq: u64,
}

impl Drop for TimerCap {
    fn drop(&mut self) {
        let mut sh = self.shared.lock().unwrap();
        sh.deadlines.retain(|&(cid, _), _| cid != self.cap_id);
    }
}

impl TimerCap {
    /// A `sleep_begin` that fails with the limit status: the callback closure it consumed is queued for
    /// release (bounded: a guest that keeps failing without pumping traps with `QueueFull`).
    fn refuse_begin(&mut self, closure: u32) -> Result<Option<Value>, HostError> {
        if self.releases.len() >= self.limits.max_pending_releases {
            return Err(HostError::QueueFull(format!(
                "timer: more than {} closures waiting for release",
                self.limits.max_pending_releases
            )));
        }
        self.releases.push_back(closure);
        Err(HostError::Status(STATUS_LIMIT))
    }

    fn record_finished(&mut self, handle: u32) {
        if self.finished_ops.contains(&handle) {
            return;
        }
        if self.limits.max_finished_ops == 0 {
            return;
        }
        if self.finished_ops.len() >= self.limits.max_finished_ops {
            self.finished_ops.pop_front();
        }
        self.finished_ops.push_back(handle);
    }
}

impl Capability for TimerCap {
    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        match func.name.as_str() {
            "sleep_begin" => {
                let (Some(Value::I32(ms)), Some(Value::I32(cb))) = (args.first(), args.get(1))
                else {
                    return Err(HostError::Trap("timer.sleep_begin: bad arguments".into()));
                };
                // a failed begin still owns the callback closure (abi.md 5.4): release it
                if self.active_handles.len() >= self.limits.max_pending_ops {
                    return self.refuse_begin(*cb as u32);
                }
                let delay = u64::from(*ms as u32);
                let deadline_ms = self.clock.now_ms().saturating_add(delay);
                self.next_seq += 1;
                let seq = self.next_seq;
                let entry = TimerEntry {
                    state: TimerState::Pending,
                    deadline_ms,
                    seq,
                    closure: *cb as u32,
                };
                let Some(handle) = self.ops.insert(entry) else {
                    return self.refuse_begin(*cb as u32);
                };
                self.active_handles.push(handle);
                self.shared
                    .lock()
                    .unwrap()
                    .deadlines
                    .insert((self.cap_id, handle), deadline_ms);
                Ok(Some(Value::I32(handle as i32)))
            }
            "op_cancel" => {
                let Some(Value::I32(h)) = args.first() else {
                    return Err(HostError::Trap("timer.op_cancel: bad handle argument".into()));
                };
                let handle = *h as u32;
                if self.ops.get(handle).is_some() {
                    if self.releases.len() >= self.limits.max_pending_releases {
                        return Err(HostError::QueueFull(format!(
                            "timer: more than {} closures waiting for release",
                            self.limits.max_pending_releases
                        )));
                    }
                    let entry = self.ops.remove(handle).expect("checked");
                    self.active_handles.retain(|&x| x != handle);
                    self.shared
                        .lock()
                        .unwrap()
                        .deadlines
                        .remove(&(self.cap_id, handle));
                    self.releases.push_back(entry.closure);
                    self.record_finished(handle);
                    return Ok(None);
                }
                if self.finished_ops.contains(&handle) {
                    return Ok(None);
                }
                Err(HostError::Denied)
            }
            other => Err(HostError::Trap(format!("timer: unexpected call {other}"))),
        }
    }

    fn take_events(&mut self, max: usize) -> Vec<CallbackEvent> {
        if max == 0 {
            return Vec::new();
        }
        let now = self.clock.now_ms();
        let mut due: Vec<(u64, u64, u32)> = Vec::new();
        for &h in &self.active_handles {
            if let Some(entry) = self.ops.get(h) {
                if entry.state == TimerState::Pending && entry.deadline_ms <= now {
                    due.push((entry.deadline_ms, entry.seq, h));
                }
            }
        }
        due.sort_unstable();
        due.truncate(max);

        let mut out = Vec::with_capacity(due.len());
        if !due.is_empty() {
            let mut sh = self.shared.lock().unwrap();
            for &(_, _, h) in &due {
                sh.deadlines.remove(&(self.cap_id, h));
            }
        }
        for (_, _, h) in due {
            if let Some(entry) = self.ops.get_mut(h) {
                entry.state = TimerState::Inflight;
                out.push(CallbackEvent {
                    callback: "Done".into(),
                    closure: entry.closure,
                    args: vec![Value::I32(h as i32), Value::I32(0), Value::I32(0)],
                });
            }
        }
        out
    }

    fn is_event_valid(&mut self, ev: &CallbackEvent) -> bool {
        if ev.callback != "Done" {
            return true;
        }
        let Some(Value::I32(h)) = ev.args.first() else {
            return false;
        };
        let handle = *h as u32;
        let matches = self
            .ops
            .get(handle)
            .is_some_and(|e| e.state == TimerState::Inflight && e.closure == ev.closure);
        if !matches {
            return false;
        }
        let entry = self.ops.remove(handle).expect("checked");
        self.active_handles.retain(|&x| x != handle);
        self.record_finished(handle);
        self.releases.push_back(entry.closure);
        true
    }

    fn has_external_pending(&self) -> bool {
        !self.active_handles.is_empty()
    }

    fn take_releases(&mut self, max: usize) -> Vec<u32> {
        let n = max.min(self.releases.len());
        self.releases.drain(..n).collect()
    }
}

/// Deterministically drive `rt` until all tasks and timers finish (or `max_turns`
/// elapses). Advances `clock` ONLY when all ready tasks are parked, no callbacks
/// are due at `clock.now_ms()`, and no closures wait for release.
pub fn drive_virtual_clock(
    rt: &mut crate::Runtime,
    ctrl: &TimerControl,
    clock: &VirtualClock,
    max_turns: usize,
) -> crate::Result<usize> {
    let mut turns = 0usize;
    loop {
        if turns >= max_turns {
            return Err(crate::Error::Limit(format!(
                "virtual clock exceeded {max_turns} turns"
            )));
        }
        let now = clock.now_ms();
        let stats = rt.pump()?;
        let next_tick = rt.tick(i64::try_from(now).unwrap_or(i64::MAX))?;
        turns += 1;

        let tick_ready_now = next_tick >= 0 && (next_tick as u64) <= now;
        if stats.released > 0 || stats.delivered > 0 || tick_ready_now || ctrl.has_due() {
            continue;
        }

        let timer_next = ctrl.next_deadline_ms();
        let tick_next = if next_tick >= 0 {
            Some(next_tick as u64)
        } else {
            None
        };
        let next_wakeup = match (timer_next, tick_next) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        match next_wakeup {
            None => return Ok(turns),
            Some(ms) => clock.advance_to(ms),
        }
    }
}
