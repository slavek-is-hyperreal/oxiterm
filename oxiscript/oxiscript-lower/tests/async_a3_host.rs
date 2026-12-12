#![allow(clippy::pedantic, clippy::needless_raw_string_hashes)]
//! A3 x A4: awaiting host:timer operations (`sleep_async`) through the lowered state machines.
mod common;
use oxiscript_abi::idl;
use oxiscript_lower::{compile_source, Options};
use oxiscript_runtime::caps::log::{LogLimits, LogProvider, LogSink};
use oxiscript_runtime::caps::timer::{drive_virtual_clock, TimerProvider, VirtualClock};
use oxiscript_runtime::{Grants, Host, Limits};
use std::sync::Arc;

fn run(src: &str, debug: bool) -> (Vec<String>, u64, i32) {
    let mut ifs = common::interfaces();
    ifs.extend(idl::parse(idl::TIMER_IDL).unwrap());
    let wasm = compile_source(src, &ifs, &Options { target: common::test_target(), debug_runtime: debug, ..Options::default() }).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let host = Host::with_options(Limits::default(), common::test_host_options());
    let sink = LogSink::new(512);
    let clock = VirtualClock::new(0);
    let timer = Arc::new(TimerProvider::virtual_clock(clock.clone()));
    let ctrl = timer.control();
    host.register(Arc::new(LogProvider::new(Arc::clone(&sink), LogLimits::default()))).unwrap();
    host.register(timer).unwrap();
    let mut rt = host.instantiate(&wasm, Grants::all()).expect("instantiate");
    drive_virtual_clock(&mut rt, &ctrl, &clock, 1000).unwrap();
    assert_eq!(ctrl.pending_count(), 0);
    let live = rt.deinit().unwrap();
    (sink.lines().into_iter().map(|l| l.msg).collect(), clock.now_ms(), live)
}

#[test]
#[ignore = "needs step A4: the `sleep_async` member and `TIMER_IDL` with `async fn` (run after merging t2-a4, then drop the ignore)"]
fn sleep_select_cancel_and_scope_with_timers() {
    let src = r#"import { Log } from "host:log";
import { Timer } from "host:timer";
async function napper(log: Log, timer: Timer, name: string, ms: u32): Result<void, i32> {
  defer {
    log.write(2, `${name} cleanup`);
  }
  await timer.sleep_async(ms)?;
  log.write(2, `${name} woke`);
  return Ok();
}
export async function main(log: Log, timer: Timer): void {
  log.write(2, "start");
  const r = await timer.sleep_async(50);
  switch (r.kind) {
    case "ok":
      log.write(2, "slept");
    case "err":
      log.write(4, `sleep failed ${r.error}`);
  }
  await scope(async (s: Scope): void => {
    const a = s.spawn(napper(log, timer, "a", 100));
    const b = s.spawn(napper(log, timer, "b", 10000));
    await a;
    b.cancel();
  });
  await scope(async (s: Scope): void => {
    const slow = s.spawn(napper(log, timer, "slow", 5000));
    select {
      case _ = await timer.sleep_async(20):
        log.write(2, "timeout");
      case w = await slow:
        log.write(2, "slow done");
    }
  });
  log.write(2, "end");
}
"#;
    for debug in [false, true] {
        let (log, now, live) = run(src, debug);
        assert_eq!(log, ["start", "slept", "a woke", "a cleanup", "b cleanup", "slow cleanup", "timeout", "end"], "debug={debug}");
        assert_eq!(now, 170);
        assert_eq!(live, 0, "leak");
    }
}

#[test]
#[ignore = "needs step A4: the `sleep_async` member and `TIMER_IDL` with `async fn` (run after merging t2-a4, then drop the ignore)"]
fn shutdown_cancels_operations_still_in_flight() {
    let src = r#"import { Log } from "host:log";
import { Timer } from "host:timer";
export async function main(log: Log, timer: Timer): void {
  log.write(2, "waiting");
  const r = await timer.sleep_async(100000);
  log.write(2, "never");
}
"#;
    for debug in [false, true] {
        let mut ifs = common::interfaces();
        ifs.extend(idl::parse(idl::TIMER_IDL).unwrap());
        let wasm = compile_source(src, &ifs, &Options { target: common::test_target(), debug_runtime: debug, ..Options::default() }).unwrap();
        let host = Host::with_options(Limits::default(), common::test_host_options());
        let sink = LogSink::new(64);
        let clock = VirtualClock::new(0);
        let timer = Arc::new(TimerProvider::virtual_clock(clock.clone()));
        let ctrl = timer.control();
        host.register(Arc::new(LogProvider::new(Arc::clone(&sink), LogLimits::default()))).unwrap();
        host.register(timer).unwrap();
        let mut rt = host.instantiate(&wasm, Grants::all()).expect("instantiate");
        assert_eq!(ctrl.pending_count(), 1);
        // close the instance while the sleep is in flight: deinit cancels the task, which cancels the operation
        let live = rt.deinit().unwrap();
        assert_eq!(live, 0, "leaked the completion closure (debug={debug})");
        assert_eq!(ctrl.pending_count(), 0);
        assert_eq!(sink.lines().into_iter().map(|l| l.msg).collect::<Vec<_>>(), ["waiting"]);
    }
}
