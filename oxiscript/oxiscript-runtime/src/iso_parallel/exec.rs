//! The two schedulers over one channel/choice core: [`Parallel`] (OS thread pool, one scheduler
//! mutex) and [`Sequential`] (single thread, full-scan round robin; the oracle the tests
//! compare with; T3's deterministic executor replaces it at merge).
//!
//! Concurrency design: ONE mutex protects the run queue, all channel queues, the states of
//! all isolates and the running count. Guest code runs outside the lock. A worker takes an
//! isolate's body out of the shared state (so it is owned by exactly one thread, and a wasmi
//! `Store` is moved between threads only here, at a turn boundary), runs one turn, locks
//! again and parks or finishes it. The "isolate decides to park" against "message arrives"
//! race is closed because the park re-checks the wait condition under the same lock that
//! every channel operation and wake-up holds. Quiescence (run queue empty, no running
//! worker) is evaluated under that lock; no timeouts are used for deadlock detection.
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Duration;

use super::{build, Executor, IsoId, IsoRt, IsolateError, Net, Network, Outcome, RunOptions, St, Step, Stop};

/// Runs one turn of an isolate; a panic in the body is a trap of that isolate only.
fn run_turn(rt: &mut IsoRt) -> Step {
    rt.cx.begin_turn();
    let r = catch_unwind(AssertUnwindSafe(|| rt.body.step(&mut rt.cx)));
    match r {
        Ok(Step::Park) if rt.cx.fuel_exceeded() => Step::OutOfFuel,
        Ok(s) => s,
        Err(p) => {
            let m = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_string())).unwrap_or_default();
            Step::Trap(format!("panic: {m}"))
        }
    }
}

/// Applies the result of a turn under the lock. Returns whether anything may have become runnable.
fn after_turn(g: &mut super::Shared, i: IsoId, mut rt: IsoRt, step: Step) -> bool {
    let fuel = rt.cx.fuel_used;
    let woke = match step {
        Step::Park => {
            let (w, forced) = rt.cx.take_wait();
            g.park(i, w, forced);
            matches!(g.st[i], St::Runnable)
        }
        Step::Done(m) => g.finish(i, Ok(m), fuel),
        Step::Trap(t) => g.finish(i, Err(IsolateError::Trapped(t)), fuel),
        Step::OutOfFuel => g.finish(i, Err(IsolateError::OutOfFuel), fuel),
    };
    g.rts[i] = Some(rt);
    woke
}

fn deadline(opts: &RunOptions) -> Option<(crate::Clock, u64)> {
    let (c, w) = (opts.clock.clone()?, opts.wall_micros?);
    let start = c();
    Some((c, start.saturating_add(w)))
}

/// Isolates on a pool of OS threads.
pub struct Parallel;

impl Executor for Parallel {
    fn run(&self, net: Network, opts: &RunOptions) -> Outcome {
        let (shared, _n) = build(net, opts);
        let dl = deadline(opts);
        let threads = opts.threads.max(1);
        std::thread::scope(|s| {
            for _ in 0..threads {
                let (shared, dl) = (&shared, &dl);
                s.spawn(move || worker(shared, dl.as_ref()));
            }
        });
        // Taking the isolates out also breaks the Net -> Shared -> Ctx -> Net reference cycle.
        let out = shared.lock().take_outcome();
        out
    }
}

fn worker(net: &Net, dl: Option<&(crate::Clock, u64)>) {
    let mut g = net.lock();
    loop {
        if g.stop.is_some() {
            net.cv.notify_all();
            return;
        }
        if let Some((clock, end)) = dl {
            if clock() >= *end {
                g.stop = Some(Stop::TimeLimit);
                net.stopping.store(true, std::sync::atomic::Ordering::Relaxed);
                net.cv.notify_all();
                return;
            }
        }
        if let Some(i) = g.runq.pop_front() {
            g.st[i] = St::Running;
            g.running += 1;
            let mut rt = g.rts[i].take().expect("runnable isolate has its body");
            drop(g);
            let step = run_turn(&mut rt);
            g = net.lock();
            g.running -= 1;
            let woke = after_turn(&mut g, i, rt, step);
            if woke || g.running == 0 {
                net.cv.notify_all();
            }
            continue;
        }
        if g.running == 0 {
            g.conclude_quiescent();
            net.cv.notify_all();
            return;
        }
        g = if dl.is_some() {
            net.cv.wait_timeout(g, Duration::from_millis(5)).unwrap_or_else(std::sync::PoisonError::into_inner).0
        } else {
            net.cv.wait(g).unwrap_or_else(std::sync::PoisonError::into_inner)
        };
    }
}

/// Single-threaded reference scheduler: round robin over isolate ids in a full scan, with
/// deadlock = a whole pass without a runnable isolate. Deliberately shares only the channel
/// and choice core with [`Parallel`], not the run queue or the wake-up logic.
pub struct Sequential;

impl Executor for Sequential {
    fn run(&self, net: Network, opts: &RunOptions) -> Outcome {
        let (shared, n) = build(net, opts);
        let dl = deadline(opts);
        let mut parked: Vec<Option<(super::Wait, bool)>> = vec![None; n];
        let mut done = vec![false; n];
        loop {
            let mut progressed = false;
            for i in 0..n {
                if done[i] {
                    continue;
                }
                let mut g = shared.lock();
                if let Some((w, _)) = &parked[i] {
                    if !g.satisfied(w) {
                        continue;
                    }
                }
                let mut rt = g.rts[i].take().expect("body present");
                drop(g);
                let step = run_turn(&mut rt);
                let mut g = shared.lock();
                progressed = true;
                parked[i] = None;
                match &step {
                    Step::Park => parked[i] = Some(rt.cx.take_wait()),
                    _ => done[i] = true,
                }
                // `after_turn` would call `park`; the sequential scheduler keeps its own parked table.
                let fuel = rt.cx.fuel_used;
                match step {
                    Step::Park => {}
                    Step::Done(m) => {
                        g.finish(i, Ok(m), fuel);
                    }
                    Step::Trap(t) => {
                        g.finish(i, Err(IsolateError::Trapped(t)), fuel);
                    }
                    Step::OutOfFuel => {
                        g.finish(i, Err(IsolateError::OutOfFuel), fuel);
                    }
                }
                g.rts[i] = Some(rt);
                if let Some((clock, end)) = &dl {
                    if clock() >= *end {
                        g.stop = Some(Stop::TimeLimit);
                    }
                }
                if g.stop.is_some() {
                    return g.take_outcome();
                }
            }
            let mut g = shared.lock();
            if done.iter().all(|d| *d) {
                g.stop = Some(Stop::Finished);
                return g.take_outcome();
            }
            if !progressed {
                // Blocked states are not kept in `st` by this scheduler: mirror them for the report.
                for (i, p) in parked.iter().enumerate() {
                    if let Some((w, f)) = p {
                        g.st[i] = St::Blocked(w.clone(), *f);
                    }
                }
                g.conclude_quiescent();
                return g.take_outcome();
            }
        }
    }
}
