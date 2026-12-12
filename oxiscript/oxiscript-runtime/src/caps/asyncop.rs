//! Bookkeeping shared by every awaitable host operation (stage 8.4a step A4, spec AS-21, AS-22, AS-53).
//!
//! An `async fn name(..)` of an IDL interface is, at the ABI, `name_begin(.., cb: Done) -> result<Op>`,
//! `op_cancel(op)` and, for a `str`/`bytes` result, `name_take(op)`. A capability that implements them
//! owns one [`Ops`] table and follows this life cycle for each operation:
//!
//! ```text
//! begin  -> Running --complete--> Ready --take_events--> Inflight --is_event_valid--> gone
//!             |                     |                      |                      \-> Completed (str/bytes result,
//!             +---------------------+----- op_cancel ------+                           kept until op_cancel)
//!                          (closure queued for release, nothing is ever delivered)
//! ```
//!
//! * **Exactly once or never** (AS-22): the `Done` event of an operation is produced once
//!   ([`Ops::ready_events`] moves it to `Inflight`) and delivered once ([`Ops::commit`], called from
//!   `Capability::is_event_valid`, answers `false` for a handle that is not `Inflight` with the same
//!   closure). A completion that races a cancel is dropped: the cancel removed the slot, so the late
//!   event fails the check, and the closure was queued for release once by the cancel.
//! * **Reference balance** (abi.md 5.4): the closure passed to `name_begin` is owned by the host from
//!   the call on, also when the call fails. [`Ops::refuse`] queues it for release before an error is
//!   returned; a successful operation releases it at delivery or at cancel, never twice.
//! * **Generational handles**: operation ids come from a [`HandleTable`], so a stale or forged id is
//!   `Denied`, and a cancel of an operation that already finished is an idempotent success
//!   (`finished` remembers the last handles).
//! * **Not between turns only**: nothing here delivers anything; `Runtime::pump` polls
//!   `take_events`, so a completion is never delivered inside the begin call (no "Zalgo").
//! * **Pulled results**: a `str`/`bytes` result stays in the slot (`Completed`) after delivery. The
//!   pull call ([`Ops::payload`]) does not consume it, because the out-buffer protocol may repeat it
//!   (abi.md 5.2); `op_cancel` ([`Ops::cancel`]) releases it.

use crate::capability::{CallbackEvent, HostError, Value};
use crate::handle::HandleTable;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// How many operations of a capability are in flight, readable from the thread that drives the
/// runtime (`oxi run` keeps pumping while `running() > 0`, and pumps at once when `ready() > 0`).
#[derive(Debug, Default)]
pub struct OpGauge {
    running: AtomicUsize,
    ready: AtomicUsize,
}

impl OpGauge {
    /// Operations that started and have not completed.
    pub fn running(&self) -> usize {
        self.running.load(Ordering::SeqCst)
    }

    /// Operations that completed and whose `Done` event has not been produced yet.
    pub fn ready(&self) -> usize {
        self.ready.load(Ordering::SeqCst)
    }
}

/// Bounds of one [`Ops`] table.
#[derive(Clone, Copy, Debug)]
pub struct OpLimits {
    /// Live operations (running, ready, in flight or holding a pulled result).
    pub max_ops: usize,
    /// Closures waiting for `oxi_release` (the queue is bounded; over it the instance traps).
    pub max_pending_releases: usize,
    /// Finished handles remembered so a late `op_cancel` stays a no-op.
    pub max_finished: usize,
}

impl Default for OpLimits {
    fn default() -> Self {
        OpLimits { max_ops: 64, max_pending_releases: 1024, max_finished: 1024 }
    }
}

/// How an operation ended: what the `Done` callback carries.
#[derive(Clone, Debug, PartialEq)]
pub struct OpResult {
    /// 0 = success, otherwise a host status (`>= 16`).
    pub status: i32,
    /// The scalar result, a handle, or the length of `payload`; 0 on failure.
    pub value: i32,
    /// A `str`/`bytes` result, pulled later with the interface's `*_take`.
    pub payload: Option<Value>,
}

impl OpResult {
    pub fn ok(value: i32) -> OpResult {
        OpResult { status: 0, value, payload: None }
    }

    pub fn err(status: i32) -> OpResult {
        OpResult { status, value: 0, payload: None }
    }

    /// A `str`/`bytes` result: `value` is its length.
    pub fn with_payload(payload: Value) -> OpResult {
        let len = match &payload {
            Value::Str(s) => s.len(),
            Value::Bytes(b) => b.len(),
            _ => 0,
        };
        OpResult { status: 0, value: i32::try_from(len).unwrap_or(i32::MAX), payload: Some(payload) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Running,
    Ready,
    Inflight,
    /// Delivered; holds a pulled result until `op_cancel`.
    Completed,
}

struct Slot<M> {
    meta: M,
    closure: u32,
    phase: Phase,
    result: Option<OpResult>,
}

/// The operations of one capability. `M` is whatever the capability needs to remember about one
/// operation (the connection it works on, the state of a poll, a worker's result cell).
pub struct Ops<M> {
    table: HandleTable<Slot<M>>,
    /// Live handles in creation order (the delivery order of simultaneous completions).
    order: Vec<u32>,
    releases: VecDeque<u32>,
    finished: VecDeque<u32>,
    limits: OpLimits,
    limit_status: i32,
    gauge: Arc<OpGauge>,
}

impl<M> Ops<M> {
    /// `limit_status` is the host status answered when the table is full (the capability's own "limit").
    pub fn new(limits: OpLimits, limit_status: i32, seed: u64) -> Self {
        Ops {
            table: HandleTable::new(limits.max_ops.max(1), seed),
            order: Vec::new(),
            releases: VecDeque::new(),
            finished: VecDeque::new(),
            limits,
            limit_status,
            gauge: Arc::new(OpGauge::default()),
        }
    }

    /// The gauge to hand to `TimerControl::watch` (shared by every instance of the provider).
    pub fn gauge(&self) -> Arc<OpGauge> {
        Arc::clone(&self.gauge)
    }

    /// Replaces the gauge (a provider gives all its instances one gauge). Only before any operation.
    pub fn set_gauge(&mut self, g: Arc<OpGauge>) {
        debug_assert!(self.table.is_empty());
        self.gauge = g;
    }

    /// Live operations.
    pub fn len(&self) -> usize {
        self.table.len()
    }

    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }

    /// Queues `closure` for release and returns `err`: the way out of a `name_begin` that fails. The
    /// closure was consumed by the call, so the host owns a reference even when nothing started.
    pub fn refuse<T>(&mut self, closure: u32, err: HostError) -> Result<T, HostError> {
        self.release(closure)?;
        Err(err)
    }

    /// [`Ops::refuse`] with the capability's "limit" status.
    pub fn refuse_limit<T>(&mut self, closure: u32) -> Result<T, HostError> {
        let s = self.limit_status;
        self.refuse(closure, HostError::Status(s))
    }

    fn release(&mut self, closure: u32) -> Result<(), HostError> {
        if self.releases.len() >= self.limits.max_pending_releases {
            return Err(HostError::QueueFull(format!("more than {} closures waiting for release", self.limits.max_pending_releases)));
        }
        self.releases.push_back(closure);
        Ok(())
    }

    /// Whether `begin` would accept one more operation. Checked BEFORE any side effect or budget charge
    /// (a write, a launched child, a counted connection), so a refused begin has changed nothing.
    pub fn has_room(&self) -> bool {
        self.table.len() < self.limits.max_ops && self.releases.len() < self.limits.max_pending_releases
    }

    /// Starts an operation: the new handle. A full table is the capability's limit status (and the
    /// closure is released).
    pub fn begin(&mut self, closure: u32, meta: M) -> Result<u32, HostError> {
        if self.table.len() >= self.limits.max_ops || self.releases.len() >= self.limits.max_pending_releases {
            return self.refuse_limit(closure);
        }
        let Some(h) = self.table.insert(Slot { meta, closure, phase: Phase::Running, result: None }) else {
            return self.refuse_limit(closure);
        };
        self.order.push(h);
        self.gauge.running.fetch_add(1, Ordering::SeqCst);
        Ok(h)
    }

    /// An operation that is already complete when it starts (its work was done inside the begin call):
    /// the result is delivered at the next pump, never inside this call.
    pub fn begin_done(&mut self, closure: u32, meta: M, result: OpResult) -> Result<u32, HostError> {
        let h = self.begin(closure, meta)?;
        self.complete(h, result);
        Ok(h)
    }

    pub fn meta(&self, h: u32) -> Option<&M> {
        self.table.get(h).map(|s| &s.meta)
    }

    pub fn meta_mut(&mut self, h: u32) -> Option<&mut M> {
        self.table.get_mut(h).map(|s| &mut s.meta)
    }

    /// Handles of the operations that have not completed, in creation order.
    pub fn running_handles(&self) -> Vec<u32> {
        self.order.iter().copied().filter(|h| self.table.get(*h).is_some_and(|s| s.phase == Phase::Running)).collect()
    }

    /// All live handles with their metadata, in creation order (any phase).
    pub fn iter_meta(&self) -> impl Iterator<Item = (u32, &M)> + '_ {
        self.order.iter().filter_map(|h| self.table.get(*h).map(|s| (*h, &s.meta)))
    }

    /// Whether some operation has not been delivered yet: running, completed and waiting for its `Done`,
    /// or with its `Done` in flight. A capability reports this as `has_external_pending`, so a network
    /// (`oxi run` with isolates) neither finishes an isolate that waits for an `accept` or a child process
    /// nor reports a deadlock for it (AS-80). An operation that only holds a result until `op_cancel` does not count.
    pub fn undelivered(&self) -> bool {
        self.order.iter().any(|h| self.table.get(*h).is_some_and(|s| s.phase != Phase::Completed))
    }

    /// Whether `h` is running (started and not completed).
    pub fn is_running(&self, h: u32) -> bool {
        self.table.get(h).is_some_and(|s| s.phase == Phase::Running)
    }

    /// A running operation ends with `result`. A second completion (or one for a cancelled or unknown
    /// handle) changes nothing and answers `false`.
    pub fn complete(&mut self, h: u32, result: OpResult) -> bool {
        let Some(s) = self.table.get_mut(h) else { return false };
        if s.phase != Phase::Running {
            return false;
        }
        s.phase = Phase::Ready;
        s.result = Some(result);
        self.gauge.running.fetch_sub(1, Ordering::SeqCst);
        self.gauge.ready.fetch_add(1, Ordering::SeqCst);
        true
    }

    /// Up to `max` `Done` events for the completed operations, oldest first; each moves to `Inflight`.
    pub fn ready_events(&mut self, max: usize) -> Vec<CallbackEvent> {
        let mut out = Vec::new();
        for &h in &self.order {
            if out.len() >= max {
                break;
            }
            let Some(s) = self.table.get_mut(h) else { continue };
            if s.phase != Phase::Ready {
                continue;
            }
            let r = s.result.as_ref().expect("a ready operation has a result");
            out.push(CallbackEvent {
                callback: crate::caps::asyncop::DONE.into(),
                closure: s.closure,
                args: vec![Value::I32(h as i32), Value::I32(r.status), Value::I32(r.value)],
            });
            s.phase = Phase::Inflight;
            self.gauge.ready.fetch_sub(1, Ordering::SeqCst);
        }
        out
    }

    /// `Capability::is_event_valid` for a `Done` event: true exactly once per operation, and only while
    /// the operation was not cancelled in between. Queues the closure for release.
    pub fn commit(&mut self, ev: &CallbackEvent) -> bool {
        if ev.callback != DONE {
            return true;
        }
        let Some(Value::I32(h)) = ev.args.first() else { return false };
        let h = *h as u32;
        let fits = self.table.get(h).is_some_and(|s| s.phase == Phase::Inflight && s.closure == ev.closure);
        if !fits {
            return false;
        }
        self.releases.push_back(ev.closure);
        let keep = self.table.get(h).is_some_and(|s| s.result.as_ref().is_some_and(|r| r.payload.is_some()));
        if keep {
            self.table.get_mut(h).expect("checked").phase = Phase::Completed;
        } else {
            self.table.remove(h);
            self.order.retain(|x| *x != h);
            self.remember(h);
        }
        true
    }

    /// `op_cancel(h)`: abandons a running, ready or in-flight operation (its closure is queued for
    /// release, nothing is delivered) or releases the unread result of a finished one. `Ok(Some(meta))`
    /// hands the metadata of an abandoned operation back so the capability can undo what it reserved
    /// (a connection slot, a worker) and stop the OS work; `Ok(None)` is the idempotent no-op (a handle
    /// that finished or was cancelled before). Anything else is `Denied`.
    pub fn cancel(&mut self, h: u32) -> Result<Option<M>, HostError> {
        let Some(s) = self.table.get(h) else {
            return if self.finished.contains(&h) { Ok(None) } else { Err(HostError::Denied) };
        };
        let (phase, closure) = (s.phase, s.closure);
        if phase != Phase::Completed {
            // (unbounded here on purpose: one closure per live operation, and `begin` refuses while the
            // queue is full, so the queue is bounded by `max_pending_releases + max_ops`)
            self.releases.push_back(closure);
        }
        let slot = self.table.remove(h).expect("checked");
        self.order.retain(|x| *x != h);
        self.remember(h);
        match phase {
            Phase::Running => {
                self.gauge.running.fetch_sub(1, Ordering::SeqCst);
            }
            Phase::Ready => {
                self.gauge.ready.fetch_sub(1, Ordering::SeqCst);
            }
            Phase::Inflight | Phase::Completed => {}
        }
        Ok((phase != Phase::Completed).then_some(slot.meta))
    }

    /// The pulled result of a delivered operation (repeatable until `op_cancel`). `Denied` for an
    /// operation that has not been delivered (or has no pulled result) and for a forged handle.
    pub fn payload(&self, h: u32) -> Result<&Value, HostError> {
        self.table
            .get(h)
            .filter(|s| s.phase == Phase::Completed)
            .and_then(|s| s.result.as_ref())
            .and_then(|r| r.payload.as_ref())
            .ok_or(HostError::Denied)
    }

    fn remember(&mut self, h: u32) {
        if self.limits.max_finished == 0 || self.finished.contains(&h) {
            return;
        }
        if self.finished.len() >= self.limits.max_finished {
            self.finished.pop_front();
        }
        self.finished.push_back(h);
    }

    /// At most `max` closures for `oxi_release`.
    pub fn take_releases(&mut self, max: usize) -> Vec<u32> {
        let n = max.min(self.releases.len());
        self.releases.drain(..n).collect()
    }

    /// Closures waiting for release (tests).
    pub fn pending_releases(&self) -> usize {
        self.releases.len()
    }
}

impl<M> Drop for Ops<M> {
    fn drop(&mut self) {
        // an instance that ends with operations in flight must not leave the host loop waiting for them
        for &h in &self.order {
            match self.table.get(h).map(|s| s.phase) {
                Some(Phase::Running) => {
                    self.gauge.running.fetch_sub(1, Ordering::SeqCst);
                }
                Some(Phase::Ready) => {
                    self.gauge.ready.fetch_sub(1, Ordering::SeqCst);
                }
                _ => {}
            }
        }
    }
}

/// Name of the completion callback (`callback Done(op, status, value)`).
pub const DONE: &str = "Done";
