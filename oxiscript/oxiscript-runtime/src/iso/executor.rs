//! The executor boundary of the isolate network (stage 8.4, AS-58, AS-59).
//!
//! # Contract (read this before writing a second executor)
//!
//! Everything that gives a network its *meaning* lives in [`Network`] and the channel code behind it:
//! one turn of an isolate, channel state and its settling, spawn requests, an isolate's end
//! becoming a `Done` for its parent, the quiescence and deadlock decision, the choice log. An
//! [`Executor`] decides only **who takes a turn, in what order, on which thread**. Two executors must
//! therefore produce the same values, the same channel token histories, the same deadlock verdict and
//! the same deadlock report for a Kahn-clean program (AS-58): that is the gate "parallel = sequential".
//!
//! The primitives an executor may use (all take `&self`; `Network` is `Send + Sync`):
//!
//! * [`Network::admit`]: instantiates the isolates started by guests since the last call and returns
//!   how many slots exist now. Slot indices are stable, start at 0 (the root) and only grow. May be
//!   called from any thread; calls are serialised inside.
//! * [`Network::turn`]`(slot)`: one turn of that isolate (first entry, `pump`, `tick`). Turns of
//!   *different* slots may run concurrently on different threads; two turns of the *same* slot are
//!   serialised by the network (the second waits). A turn never blocks on another isolate: a guest
//!   that must wait parks inside the guest scheduler and the turn returns.
//! * [`Network::is_finished`]`(slot)`, [`Network::root_finished`].
//! * [`Network::epoch`]: a counter that grows whenever anything observable changed (a turn that ran
//!   guest code, a channel operation, a spawn). Quiescence is decided with it, see below.
//! * [`Network::stall`]: valid only when **no turn is in flight** and every unfinished slot has been
//!   turned at the current epoch without progress (the executor's own bookkeeping, see
//!   [`DetExecutor::run`] for the sequential recipe). It answers [`Stall::Finished`],
//!   [`Stall::WaitExternal`] (something outside the network can still wake an isolate: a timer, a
//!   host-held end; call [`Network::wait_external`] and go on) or [`Stall::Deadlock`] (the network
//!   stops with `OXS-E0880`; this never uses a timeout, AS-80).
//! * [`Network::kill_requested`]: an isolate that was not started `supervised` stopped by itself (D-63).
//!   Decided like `root_finished`, at the end of a round: finish with [`Stall::Killed`], which makes the
//!   outcome one deterministic stop naming the isolate (`OXS-E0889`).
//! * [`Network::finish`]: stops everything that is left and returns the [`Outcome`].
//!
//! **Where a run may stop.** Only between rounds: a round is "every unfinished slot takes one turn", and
//! `root_finished`, `kill_requested` and the quiescence tests are looked at after all of its turns ended.
//! A parallel executor cannot stop in the middle of a round in a reproducible way, so neither may a
//! sequential one: that is what keeps the set of isolates that took a turn (and the failures a round
//! records) the same under every executor.
//!
//! A parallel executor must call `stall` only after it has proven quiescence: all worker threads idle,
//! the epoch unchanged since the last progress-free turn of every unfinished slot. `turn` returns
//! [`TurnOutcome::progress`] for exactly this purpose.
//!
//! # Threads
//!
//! `Runtime` is `Send` (checked below at compile time), so an isolate may run on any thread but never
//! on two at once. The network never holds a lock across guest code; lock order is slot, then the
//! shared network state.
//!
//! # Delivery order
//!
//! Inside one isolate the completions of its channel operations are delivered in a canonical order
//! (capability order, then the order its own operations were started), never in arrival order, so a
//! schedule cannot reorder what one single-task isolate sees. An isolate with several concurrent tasks
//! observes the *timing* of completions that belong to different channels; that is the "same
//! capability, order depends on timing" case of AS-59 and is not Kahn-clean (lint W0802).

use super::network::{Network, Outcome, Stall};

/// Result of [`Network::turn`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TurnOutcome {
    /// The turn ran guest code (entry, a callback, a release or a due tick). `false` = nothing to do.
    pub progress: bool,
    /// The isolate has finished (its result is final); further turns are no-ops.
    pub finished: bool,
}

/// A way of running a network to completion.
pub trait Executor {
    /// `det` for the deterministic single-threaded executor; `par` for the parallel one.
    fn name(&self) -> &'static str;

    /// Drive `net` until its root isolate finished or it deadlocked, then return `net.finish(..)`.
    fn run(&mut self, net: &Network) -> Outcome;
}

/// The order in which [`DetExecutor`] visits the live isolates in each round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchedOrder {
    /// Slot order, every round (`--sched=det`).
    RoundRobin,
    /// A fresh pseudo-random permutation every round from this seed. Used by the tests of the gate
    /// "parallel = sequential": the result must not depend on it.
    Shuffled(u64),
}

/// Deterministic single-threaded round-robin executor (`--sched=det`).
pub struct DetExecutor {
    order: SchedOrder,
    /// Safety net against a guest that never reaches quiescence (an isolate that always makes
    /// progress): rounds, not time. 0 = default.
    max_rounds: u64,
}

impl DetExecutor {
    pub fn new(order: SchedOrder) -> DetExecutor {
        DetExecutor { order, max_rounds: 0 }
    }

    #[must_use]
    pub fn with_max_rounds(mut self, n: u64) -> DetExecutor {
        self.max_rounds = n;
        self
    }
}

impl Default for DetExecutor {
    fn default() -> Self {
        DetExecutor::new(SchedOrder::RoundRobin)
    }
}

fn next_rand(state: &mut u64) -> u64 {
    // SplitMix64: tiny, deterministic, good enough for a permutation.
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Executor for DetExecutor {
    fn name(&self) -> &'static str {
        "det"
    }

    fn run(&mut self, net: &Network) -> Outcome {
        let max_rounds = if self.max_rounds == 0 { 10_000_000 } else { self.max_rounds };
        let mut rng = match self.order {
            SchedOrder::Shuffled(seed) => seed,
            SchedOrder::RoundRobin => 0,
        };
        let mut rounds = 0u64;
        loop {
            let slots = net.admit();
            let mut order: Vec<usize> = (0..slots).filter(|&s| !net.is_finished(s)).collect();
            if let SchedOrder::Shuffled(_) = self.order {
                for i in (1..order.len()).rev() {
                    let j = (next_rand(&mut rng) % (i as u64 + 1)) as usize;
                    order.swap(i, j);
                }
            }
            let mut progress = false;
            // The whole round runs, then the stop is decided: the same rule as every other executor
            // (a parallel round cannot stop in the middle in a reproducible way), so which isolates
            // took a turn does not depend on the executor.
            for s in order {
                progress |= net.turn(s).progress;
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
            if progress {
                continue;
            }
            // No isolate did anything this round. New isolates may still be waiting for admission.
            if net.admit() > slots {
                continue;
            }
            match net.stall() {
                Stall::WaitExternal { wake_at_ms } => net.wait_external(wake_at_ms),
                other => return net.finish(other),
            }
        }
    }
}

#[allow(dead_code)]
fn assert_send<T: Send>() {}
#[allow(dead_code)]
fn assert_send_sync<T: Send + Sync>() {}
#[allow(dead_code)]
fn thread_safety_checks() {
    // T4 relies on this: a wasmi `Runtime` moves between threads; the network is shared by reference.
    assert_send::<crate::Runtime>();
    assert_send_sync::<Network>();
}
