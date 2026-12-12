//! F3 (stage 8.4): `oxi run` for programs that use isolates, the new flags, `[runtime]` in `oxi.toml`, the
//! awaitable channel members in `oxi check`, and `std/supervise` end to end. The kill switch itself is
//! tested with hand-written modules in `src/isorun_tests.rs`; starting isolates from `.oxs` source is
//! `tests/servers_g3.rs` (G3).
#![allow(clippy::pedantic)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-iso-f3-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn oxi(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxi")).args(args).current_dir(dir).env("NO_COLOR", "1").output().unwrap()
}

fn text(o: &Output) -> (String, String) {
    (String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

const START: &str = r#"import { Log } from "host:log";
import { Iso } from "host:iso";

async function go(log: Log, iso: Iso): Result<i32, i32> {
  const ch = iso.channel(2)?;
  const v = await iso.start_async(0, ch, 0, 5)?;
  log.write(2, `child result ${v}`);
  return Ok(v);
}

export async function main(log: Log, iso: Iso): void {
  const r = await go(log, iso);
  switch (r.kind) {
    case "ok":
      log.write(2, "done");
    case "err":
      log.write(2, `start refused: ${r.error}`);
  }
}
"#;

#[test]
fn a_program_that_imports_host_iso_runs_as_a_network_under_every_scheduler() {
    let d = tmp("run");
    std::fs::write(d.join("main.oxs"), START).unwrap();
    for sched in ["det", "par", "par:1", "par:4"] {
        let o = oxi(&["run", "main.oxs", "--sched", sched, "-v"], &d);
        let (out, err) = text(&o);
        assert_eq!(o.status.code(), Some(0), "{sched}: {err}");
        // there is no entry 0 in a module without an `oxi.isolates` section: the start is refused with 22 (BadEntry)
        assert!(out.contains("start refused: 22"), "{sched}: {out} {err}");
        // `-v` prints the per-isolate counters
        assert!(err.contains("#0 main: ok (result 0); fuel "), "{sched}: {err}");
    }
    // the default scheduler is `det`
    assert_eq!(oxi(&["run", "main.oxs"], &d).status.code(), Some(0));
}

#[test]
fn the_flags_are_checked() {
    let d = tmp("flags");
    std::fs::write(d.join("main.oxs"), START).unwrap();
    for bad in ["par:0", "par:65", "pool", "det:1"] {
        let o = oxi(&["run", "main.oxs", "--sched", bad], &d);
        assert_eq!(o.status.code(), Some(2), "{bad}");
        assert!(text(&o).1.contains("--sched takes `det`, `par` or `par:N`"), "{bad}");
    }
    let o = oxi(&["run", "main.oxs", "--replay", "does-not-exist.log"], &d);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o).1.contains("--replay"));
    // a program without isolates refuses the isolate flags instead of ignoring them
    std::fs::write(d.join("plain.oxs"), "import { Log } from \"host:log\";\n\nexport function main(log: Log): void {\n  log.write(2, \"hi\");\n}\n").unwrap();
    let o = oxi(&["run", "plain.oxs", "--sched", "par"], &d);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o).1.contains("for programs that use isolates"));
    assert_eq!(oxi(&["run", "plain.oxs"], &d).status.code(), Some(0));
}

#[test]
fn the_choice_log_is_written_on_request_and_oxi_toml_can_turn_recording_off() {
    let d = tmp("log");
    std::fs::write(d.join("main.oxs"), START).unwrap();
    let o = oxi(&["run", "main.oxs", "--choice-log", "run.choices"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o).1);
    let log = std::fs::read_to_string(d.join("run.choices")).unwrap();
    assert!(log.starts_with("oxi-choice-log 1"), "{log}");
    // replaying the file is accepted (no choices were made, so nothing diverges)
    let o = oxi(&["run", "main.oxs", "--replay", "run.choices"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o).1);
    // a garbage replay file is a usage error
    std::fs::write(d.join("bad.choices"), "not a log").unwrap();
    assert_eq!(oxi(&["run", "main.oxs", "--replay", "bad.choices"], &d).status.code(), Some(2));
    // [runtime] choice_log = false: the log is empty
    std::fs::write(d.join("oxi.toml"), "[package]\nname = \"p\"\nversion = \"0.1.0\"\nneeds = [\"host:log@1\", \"host:iso@1\"]\n\n[runtime]\nchoice_log = false\n").unwrap();
    let o = oxi(&["run", "main.oxs", "--choice-log", "off.choices"], &d);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o).1);
    let off = std::fs::read_to_string(d.join("off.choices")).unwrap();
    assert_eq!(off.lines().count(), 1, "{off}");
}

#[test]
fn channel_operations_check_with_await() {
    let d = tmp("check");
    let src = r#"import { Tx } from "host:tx";
import { Rx } from "host:rx";

export async function pump(tx: Tx, rx: Rx): Result<i32, i32> {
  await tx.send_async([1, 2, 3])?;
  const item = await rx.recv_async();
  switch (item.kind) {
    case "ok":
      return Ok(item.value.length as i32);
    case "err":
      return Err(item.error);
  }
}
"#;
    std::fs::write(d.join("chan.oxs"), src).unwrap();
    let o = oxi(&["check", "chan.oxs"], &d);
    assert_eq!(o.status.code(), Some(0), "{:?}", text(&o));
}

#[test]
fn std_supervise_decides_and_runs() {
    let d = tmp("sup");
    let src = r#"import { Log } from "host:log";
import { failureOf, reasonName, restart, ignore, escalate, Decision } from "std/supervise";

function word(d: Decision): string {
  switch (d.kind) {
    case "restart":
      return "restart";
    case "ignore":
      return "ignore";
    case "escalate":
      return "escalate";
  }
}

export function main(log: Log): void {
  // a failure status of a supervised start: reason 16 (trapped) and failure id 3
  const f = failureOf(16 + 256 * 3);
  log.write(2, `${reasonName(f.reason)} #${f.id}`);
  const sup = restart(2, 1000);
  log.write(2, word(sup.decide(0)));
  log.write(2, word(sup.decide(100)));
  log.write(2, word(sup.decide(200)));
  log.write(2, word(sup.decide(1500)));
  log.write(2, word(ignore().decide(0)));
  log.write(2, word(escalate().decide(0)));
}
"#;
    std::fs::write(d.join("main.oxs"), src).unwrap();
    let o = oxi(&["run", "main.oxs"], &d);
    let (out, err) = text(&o);
    assert_eq!(o.status.code(), Some(0), "{err}");
    // two restarts fit in the 1000 ms window, the third escalates, after the window has passed one restarts again
    assert_eq!(out.lines().collect::<Vec<_>>(), ["trapped #3", "restart", "restart", "escalate", "restart", "ignore", "escalate"], "{out}");
}

#[test]
fn a_network_root_that_waits_for_a_timer_is_not_finished_early_nor_a_deadlock() {
    let d = tmp("timer");
    let src = r#"import { Log } from "host:log";
import { Iso } from "host:iso";
import { Timer } from "host:timer";

async function go(log: Log, t: Timer): Result<i32, i32> {
  log.write(2, "before");
  await t.sleep_async(120)?;
  log.write(2, "after");
  return Ok(1);
}

export async function main(log: Log, iso: Iso, t: Timer): void {
  const r = await go(log, t);
  switch (r.kind) {
    case "ok":
      log.write(2, "ok");
    case "err":
      log.write(2, `err ${r.error}`);
  }
}
"#;
    std::fs::write(d.join("main.oxs"), src).unwrap();
    for sched in ["det", "par:2"] {
        let o = oxi(&["run", "main.oxs", "--sched", sched], &d);
        let (out, err) = text(&o);
        assert_eq!(o.status.code(), Some(0), "{sched}: {err}");
        assert_eq!(out.lines().collect::<Vec<_>>(), ["before", "after", "ok"], "{sched}: {err}");
    }
}

#[test]
fn a_network_root_parked_in_an_accept_gets_its_timeout_not_a_silent_exit() {
    // regression: the net/proc/fs capabilities did not report their operations as pending, so the root was
    // finished while it waited (no output at all, exit 0)
    let d = tmp("accept");
    let src = r#"import { Log } from "host:log";
import { Iso } from "host:iso";
import { Net } from "host:net";

async function go(log: Log, net: Net): Result<i32, i32> {
  const l = net.listen(0)?;
  const c = await net.accept_async(l, 200);
  switch (c.kind) {
    case "ok":
      log.write(2, "accepted");
    case "err":
      log.write(2, `accept status ${c.error}`);
  }
  return Ok(1);
}

export async function main(log: Log, iso: Iso, net: Net): void {
  const r = await go(log, net);
  switch (r.kind) {
    case "ok":
      log.write(2, "ok");
    case "err":
      log.write(2, `err ${r.error}`);
  }
}
"#;
    std::fs::write(d.join("main.oxs"), src).unwrap();
    // an unlikely fixed port on loopback: the test only needs the grant, nobody connects
    let o = oxi(&["run", "main.oxs", "--allow-listen", "127.0.0.1:18461"], &d);
    let (out, err) = text(&o);
    assert_eq!(o.status.code(), Some(0), "{err}");
    assert_eq!(out.lines().collect::<Vec<_>>(), ["accept status 18", "ok"], "{err}");
}

#[test]
fn a_trap_in_the_root_of_a_network_is_reported_as_the_programs_own_stop() {
    let d = tmp("root");
    // `main` waits for a timer, then indexes past the end of an array: it traps after the first turn (a trap in
    // a synchronous `main` stops the start-up instead), so the network stops with the root as the failed isolate
    let src = r#"import { Log } from "host:log";
import { Iso } from "host:iso";
import { Timer } from "host:timer";

async function go(t: Timer): Result<i32, i32> {
  await t.sleep_async(1)?;
  const xs: i32[] = [];
  return Ok(xs[3]);
}

export async function main(log: Log, iso: Iso, t: Timer): void {
  const _r = await go(t);
  log.write(2, "not reached");
}
"#;
    std::fs::write(d.join("main.oxs"), src).unwrap();
    let o = oxi(&["run", "main.oxs"], &d);
    let (out, err) = text(&o);
    assert_eq!(o.status.code(), Some(4), "{err}");
    assert!(!out.contains("not reached"), "{out}");
    assert!(err.contains("error[OXS-E0889]: the root isolate (the program's `main`) stopped (trapped)"), "{err}");
    // `main` cannot be supervised: no advice to do so
    assert!(!err.contains("start_supervised_async") && !err.contains("hint:"), "{err}");
}
