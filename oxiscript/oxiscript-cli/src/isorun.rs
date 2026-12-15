//! `oxi run` for a program that uses isolates (stage 8.4, D-63, D-64): the module runs as the ROOT of a
//! network ([`oxiscript_runtime::iso::Network`]) under the executor the operator chose.
//!
//! * `host:iso@1` is granted here and nowhere else: `oxi run` gives it to the root isolate (an isolate it
//!   starts never has it, `EntryDef::grant_iso`); the playground and OxiUI page scripts have no way to.
//! * Entries of the module (`oxi.isolates` custom section, one export name per line) are the isolates the
//!   program can start by number. A child gets `host:log` and its channel ends, nothing else: the other
//!   capabilities (`--allow-fs`, ...) belong to the root.
//! * `--sched det|par[:N]` picks the executor, `--replay LOG` forces the explicit choices of an earlier
//!   run, `--choice-log FILE` writes this run's choice log, `[runtime] choice_log = false` turns the
//!   recording off.
//! * The report ends with the per-isolate counters (fuel, peak memory, time, turns, how it ended).

use crate::runcmd::{emit, Sink, EXIT_TRAP};
use oxiscript_abi::sanitize::{sanitize_log, sanitize_terminal};
use oxiscript_playground::run::{network_parts, report_lines, RunConfig};
use oxiscript_runtime::iso::{
    isolate_entry_names, ChoiceLog, DetExecutor, EntryDef, Executor, IsolateError, IsolateSummary, NetLimits, PrunedSummary, Network, NetworkConfig, Outcome, SchedOrder, StopReason, SystemExternal,
};
use oxiscript_runtime::iso_parallel::ParExecutor;
use std::path::PathBuf;
use std::sync::Arc;

/// The executor of `--sched`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sched {
    /// Deterministic round robin on the calling thread (the default).
    Det,
    /// A pool of this many threads.
    Par(usize),
}

/// Most threads `--sched par:N` accepts.
pub const MAX_THREADS: usize = 64;

/// `det`, `par` (threads = available cores, at most 8) or `par:N` (1..=64).
pub fn parse_sched(s: &str) -> Result<Sched, String> {
    let bad = || format!("--sched takes `det`, `par` or `par:N` (N from 1 to {MAX_THREADS}), not {}", sanitize_terminal(&format!("{s:?}")));
    match s.trim() {
        "det" => Ok(Sched::Det),
        "par" => Ok(Sched::Par(std::thread::available_parallelism().map_or(2, std::num::NonZeroUsize::get).min(8))),
        t => {
            let n = t.strip_prefix("par:").ok_or_else(bad)?;
            match n.parse::<usize>() {
                Ok(n) if (1..=MAX_THREADS).contains(&n) => Ok(Sched::Par(n)),
                _ => Err(bad()),
            }
        }
    }
}

/// What `oxi run` passes on besides the shared [`RunConfig`].
pub struct NetArgs {
    pub sched: Sched,
    pub replay: Option<PathBuf>,
    pub choice_log_out: Option<PathBuf>,
    /// Where the choice log is saved when an isolate failed and `--choice-log` named no file (Q4); `None` saves
    /// nothing. It is also the `report` of an `IsolateFailed` a program sees (the file is written when the run ends).
    pub save_on_failure: Option<PathBuf>,
    /// `[runtime] choice_log` of `oxi.toml` (`None` = default, on).
    pub choice_log: Option<bool>,
    pub time_limit_secs: u64,
    pub wall_limit_secs: Option<u64>,
    pub verbose: bool,
    /// The `host:` modules the program needs (`host:net@1`, ...), for the hint after a stop.
    pub needs: Vec<String>,
    /// `[limits.connection]`: what a child isolate may use (the operator's own limits can only lower it).
    pub connection: Option<crate::manifest::ConnectionLimits>,
}

/// Whether a module needs the isolate layer: `oxi run` then runs it as a network.
pub fn uses_isolates(needs: &[String]) -> bool {
    needs.iter().any(|n| matches!(n.as_str(), "host:iso@1" | "host:tx@1" | "host:rx@1"))
}

/// What a run produced, before anything is printed (so tests can look at it).
pub struct Collected {
    pub code: i32,
    /// `host:log` lines (stdout for levels below 3, stderr above).
    pub log: Vec<oxiscript_playground::run::Line>,
    pub dropped: u64,
    /// Everything `oxi run` says on stderr besides the log.
    pub err: Vec<String>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub outcome: Option<Outcome>,
}

/// Runs `wasm` as a network and returns the process exit code.
pub fn run(wasm: &[u8], cfg: &RunConfig, a: &NetArgs) -> i32 {
    let c = collect(wasm, cfg, a);
    if !print_lines(&c.log) {
        return 0;
    }
    if c.dropped > 0 {
        let _ = emit(true, &format!("oxi run: {} log line(s) dropped (output cap)", c.dropped));
    }
    for l in &c.err {
        let _ = emit(true, l);
    }
    c.code
}

/// The run itself: builds the network, drives it, writes the choice log, renders the report.
pub fn collect(wasm: &[u8], cfg: &RunConfig, a: &NetArgs) -> Collected {
    let fail = |code: i32, msg: String| Collected { code, log: Vec::new(), dropped: 0, err: vec![msg], outcome: None };
    let replay = match &a.replay {
        None => None,
        Some(p) => match std::fs::read_to_string(p).map_err(|e| e.to_string()).and_then(|t| ChoiceLog::parse(&t)) {
            Ok(l) => Some(l),
            Err(e) => return fail(crate::check::EXIT_FATAL, format!("error: --replay {}: {}", sanitize_terminal(&p.display().to_string()), sanitize_terminal(&e))),
        },
    };
    let parts = network_parts(cfg);
    let wasm = Arc::new(wasm.to_vec());
    let (child_limits, child_options, child_run_limit) = child_limits(&parts.limits, &parts.options, a.connection.as_ref());
    let entries: Vec<EntryDef> = isolate_entry_names(&wasm)
        .into_iter()
        .map(|name| EntryDef {
            export: Some(name.clone()),
            name,
            wasm: Arc::clone(&wasm),
            limits: child_limits.clone(),
            grant_iso: false,
            providers: vec![Arc::clone(&parts.log_provider)],
        })
        .collect();
    let root = EntryDef {
        name: "main".into(),
        wasm: Arc::clone(&wasm),
        export: None,
        limits: parts.limits.clone(),
        // the one place `host:iso` is granted
        grant_iso: true,
        providers: parts.root_providers.clone(),
    };
    // Q4: the choice log of a run in which an isolate failed is saved automatically and its path reported
    // (`IsolateFailed.report`, and a note below); nothing is saved if the log is switched off
    let failure_log: Option<PathBuf> = if a.choice_log.unwrap_or(true) { a.choice_log_out.clone().or_else(|| a.save_on_failure.clone()) } else { None };
    let net_cfg = NetworkConfig {
        limits: NetLimits { failure_log: failure_log.as_ref().map(|p| p.display().to_string()), ..NetLimits::default() },
        entries,
        choice_log: a.choice_log.unwrap_or(true),
        replay,
        external: Arc::new(SystemExternal::new()),
        host_options: parts.options.clone(),
        child_host_options: child_options,
        child_run_limit,
        run_limit: Some(std::time::Duration::from_secs(a.time_limit_secs.min(86_400))),
        wall_limit: a.wall_limit_secs.map(|s| std::time::Duration::from_secs(s.min(31_536_000))),
        ..NetworkConfig::default()
    };
    let net = match Network::new(net_cfg, root, 0) {
        Ok(n) => n,
        Err(e) => {
            let (log, dropped) = report_lines(&parts.sink);
            return Collected { code: EXIT_TRAP, log, dropped, err: vec![format!("oxi run: stopped: {}", sanitize_terminal(&e.to_string()))], outcome: None };
        }
    };
    let outcome = match a.sched {
        Sched::Det => DetExecutor::new(SchedOrder::RoundRobin).run(&net),
        Sched::Par(n) => ParExecutor::new(n).run(&net),
    };
    let (log, dropped) = report_lines(&parts.sink);
    if let Some(p) = &a.choice_log_out {
        if let Err(e) = crate::project::write_atomic_bytes(p, outcome.choice_log.to_text().as_bytes(), true) {
            return fail(crate::check::EXIT_FATAL, format!("error: {}: {}", sanitize_terminal(&p.display().to_string()), sanitize_terminal(&e)));
        }
    }
    let mut err: Vec<String> = outcome.notes.iter().map(|n| format!("note: {}", sanitize_terminal(n))).collect();
    let someone_failed = !matches!(outcome.stop, StopReason::Completed) || outcome.pruned.failed > 0 || outcome.isolates.iter().any(|i| matches!(i.result, Err(e) if e != IsolateError::Cancelled));
    if let (Some(p), true) = (&failure_log, someone_failed && a.choice_log_out.is_none()) {
        match crate::project::write_atomic_bytes(p, outcome.choice_log.to_text().as_bytes(), true) {
            Ok(()) => err.push(format!("note: an isolate failed: the choice log was saved to {} (replay it with `--replay`)", sanitize_terminal(&p.display().to_string()))),
            Err(e) => err.push(format!("note: an isolate failed, but the choice log could not be saved to {}: {}", sanitize_terminal(&p.display().to_string()), sanitize_terminal(&e))),
        }
    }
    let (code, lines) = render(&outcome, a);
    err.extend(lines);
    Collected { code, log, dropped, err, outcome: Some(outcome) }
}

/// What a child isolate runs under. Without `[limits.connection]` the same as the root (the program's own request
/// applies to every isolate of the module). With it: exactly the connection limits, each lowered to the operator's
/// own maximum (`--fuel`, `--max-memory`), and the program's request is not applied to children (they run under
/// the numbers the manifest gave, never above what the operator allows). Returns the limits, the host options
/// children are built with, and the running-time limit of one child.
pub(crate) fn child_limits(root: &oxiscript_runtime::Limits, options: &oxiscript_runtime::HostOptions, c: Option<&crate::manifest::ConnectionLimits>) -> (oxiscript_runtime::Limits, Option<oxiscript_runtime::HostOptions>, Option<std::time::Duration>) {
    let Some(c) = c else { return (root.clone(), None, None) };
    let mut l = root.clone();
    if let Some(f) = c.fuel {
        l.fuel_per_call = f.min(root.fuel_per_call).max(1);
        // a pump never needs more than a few calls' worth
        l.pump_fuel = l.pump_fuel.min(l.fuel_per_call.saturating_mul(4)).max(l.fuel_per_call);
    }
    if let Some(m) = c.memory_mib {
        l.max_memory_pages = m.saturating_mul(oxiscript_abi::limits::PAGES_PER_MIB).min(root.max_memory_pages).max(1);
    }
    let mut opts = oxiscript_runtime::HostOptions { ignore_limit_requests: true, ..options.clone() };
    if let Some(ms) = c.time_ms {
        // one call may not run longer than the limit either (needs the clock; a child that never yields would
        // otherwise be stopped only between turns)
        l.call_wall_micros = ms.saturating_mul(1000);
        opts.no_clock = false;
    }
    (l, Some(opts), c.time_ms.map(std::time::Duration::from_millis))
}

fn print_lines(lines: &[oxiscript_playground::run::Line]) -> bool {
    for l in lines {
        let clean = sanitize_log(&l.msg);
        let r = if l.level >= 3 { emit(true, &format!("{}: {clean}", if l.level == 3 { "warn" } else { "error" })) } else { emit(false, &clean) };
        if !matches!(r, Sink::Ok) {
            return false;
        }
    }
    true
}

/// The stop line(s), the counters, and the exit code.
fn render(o: &Outcome, a: &NetArgs) -> (i32, Vec<String>) {
    let mut out = Vec::new();
    let failed = !matches!(o.stop, StopReason::Completed);
    if a.verbose || failed {
        counters(&o.isolates, &o.pruned, &mut out);
    }
    let code = match &o.stop {
        StopReason::Completed => 0,
        StopReason::IsolateFailed(f) => {
            out.extend(f.text.lines().map(sanitize_terminal));
            if f.isolate != "0" && a.needs.iter().any(|n| n == "host:net@1") {
                // D-64 (4): the usual way to meet this is a server that handles every client in one isolate
                out.push("hint: this isolate stopped the whole program; use `start_supervised_async` (or `std/serve`, `oxi new NAME --template server`) for one isolate per connection, so that one bad client does not stop the server".to_string());
            }
            EXIT_TRAP
        }
        StopReason::Deadlock(d) => {
            out.extend(d.text.lines().map(sanitize_terminal));
            EXIT_TRAP
        }
        StopReason::TimeLimit(why) => {
            out.push(format!("oxi run: {}", sanitize_terminal(why)));
            out.push("oxi run: stopped: the program hit a time limit (the line above names which one) [OXS-E0424]".to_string());
            EXIT_TRAP
        }
        StopReason::RoundLimit => {
            out.push("oxi run: stopped: the scheduler gave up (round limit): an isolate never reaches quiescence".to_string());
            EXIT_TRAP
        }
    };
    (code, out)
}

fn counters(isolates: &[IsolateSummary], pruned: &PrunedSummary, out: &mut Vec<String>) {
    out.push("oxi run: isolates (fuel in engine units; memory is the peak; time is wall time inside turns; turns and time depend on the schedule)".to_string());
    for i in isolates {
        let how = match &i.result {
            Ok(v) => format!("ok (result {v})"),
            Err(e) => e.name().to_string(),
        };
        let sup = if i.supervised { " supervised" } else { "" };
        out.push(format!(
            "  #{} {}{}: {how}; fuel {}; memory {} KiB; time {} ms; turns {}",
            i.path,
            sanitize_terminal(&i.name),
            sup,
            i.fuel,
            i.peak_memory_bytes / 1024,
            i.time_us / 1000,
            i.turns
        ));
    }
    if pruned.isolates > 0 {
        // a long-running server: the finished isolates beyond the retained window are only counted
        out.push(format!(
            "  {} older finished isolates (records dropped): {} failed, {} cancelled; fuel {}; time {} ms; turns {}",
            pruned.isolates,
            pruned.failed,
            pruned.cancelled,
            pruned.fuel,
            pruned.time_us / 1000,
            pruned.turns
        ));
    }
}
