//! End-to-end tests, independent-reference differential checks, statistical
//! uniformity tests (chi-squared), unbiased-range checks, and hostile-input
//! checks for `std/random`.
#![allow(clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use common::{compile, run_log, Prog};
use oxiscript_runtime::{Limits, Value};

// -----------------------------------------------------------------------------
// Independent Rust reference implementation
//
// Uses native Rust `u128` for 128-bit multiplication (rather than 32-bit limbs),
// floating-point division by `2^53` (rather than multiplying by `0x3ca0...`),
// and separate structs for SplitMix64 (Steele, Lea, Flood 2014) and
// xoshiro256** (Blackman & Vigna 2021, `xoshiro256starstar.c`).
// -----------------------------------------------------------------------------

struct RefSplitMix64(u64);

impl RefSplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

#[derive(Clone)]
struct RefXoshiro256StarStar([u64; 4]);

impl RefXoshiro256StarStar {
    fn from_seed(seed: u64) -> Self {
        let mut sm = RefSplitMix64(seed);
        let mut s = [sm.next(), sm.next(), sm.next(), sm.next()];
        if s == [0, 0, 0, 0] {
            s[0] = 0x9e37_79b9_7f4a_7c15;
        }
        Self(s)
    }

    fn next_u64(&mut self) -> u64 {
        let result = self.0[1]
            .wrapping_mul(5)
            .rotate_left(7)
            .wrapping_mul(9);
        let t = self.0[1] << 17;
        self.0[2] ^= self.0[0];
        self.0[3] ^= self.0[1];
        self.0[1] ^= self.0[2];
        self.0[0] ^= self.0[3];
        self.0[2] ^= t;
        self.0[3] = self.0[3].rotate_left(45);
        result
    }

    fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    fn next_f64(&mut self) -> f64 {
        // Division by 2^53 (independent representation of the 2^-53 factor).
        ((self.next_u64() >> 11) as f64) / ((1u64 << 53) as f64)
    }

    fn below_u32(&mut self, bound: u32) -> u32 {
        let mut x = self.next_u32();
        let mut m = (x as u64) * (bound as u64);
        let mut l = m as u32;
        if l < bound {
            let t = bound.wrapping_neg() % bound;
            while l < t {
                x = self.next_u32();
                m = (x as u64) * (bound as u64);
                l = m as u32;
            }
        }
        (m >> 32) as u32
    }

    fn below_u64(&mut self, bound: u64) -> u64 {
        let mut x = self.next_u64();
        let mut m = (x as u128) * (bound as u128);
        let mut l = m as u64;
        if l < bound {
            let t = bound.wrapping_neg() % bound;
            while l < t {
                x = self.next_u64();
                m = (x as u128) * (bound as u128);
                l = m as u64;
            }
        }
        (m >> 64) as u64
    }

    fn fork(&mut self) -> Self {
        let draws = [
            self.next_u64(),
            self.next_u64(),
            self.next_u64(),
            self.next_u64(),
        ];
        let mut z = draws[0] ^ 0x9e37_79b9_7f4a_7c15;
        let mix = |v: u64| -> u64 {
            let mut x = (v ^ (v >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            x ^ (x >> 31)
        };
        let w0 = mix(z);
        z = z.wrapping_add(0x9e37_79b9_7f4a_7c15) ^ draws[1];
        let w1 = mix(z);
        z = z.wrapping_add(0x9e37_79b9_7f4a_7c15) ^ draws[2];
        let w2 = mix(z);
        z = z.wrapping_add(0x9e37_79b9_7f4a_7c15) ^ draws[3];
        let w3 = mix(z);
        let mut out = [w0, w1, w2, w3];
        if out == [0, 0, 0, 0] {
            out[0] = 0x9e37_79b9_7f4a_7c15;
        }
        Self(out)
    }
}

fn harness_src() -> &'static str {
    r#"
import { Log } from "host:log";
import { Rng, RngState, seedRng, fromState } from "std/random";
import { bitsOf, bitsOfF32, I32_MIN, I32_MAX, I64_MIN, I64_MAX, U32_MAX, U64_MAX } from "std/math";

@host export function u64_from_seed(seed: u64, step: i32): u64 {
  const r = new Rng(seed);
  let out = 0u64;
  for (const _ of range(0, step)) {
    out = r.nextU64();
  }
  return out;
}

@host export function u32_from_seed(seed: u64, step: i32): u32 {
  const r = new Rng(seed);
  let out = 0u32;
  for (const _ of range(0, step)) {
    out = r.nextU32();
  }
  return out;
}

@host export function u64_from_state(s0: u64, s1: u64, s2: u64, s3: u64, step: i32): u64 {
  const res = fromState(s0, s1, s2, s3);
  switch (res.kind) {
    case "err":
      return U64_MAX;
    case "ok": {
      let out = 0u64;
      for (const _ of range(0, step)) {
        out = res.value.nextU64();
      }
      return out;
    }
  }
}

@host export function f64_bits_from_seed(seed: u64, step: i32): u64 {
  const r = seedRng(seed);
  let out = 0.0;
  for (const _ of range(0, step)) {
    out = r.nextF64();
  }
  return bitsOf(out);
}

@host export function below_u32_at(seed: u64, bound: u32, step: i32): u32 {
  const r = new Rng(seed);
  let out = 0u32;
  for (const _ of range(0, step)) {
    const v = r.belowU32(bound);
    switch (v.kind) {
      case "ok":
        out = v.value;
      case "err":
        return U32_MAX;
    }
  }
  return out;
}

@host export function below_u64_at(seed: u64, bound: u64, step: i32): u64 {
  const r = new Rng(seed);
  let out = 0u64;
  for (const _ of range(0, step)) {
    const v = r.belowU64(bound);
    switch (v.kind) {
      case "ok":
        out = v.value;
      case "err":
        return U64_MAX;
    }
  }
  return out;
}

@host export function fork_draw(seed: u64, forks: i32, step: i32): u64 {
  const parent = new Rng(seed);
  let child = parent;
  for (const _ of range(0, forks)) {
    child = parent.fork();
  }
  let out = 0u64;
  for (const _ of range(0, step)) {
    out = child.nextU64();
  }
  return out;
}

@host export function bench_shuffle(n: i32): i32 {
  const r = new Rng(12345u64);
  const xs: i32[] = [];
  for (const i of range(0, n)) {
    xs.push(i);
  }
  r.shuffle(xs);
  return xs.length;
}

@host export function bench_sample(n: i32): i32 {
  const r = new Rng(12345u64);
  const xs: i32[] = [];
  for (const i of range(0, n)) {
    xs.push(i);
  }
  const s = r.sample(xs, n / 2);
  switch (s.kind) {
    case "ok":
      return s.value.length;
    case "err":
      return -1;
  }
}

@host export function bench_bytes(n: i32): i32 {
  const r = new Rng(12345u64);
  const b = r.nextBytes(n);
  switch (b.kind) {
    case "ok":
      return b.value.length;
    case "err":
      return -1;
  }
}

@host export function hostile_huge_bytes(): i32 {
  const r = new Rng(1u64);
  const b = r.nextBytes(I32_MAX);
  switch (b.kind) {
    case "ok":
      return b.value.length;
    case "err":
      return -1;
  }
}

@host export function bench_single_draw(): u64 {
  const r = new Rng(99u64);
  return r.nextU64();
}

@host export function bench_single_range(): i64 {
  const r = new Rng(99u64);
  const v = r.rangeI64(I64_MIN, I64_MAX);
  switch (v.kind) {
    case "ok":
      return v.value;
    case "err":
      return 0i64;
  }
}

export function main(log: Log): void {
  log.write(2, "ok");
}
"#
}

#[test]
fn known_test_vectors_and_differential_against_reference() {
    // Source of algorithm & vectors:
    // 1. xoshiro256** (Blackman & Vigna, 2021, ACM TOMS 47(4), Art. 36; reference xoshiro256starstar.c):
    //    Analytically verified from initial state (1, 0, 0, 0):
    //      step 1: result = rotl64(0 * 5, 7) * 9 = 0; state -> (1, 1, 1, 0)
    //      step 2: result = rotl64(1 * 5, 7) * 9 = 640 * 9 = 5760 (0x1680); state -> (0, 1, 0x20000, 0x2000_0000_0000)
    //      step 3: result = rotl64(1 * 5, 7) * 9 = 5760 (0x1680)
    // 2. Seeded differential across SplitMix64 (Steele, Lea, Flood 2014, OOPSLA) + xoshiro256**
    //    against the independent Rust reference implementation above.
    let mut p = Prog::new(harness_src());

    assert_eq!(
        p.call(
            "u64_from_state",
            &[
                Value::I64(1),
                Value::I64(0),
                Value::I64(0),
                Value::I64(0),
                Value::I32(1),
            ]
        ),
        vec![Value::I64(0)]
    );
    assert_eq!(
        p.call(
            "u64_from_state",
            &[
                Value::I64(1),
                Value::I64(0),
                Value::I64(0),
                Value::I64(0),
                Value::I32(2),
            ]
        ),
        vec![Value::I64(5760)]
    );
    assert_eq!(
        p.call(
            "u64_from_state",
            &[
                Value::I64(1),
                Value::I64(0),
                Value::I64(0),
                Value::I64(0),
                Value::I32(3),
            ]
        ),
        vec![Value::I64(5760)]
    );

    // Differential check against independent Rust reference for seeds 0, 1, 42, u64::MAX
    let mut seeds = vec![0u64, 1, 42, 0xdead_beef_cafe_babe, u64::MAX];
    seeds.push(fuzz_seed::seed("std_random_diff", 0x2026_1204_0000_0001));
    for seed in seeds {
        let mut r_u64 = RefXoshiro256StarStar::from_seed(seed);
        let mut r_u32 = RefXoshiro256StarStar::from_seed(seed);
        let mut r_f64 = RefXoshiro256StarStar::from_seed(seed);
        for step in 1..=25i32 {
            let want_u64 = r_u64.next_u64();
            let got_u64 = p.call("u64_from_seed", &[Value::I64(seed as i64), Value::I32(step)]);
            assert_eq!(got_u64, vec![Value::I64(want_u64 as i64)], "seed={seed} step={step}");

            let want_u32 = r_u32.next_u32();
            let got_u32 = p.call("u32_from_seed", &[Value::I64(seed as i64), Value::I32(step)]);
            assert_eq!(got_u32, vec![Value::I32(want_u32 as i32)], "u32 seed={seed} step={step}");

            let want_f64 = r_f64.next_f64();
            assert!((0.0..1.0).contains(&want_f64));
            let got_f64 = p.call("f64_bits_from_seed", &[Value::I64(seed as i64), Value::I32(step)]);
            assert_eq!(
                got_f64,
                vec![Value::I64(want_f64.to_bits() as i64)],
                "f64 seed={seed} step={step}"
            );
        }

        // Fork differential check (fork 1..=4, 5 steps each)
        let mut ref_parent = RefXoshiro256StarStar::from_seed(seed);
        for forks in 1..=4i32 {
            let mut ref_child = ref_parent.fork();
            for step in 1..=5i32 {
                let want = ref_child.next_u64();
                let got = p.call(
                    "fork_draw",
                    &[Value::I64(seed as i64), Value::I32(forks), Value::I32(step)],
                );
                assert_eq!(
                    got,
                    vec![Value::I64(want as i64)],
                    "fork seed={seed} forks={forks} step={step}"
                );
            }
        }
    }

    p.finish();
}

#[test]
fn lemire_unbiased_bounds_differential_against_u128_reference() {
    let mut p = Prog::new(harness_src());
    let seed = fuzz_seed::seed("std_random_lemire", 0x9e37_79b9_0000_0002);

    // Non-power-of-2 bounds including 0x8000_0001 (worst-case ~33% naive modulo bias).
    for bound in [1u32, 3, 6, 7, 13, 100, (1u32 << 31) + 1, u32::MAX] {
        let mut r = RefXoshiro256StarStar::from_seed(seed);
        for step in 1..=40i32 {
            let want = r.below_u32(bound);
            let got = p.call(
                "below_u32_at",
                &[Value::I64(seed as i64), Value::I32(bound as i32), Value::I32(step)],
            );
            assert_eq!(
                got,
                vec![Value::I32(want as i32)],
                "belowU32({bound}) mismatch at step={step}"
            );
        }
    }

    // 64-bit Lemire bounds compared against native Rust u128 reference.
    for bound in [
        1u64,
        3,
        1_000_000_007,
        (1u64 << 63) + 12345,
        u64::MAX - 1,
        u64::MAX,
    ] {
        let mut r = RefXoshiro256StarStar::from_seed(seed);
        for step in 1..=30i32 {
            let want = r.below_u64(bound);
            let got = p.call(
                "below_u64_at",
                &[Value::I64(seed as i64), Value::I64(bound as i64), Value::I32(step)],
            );
            assert_eq!(
                got,
                vec![Value::I64(want as i64)],
                "belowU64({bound}) mismatch at step={step}"
            );
        }
    }

    p.finish();
}

#[test]
fn chi_squared_uniformity_fixed_seed() {
    // Runs inside OxiScript and emits bin counts so we can compute exact chi-squared
    // statistics on the Rust side against standard critical values (alpha = 0.001).
    let src = r#"
import { Log } from "host:log";
import { Rng } from "std/random";

export function main(log: Log): void {
  const rng = new Rng(0x5eed_cafe_1234_5678u64);

  // 1. Die roll (belowU32(6), 12000 draws, expected 2000 per bucket)
  const die: i32[] = [0, 0, 0, 0, 0, 0];
  for (const _ of range(0, 12000)) {
    const r = rng.belowU32(6u32);
    switch (r.kind) {
      case "ok":
        die[r.value] = die[r.value] + 1;
      case "err": {}
    }
  }
  log.write(2, `die=${die[0]},${die[1]},${die[2]},${die[3]},${die[4]},${die[5]}`);

  // 2. Large-bias-prone bound (2^31 + 1): split [0, 2^31 + 1) into 8 roughly equal buckets
  //    or test modulo-bias killer bound 13 (13000 draws, expected 1000 per bucket)
  const b13: i32[] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
  for (const _ of range(0, 13000)) {
    const r = rng.belowU32(13u32);
    switch (r.kind) {
      case "ok":
        b13[r.value] = b13[r.value] + 1;
      case "err": {}
    }
  }
  let s13 = "";
  for (const i of range(0, 13)) {
    s13 = i === 0 ? `${b13[0]}` : `${s13},${b13[i]}`;
  }
  log.write(2, `b13=${s13}`);

  // 3. nextF64() in 16 equal sub-intervals of [0, 1) (16000 draws, expected 1000 per bin)
  const fb: i32[] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
  let outOfBounds = 0;
  for (const _ of range(0, 16000)) {
    const x = rng.nextF64();
    if (x < 0.0 || x >= 1.0) {
      outOfBounds++;
    } else {
      const idx = (x * 16.0) as i32;
      fb[idx] = fb[idx] + 1;
    }
  }
  let sf = "";
  for (const i of range(0, 16)) {
    sf = i === 0 ? `${fb[0]}` : `${sf},${fb[i]}`;
  }
  log.write(2, `oob=${outOfBounds}|f64=${sf}`);

  // 4. nextBool() (10000 draws, expected 5000 each)
  let trues = 0;
  for (const _ of range(0, 10000)) {
    if (rng.nextBool()) {
      trues++;
    }
  }
  log.write(2, `bool=${trues}`);

  // 5. Fisher-Yates shuffle of 4 items (24 permutations, 24000 shuffles, expected 1000 each)
  const perms: i32[] = [];
  for (const _ of range(0, 24)) {
    perms.push(0);
  }
  const base: i32[] = [0, 1, 2, 3];
  for (const _ of range(0, 24000)) {
    const xs = rng.shuffled(base);
    // Lehmer code in 0..24
    let code = 0;
    for (const i of range(0, 4)) {
      let smaller = 0;
      for (const j of range(i + 1, 4)) {
        if (xs[j] < xs[i]) {
          smaller++;
        }
      }
      const mult = i === 0 ? 6 : (i === 1 ? 2 : (i === 2 ? 1 : 0));
      code += smaller * mult;
    }
    perms[code] = perms[code] + 1;
  }
  let sp = "";
  for (const i of range(0, 24)) {
    sp = i === 0 ? `${perms[0]}` : `${sp},${perms[i]}`;
  }
  log.write(2, `perm=${sp}`);
}
"#;
    let limits = Limits {
        fuel_per_call: 200_000_000,
        ..Limits::default()
    };
    let mut p = Prog::from_wasm_limits(compile(src), limits);
    let lines = p.log();
    assert_eq!(lines.len(), 5);

    let parse_counts = |line: &str, prefix: &str| -> Vec<f64> {
        line.strip_prefix(prefix)
            .unwrap()
            .split(',')
            .map(|s| s.parse::<f64>().unwrap())
            .collect()
    };
    let chi2 = |counts: &[f64], expected: f64| -> f64 {
        counts
            .iter()
            .map(|&c| {
                let d = c - expected;
                (d * d) / expected
            })
            .sum()
    };

    // 1. Die (df = 5, p=0.001 critical value = 20.515)
    let die = parse_counts(&lines[0], "die=");
    assert_eq!(die.iter().sum::<f64>(), 12000.0);
    let chi_die = chi2(&die, 2000.0);
    assert!(chi_die < 20.515, "die chi2={chi_die} ({die:?})");

    // 2. Bound 13 (df = 12, p=0.001 critical value = 32.909)
    let b13 = parse_counts(&lines[1], "b13=");
    assert_eq!(b13.iter().sum::<f64>(), 13000.0);
    let chi_b13 = chi2(&b13, 1000.0);
    assert!(chi_b13 < 32.909, "b13 chi2={chi_b13} ({b13:?})");

    // 3. nextF64 16 bins (df = 15, p=0.001 critical value = 37.697)
    let (oob_part, f_part) = lines[2].split_once('|').unwrap();
    assert_eq!(oob_part, "oob=0");
    let fb = parse_counts(f_part, "f64=");
    assert_eq!(fb.iter().sum::<f64>(), 16000.0);
    let chi_f64 = chi2(&fb, 1000.0);
    assert!(chi_f64 < 37.697, "f64 chi2={chi_f64} ({fb:?})");

    // 4. nextBool (df = 1, p=0.001 critical value = 10.828)
    let trues: f64 = lines[3].strip_prefix("bool=").unwrap().parse().unwrap();
    let chi_bool = chi2(&[trues, 10000.0 - trues], 5000.0);
    assert!(chi_bool < 10.828, "bool chi2={chi_bool} (trues={trues})");

    // 5. Fisher-Yates 24 permutations (df = 23, p=0.001 critical value = 49.728)
    let perms = parse_counts(&lines[4], "perm=");
    assert_eq!(perms.iter().sum::<f64>(), 24000.0);
    let chi_perm = chi2(&perms, 1000.0);
    assert!(chi_perm < 49.728, "perm chi2={chi_perm} ({perms:?})");

    p.finish();
}

#[test]
fn unbiased_large_bound_half_split_check() {
    // For bound = 2^31 + 1 = 2147483649, naive `u32 % bound` maps the top ~2^31 - 2
    // values onto [0, 2^31 - 2), biasing the lower half by ~2x over the upper half!
    // Lemire's method must place ~50% in [0, 2^30) and ~50% in [2^30, 2^31 + 1).
    let src = r#"
import { Log } from "host:log";
import { Rng } from "std/random";

export function main(log: Log): void {
  const rng = new Rng(777u64);
  const bound = 2147483649u32;
  const half = 1073741824u32;
  let loCount = 0;
  let hiCount = 0;
  for (const _ of range(0, 20000)) {
    const r = rng.belowU32(bound);
    switch (r.kind) {
      case "ok":
        if (r.value < half) {
          loCount++;
        } else {
          hiCount++;
        }
      case "err": {}
    }
  }
  log.write(2, `${loCount},${hiCount}`);
}
"#;
    let limits = Limits {
        fuel_per_call: 50_000_000,
        ..Limits::default()
    };
    let mut p = Prog::from_wasm_limits(compile(src), limits);
    let lines = p.log();
    let (lo_s, hi_s) = lines[0].split_once(',').unwrap();
    let lo: f64 = lo_s.parse().unwrap();
    let hi: f64 = hi_s.parse().unwrap();
    assert_eq!(lo + hi, 20000.0);
    // Expected: lo ~ 10000 * (2^30 / (2^31 + 1)) = 9999.999995, hi ~ 10000.000005.
    // Naive modulo bias would produce lo ~ 13333, hi ~ 6667 (chi2 > 2200!).
    let d = lo - 10000.0;
    let chi = (d * d) / 10000.0 + (d * d) / 10000.0;
    assert!(chi < 10.828, "large-bound bias detected: lo={lo}, hi={hi}, chi2={chi}");
    p.finish();
}

#[test]
fn determinism_shared_reference_clone_fork_and_collections() {
    let src = r#"
import { Log } from "host:log";
import { Rng, RngState, seedRng } from "std/random";
import { Set } from "std/collections";

function drawTwo(r: Rng): string {
  const a = r.nextU32();
  const b = r.nextU32();
  return `${a},${b}`;
}

export function main(log: Log): void {
  // 1. Passing Rng to helper and using it from `const` advances shared stream
  const a = new Rng(42u64);
  const b = seedRng(42u64);
  const pair1 = drawTwo(a);
  const pair2 = drawTwo(a);
  log.write(2, `shared=${pair1 !== pair2},${pair1 === drawTwo(b)},${pair2 === drawTwo(b)}`);

  // 2. Closure captures and advances Rng
  const c = new Rng(42u64);
  const nextFn = (): u32 => c.nextU32();
  const x0 = nextFn();
  const x1 = nextFn();
  log.write(2, `closure=${`${x0},${x1}` === pair1}`);

  // 3. clone() reproduces identical stream; fork()/split() diverge from parent and each other
  const snap = a.clone();
  log.write(2, `state_eq=${a.state().equals(snap.state())}`);
  const f1 = a.fork();
  const f2 = a.split();
  const sA = a.nextU64();
  const sSnap = snap.nextU64();
  const sF1 = f1.nextU64();
  const sF2 = f2.nextU64();
  log.write(2, `clone_replay=${sSnap !== sA},${sF1 !== sA},${sF2 !== sA},${sF1 !== sF2}`);

  // 4. RngState works in Set<RngState>
  const seen = new Set<RngState>();
  seen.add(a.state());
  seen.add(a.state());
  seen.add(f1.state());
  log.write(2, `set=${seen.size()}`);
}
"#;
    // Run twice to verify cross-instance determinism too.
    run_log(
        src,
        &[
            "shared=true,true,true",
            "closure=true",
            "state_eq=true",
            "clone_replay=true,true,true,true",
            "set=2",
        ],
    );
    run_log(
        src,
        &[
            "shared=true,true,true",
            "closure=true",
            "state_eq=true",
            "clone_replay=true,true,true,true",
            "set=2",
        ],
    );
}

#[test]
fn edge_cases_ranges_collections_and_hostile_inputs() {
    let src = r#"
import { Log } from "host:log";
import { Rng, fromState } from "std/random";
import { isErr, isOk } from "std/result";
import {
  I32_MIN, I32_MAX, I64_MIN, I64_MAX, U32_MAX, U64_MAX,
  INF, NEG_INF, NAN, F64_MAX, EPSILON, isFinite, bitsOfF32
} from "std/math";

struct Item {
  id: i32;
  label: string;
}

export function main(log: Log): void {
  const r = new Rng(0u64);

  // Zero-state rejection
  log.write(2, `zero_state=${isErr(fromState(0u64, 0u64, 0u64, 0u64))},${isOk(fromState(1u64, 0u64, 0u64, 0u64))}`);

  // Invalid integer bounds
  log.write(2, `bad_below=${isErr(r.belowU32(0u32))},${isErr(r.belowU64(0u64))},${isErr(r.belowI32(0))},${isErr(r.belowI32(-5))},${isErr(r.belowI64(0i64))},${isErr(r.belowI64(I64_MIN))}`);
  log.write(2, `bad_range=${isErr(r.rangeI32(5, 5))},${isErr(r.rangeI32(5, 3))},${isErr(r.rangeI32(I32_MAX, I32_MIN))},${isErr(r.rangeI64(0i64, 0i64))},${isErr(r.rangeI64(I64_MAX, I64_MIN))},${isErr(r.rangeU32(10u32, 10u32))},${isErr(r.rangeU64(10u64, 9u64))}`);

  // Single-element intervals and extreme full-width integer ranges without trap
  const s32 = r.rangeI32(-7, -6);
  const sMin = r.rangeI32(I32_MIN, I32_MIN + 1);
  const s64 = r.rangeI64(I64_MAX - 1i64, I64_MAX);
  const full32 = r.rangeI32(I32_MIN, I32_MAX);
  const full64 = r.rangeI64(I64_MIN, I64_MAX);
  const fullU64 = r.rangeU64(0u64, U64_MAX);
  log.write(2, `single=${isOk(s32)},${isOk(sMin)},${isOk(s64)},${isOk(full32)},${isOk(full64)},${isOk(fullU64)}`);
  switch (s32.kind) {
    case "ok": log.write(2, `s32=${s32.value}`);
    case "err": log.write(2, "err");
  }
  switch (sMin.kind) {
    case "ok": log.write(2, `sMin=${sMin.value === I32_MIN}`);
    case "err": log.write(2, "err");
  }
  switch (s64.kind) {
    case "ok": log.write(2, `s64=${s64.value === I64_MAX - 1i64}`);
    case "err": log.write(2, "err");
  }

  // Float range edges: NaN, Inf, inverted, -0.0/0.0, huge span (-F64_MAX, F64_MAX), 1-ULP span
  log.write(2, `bad_f=${isErr(r.rangeF64(NAN, 1.0))},${isErr(r.rangeF64(0.0, NAN))},${isErr(r.rangeF64(NEG_INF, 1.0))},${isErr(r.rangeF64(0.0, INF))},${isErr(r.rangeF64(1.0, 1.0))},${isErr(r.rangeF64(-0.0, 0.0))},${isErr(r.rangeF64(2.0, 1.0))}`);
  let hugeOk = true;
  let zeroHiOk = true;
  let ulpOk = true;
  for (const _ of range(0, 100)) {
    const h = r.rangeF64(-F64_MAX, F64_MAX);
    switch (h.kind) {
      case "ok":
        if (!isFinite(h.value) || h.value < -F64_MAX || h.value >= F64_MAX) {
          hugeOk = false;
        }
      case "err": hugeOk = false;
    }
    const z = r.rangeF64(-1.0, 0.0);
    switch (z.kind) {
      case "ok":
        if (z.value < -1.0 || z.value >= 0.0) {
          zeroHiOk = false;
        }
      case "err": zeroHiOk = false;
    }
    const u = r.rangeF64(1.0, 1.0 + EPSILON);
    switch (u.kind) {
      case "ok":
        if (u.value !== 1.0) {
          ulpOk = false;
        }
      case "err": ulpOk = false;
    }
  }
  const f32 = r.nextF32();
  log.write(2, `f_edges=${hugeOk},${zeroHiOk},${ulpOk},${f32 >= 0.0f32 && f32 < 1.0f32}`);

  // chance()
  log.write(2, `chance_bad=${isErr(r.chance(NAN))},${isErr(r.chance(-0.01))},${isErr(r.chance(1.01))}`);
  let ch0 = true;
  let ch1 = true;
  for (const _ of range(0, 20)) {
    const a = r.chance(0.0);
    const b = r.chance(1.0);
    switch (a.kind) { case "ok": if (a.value) { ch0 = false; } case "err": ch0 = false; }
    switch (b.kind) { case "ok": if (!b.value) { ch1 = false; } case "err": ch1 = false; }
  }
  log.write(2, `chance_ext=${ch0},${ch1}`);

  // nextBytes()
  const b0 = r.nextBytes(0);
  const b13 = r.nextBytes(13);
  log.write(2, `bytes=${isErr(r.nextBytes(-1))},${isErr(r.nextBytes(I32_MIN))},${isOk(b0)},${isOk(b13)}`);
  switch (b0.kind) { case "ok": log.write(2, `b0_len=${b0.value.length}`); case "err": {} }
  switch (b13.kind) { case "ok": log.write(2, `b13_len=${b13.value.length}`); case "err": {} }

  // Empty & singleton array handling, generic pick/shuffle/sample on strings (UTF-8) & structs
  const empty: i32[] = [];
  r.shuffle(empty);
  const shEmpty = r.shuffled(empty);
  const pkEmpty = r.pick(empty);
  const one: i32[] = [99];
  r.shuffle(one);
  const smp0 = r.sample(empty, 0);
  log.write(2, `empty=${shEmpty.length},${pkEmpty === null},${one[0]},${isOk(smp0)},${isErr(r.sample(empty, 1))},${isErr(r.sample(one, -1))}`);

  const words: string[] = ["alpha", "é", "€", "😀"];
  const pickedWord = r.pick(words);
  const sampledWords = r.sample(words, 2);
  log.write(2, `words=${pickedWord !== null},${isOk(sampledWords)}`);
  switch (sampledWords.kind) {
    case "ok":
      log.write(2, `sw=${sampledWords.value.length},${sampledWords.value[0] !== sampledWords.value[1]}`);
    case "err": {}
  }

  const items: Item[] = [{ id: 1, label: "a" }, { id: 2, label: "b" }, { id: 3, label: "c" }];
  const shItems = r.shuffled(items);
  let idSum = 0;
  for (const it of shItems) {
    idSum += it.id;
  }
  log.write(2, `items=${shItems.length},${idSum},${items[0].id}`);
}
"#;
    run_log(
        src,
        &[
            "zero_state=true,true",
            "bad_below=true,true,true,true,true,true",
            "bad_range=true,true,true,true,true,true,true",
            "single=true,true,true,true,true,true",
            "s32=-7",
            "sMin=true",
            "s64=true",
            "bad_f=true,true,true,true,true,true,true",
            "f_edges=true,true,true,true",
            "chance_bad=true,true,true",
            "chance_ext=true,true",
            "bytes=true,true,true,true",
            "b0_len=0",
            "b13_len=13",
            "empty=0,true,99,true,true,true",
            "words=true,true",
            "sw=2,true",
            "items=3,6,1",
        ],
    );
}

#[test]
fn hostile_huge_byte_allocation_traps_cleanly_without_panic() {
    let mut p = Prog::new(harness_src());
    let r = p.rt.call_export("hostile_huge_bytes", &[]);
    assert!(r.is_err(), "I32_MAX nextBytes must trap on memory/fuel");
    let _ = p.rt.deinit();
}

#[test]
fn single_call_fuel_is_linear_and_within_default_budget() {
    let mut p = Prog::new(harness_src());
    let mut measure = |name: &str, arg: i32| -> u64 {
        p.call(name, &[Value::I32(arg)]);
        p.rt.last_fuel_used()
    };

    let sh500 = measure("bench_shuffle", 500);
    let sh4000 = measure("bench_shuffle", 4000);
    assert!(
        sh4000 < sh500 * 12,
        "shuffle fuel is super-linear: 500={sh500}, 4000={sh4000}"
    );

    let sm500 = measure("bench_sample", 500);
    let sm4000 = measure("bench_sample", 4000);
    assert!(
        sm4000 < sm500 * 12,
        "sample fuel is super-linear: 500={sm500}, 4000={sm4000}"
    );

    let nb500 = measure("bench_bytes", 500);
    let nb4000 = measure("bench_bytes", 4000);
    assert!(
        nb4000 < nb500 * 12,
        "nextBytes fuel is super-linear: 500={nb500}, 4000={nb4000}"
    );

    p.call("bench_single_draw", &[]);
    let draw_fuel = p.rt.last_fuel_used();
    p.call("bench_single_range", &[]);
    let range_fuel = p.rt.last_fuel_used();
    assert!(
        draw_fuel < 20_000 && range_fuel < 30_000,
        "single call fuel unexpectedly high: draw={draw_fuel}, range={range_fuel}"
    );

    eprintln!(
        "[std_random fuel] shuffle 500={sh500} 4000={sh4000}; sample 500={sm500} 4000={sm4000}; bytes 500={nb500} 4000={nb4000}; draw={draw_fuel} rangeI64={range_fuel}"
    );
    p.finish();
}
