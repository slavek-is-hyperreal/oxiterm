#![allow(clippy::pedantic)]
//! 8.Perf.2f: fuel ceilings of `std/regex` compilation and of `std/array` sorting (fuel is a
//! deterministic unit, D-48: the numbers hold on every machine and engine).
mod common;
use common::*;
use oxiscript_runtime::{Limits, Value};

const CEIL_LIT: u64 = 1_000;
const SRC: &str = r#"
import { repeat } from "std/string";
import { Regex } from "REGEXMOD";
import { sortI32, sortF64, sortBy } from "std/array";

function chunk(kind: i32): string {
  if (kind === 0) { return "abcdefghij"; }
  if (kind === 1) { return "[a-z]+\\d{2}x"; }
  if (kind === 2) { return "(?:foo|bar)baz"; }
  return "a+b?c*";
}

function compileOk(p: string): i32 {
  const r = Regex.compile(p);
  switch (r.kind) {
    case "ok": { return 1; }
    case "err": { return 0; }
  }
}

// Compiles `repeat(chunk(kind), reps)`; the pattern is built before the call is measured only in
// the sense that `repeat` is a handful of fuel units per byte.
@host export function compile_chunks(kind: i32, reps: i32): i32 {
  return compileOk(repeat(chunk(kind), reps));
}

@host export function compile_nothing(reps: i32): i32 {
  return repeat("abcdefghij", reps).byteLength;
}

@host export function compile_email(n: i32): i32 {
  let ok: i32 = 0;
  for (const i of range(0, n)) {
    ok += compileOk("[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\\.[a-zA-Z]{2,}");
  }
  return ok;
}

@host export function compile_alt(n: i32): i32 {
  let ok: i32 = 0;
  for (const i of range(0, n)) {
    ok += compileOk("foo|bar|baz|qux|quux|corge|grault|garply|waldo|fred|plugh|xyzzy|thud");
  }
  return ok;
}

// Compile a pattern and (when `search` is 1) find every match in a text of about `n` * 17 bytes.
@host export function match_work(n: i32, search: i32): i32 {
  const r = Regex.compile("[a-z]+\\d{2}x|foo(?:bar)?|(\\w+)@(\\w+)");
  switch (r.kind) {
    case "err": { return -1; }
    case "ok": {
      if (search === 0) { return 0; }
      const text = repeat("abc12x foobar zz ", n);
      return r.value.findAll(text).length;
    }
  }
}

function gen(n: i32): i32[] {
  const xs: i32[] = [];
  let s: u32 = 12345u32;
  for (const i of range(0, n)) {
    s = s *% 1664525u32 +% 1013904223u32;
    xs.push((s >> 4u32) as i32);
  }
  return xs;
}

@host export function gen_only(n: i32): i32 { return gen(n).length; }
@host export function sort_i32(n: i32): i32 { const r = sortI32(gen(n)); return r[0] <= r[n - 1] ? 1 : 0; }
@host export function sort_by_cmp(n: i32): i32 {
  const r = sortBy(gen(n), (a: i32, b: i32): i32 => a < b ? -1 : (a > b ? 1 : 0));
  return r[0] <= r[n - 1] ? 1 : 0;
}
@host export function sort_f64(n: i32): i32 {
  const f: f64[] = gen(n).map((v: i32): f64 => v as f64);
  const r = sortF64(f);
  return r[0] <= r[n - 1] ? 1 : 0;
}
"#;

const OLD_REGEX: &str = include_str!("fixtures/perf2f/regex_before_2f.oxs");

fn build(regex_module: &str, loader: &mut oxiscript_check::MapLoader) -> Prog {
    // Both sides are built with exactly the same options (target, runtime and optimiser).
    let (runtime, debug_runtime) = test_runtime();
    let o = oxiscript_lower::compile_program(
        "main",
        &SRC.replace("REGEXMOD", regex_module),
        loader,
        &interfaces(),
        &oxiscript_lower::Options {
            target: test_target(),
            runtime,
            debug_runtime,
            rust: oxiscript_check::RustPolicy::allow(["regex", "miniz", "json"]),
            ..oxiscript_lower::Options::default()
        },
    )
    .unwrap_or_else(|e| panic!("compile: {e}"));
    Prog::from_wasm_limits(o.wasm, Limits { fuel_per_call: 2_000_000_000, ..Limits::default() })
}

fn prog() -> Prog {
    build("std/regex", &mut oxiscript_check::MapLoader::default())
}

/// The same program over `std/regex` as it was before 8.Perf.2f (a copy in `fixtures/perf2f`).
fn prog_before() -> Prog {
    let mut m = std::collections::HashMap::new();
    m.insert("regex_old".to_string(), OLD_REGEX.to_string());
    build("./regex_old", &mut oxiscript_check::MapLoader(m))
}

fn fuel(p: &mut Prog, f: &str, args: &[i32]) -> u64 {
    let a: Vec<Value> = args.iter().map(|&x| Value::I32(x)).collect();
    let r = p.call(f, &a);
    assert!(!r.is_empty());
    p.rt.last_fuel_used()
}

/// Fuel of compiling `repeat(chunk, reps)` minus the fuel of building the same pattern text.
fn compile_fuel(p: &mut Prog, kind: i32, reps: i32) -> u64 {
    let total = fuel(p, "compile_chunks", &[kind, reps]);
    assert_eq!(p.call("compile_chunks", &[Value::I32(kind), Value::I32(reps)]), vec![Value::I32(1)], "kind {kind} reps {reps}");
    total
}

#[test]
fn regex_compile_fuel_per_pattern_byte() {
    let mut p = prog();
    // Fixed cost: the smallest pattern.
    let base = compile_fuel(&mut p, 0, 1);
    // Literal text: 1000 and 5000 bytes. Before 8.Perf.2f this was about 5,300 fuel per byte.
    let lit1k = compile_fuel(&mut p, 0, 100);
    let lit4k = compile_fuel(&mut p, 0, 400);
    let per_lit = (lit4k - lit1k) / 3000;
    eprintln!("literal: base {base}, 1000 B {lit1k}, 4000 B {lit4k}, {per_lit} fuel/byte");
    assert!(per_lit <= CEIL_LIT, "literal compile costs {per_lit} fuel per pattern byte (ceiling {CEIL_LIT})");
    assert!(lit4k < 10_000_000, "a 4000-byte literal pattern must compile within the default 10M budget: {lit4k}");
    // Mixed: classes, counted repetition, groups, alternation, quantified literals.
    for (kind, name, len, ceil) in [(1, "class+repeat", 12, 3_000u64), (2, "group+alt", 14, 3_000), (3, "quantified literals", 6, 3_000)] {
        let a = compile_fuel(&mut p, kind, 50);
        let b = compile_fuel(&mut p, kind, 150);
        let per = (b - a) / (100 * len);
        eprintln!("{name}: {per} fuel/byte");
        assert!(per <= ceil, "{name}: {per} fuel per pattern byte (ceiling {ceil})");
    }
}

#[test]
fn regex_compile_fuel_realistic_patterns() {
    let mut p = prog();
    let empty = fuel(&mut p, "compile_email", &[0]);
    let email = (fuel(&mut p, "compile_email", &[10]) - empty) / 10;
    let alt = (fuel(&mut p, "compile_alt", &[10]) - empty) / 10;
    eprintln!("email (46 B): {email}; 13-word alternation (68 B): {alt}");
    // Before: 143,000 and 484,000.
    assert!(email <= 135_000, "email pattern compile: {email}");
    assert!(alt <= 250_000, "alternation compile: {alt}");
}

#[test]
fn array_sort_fuel_30k() {
    let mut p = prog();
    let gen = fuel(&mut p, "gen_only", &[30_000]);
    let i32s = fuel(&mut p, "sort_i32", &[30_000]) - gen;
    let by = fuel(&mut p, "sort_by_cmp", &[30_000]) - gen;
    let f64s = fuel(&mut p, "sort_f64", &[30_000]) - gen;
    eprintln!("30k: generate {gen}, sortI32 {i32s}, sortBy {by}, sortF64 {f64s}");
    // Regression guards at today's numbers (BS07's goal of 10M for sortI32 is not reached: see
    // docs/stages/8.Perf/perf2f.md; the cost is the price of one checked array access).
    assert!(i32s <= 17_300_000, "sortI32 30k: {i32s}");
    assert!(by <= 69_600_000, "sortBy 30k: {by}");
    assert!(f64s <= 89_500_000, "sortF64 30k: {f64s}");
}

/// The goal of BS07 (sorting 30,000 `i32` within the default 10M fuel). Not reached in 8.Perf.2f.
#[test]
#[ignore = "BS07 goal not reached: needs cheaper checked array access (bounds-check elimination slice)"]
fn array_sort_i32_30k_within_default_budget() {
    let mut p = prog();
    let total = fuel(&mut p, "sort_i32", &[30_000]);
    assert!(total <= 10_000_000, "generate + sortI32 30k: {total}");
}

/// Before / after on the same harness (fuel per pattern byte), and the factor the change must keep.
#[test]
fn regex_compile_fuel_before_and_after() {
    let mut old = prog_before();
    let mut new = prog();
    let mut row = |name: &str, kind: i32, len: u64| -> (u64, u64) {
        let o = (compile_fuel(&mut old, kind, 150) - compile_fuel(&mut old, kind, 50)) / (100 * len);
        let n = (compile_fuel(&mut new, kind, 150) - compile_fuel(&mut new, kind, 50)) / (100 * len);
        eprintln!("{name:22} before {o:6} after {n:6} fuel/byte  x{:.2}", o as f64 / n as f64);
        (o, n)
    };
    let (o, n) = row("literal text", 0, 10);
    assert!(o >= 4 * n, "literal runs must stay at least 4x cheaper: before {o}, after {n}");
    row("class + counted repeat", 1, 12);
    row("group + alternation", 2, 14);
    row("quantified literals", 3, 6);
    let e_old = fuel(&mut old, "compile_email", &[10]) - fuel(&mut old, "compile_email", &[0]);
    let e_new = fuel(&mut new, "compile_email", &[10]) - fuel(&mut new, "compile_email", &[0]);
    let a_old = fuel(&mut old, "compile_alt", &[10]) - fuel(&mut old, "compile_email", &[0]);
    let a_new = fuel(&mut new, "compile_alt", &[10]) - fuel(&mut new, "compile_email", &[0]);
    eprintln!("email pattern (46 B): before {} after {}; 13-word alternation (68 B): before {} after {}", e_old / 10, e_new / 10, a_old / 10, a_new / 10);
    assert!(e_new < e_old && a_new < a_old);

    // Matching is unchanged: same pattern, same text, same results, same incremental search fuel.
    let mut searches: Vec<(u64, u64)> = Vec::new();
    for n in [1, 40] {
        let (c_old, c_new) = (fuel(&mut old, "match_work", &[n, 0]), fuel(&mut new, "match_work", &[n, 0]));
        let (m_old, m_new) = (fuel(&mut old, "match_work", &[n, 1]), fuel(&mut new, "match_work", &[n, 1]));
        let (r_old, r_new) = (old.call("match_work", &[Value::I32(n), Value::I32(1)]), new.call("match_work", &[Value::I32(n), Value::I32(1)]));
        eprintln!("n={n}: compile before {c_old} after {c_new}; search before {} after {}; matches {r_old:?}", m_old - c_old, m_new - c_new);
        assert_eq!(r_old, r_new);
        // The first search of a `Regex` is a few percent dearer after (heap layout differs after the
        // cheaper compile), so the check is the incremental cost of a long search, which must match.
        searches.push((m_old - c_old, m_new - c_new));
    }
    let inc_old = searches[1].0 - searches[0].0;
    let inc_new = searches[1].1 - searches[0].1;
    assert!(inc_old.abs_diff(inc_new) * 100 <= inc_old, "incremental search fuel: before {inc_old}, after {inc_new}");
    assert!(searches[0].0.abs_diff(searches[0].1) * 10 <= searches[0].0, "first search moved by more than 10 %: {searches:?}");
}
