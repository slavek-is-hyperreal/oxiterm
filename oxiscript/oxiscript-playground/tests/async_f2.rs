#![allow(clippy::pedantic, clippy::needless_raw_string_hashes)]
//! Stage 8.4 step F2: async programs on the playground engine (the run path of `oxi run` and the playground page).
//!
//! * without timers: `run_json` / `run_wasm` must drive the scheduler, so an `async` main finishes;
//! * with `host:timer` (granted by the embedder, never by a page): `run_wasm_cfg` with a `TimerControl` pumps
//!   timers and operations until none is left. The clock here is a `VirtualClock` advanced by a helper thread to the
//!   next deadline the control reports, so the test is deterministic in virtual time and takes no real time.
use oxiscript_abi::idl;
use oxiscript_lower::{compile_source, Options};
use oxiscript_playground::run::{run_json, run_wasm_cfg, RunConfig, RunReport};
use oxiscript_runtime::caps::timer::{TimerControl, TimerProvider, VirtualClock};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const YIELD: &str = r#"
async function nop(): void {
}
async function pause(): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(nop());
    await t;
  });
}
"#;

fn json_lines(v: &Value) -> Vec<String> {
    v["lines"].as_array().unwrap().iter().map(|l| l["msg"].as_str().unwrap().to_string()).collect()
}

#[test]
fn an_async_main_finishes_on_the_playground_without_timers() {
    let src = format!(
        r#"import {{ Log }} from "host:log";
{YIELD}
async function depth(n: i32): i32 {{
  if (n === 0) {{
    await pause();
    return 0;
  }}
  return (await depth(n - 1)) + 1;
}}
export async function main(log: Log): void {{
  log.write(2, "start");
  const d = await depth(2000);
  await scope(async (s: Scope): void => {{
    const a = s.spawn(depth(10));
    const b = s.spawn(depth(20));
    log.write(2, `children ${{(await a) + (await b)}}`);
  }});
  log.write(2, `depth ${{d}}`);
}}
"#
    );
    let v: Value = serde_json::from_str(&run_json(&src, 50_000_000)).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["stop"].is_null(), "{v}");
    assert_eq!(json_lines(&v), vec!["start", "children 30", "depth 2000"], "{v}");
}

fn timer_run(src: &str) -> (RunReport, u64) {
    let mut ifs = idl::parse(idl::EXAMPLE_LOG_IDL).unwrap();
    ifs.extend(idl::parse(idl::TIMER_IDL).unwrap());
    let wasm = compile_source(src, &ifs, &Options { target: oxiscript_abi::target::Target::Server, ..Options::default() }).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let clock = VirtualClock::new(0);
    let timer = Arc::new(TimerProvider::virtual_clock(clock.clone()));
    let ctrl: TimerControl = timer.control();
    let mut cfg = RunConfig::new(50_000_000, oxiscript_abi::target::Target::Server);
    cfg.extra_providers.push(timer);
    cfg.timer_control = Some(ctrl.clone());
    // the virtual clock only moves when somebody moves it: this thread jumps to the next deadline
    let stop = Arc::new(AtomicBool::new(false));
    let driver = {
        let (stop, clock, ctrl) = (Arc::clone(&stop), clock.clone(), ctrl.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                if let Some(d) = ctrl.next_deadline_ms() {
                    clock.advance_to(d);
                }
                std::thread::sleep(std::time::Duration::from_micros(200));
            }
        })
    };
    let report = run_wasm_cfg(&wasm, &cfg);
    stop.store(true, Ordering::SeqCst);
    driver.join().unwrap();
    (report, clock.now_ms())
}

#[test]
fn timers_sleeps_select_and_cancellation_run_on_the_playground_engine() {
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
async function deepSleep(timer: Timer, n: i32): Result<i32, i32> {
  if (n === 0) {
    await timer.sleep_async(30)?;
    return Ok(0);
  }
  const r = await deepSleep(timer, n - 1)?;
  return Ok(r + 1);
}
export async function main(log: Log, timer: Timer): void {
  log.write(2, "start");
  await timer.sleep_async(50);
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
      case _ = await slow:
        log.write(2, "slow finished");
    }
  });
  const r = await deepSleep(timer, 1000);
  switch (r.kind) {
    case "ok":
      log.write(2, `deep ${r.value}`);
    case "err":
      log.write(4, `deep failed ${r.error}`);
  }
}
"#;
    let (report, end_ms) = timer_run(src);
    assert!(report.stop.is_none(), "{:?}", report.stop);
    let lines: Vec<String> = report.lines.iter().map(|l| l.msg.clone()).collect();
    assert_eq!(lines, vec!["start", "a woke", "a cleanup", "b cleanup", "slow cleanup", "timeout", "deep 1000"], "{lines:?}");
    // (a `select` cancels its losers before the winner's arm runs: "slow cleanup" precedes "timeout")
    // 50 + 100 + 20 + 30 virtual ms; the cancelled sleeps (10000, 5000) never run to their deadline
    assert_eq!(end_ms, 200, "virtual end time");
}

#[test]
fn an_async_program_that_never_ends_is_stopped_by_the_fuel_budget_on_the_playground() {
    let src = format!(
        r#"import {{ Log }} from "host:log";
{YIELD}
async function forever(): void {{
  while (true) {{
    await pause();
  }}
}}
export async function main(log: Log): void {{
  log.write(2, "start");
  await forever();
}}
"#
    );
    let v: Value = serde_json::from_str(&run_json(&src, 2_000_000)).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(json_lines(&v), vec!["start"], "{v}");
    assert_eq!(v["stop"]["code"], "OXS-E0420", "{v}");
}
