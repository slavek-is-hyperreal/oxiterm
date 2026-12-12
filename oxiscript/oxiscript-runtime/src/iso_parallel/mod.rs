//! Parallel executor for isolates (stage 8.4, task T4): isolates on a pool of OS threads.
//!
//! **Coupling surface (to be replaced by T3's trait at merge).** Everything T3 may want to
//! replace is in this file: [`Isolate`] (the "step until park" abstraction), [`Network`] /
//! [`ChanSpec`] / [`IsoSpec`] (the network description), [`Executor`] (`run(network) ->
//! Outcome`), [`Outcome`] / [`Stop`] / [`IsolateError`] (the result) and [`ChoiceLog`]. The
//! scheduler itself (`exec.rs`) and the wasmi adapter (`wasmi_iso.rs`) only use those names.
//!
//! Model (async-spec sections 9 to 11): an isolate is resumable; one call of
//! [`Isolate::step`] is a *turn* that runs until the isolate parks on a channel operation (or
//! finishes). Channels have one sender, one reader and a declared capacity (Kahn networks,
//! AS-72). Every isolate counts its own fuel (AS-64). Explicit choices ([`Ctx::select`],
//! [`Ctx::try_send`]) are appended to the choice log, keyed by `(isolate, per-isolate
//! sequence number)` so that a parallel recording is well defined (AS-61, AS-62).
//!
//! What is guaranteed identical between [`exec::Parallel`] (any thread count) and
//! [`exec::Sequential`] for a Kahn-clean network (no `select`/`try_send`): per-channel token
//! histories, per-isolate results, per-isolate fuel, and the deadlock report (AS-58). Global
//! interleavings are NOT compared and not reproducible.
//!
//! Isolates must be idempotent on re-poll: a turn that only finds its channel still blocked
//! must not charge fuel or change visible state (spurious wake-ups are allowed).
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

pub mod exec;
pub mod wasmi_iso;

pub type IsoId = usize;
pub type ChanId = usize;
pub type Msg = Vec<u8>;

/// The header of the deadlock report (reason code E0880 is registered by T3, not here).
pub const DEADLOCK_HEADER: &str = "error[E0880]: deadlock: every isolate of the network waits and nothing outside can wake it";

/// What a parked isolate waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wait {
    /// A plain yield: runnable at once (also used by tests to model a busy isolate).
    Nothing,
    /// A message (or the end of the stream) on any of these channels.
    Recv(Vec<ChanId>),
    /// Room in this channel (or the receiver being gone).
    Send(ChanId),
    /// Only used when replaying a recorded `try_send` result "closed".
    RxGone(ChanId),
}

/// Result of one turn.
pub enum Step {
    /// Parked; the [`Wait`] was recorded by the last channel call that did not complete.
    Park,
    Done(Msg),
    Trap(String),
    OutOfFuel,
}

/// The isolate abstraction: a resumable body, moved between worker threads only between turns.
pub trait Isolate: Send {
    fn step(&mut self, cx: &mut Ctx) -> Step;
}

pub struct ChanSpec {
    pub capacity: usize,
    pub sender: IsoId,
    pub receiver: IsoId,
}

pub struct IsoSpec {
    pub name: String,
    pub body: Box<dyn Isolate>,
    /// Total fuel budget of this isolate; `None` = unmetered.
    pub fuel: Option<u64>,
}

#[derive(Default)]
pub struct Network {
    pub chans: Vec<ChanSpec>,
    pub isolates: Vec<IsoSpec>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceKind {
    Select,
    TrySend,
}

/// One explicit choice. `chosen`: select = arm index; try_send = 0 sent, 1 busy, 2 closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceEntry {
    pub iso: IsoId,
    pub seq: u64,
    pub kind: ChoiceKind,
    pub site: u32,
    pub chosen: usize,
}

/// Sorted by `(iso, seq)`.
pub type ChoiceLog = Vec<ChoiceEntry>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IsolateError {
    Trapped(String),
    OutOfFuel,
    TimeLimit,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsoReport {
    pub name: String,
    pub result: Result<Msg, IsolateError>,
    pub fuel_used: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Finished,
    /// The E0880 report text.
    Deadlock(String),
    /// A recorded choice could not be honoured (AS-61): a report, not a trap.
    Divergence(String),
    TimeLimit,
}

#[derive(Debug)]
pub struct Outcome {
    pub isolates: Vec<IsoReport>,
    /// Every message ever sent, per channel, in order (only if `RunOptions::record_history`).
    pub histories: Vec<Vec<Msg>>,
    pub choices: ChoiceLog,
    pub stop: Stop,
}

#[derive(Clone, Default)]
pub struct RunOptions {
    /// Worker threads of the parallel executor (0 is treated as 1).
    pub threads: usize,
    pub record_history: bool,
    /// Force these choices (a log recorded by an earlier run).
    pub replay: Option<ChoiceLog>,
    /// Wall-clock limit in microseconds, measured with `clock` (D-50 mechanism: the embedder's
    /// monotonic [`crate::Clock`]). Both must be set. The limit is checked between turns.
    pub wall_micros: Option<u64>,
    pub clock: Option<crate::Clock>,
}

/// The executor interface (to be replaced by T3's trait).
pub trait Executor {
    fn run(&self, net: Network, opts: &RunOptions) -> Outcome;
}

// ---------------------------------------------------------------------------------------------
// Shared network state

pub(crate) struct ChanState {
    q: VecDeque<Msg>,
    cap: usize,
    sender: IsoId,
    receiver: IsoId,
    closed: bool,
    rx_gone: bool,
    history: Vec<Msg>,
}

impl ChanState {
    fn recv_ready(&self) -> bool {
        !self.q.is_empty() || self.closed
    }
    fn send_ready(&self) -> bool {
        self.q.len() < self.cap || self.rx_gone
    }
}

#[derive(Clone, Debug)]
pub(crate) enum St {
    Runnable,
    Running,
    Blocked(Wait, bool),
    Done,
}

pub(crate) struct IsoRt {
    pub body: Box<dyn Isolate>,
    pub cx: Ctx,
}

pub(crate) struct Shared {
    chans: Vec<ChanState>,
    st: Vec<St>,
    pub(crate) runq: VecDeque<IsoId>,
    pub(crate) running: usize,
    pub(crate) rts: Vec<Option<IsoRt>>,
    names: Vec<String>,
    reports: Vec<Option<IsoReport>>,
    choices: ChoiceLog,
    divergence: Option<String>,
    record_history: bool,
    pub(crate) stop: Option<Stop>,
}

pub(crate) struct Net {
    pub(crate) m: Mutex<Shared>,
    pub(crate) cv: Condvar,
    pub(crate) stopping: AtomicBool,
}

impl Net {
    pub(crate) fn lock(&self) -> MutexGuard<'_, Shared> {
        self.m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn covers(w: &Wait, ch: ChanId) -> bool {
    match w {
        Wait::Recv(v) => v.contains(&ch),
        Wait::Send(c) | Wait::RxGone(c) => *c == ch,
        Wait::Nothing => false,
    }
}

impl Shared {
    pub(crate) fn satisfied(&self, w: &Wait) -> bool {
        match w {
            Wait::Nothing => true,
            Wait::Recv(v) => v.iter().any(|&c| self.chans[c].recv_ready()),
            Wait::Send(c) => self.chans[*c].send_ready(),
            Wait::RxGone(c) => self.chans[*c].rx_gone,
        }
    }
    /// Makes `i` runnable if it is blocked on something covering `ch`. Returns whether it did.
    fn wake(&mut self, i: IsoId, ch: ChanId) -> bool {
        if let St::Blocked(w, _) = &self.st[i] {
            if covers(w, ch) {
                self.st[i] = St::Runnable;
                self.runq.push_back(i);
                return true;
            }
        }
        false
    }
    fn wake_rx(&mut self, ch: ChanId) -> bool {
        let r = self.chans[ch].receiver;
        self.wake(r, ch)
    }
    fn wake_tx(&mut self, ch: ChanId) -> bool {
        let s = self.chans[ch].sender;
        self.wake(s, ch)
    }

    /// Called under the lock when an isolate parks: park it, unless what it waits for already
    /// holds (a message may have arrived between its failed try and now).
    pub(crate) fn park(&mut self, i: IsoId, wait: Wait, forced: bool) {
        if self.satisfied(&wait) {
            self.st[i] = St::Runnable;
            self.runq.push_back(i);
        } else {
            self.st[i] = St::Blocked(wait, forced);
        }
    }

    /// Closes the ends owned by `i` and stores its report. Returns whether anyone was woken.
    pub(crate) fn finish(&mut self, i: IsoId, result: Result<Msg, IsolateError>, fuel_used: u64) -> bool {
        self.st[i] = St::Done;
        self.reports[i] = Some(IsoReport { name: self.names[i].clone(), result, fuel_used });
        let mut woke = false;
        for ch in 0..self.chans.len() {
            if self.chans[ch].sender == i && !self.chans[ch].closed {
                self.chans[ch].closed = true;
                woke |= self.wake_rx(ch);
            }
            if self.chans[ch].receiver == i {
                self.chans[ch].rx_gone = true;
                woke |= self.wake_tx(ch);
            }
        }
        woke
    }

    pub(crate) fn live(&self) -> usize {
        self.st.iter().filter(|s| !matches!(s, St::Done)).count()
    }

    pub(crate) fn deadlock_report(&self) -> String {
        let mut s = String::from(DEADLOCK_HEADER);
        for (i, st) in self.st.iter().enumerate() {
            let line = match st {
                St::Done => continue,
                St::Blocked(Wait::Recv(v), _) => {
                    let parts: Vec<String> = v
                        .iter()
                        .map(|&c| format!("#{c} (empty, sender #{} {})", self.chans[c].sender, self.names[self.chans[c].sender]))
                        .collect();
                    format!("waits to receive on channel {}", parts.join(" or "))
                }
                St::Blocked(Wait::Send(c), _) => {
                    let ch = &self.chans[*c];
                    format!("waits to send on channel #{c}: full ({} of {}), receiver #{} {}", ch.q.len(), ch.cap, ch.receiver, self.names[ch.receiver])
                }
                St::Blocked(Wait::RxGone(c), _) => format!("waits for the receiver of channel #{c} to end"),
                _ => "is runnable".to_string(),
            };
            let _ = write!(s, "\n  isolate #{i} {} {line}", self.names[i]);
        }
        s
    }

    /// The network is quiescent (nothing runnable, nothing running). Decide the end.
    pub(crate) fn conclude_quiescent(&mut self) {
        if self.stop.is_some() {
            return;
        }
        if self.live() == 0 {
            self.stop = Some(Stop::Finished);
            return;
        }
        let forced = self.st.iter().any(|s| matches!(s, St::Blocked(_, true)));
        let report = self.deadlock_report();
        self.stop = Some(if forced || self.divergence.is_some() {
            let why = self.divergence.clone().unwrap_or_else(|| "a recorded choice could not be honoured".into());
            Stop::Divergence(format!("replay divergence: {why}\n{report}"))
        } else {
            Stop::Deadlock(report)
        });
    }

    pub(crate) fn into_outcome(mut self) -> Outcome {
        let stop = self.stop.take().unwrap_or(Stop::Finished);
        let cancel = if matches!(stop, Stop::TimeLimit) { IsolateError::TimeLimit } else { IsolateError::Cancelled };
        let mut isolates = Vec::new();
        for i in 0..self.reports.len() {
            let fuel = self.rts[i].as_ref().map_or(0, |r| r.cx.fuel_used);
            let rep = self.reports[i].take().unwrap_or(IsoReport { name: self.names[i].clone(), result: Err(cancel.clone()), fuel_used: fuel });
            isolates.push(rep);
        }
        let mut choices = std::mem::take(&mut self.choices);
        choices.sort_by_key(|c| (c.iso, c.seq));
        Outcome { isolates, histories: self.chans.into_iter().map(|c| c.history).collect(), choices, stop }
    }
}

pub(crate) fn build(net: Network, opts: &RunOptions) -> (Arc<Net>, usize) {
    let n = net.isolates.len();
    let chans = net
        .chans
        .iter()
        .map(|c| {
            assert!(c.capacity >= 1 && c.sender < n && c.receiver < n, "bad channel spec");
            ChanState { q: VecDeque::new(), cap: c.capacity, sender: c.sender, receiver: c.receiver, closed: false, rx_gone: false, history: Vec::new() }
        })
        .collect();
    let mut replay: Vec<Vec<ChoiceEntry>> = vec![Vec::new(); n];
    if let Some(log) = &opts.replay {
        let mut log = log.clone();
        log.sort_by_key(|c| (c.iso, c.seq));
        for e in log {
            if e.iso < n {
                replay[e.iso].push(e);
            }
        }
    }
    let shared_net = Arc::new(Net {
        m: Mutex::new(Shared {
            chans,
            st: vec![St::Runnable; n],
            runq: (0..n).collect(),
            running: 0,
            rts: Vec::new(),
            names: net.isolates.iter().map(|i| i.name.clone()).collect(),
            reports: vec![None; n],
            choices: Vec::new(),
            divergence: None,
            record_history: opts.record_history,
            stop: None,
        }),
        cv: Condvar::new(),
        stopping: AtomicBool::new(false),
    });
    let rts = net
        .isolates
        .into_iter()
        .zip(replay)
        .enumerate()
        .map(|(i, (spec, rep))| {
            Some(IsoRt {
                body: spec.body,
                cx: Ctx { net: Arc::clone(&shared_net), iso: i, fuel_used: 0, fuel_limit: spec.fuel, wait: Wait::Nothing, forced: false, seq: 0, replay: Arc::new(rep) },
            })
        })
        .collect();
    shared_net.lock().rts = rts;
    (shared_net, n)
}

// ---------------------------------------------------------------------------------------------
// The context an isolate sees during a turn

pub enum SendOutcome {
    Sent,
    /// Full: the message is handed back; park and retry after the wake-up.
    Full(Msg),
    /// The receiver is gone.
    Closed(Msg),
}

pub enum RecvOutcome {
    Msg(Msg),
    Empty,
    /// The sender closed and the queue is empty.
    End,
}

pub enum SelectOutcome {
    /// `msg == None` means the arm's stream ended.
    Ready { arm: usize, msg: Option<Msg> },
    Pending,
}

pub enum TrySendOutcome {
    Sent,
    Busy(Msg),
    Closed(Msg),
    /// Only during replay, when the recorded result cannot happen yet: park and retry.
    Pending(Msg),
}

#[derive(Debug)]
pub struct OutOfFuel;

pub struct Ctx {
    net: Arc<Net>,
    iso: IsoId,
    pub(crate) fuel_used: u64,
    fuel_limit: Option<u64>,
    wait: Wait,
    forced: bool,
    seq: u64,
    replay: Arc<Vec<ChoiceEntry>>,
}

impl Ctx {
    /// A context attached to nothing (placeholder for adapters that swap contexts).
    pub fn detached() -> Ctx {
        let (net, _) = build(Network::default(), &RunOptions::default());
        Ctx { net, iso: 0, fuel_used: 0, fuel_limit: None, wait: Wait::Nothing, forced: false, seq: 0, replay: Arc::new(Vec::new()) }
    }
    pub fn iso(&self) -> IsoId {
        self.iso
    }
    pub fn fuel_used(&self) -> u64 {
        self.fuel_used
    }
    /// True when the network is being stopped (time limit, deadlock concluded elsewhere).
    pub fn stopping(&self) -> bool {
        self.net.stopping.load(Ordering::Relaxed)
    }
    /// Charges fuel to this isolate (its own budget only, AS-64).
    pub fn charge(&mut self, n: u64) -> Result<(), OutOfFuel> {
        self.fuel_used = self.fuel_used.saturating_add(n);
        match self.fuel_limit {
            Some(l) if self.fuel_used > l => Err(OutOfFuel),
            _ => Ok(()),
        }
    }
    pub(crate) fn fuel_exceeded(&self) -> bool {
        self.fuel_limit.is_some_and(|l| self.fuel_used > l)
    }
    pub(crate) fn begin_turn(&mut self) {
        self.wait = Wait::Nothing;
        self.forced = false;
    }
    pub(crate) fn take_wait(&mut self) -> (Wait, bool) {
        (std::mem::replace(&mut self.wait, Wait::Nothing), std::mem::take(&mut self.forced))
    }

    fn notify(&self, woke: bool) {
        if woke {
            self.net.cv.notify_one();
        }
    }

    pub fn send(&mut self, ch: ChanId, msg: Msg) -> SendOutcome {
        let net = Arc::clone(&self.net);
        let mut g = net.lock();
        let c = &mut g.chans[ch];
        assert_eq!(c.sender, self.iso, "isolate #{} does not own the send end of channel #{ch}", self.iso);
        assert!(!c.closed, "send on a closed channel");
        if c.rx_gone {
            return SendOutcome::Closed(msg);
        }
        if c.q.len() >= c.cap {
            self.wait = Wait::Send(ch);
            return SendOutcome::Full(msg);
        }
        let rec = g.record_history;
        let c = &mut g.chans[ch];
        if rec {
            c.history.push(msg.clone());
        }
        c.q.push_back(msg);
        let woke = g.wake_rx(ch);
        drop(g);
        self.notify(woke);
        SendOutcome::Sent
    }

    pub fn recv(&mut self, ch: ChanId) -> RecvOutcome {
        let net = Arc::clone(&self.net);
        let mut g = net.lock();
        assert_eq!(g.chans[ch].receiver, self.iso, "isolate #{} does not own the receive end of channel #{ch}", self.iso);
        match g.chans[ch].q.pop_front() {
            Some(m) => {
                let woke = g.wake_tx(ch);
                drop(g);
                self.notify(woke);
                RecvOutcome::Msg(m)
            }
            None if g.chans[ch].closed => RecvOutcome::End,
            None => {
                self.wait = Wait::Recv(vec![ch]);
                RecvOutcome::Empty
            }
        }
    }

    /// Closes the send end (also done automatically when the isolate ends).
    pub fn close(&mut self, ch: ChanId) {
        let net = Arc::clone(&self.net);
        let mut g = net.lock();
        assert_eq!(g.chans[ch].sender, self.iso);
        g.chans[ch].closed = true;
        let woke = g.wake_rx(ch);
        drop(g);
        self.notify(woke);
    }

    fn next_replay(&mut self, g: &mut Shared, kind: ChoiceKind, site: u32) -> Option<usize> {
        let e = self.replay.get(self.seq as usize)?;
        if e.kind != kind || e.site != site {
            g.divergence.get_or_insert_with(|| format!("isolate #{} choice {}: recorded {:?} at site {}, executed {:?} at site {site}", self.iso, self.seq, e.kind, e.site, kind));
            return None;
        }
        Some(e.chosen)
    }

    fn record(&mut self, g: &mut Shared, kind: ChoiceKind, site: u32, chosen: usize) {
        g.choices.push(ChoiceEntry { iso: self.iso, seq: self.seq, kind, site, chosen });
        self.seq += 1;
    }

    /// Explicit choice: the first ready arm in arm order, or the recorded arm when replaying.
    /// Not Kahn-clean: it is logged.
    pub fn select(&mut self, site: u32, arms: &[ChanId]) -> SelectOutcome {
        let net = Arc::clone(&self.net);
        let mut g = net.lock();
        let forced = self.next_replay(&mut g, ChoiceKind::Select, site);
        let arm = match forced {
            Some(k) if k < arms.len() => {
                if !g.chans[arms[k]].recv_ready() {
                    self.wait = Wait::Recv(vec![arms[k]]);
                    self.forced = true;
                    return SelectOutcome::Pending;
                }
                k
            }
            _ => {
                let Some(k) = arms.iter().position(|&c| g.chans[c].recv_ready()) else {
                    self.wait = Wait::Recv(arms.to_vec());
                    return SelectOutcome::Pending;
                };
                k
            }
        };
        self.record(&mut g, ChoiceKind::Select, site, arm);
        let ch = arms[arm];
        assert_eq!(g.chans[ch].receiver, self.iso);
        let msg = g.chans[ch].q.pop_front();
        let woke = msg.is_some() && g.wake_tx(ch);
        drop(g);
        self.notify(woke);
        SelectOutcome::Ready { arm, msg }
    }

    /// Non-blocking send: an explicit choice (it observes how full the channel is, AS-79).
    pub fn try_send(&mut self, site: u32, ch: ChanId, msg: Msg) -> TrySendOutcome {
        let net = Arc::clone(&self.net);
        let mut g = net.lock();
        assert_eq!(g.chans[ch].sender, self.iso);
        assert!(!g.chans[ch].closed, "send on a closed channel");
        let forced = self.next_replay(&mut g, ChoiceKind::TrySend, site);
        let (room, gone) = (g.chans[ch].q.len() < g.chans[ch].cap, g.chans[ch].rx_gone);
        let code = match forced {
            Some(1) => 1,
            Some(2) if !gone => {
                self.wait = Wait::RxGone(ch);
                self.forced = true;
                return TrySendOutcome::Pending(msg);
            }
            Some(0) if !room && !gone => {
                self.wait = Wait::Send(ch);
                self.forced = true;
                return TrySendOutcome::Pending(msg);
            }
            Some(0) if gone => {
                g.divergence.get_or_insert_with(|| format!("isolate #{} choice {}: recorded a successful try_send, but the receiver is gone", self.iso, self.seq));
                2
            }
            Some(c) => c,
            None => {
                if gone {
                    2
                } else {
                    usize::from(!room)
                }
            }
        };
        self.record(&mut g, ChoiceKind::TrySend, site, code);
        match code {
            0 => {
                if g.record_history {
                    g.chans[ch].history.push(msg.clone());
                }
                g.chans[ch].q.push_back(msg);
                let woke = g.wake_rx(ch);
                drop(g);
                self.notify(woke);
                TrySendOutcome::Sent
            }
            1 => TrySendOutcome::Busy(msg),
            _ => TrySendOutcome::Closed(msg),
        }
    }
}

impl Shared {
    /// Takes the outcome out of a locked state (leaves the shared state empty).
    pub(crate) fn take_outcome(&mut self) -> Outcome {
        let taken = Shared {
            chans: std::mem::take(&mut self.chans),
            st: std::mem::take(&mut self.st),
            runq: VecDeque::new(),
            running: 0,
            rts: std::mem::take(&mut self.rts),
            names: std::mem::take(&mut self.names),
            reports: std::mem::take(&mut self.reports),
            choices: std::mem::take(&mut self.choices),
            divergence: None,
            record_history: false,
            stop: self.stop.take(),
        };
        taken.into_outcome()
    }
}
