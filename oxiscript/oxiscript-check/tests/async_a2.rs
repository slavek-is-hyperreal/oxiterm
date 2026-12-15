#![allow(clippy::too_many_lines, clippy::format_push_string)]
//! 8.4 A2: the async effect, structured concurrency and the affine rules of `Pending`/`Task`
//! (`docs/stages/8.4a/async-spec.md` sections 4, 6 and 12). Everything here is checked, nothing runs yet.
mod common;
use common::*;
use oxiscript_syntax::apply_edits;

/// Codes of the error diagnostics (warnings are left out: the leaves of every example are `async` functions
/// that cannot await anything before the awaitable host operations of A4, so `W0800` is everywhere).
fn errs(src: &str) -> Vec<String> {
    codes(src).into_iter().map(|(c, _)| c).filter(|c| !c.starts_with("OXS-W")).collect()
}

fn ok(src: &str) {
    let e = errs(src);
    assert!(e.is_empty(), "{e:?}\n{}\n{src}", show(src));
}

fn has(src: &str, code: &str) {
    let e = errs(src);
    assert!(e.iter().any(|c| c == code), "want {code}, got {e:?}\n{}\n{src}", show(src));
}

const WORK: &str = "async function work(): i32 {\n  return 1;\n}\n";

// ---- the effect ------------------------------------------------------------------------------------------

#[test]
fn await_in_async_function_and_calls_type_as_pending() {
    ok(&format!("{WORK}async function g(): i32 {{\n  const x = await work();\n  return x + 1;\n}}\n"));
    // the call alone is a `Pending<i32>`; it is not an `i32`
    has(&format!("{WORK}async function g(): i32 {{\n  const x: i32 = work();\n  return x;\n}}\n"), "OXS-E0100");
    ok(&format!("{WORK}function make(): Pending<i32> {{\n  return work();\n}}\nasync function g(): i32 {{\n  return await make();\n}}\n"));
    // an async function's body returns `R`, not `Pending<R>`
    has("async function f(): i32 {\n  return f2();\n}\nasync function f2(): i32 {\n  return 1;\n}\n", "OXS-E0100");
}

#[test]
fn missing_async_is_e0800_with_a_machine_applicable_fix() {
    let src = format!("{WORK}function g(): i32 {{\n  return await work();\n}}\n");
    has(&src, "OXS-E0800");
    let c = oxiscript_check::check_source(&src, &hosts());
    let d = c.diagnostics.iter().find(|d| d.code == "OXS-E0800").unwrap();
    assert_eq!(d.fixes.len(), 1);
    let fixed = apply_edits(&src, &d.fixes[0].edits).unwrap();
    assert_eq!(fixed, format!("{WORK}async function g(): i32 {{\n  return await work();\n}}\n"));
    ok(&fixed);
    // reported once per function, not per await
    let two = format!("{WORK}function g(): i32 {{\n  const a = await work();\n  const b = await work();\n  return a + b;\n}}\n");
    assert_eq!(errs(&two), vec!["OXS-E0800"]);
}

#[test]
fn e0800_fix_goes_after_export_and_attributes_and_before_a_method_name() {
    let src = format!("{WORK}@inline\nexport function g(): i32 {{\n  return await work();\n}}\n");
    let c = oxiscript_check::check_source(&src, &hosts());
    let d = c.diagnostics.iter().find(|d| d.code == "OXS-E0800").unwrap();
    let fixed = apply_edits(&src, &d.fixes[0].edits).unwrap();
    assert!(fixed.contains("@inline\nexport async function g()"), "{fixed}");
    let src = format!("{WORK}class C {{\n  static mutating run(): i32 {{\n    return await work();\n  }}\n}}\n");
    let c = oxiscript_check::check_source(&src, &hosts());
    let d = c.diagnostics.iter().find(|d| d.code == "OXS-E0800").unwrap();
    let fixed = apply_edits(&src, &d.fixes[0].edits).unwrap();
    assert!(fixed.contains("static mutating async run()"), "{fixed}");
}

#[test]
fn await_in_a_sync_arrow_inside_an_async_function_blames_the_arrow() {
    let src = format!("{WORK}async function g(): i32 {{\n  const f = (n: i32): Pending<i32> => {{\n    const x = await work();\n    return work();\n  }};\n  return await f(1);\n}}\n");
    let c = oxiscript_check::check_source(&src, &hosts());
    let d = c.diagnostics.iter().find(|d| d.code == "OXS-E0800").expect("E0800");
    assert!(d.message.contains("arrow function"), "{}", d.message);
    let fixed = apply_edits(&src, &d.fixes[0].edits).unwrap();
    assert!(fixed.contains("= async (n: i32)"), "{fixed}");
}

#[test]
fn async_without_await_warns_w0800_and_the_fix_removes_the_keyword() {
    for src in ["async function f(): i32 {\n  return 1;\n}\n", "export async function f(): i32 {\n  return 1;\n}\n", "class C {\n  async f(): i32 {\n    return 1;\n  }\n}\n"] {
        let c = oxiscript_check::check_source(src, &hosts());
        let d = c.diagnostics.iter().find(|d| d.code == "OXS-W0800").unwrap_or_else(|| panic!("{src}"));
        let fixed = apply_edits(src, &d.fixes[0].edits).unwrap();
        assert_eq!(fixed, src.replacen("async ", "", 1), "{src}");
        assert!(oxiscript_check::check_source(&fixed, &hosts()).diagnostics.is_empty(), "{fixed}");
    }
    // an arrow too
    let src = "function f(): void {\n  const g = async (n: i32): i32 => n;\n  const h = g;\n}\n";
    let c = oxiscript_check::check_source(src, &hosts());
    let d = c.diagnostics.iter().find(|d| d.code == "OXS-W0800").expect("arrow");
    let fixed = apply_edits(src, &d.fixes[0].edits).unwrap();
    assert!(fixed.contains("const g = (n: i32): i32 => n;"), "{fixed}");
    // awaiting makes it quiet
    assert!(!codes(&format!("{WORK}async function g(): i32 {{\n  return await work();\n}}\n")).iter().any(|(c, l)| c == "OXS-W0800" && *l == 5));
}

#[test]
fn await_needs_a_pending_or_task() {
    has("async function f(): i32 {\n  return await 1;\n}\n", "OXS-E0100");
    has("async function f(): i32 {\n  const x: i32 = 1;\n  return await x;\n}\n", "OXS-E0100");
}

// ---- function types, interfaces, closures ---------------------------------------------------------------------

#[test]
fn async_function_types_and_arrows() {
    ok(&format!(
        "{WORK}async function apply(f: async (n: i32) => i32): i32 {{\n  return await f(2);\n}}\nasync function g(): i32 {{\n  const a = await apply(async (n: i32): i32 => {{\n    return n + await work();\n  }});\n  const b = await apply(async (n: i32): i32 => n * await work());\n  return a + b;\n}}\n"
    ));
    // an async function is not accepted where a sync function type is expected (AS-3)
    has(&format!("{WORK}function apply(f: (n: i32) => i32): i32 {{\n  return f(1);\n}}\nfunction g(): i32 {{\n  return apply(work);\n}}\n"), "OXS-E0100");
    // a sync function is not accepted where an async function type is expected
    has("async function apply(f: async (n: i32) => i32): i32 {\n  return await f(1);\n}\nfunction sync(n: i32): i32 {\n  return n;\n}\nasync function g(): i32 {\n  return await apply(sync);\n}\n", "OXS-E0100");
}

#[test]
fn async_interface_members_and_conformance() {
    let iface = "interface Source {\n  async next(): Result<i32, i32>;\n}\n";
    let good = format!(
        "{iface}class Counter {{\n  n: i32 = 0;\n  async next(): Result<i32, i32> {{\n    return Ok(this.n);\n  }}\n}}\nasync function drain<S extends Source>(s: S): Result<i32, i32> {{\n  const v = await s.next()?;\n  return Ok(v);\n}}\nasync function main2(): Result<i32, i32> {{\n  return await drain(new Counter());\n}}\n"
    );
    ok(&good);
    // a sync method does not satisfy an async member, even when it returns a `Pending` (AS-4)
    let bad = format!(
        "{iface}class Counter {{\n  n: i32 = 0;\n  next(): Pending<Result<i32, i32>> {{\n    return mk();\n  }}\n}}\nasync function mk(): Result<i32, i32> {{\n  return Ok(1);\n}}\nasync function drain<S extends Source>(s: S): Result<i32, i32> {{\n  const v = await s.next()?;\n  return Ok(v);\n}}\nasync function main2(): Result<i32, i32> {{\n  return await drain(new Counter());\n}}\n"
    );
    let e = show(&bad);
    assert!(e.contains("must be declared `async`"), "{e}");
    // and the other way round
    let bad2 = "interface Source {\n  next(): i32;\n}\nclass Counter {\n  async next(): i32 {\n    return 1;\n  }\n}\nfunction drain<S extends Source>(s: S): i32 {\n  return s.next();\n}\nfunction m(): i32 {\n  return drain(new Counter());\n}\n";
    let e = show(bad2);
    assert!(e.contains("is `async` but the interface member is not"), "{e}");
}

#[test]
fn host_async_exports_and_async_main() {
    ok("@host\nexport async function tick(n: i32): void {\n  await w();\n}\nasync function w(): void {}\n");
    has("@host\nexport async function tick(n: i32): i32 {\n  return n;\n}\n", "OXS-E0801");
    // `@host` parameter rules still apply
    has("struct P {\n  x: i32;\n}\n@host\nexport async function tick(p: P): void {}\n", "OXS-E0121");
    ok("import { Log } from \"host:log\";\nexport async function main(log: Log): void {\n  await w();\n  log.write(2, \"x\");\n}\nasync function w(): void {}\n");
    has("export async function main(): i32 {\n  return 1;\n}\n", "OXS-E0121");
}

#[test]
fn forbidden_contexts_are_e0805() {
    let w = "async function w(): i32 {\n  return 1;\n}\n";
    has(&format!("{w}async function f(): void {{\n  defer {{\n    await w();\n  }}\n}}\n"), "OXS-E0805");
    has(&format!("{w}const g: i32 = await w();\n"), "OXS-E0805");
    has(&format!("{w}class C {{\n  n: i32;\n  constructor() {{\n    this.n = await w();\n  }}\n}}\n"), "OXS-E0805");
    has(&format!("{w}class C {{\n  n: i32 = await w();\n}}\n"), "OXS-E0805");
    has(&format!("{w}law l(x: i32) {{\n  (await w()) === x\n}}\n"), "OXS-E0805");
    has(&format!("{w}async function f(n: i32 = await w()): void {{}}\n"), "OXS-E0805");
    // spawn and cancel are refused in a defer body too
    has(&format!("{w}async function f(): void {{\n  await scope(async (s: Scope): void => {{\n    defer {{\n      s.spawn(w());\n    }}\n    await w();\n  }});\n}}\n"), "OXS-E0805");
}

// ---- defer and select ------------------------------------------------------------------------------------------

#[test]
fn defer_blocks_check_like_blocks() {
    ok("function log(n: i32): void {}\nfunction f(): i32 {\n  defer {\n    log(1);\n  }\n  return 2;\n}\n");
    has("function f(): i32 {\n  defer {\n    const x: i32 = \"a\";\n  }\n  return 2;\n}\n", "OXS-E0100");
}

#[test]
fn select_types_its_arms() {
    let w = "async function w(): i32 {\n  return 1;\n}\nasync function v(): string {\n  return \"a\";\n}\n";
    ok(&format!(
        "{w}async function f(): i32 {{\n  let r = 0;\n  select {{\n    case n = await w():\n      r = n + 1;\n    case s = await v():\n      r = s.byteLength;\n    case _ = await w():\n      r = -1;\n  }}\n  return r;\n}}\n"
    ));
    // the arm binds R, not Pending<R>
    has(&format!("{w}async function f(): i32 {{\n  select {{\n    case s = await v():\n      const n: i32 = s;\n  }}\n  return 1;\n}}\n"), "OXS-E0100");
    // an arm awaits a Pending/Task
    has(&format!("{w}async function f(): i32 {{\n  select {{\n    case s = await 1:\n      return 2;\n  }}\n  return 1;\n}}\n"), "OXS-E0100");
    // select needs async
    has(&format!("{w}function f(): i32 {{\n  select {{\n    case n = await w():\n      return n;\n  }}\n  return 1;\n}}\n"), "OXS-E0800");
    // select consumes the awaited operands
    has(&format!("{w}async function f(): i32 {{\n  const p = w();\n  let r = 0;\n  select {{\n    case n = await p:\n      r = n;\n  }}\n  return r + (await p);\n}}\n"), "OXS-E0803");
    // a Pending left unconsumed inside an arm
    has(&format!("{w}async function f(): i32 {{\n  select {{\n    case n = await w():\n      w();\n  }}\n  return 1;\n}}\n"), "OXS-E0802");
}

// ---- affine rules (AS-8) -------------------------------------------------------------------------------------

#[test]
fn a_dropped_pending_is_e0802() {
    has(&format!("{WORK}function g(): void {{\n  work();\n}}\n"), "OXS-E0802");
    has(&format!("{WORK}async function g(): i32 {{\n  work();\n  return 1;\n}}\n"), "OXS-E0802");
    has(&format!("{WORK}async function g(): i32 {{\n  const p = work();\n  return 1;\n}}\n"), "OXS-E0802");
    has(&format!("{WORK}async function g(): i32 {{\n  const _ = work();\n  return 1;\n}}\n"), "OXS-E0802");
    // consumed: awaited, returned, passed on
    ok(&format!("{WORK}async function take(p: Pending<i32>): i32 {{\n  return await p;\n}}\nasync function g(): i32 {{\n  const p = work();\n  return await take(p);\n}}\n"));
    ok(&format!("{WORK}function g(): Pending<i32> {{\n  const p = work();\n  return p;\n}}\n"));
    // an unused Pending parameter
    has("async function take(p: Pending<i32>): i32 {\n  return 1;\n}\n", "OXS-E0802");
}

#[test]
fn consumed_on_some_paths_only_is_e0802() {
    has(&format!("{WORK}async function g(c: bool): i32 {{\n  const p = work();\n  if (c) {{\n    return await p;\n  }}\n  return 1;\n}}\n"), "OXS-E0802");
    ok(&format!("{WORK}async function g(c: bool): i32 {{\n  const p = work();\n  if (c) {{\n    return await p;\n  }} else {{\n    return (await p) + 1;\n  }}\n}}\n"));
    // an early `?` that leaves a Pending behind
    has(&format!("{WORK}async function bad(): Result<i32, i32> {{\n  return Err(1);\n}}\nasync function g(): Result<i32, i32> {{\n  const p = work();\n  const x = await bad()?;\n  const y = await p;\n  return Ok(x + y);\n}}\n"), "OXS-E0802");
}

#[test]
fn use_after_move_is_e0803() {
    has(&format!("{WORK}async function g(): i32 {{\n  const p = work();\n  const a = await p;\n  const b = await p;\n  return a + b;\n}}\n"), "OXS-E0803");
    // moved on one path, used afterwards
    has(&format!("{WORK}async function g(c: bool): i32 {{\n  const p = work();\n  if (c) {{\n    const a = await p;\n  }}\n  return await p;\n}}\n"), "OXS-E0803");
    // a move inside a loop is a use after move in the next iteration
    has(&format!("{WORK}async function g(): i32 {{\n  const p = work();\n  let s = 0;\n  for (const i of range(0, 3)) {{\n    s = s + (await p);\n  }}\n  return s;\n}}\n"), "OXS-E0803");
    // a fresh call in every iteration is fine
    ok(&format!("{WORK}async function g(): i32 {{\n  let s = 0;\n  for (const i of range(0, 3)) {{\n    s = s + (await work());\n  }}\n  return s;\n}}\n"));
    // re-initialising a consumed local is fine
    ok(&format!("{WORK}async function g(): i32 {{\n  let p = work();\n  const a = await p;\n  p = work();\n  return a + (await p);\n}}\n"));
}

#[test]
fn loops_break_continue_and_switch_keep_the_state_straight() {
    ok(&format!(
        "{WORK}async function g(c: bool): i32 {{\n  let s = 0;\n  while (c) {{\n    const p = work();\n    if (s > 3) {{\n      s = s + (await p);\n      break;\n    }}\n    s = s + (await p);\n    continue;\n  }}\n  return s;\n}}\n"
    ));
    has(&format!("{WORK}async function g(c: bool): i32 {{\n  while (c) {{\n    const p = work();\n    if (c) {{\n      break;\n    }}\n    return await p;\n  }}\n  return 1;\n}}\n"), "OXS-E0802");
    ok(&format!(
        "{WORK}async function g(n: i32): i32 {{\n  const p = work();\n  switch (n) {{\n    case 1:\n      return await p;\n    default:\n      return (await p) + 1;\n  }}\n}}\n"
    ));
}

#[test]
fn escapes_are_e0804() {
    // module state, fields, arrays
    has("let saved: Pending<i32> | null = null;\n", "OXS-E0804");
    has("struct S {\n  t: Task<i32>;\n}\n", "OXS-E0804");
    has("class C {\n  p: Pending<i32> | null = null;\n}\n", "OXS-E0804");
    has("function f(xs: Pending<i32>[]): void {}\n", "OXS-E0804");
    has("function f(): void {\n  const xs: Task<i32>[] = [];\n}\n", "OXS-E0804");
    // a sync closure capturing a Pending, a Task or a scope handle
    has(&format!("{WORK}async function g(): i32 {{\n  const p = work();\n  const f = (): Pending<i32> => p;\n  return await f();\n}}\n"), "OXS-E0804");
    has(&format!("{WORK}async function g(): void {{\n  await scope(async (s: Scope): void => {{\n    const f = (): void => {{\n      s.spawn(work());\n    }};\n    f();\n  }});\n}}\n"), "OXS-E0804");
    // an async closure takes ownership of a Pending it captures
    ok(&format!("{WORK}async function g(): i32 {{\n  const p = work();\n  const f = async (): i32 => {{\n    return await p;\n  }};\n  return await f();\n}}\n"));
    // ... exactly once
    has(&format!("{WORK}async function g(): i32 {{\n  const p = work();\n  const f = async (): i32 => await p;\n  const h = async (): i32 => await p;\n  return (await f()) + (await h());\n}}\n"), "OXS-E0803");
    // module-level fine: a function returning a Pending
    ok(&format!("{WORK}function mk(): Pending<i32> {{\n  return work();\n}}\n"));
}

#[test]
fn the_opaque_types_cannot_be_constructed() {
    has("function f(): void {\n  const p = new Pending<i32>();\n}\n", "OXS-E0119");
    has("function f(): void {\n  const t = new Scope();\n}\n", "OXS-E0119");
    has("function f(): void {\n  const t = new TryScope<i32>();\n}\n", "OXS-E0119");
}

// ---- scope, tryScope, spawn, cancel ------------------------------------------------------------------------------

#[test]
fn scope_spawn_await_and_cancel() {
    ok(&format!(
        "{WORK}async function g(): i32 {{\n  return await scope(async (s: Scope): i32 => {{\n    const a = s.spawn(work());\n    const b = s.spawn(work());\n    a.cancel();\n    return await b;\n  }});\n}}\n"
    ));
    // a spawned task that nobody consumes
    has(&format!("{WORK}async function g(): i32 {{\n  return await scope(async (s: Scope): i32 => {{\n    const a = s.spawn(work());\n    return 1;\n  }});\n}}\n"), "OXS-E0802");
    has(&format!("{WORK}async function g(): i32 {{\n  return await scope(async (s: Scope): i32 => {{\n    s.spawn(work());\n    return 1;\n  }});\n}}\n"), "OXS-E0802");
    // spawn takes a Pending, the handle is a Task<R>, so awaiting it gives R
    has(&format!("{WORK}async function g(): i32 {{\n  return await scope(async (s: Scope): i32 => {{\n    const a = s.spawn(1);\n    return 1;\n  }});\n}}\n"), "OXS-E0103");
    has(&format!("{WORK}async function g(): i32 {{\n  return await scope(async (s: Scope): i32 => {{\n    const a: Task<string> = s.spawn(work());\n    return await a;\n  }});\n}}\n"), "OXS-E0100");
    // a Task is consumed once
    has(&format!("{WORK}async function g(): i32 {{\n  return await scope(async (s: Scope): i32 => {{\n    const a = s.spawn(work());\n    const x = await a;\n    a.cancel();\n    return x;\n  }});\n}}\n"), "OXS-E0803");
    // a scope body that is not async, or has the wrong parameter
    has("async function g(): i32 {\n  return await scope((s: Scope): i32 => 1);\n}\n", "OXS-E0100");
    has("async function g(): i32 {\n  return await scope(async (s: i32): i32 => 1);\n}\n", "OXS-E0100");
    has("async function g(): i32 {\n  return await scope();\n}\n", "OXS-E0107");
    // `scope` called without await is a Pending
    has(&format!("{WORK}async function g(): void {{\n  scope(async (s: Scope): i32 => {{\n    return await work();\n  }});\n}}\n"), "OXS-E0802");
    // `scope` is a call, not a value
    has("function f(): void {\n  const x = scope;\n}\n", "OXS-E0115");
}

#[test]
fn nothing_escapes_its_scope() {
    // the body may not return a Task or a scope handle
    has(&format!("{WORK}async function g(): void {{\n  const t = await scope(async (s: Scope): Task<i32> => {{\n    return s.spawn(work());\n  }});\n  await t;\n}}\n"), "OXS-E0804");
    has("async function g(): void {\n  const t = await scope(async (s: Scope): Scope => {\n    return s;\n  });\n}\n", "OXS-E0804");
    // a Task cannot be stored in an array either
    has(&format!("{WORK}async function g(): void {{\n  await scope(async (s: Scope): void => {{\n    const ts: Task<i32>[] = [s.spawn(work())];\n  }});\n}}\n"), "OXS-E0804");
}

#[test]
fn a_user_declaration_named_scope_shadows_the_language_level_name() {
    ok("function scope(n: i32): i32 {\n  return n;\n}\nfunction f(): i32 {\n  return scope(1);\n}\n");
    ok("function f(scope: i32): i32 {\n  return scope;\n}\n");
}

#[test]
fn try_scope_same_e_rule() {
    let part = |e: &str| format!("async function part(): Result<i32, {e}> {{\n  return Ok(1);\n}}\n");
    let body = |e: &str| {
        format!(
            "async function f(): Result<i32, {e}> {{\n  return await tryScope(async (s: TryScope<{e}>): Result<i32, {e}> => {{\n    const t = s.spawn(part());\n    const x = await t?;\n    return Ok(x);\n  }});\n}}\n"
        )
    };
    ok(&format!("{}{}", part("i32"), body("i32")));
    ok(&format!("{}{}", part("string"), body("string")));
    // a child with another E
    let bad = format!("{}{}", part("string"), body("i32"));
    has(&bad, "OXS-E0808");
    assert!(show(&bad).contains("TryScope<i32>"), "{}", show(&bad));
    // a child that is not a Result at all
    has(
        "async function plain(): i32 {\n  return 1;\n}\nasync function f(): Result<i32, i32> {\n  return await tryScope(async (s: TryScope<i32>): Result<i32, i32> => {\n    const t = s.spawn(plain());\n    const x = await t;\n    return Ok(x);\n  });\n}\n",
        "OXS-E0808",
    );
    // the body itself must return Result<_, E> with the same E
    has("async function f(): Result<i32, string> {\n  return await tryScope(async (s: TryScope<i32>): Result<i32, string> => {\n    return Ok(1);\n  });\n}\n", "OXS-E0808");
    has("async function f(): i32 {\n  return await tryScope(async (s: TryScope<i32>): i32 => {\n    return 1;\n  });\n}\n", "OXS-E0808");
    // a plain Scope accepts children of any result type
    ok("async function a(): Result<i32, string> {\n  return Ok(1);\n}\nasync function b(): Result<i32, i32> {\n  return Ok(1);\n}\nasync function f(): i32 {\n  return await scope(async (s: Scope): i32 => {\n    const x = s.spawn(a());\n    const y = s.spawn(b());\n    await x;\n    await y;\n    return 1;\n  });\n}\n");
}

#[test]
fn an_early_question_mark_cancels_the_other_tasks_without_complaint() {
    // AS-28: the scope cancels `tb`; only a Task left over on a *normal* exit is reported
    ok("async function part(): Result<i32, i32> {\n  return Ok(1);\n}\nasync function f(): Result<i32, i32> {\n  return await tryScope(async (s: TryScope<i32>): Result<i32, i32> => {\n    const ta = s.spawn(part());\n    const tb = s.spawn(part());\n    const x = await ta?;\n    const y = await tb?;\n    return Ok(x + y);\n  });\n}\n");
    has("async function part(): Result<i32, i32> {\n  return Ok(1);\n}\nasync function f(): Result<i32, i32> {\n  return await tryScope(async (s: TryScope<i32>): Result<i32, i32> => {\n    const ta = s.spawn(part());\n    const tb = s.spawn(part());\n    const x = await ta?;\n    return Ok(x);\n  });\n}\n", "OXS-E0802");
}

// ---- isolates belong to 8.4 proper ------------------------------------------------------------------------------

#[test]
fn isolate_is_parsed_but_refused() {
    has("export function f(): void {\n  const p = isolate g(1);\n}\nfunction g(n: i32): void {}\n", "OXS-E0900");
}

// ---- the spec's gate examples (section 13), with in-file stand-ins for the host operations of A4 ----------------

fn spec_blocks() -> Vec<String> {
    let spec = std::fs::read_to_string(format!("{}/../../docs/stages/8.4a/async-spec.md", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut blocks = Vec::new();
    let mut cur: Option<String> = None;
    for l in spec.lines() {
        if let Some(c) = cur.as_mut() {
            if l.starts_with("```") {
                blocks.push(cur.take().unwrap());
            } else {
                c.push_str(l);
                c.push('\n');
            }
        } else if l.trim() == "```oxs-future" {
            cur = Some(String::new());
        }
    }
    blocks
}

/// What the IDL `async fn` sugar of A4 will provide, as plain classes: `recv_async`, `connect_async`,
/// `write_file_async` return `Pending<Result<..>>`.
const STAND_INS: &str = "\
class Conn {
  id: i32 = 0;
}
class Dir {
  id: i32 = 0;
}
class Net {
  async recv_async(conn: Conn, max: i32, timeout_ms: i32): Result<i32, i32> {
    return Ok(max);
  }
  async connect_async(index: i32, timeout_ms: i32): Result<Conn, i32> {
    return Ok(new Conn());
  }
  chunk(conn: Conn): Result<u8[], i32> {
    return Ok([]);
  }
}
class Fs {
  async write_file_async(dir: Dir, path: string, data: u8[]): Result<void, i32> {
    return Ok();
  }
  root(index: i32): Result<Dir, i32> {
    return Ok(new Dir());
  }
}
";

fn gate_example(n: usize) -> String {
    let blocks = spec_blocks();
    let b = blocks.iter().filter(|b| b.contains("import {")).nth(n).unwrap_or_else(|| panic!("gate example {n}"));
    // the host imports of A4 become the stand-ins; `main` (whose parameters must be host capabilities) is renamed
    let mut out = String::new();
    let mut put_stand_ins = true;
    for l in b.lines() {
        if l.starts_with("import { Net") || l.starts_with("import { Fs") {
            if put_stand_ins {
                out.push_str(STAND_INS);
                put_stand_ins = false;
            }
            continue;
        }
        out.push_str(&l.replace("export async function main(", "export async function entry("));
        out.push('\n');
    }
    out
}

#[test]
fn gate_example_1_sequential_awaits_with_question_mark() {
    let src = gate_example(0);
    assert!(src.contains("await net.recv_async(conn, 65536, 5000)?"), "{src}");
    ok(&src);
}

#[test]
fn gate_example_2_try_scope_cancels_the_sibling() {
    let src = gate_example(1);
    assert!(src.contains("tryScope(async (s: TryScope<i32>): Result<i32, i32> =>"), "{src}");
    ok(&src);
    // the whole example is quiet: only the stand-ins warn
    let e = codes(&src);
    assert!(e.iter().all(|(c, _)| c == "OXS-W0800"), "{e:?}");
}

#[test]
fn gate_example_3_parses_and_isolates_wait_for_8_4() {
    let src = gate_example(2);
    let (m, d) = oxiscript_syntax::parse_module(&src);
    let _ = m;
    assert!(d.is_empty(), "{d:?}");
    // the checker reaches `isolate` and says so (the std/isolate and host:iso types arrive with 8.4 proper)
    assert!(errs(&src).iter().any(|c| c == "OXS-E0900" || c == "OXS-E0302"), "{:?}", errs(&src));
}

// ---- loops: linear work, precise state ---------------------------------------------------------------------------

#[test]
fn a_loop_that_leaves_after_consuming_is_fine() {
    ok(&format!("{WORK}async function g(c: bool): i32 {{\n  const p = work();\n  while (c) {{\n    if (c) {{\n      return await p;\n    }}\n  }}\n  return await p;\n}}\n"));
    // a loop that may not run leaves the `Pending` unconsumed on that path
    has(&format!("{WORK}async function g(c: bool): i32 {{\n  const p = work();\n  let r = 0;\n  while (c) {{\n    if (c) {{\n      r = await p;\n      break;\n    }}\n  }}\n  return r;\n}}\n"), "OXS-E0802");
    // `while (true)` only ends through its `break`/`return`
    ok(&format!("{WORK}async function g(): i32 {{\n  const p = work();\n  while (true) {{\n    return await p;\n  }}\n}}\n"));
    ok(&format!("{WORK}async function g(): i32 {{\n  const p = work();\n  for (;;) {{\n    return await p;\n  }}\n}}\n"));
    // do/while consumes at least once
    ok(&format!("{WORK}async function g(c: bool): i32 {{\n  let s = 0;\n  do {{\n    s = s + (await work());\n  }} while (c);\n  return s;\n}}\n"));
}

/// The deepest loop nesting the parser accepts, with an outer `Pending` moved in the innermost body, on a small
/// stack and in bounded time: the analysis is linear in the program, not exponential in the nesting depth.
#[test]
fn deeply_nested_loops_take_linear_time() {
    let mut last = String::new();
    for n in 8..40usize {
        let mut body = String::from("s = s + (await p);");
        for _ in 0..n {
            body = format!("while (c) {{ {body} }}");
        }
        let src = format!("{WORK}async function g(c: bool): i32 {{ const p = work(); let s = 0; {body} return s; }}\n");
        if codes(&src).iter().any(|(c, _)| c == "OXS-E0011") {
            break;
        }
        last = src;
    }
    assert_ne!(last, "");
    let t0 = std::time::Instant::now();
    let src = last.clone();
    let got = std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || codes(&src))
        .unwrap()
        .join()
        .expect("no stack overflow");
    assert!(t0.elapsed() < std::time::Duration::from_secs(2), "{:?}", t0.elapsed());
    assert!(got.iter().any(|(c, _)| c == "OXS-E0803"), "{got:?}");
}

// ---- existing programs that use the new names for their own things -------------------------------------------------

#[test]
fn user_declarations_named_like_the_async_types_keep_working() {
    ok("struct Task {\n  title: string;\n  done: bool;\n}\nclass Scope {\n  depth: i32 = 0;\n}\nclass Pending {\n  n: i32 = 0;\n}\nstruct TryScope {\n  e: i32;\n}\nfunction f(t: Task, s: Scope, p: Pending): i32 {\n  const ts: Task[] = [t];\n  const x = new Scope();\n  return ts.length + x.depth + s.depth + p.n;\n}\nconst global: Task = { title: \"a\", done: false };\n");
    ok("function select(n: i32): i32 {\n  return n;\n}\nfunction f(spawn_count: i32, async_mode: bool, awaiting: i32, deferred: i32): i32 {\n  return select(spawn_count) + awaiting + deferred;\n}\n");
    // the user's `Task` is not the compiler's: no async rules apply to it
    ok("struct Task {\n  title: string;\n}\nfunction mk(): Task {\n  return { title: \"x\" };\n}\nfunction f(): void {\n  mk();\n}\n");
}
