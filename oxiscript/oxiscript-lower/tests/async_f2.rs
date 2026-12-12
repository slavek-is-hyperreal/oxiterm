#![allow(clippy::needless_raw_string_hashes, clippy::pedantic)]
//! Stage 8.4 step F2: a chain of awaited async calls does not nest the Wasm stack per level (trampoline), `defer`
//! runs at the end of its block (also in ordinary functions), `let x: T;` can live across an `await`.
mod common;
use common::*;

fn big() -> oxiscript_runtime::Limits {
    oxiscript_runtime::Limits { fuel_per_call: 20_000_000_000, ..Default::default() }
}

fn settle(p: &mut Prog) {
    for _ in 0..100_000 {
        if p.rt.tick(1_000_000).unwrap() != 1_000_000 {
            return;
        }
    }
    panic!("the run queue never emptied");
}

fn run(src: &str, want: &[&str]) {
    let mut p = Prog::from_wasm_limits(compile(src), big());
    settle(&mut p);
    let want_vec: Vec<String> = want.iter().map(|s| (*s).to_string()).collect();
    assert_eq!(p.log(), want_vec, "log of:\n{src}");
    p.finish();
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

fn with_yield(body: &str, want: &[&str]) {
    run(&format!("import {{ Log }} from \"host:log\";\n{YIELD}\n{body}"), want);
}

fn try_run(src: &str) -> Result<Vec<String>, String> {
    let wasm = compile(src);
    let env = env_with_limits(big());
    let mut rt = env.host.instantiate(&wasm, oxiscript_runtime::Grants::all()).map_err(|e| e.to_string())?;
    for _ in 0..1_000_000 {
        match rt.tick(1_000_000) {
            Ok(1_000_000) => {}
            Ok(_) => break,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(env.sink.lines().into_iter().map(|l| l.msg).collect())
}

fn chain_src(n: u32) -> String {
    format!("import {{ Log }} from \"host:log\";\n{YIELD}\nasync function depth(n: i32): i32 {{\n  if (n === 0) {{\n    await pause();\n    return 0;\n  }}\n  return (await depth(n - 1)) + 1;\n}}\nexport async function main(log: Log): void {{\n  const d = await depth({n});\n  log.write(2, `depth ${{d}}`);\n}}\n")
}

// ------------------------------------------------------------------ the await trampoline

#[test]
fn an_await_chain_is_deeper_than_ordinary_recursion() {
    // ordinary calls stop at 512 frames (OXS-E0421); an awaited chain used to stop at about 200 levels
    for n in [100u32, 500, 2000] {
        assert_eq!(try_run(&chain_src(n)).unwrap(), vec![format!("depth {n}")], "n = {n}");
    }
}

#[test]
#[ignore = "about 90 s in a debug build: run with --ignored"]
fn the_limit_of_an_await_chain_is_a_clear_error() {
    // the callee of every 64th await is a scheduler task of its own; the scheduler holds at most 1024 tasks, so the
    // limit is about 64 * 1022 levels, reported as the scheduler's out-of-memory trap, never a Wasm stack overflow
    let e = try_run(&chain_src(70_000)).expect_err("70000 levels cannot fit");
    eprintln!("limit error: {e}");
    assert!(e.contains("OutOfMemory") || e.contains("out of memory") || e.contains("E0425"), "{e}");
    assert!(!e.contains("StackOverflow"), "{e}");
}

#[test]
fn a_deep_await_chain_is_cancelled_by_the_exit_of_its_scope() {
    // the body leaves through `?` with the child still running: the scope exit cancels the whole chain
    with_yield(
        r#"function fails(): Result<i32, string> {
  return Err("early");
}
async function depth(log: Log, n: i32): Result<i32, string> {
  if (n === 0) {
    defer {
      log.write(2, "leaf cancelled");
    }
    await forever();
    return Ok(0);
  }
  const r = await depth(log, n - 1)?;
  return Ok(r + 1);
}
export async function main(log: Log): void {
  const r = await tryScope(async (s: TryScope<string>): Result<i32, string> => {
    const t = s.spawn(depth(log, 2000));
    for (const i of range(0, 200)) {
      await pause();
    }
    log.write(2, "leaving the scope");
    fails()?;
    const w = await t?;
    return Ok(w);
  });
  switch (r.kind) {
    case "ok":
      log.write(2, "ok");
    case "err":
      log.write(2, `after ${r.error}`);
  }
}
"#,
        &["leaving the scope", "leaf cancelled", "after early"],
    );
}

#[test]
fn a_deep_await_chain_is_cancelled_by_t_cancel_and_the_tasks_are_freed() {
    with_yield(
        r#"async function depth(n: i32): i32 {
  if (n === 0) {
    await forever();
    return 0;
  }
  return (await depth(n - 1)) + 1;
}
export async function main(log: Log): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(depth(1500));
    await pause();
    t.cancel();
    await pause();
    log.write(2, "cancelled");
  });
  // the same again: the cancelled chain left no task behind
  await scope(async (s: Scope): void => {
    const t = s.spawn(depth(1500));
    await pause();
    t.cancel();
  });
  log.write(2, "done");
}
"#,
        &["cancelled", "done"],
    );
}

#[test]
fn a_fail_fast_scope_deep_inside_a_chain_cancels_the_chain_it_waits_on() {
    with_yield(
        r#"async function bad(): Result<i32, string> {
  await pause();
  return Err("boom");
}
async function slow(n: i32): Result<i32, string> {
  if (n === 0) {
    await forever();
    return Ok(0);
  }
  const r = await slow(n - 1)?;
  return Ok(r + 1);
}
async function inner(n: i32): Result<i32, string> {
  if (n > 0) {
    const r = await inner(n - 1)?;
    return Ok(r + 1);
  }
  return await tryScope(async (s: TryScope<string>): Result<i32, string> => {
    const t = s.spawn(bad());
    const v = await slow(300)?;
    const w = await t?;
    return Ok(v + w);
  });
}
export async function main(log: Log): void {
  const r = await inner(150);
  switch (r.kind) {
    case "ok":
      log.write(2, "ok");
    case "err":
      log.write(2, `err ${r.error}`);
  }
}
"#,
        &["err boom"],
    );
}

#[test]
fn awaiting_in_a_loop_over_deep_calls_keeps_the_depth_balanced() {
    // the inline-depth counter must come back to zero after every await, or the next chain would trampoline early
    with_yield(
        r#"async function depth(n: i32): i32 {
  if (n === 0) {
    return 0;
  }
  return (await depth(n - 1)) + 1;
}
export async function main(log: Log): void {
  let total = 0;
  for (const i of range(0, 50)) {
    total = total + (await depth(100));
  }
  log.write(2, `${total}`);
}
"#,
        &["5000"],
    );
}

#[test]
fn async_recursion_deeper_than_sync_recursion() {
    run(
        r#"import { Log } from "host:log";
function sync(n: i32): i32 {
  if (n === 0) {
    return 0;
  }
  return sync(n - 1) + 1;
}
async function viaAwait(n: i32): i32 {
  if (n === 0) {
    return 0;
  }
  return (await viaAwait(n - 1)) + 1;
}
export async function main(log: Log): void {
  const a = sync(400);
  const b = await viaAwait(1000);
  log.write(2, `${a} ${b}`);
}
"#,
        &["400 1000"],
    );
}
