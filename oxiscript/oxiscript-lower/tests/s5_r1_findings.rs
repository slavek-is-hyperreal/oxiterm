//! 8.S5 round R1, AWFY findings F-1 to F-4: what `oxi check` accepts must lower and run (leak-free), with the
//! behaviour the language promises. Sources and expected logs are in `tests/fixtures/s5_r1/`.
#![allow(clippy::pedantic, dead_code)]
mod common;
use common::*;

fn expected(text: &str) -> Vec<&str> {
    text.lines().collect()
}

/// F-1: `===` / `!==` between `T | null` and `T`, and between two nullable values (class identity, `string`,
/// numbers, `bool`, enums); includes operands narrowed on one side, either operand order, joins inside
/// `&&` / `?:`, loops, and a local narrowed to `null`.
#[test]
fn f1_equality_with_nullable_operands() {
    // `run_log` also checks leaks and Stub-runtime parity
    run_log(include_str!("fixtures/s5_r1/eq_nullable.oxs"), &expected(include_str!("fixtures/s5_r1/eq_nullable.expected")));
}

/// F-2: `let x: T;` without an initialiser, assigned on every path (class, struct, union, closure, string, array;
/// captured by a closure).
#[test]
fn f2_declaration_without_initialiser() {
    run_log(include_str!("fixtures/s5_r1/uninit_decl.oxs"), &expected(include_str!("fixtures/s5_r1/uninit_decl.expected")));
}

/// F-3 and F-4: narrowing that the checker now keeps across a field write in a closure or a loop must lower and run,
/// including a struct field write through a variable narrowed from `S | null`.
#[test]
fn f3_f4_narrowing_survives_field_writes() {
    run_log(include_str!("fixtures/s5_r1/narrow_ok.oxs"), &["closureField 3 0 1", "outerGuard 5 0", "loopField 4 0 2", "structRoot 12 0"]);
}

/// Writing a field of a nullable struct variable narrowed to non-null used to fail in the lowering (`OXS-E0702`).
#[test]
fn write_through_narrowed_nullable_struct_variable() {
    let src = r#"
import { Log } from "host:log";
struct S { n: i32; }
function a(s: S | null): i32 {
  if (s === null) {
    return 0;
  }
  s.n += 1;
  s.n = s.n * 2;
  return s.n;
}
function b(s: S | null, c: bool): i32 {
  if (s !== null) {
    const copy: S = s;
    if (c) {
      s.n = 100;
    }
    return s.n + copy.n;
  }
  return -1;
}
export function main(log: Log): void {
  log.write(2, `${a({ n: 1 })} ${a(null)} ${b({ n: 5 }, true)} ${b({ n: 5 }, false)} ${b(null, true)}`);
}
"#;
    run_log(src, &["4 0 105 10 -1"]);
}

/// The same bug class through the other place kinds: a variable captured and written by a closure (a cell), and a
/// struct field of type `Inner | null` narrowed and written through.
#[test]
fn write_through_narrowed_nullable_in_cells_and_fields() {
    let src = r#"
import { Log } from "host:log";
struct S { n: i32; }
struct Inner { v: i32; }
struct T { inner: Inner | null; }
function viaClosure(s: S | null): i32 {
  if (s === null) {
    return 0;
  }
  const g = (): void => {
    s.n = 1;
  };
  g();
  return s.n;
}
function viaField(t: T): i32 {
  if (t.inner === null) {
    return 0;
  }
  t.inner.v = 5;
  t.inner.v += 1;
  return t.inner.v;
}
export function main(log: Log): void {
  const a: T = { inner: { v: 1 } };
  const b: T = { inner: null };
  log.write(2, `${viaClosure({ n: 5 })} ${viaClosure(null)} ${viaField(a)} ${viaField(b)} ${a.inner === null ? -1 : 0}`);
}
"#;
    run_log(src, &["1 0 6 0 0"]);
}
