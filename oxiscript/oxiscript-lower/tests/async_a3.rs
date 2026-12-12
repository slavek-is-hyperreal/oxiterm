#![allow(clippy::needless_raw_string_hashes, clippy::pedantic)]
//! Stage 8.4 step A3: the state-machine transform. Programs that use `async` compile and run on wasmi.
mod common;
use common::*;

/// Run the scheduler until the run queue is empty (a turn polls at most 64 tasks; `oxi_tick` continues).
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

#[test]
fn async_main_awaits_nested_async_functions() {
    run(
        r#"import { Log } from "host:log";
async function add(a: i32, b: i32): i32 {
  return a + b;
}
async function twice(x: i32): i32 {
  const a = await add(x, 1);
  const b = await add(a, 2);
  return a + b;
}
export async function main(log: Log): void {
  const r = await twice(10);
  log.write(2, `r = ${r}`);
}
"#,
        &["r = 24"],
    );
}

#[test]
fn locals_live_across_a_suspension() {
    run(
        r#"import { Log } from "host:log";
struct P {
  x: i32;
  y: i32;
}
async function child(n: i32): i32 {
  return n + 1;
}
export async function main(log: Log): void {
  const r = await scope(async (s: Scope): string => {
    const name = "hello";
    const arr: i32[] = [1, 2, 3];
    let p: P = { x: 1, y: 2 };
    const t = s.spawn(child(10));
    const v = await t;
    p.x = p.x + v;
    arr.push(v);
    return `${name} ${arr.length} ${p.x} ${p.y}`;
  });
  log.write(2, r);
}
"#,
        &["hello 4 12 2"],
    );
}

#[test]
fn spawned_children_run_when_the_parent_suspends() {
    run(
        r#"import { Log } from "host:log";
async function child(log: Log, name: string, v: i32): i32 {
  log.write(2, `${name} runs`);
  return v * 2;
}
export async function main(log: Log): void {
  const r = await scope(async (s: Scope): i32 => {
    const a = s.spawn(child(log, "a", 1));
    const b = s.spawn(child(log, "b", 2));
    log.write(2, "spawned");
    const x = await a;
    const y = await b;
    return x + y;
  });
  log.write(2, `sum ${r}`);
}
"#,
        &["spawned", "a runs", "b runs", "sum 6"],
    );
}

#[test]
fn awaits_in_loops_and_branches() {
    run(
        r#"import { Log } from "host:log";
async function sq(n: i32): i32 {
  return n * n;
}
export async function main(log: Log): void {
  const total = await scope(async (s: Scope): i32 => {
    let total = 0;
    for (const i of range(0, 5)) {
      const t = s.spawn(sq(i));
      if (i % 2 === 0) {
        total = total + (await t);
      } else {
        total = total + (await t) + 100;
      }
    }
    return total;
  });
  log.write(2, `total ${total}`);
}
"#,
        &["total 230"],
    );
}

#[test]
fn question_mark_across_awaits() {
    run(
        r#"import { Log } from "host:log";
async function parse(n: i32): Result<i32, string> {
  if (n < 0) {
    return Err("neg");
  }
  return Ok(n * 2);
}
async function both(a: i32, b: i32): Result<i32, string> {
  const x = await parse(a)?;
  const y = await parse(b)?;
  return Ok(x + y);
}
export async function main(log: Log): void {
  const r1 = await both(1, 2);
  switch (r1.kind) {
    case "ok":
      log.write(2, `ok ${r1.value}`);
    case "err":
      log.write(4, r1.error);
  }
  const r2 = await both(1, -1);
  switch (r2.kind) {
    case "ok":
      log.write(2, `ok ${r2.value}`);
    case "err":
      log.write(4, r2.error);
  }
}
"#,
        &["ok 6", "neg"],
    );
}

#[test]
fn pending_values_and_async_arrows() {
    run(
        r#"import { Log } from "host:log";
async function add(a: i32, b: i32): i32 {
  return a + b;
}
export async function main(log: Log): void {
  const p = add(1, 2);
  const q = add(3, 4);
  const a = await q;
  const b = await p;
  const f = async (x: i32): i32 => (await add(x, 1)) * 2;
  const c = await f(a + b);
  log.write(2, `${a} ${b} ${c}`);
}
"#,
        &["7 3 22"],
    );
}

#[test]
fn defer_runs_on_completion() {
    run(
        r#"import { Log } from "host:log";
async function work(log: Log): i32 {
  defer {
    log.write(2, "cleanup");
  }
  log.write(2, "work");
  return 5;
}
export async function main(log: Log): void {
  const r = await work(log);
  log.write(2, `r ${r}`);
}
"#,
        &["work", "cleanup", "r 5"],
    );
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
"#;

fn with_yield(body: &str, want: &[&str]) {
    run(&format!("import {{ Log }} from \"host:log\";\n{YIELD}\n{body}"), want);
}

#[test]
fn struct_copy_on_write_survives_awaits() {
    with_yield(
        r#"struct P {
  x: i32;
  y: i32;
}
export async function main(log: Log): void {
  let p: P = { x: 1, y: 2 };
  await pause();
  const q = p;
  p.x = 99;
  await pause();
  log.write(2, `${q.x} ${p.x}`);
}
"#,
        &["1 99"],
    );
}

#[test]
fn try_scope_fails_fast_cancels_the_parked_sibling_and_runs_its_defer() {
    with_yield(
        r#"async function bad(): Result<i32, string> {
  return Err("boom");
}
async function slow(log: Log): Result<i32, string> {
  defer {
    log.write(2, "slow cancelled");
  }
  for (const i of range(0, 100)) {
    await pause();
  }
  return Ok(1);
}
async function both(log: Log): Result<i32, string> {
  return await tryScope(async (s: TryScope<string>): Result<i32, string> => {
    const tb = s.spawn(slow(log));
    const ta = s.spawn(bad());
    const y = await tb?;
    const x = await ta?;
    return Ok(x + y);
  });
}
export async function main(log: Log): void {
  const r = await both(log);
  switch (r.kind) {
    case "ok":
      log.write(2, "ok");
    case "err":
      log.write(4, r.error);
  }
}
"#,
        &["slow cancelled", "boom"],
    );
}

#[test]
fn explicit_cancel_and_scope_exit_cancel_children() {
    with_yield(
        r#"async function worker(log: Log, name: string): i32 {
  defer {
    log.write(2, `${name} stopped`);
  }
  for (const i of range(0, 1000)) {
    await pause();
  }
  return 1;
}
async function early(log: Log): Result<i32, string> {
  return await scope(async (s: Scope): Result<i32, string> => {
    const t = s.spawn(worker(log, "w2"));
    await pause();
    const bad: Result<i32, string> = Err("early");
    const v = bad?;
    return Ok(v + (await t));
  });
}
export async function main(log: Log): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(worker(log, "w1"));
    await pause();
    t.cancel();
  });
  const r = await early(log);
  switch (r.kind) {
    case "ok":
      log.write(2, "ok");
    case "err":
      log.write(2, r.error);
  }
}
"#,
        &["w1 stopped", "w2 stopped", "early"],
    );
}

#[test]
fn select_takes_the_first_and_cancels_the_losers() {
    with_yield(
        r#"async function fast(): i32 {
  return 7;
}
async function slow(log: Log): i32 {
  defer {
    log.write(2, "loser cancelled");
  }
  for (const i of range(0, 1000)) {
    await pause();
  }
  return 1;
}
export async function main(log: Log): void {
  await scope(async (s: Scope): void => {
    const a = s.spawn(slow(log));
    await pause();
    select {
      case v = await fast():
        log.write(2, `fast ${v}`);
      case w = await a:
        log.write(2, `slow ${w}`);
    }
  });
}
"#,
        &["loser cancelled", "fast 7"],
    );
}

#[test]
fn deep_await_chain_and_async_recursion() {
    with_yield(
        r#"async function depth(n: i32): i32 {
  if (n === 0) {
    await pause();
    return 0;
  }
  return (await depth(n - 1)) + 1;
}
export async function main(log: Log): void {
  const d = await depth(100);
  log.write(2, `depth ${d}`);
}
"#,
        &["depth 100"],
    );
}

#[test]
fn many_tasks_up_to_the_limit() {
    with_yield(
        r#"async function one(n: i32): i32 {
  await pause();
  return n;
}
export async function main(log: Log): void {
  const total = await scope(async (s: Scope): i32 => {
    let total = 0;
    const ts: i32[] = [];
    for (const i of range(0, 200)) {
      const t = s.spawn(one(i));
      total = total + (await t);
    }
    return total;
  });
  log.write(2, `total ${total}`);
}
"#,
        &["total 19900"],
    );
}

#[test]
fn async_methods_and_host_async_exports() {
    run(
        r#"import { Log } from "host:log";
class Counter {
  n: i32;
  constructor(n: i32) {
    this.n = n;
  }
  async bump(by: i32): i32 {
    await this.step();
    this.n = this.n + by;
    return this.n;
  }
  async step(): void {
    await scope(async (s: Scope): void => {});
  }
}
@host
export async function go(): void {
}
export async function main(log: Log): void {
  const c = new Counter(1);
  const a = await c.bump(2);
  const b = await c.bump(3);
  log.write(2, `${a} ${b}`);
}
"#,
        &["3 6"],
    );
}

fn lowered(src: &str) -> oxiscript_ir::Module {
    let mut ck = oxiscript_check::check_source(src, &oxiscript_check::CheckOptions { hosts: interfaces(), ..Default::default() });
    assert!(ck.ok(), "{:?}", ck.diagnostics);
    oxiscript_lower::lower(&mut ck, &interfaces()).unwrap_or_else(|e| panic!("{e}"))
}

const GOLDEN_SRC: &str = r#"import { Log } from "host:log";
async function nop(): void {
}
async function pause(): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(nop());
    await t;
  });
}
async function twice(n: i32): i32 {
  await pause();
  const a = n + 1;
  await pause();
  return a * 2;
}
export async function main(log: Log): void {
  const r = await twice(4);
  log.write(2, `r ${r}`);
}
"#;

#[test]
fn golden_ir_of_the_transform() {
    let m = lowered(GOLDEN_SRC);
    assert_eq!(oxiscript_ir::verify(&m), vec![], "verifier");
    let text = oxiscript_ir::print_module(&m);
    // the printed module parses back to itself
    assert_eq!(oxiscript_ir::parse_module(&text).expect("reparse"), m);
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/async_a3_twice.oxir");
    if std::env::var("OXI_BLESS").is_ok() {
        std::fs::write(path, &text).unwrap();
    }
    let want = std::fs::read_to_string(path).expect("golden file (run with OXI_BLESS=1 to create it)");
    assert_eq!(text, want, "golden IR changed (OXI_BLESS=1 to update)");
    // shape of the transform: a frame type, poll and cancel functions, a dispatch with a trapping default
    assert!(text.contains("#async_poll"));
    assert!(text.contains("twice.") && text.contains("__poll") && text.contains("__cancel"));
    assert!(text.contains("switch") && text.contains("trap unreachable"));
}

#[test]
fn the_rc_model_accepts_everything_but_the_async_poll_functions() {
    let m = lowered(GOLDEN_SRC);
    let bad: Vec<String> = oxiscript_ir::opt::check_module(&m);
    // the frame homes surrender and re-acquire references around a park, which the static count model (borrowed
    // loads of owned values) cannot follow: such a function is left unoptimised, never wrongly optimised
    for e in &bad {
        let fname = e.split(':').next().unwrap();
        assert!(fname.contains("poll") || fname.contains("cancel"), "unexpected RC model error: {e}");
    }
}

#[test]
fn fuel_of_two_identical_runs_is_identical() {
    let go = || {
        let mut p = Prog::new(GOLDEN_SRC);
        let mut total = p.rt.last_fuel_used();
        for _ in 0..1000 {
            if p.rt.tick(1_000_000).unwrap() != 1_000_000 {
                break;
            }
            total += p.rt.last_fuel_used();
        }
        assert_eq!(p.log(), vec!["r 10".to_string()]);
        total
    };
    let (a, b) = (go(), go());
    assert!(a > 0);
    assert_eq!(a, b);
}

fn try_run(src: &str) -> Result<Vec<String>, String> {
    let wasm = compile(src);
    let env = env();
    let mut rt = env.host.instantiate(&wasm, oxiscript_runtime::Grants::all()).map_err(|e| e.to_string())?;
    for _ in 0..100_000 {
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

#[test]
fn deep_await_chains_are_not_bounded_by_the_stack() {
    // Step F2 (was `deep_await_chains_trap_cleanly_at_the_stack_limit`, which expected `StackOverflow` at about 400
    // levels): at most 64 awaited callees are polled inside one another, the next one runs as a scheduler task of
    // its own, so a chain far deeper than the 512 frames of ordinary calls works. With the default fuel of one guest
    // entry (10 million) the chain ends in the fuel limit, a clean `OXS-E0420`, never in a stack overflow.
    let mut deepest = 0;
    for n in [100u32, 200, 400, 800, 1600, 2000, 2400, 3200, 6400] {
        match try_run(&chain_src(n)) {
            Ok(l) => {
                assert_eq!(l, vec![format!("depth {n}")]);
                deepest = n;
            }
            Err(e) => {
                assert!(e.contains("OutOfFuel"), "{n}: {e}");
                break;
            }
        }
    }
    eprintln!("deepest passing await chain with default fuel: {deepest}");
    assert!(deepest >= 2000, "{deepest}");
}

fn fan_src(levels: u32) -> String {
    format!("import {{ Log }} from \"host:log\";\n{YIELD}\nasync function fan(n: i32): i32 {{\n  if (n === 0) {{\n    await pause();\n    return 0;\n  }}\n  return await scope(async (s: Scope): i32 => {{\n    const t = s.spawn(fan(n - 1));\n    return (await t) + 1;\n  }});\n}}\nexport async function main(log: Log): void {{\n  const d = await fan({levels});\n  log.write(2, `levels ${{d}}`);\n}}\n")
}

#[test]
fn the_task_limit_is_1024_including_main() {
    // live tasks: main, one child per level, the leaf's `pause` child (+ its `nop`: it finishes first)
    let mut last_ok = 0;
    for levels in [500u32, 1000, 1020, 1021, 1022, 1023, 1024] {
        match try_run(&fan_src(levels)) {
            Ok(l) => {
                assert_eq!(l, vec![format!("levels {levels}")]);
                last_ok = levels;
            }
            Err(e) => {
                assert!(e.contains("OutOfMemory") || e.contains("E0425") || e.contains("out of memory"), "{levels}: {e}");
                break;
            }
        }
    }
    eprintln!("deepest passing task fan: {last_ok}");
    assert!((1000..=1022).contains(&last_ok), "{last_ok}");
}

#[test]
fn spec_example_1_two_awaited_operations_with_question_marks() {
    // the paper example of spec section 13.1 with in-file stand-ins for the `_async` host members (step A4)
    let body = r#"class Net {
  fail: boolean;
  constructor(fail: boolean) {
    this.fail = fail;
  }
  async recv(max: i32): Result<i32, i32> {
    await pause();
    if (this.fail) {
      return Err(7);
    }
    return Ok(max);
  }
  chunk(): Result<i32[], i32> {
    return Ok([1, 2, 3]);
  }
}
class Fs {
  async write(data: i32[]): Result<void, i32> {
    await pause();
    if (data.length === 3) {
      return Ok();
    }
    return Err(9);
  }
}
async function fetchAndStore(net: Net, fs: Fs): Result<i32, i32> {
  const n = await net.recv(65536)?;
  const data = net.chunk()?;
  await fs.write(data)?;
  return Ok(n);
}
async function report(log: Log, fail: boolean): void {
  const r = await fetchAndStore(new Net(fail), new Fs());
  switch (r.kind) {
    case "ok":
      log.write(2, `stored ${r.value} bytes`);
    case "err":
      log.write(4, `failed with status ${r.error}`);
  }
}
export async function main(log: Log): void {
  await report(log, false);
  await report(log, true);
}
"#;
    with_yield(&body.replace("boolean", "bool"), &["stored 65536 bytes", "failed with status 7"]);
}

#[test]
fn a_host_async_export_starts_a_root_task_that_is_drained() {
    let src = r#"import { Log } from "host:log";
let counter: i32 = 0;
async function nop(): void {
}
async function pause(): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(nop());
    await t;
  });
}
@host
export async function go(by: i32): void {
  await pause();
  counter = counter + by;
}
@host
export function get(): i32 {
  return counter;
}
"#;
    let mut p = Prog::new(src);
    p.call("go", &[oxiscript_runtime::Value::I32(5)]);
    settle(&mut p);
    p.call("go", &[oxiscript_runtime::Value::I32(2)]);
    settle(&mut p);
    assert_eq!(p.call("get", &[]), vec![oxiscript_runtime::Value::I32(7)]);
    p.finish();
}

#[test]
fn awaits_inside_nested_loops_with_carried_strings_and_labels() {
    with_yield(
        r#"async function cond(i: i32): bool {
  await pause();
  return i < 4;
}
export async function main(log: Log): void {
  let acc = "";
  const items: i32[] = [];
  let i = 0;
  outer: while (await cond(i)) {
    i = i + 1;
    for (const j of range(0, 4)) {
      await pause();
      if (j === 1) {
        continue;
      }
      if (i === 2 && j === 2) {
        continue outer;
      }
      if (i === 3 && j === 3) {
        break outer;
      }
      acc = acc + `${i}${j},`;
      items.push(i * 10 + j);
    }
  }
  log.write(2, `${acc} ${items.length}`);
}
"#,
        &["10,12,13,20,30,32, 6"],
    );
}

fn many_awaits_src(n: usize) -> String {
    let mut body = String::new();
    for i in 0..n {
        body.push_str(&format!("  total = total + (await one({i}));\n"));
    }
    format!(
        "import {{ Log }} from \"host:log\";\nasync function one(n: i32): i32 {{\n  return n;\n}}\nexport async function main(log: Log): void {{\n  let total = 0;\n{body}  for (const i of range(0, 3)) {{\n    total = total + (await one(i));\n  }}\n  log.write(2, `total ${{total}}`);\n}}\n"
    )
}

#[test]
fn a_function_with_thousands_of_awaits_compiles_quickly_and_tens_of_thousands_are_refused_cleanly() {
    let t = std::time::Instant::now();
    let wasm = compile(&many_awaits_src(300));
    let took = t.elapsed();
    eprintln!("300 awaits: {} bytes of Wasm, compile {took:?}", wasm.len());
    assert!(took.as_secs() < 60, "{took:?}");
    let mut p = Prog::from_wasm(wasm);
    settle(&mut p);
    assert_eq!(p.log(), vec![format!("total {}", (0..300).sum::<i32>() + 3)]);
    p.finish();
    // F1 (local reuse): thousands of awaits in one function used to be refused with OXS-E0603 (one local per value);
    // now they compile and the module loads, and only a function that really needs more than the host limit is
    // refused, cleanly (OXS-E0603 / OXS-E0434, never a panic), quickly. The original test expected the refusal at 3000.
    for (n, must_compile) in [(3000usize, true), (30_000, false)] {
        let t = std::time::Instant::now();
        match oxiscript_lower::compile_source(&many_awaits_src(n), &interfaces(), &oxiscript_lower::Options { target: test_target(), ..Default::default() }) {
            Ok(wasm) => {
                assert!(must_compile, "{n} awaits must be refused at compile time");
                let frame = oxiscript_runtime::frame::max_frame_values(&wasm).expect("frame size");
                assert!(frame <= oxiscript_abi::exports::MAX_FRAME_VALUES, "{n} awaits: compiled with a frame of {frame}");
                eprintln!("{n} awaits compiled after {:?}, frame {frame}", t.elapsed());
            }
            Err(e) => {
                let err = e.to_string();
                assert!(!must_compile, "{n} awaits must compile and load: {err}");
                assert!(err.contains("OXS-E0603") || err.contains("OXS-E0434"), "{n} awaits: {err}");
                eprintln!("{n} awaits refused after {:?}", t.elapsed());
            }
        }
        assert!(t.elapsed().as_secs() < 60, "{n}: {:?}", t.elapsed());
    }
}
