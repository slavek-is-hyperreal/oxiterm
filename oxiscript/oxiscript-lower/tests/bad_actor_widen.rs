#![allow(clippy::pedantic, clippy::nursery, dead_code)]
//! BAD ACTOR for 8.Widen (D-37), runtime side. `probe_widen_*` = attack held; `r_widen_*` = finding.
mod common;
use common::*;
use oxiscript_runtime::Value;

fn i(v: i32) -> Value {
    Value::I32(v)
}

#[test]
fn probe_widen_generic_class_explicit_type_arg() {
    // `new Box<i64>(n)` and `b.set(n)` widen u32 -> i64 into a `T` slot of a generic class.
    let mut p = Prog::new(
        r#"
class Box<T> { v: T; constructor(v: T) { this.v = v; } set(v: T): void { this.v = v; } get(): T { return this.v; } }
@host export function ctor(n: u32): i64 { const b = new Box<i64>(n); return b.get(); }
@host export function setter(n: u32): i64 { const b = new Box<i64>(1i64); b.set(n); return b.get(); }
@host export function fbox(n: i32): f64 { const b = new Box<f64>(n); return b.get(); }
@host export function f32box(n: u16): f32 { const b = new Box<f32>(n); b.set(n); return b.get(); }
"#,
    );
    assert_eq!(p.call("ctor", &[i(-1)]), vec![Value::I64(4294967295)]);
    assert_eq!(p.call("setter", &[i(-1)]), vec![Value::I64(4294967295)]);
    assert_eq!(p.call("fbox", &[i(i32::MIN)]), vec![Value::F64(-2147483648.0)]);
    assert_eq!(p.call("f32box", &[i(65535)]), vec![Value::F32(65535.0)]);
}

#[test]
fn probe_widen_inferred_closure_result() {
    // `arr.map((v) => v)` into i64[] and `ap(n, (t) => t)` into i64: the closure result widens.
    let mut p = Prog::new(
        r#"
function ap<T, U>(x: T, f: (t: T) => U): U { return f(x); }
@host export function viaAp(n: i32): i64 { return ap(n, (t) => t); }
@host export function viaApConst(n: i32): i64 { const r: i64 = ap(n, (t) => t); return r; }
@host export function viaMap(n: i32): i64 {
  const a: i32[] = [n, n];
  const m: i64[] = a.map((v) => v);
  return m[0] + m[1];
}
@host export function viaMapU(n: u32): f64 {
  const a: u32[] = [n];
  const m: f64[] = a.map((v) => v);
  return m[0];
}
"#,
    );
    assert_eq!(p.call("viaAp", &[i(-5)]), vec![Value::I64(-5)]);
    assert_eq!(p.call("viaApConst", &[i(i32::MIN)]), vec![Value::I64(i32::MIN as i64)]);
    assert_eq!(p.call("viaMap", &[i(-3)]), vec![Value::I64(-6)]);
    assert_eq!(p.call("viaMapU", &[i(-1)]), vec![Value::F64(4294967295.0)]);
}

#[test]
fn probe_widen_closures_and_captures() {
    let mut p = Prog::new(
        r#"
function nest(x: i32): () => () => i64 { return () => () => x; }
function apply(f: (a: i32) => i64, n: i32): i64 { return f(n); }
@host export function cap(n: i32): i64 {
  let acc: i64 = 0i64;
  const arr: i32[] = [n, n];
  arr.forEach((v: i32) => { acc = v; });
  return acc;
}
@host export function nested(n: i32): i64 { return nest(n)()(); }
@host export function passClosure(n: i32): i64 { return apply((a: i32): i64 => a, n); }
@host export function exprClosure(n: u8): f64 { const h: (k: u8) => f64 = (k: u8) => k; return h(n); }
"#,
    );
    assert_eq!(p.call("cap", &[i(-9)]), vec![Value::I64(-9)]);
    assert_eq!(p.call("nested", &[i(i32::MIN)]), vec![Value::I64(i32::MIN as i64)]);
    assert_eq!(p.call("passClosure", &[i(-1)]), vec![Value::I64(-1)]);
    assert_eq!(p.call("exprClosure", &[i(255)]), vec![Value::F64(255.0)]);
}

#[test]
fn probe_widen_node_kinds() {
    let mut p = Prog::new(
        r#"
function tryit(r: Result<i32, string>): Result<i64, string> { const v: i64 = r?; return Ok(v); }
@host export function paren(x: i32): i64 { return ((x)); }
@host export function castThenWiden(x: i32): i64 { return (x as i16); }
@host export function castU(x: i32): f64 { return (x as u16); }
@host export function whole(c: bool, n: i32): i64 { const r: i64 = c ? n : n; return r; }
@host export function tryv(n: i32): i64 {
  const r = tryit(Ok(n));
  switch (r.kind) { case "ok": return r.value; case "err": return 0i64; }
}
"#,
    );
    assert_eq!(p.call("paren", &[i(-1)]), vec![Value::I64(-1)]);
    assert_eq!(p.call("castThenWiden", &[i(-300)]), vec![Value::I64(-300)]);
    assert_eq!(p.call("castU", &[i(65535)]), vec![Value::F64(65535.0)]);
    assert_eq!(p.call("whole", &[i(1), i(-7)]), vec![Value::I64(-7)]);
    assert_eq!(p.call("tryv", &[i(-7)]), vec![Value::I64(-7)]);
}

#[test]
fn probe_widen_stores_and_state() {
    let mut p = Prog::new(
        r#"
struct S { v: i64; w: f64; }
class C { v: i64 = 0i64; static tag: i32 = 0; }
let G: f64 = 0.0;
function dflt(k: i64 = 3): i64 { return k; }
@host export function arrays(n: u32): i64 {
  const a: i64[] = [0i64];
  a.push(n);
  a[0] = n;
  return a[0] + a[1];
}
@host export function fields(n: i32): f64 {
  let s: S = { v: 0i64, w: 0.0 };
  s.v = n;
  s.w = n;
  const c = new C();
  c.v = n;
  return (s.v as f64) + s.w + (c.v as f64);
}
@host export function glob(n: i32): f64 { G = n; return G; }
@host export function chain(n: u8): f64 {
  const a: i16 = n;
  const b: i32 = a;
  const c: i64 = b;
  const d: f64 = b;
  return d + (c as f64);
}
@host export function reassign(n: i32): i64 {
  let y: i64 = 0i64;
  y = n;
  y = y + 1i64;
  return y;
}
@host export function dd(): i64 { return dflt(); }
"#,
    );
    assert_eq!(p.call("arrays", &[i(-1)]), vec![Value::I64(8589934590)]);
    assert_eq!(p.call("fields", &[i(-4)]), vec![Value::F64(-12.0)]);
    assert_eq!(p.call("glob", &[i(i32::MIN)]), vec![Value::F64(-2147483648.0)]);
    assert_eq!(p.call("chain", &[i(255)]), vec![Value::F64(510.0)]);
    assert_eq!(p.call("reassign", &[i(-2)]), vec![Value::I64(-1)]);
    assert_eq!(p.call("dd", &[]), vec![Value::I64(3)]);
}

#[test]
fn probe_widen_bound_methods_and_host_calls() {
    let mut p = Prog::new(
        r#"
import { Log } from "host:log";
interface Sink { put(v: i64): i64; }
class S implements Sink { put(v: i64): i64 { return v; } }
function viaBound<T extends Sink>(s: T, n: u32): i64 { return s.put(n); }
@host export function bound(n: u32): i64 { return viaBound(new S(), n); }
export function main(log: Log): void {
  const lv: u8 = 255u8;
  log.write(lv, "x");
}
"#,
    );
    assert_eq!(p.call("bound", &[i(-1)]), vec![Value::I64(4294967295)]);
}

#[test]
fn probe_widen_float_bits() {
    let mut p = Prog::new(
        "@host export function w(x: f32): f64 { return x; }\n@host export function c(x: f32): f64 { return x as f64; }\n",
    );
    let bits: [u32; 9] = [
        0x7fc00000, 0x7fa00001, 0xffc12345, 0x7f800000, 0xff800000, 0x80000000, 0x00000001, 0x007fffff, 0x7f7fffff,
    ];
    for b in bits {
        let v = f32::from_bits(b);
        let want = (v as f64).to_bits();
        let Value::F64(got) = p.call("w", &[Value::F32(v)])[0].clone() else { panic!() };
        let Value::F64(via_as) = p.call("c", &[Value::F32(v)])[0].clone() else { panic!() };
        assert_eq!(got.to_bits(), via_as.to_bits(), "{b:#x}: widen vs as");
        if !v.is_nan() {
            assert_eq!(got.to_bits(), want, "{b:#x}: exact");
        } else {
            assert!(got.is_nan(), "{b:#x}");
        }
    }
}

#[test]
fn probe_widen_out_of_range_host_input_into_small_param() {
    // PRE-EXISTING ABI behaviour (not a widening finding): the host passes an out-of-range i32 for a
    // `u8` parameter; the widened result is whatever the engine does with the raw value.
    let mut p = Prog::new("@host export function w(x: u8): i64 { return x; }\n@host export function c(x: u8): i64 { return x as i64; }\n");
    for v in [-1, 300, i32::MIN] {
        let w = p.call("w", &[i(v)]);
        let c = p.call("c", &[i(v)]);
        assert_eq!(w, c, "widen and `as` must agree even for an out-of-range raw input {v}");
    }
}

#[test]
fn probe_widen_collections_and_builtin_args() {
    let mut p = Prog::new(
        r#"
import { Map, Set } from "std/collections";
@host export function mapw(n: i32): i64 {
  const m = new Map<i64, f64>();
  m.set(n, n);
  return m.getOr(n, 0.0) as i64;
}
@host export function setw(n: u32): bool {
  const s = new Set<i64>();
  s.add(n);
  return s.has(n);
}
@host export function sliceu8(n: u8): i32 {
  const a: i32[] = [1, 2, 3, 4];
  return a.slice(n, 3).length;
}
"#,
    );
    assert_eq!(p.call("mapw", &[i(-5)]), vec![Value::I64(-5)]);
    assert_eq!(p.call("setw", &[i(-1)]), vec![Value::I32(1)]);
    assert_eq!(p.call("sliceu8", &[i(1)]), vec![Value::I32(2)]);
}

#[test]
fn probe_widen_expression_forms_and_arithmetic_stays_narrow() {
    let mut p = Prog::new(
        r#"
struct S { v: i32; }
class K { x: u8 = 200u8; get(): i64 { return this.x; } }
@host export function coalesce(): i64 { const a: i32 | null = null; const r: i64 = a ?? -3; return r; }
@host export function member(n: i32): i64 { const s: S = { v: n }; const r: i64 = s.v; return r; }
@host export function index(n: i32): f64 { const a: i32[] = [n]; const r: f64 = a[0]; return r; }
@host export function unary(n: i32): i64 { const r: i64 = -n; return r; }
@host export function thisx(): i64 { return new K().get(); }
@host export function div(a: i32, b: i32): f64 { const r: f64 = a / b; return r; }
@host export function mul(a: i32, b: i32): i64 { const r: i64 = a * b; return r; }
"#,
    );
    assert_eq!(p.call("coalesce", &[]), vec![Value::I64(-3)]);
    assert_eq!(p.call("member", &[i(-8)]), vec![Value::I64(-8)]);
    assert_eq!(p.call("index", &[i(-8)]), vec![Value::F64(-8.0)]);
    assert_eq!(p.call("unary", &[i(i32::MAX)]), vec![Value::I64(-(i32::MAX as i64))]);
    assert_eq!(p.call("thisx", &[]), vec![Value::I64(200)]);
    // the operation happens in the SOURCE type, then widens (no C-style promotion): 7/2 is 3, not 3.5
    assert_eq!(p.call("div", &[i(7), i(2)]), vec![Value::F64(3.0)]);
    // ... and 46341*46341 overflows i32 and traps although the target is i64
    assert_eq!(p.call("mul", &[i(1000), i(1000)]), vec![Value::I64(1_000_000)]);
    p.call_err("mul", &[i(46341), i(46341)]);
    // `-n` for i32::MIN overflows in i32 as well
    p.call_err("unary", &[i(i32::MIN)]);
}
