#![allow(clippy::needless_raw_string_hashes, clippy::pedantic)]
//! Stage 8.4 step F2: `defer` runs at the end of the enclosing BLOCK, last registered first, on every way out
//! (fall through, `return`, `?`, `break`, `continue`) and, in an async function, when the task is cancelled; it works
//! in ordinary functions too. `let x: T;` without initialiser can live across an `await`.
mod common;
use common::*;

fn settle(p: &mut Prog) {
    for _ in 0..100_000 {
        if p.rt.tick(1_000_000).unwrap() != 1_000_000 {
            return;
        }
    }
    panic!("the run queue never emptied");
}

fn run(src: &str, want: &[&str]) {
    let mut p = Prog::new(src);
    settle(&mut p);
    let want_vec: Vec<String> = want.iter().map(|s| (*s).to_string()).collect();
    assert_eq!(p.log(), want_vec, "log of:\n{src}");
    p.finish();
}

fn log_prog(body: &str, want: &[&str]) {
    run(&format!("import {{ Log }} from \"host:log\";\n{body}"), want);
}

const YIELD: &str = r#"
async function nop(): void {
}
async function pause(): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(nop());
    await t;
  });
}
async function forever(): void {
  while (true) {
    await pause();
  }
}
"#;

fn async_prog(body: &str, want: &[&str]) {
    run(&format!("import {{ Log }} from \"host:log\";\n{YIELD}\n{body}"), want);
}

#[test]
fn a_defer_in_a_sync_function_runs_at_the_end_of_its_block_last_first() {
    log_prog(
        r#"export function main(log: Log): void {
  defer {
    log.write(2, "outer");
  }
  {
    defer {
      log.write(2, "inner a");
    }
    defer {
      log.write(2, "inner b");
    }
    log.write(2, "in the block");
  }
  log.write(2, "after the block");
}
"#,
        &["in the block", "inner b", "inner a", "after the block", "outer"],
    );
}

#[test]
fn defer_sees_the_current_value_of_a_local_and_runs_after_the_return_value_is_computed() {
    log_prog(
        r#"function f(log: Log): i32 {
  let n = 1;
  defer {
    log.write(2, `defer sees ${n}`);
    n = 100;
  }
  n = 5;
  return n;
}
export function main(log: Log): void {
  log.write(2, `result ${f(log)}`);
}
"#,
        &["defer sees 5", "result 5"],
    );
}

#[test]
fn defer_runs_on_return_try_break_and_continue_and_once_per_iteration() {
    log_prog(
        r#"function g(n: i32): Result<i32, string> {
  if (n < 0) {
    return Err("negative");
  }
  return Ok(n);
}
function f(log: Log, n: i32): Result<i32, string> {
  defer {
    log.write(2, "f end");
  }
  for (const i of range(0, 4)) {
    defer {
      log.write(2, `iter ${i} end`);
    }
    if (i === 1) {
      continue;
    }
    if (i === 2) {
      break;
    }
    log.write(2, `body ${i}`);
  }
  const r = g(n)?;
  {
    defer {
      log.write(2, "tail block end");
    }
    if (r === 7) {
      return Ok(70);
    }
  }
  return Ok(r);
}
export function main(log: Log): void {
  const a = f(log, 7);
  const b = f(log, -1);
  const c = f(log, 3);
  switch (c.kind) {
    case "ok":
      log.write(2, `c = ${c.value}`);
    case "err":
      log.write(2, c.error);
  }
}
"#,
        &[
            // f(7)
            "body 0", "iter 0 end", "iter 1 end", "iter 2 end", "tail block end", "f end",
            // f(-1): `?` leaves the function, the loop is long finished
            "body 0", "iter 0 end", "iter 1 end", "iter 2 end", "f end",
            // f(3)
            "body 0", "iter 0 end", "iter 1 end", "iter 2 end", "tail block end", "f end", "c = 3",
        ],
    );
}

#[test]
fn defer_in_a_closure_and_in_a_method() {
    log_prog(
        r#"class C {
  log: Log;
  constructor(log: Log) {
    this.log = log;
  }
  run(): void {
    const log = this.log;
    defer {
      log.write(2, "method end");
    }
    const f = (x: i32): i32 => {
      defer {
        log.write(2, `closure end ${x}`);
      }
      return x + 1;
    };
    log.write(2, `f = ${f(1)}`);
  }
}
export function main(log: Log): void {
  new C(log).run();
}
"#,
        &["closure end 1", "f = 2", "method end"],
    );
}

#[test]
fn an_async_defer_in_a_scope_body_runs_when_the_scope_body_ends_not_the_function() {
    async_prog(
        r#"export async function main(log: Log): void {
  defer {
    log.write(2, "main end");
  }
  await scope(async (s: Scope): void => {
    defer {
      log.write(2, "scope body end");
    }
    await pause();
    log.write(2, "in the scope body");
  });
  log.write(2, "after the scope");
}
"#,
        &["in the scope body", "scope body end", "after the scope", "main end"],
    );
}

#[test]
fn an_async_defer_runs_at_the_end_of_an_if_block_and_on_early_return() {
    async_prog(
        r#"async function f(log: Log, n: i32): i32 {
  defer {
    log.write(2, "f end");
  }
  if (n > 0) {
    defer {
      log.write(2, "if end");
    }
    await pause();
    if (n > 5) {
      defer {
        log.write(2, "nested end");
      }
      return n;
    }
    log.write(2, "if body done");
  }
  return 0;
}
export async function main(log: Log): void {
  const a = await f(log, 1);
  const b = await f(log, 9);
  log.write(2, `${a} ${b}`);
}
"#,
        &["if body done", "if end", "f end", "nested end", "if end", "f end", "0 9"],
    );
}

#[test]
fn a_cancelled_task_runs_the_defers_of_every_open_block_innermost_first_and_not_the_closed_ones() {
    async_prog(
        r#"async function worker(log: Log): void {
  defer {
    log.write(2, "worker end");
  }
  {
    defer {
      log.write(2, "closed block");
    }
  }
  if (true) {
    defer {
      log.write(2, "open block a");
    }
    defer {
      log.write(2, "open block b");
    }
    await forever();
  }
}
export async function main(log: Log): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(worker(log));
    await pause();
    await pause();
    log.write(2, "leaving");
    t.cancel();
  });
  log.write(2, "after");
}
"#,
        &["closed block", "leaving", "open block b", "open block a", "worker end", "after"],
    );
}

#[test]
fn a_defer_in_a_loop_body_of_an_async_function_runs_every_iteration() {
    async_prog(
        r#"export async function main(log: Log): void {
  for (const i of range(0, 3)) {
    defer {
      log.write(2, `end ${i}`);
    }
    await pause();
    if (i === 1) {
      continue;
    }
    log.write(2, `body ${i}`);
  }
}
"#,
        &["body 0", "end 0", "end 1", "body 2", "end 2"],
    );
}

// ------------------------------------------------------------------ `let x: T;` across an await

#[test]
fn a_declaration_without_initialiser_can_live_across_an_await() {
    async_prog(
        r#"struct P {
  x: i32;
  y: i32;
}
class K {
  n: i32;
  constructor(n: i32) {
    this.n = n;
  }
}
async function pick(flag: bool): string {
  let s: string;
  let p: P;
  let k: K;
  let a: i32[];
  let f: () => i32;
  await pause();
  if (flag) {
    s = "yes";
    p = { x: 1, y: 2 };
    k = new K(3);
    a = [4];
    f = (): i32 => 5;
  } else {
    s = "no";
    p = { x: 10, y: 20 };
    k = new K(30);
    a = [40];
    f = (): i32 => 50;
  }
  await pause();
  return `${s} ${p.x} ${k.n} ${a[0]} ${f()}`;
}
export async function main(log: Log): void {
  log.write(2, await pick(true));
  log.write(2, await pick(false));
}
"#,
        &["yes 1 3 4 5", "no 10 30 40 50"],
    );
}

#[test]
fn an_uninitialised_declaration_assigned_in_a_loop_across_awaits() {
    async_prog(
        r#"async function f(): string {
  let tail: string;
  for (const i of range(0, 3)) {
    await pause();
  }
  tail = "done";
  return tail;
}
export async function main(log: Log): void {
  log.write(2, await f());
}
"#,
        &["done"],
    );
}

#[test]
fn a_labelled_break_runs_the_defers_of_every_block_it_leaves() {
    log_prog(
        r#"export function main(log: Log): void {
  outer: for (const i of range(0, 3)) {
    defer {
      log.write(2, `iteration ${i} end`);
    }
    for (const j of range(0, 3)) {
      defer {
        log.write(2, `inner ${j} end`);
      }
      if (j === 1) {
        break outer;
      }
    }
  }
  log.write(2, "after");
}
"#,
        &["inner 0 end", "inner 1 end", "iteration 0 end", "after"],
    );
    async_prog(
        r#"export async function main(log: Log): void {
  outer: for (const i of range(0, 3)) {
    defer {
      log.write(2, `iteration ${i} end`);
    }
    for (const j of range(0, 3)) {
      defer {
        log.write(2, `inner ${j} end`);
      }
      await pause();
      if (j === 1) {
        break outer;
      }
    }
  }
  log.write(2, "after");
}
"#,
        &["inner 0 end", "inner 1 end", "iteration 0 end", "after"],
    );
}

#[test]
fn defer_in_a_switch_case_runs_only_on_the_path_that_registered_it() {
    log_prog(
        r#"function f(log: Log, n: i32): i32 {
  switch (n) {
    case 1:
      defer {
        log.write(2, "case 1 end");
      }
      log.write(2, "in case 1");
    case 2:
      defer {
        log.write(2, "case 2 end");
      }
      if (n === 2) {
        log.write(2, "leaving the switch from case 2");
      }
    default:
      log.write(2, "default");
  }
  return n;
}
export function main(log: Log): void {
  f(log, 1);
  f(log, 2);
  f(log, 3);
}
"#,
        &["in case 1", "case 1 end", "leaving the switch from case 2", "case 2 end", "default"],
    );
}

#[test]
fn defer_in_a_switch_case_in_an_async_function_after_an_await() {
    async_prog(
        r#"async function f(log: Log, n: i32): i32 {
  await pause();
  switch (n) {
    case 1:
      defer {
        log.write(2, "case 1 end");
      }
      await pause();
      log.write(2, "in case 1");
    case 2:
      defer {
        log.write(2, "case 2 end");
      }
      await pause();
      return 22;
    default:
      log.write(2, "default");
  }
  return n;
}
export async function main(log: Log): void {
  const a = await f(log, 1);
  const b = await f(log, 2);
  const c = await f(log, 3);
  log.write(2, `${a} ${b} ${c}`);
}
"#,
        &["in case 1", "case 1 end", "case 2 end", "default", "1 22 3"],
    );
}

#[test]
fn defer_in_a_select_arm_body() {
    async_prog(
        r#"async function slow(log: Log): i32 {
  defer {
    log.write(2, "slow cancelled");
  }
  await forever();
  return 1;
}
async function fast(): i32 {
  await pause();
  return 7;
}
export async function main(log: Log): void {
  select {
    case v = await slow(log):
      defer {
        log.write(2, "slow arm end");
      }
      log.write(2, `slow ${v}`);
    case v = await fast():
      defer {
        log.write(2, "fast arm end");
      }
      log.write(2, `fast ${v}`);
  }
  log.write(2, "after");
}
"#,
        &["slow cancelled", "fast 7", "fast arm end", "after"],
    );
}

#[test]
fn deinit_of_a_parked_deep_chain_leaves_nothing_behind() {
    // the instance is closed while 2000 levels are parked on `forever()`: `oxi_sched_deinit` cancels every task,
    // the segments' cancel closures go through `@async.cancel_task`; the debug runtime reports a leak or a double free
    let mut p = Prog::from_wasm_limits(
        compile(&format!(
            "import {{ Log }} from \"host:log\";\n{YIELD}\nasync function depth(log: Log, n: i32): i32 {{\n  if (n === 0) {{\n    defer {{\n      log.write(2, \"leaf\");\n    }}\n    await forever();\n    return 0;\n  }}\n  return (await depth(log, n - 1)) + 1;\n}}\nexport async function main(log: Log): void {{\n  const d = await depth(log, 2000);\n  log.write(2, `unreachable ${{d}}`);\n}}\n"
        )),
        oxiscript_runtime::Limits { fuel_per_call: 20_000_000_000, ..Default::default() },
    );
    for _ in 0..400 {
        p.rt.tick(1_000_000).unwrap();
    }
    p.finish();
    assert_eq!(p.log(), vec!["leaf".to_string()]);
}
