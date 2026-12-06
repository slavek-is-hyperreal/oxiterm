//! BAD ACTOR round for D-57: runtime behaviour of derived `equals` / `hash`.
#![allow(clippy::pedantic)]

mod common;

use common::{run_log, Prog};
use oxiscript_runtime::Limits;

#[test]
fn equal_values_hash_equal_and_find_each_other_in_a_map() {
    // keys built independently (distinct arrays, strings, nullable, enum, small ints): same contents => same hash
    run_log(
        r#"
import { Log } from "host:log";
import { Map, Set } from "std/collections";

enum Color { Red, Green }
struct Inner implements HashEq { xs: i32[]; s: string; }
struct Key implements HashEq {
  a: i8;
  b: u64;
  c: bool;
  d: Color;
  e: Inner | null;
  f: Inner[];
}
type Tag implements HashEq = { kind: "none" } | { kind: "one"; k: Key } | { kind: "many"; ks: Key[] };

function mk(i: i32): Key {
  const xs: i32[] = [];
  for (const j of range(0, i)) { xs.push(j); }
  return { a: -1i8, b: 18446744073709551615u64, c: true, d: Color.Green, e: i === 0 ? null : { xs: xs, s: `s${i}` }, f: [{ xs: [i], s: "z" }] };
}

export function main(log: Log): void {
  let same = true;
  let found = true;
  const m = new Map<Key, i32>();
  for (const i of range(0, 40)) { m.set(mk(i), i); }
  for (const i of range(0, 40)) {
    if (mk(i).hash() !== mk(i).hash()) { same = false; }
    if (!m.has(mk(i))) { found = false; }
  }
  const t1: Tag = { kind: "many", ks: [mk(1), mk(2)] };
  const t2: Tag = { kind: "many", ks: [mk(1), mk(2)] };
  const s = new Set<Tag>();
  s.add(t1);
  log.write(2, `hash=${same} found=${found} size=${m.size()} tag=${t1 === t2} ${s.has(t2)}`);
}
"#,
        &["hash=true found=true size=40 tag=true true"],
    );
}

#[test]
fn map_churn_with_structural_keys_does_not_leak_or_lose_entries() {
    run_log(
        r#"
import { Log } from "host:log";
import { Map } from "std/collections";

struct Key implements HashEq { xs: i32[]; name: string; }
function mk(i: i32): Key { return { xs: [i, i +% 1, i +% 2], name: `n${i % 7}` }; }

export function main(log: Log): void {
  const m = new Map<Key, i32>();
  let live = 0;
  for (const round of range(0, 6)) {
    for (const i of range(0, 25)) {
      if (!m.has(mk(i))) { live = live + 1; }
      m.set(mk(i), round);
    }
    for (const i of range(0, 25)) {
      if (i % 3 !== round % 3) {
        if (m.remove(mk(i))) { live = live - 1; }
      }
    }
  }
  const counted = m.size() === live;
  m.clear();
  log.write(2, `counted=${counted} size=${m.size()}`);
}
"#,
        &["counted=true size=0"],
    );
}

#[test]
fn copies_are_independent_after_a_mutating_call_and_keys_do_not_change() {
    run_log(
        r#"
import { Log } from "host:log";
import { Map } from "std/collections";

struct Counter implements HashEq {
  n: i32;
  mutating bump(): void { this.n = this.n + 1; }
}
struct Pair implements Eq { a: Counter; b: Counter; }

export function main(log: Log): void {
  let c: Counter = { n: 1 };
  const before = c;
  const m = new Map<Counter, i32>();
  m.set(c, 10);
  c.bump();
  const p: Pair = { a: c, b: before };
  const q: Pair = { a: { n: 2 }, b: { n: 1 } };
  log.write(2, `${c === before} ${m.has(before)} ${m.has(c)} ${p === q} ${before.n}`);
}
"#,
        &["false true false true 1"],
    );
}

#[test]
fn deep_recursive_structures_trap_cleanly_instead_of_crashing() {
    // derived equality of a long recursive list recurses like a hand-written function: past the call-depth
    // limit it must stop with a stack-overflow trap, never crash the engine
    let src = r#"
type List implements Eq = { kind: "nil" } | { kind: "cons"; head: i32; tail: List };
let ga: List = { kind: "nil" };
let gb: List = { kind: "nil" };
@host export function build(n: i32): void {
  let a: List = { kind: "nil" };
  let b: List = { kind: "nil" };
  for (const i of range(0, n)) {
    a = { kind: "cons", head: i, tail: a };
    b = { kind: "cons", head: i, tail: b };
  }
  ga = a;
  gb = b;
}
@host export function cmp(): bool { return ga === gb; }
"#;
    let wasm = common::compile(src);
    let mut p = Prog::from_wasm_limits(wasm, Limits { fuel_per_call: 2_000_000_000, ..Limits::default() });
    p.call("build", &[oxiscript_runtime::Value::I32(100)]);
    assert_eq!(p.call("cmp", &[]), vec![oxiscript_runtime::Value::I32(1)]);
    p.call("build", &[oxiscript_runtime::Value::I32(50_000)]);
    let e = p.call_err("cmp", &[]);
    assert!(
        matches!(&e, oxiscript_runtime::Error::Trap(t) if matches!(t.cause, oxiscript_runtime::TrapCause::StackOverflow)),
        "{e}"
    );
}
