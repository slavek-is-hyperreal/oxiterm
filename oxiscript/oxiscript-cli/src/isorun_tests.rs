//! `oxi run` for isolates (stage 8.4): the kill switch is tested with hand-written WAT modules (the same
//! fixtures as `oxiscript-runtime/tests`); programs compiled from `.oxs` (`@isolate_entry`, G3) are in
//! `tests/servers_g3.rs`.
#![allow(clippy::pedantic, dead_code)]

#[path = "../../oxiscript-runtime/tests/common/mod.rs"]
mod common;

use crate::isorun::{collect, parse_sched, uses_isolates, NetArgs, Sched};
use common::Fixture;
use oxiscript_abi::target::Target;
use oxiscript_playground::run::{RunConfig, DEFAULT_FUEL};
use oxiscript_runtime::iso::StopReason;

const ISO: &str = "host:iso@1 Iso";

/// One module that is both the root and the isolate: `oxi_init` of the root creates a channel and starts
/// entry 0 (`boom`, which traps) with the given start import; every isolate of the module runs the same
/// `oxi_init`, a child's calls are denied and harmless. `iso_result` is the status the start completed with.
fn module(start: &str) -> Vec<u8> {
    let mut f = Fixture::new(&[ISO]).imports(
        r#"
(import "host:iso@1" "channel" (func $ch (param i32 i32) (result i32 i32)))
(import "host:iso@1" "start_begin" (func $start (param i32 i32 i32 i32 i32 i32) (result i32 i32)))
(import "host:iso@1" "start_supervised_begin" (func $starts (param i32 i32 i32 i32 i32 i32) (result i32 i32)))
"#,
    );
    let call = if start == "supervised" { "$starts" } else { "$start" };
    f = f
        .body(&format!(
            r#"
(global $p_st (mut i32) (i32.const -1))
(func $script
  (local $st i32) (local $h i32) (local $op i32)
  (call $ch (global.get $cap0) (i32.const 1)) (local.set $h) (local.set $st)
  (call {call} (global.get $cap0) (i32.const 0) (local.get $h) (i32.const 0) (i32.const 0) (i32.const 11))
  (local.set $op) (local.set $st))
(func (export "cb:host:iso@1.Iso.Done") (param $cl i32) (param $op i32) (param $st i32) (param $v i32)
  (global.set $p_st (local.get $st)))
(func (export "boom") (param i32) unreachable)
(func (export "iso_result") (result i32) (global.get $p_st))
"#
        ))
        .init("(call $script)");
    f.extra_custom.push(("oxi.isolates".to_string(), b"boom\n".to_vec()));
    f.bytes()
}

fn cfg() -> RunConfig {
    RunConfig::new(DEFAULT_FUEL, Target::default())
}

fn args(sched: Sched, needs: &[&str]) -> NetArgs {
    NetArgs {
        connection: None,
        sched,
        replay: None,
        choice_log_out: None,
        save_on_failure: None,
        choice_log: None,
        time_limit_secs: 60,
        wall_limit_secs: None,
        verbose: false,
        needs: needs.iter().map(|s| (*s).to_string()).collect(),
    }
}

#[test]
fn sched_values_are_parsed_strictly() {
    assert_eq!(parse_sched("det"), Ok(Sched::Det));
    assert_eq!(parse_sched("par:3"), Ok(Sched::Par(3)));
    assert!(matches!(parse_sched("par"), Ok(Sched::Par(n)) if (1..=8).contains(&n)));
    for bad in ["", "par:0", "par:65", "par:x", "parallel", "det:2", "PAR"] {
        assert!(parse_sched(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn only_modules_that_need_the_isolate_layer_run_as_a_network() {
    assert!(uses_isolates(&["host:log@1".into(), "host:iso@1".into()]));
    assert!(uses_isolates(&["host:rx@1".into()]));
    assert!(!uses_isolates(&["host:log@1".into(), "host:net@1".into()]));
}

#[test]
fn an_unsupervised_child_that_traps_stops_oxi_run_with_one_report_on_every_scheduler() {
    let wasm = module("plain");
    let mut texts = Vec::new();
    for sched in [Sched::Det, Sched::Par(1), Sched::Par(4)] {
        let c = collect(&wasm, &cfg(), &args(sched, &["host:iso@1"]));
        assert_eq!(c.code, crate::runcmd::EXIT_TRAP, "{sched:?}: {:?}", c.err);
        let o = c.outcome.as_ref().expect("a network ran");
        assert!(matches!(o.stop, StopReason::IsolateFailed(_)), "{sched:?}: {:?}", o.stop);
        assert!(c.err.iter().any(|l| l.starts_with("error[OXS-E0889]: isolate #0.0 (boom) stopped (trapped)")), "{:?}", c.err);
        // the counters of every isolate are in the report of a failed run
        assert!(c.err.iter().any(|l| l.contains("#0.0 boom: trapped; fuel")), "{:?}", c.err);
        assert!(!c.err.iter().any(|l| l.starts_with("hint:")), "no accept loop, no hint: {:?}", c.err);
        texts.push(c.err.iter().filter(|l| l.starts_with("error[") || l.starts_with("  reason") || l.starts_with("  every") || l.starts_with("  help")).cloned().collect::<Vec<_>>());
    }
    assert!(texts.windows(2).all(|w| w[0] == w[1]), "the report differs between schedulers: {texts:?}");
}

#[test]
fn a_program_with_an_accept_loop_gets_the_server_hint() {
    let c = collect(&module("plain"), &cfg(), &args(Sched::Det, &["host:iso@1", "host:net@1"]));
    assert!(c.err.iter().any(|l| l.starts_with("hint: this isolate stopped the whole program; use `start_supervised_async`")), "{:?}", c.err);
}

#[test]
fn a_supervised_child_that_traps_lets_oxi_run_finish_and_the_counters_say_so() {
    let mut a = args(Sched::Par(2), &["host:iso@1"]);
    a.verbose = true;
    let c = collect(&module("supervised"), &cfg(), &a);
    assert_eq!(c.code, 0, "{:?}", c.err);
    let o = c.outcome.expect("network");
    // the root saw the child's stop as the status of its start operation: Trapped (16)
    assert_eq!(o.root, Ok(16), "{o:?}");
    assert!(c.err.iter().any(|l| l.contains("#0.0 boom supervised: trapped")), "{:?}", c.err);
    assert!(c.err.iter().any(|l| l.contains("#0 main: ok (result 16)")), "{:?}", c.err);
}

#[test]
fn a_missing_replay_file_is_a_usage_error() {
    let mut a = args(Sched::Det, &["host:iso@1"]);
    a.replay = Some(std::path::PathBuf::from("/nonexistent/oxi-choice-log"));
    let c = collect(&module("plain"), &cfg(), &a);
    assert_eq!(c.code, crate::check::EXIT_FATAL);
    assert!(c.err[0].starts_with("error: --replay"), "{:?}", c.err);
}

#[test]
fn the_runtime_table_of_oxi_toml_turns_the_choice_log_off() {
    let m = |extra: &str| crate::manifest::parse_manifest(&format!("[package]\nname = \"a\"\nversion = \"0.1.0\"\n{extra}"));
    assert_eq!(m("").unwrap().choice_log, None);
    assert_eq!(m("[runtime]\nchoice_log = false\n").unwrap().choice_log, Some(false));
    assert_eq!(m("[runtime]\nchoice_log = true\n").unwrap().choice_log, Some(true));
    assert!(m("[runtime]\nchoice_log = \"no\"\n").is_err());
    // an unknown key of `[runtime]` is a note, not an error
    assert!(m("[runtime]\nchoice_log = false\nother = 1\n").is_ok());
}

#[test]
fn connection_limits_can_only_lower_what_the_operator_allows() {
    use crate::isorun::child_limits;
    use crate::manifest::ConnectionLimits;
    use oxiscript_runtime::{HostOptions, Limits};
    let root = Limits { fuel_per_call: 1_000_000, max_memory_pages: 64, ..Limits::default() };
    let opts = HostOptions::default();
    // no `[limits.connection]`: children run as the root does, the program's request applies to them
    let (l, o, t) = child_limits(&root, &opts, None);
    assert_eq!((l.fuel_per_call, l.max_memory_pages), (1_000_000, 64));
    assert!(o.is_none() && t.is_none());
    // lower values are taken, the program's own request is ignored for children
    let c = ConnectionLimits { fuel: Some(5000), memory_mib: Some(2), time_ms: Some(250) };
    let (l, o, t) = child_limits(&root, &opts, Some(&c));
    assert_eq!((l.fuel_per_call, l.max_memory_pages), (5000, 32));
    assert_eq!(l.call_wall_micros, 250_000);
    assert!(o.unwrap().ignore_limit_requests);
    assert_eq!(t, Some(std::time::Duration::from_millis(250)));
    // higher values are lowered to the operator's maximum
    let c = ConnectionLimits { fuel: Some(u64::MAX / 2), memory_mib: Some(4096), time_ms: None };
    let (l, _, t) = child_limits(&root, &opts, Some(&c));
    assert_eq!((l.fuel_per_call, l.max_memory_pages), (1_000_000, 64));
    assert_eq!(t, None);
}

// ---- G2: a supervised failure is a value, `Err(IsolateFailed { .. })`, in a program compiled from `.oxs` ----

/// Compiles `src` and adds the `oxi.isolates` section naming `entries` (the compiler emits none yet, so the
/// entries of a compiled module are numbered by the test, like a hand-written module).
fn compile_with_entries(src: &str, entries: &[&str]) -> Vec<u8> {
    let path = std::path::Path::new("g2.oxs");
    let opts = oxiscript_check::CheckOptions { hosts: crate::project::builtin_hosts(), ..oxiscript_check::CheckOptions::default() };
    let entry = crate::project::Entry { path, src: src.to_string() };
    let (mut wasm, _) = crate::project::compile_entry_with_runtime_diagnostics(&entry, &opts, Target::default(), None, None).unwrap_or_else(|d| panic!("{d:?}"));
    let leb = |mut n: usize, out: &mut Vec<u8>| loop {
        let b = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    };
    let name = b"oxi.isolates";
    let data = entries.iter().map(|e| format!("{e}\n")).collect::<String>();
    let mut payload = Vec::new();
    leb(name.len(), &mut payload);
    payload.extend_from_slice(name);
    payload.extend_from_slice(data.as_bytes());
    wasm.push(0);
    leb(payload.len(), &mut wasm);
    wasm.extend_from_slice(&payload);
    wasm
}

const FAILED_PROGRAM: &str = r#"import { Log } from "host:log";
import { Iso, IsolateFailed, FailureReason } from "host:iso";

function why(r: FailureReason): string {
  switch (r) {
    case FailureReason.Trapped:
      return "trapped";
    case FailureReason.OutOfFuel:
      return "out of fuel";
    case FailureReason.OutOfMemory:
      return "out of memory";
    case FailureReason.TimeLimit:
      return "time limit";
    case FailureReason.Cancelled:
      return "cancelled";
    case FailureReason.Panic:
      return "panic";
    case FailureReason.Refused:
      return "refused";
  }
}

async function start(log: Log, iso: Iso, entry: i32, arg: i32): void {
  const made = iso.channel(1);
  switch (made.kind) {
    case "err":
      log.write(4, "no channel");
    case "ok": {
      const r = await iso.start_supervised_async(entry, made.value, 0, arg);
      switch (r.kind) {
        case "ok":
          log.write(2, `ok ${r.value}`);
        case "err": {
          const e: IsolateFailed = r.error;
          log.write(2, `${why(e.reason)}|${e.path}|${e.name}|${e.message}|${e.id}|${e.report ?? "none"}`);
        }
      }
    }
  }
}

export async function main(log: Log, iso: Iso): void {
  await start(log, iso, 0, 2147483647);
  await start(log, iso, 1, 5);
  await start(log, iso, 9, 0);
}

// entry 0: an integer overflow traps; entry 1: returns
@host
export function boom(arg: i32): i32 {
  return arg + 1;
}

@host
export function fine(arg: i32): i32 {
  return arg + 1;
}
"#;

#[test]
fn a_program_compiled_from_oxs_gets_the_supervised_failure_as_a_value_on_every_scheduler() {
    let wasm = compile_with_entries(FAILED_PROGRAM, &["boom", "fine"]);
    let dir = std::env::temp_dir().join(format!("oxi-g2-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log_path = dir.join("choice-for-test.log");
    let mut texts = Vec::new();
    for sched in [Sched::Det, Sched::Par(1), Sched::Par(4)] {
        let mut a = args(sched, &["host:iso@1"]);
        a.save_on_failure = Some(log_path.clone());
        let r = collect(&wasm, &cfg(), &a);
        // the children run the same `main` and their own calls are denied ("no channel"): only the root's lines count
        let lines: Vec<String> = r.log.iter().map(|l| l.msg.clone()).filter(|m| m != "no channel").collect();
        assert_eq!(lines.len(), 3, "{sched:?}: {lines:?} {:?}", r.err);
        // child 0 traps on the overflow: reason Trapped, the path and the name, the engine's message, id 0, and
        // the choice log path the embedder gave (Q4)
        assert!(lines[0].starts_with("trapped|0.0|boom|OXS-E0425: trap "), "{sched:?}: {lines:?} {:?}", r.err);
        assert!(lines[0].ends_with(&format!("|0|{}", log_path.display())), "{sched:?}: {lines:?}");
        // child 1 returns normally: its result (arg + 1)
        assert_eq!(lines[1], "ok 6", "{sched:?}: {lines:?}");
        // entry 9 does not exist: the start is refused, nothing ran: no pull, so empty strings, id -1 and no log
        assert_eq!(lines[2], "refused||||-1|none", "{sched:?}: {lines:?}");
        // the choice log was saved because an isolate failed, and the run said so
        assert!(r.err.iter().any(|l| l.starts_with("note: an isolate failed: the choice log was saved to ")), "{:?}", r.err);
        assert!(log_path.exists());
        let _ = std::fs::remove_file(&log_path);
        texts.push(lines);
    }
    let _ = std::fs::remove_dir(&dir);
    assert!(texts.windows(2).all(|w| w[0] == w[1]), "the program saw different failures under different schedulers: {texts:?}");
}
