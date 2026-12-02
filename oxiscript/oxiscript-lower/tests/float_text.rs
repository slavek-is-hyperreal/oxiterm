#![allow(clippy::pedantic, clippy::nursery)]
//! `${f64}` / `${f32}` and `toString()` on floats (grammar.md 1.2, abi.md 3.1, std.md "Number text").
//!
//! The rule: shortest decimal text that parses back to the same bits (of the value's own type),
//! written like Rust's `{:?}` with a trailing `.0` removed; `NaN`, `Infinity`, `-Infinity`; `-0` for negative zero.
//! These tests go through the whole pipeline (lowering, linked runtime, wasmi), not just `oxi_str_from_f64`
//! (which `bad_actor_link_merge.rs` already hammers with 10^6 bit patterns).
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;
mod common;
use common::*;

const HDR: &str = "import { Log } from \"host:log\";\nimport { fromBits, fromBitsF32 } from \"std/math\";\n";

/// The documented rule, written independently of the runtime.
fn model64(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let s = format!("{v:?}");
    s.strip_suffix(".0").map_or(s.clone(), str::to_string)
}

fn model32(v: f32) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let s = format!("{v:?}");
    s.strip_suffix(".0").map_or(s.clone(), str::to_string)
}

fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Run every bit pattern through `${x}` and `x.toString()` inside one program and compare with the model.
fn check64(bits: &[u64]) {
    for chunk in bits.chunks(60) {
        let list: Vec<String> = chunk.iter().map(|b| format!("{b}u64")).collect();
        let src = format!(
            "{HDR}export function main(log: Log): void {{\n  const bits: u64[] = [{}];\n  for (const b of bits) {{\n    const x = fromBits(b);\n    log.write(2, `${{x}}`);\n    log.write(2, x.toString());\n  }}\n}}\n",
            list.join(", ")
        );
        let mut p = Prog::new(&src);
        let got = p.log();
        assert_eq!(got.len(), chunk.len() * 2, "line count");
        for (k, b) in chunk.iter().enumerate() {
            let want = model64(f64::from_bits(*b));
            assert_eq!(got[2 * k], want, "`${{x}}` for bits {b:#018x}");
            assert_eq!(got[2 * k + 1], want, "x.toString() for bits {b:#018x}");
            if want != "NaN" {
                // round trip: the text parses back to the same value (sign of zero included)
                let back: f64 = want.replace("Infinity", "inf").parse().unwrap();
                assert_eq!(back.to_bits(), *b, "round trip of {want}");
            }
        }
        p.finish();
    }
}

fn check32(bits: &[u32]) {
    for chunk in bits.chunks(60) {
        let list: Vec<String> = chunk.iter().map(|b| format!("{b}u32")).collect();
        let src = format!(
            "{HDR}export function main(log: Log): void {{\n  const bits: u32[] = [{}];\n  for (const b of bits) {{\n    const x = fromBitsF32(b);\n    log.write(2, `${{x}}`);\n    log.write(2, x.toString());\n  }}\n}}\n",
            list.join(", ")
        );
        let mut p = Prog::new(&src);
        let got = p.log();
        assert_eq!(got.len(), chunk.len() * 2, "line count");
        for (k, b) in chunk.iter().enumerate() {
            let want = model32(f32::from_bits(*b));
            assert_eq!(got[2 * k], want, "`${{x}}` for f32 bits {b:#010x}");
            assert_eq!(got[2 * k + 1], want, "x.toString() for f32 bits {b:#010x}");
        }
        p.finish();
    }
}

#[test]
fn f64_edge_values_through_template_and_to_string() {
    let vals: &[f64] = &[
        0.0,
        -0.0,
        1.0,
        -1.0,
        0.1,
        0.2 + 0.1,
        1.5,
        123_456.789,
        1e15,
        9_999_999_999_999_998.0,
        1e16,
        1.2345678901234568e17,
        1e21,
        1e-4,
        0.000_123,
        1e-5,
        1e-7,
        5e-324,
        2.2250738585072014e-308,
        f64::MIN_POSITIVE,
        f64::MAX,
        f64::MIN,
        f64::EPSILON,
        9_007_199_254_740_993.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        // worst inputs of the ULP table in docs/oxiscript/std.md
        -4.611825235119253e2,
        -8.092203429416439e86,
        4.63661124573382e4,
    ];
    let bits: Vec<u64> = vals.iter().map(|v| v.to_bits()).collect();
    check64(&bits);
}

#[test]
fn f64_pinned_texts_do_not_depend_on_the_model() {
    // The documented examples verbatim (abi.md 3.1), so a change of rule fails loudly here too.
    let src = format!(
        "{HDR}{}",
        r#"
export function main(log: Log): void {
  const a: f64 = 0.1;
  const b: f64 = 1e21;
  const c: f64 = 1e-7;
  const d: f64 = 5e-324;
  const e: f64 = 1.7976931348623157e308;
  const f: f64 = 1e16;
  const g: f64 = 1e15;
  const h: f64 = 0.0001;
  const i: f64 = 0.00001;
  const z: f64 = 0.0;
  log.write(2, `${a} ${b} ${c} ${d}`);
  log.write(2, `${e}`);
  log.write(2, `${f} ${g} ${h} ${i}`);
  log.write(2, `${-z} ${z / z} ${1.0 / z} ${-1.0 / z} ${100.0}`);
}
"#
    );
    run_log(
        &src,
        &[
            "0.1 1e21 1e-7 5e-324",
            "1.7976931348623157e308",
            "1e16 1000000000000000 0.0001 1e-5",
            "-0 NaN Infinity -Infinity 100",
        ],
    );
}

#[test]
fn f64_random_bit_patterns_through_template() {
    let mut s = fuzz_seed::seed("f64_random_bit_patterns_through_template", 0x9E37_79B9_7F4A_7C15u64);
    let bits: Vec<u64> = (0..600).map(|_| xorshift(&mut s)).collect();
    check64(&bits);
    // "ordinary" magnitudes too (random bits are mostly huge or tiny)
    let mut s = fuzz_seed::seed("f64_random_bit_patterns_through_template_ord", 0x1234_5678_9ABC_DEF1u64);
    let ord: Vec<u64> = (0..300).map(|_| ((xorshift(&mut s) % 2_000_000) as f64 / 1000.0 - 1000.0).to_bits()).collect();
    check64(&ord);
}

#[test]
fn f32_edge_and_random_values_through_template() {
    let vals: &[f32] = &[
        0.0,
        -0.0,
        1.0,
        0.1,
        2.5,
        16_777_216.0,
        1e7,
        1e16,
        1e-4,
        1e-5,
        1e-7,
        1.0e-45,
        f32::MIN_POSITIVE,
        f32::MAX,
        f32::MIN,
        f32::EPSILON,
        3.4028235e38,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ];
    let mut bits: Vec<u32> = vals.iter().map(|v| v.to_bits()).collect();
    let mut s = fuzz_seed::seed("f32_edge_and_random_values_through_template", 0xDEAD_BEEF_CAFE_F00Du64);
    bits.extend((0..400).map(|_| xorshift(&mut s) as u32));
    check32(&bits);
}

#[test]
fn f32_text_is_the_f32_shortest_not_the_widened_f64() {
    let src = format!(
        "{HDR}{}",
        r#"
export function main(log: Log): void {
  const a: f32 = 0.1f32;
  const wide: f64 = a;
  log.write(2, `${a} ${wide}`);
}
"#
    );
    run_log(&src, &["0.1 0.10000000149011612"]);
}

#[test]
fn integer_bool_and_string_interpolation_are_unchanged() {
    let src = format!(
        "{HDR}{}",
        r#"
export function main(log: Log): void {
  const a: i8 = -128i8;
  const b: u64 = 18446744073709551615u64;
  const c: i64 = -9223372036854775807i64;
  log.write(2, `${a} ${b} ${c} ${true} ${false} ${"s"} ${7u8} ${0}`);
}
"#
    );
    run_log(&src, &["-128 18446744073709551615 -9223372036854775807 true false s 7 0"]);
}
