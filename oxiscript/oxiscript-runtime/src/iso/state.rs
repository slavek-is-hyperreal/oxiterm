//! Shared network state: channels, spawn requests, isolate bookkeeping.
//!
//! One `Mutex` guards all of it. It is held only for short, non-reentrant sections (never across guest
//! code, never while taking a slot lock), so it cannot deadlock with the per-isolate locks (lock order:
//! slot, then this state).
//!
//! Channel semantics (Kahn, bounded, AS-72..AS-74): one sender, one receiver, FIFO, a declared capacity
//! `>= 1`. [`Channel::settle`] is a pure function of the operations that happened on the channel, in the
//! order they happened per side; that is what makes token histories schedule-independent.

use super::choice::ChoiceLog;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::atomic::AtomicU64;
use std::sync::Mutex;

/// Status codes of `host:tx@1` (host-defined, `>= 16`).
pub const TX_BUSY: i32 = 16;
pub const TX_CLOSED: i32 = 17;
pub const TX_LIMIT: i32 = 18;
pub const TX_OVERFLOW: i32 = 19;
/// Status codes of `host:rx@1`.
pub const RX_TRUNCATED: i32 = 16;
pub const RX_NOT_READY: i32 = 17;
pub const RX_LIMIT: i32 = 18;
/// The sending isolate stopped (trap, limit, cancel) instead of closing its end: queued items were
/// delivered, then this (D-63: the channels of a failed isolate answer `Closed`).
pub const RX_CLOSED: i32 = 19;
/// `rx.recv_take` of a receive that ended the stream: there is no item (the `Done` value was -1).
pub const RX_END: i32 = 20;
/// Status codes of `host:iso@1`: the `IsolateError` values.
pub const ISO_TRAPPED: i32 = 16;
pub const ISO_OUT_OF_FUEL: i32 = 17;
pub const ISO_OUT_OF_MEMORY: i32 = 18;
pub const ISO_TIME_LIMIT: i32 = 19;
pub const ISO_CANCELLED: i32 = 20;
/// `host:iso@1` call failures.
pub const ISO_LIMIT: i32 = 21;
pub const ISO_BAD_ENTRY: i32 = 22;
/// `FailureReason.Refused`: a start that failed before the child ran anything (BA-W-03: a moved
/// handle that was not parked). `iso.idl` keeps it as the catch-all, so no record is pulled.
pub const ISO_REFUSED: i32 = 24;

/// Hierarchical isolate identity: `0` is the root, `0.2` its third child. Independent of the order in
/// which a parallel executor happened to admit isolates, so reports and logs are reproducible.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct IsoPath(pub Vec<u32>);

impl IsoPath {
    pub fn root() -> IsoPath {
        IsoPath(vec![0])
    }

    pub fn child(&self, n: u32) -> IsoPath {
        let mut v = self.0.clone();
        v.push(n);
        IsoPath(v)
    }
}

impl fmt::Display for IsoPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s: Vec<String> = self.0.iter().map(u32::to_string).collect();
        write!(f, "{}", s.join("."))
    }
}

/// A completed channel operation waiting to be delivered to its owner as a `Done` callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Completion {
    pub op: u32,
    pub status: i32,
    pub value: i32,
}

pub(crate) struct PendingSend {
    pub op: u32,
    pub data: Vec<u8>,
}

pub(crate) struct Channel {
    /// `(creator, ordinal)` printed as `0:1`: stable name for reports.
    pub name: String,
    pub capacity: usize,
    pub declared: Option<u64>,
    pub queue: VecDeque<Vec<u8>>,
    /// Items that entered the queue (also those already taken).
    pub sent: u64,
    /// Items handed to the receiver.
    pub received: u64,
    pub tx_closed: bool,
    /// The sending end was closed because its isolate stopped abnormally (not by `close`).
    pub tx_failed: bool,
    pub rx_gone: bool,
    pub tx_owner: Option<IsoPath>,
    pub rx_owner: Option<IsoPath>,
    pub pending_sends: VecDeque<PendingSend>,
    pub pending_recvs: VecDeque<u32>,
    pub ready_tx: VecDeque<Completion>,
    pub ready_rx: VecDeque<Completion>,
    /// Matched, not yet taken items by op.
    pub stash: HashMap<u32, Vec<u8>>,
    /// FNV-1a over every item that entered the queue: `(len, bytes)` in order. The token history of the
    /// channel (AS-58), compared across schedules by the gate tests.
    pub history: u64,
    /// Bytes currently held (queue + pending sends + stash), against `max_queued_bytes`.
    pub bytes: usize,
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

impl Channel {
    pub fn new(name: String, capacity: usize, declared: Option<u64>, owner: &IsoPath) -> Channel {
        Channel {
            name,
            capacity,
            declared,
            queue: VecDeque::new(),
            sent: 0,
            received: 0,
            tx_closed: false,
            tx_failed: false,
            rx_gone: false,
            tx_owner: Some(owner.clone()),
            rx_owner: Some(owner.clone()),
            pending_sends: VecDeque::new(),
            pending_recvs: VecDeque::new(),
            ready_tx: VecDeque::new(),
            ready_rx: VecDeque::new(),
            stash: HashMap::new(),
            history: FNV_OFFSET,
            bytes: 0,
        }
    }

    fn note_history(&mut self, data: &[u8]) {
        for b in (data.len() as u64).to_le_bytes().iter().chain(data) {
            self.history = (self.history ^ u64::from(*b)).wrapping_mul(FNV_PRIME);
        }
    }

    /// Items accepted so far plus those waiting to be: what a declared length counts.
    pub fn accepted(&self) -> u64 {
        self.sent + self.pending_sends.len() as u64
    }

    /// Room for one more item right now (counting sends already waiting for a slot).
    pub fn has_room(&self) -> bool {
        self.queue.len() + self.pending_sends.len() < self.capacity
    }

    /// Put an item into the queue (the caller checked the room).
    pub fn enqueue(&mut self, data: Vec<u8>) {
        self.note_history(&data);
        self.sent += 1;
        self.queue.push_back(data);
    }

    /// Complete everything that can complete. Deterministic in the order of operations per side.
    pub fn settle(&mut self) {
        loop {
            let mut changed = false;
            // Sends first: they free nothing, but a send admitted now can feed a waiting receive below.
            while let Some(front) = self.pending_sends.front() {
                if self.rx_gone {
                    let ps = self.pending_sends.pop_front().expect("front");
                    self.bytes = self.bytes.saturating_sub(ps.data.len());
                    self.ready_tx.push_back(Completion { op: ps.op, status: TX_CLOSED, value: 0 });
                    changed = true;
                } else if self.queue.len() < self.capacity {
                    let _ = front;
                    let ps = self.pending_sends.pop_front().expect("front");
                    self.enqueue(ps.data);
                    self.ready_tx.push_back(Completion { op: ps.op, status: 0, value: 0 });
                    changed = true;
                } else {
                    break;
                }
            }
            // Receives.
            while let Some(&op) = self.pending_recvs.front() {
                if let Some(data) = self.queue.pop_front() {
                    self.pending_recvs.pop_front();
                    self.received += 1;
                    let len = data.len() as i32;
                    self.stash.insert(op, data);
                    self.ready_rx.push_back(Completion { op, status: 0, value: len });
                    changed = true;
                } else if self.declared.is_some_and(|k| self.received >= k) {
                    // The declared stream is complete: end of stream without waiting for `close`.
                    self.pending_recvs.pop_front();
                    self.ready_rx.push_back(Completion { op, status: 0, value: -1 });
                    changed = true;
                } else if self.tx_closed && self.pending_sends.is_empty() {
                    self.pending_recvs.pop_front();
                    let truncated = self.declared.is_some_and(|k| self.received < k);
                    let status = if self.tx_failed {
                        RX_CLOSED
                    } else if truncated {
                        RX_TRUNCATED
                    } else {
                        0
                    };
                    self.ready_rx.push_back(Completion { op, status, value: -1 });
                    changed = true;
                } else {
                    break;
                }
            }
            if !changed {
                break;
            }
        }
        self.bytes = self.queue.iter().map(Vec::len).sum::<usize>()
            + self.pending_sends.iter().map(|p| p.data.len()).sum::<usize>()
            + self.stash.values().map(Vec::len).sum::<usize>();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IsoState {
    /// Requested by a guest, not yet instantiated.
    Requested,
    Running,
    /// Finished: `status` 0 = ok (`value` is the result), otherwise an `ISO_*` error code.
    Done { status: i32, value: i32 },
}

pub(crate) struct IsoMeta {
    pub path: IsoPath,
    pub name: String,
    pub state: IsoState,
    pub cancel: bool,
    /// Number of children this isolate has started (for `IsoPath::child`).
    pub children: u32,
    /// Channels this isolate created (for channel names).
    pub channels_made: u32,
    /// The parent is waiting for this isolate's end through this op (printed in the deadlock report).
    pub awaited_by: Option<IsoPath>,
    /// Started with `start_supervised`: its failure is an `Err` for the parent, not a stop of the
    /// network (D-63). The root is never supervised.
    pub supervised: bool,
    /// The isolate ended with an `Err` (set just before its capabilities are dropped, so a sending
    /// end can tell a failure from a `close`).
    pub failed: bool,
    /// The engine's error text of the stop, for the report a supervising parent can pull.
    pub detail: Option<String>,
}

/// One isolate that stopped without being supervised: what the kill switch reports.
#[derive(Clone, Debug)]
pub(crate) struct Failure {
    pub path: IsoPath,
    pub name: String,
    pub error: super::network::IsolateError,
    pub detail: Option<String>,
}

pub(crate) struct SpawnReq {
    pub meta: usize,
    pub entry: usize,
    pub arg: i32,
    /// `(channel index, end)` pairs moved into the new isolate; end 0 = tx, 1 = rx.
    pub binds: Vec<(usize, i32)>,
    /// The ticket of a handle moved into the child (`start_conn_supervised`): claimed from the providers of the
    /// network's root when the child is admitted.
    pub moved: Option<i32>,
}

/// The isolate records of a network, addressed by an id that is never reused. A finished leaf isolate whose end
/// its parent has taken is a candidate for [`IsoTable::remove`]: a server starts one isolate per connection for
/// ever, and the records (and every walk over them) must not grow with its age.
#[derive(Default)]
pub(crate) struct IsoTable {
    map: std::collections::BTreeMap<usize, IsoMeta>,
    next: usize,
}

impl IsoTable {
    pub fn new(root: IsoMeta) -> IsoTable {
        let mut t = IsoTable::default();
        t.push(root);
        t
    }
    pub fn push(&mut self, m: IsoMeta) -> usize {
        let id = self.next;
        self.next += 1;
        self.map.insert(id, m);
        id
    }
    /// Records present now (live, and finished but retained).
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn iter(&self) -> impl Iterator<Item = &IsoMeta> {
        self.map.values()
    }
    pub fn iter_ids(&self) -> impl Iterator<Item = (usize, &IsoMeta)> {
        self.map.iter().map(|(i, m)| (*i, m))
    }
    pub fn get(&self, id: usize) -> Option<&IsoMeta> {
        self.map.get(&id)
    }
    pub fn remove(&mut self, id: usize) -> Option<IsoMeta> {
        self.map.remove(&id)
    }
}

impl std::ops::Index<usize> for IsoTable {
    type Output = IsoMeta;
    fn index(&self, id: usize) -> &IsoMeta {
        self.map.get(&id).expect("isolate record dropped while still referenced")
    }
}

impl std::ops::IndexMut<usize> for IsoTable {
    fn index_mut(&mut self, id: usize) -> &mut IsoMeta {
        self.map.get_mut(&id).expect("isolate record dropped while still referenced")
    }
}

/// What the records of the isolates dropped from the table add up to (the report prints one line for them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Pruned {
    /// Isolates whose record was dropped.
    pub isolates: u64,
    /// Of these, the ones that ended with an error other than a cancel.
    pub failed: u64,
    /// Of these, the ones that ended cancelled.
    pub cancelled: u64,
}

pub(crate) struct NetState {
    pub channels: Vec<Channel>,
    pub isolates: IsoTable,
    pub pruned: Pruned,
    pub spawns: VecDeque<SpawnReq>,
    pub choice: ChoiceLog,
    /// Unsupervised isolates that stopped by themselves, in the order they were recorded; the report
    /// names the one with the smallest path (order independent).
    pub failures: Vec<Failure>,
}

pub(crate) struct NetShared {
    pub state: Mutex<NetState>,
    /// Grows whenever anything observable changed (see `Network::epoch`).
    pub epoch: AtomicU64,
    /// Set when an unsupervised isolate stopped (the kill switch); executors look at it at the end of
    /// a round.
    pub killed: std::sync::atomic::AtomicBool,
    pub cfg: super::network::NetLimits,
}

impl NetShared {
    pub fn bump(&self) {
        self.epoch.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn lock(&self) -> std::sync::MutexGuard<'_, NetState> {
        // A poisoned lock means a bug in this module panicked mid-update: the state is unusable.
        self.state.lock().expect("isolate network state poisoned")
    }
}
