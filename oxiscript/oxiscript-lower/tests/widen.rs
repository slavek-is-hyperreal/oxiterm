#![allow(clippy::pedantic, clippy::nursery)]
//! 8.Widen (D-37): the implicit widening must produce exactly what `x as T` produces, for every
//! allowed pair and every edge value, and every site the checker accepts must lower correctly.
mod common;
use common::*;
use oxiscript_runtime::Value;

const ALLOWED: &[(&str, &str)] = &[
    ("i8", "i16"), ("i8", "i32"), ("i8", "i64"), ("i16", "i32"), ("i16", "i64"), ("i32", "i64"),
    ("u8", "u16"), ("u8", "u32"), ("u8", "u64"), ("u16", "u32"), ("u16", "u64"), ("u32", "u64"),
    ("u8", "i16"), ("u8", "i32"), ("u8", "i64"), ("u16", "i32"), ("u16", "i64"), ("u32", "i64"),
    ("f32", "f64"),
    ("i8", "f32"), ("i16", "f32"), ("u8", "f32"), ("u16", "f32"),
    ("i8", "f64"), ("i16", "f64"), ("i32", "f64"), ("u8", "f64"), ("u16", "f64"), ("u32", "f64"),
];

fn range(t: &str) -> (i128, i128) {
    match t {
        "i8" => (i8::MIN as i128, i8::MAX as i128),
        "i16" => (i16::MIN as i128, i16::MAX as i128),
        "i32" => (i32::MIN as i128, i32::MAX as i128),
        "i64" => (i64::MIN as i128, i64::MAX as i128),
        "u8" => (0, u8::MAX as i128),
        "u16" => (0, u16::MAX as i128),
        "u32" => (0, u32::MAX as i128),
        "u64" => (0, u64::MAX as i128),
        _ => unreachable!(),
    }
}

fn int_edges(t: &str) -> Vec<i128> {
    let (lo, hi) = range(t);
    let mut v = vec![lo, lo + 1, 0, 1, hi - 1, hi];
    if lo < 0 {
        v.push(-1);
        v.push(-2);
    }
    // values around the float significand limits
    for k in [(1i128 << 24) - 1, 1 << 24, (1 << 24) + 1, (1i128 << 53) + 1] {
        if k >= lo && k <= hi {
            v.push(k);
            if lo < 0 {
                v.push(-k);
            }
        }
    }
    v.sort();
    v.dedup();
    v
}

fn enc_int(t: &str, v: i128) -> Value {
    match t {
        "i8" | "i16" | "i32" => Value::I32(v as i32),
        "u8" | "u16" | "u32" => Value::I32(v as u32 as i32),
        "i64" => Value::I64(v as i64),
        "u64" => Value::I64(v as u64 as i64),
        _ => unreachable!(),
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::F32(x), Value::F32(y)) => x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()),
        (Value::F64(x), Value::F64(y)) => x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()),
        _ => a == b,
    }
}

#[test]
fn widened_value_equals_the_as_conversion() {
    let mut src = String::new();
    for (a, b) in ALLOWED {
        src.push_str(&format!("@host export function w_{a}_{b}(x: {a}): {b} {{ return x; }}\n"));
        src.push_str(&format!("@host export function c_{a}_{b}(x: {a}): {b} {{ return x as {b}; }}\n"));
    }
    let mut p = Prog::new(&src);
    let mut n = 0;
    for (a, b) in ALLOWED {
        let mut inputs: Vec<(Value, Value)> = Vec::new(); // (argument, expected)
        if *a == "f32" {
            let vals = [
                0.0f32, -0.0, 1.5, -1.5, f32::MAX, f32::MIN, f32::MIN_POSITIVE, 1e-45, -1e-45, f32::INFINITY,
                f32::NEG_INFINITY, f32::NAN, 16777217.0, f32::EPSILON,
            ];
            for v in vals {
                inputs.push((Value::F32(v), Value::F64(v as f64)));
            }
        } else {
            for v in int_edges(a) {
                let expected = match *b {
                    "f32" => Value::F32(v as f32),
                    "f64" => Value::F64(v as f64),
                    _ => enc_int(b, v),
                };
                // the absolute value, not only agreement with `as`
                inputs.push((enc_int(a, v), expected));
            }
        }
        for (arg, expected) in inputs {
            let w = p.call(&format!("w_{a}_{b}"), std::slice::from_ref(&arg));
            let c = p.call(&format!("c_{a}_{b}"), std::slice::from_ref(&arg));
            assert!(same(&w[0], &c[0]), "{a}->{b} {arg:?}: widened {:?} but as gives {:?}", w[0], c[0]);
            assert!(same(&w[0], &expected), "{a}->{b} {arg:?}: got {:?}, exact value is {expected:?}", w[0]);
            n += 1;
        }
    }
    assert!(n > 150, "{n}");
}

#[test]
fn absolute_values() {
    let mut p = Prog::new(
        "@host export function a(x: u32): i64 { return x; }\n\
         @host export function b(x: u32): f64 { return x; }\n\
         @host export function c(x: i8): i64 { return x; }\n\
         @host export function d(x: u16): f32 { return x; }\n\
         @host export function e(x: i32): f64 { return x; }\n\
         @host export function f(x: u8): i32 { return x; }\n\
         @host export function g(x: u64): u64 { return x; }\n",
    );
    assert_eq!(p.call("a", &[Value::I32(-1)]), vec![Value::I64(4294967295)]);
    assert_eq!(p.call("b", &[Value::I32(-1)]), vec![Value::F64(4294967295.0)]);
    assert_eq!(p.call("c", &[Value::I32(-128)]), vec![Value::I64(-128)]);
    assert_eq!(p.call("d", &[Value::I32(65535)]), vec![Value::F32(65535.0)]);
    assert_eq!(p.call("e", &[Value::I32(i32::MIN)]), vec![Value::F64(-2147483648.0)]);
    assert_eq!(p.call("e", &[Value::I32(i32::MAX)]), vec![Value::F64(2147483647.0)]);
    assert_eq!(p.call("f", &[Value::I32(255)]), vec![Value::I32(255)]);
    assert_eq!(p.call("g", &[Value::I64(-1)]), vec![Value::I64(-1)]);
}

#[test]
fn every_accepted_site_lowers() {
    run_log(
        r#"
import { Log } from "host:log";
import { sqrt } from "std/math";
struct S { v: i64; }
class Box {
  v: f64;
  constructor(v: f64) { this.v = v; }
  set(x: i32): void { this.v = x; }
}
interface Scale { scale(x: i32): f64; }
class Doubler implements Scale {
  scale(x: i32): f64 { return x * 2; }
}
let g: i64 = 0;
const KA: i32 = 9;
const KB: i64 = KA;
class Fld { v: f64 = KA; }
function dflt(y: f64 = KA): f64 { return y; }
function nn(a: i32 | null): i64 { if (a !== null) { return a; } return 0i64; }
function takes(x: i64): i64 { return x + 1i64; }
function ret(x: i32): i64 { return x; }
function retAbs(x: i8): i64 { return x; }
function viaIface<T extends Scale>(s: T, n: i16): f64 { return s.scale(n); }
function block(n: u8): i64 {
  const h = (x: i64): i64 => { return x; };
  return h(n);
}
function id<T>(a: T, k: i64): i64 { return k; }
function same<T>(a: T): T { return a; }
class Cell<T> { v: T; constructor(v: T) { this.v = v; } put(x: T): void { this.v = x; } }
export function main(log: Log): void {
  const n: i32 = -7;
  const a: i64 = n;
  let b: f64 = 0.0;
  b = n;
  log.write(2, `${a} ${b}`);
  let s: S = { v: 0i64 };
  s.v = n;
  log.write(2, `${s.v}`);
  const bx = new Box(n);
  bx.set(5);
  log.write(2, `${bx.v}`);
  g = n;
  log.write(2, `${g} ${takes(n)} ${ret(n)} ${retAbs(-128i8)}`);
  const arr: i64[] = [1i64, 2i64];
  arr[0] = n;
  log.write(2, `${arr[0]} ${arr.length}`);
  const lv: u8 = 3u8;
  log.write(lv, `${sqrt(n * -n * -1 / 1)}`);
  log.write(2, `${viaIface(new Doubler(), 21i16)} ${block(200u8)}`);
  const f: (x: i64) => i64 = takes;
  log.write(2, `${f(n)} ${id<i32>(n, n)}`);
  const w: f64 = (n + 1) as f64;
  log.write(2, `${w}`);
  const cell = new Cell<i64>(n);
  cell.put(-8);
  const m2: u32 = 4000000000u32;
  cell.put(m2);
  log.write(2, `${same<i64>(n)} ${same<f64>(m2)} ${cell.v}`);
  const h: () => f64 = () => n;
  log.write(2, `${KB} ${new Fld().v} ${dflt()} ${dflt(2)} ${nn(n)} ${nn(null)} ${h()}`);
}
"#,
        &["-7 -7", "-7", "5", "-7 -6 -7 -128", "-7 2", "7", "42 200", "-6 -7", "-6", "-7 4000000000 4000000000", "9 9 9 2 -7 0 -7"],
    );
}
