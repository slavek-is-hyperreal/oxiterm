//! End-to-end tests with independent Rust references, boundary/hostile inputs, and
//! non-quadratic fuel checks for 8.S5 R3 small std additions (`std/string`, `std/array`, `std/math`).
#![allow(clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use common::Prog;
use oxiscript_runtime::{Limits, Value};

// -----------------------------------------------------------------------------
// Independent Rust references (distinct algorithms from std/*.oxs)
// -----------------------------------------------------------------------------

fn ref_starts_with_at(s: &str, byte_idx: i32, pat: &str) -> bool {
    let Ok(idx) = usize::try_from(byte_idx) else {
        return false;
    };
    s.as_bytes()
        .get(idx..)
        .is_some_and(|rest| rest.starts_with(pat.as_bytes()))
}

fn ref_index_of_from(s: &str, needle: &str, from_byte: i32) -> i32 {
    let sb = s.as_bytes();
    let nb = needle.as_bytes();
    let start = usize::try_from(from_byte.max(0)).unwrap_or(0);
    if nb.is_empty() {
        return if start <= sb.len() { start as i32 } else { -1 };
    }
    if start >= sb.len() || nb.len() > sb.len() - start {
        return -1;
    }
    sb[start..]
        .windows(nb.len())
        .position(|w| w == nb)
        .map_or(-1, |pos| (start + pos) as i32)
}

fn ref_round_half_up(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 || x.is_infinite() {
        return x;
    }
    if x.abs() >= 4_503_599_627_370_496.0 {
        return x;
    }
    let t = x.trunc();
    if x > 0.0 {
        if x - t >= 0.5 {
            t + 1.0
        } else {
            t
        }
    } else if x >= -0.5 {
        -0.0
    } else if t - x > 0.5 {
        t - 1.0
    } else {
        t
    }
}

fn ref_clamp_to_byte(x: f64) -> u8 {
    if x.is_nan() || x <= 0.0 {
        return 0;
    }
    if x >= 255.0 {
        return 255;
    }
    // Independent ties-to-even via integer truncation + explicit parity tie check.
    let lo = x.floor();
    let diff = x - lo;
    let base = lo as u8;
    if diff < 0.5 {
        base
    } else if diff > 0.5 {
        base + 1
    } else if base & 1 == 1 {
        base + 1
    } else {
        base
    }
}

fn ref_to_uint32_wrapping(x: f64) -> u32 {
    if !x.is_finite() || x == 0.0 {
        return 0;
    }
    // Independent: IEEE-754 exact floating-point remainder modulo 2^32 (exact since 2^32 is a power of 2).
    let rem = x.trunc() % 4_294_967_296.0;
    let non_neg = if rem < 0.0 { rem + 4_294_967_296.0 } else { rem };
    if non_neg == 0.0 || non_neg >= 4_294_967_296.0 {
        0
    } else {
        non_neg as u32
    }
}

// -----------------------------------------------------------------------------
// 1. std/string: indexOfFrom, startsWithAt
// -----------------------------------------------------------------------------

#[test]
fn string_index_of_from_and_starts_with_at_match_reference() {
    let src = r#"
import { indexOfFrom, startsWithAt, fromUtf8 } from "std/string";
import { isErr } from "std/result";

@host export function swa(packed: string, idx: i32): i32 {
  const sep = indexOfFrom(packed, "\u{1}", 0);
  const s = packed.slice(0, sep);
  const pat = packed.slice(sep + 1, packed.byteLength);
  return startsWithAt(s, idx, pat) ? 1 : 0;
}

@host export function iof(packed: string, from: i32): i32 {
  const sep = indexOfFrom(packed, "\u{1}", 0);
  const s = packed.slice(0, sep);
  const needle = packed.slice(sep + 1, packed.byteLength);
  return indexOfFrom(s, needle, from);
}

@host export function bad_utf8_rejected(): i32 {
  let ok: i32 = 0;
  if (isErr(fromUtf8([0xc3u8]))) { ok += 1; }
  if (isErr(fromUtf8([0x80u8]))) { ok += 2; }
  if (isErr(fromUtf8([0xf4u8, 0x90u8, 0x80u8, 0x80u8]))) { ok += 4; }
  if (isErr(fromUtf8([0xedu8, 0xa0u8, 0x80u8]))) { ok += 8; }
  return ok;
}
"#;
    let mut p = Prog::new(src);
    assert_eq!(p.call("bad_utf8_rejected", &[]), vec![Value::I32(15)]);

    let haystacks = [
        "",
        "a",
        "hello world",
        "ś",
        "aśb😀cśd",
        "zażółć gęślą jaźń",
        "aaaaaaaaab",
        "abababababa",
    ];
    let needles = ["", "a", "ś", "😀", "b", "c", "aba", "ba", "śb", "missing", "aśb😀cśd!"];
    let offsets = [i32::MIN, -5, -1, 0, 1, 2, 3, 4, 5, 10, 11, 20, i32::MAX];

    for h in haystacks {
        for n in needles {
            for &off in &offsets {
                let packed = format!("{h}\u{1}{n}");
                let got_swa = p.call("swa", &[Value::Str(packed.clone()), Value::I32(off)]);
                let want_swa = i32::from(ref_starts_with_at(h, off, n));
                assert_eq!(
                    got_swa,
                    vec![Value::I32(want_swa)],
                    "startsWithAt({h:?}, {off}, {n:?})"
                );

                let got_iof = p.call("iof", &[Value::Str(packed), Value::I32(off)]);
                let want_iof = ref_index_of_from(h, n, off);
                assert_eq!(
                    got_iof,
                    vec![Value::I32(want_iof)],
                    "indexOfFrom({h:?}, {n:?}, {off})"
                );
            }
        }
    }

    // Seeded randomized differential fuzzing with multibyte UTF-8 strings.
    let alphabet = ["a", "b", "ś", "€", "😀", "ż"];
    let mut rng = fuzz_seed::seed("std_string_r3_small", 0x9e37_79b9_7f4a_7c15);
    let mut next_u64 = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    for _ in 0..200 {
        let len_h = (next_u64() % 24) as usize;
        let len_n = (next_u64() % 6) as usize;
        let mut h = String::new();
        for _ in 0..len_h {
            h.push_str(alphabet[(next_u64() as usize) % alphabet.len()]);
        }
        let mut n = String::new();
        for _ in 0..len_n {
            n.push_str(alphabet[(next_u64() as usize) % alphabet.len()]);
        }
        let off = ((next_u64() % 36) as i32) - 4;
        let packed = format!("{h}\u{1}{n}");
        let got_swa = p.call("swa", &[Value::Str(packed.clone()), Value::I32(off)]);
        assert_eq!(got_swa, vec![Value::I32(i32::from(ref_starts_with_at(&h, off, &n)))]);
        let got_iof = p.call("iof", &[Value::Str(packed), Value::I32(off)]);
        assert_eq!(got_iof, vec![Value::I32(ref_index_of_from(&h, &n, off))]);
    }
    p.finish();
}

#[test]
fn string_index_of_from_is_non_quadratic_on_pathological_inputs() {
    let src = r#"
import { indexOfFrom, repeat } from "std/string";

@host export function search_miss(n: i32, m: i32): i32 {
  const s = `${repeat("a", n)}b`;
  const needle = `${repeat("a", m)}c`;
  return indexOfFrom(s, needle, 0);
}

@host export function search_hit_end(n: i32, m: i32): i32 {
  const s = `${repeat("a", n)}b`;
  const needle = `${repeat("a", m)}b`;
  return indexOfFrom(s, needle, 0);
}
"#;
    let wasm = common::compile(src);
    let mut lim = Limits::default();
    lim.fuel_per_call = 50_000_000;
    let mut p = Prog::from_wasm_limits(wasm, lim);

    let r_small = p.call("search_miss", &[Value::I32(2_000), Value::I32(1_000)]);
    assert_eq!(r_small, vec![Value::I32(-1)]);
    let fuel_small = p.rt.last_fuel_used();

    let r_big = p.call("search_miss", &[Value::I32(20_000), Value::I32(10_000)]);
    assert_eq!(r_big, vec![Value::I32(-1)]);
    let fuel_big = p.rt.last_fuel_used();

    // 10x larger input & needle (100x naive work): linear KMP stays ~10x, never ~100x.
    let ratio = (fuel_big as f64) / (fuel_small.max(1) as f64);
    assert!(
        ratio < 20.0 && fuel_big < 10_000_000,
        "indexOfFrom looks super-linear: fuel_small={fuel_small}, fuel_big={fuel_big}, ratio={ratio:.2}"
    );

    let r_hit = p.call("search_hit_end", &[Value::I32(20_000), Value::I32(10_000)]);
    assert_eq!(r_hit, vec![Value::I32(10_000)]);
    assert!(p.rt.last_fuel_used() < 10_000_000);
    p.finish();
}

// -----------------------------------------------------------------------------
// 2. std/array: insertAt, removeAt
// -----------------------------------------------------------------------------

#[test]
fn array_insert_at_and_remove_at_match_reference_and_edges() {
    let src = r#"
import { Log } from "host:log";
import { insertAt, removeAt, join } from "std/array";
import { isErr, isOk } from "std/result";
import { I32_MIN, I32_MAX } from "std/math";

function try_ops(xs: i32[]): Result<i32, string> {
  insertAt(xs, 0, 10)?;
  insertAt(xs, 1, 20)?;
  insertAt(xs, 1, 15)?;
  const mid = removeAt(xs, 1)?;
  return Ok(mid * 100 + xs.length);
}

export function main(log: Log): void {
  // Empty + boundary checks
  const a: i32[] = [];
  log.write(2, `e1=${isErr(insertAt(a, -1, 9))},${isErr(insertAt(a, 1, 9))},${isErr(insertAt(a, I32_MIN, 9))},${isErr(insertAt(a, I32_MAX, 9))}`);
  log.write(2, `e2=${isErr(removeAt(a, 0))},${isErr(removeAt(a, -1))},${isErr(removeAt(a, I32_MAX))},${a.length}`);

  // Valid inserts & removes on i32[]
  log.write(2, `ok1=${isOk(insertAt(a, 0, 100))},${isOk(insertAt(a, 0, 50))},${isOk(insertAt(a, 2, 200))}`);
  log.write(2, `a=${a[0]},${a[1]},${a[2]}|len=${a.length}`);
  const r0 = removeAt(a, 1);
  switch (r0.kind) {
    case "ok":
      log.write(2, `rem=${r0.value}|len=${a.length}|rest=${a[0]},${a[1]}`);
    case "err":
      log.write(2, "err");
  }
  log.write(2, `oob=${isErr(removeAt(a, 2))},${isErr(insertAt(a, 3, 1))}|len=${a.length}`);

  // Nullable element distinction: Ok(null) vs Err(out of bounds)
  const nl: (i32 | null)[] = [null, 7];
  const r_null = removeAt(nl, 0);
  const r_oob = removeAt(nl, 5);
  let null_ok = false;
  switch (r_null.kind) {
    case "ok":
      null_ok = r_null.value === null;
    case "err":
      null_ok = false;
  }
  log.write(2, `nullable=${null_ok},${isErr(r_oob)},${nl.length},${nl[0] ?? -1}`);

  // String reference counting & ? propagation
  const ss: string[] = ["a", "c"];
  const _ins = insertAt(ss, 1, "b");
  log.write(2, `ss=${join(ss, ",")}`);
  const xs: i32[] = [];
  const res = try_ops(xs);
  switch (res.kind) {
    case "ok":
      log.write(2, `try=${res.value}|${xs[0]},${xs[1]}`);
    case "err":
      log.write(2, "err");
  }
}
"#;
    common::run_log(
        src,
        &[
            "e1=true,true,true,true",
            "e2=true,true,true,0",
            "ok1=true,true,true",
            "a=50,100,200|len=3",
            "rem=100|len=2|rest=50,200",
            "oob=true,true|len=2",
            "nullable=true,true,1,7",
            "ss=a,b,c",
            "try=1502|10,20",
        ],
    );
}

#[test]
fn array_insert_remove_randomized_differential_and_linear_fuel() {
    let src = r#"
import { insertAt, removeAt } from "std/array";

@host export function fuzz_ops(seed_in: i32, steps: i32): i64 {
  const xs: i32[] = [];
  let s = seed_in as u64;
  let acc: i64 = 0;
  for (const step of range(0, steps)) {
    s = (s *% 6364136223846793005u64) +% 1442695040888963407u64;
    const op = ((s >> 32u64) & 1u64) as i32;
    const modBase = xs.length + 3;
    const rawIdx = (((s >> 16u64) & 0x7fffu64) as i32) % modBase;
    const idx = rawIdx - 1;
    if (op === 0) {
      const r = insertAt(xs, idx, step);
      switch (r.kind) {
        case "ok":
          acc = (acc *% 131i64) +% 1i64;
        case "err":
          acc = (acc *% 131i64) +% 7i64;
      }
    } else {
      const r = removeAt(xs, idx);
      switch (r.kind) {
        case "ok":
          acc = (acc *% 131i64) +% (r.value as i64);
        case "err":
          acc = (acc *% 131i64) +% 9i64;
      }
    }
  }
  for (const x of xs) {
    acc = (acc *% 31i64) +% (x as i64);
  }
  return acc;
}

@host export function build_and_insert_once(n: i32): i32 {
  const xs: i32[] = [];
  for (const i of range(0, n)) {
    xs.push(i);
  }
  const _r = insertAt(xs, 0, -1);
  const _r2 = removeAt(xs, 0);
  return xs.length;
}

@host export function insert_front_once(n: i32): i32 {
  const xs: i32[] = [];
  for (const i of range(0, n)) {
    xs.push(i);
  }
  return xs.length;
}
"#;
    let mut p = Prog::new(src);
    for seed_in in [1, 42, 999, 12345] {
        let steps = 200;
        let mut ref_vec: Vec<i32> = Vec::new();
        let mut s = seed_in as u64;
        let mut ref_acc: i64 = 0;
        for step in 0..steps {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let op = ((s >> 32) & 1) as i32;
            let mod_base = (ref_vec.len() as i32) + 3;
            let raw_idx = (((s >> 16) & 0x7fff) as i32) % mod_base;
            let idx = raw_idx - 1;
            if op == 0 {
                if idx >= 0 && (idx as usize) <= ref_vec.len() {
                    ref_vec.insert(idx as usize, step);
                    ref_acc = ref_acc.wrapping_mul(131).wrapping_add(1);
                } else {
                    ref_acc = ref_acc.wrapping_mul(131).wrapping_add(7);
                }
            } else if idx >= 0 && (idx as usize) < ref_vec.len() {
                let v = ref_vec.remove(idx as usize);
                ref_acc = ref_acc.wrapping_mul(131).wrapping_add(i64::from(v));
            } else {
                ref_acc = ref_acc.wrapping_mul(131).wrapping_add(9);
            }
        }
        for x in ref_vec {
            ref_acc = ref_acc.wrapping_mul(31).wrapping_add(i64::from(x));
        }
        assert_eq!(
            p.call("fuzz_ops", &[Value::I32(seed_in), Value::I32(steps)]),
            vec![Value::I64(ref_acc)],
            "seed={seed_in}"
        );
    }

    // Single insertAt + removeAt at index 0 scales linearly in n (not quadratic).
    p.call("insert_front_once", &[Value::I32(2_000)]);
    let base_2k = p.rt.last_fuel_used();
    p.call("build_and_insert_once", &[Value::I32(2_000)]);
    let op_2k = p.rt.last_fuel_used().saturating_sub(base_2k);

    p.call("insert_front_once", &[Value::I32(8_000)]);
    let base_8k = p.rt.last_fuel_used();
    p.call("build_and_insert_once", &[Value::I32(8_000)]);
    let op_8k = p.rt.last_fuel_used().saturating_sub(base_8k);

    let ratio = (op_8k as f64) / (op_2k.max(1) as f64);
    assert!(
        ratio < 6.0 && op_8k < 2_000_000,
        "insertAt/removeAt single call appears super-linear: op_2k={op_2k}, op_8k={op_8k}, ratio={ratio:.2}"
    );
    p.finish();
}

// -----------------------------------------------------------------------------
// 3. std/math: roundHalfUp, clampToByte, toUint32Wrapping
// -----------------------------------------------------------------------------

#[test]
fn math_r3_small_functions_match_independent_references() {
    let src = r#"
import { roundHalfUp, clampToByte, toUint32Wrapping, bitsOf } from "std/math";

@host export function rhu(x: f64): f64 { return roundHalfUp(x); }
@host export function ctb(x: f64): u8 { return clampToByte(x); }
@host export function tu32(x: f64): u32 { return toUint32Wrapping(x); }
"#;
    let mut p = Prog::new(src);
    let mut inputs: Vec<f64> = vec![
        0.0,
        -0.0,
        0.49999999999999994,
        0.5,
        0.5000000000000001,
        1.5,
        2.5,
        3.5,
        -0.1,
        -0.49999999999999994,
        -0.5,
        -0.5000000000000001,
        -1.5,
        -2.5,
        -3.5,
        254.5,
        254.50000000000003,
        255.0,
        255.5,
        -1.0,
        -1e-10,
        1e-10,
        5e-324,
        -5e-324,
        4_503_599_627_370_495.5,
        4_503_599_627_370_496.0,
        4_503_599_627_370_497.0,
        -4_503_599_627_370_497.0,
        9_007_199_254_740_992.0,
        9_007_199_254_740_994.0,
        -9_007_199_254_740_994.0,
        4_294_967_295.9,
        4_294_967_296.0,
        4_294_967_297.9,
        -4_294_967_295.9,
        -4_294_967_297.9,
        1e20,
        -1e20,
        1e30,
        -1e30,
        f64::MAX,
        f64::MIN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        f64::from_bits(0xfff8_0000_0000_1234),
    ];

    let mut rng = fuzz_seed::seed("std_math_r3_small", 0x517c_c1b7_2722_0a95);
    for i in 0..1000 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        if i % 3 == 0 {
            // Sweeps around byte range [ -10, 265 ]
            inputs.push(((rng % 28_000) as f64) / 100.0 - 10.0);
        } else if i % 3 == 1 {
            // Sweeps around 2^32..2^85
            let exp = 1023 + (rng % 90);
            let sign = (rng >> 63) << 63;
            let mant = rng & 0x000f_ffff_ffff_ffff;
            inputs.push(f64::from_bits(sign | (exp << 52) | mant));
        } else {
            inputs.push(f64::from_bits(rng));
        }
    }

    for &x in &inputs {
        let got_rhu = match p.call("rhu", &[Value::F64(x)])[0] {
            Value::F64(v) => v,
            ref o => panic!("unexpected {o:?}"),
        };
        let want_rhu = ref_round_half_up(x);
        if want_rhu.is_nan() {
            assert!(got_rhu.is_nan(), "roundHalfUp({x:?}) = {got_rhu:?}, want NaN");
        } else {
            assert_eq!(
                got_rhu.to_bits(),
                want_rhu.to_bits(),
                "roundHalfUp({x:?}): got {got_rhu:?} ({:#x}) vs want {want_rhu:?} ({:#x})",
                got_rhu.to_bits(),
                want_rhu.to_bits()
            );
        }

        let got_ctb = match p.call("ctb", &[Value::F64(x)])[0] {
            Value::I32(v) => v as u8,
            ref o => panic!("unexpected {o:?}"),
        };
        let want_ctb = ref_clamp_to_byte(x);
        assert_eq!(got_ctb, want_ctb, "clampToByte({x:?})");

        let got_tu32 = match p.call("tu32", &[Value::F64(x)])[0] {
            Value::I32(v) => v as u32,
            ref o => panic!("unexpected {o:?}"),
        };
        let want_tu32 = ref_to_uint32_wrapping(x);
        assert_eq!(got_tu32, want_tu32, "toUint32Wrapping({x:?})");
    }
    p.finish();
}
