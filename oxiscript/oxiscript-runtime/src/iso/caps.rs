//! The capabilities of the isolate layer: `host:tx@1`, `host:rx@1`, `host:iso@1`, and the denied stub
//! that stands in for a capability an isolate was not given.
//!
//! A `Tx`/`Rx` capability instance IS one channel end (spec 13.4): the provider is built for one
//! isolate with the ends that were moved into it. Version one binds at most one sending and one
//! receiving end per isolate (`start_begin` moves one, `start2_begin` two); the cap table below is
//! already a table so a later `end` selector only has to widen the IDL.

use super::choice::{ChoiceKind, TRY_SEND_BUSY, TRY_SEND_CLOSED, TRY_SEND_OK};
use super::network::IsolateError;
use super::state::*;
use crate::capability::{CallbackEvent, Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use crate::handle::HandleTable;
use oxiscript_abi::idl::{self, IdlFn, Interface};
use std::collections::VecDeque;
use std::sync::Arc;

/// Bounded memory of finished handles so a repeated `op_cancel` stays an idempotent no-op (AS-22).
const MAX_FINISHED: usize = 256;

fn parse_bundled(src: &str) -> Interface {
    idl::parse(src).expect("bundled idl parses").remove(0)
}

fn bad(call: &str) -> HostError {
    HostError::Trap(format!("{call}: bad arguments"))
}

fn arg_i32(args: &[Value], i: usize, call: &str) -> Result<i32, HostError> {
    match args.get(i) {
        Some(Value::I32(v)) => Ok(*v),
        _ => Err(bad(call)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpState {
    /// Waiting for the channel.
    Pending,
    /// The event was handed to the runtime; waiting for delivery.
    Inflight,
    /// Delivered (receive only): the item waits for `take`.
    Delivered,
}

struct Op {
    state: OpState,
    closure: u32,
}

/// Handle bookkeeping shared by `Tx` and `Rx`.
struct Ops {
    table: HandleTable<Op>,
    live: usize,
    max: usize,
    releases: VecDeque<u32>,
    finished: VecDeque<u32>,
}

impl Ops {
    fn new(max: usize, seed: u64) -> Ops {
        Ops {
            table: HandleTable::new(max.max(1) * 2, seed),
            live: 0,
            max,
            releases: VecDeque::new(),
            finished: VecDeque::new(),
        }
    }

    fn insert(&mut self, closure: u32) -> Option<u32> {
        if self.live >= self.max {
            return None;
        }
        let h = self.table.insert(Op { state: OpState::Pending, closure })?;
        self.live += 1;
        Some(h)
    }

    /// Remove an op and queue its closure for `oxi_release`.
    fn retire(&mut self, h: u32) -> bool {
        let Some(op) = self.table.remove(h) else { return false };
        self.live -= 1;
        self.releases.push_back(op.closure);
        if self.finished.len() >= MAX_FINISHED {
            self.finished.pop_front();
        }
        self.finished.push_back(h);
        true
    }

    fn take_releases(&mut self, max: usize) -> Vec<u32> {
        let n = max.min(self.releases.len());
        self.releases.drain(..n).collect()
    }
}

fn done_event(closure: u32, c: Completion) -> CallbackEvent {
    CallbackEvent {
        callback: "Done".into(),
        closure,
        args: vec![Value::I32(c.op as i32), Value::I32(c.status), Value::I32(c.value)],
    }
}

// ---------------------------------------------------------------------------------------------- Tx

pub(crate) struct TxProvider {
    itf: Interface,
    shared: Arc<NetShared>,
    owner: IsoPath,
    chan: Option<usize>,
}

impl TxProvider {
    pub fn new(shared: Arc<NetShared>, owner: IsoPath, chan: Option<usize>) -> TxProvider {
        TxProvider { itf: parse_bundled(idl::TX_IDL), shared, owner, chan }
    }
}

impl CapabilityProvider for TxProvider {
    fn interface(&self) -> &Interface {
        &self.itf
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn Capability> {
        Box::new(TxCap {
            shared: Arc::clone(&self.shared),
            owner: self.owner.clone(),
            chan: self.chan,
            ops: Ops::new(self.shared.cfg.max_pending_ops, ctx.seed ^ 0x7478),
        })
    }
}

struct TxCap {
    shared: Arc<NetShared>,
    owner: IsoPath,
    chan: Option<usize>,
    ops: Ops,
}

impl Drop for TxCap {
    /// Dropping a sender closes the stream (AS-73). Also when the isolate traps or is cancelled.
    fn drop(&mut self) {
        if let Some(c) = self.chan {
            let mut st = self.shared.lock();
            // An isolate that stopped (trap, limit, cancel) did not `close`: its receiver is told.
            let failed = st.isolates.iter().any(|m| m.path == self.owner && m.failed);
            let ch = &mut st.channels[c];
            ch.tx_closed = true;
            ch.tx_failed |= failed;
            ch.settle();
            drop(st);
            self.shared.bump();
        }
    }
}

impl Capability for TxCap {
    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        let Some(c) = self.chan else {
            return Err(HostError::Denied);
        };
        match func.name.as_str() {
            "send_begin" => {
                let Some(Value::Bytes(data)) = args.first() else { return Err(bad("tx.send_begin")) };
                let cb = arg_i32(args, 1, "tx.send_begin")? as u32;
                let mut st = self.shared.lock();
                let ch = &mut st.channels[c];
                if ch.tx_closed || ch.rx_gone {
                    return Err(HostError::Status(TX_CLOSED));
                }
                if ch.declared.is_some_and(|k| ch.accepted() >= k) {
                    return Err(HostError::Status(TX_OVERFLOW));
                }
                if ch.bytes.saturating_add(data.len()) > self.shared.cfg.max_channel_bytes {
                    return Err(HostError::Status(TX_LIMIT));
                }
                let Some(op) = self.ops.insert(cb) else {
                    return Err(HostError::Status(TX_LIMIT));
                };
                ch.pending_sends.push_back(PendingSend { op, data: data.clone() });
                ch.settle();
                drop(st);
                self.shared.bump();
                Ok(Some(Value::I32(op as i32)))
            }
            "try_send" => {
                let Some(Value::Bytes(data)) = args.first() else { return Err(bad("tx.try_send")) };
                let iso = self.owner.to_string();
                let mut st = self.shared.lock();
                {
                    // Sending beyond the declared length is a program error, not a choice.
                    let ch = &st.channels[c];
                    if !(ch.tx_closed || ch.rx_gone) && ch.declared.is_some_and(|k| ch.accepted() >= k) {
                        return Err(HostError::Status(TX_OVERFLOW));
                    }
                }
                let forced = st.choice.forced(&iso, ChoiceKind::TrySend);
                let ch = &st.channels[c];
                // What would happen now.
                let natural = if ch.tx_closed || ch.rx_gone {
                    TRY_SEND_CLOSED
                } else if ch.has_room() && ch.bytes.saturating_add(data.len()) <= self.shared.cfg.max_channel_bytes {
                    TRY_SEND_OK
                } else {
                    TRY_SEND_BUSY
                };
                let chosen = match forced {
                    // A forced `busy` or `closed` is always honourable by refusing; a forced `ok`
                    // only if there is room, otherwise the replay diverged and the real outcome wins.
                    Some(f) if f == TRY_SEND_OK && natural != TRY_SEND_OK => {
                        st.choice.divergence(format!(
                            "replay divergence: isolate {iso} chose `ok` for try_send in the recorded run but the channel is not writable now"
                        ));
                        natural
                    }
                    Some(f) => f,
                    None => natural,
                };
                st.choice.record(&iso, ChoiceKind::TrySend, 0, chosen);
                match chosen {
                    TRY_SEND_OK => {
                        let ch = &mut st.channels[c];
                        ch.enqueue(data.clone());
                        ch.settle();
                        drop(st);
                        self.shared.bump();
                        Ok(None)
                    }
                    TRY_SEND_BUSY => Err(HostError::Status(TX_BUSY)),
                    _ => Err(HostError::Status(TX_CLOSED)),
                }
            }
            "close" => {
                let mut st = self.shared.lock();
                let ch = &mut st.channels[c];
                ch.tx_closed = true;
                ch.settle();
                drop(st);
                self.shared.bump();
                Ok(None)
            }
            "op_cancel" => {
                let h = arg_i32(args, 0, "tx.op_cancel")? as u32;
                if self.ops.table.get(h).is_some() {
                    let mut st = self.shared.lock();
                    let ch = &mut st.channels[c];
                    // A send still waiting for room is withdrawn; one already queued stays queued
                    // (the item was accepted; only its completion is dropped).
                    ch.pending_sends.retain(|p| p.op != h);
                    ch.ready_tx.retain(|r| r.op != h);
                    ch.settle();
                    drop(st);
                    self.ops.retire(h);
                    self.shared.bump();
                    return Ok(None);
                }
                if self.ops.finished.contains(&h) {
                    return Ok(None);
                }
                Err(HostError::Denied)
            }
            other => Err(HostError::Trap(format!("tx: unexpected call {other}"))),
        }
    }

    fn take_events(&mut self, max: usize) -> Vec<CallbackEvent> {
        let Some(c) = self.chan else { return Vec::new() };
        let mut out = Vec::new();
        let mut st = self.shared.lock();
        let ch = &mut st.channels[c];
        while out.len() < max {
            let Some(done) = ch.ready_tx.pop_front() else { break };
            if let Some(op) = self.ops.table.get_mut(done.op) {
                op.state = OpState::Inflight;
                out.push(done_event(op.closure, done));
            }
        }
        out
    }

    fn is_event_valid(&mut self, ev: &CallbackEvent) -> bool {
        let Some(Value::I32(h)) = ev.args.first() else { return false };
        let h = *h as u32;
        if self.ops.table.get(h).is_some_and(|o| o.state == OpState::Inflight && o.closure == ev.closure) {
            self.ops.retire(h);
            return true;
        }
        false
    }

    fn take_releases(&mut self, max: usize) -> Vec<u32> {
        self.ops.take_releases(max)
    }

    fn has_network_pending(&self) -> bool {
        self.ops.live > 0
    }
}

// ---------------------------------------------------------------------------------------------- Rx

pub(crate) struct RxProvider {
    itf: Interface,
    shared: Arc<NetShared>,
    chan: Option<usize>,
}

impl RxProvider {
    pub fn new(shared: Arc<NetShared>, chan: Option<usize>) -> RxProvider {
        RxProvider { itf: parse_bundled(idl::RX_IDL), shared, chan }
    }
}

impl CapabilityProvider for RxProvider {
    fn interface(&self) -> &Interface {
        &self.itf
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn Capability> {
        Box::new(RxCap {
            shared: Arc::clone(&self.shared),
            chan: self.chan,
            ops: Ops::new(self.shared.cfg.max_pending_ops, ctx.seed ^ 0x7278),
            taken: VecDeque::new(),
            ended: VecDeque::new(),
        })
    }
}

/// Items `recv_take` handed out stay available this long for the out-buffer retry (the call is repeated
/// with a bigger buffer when the first one was too small, abi.md out-buffer protocol); the two calls are
/// back to back in the guest, so a handful is plenty and the memory is bounded by this many payloads.
const RETRY_ITEMS: usize = 4;
/// Receives that ended the stream (no item) remembered so `recv_take` can answer End.
const ENDED_OPS: usize = 256;

struct RxCap {
    shared: Arc<NetShared>,
    chan: Option<usize>,
    ops: Ops,
    /// The last items given out by `recv_take`, for the retry.
    taken: VecDeque<(u32, Vec<u8>)>,
    /// Handles of receives that completed with end of stream, error or no item.
    ended: VecDeque<u32>,
}

impl Drop for RxCap {
    /// Dropping a receiver: waiting and later senders get `Closed`; queued items are discarded.
    fn drop(&mut self) {
        if let Some(c) = self.chan {
            let mut st = self.shared.lock();
            let ch = &mut st.channels[c];
            ch.rx_gone = true;
            ch.queue.clear();
            ch.settle();
            drop(st);
            self.shared.bump();
        }
    }
}

impl Capability for RxCap {
    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        let Some(c) = self.chan else {
            return Err(HostError::Denied);
        };
        match func.name.as_str() {
            "recv_begin" => {
                let cb = arg_i32(args, 0, "rx.recv_begin")? as u32;
                let Some(op) = self.ops.insert(cb) else {
                    return Err(HostError::Status(RX_LIMIT));
                };
                let mut st = self.shared.lock();
                let ch = &mut st.channels[c];
                ch.pending_recvs.push_back(op);
                ch.settle();
                drop(st);
                self.shared.bump();
                Ok(Some(Value::I32(op as i32)))
            }
            "take" | "recv_take" => {
                let h = arg_i32(args, 0, "rx.take")? as u32;
                let Some(op) = self.ops.table.get(h) else {
                    // `recv_take` of a receive that ended the stream (`Done` value -1): the op was
                    // retired at delivery, there is no item; say so instead of `Denied` so that
                    // `await rx.recv_async()` ends a consumer loop cleanly.
                    if func.name == "recv_take" {
                        // the out-buffer retry of an item that was just taken (the first buffer was too small)
                        if let Some((_, d)) = self.taken.iter().find(|(k, _)| *k == h) {
                            return Ok(Some(Value::Bytes(d.clone())));
                        }
                        if self.ended.contains(&h) {
                            return Err(HostError::Status(RX_END));
                        }
                    }
                    return Err(HostError::Denied);
                };
                if op.state != OpState::Delivered {
                    return Err(HostError::Status(RX_NOT_READY));
                }
                let mut st = self.shared.lock();
                let data = st.channels[c].stash.remove(&h);
                st.channels[c].settle();
                drop(st);
                self.ops.retire(h);
                match data {
                    Some(d) => {
                        if func.name == "recv_take" {
                            if self.taken.len() >= RETRY_ITEMS {
                                self.taken.pop_front();
                            }
                            self.taken.push_back((h, d.clone()));
                        }
                        Ok(Some(Value::Bytes(d)))
                    }
                    // End of stream or truncation: there is no item to take.
                    None => Err(HostError::Status(RX_NOT_READY)),
                }
            }
            "op_cancel" => {
                let h = arg_i32(args, 0, "rx.op_cancel")? as u32;
                if self.ops.table.get(h).is_some() {
                    let mut st = self.shared.lock();
                    let ch = &mut st.channels[c];
                    ch.pending_recvs.retain(|&p| p != h);
                    ch.ready_rx.retain(|r| r.op != h);
                    // An item matched to this receive but never taken goes back to the FRONT of the
                    // queue: a cancelled receive must not lose data (Kahn). The queue may then hold one
                    // item more than its capacity until the receiver reads.
                    if let Some(d) = ch.stash.remove(&h) {
                        ch.queue.push_front(d);
                        ch.received -= 1;
                    }
                    ch.settle();
                    drop(st);
                    self.ops.retire(h);
                    self.shared.bump();
                    return Ok(None);
                }
                if self.ops.finished.contains(&h) {
                    return Ok(None);
                }
                Err(HostError::Denied)
            }
            other => Err(HostError::Trap(format!("rx: unexpected call {other}"))),
        }
    }

    fn take_events(&mut self, max: usize) -> Vec<CallbackEvent> {
        let Some(c) = self.chan else { return Vec::new() };
        let mut out = Vec::new();
        let mut st = self.shared.lock();
        let ch = &mut st.channels[c];
        while out.len() < max {
            let Some(done) = ch.ready_rx.pop_front() else { break };
            if let Some(op) = self.ops.table.get_mut(done.op) {
                op.state = OpState::Inflight;
                out.push(done_event(op.closure, done));
            }
        }
        out
    }

    fn is_event_valid(&mut self, ev: &CallbackEvent) -> bool {
        let Some(Value::I32(h)) = ev.args.first() else { return false };
        let h = *h as u32;
        let has_item = self.chan.is_some_and(|c| self.shared.lock().channels[c].stash.contains_key(&h));
        let Some(op) = self.ops.table.get_mut(h) else { return false };
        if op.state != OpState::Inflight || op.closure != ev.closure {
            return false;
        }
        if has_item {
            // The op stays until `take` (or a cancel); only its closure is released after delivery.
            op.state = OpState::Delivered;
            let cl = op.closure;
            self.ops.releases.push_back(cl);
            // The closure was released: forget it so a later retire does not release twice.
            op.closure = u32::MAX;
        } else {
            self.ops.retire(h);
            if self.ended.len() >= ENDED_OPS {
                self.ended.pop_front();
            }
            self.ended.push_back(h);
        }
        true
    }

    fn take_releases(&mut self, max: usize) -> Vec<u32> {
        // `retire` of a delivered op must not release its already released closure.
        let mut v = self.ops.take_releases(max);
        v.retain(|&c| c != u32::MAX);
        v
    }

    fn has_network_pending(&self) -> bool {
        self.ops.live > 0
    }
}

// --------------------------------------------------------------------------------------------- Iso

pub(crate) struct IsoProvider {
    itf: Interface,
    shared: Arc<NetShared>,
    owner: usize,
}

impl IsoProvider {
    pub fn new(shared: Arc<NetShared>, owner_meta: usize) -> IsoProvider {
        IsoProvider { itf: parse_bundled(idl::ISO_IDL), shared, owner: owner_meta }
    }
}

impl CapabilityProvider for IsoProvider {
    fn interface(&self) -> &Interface {
        &self.itf
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn Capability> {
        Box::new(IsoCap {
            shared: Arc::clone(&self.shared),
            owner: self.owner,
            chans: HandleTable::new(self.shared.cfg.max_channels.min(1024), ctx.seed ^ 0x6973),
            ops: HandleTable::new(self.shared.cfg.max_pending_ops.max(1) * 2, ctx.seed ^ 0x6f70),
            order: Vec::new(),
            releases: VecDeque::new(),
            finished: VecDeque::new(),
            failures: VecDeque::new(),
            retained: VecDeque::new(),
        })
    }
}

struct ChanEntry {
    chan: usize,
    tx_moved: bool,
    rx_moved: bool,
}

struct ChildOp {
    meta: usize,
    closure: u32,
    inflight: bool,
    /// Started with `start_supervised*`: a failure is reported with a pullable report.
    supervised: bool,
    /// The child's number under this parent (`0.N`): assigned by the parent's own sequential code, so it does
    /// not depend on the schedule. It is the id of a failure report.
    ordinal: u32,
}

/// Failure reports a supervising isolate may pull (`failure_isolate`, `failure_report`) are kept for
/// this many failures; older ones answer `Denied`.
const MAX_FAILURES: usize = 64;
/// Hard cap on the isolate records of one network: the live isolates, the finished ones that are retained
/// (`NetLimits::retain_finished`) and the finished ones that cannot be dropped (they started children themselves). A server
/// that starts one isolate per connection for ever stays far below it, because finished leaf isolates are dropped.
const MAX_ISOLATE_RECORDS: usize = 100_000;
/// Failure ids are the child's number under its parent, kept to 20 bits (`value` of the completion is an
/// `i32`; the id used to share the status with the reason, which it no longer does).
const FAILURE_ID_MASK: u32 = 0xF_FFFF;

struct FailureRecord {
    id: u32,
    isolate: String,
    name: String,
    /// The engine's message, first line ("" if none).
    message: String,
    /// One line naming the isolate, the reason and the message.
    report: String,
    /// Where the choice log of the run is saved (Q4), if the embedder said so.
    log: Option<String>,
}

struct IsoCap {
    shared: Arc<NetShared>,
    owner: usize,
    chans: HandleTable<ChanEntry>,
    ops: HandleTable<ChildOp>,
    /// Pending start ops in start order (canonical delivery order).
    order: Vec<u32>,
    releases: VecDeque<u32>,
    finished: VecDeque<u32>,
    failures: VecDeque<FailureRecord>,
    /// Finished leaf children whose end this isolate took, oldest first: the next records to drop.
    retained: VecDeque<usize>,
}

impl IsoCap {
    /// The parent has taken the end of the isolate `meta`: it is a candidate for dropping. A finished isolate that
    /// started no child keeps its record for the next `retain_finished` ends (reports, `Outcome::isolates`), then
    /// it is folded into the counters of `Outcome::pruned`; this is what keeps a server's table and the walks over it
    /// from growing with its age. An isolate with children keeps its record (its children's paths hang off it).
    fn retain_finished(&mut self, meta: usize) {
        let mut st = self.shared.lock();
        let Some(m) = st.isolates.get(meta) else { return };
        if !matches!(m.state, IsoState::Done { .. }) || m.children != 0 {
            return;
        }
        // the window is per parent, in the parent's own (sequential) order of taking ends: which records survive
        // does not depend on how the turns of different parents were spread over threads
        self.retained.push_back(meta);
        while self.retained.len() > self.shared.cfg.retain_finished {
            let Some(old) = self.retained.pop_front() else { break };
            if let Some(m) = st.isolates.remove(old) {
                st.pruned.isolates += 1;
                if let IsoState::Done { status, .. } = m.state {
                    match IsolateError::from_status(status) {
                        Some(IsolateError::Cancelled) => st.pruned.cancelled += 1,
                        Some(_) => st.pruned.failed += 1,
                        None => {}
                    }
                }
            }
        }
    }

    fn make_channel(&mut self, capacity: i32, declared: Option<i32>) -> Result<Option<Value>, HostError> {
        let cfg = &self.shared.cfg;
        if capacity < 1 || capacity as usize > cfg.max_capacity {
            return Err(HostError::Status(ISO_LIMIT));
        }
        if declared.is_some_and(|k| k < 0) {
            return Err(HostError::Status(ISO_LIMIT));
        }
        let mut st = self.shared.lock();
        if st.channels.len() >= cfg.max_channels {
            return Err(HostError::Status(ISO_LIMIT));
        }
        let (path, ord) = {
            let m = &mut st.isolates[self.owner];
            let o = m.channels_made;
            m.channels_made += 1;
            (m.path.clone(), o)
        };
        let idx = st.channels.len();
        st.channels.push(Channel::new(format!("{path}:{ord}"), capacity as usize, declared.map(|k| k as u64), &path));
        drop(st);
        let Some(h) = self.chans.insert(ChanEntry { chan: idx, tx_moved: false, rx_moved: false }) else {
            return Err(HostError::Status(ISO_LIMIT));
        };
        self.shared.bump();
        Ok(Some(Value::I32(h as i32)))
    }

    /// Validate and move the given ends, then queue the spawn. Everything is checked before anything
    /// is changed, so a refused start leaves the parent's ends where they were.
    fn start(&mut self, entry: i32, moves: &[(i32, i32)], arg: i32, cb: u32, supervised: bool, moved: Option<i32>) -> Result<Option<Value>, HostError> {
        if entry < 0 || entry as usize >= self.shared.cfg.entry_count {
            return Err(HostError::Status(ISO_BAD_ENTRY));
        }
        if self.order.len() >= self.shared.cfg.max_pending_ops {
            return Err(HostError::Status(ISO_LIMIT));
        }
        // Resolve and validate.
        let mut binds: Vec<(u32, usize, i32)> = Vec::new();
        for &(h, end) in moves {
            if end != 0 && end != 1 {
                return Err(HostError::Denied);
            }
            let Some(e) = self.chans.get(h as u32) else {
                return Err(HostError::Denied);
            };
            if (end == 0 && e.tx_moved) || (end == 1 && e.rx_moved) {
                return Err(HostError::Denied);
            }
            if binds.iter().any(|&(bh, _, bend)| bh == h as u32 && bend == end) {
                return Err(HostError::Denied);
            }
            binds.push((h as u32, e.chan, end));
        }
        // At most one sending and one receiving end per isolate (version one).
        if binds.iter().filter(|b| b.2 == 0).count() > 1 || binds.iter().filter(|b| b.2 == 1).count() > 1 {
            return Err(HostError::Status(ISO_LIMIT));
        }
        let mut st = self.shared.lock();
        // The limit is on isolates ALIVE: a server starts one per connection for ever, and the table keeps the
        // finished ones only for the report (hard cap: 100 000 entries in all).
        let alive = st.isolates.iter().filter(|m| !matches!(m.state, IsoState::Done { .. })).count();
        if alive >= self.shared.cfg.max_isolates || st.isolates.len() >= MAX_ISOLATE_RECORDS {
            return Err(HostError::Status(ISO_LIMIT));
        }
        let Some(op) = self.ops.insert(ChildOp { meta: usize::MAX, closure: cb, inflight: false, supervised, ordinal: 0 }) else {
            return Err(HostError::Status(ISO_LIMIT));
        };
        let (parent_path, n) = {
            let m = &mut st.isolates[self.owner];
            let n = m.children;
            m.children += 1;
            (m.path.clone(), n)
        };
        let child_path = parent_path.child(n);
        let meta = st.isolates.push(IsoMeta {
            path: child_path.clone(),
            name: String::new(),
            state: IsoState::Requested,
            cancel: false,
            children: 0,
            channels_made: 0,
            awaited_by: Some(parent_path),
            supervised,
            failed: false,
            detail: None,
        });
        let mut cbinds = Vec::new();
        for &(h, chan, end) in &binds {
            let ch = &mut st.channels[chan];
            if end == 0 {
                ch.tx_owner = Some(child_path.clone());
            } else {
                ch.rx_owner = Some(child_path.clone());
            }
            cbinds.push((chan, end));
            if let Some(e) = self.chans.get_mut(h) {
                if end == 0 {
                    e.tx_moved = true;
                } else {
                    e.rx_moved = true;
                }
            }
        }
        st.spawns.push_back(SpawnReq { meta, entry: entry as usize, arg, binds: cbinds, moved });
        drop(st);
        if let Some(o) = self.ops.get_mut(op) {
            o.meta = meta;
            o.ordinal = n;
        }
        self.order.push(op);
        self.shared.bump();
        Ok(Some(Value::I32(op as i32)))
    }
}

impl Capability for IsoCap {
    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        match func.name.as_str() {
            "entry" => {
                let Some(Value::Str(name)) = args.first() else { return Err(bad("iso.entry")) };
                match self.shared.cfg.entry_names.iter().position(|n| n == name) {
                    Some(i) => Ok(Some(Value::I32(i as i32))),
                    None => Err(HostError::Status(ISO_BAD_ENTRY)),
                }
            }
            "channel" => {
                let cap = arg_i32(args, 0, "iso.channel")?;
                self.make_channel(cap, None)
            }
            "channel_with_length" => {
                let cap = arg_i32(args, 0, "iso.channel_with_length")?;
                let len = arg_i32(args, 1, "iso.channel_with_length")?;
                self.make_channel(cap, Some(len))
            }
            "start_begin" => {
                let (entry, chan, end, arg, cb) = (
                    arg_i32(args, 0, "iso.start_begin")?,
                    arg_i32(args, 1, "iso.start_begin")?,
                    arg_i32(args, 2, "iso.start_begin")?,
                    arg_i32(args, 3, "iso.start_begin")?,
                    arg_i32(args, 4, "iso.start_begin")?,
                );
                self.start(entry, &[(chan, end)], arg, cb as u32, false, None)
            }
            "start_supervised_begin" => {
                let (entry, chan, end, arg, cb) = (
                    arg_i32(args, 0, "iso.start_supervised_begin")?,
                    arg_i32(args, 1, "iso.start_supervised_begin")?,
                    arg_i32(args, 2, "iso.start_supervised_begin")?,
                    arg_i32(args, 3, "iso.start_supervised_begin")?,
                    arg_i32(args, 4, "iso.start_supervised_begin")?,
                );
                self.start(entry, &[(chan, end)], arg, cb as u32, true, None)
            }
            "start_conn_supervised_begin" => {
                let (entry, ticket, cb) = (
                    arg_i32(args, 0, "iso.start_conn_supervised_begin")?,
                    arg_i32(args, 1, "iso.start_conn_supervised_begin")?,
                    arg_i32(args, 2, "iso.start_conn_supervised_begin")?,
                );
                self.start(entry, &[], 0, cb as u32, true, Some(ticket))
            }
            "failure_isolate" | "failure_name" | "failure_message" | "failure_log" | "failure_report" => {
                // repeatable: the record stays until 64 newer failures pushed it out
                let id = arg_i32(args, 0, "iso.failure")? as u32;
                let Some(f) = self.failures.iter().find(|f| f.id == id) else {
                    return Err(HostError::Denied);
                };
                let s = match func.name.as_str() {
                    "failure_isolate" => f.isolate.clone(),
                    "failure_name" => f.name.clone(),
                    "failure_message" => f.message.clone(),
                    "failure_log" => f.log.clone().ok_or(HostError::Denied)?,
                    _ => f.report.clone(),
                };
                Ok(Some(Value::Str(s)))
            }
            "start2_begin" => {
                let (entry, chan, end, chan2, end2, arg, cb) = (
                    arg_i32(args, 0, "iso.start2_begin")?,
                    arg_i32(args, 1, "iso.start2_begin")?,
                    arg_i32(args, 2, "iso.start2_begin")?,
                    arg_i32(args, 3, "iso.start2_begin")?,
                    arg_i32(args, 4, "iso.start2_begin")?,
                    arg_i32(args, 5, "iso.start2_begin")?,
                    arg_i32(args, 6, "iso.start2_begin")?,
                );
                self.start(entry, &[(chan, end), (chan2, end2)], arg, cb as u32, false, None)
            }
            "op_cancel" => {
                let h = arg_i32(args, 0, "iso.op_cancel")? as u32;
                if let Some(op) = self.ops.remove(h) {
                    self.order.retain(|&o| o != h);
                    self.shared.lock().isolates[op.meta].cancel = true;
                    self.releases.push_back(op.closure);
                    if self.finished.len() >= MAX_FINISHED {
                        self.finished.pop_front();
                    }
                    self.finished.push_back(h);
                    self.shared.bump();
                    return Ok(None);
                }
                if self.finished.contains(&h) {
                    return Ok(None);
                }
                Err(HostError::Denied)
            }
            other => Err(HostError::Trap(format!("iso: unexpected call {other}"))),
        }
    }

    fn take_events(&mut self, max: usize) -> Vec<CallbackEvent> {
        let mut out = Vec::new();
        let mut inflight = Vec::new();
        let st = self.shared.lock();
        for &h in &self.order {
            if out.len() >= max {
                break;
            }
            let Some(op) = self.ops.get(h) else { continue };
            if op.inflight {
                continue;
            }
            if let IsoState::Done { status, mut value } = st.isolates[op.meta].state {
                if status != 0 && op.supervised {
                    // The parent's `Err(IsolateFailed { .. })`: the `Done` carries the reason as `status` and the
                    // failure id as `value`; the lowering of `await` makes the record and pulls the strings by the
                    // id (`failure_isolate`, `failure_name`, `failure_message`, `failure_log`). The id is the
                    // child's number under this parent, not a count of deliveries: what the parent sees must not
                    // depend on the order in which the schedule delivered the completions.
                    let m = &st.isolates[op.meta];
                    let reason = IsolateError::from_status(status).map_or("stopped", IsolateError::name);
                    let message = m.detail.as_deref().and_then(|d| d.lines().next()).unwrap_or("").to_string();
                    let mut report = if m.name.is_empty() { format!("isolate #{} stopped ({reason})", m.path) } else { format!("isolate #{} ({}) stopped ({reason})", m.path, m.name) };
                    if !message.is_empty() {
                        report.push_str(": ");
                        report.push_str(&message);
                    }
                    let id = op.ordinal & FAILURE_ID_MASK;
                    self.failures.retain(|f| f.id != id);
                    if self.failures.len() >= MAX_FAILURES {
                        self.failures.pop_front();
                    }
                    self.failures.push_back(FailureRecord {
                        id,
                        isolate: m.path.to_string(),
                        name: m.name.clone(),
                        message,
                        report,
                        log: self.shared.cfg.failure_log.clone(),
                    });
                    value = id as i32;
                }
                out.push(done_event(op.closure, Completion { op: h, status, value }));
                inflight.push(h);
            }
        }
        drop(st);
        for h in inflight {
            if let Some(op) = self.ops.get_mut(h) {
                op.inflight = true;
            }
        }
        out
    }

    fn is_event_valid(&mut self, ev: &CallbackEvent) -> bool {
        let Some(Value::I32(h)) = ev.args.first() else { return false };
        let h = *h as u32;
        if self.ops.get(h).is_some_and(|o| o.inflight && o.closure == ev.closure) {
            let op = self.ops.remove(h).expect("checked");
            self.order.retain(|&o| o != h);
            self.releases.push_back(op.closure);
            self.retain_finished(op.meta);
            if self.finished.len() >= MAX_FINISHED {
                self.finished.pop_front();
            }
            self.finished.push_back(h);
            return true;
        }
        false
    }

    fn take_releases(&mut self, max: usize) -> Vec<u32> {
        let n = max.min(self.releases.len());
        self.releases.drain(..n).collect()
    }

    fn has_network_pending(&self) -> bool {
        !self.order.is_empty()
    }
}

// ------------------------------------------------------------------------------------------ Denied

/// Stands in for a capability the isolate was not given: every call is denied (status 2, or a trap for
/// functions without a status result, abi.md 5.1). The isolate still gets a handle per `needs` line, so
/// `oxi_init` of the same module works, but it holds nothing it was not handed.
pub(crate) struct DeniedProvider {
    itf: Interface,
}

impl DeniedProvider {
    pub fn new(itf: Interface) -> DeniedProvider {
        DeniedProvider { itf }
    }
}

impl CapabilityProvider for DeniedProvider {
    fn interface(&self) -> &Interface {
        &self.itf
    }

    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn Capability> {
        Box::new(DeniedCap)
    }
}

struct DeniedCap;

impl Capability for DeniedCap {
    fn call(&mut self, _func: &IdlFn, _args: &[Value]) -> Result<Option<Value>, HostError> {
        Err(HostError::Denied)
    }
}
