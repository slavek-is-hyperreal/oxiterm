//! BAD ACTOR, 8.S5 round R1 part b: attacks on the AWFY F-1..F-4 fixes (nullable `===`, `let x: T;` placeholders,
//! narrowing across field writes, copy-on-write through nullable places). Each program here passes `oxi check` and
//! must lower and run with the meaning the checker assumed, without leaks (`run_log` also checks Stub parity).
#![allow(clippy::pedantic, dead_code)]
mod common;
use common::*;

#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

/// `u?.kind` (optional chaining onto the discriminant of a nullable union) passed `oxi check` and failed in the
/// lowering (`OXS-E0702: tag needs a union reference`): the discriminant read ignored the `?.`. Also inside `===`.
#[test]
fn optional_discriminant_lowers() {
    let src = r#"
import { Log } from "host:log";
type U = { kind: "a"; v: i32 } | { kind: "b" };
type N = { kind: 1; v: i32 } | { kind: 2 };
type Bo = { kind: true; v: i32 } | { kind: false };
struct W { u: U | null; }
function s(u: U | null): string {
  const k = u?.kind;
  return `${u?.kind === "a"} ${u?.kind !== "b"} ${k === "b"} ${k === null} ${k ?? "none"}`;
}
function n(u: N | null): string {
  const k = u?.kind;
  return `${u?.kind === 1} ${u?.kind !== 2} ${k === 2} ${k === null}`;
}
function b(u: Bo | null): string {
  return `${u?.kind === true} ${u?.kind === false}`;
}
function w(x: W): bool {
  return x.u?.kind === "a";
}
export function main(log: Log): void {
  log.write(2, `${s({ kind: "a", v: 1 })} | ${s({ kind: "b" })} | ${s(null)}`);
  log.write(2, `${n({ kind: 1, v: 0 })} | ${n({ kind: 2 })} | ${n(null)}`);
  log.write(2, `${b({ kind: true, v: 0 })} | ${b({ kind: false })} | ${b(null)}`);
  log.write(2, `${w({ u: { kind: "a", v: 1 } })} ${w({ u: { kind: "b" } })} ${w({ u: null })}`);
}
"#;
    run_log(
        src,
        &[
            "true true false false a | false false true false b | false true false true none",
            "true true false false | false false true false | false true false true",
            "true false | false true | false false",
            "true false false",
        ],
    );
}

/// Nullable `===` with side effects on both sides: each operand evaluated exactly once, left to right, owned
/// results (fresh objects, concatenated strings) released on every branch; NaN and -0.0 by IEEE.
#[test]
fn nullable_equality_order_once_and_ieee() {
    let src = r#"
import { Log } from "host:log";
class B { n: i32 = 7; }
enum Color { Red, Green }
class Tr {
  s: string = "";
  hit(tag: string): void { this.s = this.s + tag; }
}
function nb(t: Tr, tag: string, b: B | null): B | null { t.hit(tag); return b; }
function mk(t: Tr, tag: string, isNull: bool): B | null { t.hit(tag); return isNull ? null : new B(); }
function mkf(t: Tr, tag: string, v: f64 | null): f64 | null { t.hit(tag); return v; }
function ms(t: Tr, tag: string, v: string | null): string | null { t.hit(tag); return v; }
function ms2(t: Tr, tag: string, v: string): string { t.hit(tag); return v; }
function bc(bn: bool | null, bt: bool | null, cn: Color | null): string {
  return `${bn === false} ${bt === true} ${bt !== false} ${cn === Color.Green} ${cn === Color.Red} ${bn === bt} ${bn === bn}`;
}
export function main(log: Log): void {
  const t = new Tr();
  const b = new B();
  log.write(2, `${nb(t, "a", b) === nb(t, "b", b)} ${nb(t, "c", null) === nb(t, "d", b)} ${nb(t, "e", b) !== nb(t, "f", null)} ${t.s}`);
  const t2 = new Tr();
  log.write(2, `${mk(t2, "a", false) === mk(t2, "b", false)} ${mk(t2, "c", true) === mk(t2, "d", true)} ${mk(t2, "e", true) !== mk(t2, "f", false)} ${t2.s}`);
  const nan = 0.0 / 0.0;
  const t3 = new Tr();
  log.write(2, `${mkf(t3, "a", nan) === mkf(t3, "b", nan)} ${mkf(t3, "c", nan) !== mkf(t3, "d", nan)} ${mkf(t3, "e", nan) === nan} ${nan !== mkf(t3, "f", nan)} ${mkf(t3, "g", null) !== nan} ${mkf(t3, "h", -0.0) === 0.0} ${t3.s}`);
  const t4 = new Tr();
  log.write(2, `${ms(t4, "a", "x" + "y") === ms2(t4, "b", "xy")} ${ms2(t4, "c", "q") === ms(t4, "d", null)} ${ms(t4, "e", null) === ms(t4, "f", null)} ${t4.s}`);
  log.write(2, bc(null, true, Color.Green));
}
"#;
    run_log(
        src,
        &[
            "true false true abcdef",
            "false true true abcdef",
            "false true false true true true abcdefgh",
            "true false true abcdef",
            "false true true true false false true",
        ],
    );
}

/// `let x: T;` placeholders: assigned on every path in a `switch`, twice in a row, in a `while (true)` before
/// `break`, captured after assignment, and never assigned on a path that returns early (the null placeholder is
/// released at scope end). Leak-free in Linked, same log in Stub.
#[test]
fn uninitialised_placeholders_released_on_every_path() {
    let src = r#"
import { Log } from "host:log";
class B { n: i32 = 7; }
function f(c: i32): i32 {
  let x: B;
  switch (c) {
    case 0:
      x = new B();
    case 1:
      x = new B();
      x.n = 9;
    default:
      return -1;
  }
  return x.n;
}
function g(): i32 {
  let x: B;
  x = new B();
  x = new B();
  const h = (): i32 => x.n;
  return h();
}
function w(): i32 {
  let x: B;
  while (true) {
    x = new B();
    break;
  }
  return x.n;
}
function early(c: bool): i32 {
  let x: B;
  let fx: () => i32;
  let s: string;
  if (!c) {
    return 0;
  }
  x = new B();
  s = "k" + "v";
  fx = (): i32 => x.n + s.byteLength;
  return fx();
}
export function main(log: Log): void {
  log.write(2, `${f(0)} ${f(1)} ${f(2)} ${g()} ${w()} ${early(false)} ${early(true)}`);
}
"#;
    run_log(src, &["7 9 -1 7 7 0 9"]);
}

/// Copy-on-write through nullable places: a mutating struct method writing `this.s.inner.v` with both levels
/// narrowed from `| null`; a local copy of an `S | null` written through after narrowing (the original keeps its
/// value; arrays are reference objects shared by shallow struct copies, `contracts.md`); a closure writing a
/// narrowed captured `S | null`; array elements copied out and written.
#[test]
fn cow_through_nullable_places() {
    let src = r#"
import { Log } from "host:log";
struct In { v: i32; xs: i32[]; }
struct S { n: i32; inner: In | null; items: In[]; }
struct H {
  s: S | null;
  mutating bump(): i32 {
    if (this.s !== null && this.s.inner !== null) {
      this.s.inner.v += 10;
      this.s.inner.xs[0] = 7;
      this.s.items[0].v = 3;
      return this.s.inner.v;
    }
    return -1;
  }
}
function mk(): S {
  return { n: 1, inner: { v: 2, xs: [1, 2] }, items: [{ v: 0, xs: [] }] };
}
function deep(a: S | null): string {
  let b = a;
  if (b !== null && b.inner !== null) {
    b.inner.v = 9;
    b.inner.xs[1] = 99;
    b.n++;
    b.n *= 3;
  }
  const av = a === null ? -1 : (a.inner === null ? -2 : a.inner.v);
  const bv = b === null ? -1 : (b.inner === null ? -2 : b.inner.v);
  const an = a === null ? -1 : a.n;
  const bn = b === null ? -1 : b.n;
  return `${av} ${bv} ${an} ${bn}`;
}
function cl(a: S | null): string {
  const keep = a;
  if (a === null) {
    return "null";
  }
  const g = (): void => {
    a.n += 1;
  };
  g();
  g();
  const kn = keep === null ? -1 : keep.n;
  return `${a.n} ${kn}`;
}
function arr(xs: (S | null)[]): string {
  let out = "";
  for (const i of range(0, xs.length)) {
    let e = xs[i];
    if (e !== null) {
      e.n = e.n * 10;
      if (e.inner !== null) {
        e.inner.v -= 1;
      }
      out = out + `${e.n},`;
    }
  }
  const x0 = xs[0];
  return `${out} ${x0 === null ? -1 : x0.n}`;
}
export function main(log: Log): void {
  let h: H = { s: mk() };
  const h2 = h;
  log.write(2, `${h.bump()} ${h.bump()} ${h2.s === null || h2.s.inner === null ? -1 : h2.s.inner.v}`);
  log.write(2, deep(mk()));
  log.write(2, deep(null));
  log.write(2, cl(mk()));
  log.write(2, cl(null));
  log.write(2, arr([mk(), null, mk()]));
}
"#;
    run_log(src, &["12 22 2", "2 9 1 6", "-1 -1 -1 -1", "3 1", "null", "10,10, 1"]);
}

// ---------------------------------------------------------------- differential fuzz of nullable `===`

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[derive(Clone, Copy, PartialEq)]
enum K {
    Class,
    Int,
    Float,
    Str,
    Bool,
    Enum,
}

/// One operand: `None` = null; the payload is an index into the kind's value table.
fn value_src(k: K, v: usize) -> String {
    match k {
        K::Class => format!("bs[{v}]"),
        K::Int => ["-1", "0", "7", "2147483647"][v].to_string(),
        K::Float => ["0.0", "-0.0", "nan", "1.5"][v].to_string(),
        K::Str => ["\"\"", "\"ab\"", "(\"a\" + \"b\")", "\"b\""][v].to_string(),
        K::Bool => ["true", "false", "true", "false"][v].to_string(),
        K::Enum => ["Color.Red", "Color.Green", "Color.Blue", "Color.Red"][v].to_string(),
    }
}

fn values_equal(k: K, a: usize, b: usize) -> bool {
    match k {
        K::Class => a == b,
        K::Int => a == b,
        K::Float => {
            let f = [0.0f64, -0.0, f64::NAN, 1.5];
            f[a] == f[b]
        }
        K::Str => {
            let s = ["", "ab", "ab", "b"];
            s[a] == s[b]
        }
        K::Bool => [true, false, true, false][a] == [true, false, true, false][b],
        K::Enum => [0, 1, 2, 0][a] == [0, 1, 2, 0][b],
    }
}

fn ty_name(k: K) -> &'static str {
    match k {
        K::Class => "B",
        K::Int => "i32",
        K::Float => "f64",
        K::Str => "string",
        K::Bool => "bool",
        K::Enum => "Color",
    }
}

/// An operand expression and the tag it logs (if it is a call). `nullable` operands go through a traced
/// function returning `T | null`; plain ones are a value expression or a traced `T` call.
fn operand(r: &mut Rng, k: K, v: Option<usize>, nullable: bool, tag: char, local_ok: bool) -> (String, Option<char>) {
    let t = ty_name(k);
    if nullable && v.is_none() && local_ok && r.below(2) == 0 {
        // a local the checker narrowed to `null` (lowered without a value)
        return (format!("z{}", t.to_lowercase()), None);
    }
    if nullable {
        let inner = match v {
            Some(i) => value_src(k, i),
            None => "null".to_string(),
        };
        let _ = t;
        (format!("tn{}(t, \"{tag}\", {inner})", t.to_lowercase()), Some(tag))
    } else {
        let i = v.expect("non-null");
        if r.below(2) == 0 {
            (value_src(k, i), None)
        } else {
            (format!("tv{}(t, \"{tag}\", {})", t.to_lowercase(), value_src(k, i)), Some(tag))
        }
    }
}

fn eq_program(seed: u64, n: usize) -> (String, Vec<String>) {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let kinds = [K::Class, K::Int, K::Float, K::Str, K::Bool, K::Enum];
    let mut helpers = String::new();
    for k in kinds {
        let t = ty_name(k);
        let l = t.to_lowercase();
        helpers.push_str(&format!(
            "function tn{l}(t: Tr, tag: string, v: {t} | null): {t} | null {{ t.hit(tag); return v; }}\n\
             function tv{l}(t: Tr, tag: string, v: {t}): {t} {{ t.hit(tag); return v; }}\n"
        ));
    }
    let mut body = String::new();
    for k in kinds {
        let t = ty_name(k);
        body.push_str(&format!("  const z{}: {t} | null = null;\n", t.to_lowercase()));
    }
    let mut want = Vec::new();
    for _ in 0..n {
        let k = kinds[r.below(kinds.len() as u64) as usize];
        let ln = r.below(3) != 0;
        let rn = if ln { r.below(2) == 0 } else { true };
        let pick = |r: &mut Rng, nullable: bool| -> Option<usize> {
            if nullable && r.below(3) == 0 {
                None
            } else {
                Some(r.below(4) as usize)
            }
        };
        let (lv, rv) = (pick(&mut r, ln), pick(&mut r, rn));
        let ne = r.below(2) == 0;
        // `null === T` is rejected by the checker, `null === T | null` is accepted
        let (ls, lt) = operand(&mut r, k, lv, ln, 'l', rn);
        let (rs, rt) = operand(&mut r, k, rv, rn, 'r', ln && !ls.starts_with('z'));
        let (ls, rs, lt, rt) = if r.below(2) == 0 { (ls, rs, lt, rt) } else { (rs, ls, rt, lt) };
        let eq = match (lv, rv) {
            (None, None) => true,
            (Some(a), Some(b)) => values_equal(k, a, b),
            _ => false,
        };
        let res = eq != ne;
        let op = if ne { "!==" } else { "===" };
        // wrap in a context: plain, `&&`, `?:`
        let (expr, res) = match r.below(3) {
            0 => (format!("{ls} {op} {rs}"), res),
            1 => (format!("(t.s.byteLength === 0 && {ls} {op} {rs})"), res),
            _ => (format!("({ls} {op} {rs} ? 1 : 2) === 1"), res),
        };
        body.push_str(&format!("  t.s = \"\";\n  log.write(2, `${{{expr}}}|${{t.s}}`);\n"));
        let trace: String = [lt, rt].iter().flatten().collect();
        want.push(format!("{res}|{trace}"));
    }
    let src = format!(
        "import {{ Log }} from \"host:log\";\nclass B {{ n: i32 = 1; }}\nenum Color {{ Red, Green, Blue }}\n\
         class Tr {{\n  s: string = \"\";\n  hit(tag: string): void {{ this.s = this.s + tag; }}\n}}\n{helpers}\
         export function main(log: Log): void {{\n  const t = new Tr();\n  const bs: B[] = [new B(), new B(), new B(), new B()];\n  const nan = 0.0 / 0.0;\n{body}}}\n"
    );
    (src, want)
}

/// Differential fuzz: random `T | null` / `T` comparisons (classes by identity, `i32`, `f64` with NaN and -0.0,
/// `string` by content with owned operands, `bool`, enums), either order, `===` and `!==`, in plain, `&&` and `?:`
/// contexts; result and evaluation trace (each operand exactly once, left to right) against a model; leak-free.
#[test]
fn fuzz_nullable_equality_against_model() {
    let base = fuzz_seed::seed("fuzz_nullable_equality_against_model", 0x5EED_51B1);
    for i in 0..12u64 {
        let (src, want) = eq_program(base.wrapping_add(i), 24);
        let w: Vec<&str> = want.iter().map(String::as_str).collect();
        run_log(&src, &w);
    }
}

/// `switch` over a `T | null` scrutinee with value labels (strings, numbers, enums, `bool`, a computed label, a
/// narrowed scrutinee, no default) passed `oxi check` and failed in the lowering (`OXS-E0702`: the label was
/// compared with the nullable, boxed scrutinee; for integers an IR `switch` was emitted on it). Also `u?.kind`.
#[test]
fn switch_over_nullable_scrutinee_lowers() {
    let src = r#"
import { Log } from "host:log";
enum Color { Red, Green, Blue }
type U = { kind: "a"; v: i32 } | { kind: "b" };
function e(x: Color | null): i32 {
  switch (x) {
    case Color.Red:
      return 1;
    case Color.Green:
    case Color.Blue:
      return 2;
    case null:
      return 3;
    default:
      return 9;
  }
}
function b(x: bool | null): i32 {
  switch (x) {
    case true:
      return 1;
    case false:
      return 2;
    case null:
      return 3;
    default:
      return 9;
  }
}
function f(x: f64 | null): i32 {
  switch (x) {
    case 0.0:
      return 1;
    case null:
      return 3;
    default:
      return 2;
  }
}
function s(x: string | null, suffix: string): i32 {
  switch (x) {
    case "a" + suffix:
      return 1;
    case null:
      return 3;
    default:
      return 2;
  }
}
function n(x: i32 | null): i32 {
  switch (x) {
    case 1:
      return 1;
    case null:
      return 3;
    default:
      return 2;
  }
}
function nar(x: i64 | null): i64 {
  if (x === null) {
    return -1;
  }
  switch (x) {
    case 5i64:
      return 50;
    default:
      return x;
  }
}
function noDefault(x: u8 | null): i32 {
  let r = 0;
  switch (x) {
    case 200u8:
      r = 1;
    case null:
      r = 3;
    default:
  }
  return r;
}
function k(u: U | null): i32 {
  switch (u?.kind) {
    case "a":
      return 1;
    case null:
      return 3;
    default:
      return 2;
  }
}
export function main(log: Log): void {
  log.write(2, `${e(Color.Red)} ${e(Color.Blue)} ${e(null)} ${b(true)} ${b(false)} ${b(null)}`);
  log.write(2, `${f(0.0)} ${f(-0.0)} ${f(0.0 / 0.0)} ${f(null)} ${s("ab", "b")} ${s("a", "b")} ${s(null, "b")}`);
  log.write(2, `${nar(5i64)} ${nar(7i64)} ${nar(null)} ${noDefault(200u8)} ${noDefault(1u8)} ${noDefault(null)}`);
  log.write(2, `${n(1)} ${n(2)} ${n(null)} ${k({ kind: "a", v: 1 })} ${k({ kind: "b" })} ${k(null)}`);
}
"#;
    run_log(src, &["1 2 3 1 2 3", "1 1 2 3 1 2 3", "50 7 -1 1 0 3", "1 2 3 1 2 3"]);
}

/// `let x: B;` declared inside a loop body, assigned only after a `continue` on some iterations: every iteration's
/// placeholder or object is released (leak check), and a closure created after the assignment sees that iteration's
/// object.
#[test]
fn placeholder_in_loop_body_with_continue() {
    let src = r#"
import { Log } from "host:log";
class B {
  n: i32;
  constructor(n: i32) {
    this.n = n;
  }
}
export function main(log: Log): void {
  const fs: (() => i32)[] = [];
  let out = "";
  for (const i of range(0, 6)) {
    let x: B;
    let s: string;
    if (i % 2 === 0) {
      continue;
    }
    x = new B(i);
    s = `s${i}`;
    fs.push((): i32 => x.n * 10 + s.byteLength);
    out = out + `${x.n}`;
  }
  let t = 0;
  for (const f of fs) {
    t = t + f();
  }
  log.write(2, `${out} ${t}`);
}
"#;
    run_log(src, &["135 96"]);
}
