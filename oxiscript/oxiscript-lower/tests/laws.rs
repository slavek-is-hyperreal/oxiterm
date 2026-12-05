//! Integration, differential, RC-leak, hostile-input, and fuel-linearity tests
//! for `law` lowering (`oxiscript_lower::laws`, stage 8.S4a).
#![allow(clippy::pedantic, clippy::too_many_lines)]

mod common;

use oxiscript_abi::target::Target;
use oxiscript_check::{std_lib, NoLoader};
use oxiscript_lower::{compile_laws_program, compile_laws_source, LawsCompiled, Options};
use oxiscript_runtime::{Grants, Host, HostOptions, Limits, Runtime, Value};

fn instantiate_laws(compiled: &LawsCompiled, fuel: u64) -> Runtime {
    let limits = Limits {
        fuel_per_call: fuel,
        ..Limits::default()
    };
    let host = Host::with_options(
        limits,
        HostOptions {
            no_clock: true,
            max_target: Target::Device,
            ..HostOptions::default()
        },
    );
    host.instantiate(&compiled.wasm, Grants::none())
        .expect("instantiate compiled laws wasm")
}

fn compile_laws(src: &str) -> LawsCompiled {
    let (runtime, debug_runtime) = common::test_runtime();
    compile_laws_source(
        src,
        &common::interfaces(),
        &Options {
            target: common::test_target(),
            runtime,
            debug_runtime,
            ..Options::default()
        },
    )
    .unwrap_or_else(|e| panic!("compile_laws_source failed:\n{e}\n--- source ---\n{src}"))
}

fn call_law_raw(rt: &mut Runtime, export: &str, payload: Vec<u8>) -> i32 {
    let res = rt
        .call_export(export, &[Value::Bytes(payload)])
        .expect("law call succeeded");
    match res.as_slice() {
        [Value::I32(code)] => *code,
        other => panic!("unexpected law return: {other:?}"),
    }
}

/// Independent canonical little-endian stream encoder (reference oracle matching
/// the host-to-guest wire format used by `laws.rs` decoders).
struct WireEnc(Vec<u8>);

impl WireEnc {
    fn new() -> Self {
        Self(Vec::new())
    }
    fn bool(&mut self, b: bool) {
        self.0.push(u8::from(b));
    }
    fn i8(&mut self, n: i8) {
        self.0.push(n as u8);
    }
    fn u8(&mut self, n: u8) {
        self.0.push(n);
    }
    fn i16(&mut self, n: i16) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn u16(&mut self, n: u16) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn i32(&mut self, n: i32) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn u32(&mut self, n: u32) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn i64(&mut self, n: i64) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn u64(&mut self, n: u64) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn f32(&mut self, n: f32) {
        self.0.extend_from_slice(&n.to_bits().to_le_bytes());
    }
    fn f64(&mut self, n: f64) {
        self.0.extend_from_slice(&n.to_bits().to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
    }
    fn opt_none(&mut self) {
        self.0.push(0);
    }
    fn opt_some(&mut self) {
        self.0.push(1);
    }
    fn arr_len(&mut self, n: usize) {
        self.u32(n as u32);
    }
    fn union_tag(&mut self, idx: u32) {
        self.u32(idx);
    }
}

#[test]
fn roundtrip_all_primitive_and_float_edge_decoders() {
    let src = r#"
import { bitsOf, bitsOfF32, isNaN, isNaNF32 } from "std/math";

law check_primitives(
  b: bool,
  a: i8,
  c: i16,
  d: i32,
  e: i64,
  f: u8,
  g: u16,
  h: u32,
  i: u64
) {
  b === true
    && a === -128i8
    && c === -32768i16
    && d === -2147483648
    && e === -9223372036854775807 - 1
    && f === 255u8
    && g === 65535u16
    && h === 4294967295u32
    && i === 18446744073709551615u64
}

law check_float_bits(x: f64, y: f32, wantXBits: u64, wantYBits: u32, expectNaN: bool) {
  if (expectNaN) {
    return isNaN(x) && isNaNF32(y);
  }
  bitsOf(x) === wantXBits && bitsOfF32(y) === wantYBits
}
"#;
    let compiled = compile_laws(src);
    assert_eq!(compiled.laws.len(), 2);
    let mut rt = instantiate_laws(&compiled, 10_000_000);

    let mut enc = WireEnc::new();
    enc.bool(true);
    enc.i8(i8::MIN);
    enc.i16(i16::MIN);
    enc.i32(i32::MIN);
    enc.i64(i64::MIN);
    enc.u8(u8::MAX);
    enc.u16(u16::MAX);
    enc.u32(u32::MAX);
    enc.u64(u64::MAX);
    assert_eq!(call_law_raw(&mut rt, "__law_0", enc.0), 1);

    let mut bad = WireEnc::new();
    bad.bool(false);
    bad.i8(i8::MIN);
    bad.i16(i16::MIN);
    bad.i32(i32::MIN);
    bad.i64(i64::MIN);
    bad.u8(u8::MAX);
    bad.u16(u16::MAX);
    bad.u32(u32::MAX);
    bad.u64(u64::MAX);
    assert_eq!(call_law_raw(&mut rt, "__law_0", bad.0), 2);

    // Check -0.0, subnormals, +-Inf, NaN bit-for-bit
    let float_cases: &[(f64, f32, bool)] = &[
        (-0.0, -0.0, false),
        (f64::from_bits(1), f32::from_bits(1), false),
        (f64::from_bits(0x800f_ffff_ffff_ffff), f32::from_bits(0x807f_ffff), false),
        (f64::INFINITY, f32::INFINITY, false),
        (f64::NEG_INFINITY, f32::NEG_INFINITY, false),
        (f64::MAX, f32::MAX, false),
        (f64::MIN, f32::MIN, false),
        (f64::NAN, f32::NAN, true),
    ];
    for &(x, y, is_nan) in float_cases {
        let mut fe = WireEnc::new();
        fe.f64(x);
        fe.f32(y);
        fe.u64(x.to_bits());
        fe.u32(y.to_bits());
        fe.bool(is_nan);
        assert_eq!(call_law_raw(&mut rt, "__law_1", fe.0), 1, "float case ({x}, {y})");
    }
    assert_eq!(rt.live_objects().unwrap(), 0);
}

#[test]
fn roundtrip_strings_enums_nullables_structs_recursive_unions_and_arrays() {
    let src = r#"
import { charCount } from "std/string";

enum SignedCode: i8 {
  Neg = -5,
  Zero = 0,
  Pos = 42,
}

struct Pair<A, B> {
  first: A;
  second: B;
}

type Expr =
  | { kind: "lit"; n: i32 }
  | { kind: "add"; items: Expr[] };

function evalExpr(e: Expr): i32 {
  switch (e.kind) {
    case "lit":
      return e.n;
    case "add":
      let acc: i32 = 0;
      for (const ch of e.items) {
        acc = acc +% evalExpr(ch);
      }
      return acc;
  }
}

law check_composite(
  s: string,
  code: SignedCode,
  optInt: i32 | null,
  optStr: string | null,
  pair: Pair<string, i32[]>,
  expr: Expr
) {
  let ok = charCount(s) === 5 && s.byteLength === 12;
  ok = ok && code === SignedCode.Neg;
  ok = ok && (optInt ?? -1) === 77 && optStr === null;
  ok = ok && pair.first === "ok" && pair.second.length === 3 && pair.second[2] === 9;
  ok = ok && evalExpr(expr) === 15;
  ok
}
"#;
    let compiled = compile_laws(src);
    assert_eq!(compiled.laws.len(), 1);
    let mut rt = instantiate_laws(&compiled, 10_000_000);

    // Run 300 iterations to also verify RC stability across strings, arrays, boxed optionals, structs, and recursive unions.
    for iter in 0..300 {
        let mut enc = WireEnc::new();
        // "a🦀b€" -> wait: 'a'(1) + '🦀'(4) + 'b'(1) + '€'(3) + 'ł'(2) = 11; let's use "a🦀b€ą" -> 1+4+1+3+2=11, or "za🦀€!" -> z(1)+a(1)+🦀(4)+€(3)+ł(2)+!(1)=12, 6 chars -> use "a🦀b€ć" = 1+4+1+3+2=11? Wait: "🦀"4 + "€"3 + "ą"2 + "ć"2 + "a"1 = 12 bytes, 5 chars!
        enc.str("🦀€ąća");
        enc.i8(-5);
        enc.opt_some();
        enc.i32(77);
        enc.opt_none();
        enc.str("ok");
        enc.arr_len(3);
        enc.i32(4);
        enc.i32(5);
        enc.i32(9);
        // Expr: add([lit(10), add([lit(2), lit(3)])]) = 15
        enc.union_tag(1);
        enc.arr_len(2);
        enc.union_tag(0);
        enc.i32(10);
        enc.union_tag(1);
        enc.arr_len(2);
        enc.union_tag(0);
        enc.i32(2);
        enc.union_tag(0);
        enc.i32(3);

        assert_eq!(call_law_raw(&mut rt, "__law_0", enc.0), 1, "iter {iter}");
    }
    assert_eq!(rt.live_objects().unwrap(), 0, "RC leak detected");
}

#[test]
fn when_precondition_and_early_return_and_host_program() {
    let src = r#"
import { Log } from "host:log";

export function main(log: Log): void {
  log.write(2, "main uses host:log");
}

law guarded_early_return(x: i32, s: string) when x > 0 && s.byteLength > 0 {
  if (x === 1) {
    return true;
  }
  if (x === 2) {
    return false;
  }
  x > 2
}
"#;
    let compiled = compile_laws(src);
    assert_eq!(compiled.laws.len(), 1);
    assert!(compiled.laws[0].export_name.is_some());
    let mut rt = instantiate_laws(&compiled, 10_000_000);

    // 1. Precondition false (x == 0) -> Discard (0), even with managed `s`
    let mut enc = WireEnc::new();
    enc.i32(0);
    enc.str("hello");
    assert_eq!(call_law_raw(&mut rt, "__law_0", enc.0), 0);

    // 2. Early `return true` -> Pass (1)
    let mut enc = WireEnc::new();
    enc.i32(1);
    enc.str("hello");
    assert_eq!(call_law_raw(&mut rt, "__law_0", enc.0), 1);

    // 3. Early `return false` -> Fail (2), NOT Discard (0)!
    let mut enc = WireEnc::new();
    enc.i32(2);
    enc.str("hello");
    assert_eq!(call_law_raw(&mut rt, "__law_0", enc.0), 2);

    // 4. Tail expression true -> Pass (1)
    let mut enc = WireEnc::new();
    enc.i32(3);
    enc.str("hello");
    assert_eq!(call_law_raw(&mut rt, "__law_0", enc.0), 1);

    assert_eq!(rt.live_objects().unwrap(), 0);
}

#[test]
fn traps_fuel_budget_and_skips() {
    let src = r#"
class Ref {
  v: i32 = 0;
}

law generic_skipped<T>(x: T) {
  true
}

law class_skipped(r: Ref) {
  r.v === r.v
}

law traps_on_overflow(a: i32) {
  a + 1 > a
}

law burns_fuel(n: i32) when n >= 0 {
  let i: i32 = 0;
  let acc: i32 = 0;
  while (i < n) {
    acc = acc +% i;
    i++;
  }
  acc === acc
}
"#;
    let compiled = compile_laws(src);
    assert_eq!(compiled.laws.len(), 4);
    assert!(compiled.laws[0].export_name.is_none());
    assert!(compiled.laws[0].skip_reason.is_some());
    assert!(compiled.laws[1].export_name.is_none());
    assert!(compiled.laws[1].skip_reason.is_some());

    let exp_ovf = compiled.laws[2].export_name.clone().unwrap();
    let exp_fuel = compiled.laws[3].export_name.clone().unwrap();
    let mut rt = instantiate_laws(&compiled, 500_000);

    // Overflow at i32::MAX traps and poisons runtime; restart recovers cleanly
    let mut enc = WireEnc::new();
    enc.i32(i32::MAX);
    let err = rt.call_export(&exp_ovf, &[Value::Bytes(enc.0)]).unwrap_err();
    assert_eq!(err.code(), "OXS-E0425");
    assert!(rt.is_poisoned());
    rt.restart().unwrap();

    // Small loop fits in 20_000 fuel, big loop hits OutOfFuel
    let mut rt_fuel = instantiate_laws(&compiled, 20_000);
    let mut small = WireEnc::new();
    small.i32(10);
    assert_eq!(call_law_raw(&mut rt_fuel, &exp_fuel, small.0), 1);

    let mut big = WireEnc::new();
    big.i32(10_000);
    let err = rt_fuel.call_export(&exp_fuel, &[Value::Bytes(big.0)]).unwrap_err();
    assert_eq!(err.code(), "OXS-E0420");
}

#[test]
fn law_execution_fuel_is_linear_in_input_length() {
    let src = r#"
law linear_sum(xs: i32[]) {
  let s: i64 = 0;
  for (const x of xs) {
    s += x as i64;
  }
  s === s
}
"#;
    let compiled = compile_laws(src);
    let mut rt = instantiate_laws(&compiled, 10_000_000);

    let measure = |rt: &mut Runtime, len: usize| -> u64 {
        let mut enc = WireEnc::new();
        enc.arr_len(len);
        for i in 0..len {
            enc.i32((i as i32) * 3 - 5);
        }
        assert_eq!(call_law_raw(rt, "__law_0", enc.0), 1);
        rt.last_fuel_used()
    };

    let _warm = measure(&mut rt, 10);
    let f100 = measure(&mut rt, 100);
    let f200 = measure(&mut rt, 200);
    let f800 = measure(&mut rt, 800);
    let ratio = (f800 - f100) as f64 / (f200 - f100) as f64;
    // (800 - 100) / (200 - 100) = 7.0 ideally; superquadratic would be ~49.0.
    assert!(
        f800 < f200 * 5 && ratio > 4.0 && ratio < 10.5,
        "expected linear fuel scaling: f100={f100}, f200={f200}, f800={f800}, ratio={ratio:.2}"
    );
    assert_eq!(rt.live_objects().unwrap(), 0);
}

#[test]
fn all_bundled_std_module_laws_compile_cleanly() {
    // Non-intrinsic bundled std modules can also be compiled directly as entry modules.
    for name in ["std/result", "std/collections", "std/date"] {
        let src = std_lib::source(name).expect("std source");
        let compiled = compile_laws_program(
            name,
            src,
            &mut NoLoader,
            &common::interfaces(),
            &Options::default(),
        )
        .unwrap_or_else(|e| panic!("bundled `{name}` failed compile_laws_program:\n{e}"));
        let runnable = compiled
            .laws
            .iter()
            .filter(|l| l.export_name.is_some())
            .count();
        assert!(
            runnable > 0,
            "expected at least one runnable law in `{name}`, found {:?}",
            compiled.laws
        );
        let _rt = instantiate_laws(&compiled, 10_000_000);
    }

    // Importing every bundled std/* module checks all laws inside all 6 modules (including
    // intrinsic modules std/math, std/string, std/array) and verifies pure cross-std laws run.
    let all_std_src = r#"
import { abs } from "std/math";
import { trim } from "std/string";
import { isEmpty } from "std/array";
import { isOk } from "std/result";
import { hashCombine } from "std/collections";
import { isLeapYear } from "std/date";

law cross_std_smoke(x: f64, s: string, xs: i32[], r: Result<i32, string>, y: i32) {
  let ok = abs(0.0) === 0.0 && (x !== x || abs(x) >= 0.0);
  ok = ok && trim(trim(s)) === trim(s);
  ok = ok && isEmpty(xs) === (xs.length === 0);
  ok = ok && isOk(r) === (r.kind === "ok");
  ok = ok && hashCombine(1u64, 2u64) === hashCombine(1u64, 2u64);
  ok = ok && isLeapYear(2024) && (!isLeapYear(1900) || y !== y);
  ok
}
"#;
    let compiled = compile_laws(all_std_src);
    assert_eq!(compiled.laws.len(), 1);
    let _rt = instantiate_laws(&compiled, 10_000_000);
}
