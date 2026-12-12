//! Parallel executor for isolate networks (stage 8.4, task T4): the turns of one round run on a
//! pool of OS threads.
//!
//! It implements the same [`crate::iso::Executor`] trait as the deterministic executor
//! ([`crate::iso::DetExecutor`]) and drives the same [`crate::iso::Network`]: channels, choice log,
//! deadlock decision and the `host:tx` / `host:rx` / `host:iso` ABI all live in the network, so the two
//! executors cannot disagree about what a channel is. The contract (what an executor may and may not
//! do) is in `iso/executor.rs`.
//!
//! # Design: barrier rounds
//!
//! One round is: `admit()`, take the unfinished slots, let `threads` threads pull slots from a shared
//! cursor and call [`crate::iso::Network::turn`] on each, join. The join is the proof the contract asks
//! for before `stall()` may be called: no turn is in flight. A round without progress, with the
//! network epoch unchanged since the round started, means every unfinished isolate has been turned at
//! the current epoch without effect; then (and only then) the executor asks `stall()` and either waits
//! for the outside (`wait_external`) or finishes with the deadlock verdict. No timeouts are involved
//! in the deadlock decision (AS-80).
//!
//! Turns of different slots run concurrently; two turns of the same slot cannot happen (a round
//! visits each slot once, and the network serialises per slot anyway). A turn that panics does not
//! hang the pool: the panic is caught, the round is finished, and it is re-raised on the thread that
//! called `run`.
//!
//! What is guaranteed identical to [`crate::iso::DetExecutor`] for a Kahn-clean network (no
//! `try_send`, no `select` between channels) in which no isolate stops by itself: results, per-channel
//! token histories, the deadlock verdict and its report. Global interleavings are not reproducible.
//! Engine fuel may differ by the polling work (AS-63). See `docs/stages/8.4/parallel-executor.md`
//! for the finding about a stopping isolate (AS-58).

use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Barrier, Mutex, PoisonError};

use crate::iso::{Executor, Network, Outcome, Stall};

/// Isolates on a pool of OS threads (`--sched=par`).
pub struct ParExecutor {
    threads: usize,
    /// Safety net, as in the deterministic executor: rounds, not time. 0 = default.
    max_rounds: u64,
}

impl ParExecutor {
    /// `threads` of 0 is treated as 1.
    pub fn new(threads: usize) -> ParExecutor {
        ParExecutor { threads: threads.max(1), max_rounds: 0 }
    }

    #[must_use]
    pub fn with_max_rounds(mut self, n: u64) -> ParExecutor {
        self.max_rounds = n;
        self
    }
}

/// The work of one round, shared by all threads.
struct Round {
    slots: Mutex<Vec<usize>>,
    cursor: AtomicUsize,
    progress: AtomicBool,
    stop: AtomicBool,
    panic: Mutex<Option<Box<dyn std::any::Any + Send>>>,
}

impl Round {
    /// Pull slots until the round is empty.
    fn work(&self, net: &Network) {
        loop {
            let slot = {
                let slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
                let i = self.cursor.fetch_add(1, Ordering::SeqCst);
                match slots.get(i) {
                    Some(s) => *s,
                    None => return,
                }
            };
            match catch_unwind(AssertUnwindSafe(|| net.turn(slot))) {
                Ok(t) => {
                    if t.progress {
                        self.progress.store(true, Ordering::SeqCst);
                    }
                }
                Err(p) => {
                    self.panic.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(p);
                    self.progress.store(true, Ordering::SeqCst);
                }
            }
        }
    }
}

impl Executor for ParExecutor {
    fn name(&self) -> &'static str {
        "par"
    }

    fn run(&mut self, net: &Network) -> Outcome {
        let max_rounds = if self.max_rounds == 0 { 10_000_000 } else { self.max_rounds };
        let round = Round {
            slots: Mutex::new(Vec::new()),
            cursor: AtomicUsize::new(0),
            progress: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            panic: Mutex::new(None),
        };
        let start = Barrier::new(self.threads);
        let end = Barrier::new(self.threads);
        // True between the coordinator's `start.wait()` and `end.wait()`: tells the shutdown which barrier
        // the workers are at when the coordinator unwinds.
        let in_round = AtomicBool::new(false);
        let mut result: Option<Result<Outcome, Box<dyn std::any::Any + Send>>> = None;
        std::thread::scope(|scope| {
            for _ in 1..self.threads {
                let (round, start, end) = (&round, &start, &end);
                scope.spawn(move || loop {
                    start.wait();
                    if round.stop.load(Ordering::SeqCst) {
                        return;
                    }
                    round.work(net);
                    end.wait();
                });
            }
            // Everything the coordinator does between rounds (`admit`, `stall`, `wait_external`,
            // `finish`: guest-independent code, but it calls the embedder's `External` and instantiates
            // isolates) may panic. The shutdown below must run in every case, or the workers wait at
            // a barrier for ever and the scope never ends.
            let r = catch_unwind(AssertUnwindSafe(|| coordinate(net, &round, &start, &end, &in_round, self.threads, max_rounds)));
            round.stop.store(true, Ordering::SeqCst);
            if self.threads > 1 {
                if in_round.load(Ordering::SeqCst) {
                    // The coordinator unwound inside a round: the workers are (or will be) at `end`.
                    end.wait();
                }
                // Release the workers waiting for the next round; they see `stop` and return.
                start.wait();
            }
            result = Some(r);
        });
        // A panic of a turn first (it is the root cause; a later coordinator panic is usually a result of it).
        if let Some(p) = round.panic.lock().unwrap_or_else(PoisonError::into_inner).take() {
            resume_unwind(p);
        }
        match result.expect("the coordinator ran") {
            Ok(o) => o,
            Err(p) => resume_unwind(p),
        }
    }
}

fn coordinate(net: &Network, round: &Round, start: &Barrier, end: &Barrier, in_round: &AtomicBool, threads: usize, max_rounds: u64) -> Outcome {
    let mut rounds = 0u64;
    loop {
        let slots = net.admit();
        let live: Vec<usize> = (0..slots).filter(|&s| !net.is_finished(s)).collect();
        let epoch = net.epoch();
        *round.slots.lock().unwrap_or_else(PoisonError::into_inner) = live;
        round.cursor.store(0, Ordering::SeqCst);
        round.progress.store(false, Ordering::SeqCst);
        if threads > 1 {
            in_round.store(true, Ordering::SeqCst);
            start.wait();
        }
        round.work(net);
        if threads > 1 {
            end.wait();
            in_round.store(false, Ordering::SeqCst);
        }
        if round.panic.lock().unwrap_or_else(PoisonError::into_inner).is_some() {
            return net.finish(Stall::RoundLimit);
        }
        if net.kill_requested() {
            return net.finish(Stall::Killed);
        }
        if net.root_finished() {
            return net.finish(Stall::Finished);
        }
        if let Some(why) = net.limit_hit() {
            return net.finish(Stall::TimeLimit(why));
        }
        rounds += 1;
        if rounds >= max_rounds {
            return net.finish(Stall::RoundLimit);
        }
        if round.progress.load(Ordering::SeqCst) || net.epoch() != epoch {
            continue;
        }
        // Quiescent: every unfinished isolate was turned at this epoch without effect, none in flight.
        if net.admit() > slots {
            continue;
        }
        match net.stall() {
            Stall::WaitExternal { wake_at_ms } => net.wait_external(wake_at_ms),
            other => return net.finish(other),
        }
    }
}
