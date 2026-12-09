//! BAD ACTOR round for stage 8.Std2 (`std/json`).
//!
//! Independent adversarial test suite checking `oxiscript/std/json.oxs` against:
//! - RFC 8259 conformance (JSONTestSuite-style y_/n_/i_ corpus written locally)
//! - Rust's `f64::from_str`, `format!("{x:?}")`, and `std::str::from_utf8().valid_up_to()`
//! - `serde_json` via seeded differential fuzzing (`testsupport/fuzz_seed.rs`)
//! - Deep nesting (100,000 `[[[[` with default and raised depth limit), huge strings,
//!   huge digit counts, duplicate key policies, key order stability, error positions,
//!   stringify escaping, and fuel-per-byte linearity / cost breakdown.
#![allow(clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use common::Prog;
use oxiscript_runtime::{Limits, Value};

struct TRng(u64);

impl TRng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn as_i32(v: &[Value]) -> i32 {
    match v {
        [Value::I32(x)] => *x,
        other => panic!("expected I32, got {other:?}"),
    }
}

fn as_i64(v: &[Value]) -> i64 {
    match v {
        [Value::I64(x)] => *x,
        other => panic!("expected I64, got {other:?}"),
    }
}

fn as_u64(v: &[Value]) -> u64 {
    match v {
        [Value::I64(x)] => *x as u64,
        other => panic!("expected I64(u64), got {other:?}"),
    }
}

fn big_limits() -> Limits {
    Limits {
        fuel_per_call: 2_000_000_000,
        max_memory_pages: 1024, // 64 MiB for 100k nesting & large payloads
        ..Limits::default()
    }
}

fn prog_big(src: &str) -> Prog {
    Prog::from_wasm_limits(common::compile(src), big_limits())
}

fn read_g_out_bytes(p: &mut Prog) -> Vec<u8> {
    let n = as_i32(&p.call("out_len", &[]));
    (0..n)
        .map(|i| as_i32(&p.call("out_byte", &[Value::I32(i)])) as u8)
        .collect()
}

fn read_g_out(p: &mut Prog) -> String {
    String::from_utf8(read_g_out_bytes(p)).expect("gOut must be valid UTF-8")
}

/// Shared OxiScript test harness for calling `std/json` on arbitrary strings and byte slices
/// without recompiling Wasm per test case.
const JSON_HARNESS: &str = r#"
import { Log } from "host:log";
import { bitsOf, fromBits } from "std/math";
import { byteAt } from "std/string";
import {
  DuplicateKeys, JsonError, JsonErrorCode, JsonValue, ParseOptions,
  parse, parseBytes, validate, stringify, stringifyStrict,
  escapeString, quoteString,
  jFloat, jStr, jInt,
  asFloat, asInt, asString, getField, jNull, equals, clone
} from "std/json";

let gOut: string = "";
let gBytes: u8[] = [];
let gLastErr: string = "";

@host export function out_len(): i32 { return gOut.byteLength; }
@host export function out_byte(i: i32): u8 { return byteAt(gOut, i); }
@host export function err_len(): i32 { return gLastErr.byteLength; }
@host export function err_byte(i: i32): u8 { return byteAt(gLastErr, i); }

@host export function bytes_clear(): void { gBytes = []; }
@host export function bytes_push(b: u8): void { gBytes.push(b); }
@host export function bytes_push_repeat(b: u8, count: i32): void {
  let i: i32 = 0;
  while (i < count) {
    gBytes.push(b);
    i = i +% 1;
  }
}

function codeName(c: JsonErrorCode): string {
  switch (c) {
    case JsonErrorCode.UnexpectedEof: return "UnexpectedEof";
    case JsonErrorCode.UnexpectedToken: return "UnexpectedToken";
    case JsonErrorCode.TrailingData: return "TrailingData";
    case JsonErrorCode.InvalidNumber: return "InvalidNumber";
    case JsonErrorCode.NumberOverflow: return "NumberOverflow";
    case JsonErrorCode.InvalidEscape: return "InvalidEscape";
    case JsonErrorCode.InvalidSurrogate: return "InvalidSurrogate";
    case JsonErrorCode.UnescapedControlChar: return "UnescapedControlChar";
    case JsonErrorCode.InvalidUtf8: return "InvalidUtf8";
    case JsonErrorCode.DepthExceeded: return "DepthExceeded";
    case JsonErrorCode.DuplicateKey: return "DuplicateKey";
    case JsonErrorCode.KeyLimitExceeded: return "KeyLimitExceeded";
    case JsonErrorCode.TooManyKeyCollisions: return "TooManyKeyCollisions";
    case JsonErrorCode.InvalidOptions: return "InvalidOptions";
  }
}

function fmtErr(e: JsonError): string {
  return `${codeName(e.code)}@${e.offset}:${e.line}:${e.col}`;
}

function mkOpts(maxDepth: i32, dupMode: i32): ParseOptions {
  let d = DuplicateKeys.LastWins;
  if (dupMode === 1) { d = DuplicateKeys.FirstWins; }
  if (dupMode === 2) { d = DuplicateKeys.Error; }
  return { maxDepth: maxDepth, duplicateKeys: d, maxObjectKeys: 4096, maxTotalKeys: 65536 };
}

// Parse + validate parity check on a UTF-8 string.
// Returns:
//   1  = Ok (gOut = compact stringify(val))
//   0  = Err (gLastErr = fmtErr, parity matched)
//  -1  = parse/validate mismatch (gLastErr explains)
@host export function check_str(s: string, maxDepth: i32, dupMode: i32): i32 {
  const opts = mkOpts(maxDepth, dupMode);
  const v = validate(s, opts);
  const r = parse(s, opts);
  switch (r.kind) {
    case "ok": {
      if (v !== null) {
        gLastErr = `MISMATCH_OK_VALERR:${fmtErr(v)}`;
        return -1;
      }
      gOut = stringify(r.value);
      gLastErr = "";
      return 1;
    }
    case "err": {
      if (v === null) {
        gLastErr = `MISMATCH_ERR_VALOK:${fmtErr(r.error)}`;
        return -1;
      }
      const pe = r.error;
      if (pe.code !== v.code || pe.offset !== v.offset || pe.line !== v.line || pe.col !== v.col) {
        gLastErr = `MISMATCH_DETAIL:parse=${fmtErr(pe)}|val=${fmtErr(v)}`;
        return -1;
      }
      gOut = "";
      gLastErr = fmtErr(pe);
      return 0;
    }
  }
}

// Parse gBytes via parseBytes.
// Returns 1 = Ok (gOut = stringify), 0 = Err (gLastErr = fmtErr).
@host export function check_bytes(maxDepth: i32, dupMode: i32): i32 {
  const opts = mkOpts(maxDepth, dupMode);
  const r = parseBytes(gBytes, opts);
  switch (r.kind) {
    case "ok": {
      gOut = stringify(r.value);
      gLastErr = "";
      return 1;
    }
    case "err": {
      gOut = "";
      gLastErr = fmtErr(r.error);
      return 0;
    }
  }
}

// Parse gBytes with validate only (requires valid UTF-8 in gBytes).
@host export function validate_bytes_as_str(maxDepth: i32, dupMode: i32): i32 {
  const opts = mkOpts(maxDepth, dupMode);
  const r = parseBytes(gBytes, opts);
  switch (r.kind) {
    case "ok": return 1;
    case "err": {
      gLastErr = fmtErr(r.error);
      return 0;
    }
  }
}

// Number inspection: returns 1=int, 2=float, 0=other, -1=err, -2=parity mismatch.
@host export function num_kind(s: string): i32 {
  const v = validate(s);
  const r = parse(s);
  switch (r.kind) {
    case "err": {
      if (v === null) {
        gLastErr = `MISMATCH_ERR_VALOK:${fmtErr(r.error)}`;
        return -2;
      }
      if (v.code !== r.error.code || v.offset !== r.error.offset) {
        gLastErr = `MISMATCH_DETAIL:${fmtErr(r.error)}!=${fmtErr(v)}`;
        return -2;
      }
      gLastErr = fmtErr(r.error);
      return -1;
    }
    case "ok": {
      if (v !== null) {
        gLastErr = `MISMATCH_OK_VALERR:${fmtErr(v)}`;
        return -2;
      }
      switch (r.value.kind) {
        case "int": return 1;
        case "float": return 2;
        default: return 0;
      }
    }
  }
}

@host export function num_int(s: string): i64 {
  const r = parse(s);
  switch (r.kind) {
    case "ok": return asInt(r.value) ?? 0i64;
    case "err": return 0i64;
  }
}

@host export function num_float_bits(s: string): u64 {
  const r = parse(s);
  switch (r.kind) {
    case "ok": return bitsOf(asFloat(r.value) ?? 0.0);
    case "err": return 0u64;
  }
}

@host export function num_kind_bytes(): i32 {
  const r = parseBytes(gBytes);
  switch (r.kind) {
    case "err": {
      gLastErr = fmtErr(r.error);
      return -1;
    }
    case "ok": {
      switch (r.value.kind) {
        case "int": return 1;
        case "float": return 2;
        default: return 0;
      }
    }
  }
}

@host export function num_float_bits_bytes(): u64 {
  const r = parseBytes(gBytes);
  switch (r.kind) {
    case "ok": return bitsOf(asFloat(r.value) ?? 0.0);
    case "err": return 0u64;
  }
}

@host export function stringify_pretty_str(s: string, indent: i32): i32 {
  const r = parse(s);
  switch (r.kind) {
    case "ok": {
      gOut = stringify(r.value, indent);
      return 1;
    }
    case "err": {
      gLastErr = fmtErr(r.error);
      return 0;
    }
  }
}

// Round-trip a raw f64 bit pattern through jFloat -> stringify -> parse.
// Stores stringified text in gOut and returns parsed f64 bits (or 0x7ff8... on error/non-float).
@host export function float_roundtrip_bits(bits: u64): u64 {
  const x = fromBits(bits);
  const s = stringify(jFloat(x));
  gOut = s;
  const r = parse(s);
  switch (r.kind) {
    case "ok": {
      const f = asFloat(r.value);
      if (f === null) { return 0x7ff8_0000_0000_0001u64; }
      return bitsOf(f);
    }
    case "err":
      return 0x7ff8_0000_0000_0002u64;
  }
}

// Escape & quote a single string, store quoteString(s) in gOut, return byte length of parsed back string.
@host export function string_escape_roundtrip(s: string): i32 {
  const esc = escapeString(s);
  const quoted = quoteString(s);
  const strf = stringify(jStr(s));
  if (quoted !== strf) { return -10; }
  if (quoted !== `"${esc}"`) { return -11; }
  gOut = quoted;
  const r = parse(quoted);
  switch (r.kind) {
    case "ok": {
      const back = asString(r.value);
      if (back === null) { return -12; }
      if (back !== s) { return -13; }
      return back.byteLength;
    }
    case "err":
      return -14;
  }
}

// Parse string containing a JSON string literal, store decoded bytes in gOut, return byte length or -1.
@host export function parse_json_string(s: string): i32 {
  const r = parse(s);
  switch (r.kind) {
    case "ok": {
      const v = asString(r.value);
      if (v === null) { return -2; }
      gOut = v;
      return v.byteLength;
    }
    case "err": {
      gLastErr = fmtErr(r.error);
      return -1;
    }
  }
}

export function main(log: Log): void {
  log.write(2, "ready");
}
"#;

fn read_g_err(p: &mut Prog) -> String {
    let n = as_i32(&p.call("err_len", &[]));
    let bytes: Vec<u8> = (0..n)
        .map(|i| as_i32(&p.call("err_byte", &[Value::I32(i)])) as u8)
        .collect();
    String::from_utf8(bytes).expect("gLastErr must be valid UTF-8")
}

fn push_bytes(p: &mut Prog, bs: &[u8]) {
    p.call("bytes_clear", &[]);
    for &b in bs {
        p.call("bytes_push", &[Value::I32(i32::from(b))]);
    }
}

// =============================================================================
// 1. JSONTestSuite-style RFC 8259 conformance (y_ / n_ / i_)
// =============================================================================

#[test]
fn ba_rfc8259_jsontestsuite_y_n_i() {
    let mut p = prog_big(JSON_HARNESS);

    // y_ cases: MUST be accepted by both std/json and serde_json.
    let y_cases: &[(&str, &str)] = &[
        ("y_array_empty", "[]"),
        ("y_array_empty_string", "[\"\"]"),
        ("y_array_ending_with_newline", "[\"a\"]\n"),
        ("y_array_false", "[false]"),
        ("y_array_heterogeneous", "[null, 1, \"1\", {}]"),
        ("y_array_null", "[null]"),
        ("y_array_with_leading_space", " [1]"),
        ("y_array_with_several_null", "[1,null,null,null,2]"),
        ("y_array_with_trailing_space", "[2] "),
        ("y_ws_all_four", " \t\r\n[ \t\r\n1 \t\r\n, \t\r\n2 \t\r\n] \t\r\n"),
        ("y_number_0", "0"),
        ("y_number_0e_plus_1", "[0e+1]"),
        ("y_number_0e1", "[0e1]"),
        ("y_number_after_space", "[ 4]"),
        ("y_number_double_close_to_zero", "[-0.000000000000000000000000000000000000000000000000000000000000000000000000000001]"),
        ("y_number_int_with_exp", "[20e1]"),
        ("y_number_minus_zero", "[-0]"),
        ("y_number_negative_int", "[-123]"),
        ("y_number_negative_one", "[-1]"),
        ("y_number_negative_zero", "[-0]"),
        ("y_number_real_capital_e", "[1E22]"),
        ("y_number_real_capital_e_neg_exp", "[1E-2]"),
        ("y_number_real_capital_e_pos_exp", "[1E+2]"),
        ("y_number_real_exponent", "[123e45]"),
        ("y_number_real_fraction_exponent", "[123.456e78]"),
        ("y_number_real_neg_exp", "[1e-2]"),
        ("y_number_real_pos_exponent", "[1e+2]"),
        ("y_number_simple_int", "[123]"),
        ("y_number_simple_real", "[123.456789]"),
        ("y_number_leading_zero_exp", "[1e+000001, 1e-00000, 0e00000]"),
        ("y_object", "{\"asd\":\"sdf\", \"dfg\":\"fgh\"}"),
        ("y_object_basic", "{\"asd\":\"sdf\"}"),
        ("y_object_duplicated_key", "{\"a\":\"b\",\"a\":\"c\"}"),
        ("y_object_duplicated_key_and_value", "{\"a\":\"b\",\"a\":\"b\"}"),
        ("y_object_empty", "{}"),
        ("y_object_empty_key", "{\"\":0}"),
        ("y_object_escaped_null_in_key", "{\"foo\\u0000bar\": 42}"),
        ("y_object_extreme_numbers", "{ \"min\": -1.0e+28, \"max\": 1.0e+28 }"),
        ("y_object_long_strings", "{\"x\":[{\"id\": \"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"}], \"id\": \"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"}"),
        ("y_object_simple", "{\"a\":[]}"),
        ("y_object_string_unicode", "{\"title\":\"\\u041f\\u043e\\u043b\\u0442\\u043e\\u0440\\u0430 \\u0417\\u0435\\u043c\\u043b\\u0435\\u043a\\u043e\\u043f\\u0430\" }"),
        ("y_object_with_newlines", "{\n\"a\": \"b\"\n}"),
        ("y_string_1_2_3_bytes_UTF_8_sequences", "[\"\\u0060\\u012a\\u12AB\"]"),
        ("y_string_accepted_surrogate_pair", "[\"\\uD801\\udc37\"]"),
        ("y_string_accepted_surrogate_pairs", "[\"\\ud83d\\ude39\\ud83d\\udc8d\"]"),
        ("y_string_allowed_escapes", "[\"\\\"\\\\\\/\\b\\f\\n\\r\\t\"]"),
        ("y_string_backslash_and_u_escaped_zero", "[\"\\\\u0000\"]"),
        ("y_string_backslash_doublequotes", "[\"\\\"\"]"),
        ("y_string_comments", "[\"a/*b*/c/*d//e\"]"),
        ("y_string_double_escape_a", "[\"\\\\a\"]"),
        ("y_string_double_escape_n", "[\"\\\\n\"]"),
        ("y_string_escaped_control_character", "[\"\\u0012\"]"),
        ("y_string_escaped_noncharacter", "[\"\\uFFFF\"]"),
        ("y_string_in_array", "[\"asd\"]"),
        ("y_string_last_surrogates_1_and_2", "[\"\\uDBFF\\uDFFF\"]"),
        ("y_string_nbsp_uescaped", "[\"new\\u00A0line\"]"),
        ("y_string_nonCharacterInUTF_8_U_10FFFF", "[\"\u{10ffff}\"]"),
        ("y_string_nonCharacterInUTF_8_U_FFFF", "[\"\u{ffff}\"]"),
        ("y_string_null_escape", "[\"\\u0000\"]"),
        ("y_string_one_byte_utf_8", "[\"\\u002c\"]"),
        ("y_string_pi", "[\"\u{03c0}\"]"),
        ("y_string_simple_ascii", "[\"asd \"]"),
        ("y_string_space", "\" \""),
        ("y_string_surrogates_U_1D11E_MUSICAL_SYMBOL_G_CLEF", "[\"\\uD834\\uDd1e\"]"),
        ("y_string_three_byte_utf_8", "[\"\\u0821\"]"),
        ("y_string_two_byte_utf_8", "[\"\\u0123\"]"),
        ("y_string_u_2028_line_sep", "[\"\u{2028}\"]"),
        ("y_string_u_2029_par_sep", "[\"\u{2029}\"]"),
        ("y_string_uEscape", "[\"\\u0061\\u30af\\u30EA\\u30b9\"]"),
        ("y_string_uescaped_newline", "[\"new\\u000Aline\"]"),
        ("y_string_unescaped_char_delete", "[\"\x7f\"]"),
        ("y_string_unicode", "[\"\\uA66D\"]"),
        ("y_string_unicodeEscapedBackslash", "[\"\\u005C\"]"),
        ("y_string_unicode_2", "[\"\u{2342}\u{3234}\u{2342}\"]"),
        ("y_string_unicode_U_10FFFE_nonchar", "[\"\\uDBFF\\uDFFE\"]"),
        ("y_string_unicode_U_1FFFE_nonchar", "[\"\\uD83F\\uDFFE\"]"),
        ("y_string_unicode_U_200B_ZERO_WIDTH_SPACE", "[\"\\u200B\"]"),
        ("y_string_unicode_U_2064_invisible_plus", "[\"\\u2064\"]"),
        ("y_string_unicode_U_FDD0_nonchar", "[\"\\uFDD0\"]"),
        ("y_string_unicode_U_FFFE_nonchar", "[\"\\uFFFE\"]"),
        ("y_string_unicode_escaped_double_quote", "[\"\\u0022\"]"),
        ("y_string_utf8", "[\"\u{20ac}\u{1d11e}\"]"),
        ("y_string_with_del_character", "[\"a\x7fa\"]"),
        ("y_structure_lonely_false", "false"),
        ("y_structure_lonely_int", "42"),
        ("y_structure_lonely_negative_real", "-0.1"),
        ("y_structure_lonely_null", "null"),
        ("y_structure_lonely_string", "\"asd\""),
        ("y_structure_lonely_true", "true"),
        ("y_structure_string_empty", "\"\""),
        ("y_structure_trailing_newline", "[\"a\"]\n"),
        ("y_structure_true_in_array", "[true]"),
        ("y_structure_whitespace_array", " [] "),
    ];

    for &(name, input) in y_cases {
        assert!(
            serde_json::from_str::<serde_json::Value>(input).is_ok(),
            "test bug: serde_json rejected y_ case {name}"
        );
        let rc = as_i32(&p.call(
            "check_str",
            &[Value::Str(input.into()), Value::I32(128), Value::I32(0)],
        ));
        assert_eq!(
            rc,
            1,
            "y_ case `{name}` ({input:?}) failed: rc={rc} err={}",
            read_g_err(&mut p)
        );
    }

    // n_ cases: MUST be rejected by both std/json and serde_json.
    let n_cases: &[(&str, &str)] = &[
        ("n_empty", ""),
        ("n_only_ws", " \t\r\n "),
        ("n_ws_vt", "\x0b1"),
        ("n_ws_ff", "\x0c1"),
        ("n_ws_nel", "\u{0085}1"),
        ("n_ws_nbsp", "\u{00a0}1"),
        ("n_ws_ls", "\u{2028}1"),
        ("n_ws_ps", "\u{2029}1"),
        ("n_ws_bom", "\u{feff}1"),
        ("n_ws_trailing_ff", "1\x0c"),
        ("n_ws_inside_array_vt", "[1\x0b]"),
        ("n_ws_inside_obj_nbsp", "{\u{00a0}\"a\":1}"),
        ("n_array_1_true_without_comma", "[1 true]"),
        ("n_array_colon_instead_of_comma", "[\"\": 1]"),
        ("n_array_comma_after_close", "[\"\"],"),
        ("n_array_comma_and_number", "[,1]"),
        ("n_array_double_comma", "[1,,2]"),
        ("n_array_double_extra_comma", "[\"x\",,]"),
        ("n_array_extra_close", "[\"x\"]]"),
        ("n_array_extra_comma", "[\"\",]"),
        ("n_array_incomplete", "[\"x\""),
        ("n_array_incomplete_invalid_value", "[x"),
        ("n_array_inner_array_no_comma", "[3[4]]"),
        ("n_array_items_separated_by_semicolon", "[1:2]"),
        ("n_array_just_comma", "[,]"),
        ("n_array_just_minus", "[-]"),
        ("n_array_missing_value", "[   , \"\"]"),
        ("n_array_number_and_comma", "[1,]"),
        ("n_array_number_and_several_commas", "[1,,]"),
        ("n_array_spaces_vertical_tab_formfeed", "[\"\x0ba\"\\f]"),
        ("n_array_star_inside", "[*]"),
        ("n_array_unclosed", "[\"\""),
        ("n_array_unclosed_trailing_comma", "[1,"),
        ("n_array_unclosed_with_new_lines", "[1,\n1\n,1"),
        ("n_array_unclosed_with_object_inside", "[{}"),
        ("n_incomplete_false", "[fals]"),
        ("n_incomplete_null", "[nul]"),
        ("n_incomplete_true", "[tru]"),
        ("n_multidigit_number_then_00", "123\x00"),
        ("n_number_plusplus", "[++1234]"),
        ("n_number_plus_1", "[+1]"),
        ("n_number_plus_0", "+0"),
        ("n_number_plus_Inf", "[+Inf]"),
        ("n_number_minus_01", "[-01]"),
        ("n_number_minus_2_dot", "[-2.]"),
        ("n_number_minus_NaN", "[-NaN]"),
        ("n_number_dot_2e_minus_3", "[.2e-3]"),
        ("n_number_dot_5", ".5"),
        ("n_number_minus_dot_5", "-.5"),
        ("n_number_0_dot_1_dot_2", "[0.1.2]"),
        ("n_number_0_dot_3e_plus", "[0.3e+]"),
        ("n_number_0_dot_3e", "[0.3e]"),
        ("n_number_0_dot_e1", "[0.e1]"),
        ("n_number_0_capital_E", "[0E]"),
        ("n_number_0_capital_E_plus", "[0E+]"),
        ("n_number_0_e", "[0e]"),
        ("n_number_0_e_plus", "[0e+]"),
        ("n_number_00", "00"),
        ("n_number_01", "01"),
        ("n_number_00_dot_5", "00.5"),
        ("n_number_minus_00", "-00"),
        ("n_number_1_000", "[1 000.0]"),
        ("n_number_1_dot", "1."),
        ("n_number_0_dot", "0."),
        ("n_number_1_dot_0e_minus", "[1.0e-]"),
        ("n_number_1_dot_0e", "[1.0e]"),
        ("n_number_1_dot_0e_plus", "[1.0e+]"),
        ("n_number_1_dot_e1", "1.e1"),
        ("n_number_1_e_E2", "[1eE2]"),
        ("n_number_1e_plus_1_dot_5", "1e+1.5"),
        ("n_number_2_dot_e_plus_3", "[2.e+3]"),
        ("n_number_2_dot_e_minus_3", "[2.e-3]"),
        ("n_number_2_dot_e3", "[2.e3]"),
        ("n_number_9_dot_e_plus", "[9.e+]"),
        ("n_number_Inf", "[Inf]"),
        ("n_number_NaN", "[NaN]"),
        ("n_number_Infinity", "Infinity"),
        ("n_number_neg_Infinity", "-Infinity"),
        ("n_number_hex_1_digit", "[0x1]"),
        ("n_number_hex_2_digits", "[0x42]"),
        ("n_number_octal", "0o7"),
        ("n_number_binary", "0b10"),
        ("n_number_underscore", "1_000"),
        ("n_number_minus_space_1", "[- 1]"),
        ("n_number_minus_only", "-"),
        ("n_number_double_minus", "--1"),
        ("n_number_neg_with_garbage_at_end", "[-1x]"),
        ("n_number_real_garbage_after_e", "[1ea]"),
        ("n_number_real_with_invalid_utf8_after_e", "[1e+]"),
        ("n_number_real_without_fractional_part", "[1.]"),
        ("n_number_starting_with_dot", "[.123]"),
        ("n_number_with_alpha", "[1.2a-3]"),
        ("n_number_with_alpha_char", "[1.8011670033376514H-308]"),
        ("n_number_with_leading_zero", "[012]"),
        ("n_object_bad_value", "[\"x\", truth]"),
        ("n_object_bracket_key", "{[: \"x\"}"),
        ("n_object_comma_instead_of_colon", "{\"x\", null}"),
        ("n_object_double_colon", "{\"x\"::\"b\"}"),
        ("n_object_garbage_at_end", "{\"a\":\"a\" 123}"),
        ("n_object_key_with_single_quotes", "{key: 'value'}"),
        ("n_object_missing_colon", "{\"a\" b}"),
        ("n_object_missing_key", "{:\"b\"}"),
        ("n_object_missing_semicolon", "{\"a\" \"b\"}"),
        ("n_object_missing_value", "{\"a\":"),
        ("n_object_no_colon", "{\"a\""),
        ("n_object_non_string_key", "{1:1}"),
        ("n_object_non_string_key_but_huge_number_instead", "{9999E9999:1}"),
        ("n_object_repeated_null_null", "{null:null,null:null}"),
        ("n_object_several_trailing_commas", "{\"id\":0,,,,,}"),
        ("n_object_single_quote", "{'a':0}"),
        ("n_object_trailing_comma", "{\"id\":0,}"),
        ("n_object_trailing_comment", "{\"a\":\"b\"}/**/"),
        ("n_object_trailing_comment_open", "{\"a\":\"b\"}/**/ //"),
        ("n_object_trailing_comment_slash_open", "{\"a\":\"b\"}//"),
        ("n_object_two_commas_in_a_row", "{\"a\":\"b\",,\"c\":\"d\"}"),
        ("n_object_unquoted_key", "{a: \"b\"}"),
        ("n_object_unterminated_value", "{\"a\":\"a"),
        ("n_object_with_single_string", "{ \"foo\" : \"bar\", \"a\" }"),
        ("n_object_with_trailing_garbage", "{\"a\":\"b\"}#"),
        ("n_single_space", " "),
        ("n_string_1_surrogate_then_escape", "[\"\\uD800\\\"]"),
        ("n_string_1_surrogate_then_escape_u", "[\"\\uD800\\u\"]"),
        ("n_string_1_surrogate_then_escape_u1", "[\"\\uD800\\u1\"]"),
        ("n_string_1_surrogate_then_escape_u1x", "[\"\\uD800\\u1x\"]"),
        ("n_string_accentuated_char_no_quotes", "[\u{00e9}]"),
        ("n_string_backslash_00", "[\"\\\x00\"]"),
        ("n_string_escape_x", "[\"\\x00\"]"),
        ("n_string_escaped_backslash_bad", "[\"\\\\\\\"]"),
        ("n_string_escaped_ctrl_char_tab", "[\"\\\t\"]"),
        ("n_string_escaped_emoji", "[\"\\\u{1f600}\"]"),
        ("n_string_incomplete_escape", "[\"\\\"]"),
        ("n_string_incomplete_escaped_character", "[\"\\u00A\"]"),
        ("n_string_incomplete_surrogate", "[\"\\uD834\\uDd\"]"),
        ("n_string_incomplete_surrogate_escape_invalid", "[\"\\uD800\\uD800\\x\"]"),
        ("n_string_invalid_backslash_esc", "[\"\\a\"]"),
        ("n_string_invalid_unicode_escape", "[\"\\uqqqq\"]"),
        ("n_string_invalid_escape_single_quote", "[\"\\'\"]"),
        ("n_string_invalid_escape_upper_U", "[\"\\U0041\"]"),
        ("n_string_leading_uescaped_thinspace", "[\\u0020\"asd\"]"),
        ("n_string_no_quotes_with_bad_escape", "[\\n]"),
        ("n_string_single_doublequote", "\""),
        ("n_string_single_quote", "['single quote']"),
        ("n_string_single_string_no_double_quotes", "abc"),
        ("n_string_start_escape_unclosed", "[\"\\"),
        ("n_string_unescaped_crtl_char", "[\"a\x00a\"]"),
        ("n_string_unescaped_newline", "[\"new\nline\"]"),
        ("n_string_unescaped_tab", "[\"\t\"]"),
        ("n_string_unicode_CapitalU", "\"\\UA66D\""),
        ("n_string_with_trailing_garbage", "\"\"x"),
        ("n_structure_angle_bracket_dot", "<.>"),
        ("n_structure_angle_bracket_null", "[<null>]"),
        ("n_structure_array_trailing_garbage", "[1]x"),
        ("n_structure_array_with_extra_array_close", "[1]]"),
        ("n_structure_array_with_unclosed_string", "[\"asd]"),
        ("n_structure_capitalized_True", "[True]"),
        ("n_structure_close_unopened_array", "1]"),
        ("n_structure_comma_instead_of_closing_brace", "{\"x\": true,"),
        ("n_structure_double_array", "[][]"),
        ("n_structure_double_object", "{}{}"),
        ("n_structure_double_value", "1 2"),
        ("n_structure_double_string", "\"a\"\"b\""),
        ("n_structure_end_array", "]"),
        ("n_structure_null_byte_outside_string", "[\x00]"),
        ("n_structure_number_with_trailing_garbage", "2@"),
        ("n_structure_object_followed_by_closing_object", "{}}"),
        ("n_structure_object_unclosed_no_value", "{\"\": "),
        ("n_structure_object_with_comment", "{\"a\":/*comment*/\"b\"}"),
        ("n_structure_object_with_trailing_garbage", "{\"a\": true} \"x\""),
        ("n_structure_open_array_apostrophe", "['"),
        ("n_structure_open_array_comma", "[,"),
        ("n_structure_open_array_open_object", "[{\"a\":"),
        ("n_structure_open_array_open_string", "[\"a"),
        ("n_structure_open_array_string", "[\"a\""),
        ("n_structure_open_object", "{"),
        ("n_structure_open_object_close_array", "{]"),
        ("n_structure_open_object_comma", "{,"),
        ("n_structure_open_object_open_array", "{["),
        ("n_structure_open_object_open_string", "{\"a"),
        ("n_structure_open_object_string_with_apostrophes", "{'a'"),
        ("n_structure_open_open", "[\"\\{[\"\\{[\"\\{[\"\\{"),
        ("n_structure_single_star", "*"),
        ("n_structure_trailing_hash", "{\"a\":\"b\"}#{\"}"),
        ("n_structure_whitespace_U_2060_word_joiner", "[\u{2060}]"),
        ("n_structure_whitespace_formfeed", "[\x0c]"),
        ("n_comment_line", "// comment\n1"),
        ("n_comment_block", "/* comment */ 1"),
        ("n_comment_hash", "# comment\n1"),
        ("n_literal_undefined", "undefined"),
        ("n_literal_true_trailing_digit", "true1"),
        ("n_literal_false_trailing_zero", "false0"),
        ("n_literal_null_trailing_letter", "nulla"),
    ];

    for &(name, input) in n_cases {
        assert!(
            serde_json::from_str::<serde_json::Value>(input).is_err(),
            "test bug: serde_json accepted n_ case {name}"
        );
        let rc = as_i32(&p.call(
            "check_str",
            &[Value::Str(input.into()), Value::I32(128), Value::I32(0)],
        ));
        assert_eq!(
            rc,
            0,
            "n_ case `{name}` ({input:?}) was NOT cleanly rejected (or parity failed): rc={rc} err={} out={}",
            read_g_err(&mut p),
            read_g_out(&mut p)
        );
    }

    // All 32 unescaped ASCII control chars 0x00..=0x1f inside strings (both fast path and post-escape slow path)
    for b in 0u8..=0x1fu8 {
        let fast = format!("\"{}\"", b as char);
        let slow = format!("\"\\n{}\"", b as char);
        for input in [&fast, &slow] {
            let rc = as_i32(&p.call(
                "check_str",
                &[Value::Str(input.clone()), Value::I32(128), Value::I32(0)],
            ));
            assert_eq!(rc, 0, "control char 0x{b:02x} not rejected in {input:?}");
            let err = read_g_err(&mut p);
            assert!(
                err.starts_with("UnescapedControlChar@"),
                "expected UnescapedControlChar for 0x{b:02x}, got {err}"
            );
        }
    }

    // i_ cases (implementation-defined in JSONTestSuite; pinned to our documented strict rules)
    let i_reject: &[(&str, &str, &str)] = &[
        ("i_string_UTF_16_lone_high_surrogate", "[\"\\uD800\"]", "InvalidSurrogate@"),
        ("i_string_UTF_16_lone_high_max", "[\"\\uDBFF\"]", "InvalidSurrogate@"),
        ("i_string_UTF_16_lone_low_min", "[\"\\uDC00\"]", "InvalidSurrogate@"),
        ("i_string_UTF_16_lone_low_max", "[\"\\uDFFF\"]", "InvalidSurrogate@"),
        ("i_string_inverted_surrogates", "[\"\\uDd1e\\uD834\"]", "InvalidSurrogate@"),
        ("i_string_lone_second_surrogate", "[\"\\uDFAA\"]", "InvalidSurrogate@"),
        ("i_string_high_then_bmp", "[\"\\uD800\\u0041\"]", "InvalidSurrogate@"),
        ("i_string_high_then_high", "[\"\\uD800\\uD800\"]", "InvalidSurrogate@"),
        ("i_string_high_then_newline_esc", "[\"\\uD800\\n\"]", "InvalidSurrogate@"),
        ("i_string_high_then_char", "[\"\\uD800a\"]", "InvalidSurrogate@"),
        ("i_string_high_at_eof", "\"\\uD800", "InvalidSurrogate@"),
        ("i_string_high_then_backslash_eof", "\"\\uD800\\", "UnexpectedEof@"),
        ("i_number_huge_exp", "[0.4e006699999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999969999999006]", "NumberOverflow@"),
        ("i_number_neg_int_huge_exp", "[-1e+9999]", "NumberOverflow@"),
        ("i_number_pos_double_huge_exp", "[1.5e+9999]", "NumberOverflow@"),
        ("i_number_real_pos_overflow", "[123123e100000]", "NumberOverflow@"),
        ("i_number_too_big_neg_int", "[-123123123123123123123123123123]", "OK_FLOAT"),
        ("i_number_too_big_pos_int", "[100000000000000000000]", "OK_FLOAT"),
        ("i_number_very_big_negative_int", "[-237462374673276894279832749832423479823246327846]", "OK_FLOAT"),
        ("i_number_real_neg_overflow", "[-123123e100000]", "NumberOverflow@"),
        ("i_number_f64_max_plus_half_ulp_plus", "1.7976931348623158079372897140531e308", "NumberOverflow@"),
        ("i_number_310_digits", &format!("1{}", "0".repeat(310)), "NumberOverflow@"),
    ];
    for &(name, input, expect_prefix) in i_reject {
        let rc = as_i32(&p.call(
            "check_str",
            &[Value::Str(input.into()), Value::I32(128), Value::I32(0)],
        ));
        if expect_prefix == "OK_FLOAT" {
            assert_eq!(rc, 1, "i_ case `{name}` should promote to f64, got err={}", read_g_err(&mut p));
        } else {
            assert_eq!(rc, 0, "i_ case `{name}` should be rejected, got rc={rc} out={}", read_g_out(&mut p));
            let err = read_g_err(&mut p);
            assert!(
                err.starts_with(expect_prefix),
                "i_ case `{name}` expected `{expect_prefix}`, got `{err}`"
            );
        }
    }

    p.finish();
}

// =============================================================================
// 2. Invalid UTF-8 & BOM in parseBytes vs Rust std::str::from_utf8().valid_up_to()
// =============================================================================

#[test]
fn ba_parse_bytes_utf8_and_bom_offsets() {
    let mut p = prog_big(JSON_HARNESS);

    let invalid_utf8_cases: &[(&str, &[u8])] = &[
        ("lone_cont_80", &[b'"', 0x80, b'"']),
        ("lone_cont_bf", &[b'"', 0xbf, b'"']),
        ("overlong_2_c0_af", &[b'"', 0xc0, 0xaf, b'"']),
        ("overlong_2_c1_bf", &[b'"', 0xc1, 0xbf, b'"']),
        ("overlong_3_e0_80_af", &[b'"', 0xe0, 0x80, 0xaf, b'"']),
        ("overlong_3_e0_9f_bf", &[b'"', 0xe0, 0x9f, 0xbf, b'"']),
        ("overlong_4_f0_80_80_af", &[b'"', 0xf0, 0x80, 0x80, 0xaf, b'"']),
        ("overlong_4_f0_8f_bf_bf", &[b'"', 0xf0, 0x8f, 0xbf, 0xbf, b'"']),
        ("surrogate_ed_a0_80", &[b'"', 0xed, 0xa0, 0x80, b'"']),
        ("surrogate_ed_bf_bf", &[b'"', 0xed, 0xbf, 0xbf, b'"']),
        ("above_10ffff_f4_90", &[b'"', 0xf4, 0x90, 0x80, 0x80, b'"']),
        ("bad_lead_f5", &[b'"', 0xf5, 0x80, 0x80, 0x80, b'"']),
        ("bad_lead_fe", &[b'"', 0xfe, b'"']),
        ("bad_lead_ff", &[b'"', 0xff, b'"']),
        ("utf16_le_bom", &[0xff, 0xfe, b'1', 0x00]),
        ("utf16_be_bom", &[0xfe, 0xff, 0x00, b'1']),
        ("trunc_2_eof", &[b'"', 0xc2]),
        ("trunc_3_eof_1", &[b'"', 0xe2]),
        ("trunc_3_eof_2", &[b'"', 0xe2, 0x82]),
        ("trunc_4_eof_1", &[b'"', 0xf0]),
        ("trunc_4_eof_2", &[b'"', 0xf0, 0x9f]),
        ("trunc_4_eof_3", &[b'"', 0xf0, 0x9f, 0x98]),
        // Bad continuation bytes mid-input: valid_up_to() is start of the broken sequence!
        ("bad_cont_2_ascii", &[b'"', 0xc2, b'A', b'"']),
        ("bad_cont_2_nl", &[b'"', 0xc2, b'\n', b'"']),
        ("bad_cont_3_b1", &[b'"', 0xe2, b'A', 0x82, b'"']),
        ("bad_cont_3_b2", &[b'"', 0xe2, 0x82, b'A', b'"']),
        ("bad_cont_4_b1", &[b'"', 0xf0, b'A', 0x98, 0x80, b'"']),
        ("bad_cont_4_b2", &[b'"', 0xf0, 0x9f, b'A', 0x80, b'"']),
        ("bad_cont_4_b3", &[b'"', 0xf0, 0x9f, 0x98, b'A', b'"']),
        // Multi-line + multi-byte valid prefix before invalid sequence
        ("multiline_prefix_bad_cont", &[b'[', b'\n', b'"', 0xc4, 0x85, 0xe2, 0x82, b'X', b'"', b']']),
    ];

    for &(name, raw) in invalid_utf8_cases {
        let rust_err = std::str::from_utf8(raw).expect_err("case must be invalid UTF-8");
        let valid_up_to = rust_err.valid_up_to();
        // Compute expected 1-based (line, col) at valid_up_to over the valid UTF-8 prefix
        let prefix = &raw[..valid_up_to];
        let prefix_str = std::str::from_utf8(prefix).expect("valid_up_to prefix is valid UTF-8");
        let mut exp_line = 1usize;
        let mut exp_col = 1usize;
        for ch in prefix_str.chars() {
            if ch == '\n' {
                exp_line += 1;
                exp_col = 1;
            } else {
                exp_col += 1;
            }
        }
        let expected = format!("InvalidUtf8@{valid_up_to}:{exp_line}:{exp_col}");

        push_bytes(&mut p, raw);
        let rc = as_i32(&p.call("check_bytes", &[Value::I32(128), Value::I32(0)]));
        assert_eq!(rc, 0, "parseBytes must reject invalid UTF-8 case `{name}`");
        let got = read_g_err(&mut p);
        assert_eq!(
            got, expected,
            "parseBytes UTF-8 error position mismatch for `{name}` (bytes={raw:?})"
        );
    }

    // UTF-8 BOM is valid UTF-8, so parseBytes decodes it and rejects U+FEFF as UnexpectedToken@0:1:1
    push_bytes(&mut p, &[0xef, 0xbb, 0xbf, b'1']);
    assert_eq!(as_i32(&p.call("check_bytes", &[Value::I32(128), Value::I32(0)])), 0);
    assert_eq!(read_g_err(&mut p), "UnexpectedToken@0:1:1");

    // InvalidOptions must be checked BEFORE UTF-8 validation in parseBytes (parity with parse)
    push_bytes(&mut p, &[0x80]);
    assert_eq!(as_i32(&p.call("check_bytes", &[Value::I32(-1), Value::I32(0)])), 0);
    assert_eq!(read_g_err(&mut p), "InvalidOptions@0:1:1");

    p.finish();
}

// =============================================================================
// 3. Numbers: i64 bounds, 2^53, bit-exact f64::from_str, shortest stringify & round-trip
// =============================================================================

#[test]
fn ba_numbers_bit_exact_and_shortest_roundtrip() {
    let mut p = prog_big(JSON_HARNESS);

    // Hard IEEE-754 decimal-to-binary64 rounding & boundary cases compared bit-for-bit against Rust f64::from_str
    let long_zero_frac_1 = format!("0.{}1e5001", "0".repeat(5000));
    let long_zero_frac_20 = format!("0.{}123456789012345678901e5001", "0".repeat(5000));
    let long_int_zeros = format!("1{}e-5000", "0".repeat(5000));
    let long_int_20 = format!("123456789012345678901{}e-1020", "0".repeat(1000));
    let sticky_769_tie = format!("9007199254740992.5{}1", "0".repeat(800));
    let exact_769_tie = format!("9007199254740992.5{}", "0".repeat(800));
    let long_nines = format!("0.{}", "9".repeat(2000));
    // Exact halfway 2^-1075 (767 significant digits after leading zeros) vs +1 at digit 768
    let half_subnormal_below = "2.4703282292062327208828439643411e-324";
    let half_subnormal_above = "2.4703282292062327208828439643412e-324";
    let three_half_subnormal_below = "7.4109846876186981626485318930233e-324";
    let three_half_subnormal_above = "7.4109846876186981626485318930234e-324";

    let float_stress: Vec<&str> = vec![
        "-0",
        "0.0",
        "-0.0",
        "0e0",
        "-0e0",
        "0e999999999",
        "-0e999999999",
        "9223372036854775808",
        "-9223372036854775809",
        "18446744073709551615",
        "18446744073709551616",
        "9007199254740991.0",
        "9007199254740992.0",
        "9007199254740992.5",
        "9007199254740993.5",
        "9007199254740992.5000000000000000000000000001",
        "18014398509481984.5",
        "36028797018963968.5",
        "9007199254740991e22",
        "9007199254740991e-22",
        "9007199254740992e22",
        "9007199254740991e23",
        "9007199254740991e-23",
        // Classic Clinger / Gay / Lemire hard-to-round floats
        "36893488147419103229e-20",
        "1e23",
        "2.5111579415801725e-20",
        "7.3177701707893310e+15",
        "8.999999999999999e+22",
        "1.448997445238699",
        "0.00000000000000000001234567890123456789",
        "2.2250738585072011e-308",
        "2.2250738585072012e-308",
        "2.2250738585072013e-308",
        "2.2250738585072014e-308",
        "1.7976931348623157e308",
        "1.7976931348623158e308",
        "1.797693134862315807937289714053e308",
        "-1.797693134862315807937289714053e308",
        half_subnormal_below,
        half_subnormal_above,
        three_half_subnormal_below,
        three_half_subnormal_above,
        "5e-324",
        "-5e-324",
        "1e-324",
        "-1e-324",
        "1e-325",
        "-1e-325",
        "1e-10000",
        "-1e-10000",
        "1000000000000000001e-342",
        "2470328229206232721e-342",
        "4940656458412465442e-342",
        &long_zero_frac_1,
        &long_zero_frac_20,
        &long_int_zeros,
        &long_int_20,
        &sticky_769_tie,
        &exact_769_tie,
        &long_nines,
    ];

    for &tok in &float_stress {
        let want_f: f64 = tok.parse().unwrap_or_else(|e| panic!("rust parse failed on {tok}: {e}"));
        assert!(want_f.is_finite(), "stress case {tok} must be finite");
        let (kind, got_bits) = if tok.len() <= 3000 {
            let k = as_i32(&p.call("num_kind", &[Value::Str(tok.into())]));
            let b = if k == 2 {
                as_u64(&p.call("num_float_bits", &[Value::Str(tok.into())]))
            } else {
                0
            };
            (k, b)
        } else {
            push_bytes(&mut p, tok.as_bytes());
            let k = as_i32(&p.call("num_kind_bytes", &[]));
            let b = if k == 2 {
                as_u64(&p.call("num_float_bits_bytes", &[]))
            } else {
                0
            };
            (k, b)
        };
        assert_eq!(
            kind,
            2,
            "expected float variant for `{tok}` (len={}), got kind={kind} err={}",
            tok.len(),
            read_g_err(&mut p)
        );
        assert_eq!(
            got_bits,
            want_f.to_bits(),
            "f64 bit mismatch for `{tok}`: got={} ({got_bits:#018x}), want={} ({:#018x})",
            f64::from_bits(got_bits),
            want_f,
            want_f.to_bits()
        );
    }

    // Exact i64 boundary cases (including 2^53 +/- 1 and i64::MIN / i64::MAX)
    let int_cases: &[(&str, i64)] = &[
        ("0", 0),
        ("1", 1),
        ("-1", -1),
        ("9007199254740991", (1i64 << 53) - 1),
        ("9007199254740992", 1i64 << 53),
        ("9007199254740993", (1i64 << 53) + 1),
        ("-9007199254740993", -((1i64 << 53) + 1)),
        ("9223372036854775807", i64::MAX),
        ("-9223372036854775808", i64::MIN),
    ];
    for &(tok, want) in int_cases {
        let kind = as_i32(&p.call("num_kind", &[Value::Str(tok.into())]));
        assert_eq!(kind, 1, "expected int variant for `{tok}`");
        let got = as_i64(&p.call("num_int", &[Value::Str(tok.into())]));
        assert_eq!(got, want, "i64 mismatch for `{tok}`");
    }

    // Shortest stringify representation & bit-exact round-trip parse(stringify(jFloat(x))) == x
    let mut rng = TRng(fuzz_seed::seed("ba_json_float_rt", 0xBA01_F640_0000_0001));
    let mut bit_cases: Vec<u64> = vec![
        0.0f64.to_bits(),
        (-0.0f64).to_bits(),
        1.0f64.to_bits(),
        (-1.0f64).to_bits(),
        0.1f64.to_bits(),
        0.2f64.to_bits(),
        (0.1f64 + 0.2f64).to_bits(),
        1e-4f64.to_bits(),
        1e-5f64.to_bits(),
        1e15f64.to_bits(),
        1e16f64.to_bits(),
        1e20f64.to_bits(),
        ((1u64 << 53) as f64).to_bits(),
        (((1u64 << 53) - 1) as f64).to_bits(),
        f64::MIN_POSITIVE.to_bits(),
        (-f64::MIN_POSITIVE).to_bits(),
        f64::MAX.to_bits(),
        (-f64::MAX).to_bits(),
        1u64,                      // +5e-324 (min positive subnormal)
        0x8000_0000_0000_0001u64,  // -5e-324
        0x000f_ffff_ffff_ffffu64,  // max subnormal
        0x800f_ffff_ffff_ffffu64,  // -max subnormal
    ];
    for _ in 0..600 {
        let mut b = rng.next();
        if ((b >> 52) & 0x7ff) == 0x7ff {
            b &= !(1u64 << 52);
            b -= 1u64 << 52;
        }
        bit_cases.push(b);
    }

    for bits in bit_cases {
        let x = f64::from_bits(bits);
        assert!(x.is_finite());
        let got_bits = as_u64(&p.call("float_roundtrip_bits", &[Value::I64(bits as i64)]));
        let emitted = read_g_out(&mut p);
        assert_eq!(
            got_bits,
            bits,
            "float round-trip bit mismatch for {x:?} ({bits:#018x}): emitted `{emitted}`, got {} ({got_bits:#018x})",
            f64::from_bits(got_bits)
        );
        // Check shortest representation against Rust `{x:?}` (same Dragonbox/Grisu shortest digits)
        let rust_dbg = format!("{x:?}");
        assert_eq!(
            emitted, rust_dbg,
            "stringify(jFloat({x:?})) not shortest/canonical: got `{emitted}`, rust `{rust_dbg}`"
        );
    }

    p.finish();
}

// =============================================================================
// 4. Depth limits & stack safety at 100,000 `[[[[` (default and raised limit)
// =============================================================================

#[test]
fn ba_depth_100k_no_stack_overflow() {
    let mut p = prog_big(JSON_HARNESS);

    // 4a. 100,000 '[' with default maxDepth=128: fails fast at offset 128, small fuel
    p.call("bytes_clear", &[]);
    p.call("bytes_push_repeat", &[Value::I32(i32::from(b'[')), Value::I32(100_000)]);
    let rc = as_i32(&p.call("check_bytes", &[Value::I32(128), Value::I32(0)]));
    assert_eq!(rc, 0, "100k '[' must fail at default maxDepth=128");
    assert_eq!(read_g_err(&mut p), "DepthExceeded@128:1:129");

    // 4b. 100,000 nested '[' + '1' + 100,000 ']' with raised limit (maxDepth=200_000):
    // validate must accept without stack overflow!
    let val_src = r#"
import { Log } from "host:log";
import { DuplicateKeys, parse, parseBytes, validate, stringify } from "std/json";

@host export function run_validate_100k(): i32 {
  const b: u8[] = [];
  let i: i32 = 0;
  while (i < 100000) { b.push(91u8); i = i +% 1; }
  b.push(49u8);
  i = 0;
  while (i < 100000) { b.push(93u8); i = i +% 1; }
  const r = parseBytes(b, { maxDepth: 200000, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 65536 });
  switch (r.kind) {
    case "ok": {
      const s = stringify(r.value);
      const v = validate(s, { maxDepth: 200000, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 65536 });
      return v === null ? s.byteLength : -2;
    }
    case "err":
      return -1;
  }
}

export function main(log: Log): void {
  log.write(2, "ok");
}
"#;
    let mut p2 = Prog::from_wasm_limits(
        common::compile(val_src),
        Limits {
            fuel_per_call: 2_000_000_000,
            max_memory_pages: 2048, // 128 MiB for 100k DOM nodes
            ..Limits::default()
        },
    );
    let len = as_i32(&p2.call("run_validate_100k", &[]));
    assert_eq!(len, 200_001, "100,000-deep parse+stringify+validate+drop must succeed without stack overflow");
    p2.finish();

    p.finish();
}

// =============================================================================
// 5. Duplicate keys, key ordering stability, error positions, stringify escaping
// =============================================================================

#[test]
fn ba_duplicates_key_order_positions_and_escaping() {
    let mut p = prog_big(JSON_HARNESS);

    // Duplicate key policies including escape equivalence (`\u0061` == `a`, `\uD83D\uDE00` == `😀`)
    let dup_esc = r#"{"\u0061":1,"b":2,"a":3,"\uD83D\uDE00":10,"😀":20}"#;
    assert_eq!(as_i32(&p.call("check_str", &[Value::Str(dup_esc.into()), Value::I32(128), Value::I32(0)])), 1);
    assert_eq!(read_g_out(&mut p), "{\"a\":3,\"b\":2,\"😀\":20}");

    assert_eq!(as_i32(&p.call("check_str", &[Value::Str(dup_esc.into()), Value::I32(128), Value::I32(1)])), 1);
    assert_eq!(read_g_out(&mut p), "{\"a\":1,\"b\":2,\"😀\":10}");

    assert_eq!(as_i32(&p.call("check_str", &[Value::Str(dup_esc.into()), Value::I32(128), Value::I32(2)])), 0);
    let dup_pos = dup_esc.find("\"a\"").unwrap();
    assert_eq!(read_g_err(&mut p), format!("DuplicateKey@{dup_pos}:1:{}", dup_pos + 1));

    // FirstWins MUST still reject invalid syntax inside the ignored duplicate value!
    let dup_bad = r#"{"a":1,"a":BAD}"#;
    assert_eq!(as_i32(&p.call("check_str", &[Value::Str(dup_bad.into()), Value::I32(128), Value::I32(1)])), 0);
    assert_eq!(read_g_err(&mut p), "UnexpectedToken@11:1:12");

    // DuplicateKeys.Error must NOT leak keys across sibling or nested objects
    let nested_ok = r#"{"a":{"a":1,"b":{"a":2}},"b":{"a":3}}"#;
    assert_eq!(as_i32(&p.call("check_str", &[Value::Str(nested_ok.into()), Value::I32(128), Value::I32(2)])), 1);
    assert_eq!(read_g_out(&mut p), nested_ok);

    // Key ordering stability across 200 pseudo-random keys
    let mut rng = TRng(0x1234_5678);
    let mut expected_obj = String::from("{");
    let mut keys: Vec<String> = (0..200).map(|i| format!("k_{:03}_{:x}", i, rng.next() & 0xffff)).collect();
    for i in (1..keys.len()).rev() {
        let j = rng.below(i + 1);
        keys.swap(i, j);
    }
    for (idx, k) in keys.iter().enumerate() {
        if idx > 0 {
            expected_obj.push(',');
        }
        expected_obj.push('"');
        expected_obj.push_str(k);
        expected_obj.push_str("\":");
        expected_obj.push_str(&idx.to_string());
    }
    expected_obj.push('}');
    assert_eq!(as_i32(&p.call("check_str", &[Value::Str(expected_obj.clone()), Value::I32(128), Value::I32(2)])), 1);
    assert_eq!(read_g_out(&mut p), expected_obj, "object key insertion order must be preserved");

    // Error positions across \n, \r\n, and 2/3/4-byte UTF-8 characters
    let pos_cases: &[(&str, &str)] = &[
        ("{\n  \"ą中😀\": @}", "UnexpectedToken@17:2:10"),
        ("{\r\n  \"a\": 1,\r\n  \"b\": 01\r\n}", "InvalidNumber@22:3:9"),
        ("[\n  1,\n  \"abc\\z\"\n]", "InvalidEscape@13:3:7"),
        ("[\n  1,\n  \"abc\x07\"\n]", "UnescapedControlChar@13:3:7"),
        ("[\n  \"\\uD800\"\n]", "InvalidSurrogate@5:2:4"),
        ("[\n  1\n] 2", "TrailingData@8:3:3"),
        ("[\n  1e500\n]", "NumberOverflow@4:2:3"),
        ("{\n  \"a\": 1,\n  \"a\": 2\n}", "DuplicateKey@14:3:3"),
    ];
    for &(input, expect) in pos_cases {
        let rc = as_i32(&p.call("check_str", &[Value::Str(input.into()), Value::I32(128), Value::I32(2)]));
        assert_eq!(rc, 0, "expected error for {input:?}");
        assert_eq!(read_g_err(&mut p), expect, "error position mismatch for {input:?}");
    }

    // Unicode \uXXXX & surrogate-pair boundary decoding byte-for-byte vs serde_json
    let u_cases = [
        "\"\\u0000\"",
        "\"\\u001f\"",
        "\"\\u0020\"",
        "\"\\u007f\"",
        "\"\\u0080\"",
        "\"\\u07ff\"",
        "\"\\u0800\"",
        "\"\\ud7ff\"",
        "\"\\ue000\"",
        "\"\\ufffd\"",
        "\"\\uffff\"",
        "\"\\uD800\\uDC00\"",
        "\"\\uD800\\uDFFF\"",
        "\"\\uDBFF\\uDC00\"",
        "\"\\uDBFF\\uDFFF\"",
    ];
    for u in u_cases {
        let want: String = serde_json::from_str(u).unwrap();
        let len = as_i32(&p.call("parse_json_string", &[Value::Str(u.into())]));
        assert_eq!(len, want.len() as i32, "byte length mismatch for {u}");
        assert_eq!(read_g_out(&mut p), want, "decoded UTF-8 mismatch for {u}");
    }

    // maxDepth boundary checks (0, 1, 2 with siblings, i32::MAX)
    assert_eq!(as_i32(&p.call("check_str", &[Value::Str("42".into()), Value::I32(0), Value::I32(0)])), 1);
    assert_eq!(as_i32(&p.call("check_str", &[Value::Str("{}".into()), Value::I32(0), Value::I32(0)])), 0);
    assert_eq!(read_g_err(&mut p), "DepthExceeded@0:1:1");
    assert_eq!(as_i32(&p.call("check_str", &[Value::Str("[1,2]".into()), Value::I32(1), Value::I32(0)])), 1);
    assert_eq!(as_i32(&p.call("check_str", &[Value::Str("[[]]".into()), Value::I32(1), Value::I32(0)])), 0);
    assert_eq!(read_g_err(&mut p), "DepthExceeded@1:1:2");
    assert_eq!(as_i32(&p.call("check_str", &[Value::Str("[[],[]]".into()), Value::I32(2), Value::I32(0)])), 1);
    assert_eq!(as_i32(&p.call("check_str", &[Value::Str("{\"a\":{\"b\":1},\"c\":{\"d\":2}}".into()), Value::I32(2), Value::I32(0)])), 1);
    assert_eq!(as_i32(&p.call("check_str", &[Value::Str("[[[1]]]".into()), Value::I32(i32::MAX), Value::I32(0)])), 1);

    // Stringify escaping: every ASCII byte 0x00..=0x7F matches serde_json byte-for-byte
    for b in 0u8..=0x7fu8 {
        let s = String::from(b as char);
        let n = as_i32(&p.call("string_escape_roundtrip", &[Value::Str(s.clone())]));
        assert_eq!(n, 1, "escape round-trip failed for ASCII 0x{b:02x}");
        let got = read_g_out(&mut p);
        let want = serde_json::to_string(&s).unwrap();
        assert_eq!(got, want, "escape mismatch vs serde_json for byte 0x{b:02x}");
    }

    // Stringify escaping: U+0000 interior NUL, U+2028, U+2029, non-ASCII UTF-8
    let special_strings = [
        "a\0b\0c",
        "line\u{2028}sep\u{2029}para",
        "zażółć gęślą jaźń 日本語 😀𝄞",
        "\"\\/\x08\x0c\n\r\t\x00\x1f\x7f",
    ];
    for s in special_strings {
        let n = as_i32(&p.call("string_escape_roundtrip", &[Value::Str(s.into())]));
        assert_eq!(n, s.len() as i32, "round-trip byte length mismatch for {s:?}");
        let got = read_g_out(&mut p);
        let want = serde_json::to_string(s).unwrap();
        assert_eq!(got, want, "stringify escape mismatch vs serde_json for {s:?}");
    }

    // Embedded NUL in object key round-trip
    let nul_obj = "{\"a\\u0000b\":1,\"a\\u0000c\":2}";
    assert_eq!(as_i32(&p.call("check_str", &[Value::Str(nul_obj.into()), Value::I32(128), Value::I32(2)])), 1);
    assert_eq!(read_g_out(&mut p), nul_obj);

    p.finish();
}

// =============================================================================
// 6. Seeded differential fuzzing against serde_json (fuzz_seed)
// =============================================================================

fn serde_canonical(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "null".to_string(),
        serde_json::Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else {
                let f = n.as_f64().unwrap();
                let mut s = format!("{f:?}");
                if !s.contains('.') && !s.contains('e') && !s.contains('E') {
                    s.push_str(".0");
                }
                s
            }
        }
        serde_json::Value::String(s) => serde_json::to_string(s).unwrap(),
        serde_json::Value::Array(items) => {
            let mut out = String::from("[");
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_canonical(item));
            }
            out.push(']');
            out
        }
        serde_json::Value::Object(map) => {
            let mut out = String::from("{");
            for (i, (k, val)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap());
                out.push(':');
                out.push_str(&serde_canonical(val));
            }
            out.push('}');
            out
        }
    }
}

fn gen_fuzz_json(rng: &mut TRng, depth: usize) -> String {
    let ws = ["", " ", "\n", "\t", "\r\n", " \t"];
    let w = |rng: &mut TRng| ws[rng.below(ws.len())];
    let choice = if depth >= 4 { rng.below(5) } else { rng.below(7) };
    match choice {
        0 => format!("{}null{}", w(rng), w(rng)),
        1 => format!("{}{}{}", w(rng), if rng.next() & 1 == 0 { "true" } else { "false" }, w(rng)),
        2 => {
            let v: i64 = match rng.below(6) {
                0 => 0,
                1 => i64::MAX,
                2 => i64::MIN,
                3 => (1i64 << 53) + 1,
                _ => (rng.next() as i64) >> ((rng.next() % 56) as u32),
            };
            format!("{}{v}{}", w(rng), w(rng))
        }
        3 => {
            let f = match rng.below(5) {
                0 => "-0.0".to_string(),
                1 => "0.0".to_string(),
                2 => format!("{}.{}e{}", rng.next() % 999, rng.next() % 999_999, (rng.next() % 40) as i32 - 20),
                3 => {
                    let m = (rng.next() as f64 / u64::MAX as f64) * 2000.0 - 1000.0;
                    format!("{m:?}")
                }
                _ => format!("1.{}e-5", rng.next() % 1_000_000),
            };
            format!("{}{f}{}", w(rng), w(rng))
        }
        4 => {
            let pool = [
                "\"\"",
                "\"plain\"",
                "\"a\\u0000b\"",
                "\"esc\\\"\\\\\\/\\b\\f\\n\\r\\t\"",
                "\"\\uD83D\\uDE00\"",
                "\"zażółć\\u2028\\u2029😀\"",
                "\"\\u007f\x7f\"",
                "\"k1\"",
                "\"k2\"",
            ];
            format!("{}{}{}", w(rng), pool[rng.below(pool.len())], w(rng))
        }
        5 => {
            let len = rng.below(6);
            let mut s = format!("{}[{}", w(rng), w(rng));
            for i in 0..len {
                if i > 0 {
                    s.push(',');
                }
                s.push_str(&gen_fuzz_json(rng, depth + 1));
            }
            s.push(']');
            s.push_str(w(rng));
            s
        }
        _ => {
            let len = rng.below(6);
            let keys = ["\"a\"", "\"b\"", "\"\\u0061\"", "\"k\\u0000\"", "\"ą\"", "\"😀\""];
            let mut s = format!("{}{{{}", w(rng), w(rng));
            for i in 0..len {
                if i > 0 {
                    s.push(',');
                }
                s.push_str(w(rng));
                s.push_str(keys[rng.below(keys.len())]);
                s.push_str(w(rng));
                s.push(':');
                s.push_str(&gen_fuzz_json(rng, depth + 1));
            }
            s.push('}');
            s.push_str(w(rng));
            s
        }
    }
}

#[test]
fn ba_seeded_differential_fuzz_vs_serde_json() {
    let mut rng = TRng(fuzz_seed::seed("ba_json_diff_serde", 0xBA02_5EED_0000_0001));
    let mut p = prog_big(JSON_HARNESS);

    // 400 valid structured docs + 300 mutated/hostile docs
    for idx in 0..400 {
        let doc = gen_fuzz_json(&mut rng, 0);
        let sj: serde_json::Value =
            serde_json::from_str(&doc).unwrap_or_else(|e| panic!("gen_fuzz_json invalid ({idx}): {e}: {doc:?}"));
        let rc = as_i32(&p.call("check_str", &[Value::Str(doc.clone()), Value::I32(128), Value::I32(0)]));
        assert_eq!(rc, 1, "diff fuzz valid doc #{idx} failed: err={} doc={doc:?}", read_g_err(&mut p));
        let out = read_g_out(&mut p);
        let got_sj: serde_json::Value =
            serde_json::from_str(&out).unwrap_or_else(|e| panic!("stringify produced invalid JSON ({idx}): {e}: {out:?}"));
        assert_eq!(
            serde_canonical(&got_sj),
            serde_canonical(&sj),
            "value mismatch on fuzz doc #{idx}: in={doc:?} out={out:?}"
        );

        // Idempotence: parse(stringify(v)) produces identical stringify output
        let rc2 = as_i32(&p.call("check_str", &[Value::Str(out.clone()), Value::I32(128), Value::I32(0)]));
        assert_eq!(rc2, 1, "re-parse failed on fuzz doc #{idx}: {out:?}");
        assert_eq!(read_g_out(&mut p), out, "stringify not idempotent on fuzz doc #{idx}");

        // Pretty-print (indent=2) round-trip and structural parity
        if idx < 100 {
            let rcp = as_i32(&p.call("stringify_pretty_str", &[Value::Str(doc.clone()), Value::I32(2)]));
            assert_eq!(rcp, 1, "pretty stringify failed on fuzz doc #{idx}");
            let pretty = read_g_out(&mut p);
            let pretty_sj: serde_json::Value = serde_json::from_str(&pretty)
                .unwrap_or_else(|e| panic!("pretty stringify produced invalid JSON (#{idx}): {e}: {pretty:?}"));
            assert_eq!(
                serde_canonical(&pretty_sj),
                serde_canonical(&sj),
                "pretty stringify value mismatch on fuzz doc #{idx}"
            );
            // Re-parsing pretty output must produce identical compact stringify
            assert_eq!(
                as_i32(&p.call("check_str", &[Value::Str(pretty), Value::I32(128), Value::I32(0)])),
                1
            );
            assert_eq!(read_g_out(&mut p), out, "pretty->parse->stringify mismatch on fuzz doc #{idx}");
        }

        // Mutated / corrupted variant
        if idx < 300 && !doc.is_empty() {
            let mut bytes = doc.as_bytes().to_vec();
            let pos = rng.below(bytes.len());
            match rng.below(8) {
                0 => bytes.truncate(pos),
                1 => bytes[pos] = b',',
                2 => bytes[pos] = b':',
                3 => bytes[pos] = 0x0b,
                4 => bytes[pos] = b'\'',
                5 => bytes.insert(pos, b'"'),
                6 => bytes.push(b']'),
                _ => {
                    // Inject raw invalid UTF-8 and test parseBytes
                    bytes.insert(pos, 0xff);
                    push_bytes(&mut p, &bytes);
                    let rcb = as_i32(&p.call("check_bytes", &[Value::I32(128), Value::I32(0)]));
                    assert_eq!(rcb, 0, "invalid UTF-8 mutation #{idx} must fail");
                    continue;
                }
            }
            if let Ok(mut_s) = String::from_utf8(bytes) {
                let sj_res = serde_json::from_str::<serde_json::Value>(&mut_s);
                let rc_m = as_i32(&p.call("check_str", &[Value::Str(mut_s.clone()), Value::I32(128), Value::I32(0)]));
                assert!(
                    rc_m == 0 || rc_m == 1,
                    "parse/validate parity failed on mutated doc #{idx}: {} input={mut_s:?}",
                    read_g_err(&mut p)
                );
                match sj_res {
                    Err(_) => assert_eq!(rc_m, 0, "std/json accepted what serde_json rejected (#{idx}): {mut_s:?}"),
                    Ok(exp) => {
                        if rc_m == 1 {
                            let out_m = read_g_out(&mut p);
                            let got_m: serde_json::Value = serde_json::from_str(&out_m).unwrap();
                            assert_eq!(serde_canonical(&got_m), serde_canonical(&exp));
                        } else {
                            // Only allowed divergence: f64 overflow or lone surrogate
                            let err = read_g_err(&mut p);
                            assert!(
                                err.starts_with("NumberOverflow@") || err.starts_with("InvalidSurrogate@"),
                                "unexpected rejection on serde_json-valid input #{idx}: {err} input={mut_s:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    p.finish();
}

// =============================================================================
// 7. Huge strings, huge digit counts, fuel-per-byte linearity & cost profiling
// =============================================================================

/// REL70-05 (BAD ACTOR release 0.0.70): the nightly seed 48266217795 made the serde_json differential
/// fail on `26.344230e-17`. std/json was right: the token is 0x3CB2FBA71672DB94 (`2.634423e-16`, as
/// `str::parse::<f64>` says), while serde_json's default float parser gave the next f64 up
/// (`2.6344230000000003e-16`). The reference now uses `float_roundtrip`; this test pins the value and
/// checks that the reference agrees with `str::parse` on the generator's own float shapes.
#[test]
fn rel70_05_json_reference_floats_are_correctly_rounded() {
    let mut p = prog_big(JSON_HARNESS);
    for tok in ["26.344230e-17", "2.634423e-16", "2.6344230000000003e-16"] {
        let want: f64 = tok.parse().unwrap();
        let got = as_u64(&p.call("num_float_bits", &[Value::Str(tok.into())]));
        assert_eq!(got, want.to_bits(), "std/json parse of {tok}");
        let sj: f64 = serde_json::from_str(tok).unwrap();
        assert_eq!(sj.to_bits(), want.to_bits(), "serde_json reference of {tok}");
        let _ = as_u64(&p.call("float_roundtrip_bits", &[Value::I64(want.to_bits() as i64)]));
        assert_eq!(read_g_out(&mut p), format!("{want:?}"), "std/json stringify of {tok}");
    }
    assert_eq!("26.344230e-17".parse::<f64>().unwrap().to_bits(), 0x3CB2_FBA7_1672_DB94);
    // the float shapes of gen_fuzz_json: `M.Fe(+-E)` and `1.Fe-5`
    let mut rng = TRng(0x5EED_0000_0070_0005);
    for _ in 0..20_000 {
        let tok = if rng.next() & 1 == 0 {
            format!("{}.{}e{}", rng.next() % 999, rng.next() % 999_999, (rng.next() % 40) as i32 - 20)
        } else {
            format!("1.{}e-5", rng.next() % 1_000_000)
        };
        let want: f64 = tok.parse().unwrap();
        let sj: f64 = serde_json::from_str(&tok).unwrap();
        assert_eq!(sj.to_bits(), want.to_bits(), "serde_json reference is not correctly rounded on {tok}");
    }
}

#[test]
fn ba_fuel_linearity_and_cost_profile() {
    let src = r#"
import { Log } from "host:log";
import { byteAt, fromUtf8 } from "std/string";
import { DuplicateKeys, parse, validate, stringify } from "std/json";

function mkStr(bytes: u8[]): string {
  const r = fromUtf8(bytes);
  switch (r.kind) {
    case "ok": return r.value;
    case "err": return "";
  }
}

function pushAscii(buf: u8[], s: string): void {
  const n = s.byteLength;
  let i: i32 = 0;
  while (i < n) {
    buf.push(byteAt(s, i));
    i = i +% 1;
  }
}

// Kind 0: plain huge string ("aaa...a")
// Kind 1: escaped huge string ("a\n\"\\..." repeated)
// Kind 2: huge digit count (0.99999...)
// Kind 3: flat array of small integers ([0,1,2,...])
// Kind 4: flat array of Clinger floats ([1.25,-79.3831843,...])
// Kind 5: flat object with N keys ({"k0":0,"k1":1,...})
// Kind 6: array of small 4-key objects ([{"a":1,"b":"x","c":true,"d":null},...])
// Kind 7: deep nesting ([[[...1...]]])
function genPayload(kind: i32, n: i32): string {
  const buf: u8[] = [];
  if (kind === 0) {
    buf.push(34u8);
    let i: i32 = 0;
    while (i < n) { buf.push(97u8); i = i +% 1; }
    buf.push(34u8);
  } else if (kind === 1) {
    buf.push(34u8);
    let i: i32 = 0;
    while (i < n) { pushAscii(buf, "ab\\n\\\"\\\\"); i = i +% 1; }
    buf.push(34u8);
  } else if (kind === 2) {
    pushAscii(buf, "0.");
    let i: i32 = 0;
    while (i < n) { buf.push(57u8); i = i +% 1; }
  } else if (kind === 3) {
    buf.push(91u8);
    let i: i32 = 0;
    while (i < n) {
      if (i > 0) { buf.push(44u8); }
      pushAscii(buf, i.toString());
      i = i +% 1;
    }
    buf.push(93u8);
  } else if (kind === 4) {
    buf.push(91u8);
    let i: i32 = 0;
    while (i < n) {
      if (i > 0) { buf.push(44u8); }
      pushAscii(buf, "-79.3831843");
      i = i +% 1;
    }
    buf.push(93u8);
  } else if (kind === 5) {
    buf.push(123u8);
    let i: i32 = 0;
    while (i < n) {
      if (i > 0) { buf.push(44u8); }
      pushAscii(buf, "\"key_");
      pushAscii(buf, i.toString());
      pushAscii(buf, "\":");
      pushAscii(buf, i.toString());
      i = i +% 1;
    }
    buf.push(125u8);
  } else if (kind === 6) {
    buf.push(91u8);
    let i: i32 = 0;
    while (i < n) {
      if (i > 0) { buf.push(44u8); }
      pushAscii(buf, "{\"a\":1,\"b\":\"hello\",\"c\":true,\"d\":null}");
      i = i +% 1;
    }
    buf.push(93u8);
  } else {
    let i: i32 = 0;
    while (i < n) { buf.push(91u8); i = i +% 1; }
    buf.push(49u8);
    i = 0;
    while (i < n) { buf.push(93u8); i = i +% 1; }
  }
  return mkStr(buf);
}

@host export function bench_gen(kind: i32, n: i32): i32 {
  return genPayload(kind, n).byteLength;
}

@host export function bench_validate(kind: i32, n: i32): i32 {
  const s = genPayload(kind, n);
  const e = validate(s, { maxDepth: 20000, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 65536 });
  return e === null ? s.byteLength : -1;
}

@host export function bench_parse(kind: i32, n: i32): i32 {
  const s = genPayload(kind, n);
  const r = parse(s, { maxDepth: 20000, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 65536 });
  switch (r.kind) {
    case "ok": return s.byteLength;
    case "err": return -1;
  }
}

@host export function bench_parse_stringify(kind: i32, n: i32): i32 {
  const s = genPayload(kind, n);
  const r = parse(s, { maxDepth: 20000, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 65536 });
  switch (r.kind) {
    case "ok": return stringify(r.value).byteLength;
    case "err": return -1;
  }
}

export function main(log: Log): void {
  log.write(2, "ready");
}
"#;

    let mut p = prog_big(src);
    let suites: &[(&str, i32, [i32; 3])] = &[
        ("plain_str", 0, [4_000, 16_000, 64_000]),
        ("escaped_str", 1, [500, 2_000, 8_000]),
        ("huge_digits", 2, [4_000, 16_000, 64_000]),
        ("int_array", 3, [500, 2_000, 8_000]),
        ("float_array", 4, [500, 2_000, 8_000]),
        ("flat_object", 5, [200, 800, 3_200]),
        ("obj_array", 6, [100, 400, 1_600]),
        ("deep_array", 7, [500, 2_000, 8_000]),
    ];

    for &(name, kind, sizes) in suites {
        let mut fpb_val = Vec::new();
        let mut fpb_parse = Vec::new();
        let mut fpb_str = Vec::new();
        let mut bytes_vec = Vec::new();

        for &n in &sizes {
            let bytes = as_i32(&p.call("bench_gen", &[Value::I32(kind), Value::I32(n)]));
            let fg = p.rt.last_fuel_used();

            let bv = as_i32(&p.call("bench_validate", &[Value::I32(kind), Value::I32(n)]));
            assert_eq!(bv, bytes, "validate failed on {name} n={n}");
            let fv = p.rt.last_fuel_used().saturating_sub(fg);

            let bp = as_i32(&p.call("bench_parse", &[Value::I32(kind), Value::I32(n)]));
            assert_eq!(bp, bytes, "parse failed on {name} n={n}");
            let fp = p.rt.last_fuel_used().saturating_sub(fg);

            let os = as_i32(&p.call("bench_parse_stringify", &[Value::I32(kind), Value::I32(n)]));
            assert!(os > 0, "stringify failed on {name} n={n}");
            let fs = p.rt.last_fuel_used().saturating_sub(fg + fp);

            bytes_vec.push(bytes);
            fpb_val.push(fv as f64 / bytes as f64);
            fpb_parse.push(fp as f64 / bytes as f64);
            fpb_str.push(fs as f64 / os as f64);
        }

        eprintln!(
            "[BA-FUEL {name:11}] sizes={bytes_vec:?}B | val={:.1}/{:.1}/{:.1} | parse={:.1}/{:.1}/{:.1} | stringify={:.1}/{:.1}/{:.1} fuel/B",
            fpb_val[0], fpb_val[1], fpb_val[2],
            fpb_parse[0], fpb_parse[1], fpb_parse[2],
            fpb_str[0], fpb_str[1], fpb_str[2],
        );

        // Linearity check: 16x input size must not inflate fuel/B by >1.35x (excluding tiny startup noise on huge_digits)
        if name != "huge_digits" {
            assert!(
                fpb_val[2] <= fpb_val[0] * 1.35,
                "{name} validate non-linear: {:?}",
                fpb_val
            );
            assert!(
                fpb_parse[2] <= fpb_parse[0] * 1.35,
                "{name} parse non-linear: {:?}",
                fpb_parse
            );
            assert!(
                fpb_str[2] <= fpb_str[0] * 1.35,
                "{name} stringify non-linear: {:?}",
                fpb_str
            );
        } else {
            // huge_digits has fixed BigUint work (768 digits) + linear scan, so fuel/B strictly decreases or stays flat!
            assert!(
                fpb_parse[2] <= fpb_parse[0] * 1.10,
                "huge_digits parse non-linear: {:?}",
                fpb_parse
            );
        }
    }

    p.finish();
}

// =============================================================================
// 8. Exponent / digit-count arithmetic traps (finishing round, lead BAD ACTOR)
// =============================================================================

#[test]
fn ba_exponent_and_digit_count_never_trap_and_match_rust() {
    let mut p = prog_big(JSON_HARNESS);

    let big_digits = "9".repeat(400);
    let zeros400 = "0".repeat(400);
    let tokens: Vec<String> = vec![
        "1e99999999999999999999".into(),
        "1e-99999999999999999999".into(),
        "0e99999999999999999999".into(),
        "-0e99999999999999999999".into(),
        "0.0e-99999999999999999999".into(),
        "1E+2147483647".into(),
        "1e2147483648".into(),
        "1e-2147483648".into(),
        "1e4294967296".into(),
        "1e-4294967296".into(),
        "1e9999999999".into(),
        "1e-9999999999".into(),
        "1e999999999999999999999999999999999999999999".into(),
        "0.5e999999999999999999999999999999999999999999".into(),
        "123456789e-9223372036854775808".into(),
        "123456789e9223372036854775807".into(),
        "123456789e9223372036854775808".into(),
        format!("1{zeros400}e-400"),
        format!("0.{zeros400}1e401"),
        format!("0.{zeros400}1e99999999999999999999"),
        format!("{big_digits}e-400"),
        format!("{big_digits}e-399"),
        format!("{big_digits}e-390"),
        format!("0.{big_digits}e1"),
        format!("0.{big_digits}e309"),
        format!("0.{big_digits}e310"),
        format!("{big_digits}.{big_digits}e-799"),
        "1.7976931348623157e308".into(),
        "1.7976931348623158e308".into(),
        "1.797693134862315807e308".into(),
        "1.797693134862315808e308".into(),
        "2e308".into(),
        "9.999999999999999999e307".into(),
        "9.9999999999999999999e308".into(),
        "0.000000000000000000001e22".into(),
        "4.9e-324".into(),
        "2.4703282292062328e-324".into(),
        "1e-325".into(),
        "1e-324".into(),
        "-1e-400".into(),
        "-1e400".into(),
    ];
    for tok in &tokens {
        let want: f64 = tok.parse().expect("Rust parses every token");
        let kind = as_i32(&p.call("num_kind", &[Value::Str(tok.clone())]));
        let short: String = tok.chars().take(40).collect();
        if want.is_infinite() {
            assert_eq!(kind, -1, "`{short}...` must be NumberOverflow, kind={kind}");
            let err = read_g_err(&mut p);
            assert!(err.starts_with("NumberOverflow@"), "`{short}...`: {err}");
        } else {
            assert!(kind == 1 || kind == 2, "`{short}...` must parse, kind={kind}, err={}", read_g_err(&mut p));
            if kind == 2 {
                let got = as_u64(&p.call("num_float_bits", &[Value::Str(tok.clone())]));
                assert_eq!(got, want.to_bits(), "bit mismatch for `{short}...`");
            }
        }
    }
    p.finish();
}

// =============================================================================
// 9. Deep objects, deep equals/clone, destructor stack safety
// =============================================================================

#[test]
fn ba_deep_objects_equals_clone_drop_no_stack_overflow() {
    let src = r#"
import { Log } from "host:log";
import { DuplicateKeys, parseBytes, stringify, equals, clone } from "std/json";

function build(open: u8[], close: u8, mid: u8, n: i32): u8[] {
  const b: u8[] = [];
  let i: i32 = 0;
  while (i < n) {
    for (const x of open) { b.push(x); }
    i = i +% 1;
  }
  b.push(mid);
  i = 0;
  while (i < n) { b.push(close); i = i +% 1; }
  return b;
}

// kind 0 = arrays, 1 = objects {"a":...}
@host export function run_deep(kind: i32, n: i32): i32 {
  const b = kind === 0 ? build([91u8], 93u8, 49u8, n) : build([123u8, 34u8, 97u8, 34u8, 58u8], 125u8, 49u8, n);
  const r = parseBytes(b, { maxDepth: 1000000, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 0 });
  switch (r.kind) {
    case "ok": {
      const c = clone(r.value);
      if (!equals(r.value, c)) { return -3; }
      const s1 = stringify(r.value);
      const s2 = stringify(c);
      if (s1 !== s2) { return -4; }
      return s1.byteLength;
    }
    case "err":
      return -1;
  }
}

export function main(log: Log): void {
  log.write(2, "ok");
}
"#;
    for (kind, n, want) in [(0, 100_000, 200_001), (1, 100_000, 100_000 * 5 + 1 + 100_000)] {
        let mut p = Prog::from_wasm_limits(
            common::compile(src),
            Limits {
                fuel_per_call: 40_000_000_000,
                max_memory_pages: 8192,
                ..Limits::default()
            },
        );
        let len = as_i32(&p.call("run_deep", &[Value::I32(kind), Value::I32(n)]));
        assert_eq!(len, want, "kind {kind}: deep parse+clone+equals+stringify+drop");
        p.finish();
    }
}

// =============================================================================
// 10. Hash-flooding of object keys (`std/collections.Map` uses plain FNV-1a 64)
// =============================================================================

fn fnv1a64(s: &[u8]) -> u64 {
    let mut h: u64 = 14_695_981_039_346_656_037;
    for &b in s {
        h = (h ^ u64::from(b)).wrapping_mul(1_099_511_628_211);
    }
    h
}

fn flood_key(mut n: u64) -> String {
    const ALPHA: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut out = [0u8; 5];
    for slot in &mut out {
        *slot = ALPHA[(n % 62) as usize];
        n /= 62;
    }
    String::from_utf8(out.to_vec()).expect("ascii")
}

const FLOOD_SRC: &str = r#"
import { Log } from "host:log";
import { byteAt } from "std/string";
import {
  DuplicateKeys, JsonError, JsonErrorCode, ParseOptions,
  defaultOptions, parse, parseBytes, validate
} from "std/json";

let gDoc: string = "";
let gErrMsg: string = "";
let gErrTag: string = "";

function codeName(c: JsonErrorCode): string {
  switch (c) {
    case JsonErrorCode.UnexpectedEof: return "UnexpectedEof";
    case JsonErrorCode.UnexpectedToken: return "UnexpectedToken";
    case JsonErrorCode.TrailingData: return "TrailingData";
    case JsonErrorCode.InvalidNumber: return "InvalidNumber";
    case JsonErrorCode.NumberOverflow: return "NumberOverflow";
    case JsonErrorCode.InvalidEscape: return "InvalidEscape";
    case JsonErrorCode.InvalidSurrogate: return "InvalidSurrogate";
    case JsonErrorCode.UnescapedControlChar: return "UnescapedControlChar";
    case JsonErrorCode.InvalidUtf8: return "InvalidUtf8";
    case JsonErrorCode.DepthExceeded: return "DepthExceeded";
    case JsonErrorCode.DuplicateKey: return "DuplicateKey";
    case JsonErrorCode.KeyLimitExceeded: return "KeyLimitExceeded";
    case JsonErrorCode.TooManyKeyCollisions: return "TooManyKeyCollisions";
    case JsonErrorCode.InvalidOptions: return "InvalidOptions";
  }
}

function fmtErr(e: JsonError): string {
  return `${codeName(e.code)}@${e.offset}:${e.line}:${e.col}`;
}

@host export function doc_clear(): void { gDoc = ""; }
@host export function doc_append(s: string): void { gDoc = gDoc + s; }
@host export function err_len(): i32 { return gErrTag.byteLength; }
@host export function err_byte(i: i32): u8 { return byteAt(gErrTag, i); }
@host export function msg_len(): i32 { return gErrMsg.byteLength; }
@host export function msg_byte(i: i32): u8 { return byteAt(gErrMsg, i); }

// Returns 1 on Ok, 0 on Err (with parse/validate parity verified), -1 on parity mismatch.
@host export function doc_parse_opts(maxObjKeys: i32, maxTotKeys: i32, dupMode: i32): i32 {
  let dup = DuplicateKeys.LastWins;
  if (dupMode === 1) { dup = DuplicateKeys.FirstWins; }
  if (dupMode === 2) { dup = DuplicateKeys.Error; }
  const def = defaultOptions();
  const opts: ParseOptions = {
    maxDepth: def.maxDepth,
    duplicateKeys: dup,
    maxObjectKeys: maxObjKeys,
    maxTotalKeys: maxTotKeys,
  };
  const v = validate(gDoc, opts);
  const r = parse(gDoc, opts);
  switch (r.kind) {
    case "ok": {
      if (v !== null) {
        gErrTag = `MISMATCH_OK_VALERR:${fmtErr(v)}`;
        gErrMsg = v.message;
        return -1;
      }
      gErrTag = "";
      gErrMsg = "";
      return 1;
    }
    case "err": {
      if (v === null) {
        gErrTag = `MISMATCH_ERR_VALOK:${fmtErr(r.error)}`;
        gErrMsg = r.error.message;
        return -1;
      }
      const pe = r.error;
      if (pe.code !== v.code || pe.offset !== v.offset || pe.line !== v.line || pe.col !== v.col || pe.message !== v.message) {
        gErrTag = `MISMATCH_DETAIL:parse=${fmtErr(pe)}|val=${fmtErr(v)}`;
        gErrMsg = pe.message;
        return -1;
      }
      gErrTag = fmtErr(pe);
      gErrMsg = pe.message;
      return 0;
    }
  }
}

@host export function doc_parse(): i32 {
  const def = defaultOptions();
  return doc_parse_opts(def.maxObjectKeys, def.maxTotalKeys, 0);
}

@host export function parse_bytes_bad_opts(maxObjKeys: i32, maxTotKeys: i32): i32 {
  const bytes: u8[] = [0x80u8];
  const opts: ParseOptions = {
    maxDepth: 128,
    duplicateKeys: DuplicateKeys.LastWins,
    maxObjectKeys: maxObjKeys,
    maxTotalKeys: maxTotKeys,
  };
  const r = parseBytes(bytes, opts);
  switch (r.kind) {
    case "ok": return 1;
    case "err": {
      gErrTag = fmtErr(r.error);
      gErrMsg = r.error.message;
      return 0;
    }
  }
}

export function main(log: Log): void {
  log.write(2, "ok");
}
"#;

fn read_flood_str(p: &mut Prog, len_fn: &str, byte_fn: &str) -> String {
    let n = as_i32(&p.call(len_fn, &[]));
    let bytes: Vec<u8> = (0..n)
        .map(|i| as_i32(&p.call(byte_fn, &[Value::I32(i)])) as u8)
        .collect();
    String::from_utf8(bytes).expect("utf8")
}

fn load_object_doc(p: &mut Prog, keys: &[String]) {
    p.call("doc_clear", &[]);
    let mut chunk = String::from("{");
    for (i, k) in keys.iter().enumerate() {
        if i > 0 {
            chunk.push(',');
        }
        chunk.push_str(&format!("\"{k}\":1"));
        if chunk.len() > 2000 {
            p.call("doc_append", &[Value::Str(std::mem::take(&mut chunk))]);
        }
    }
    chunk.push('}');
    p.call("doc_append", &[Value::Str(chunk)]);
}

fn load_array_of_objects_doc(p: &mut Prog, obj_count: usize, keys_per_obj: usize) {
    p.call("doc_clear", &[]);
    let mut chunk = String::from("[");
    for o in 0..obj_count {
        if o > 0 {
            chunk.push(',');
        }
        chunk.push('{');
        for k in 0..keys_per_obj {
            if k > 0 {
                chunk.push(',');
            }
            chunk.push_str(&format!("\"k{k}\":1"));
        }
        chunk.push('}');
        if chunk.len() > 2000 {
            p.call("doc_append", &[Value::Str(std::mem::take(&mut chunk))]);
        }
    }
    chunk.push(']');
    p.call("doc_append", &[Value::Str(chunk)]);
}

/// Fuel of `parse` on a flat object with the given keys.
fn parse_object_fuel(p: &mut Prog, keys: &[String], expect_ok: bool) -> (u64, String, String) {
    load_object_doc(p, keys);
    let rc = as_i32(&p.call("doc_parse", &[]));
    let fuel = p.rt.last_fuel_used();
    let tag = read_flood_str(p, "err_len", "err_byte");
    let msg = read_flood_str(p, "msg_len", "msg_byte");
    if expect_ok {
        assert_eq!(rc, 1, "flat object must parse cleanly: {tag} {msg}");
    } else {
        assert_eq!(rc, 0, "colliding object must fail cleanly (not trap or succeed)");
    }
    (fuel, tag, msg)
}

#[test]
fn ba_object_key_hash_flooding_cost_is_measured() {
    const LOW_BITS: u64 = (1 << 14) - 1;
    let mut colliding: Vec<String> = Vec::new();
    let mut n = 0u64;
    while colliding.len() < 4000 {
        let k = flood_key(n);
        n += 1;
        if fnv1a64(k.as_bytes()) & LOW_BITS == 0x2a5 {
            colliding.push(k);
        }
    }
    let benign: Vec<String> = (0..5000u64).map(|i| flood_key(i * 7_919 + 13)).collect();

    let mut p = prog_big(FLOOD_SRC);
    let mut rows = Vec::new();
    for count in [1000usize, 4000] {
        let (f_bad, bad_tag, bad_msg) = parse_object_fuel(&mut p, &colliding[..count], false);
        assert!(
            bad_tag.starts_with("TooManyKeyCollisions@"),
            "colliding {count} keys must return TooManyKeyCollisions, got {bad_tag}: {bad_msg}"
        );
        assert_eq!(bad_msg, "too many key collisions");
        let (f_ok, _, _) = parse_object_fuel(&mut p, &benign[..count], true);
        eprintln!(
            "[BA-FLOOD] keys={count} colliding={f_bad} ({bad_tag}) benign={f_ok} ratio={:.2}",
            f_bad as f64 / f_ok as f64
        );
        rows.push((count, f_bad, f_ok));
    }
    let (_, bad1, ok1) = rows[0];
    let (_, bad4, ok4) = rows[1];
    // Benign cost is linear in the key count (4x keys => at most ~5x fuel).
    assert!(ok4 < ok1 * 5, "benign object parse must stay linear");
    // Colliding cost is capped early by the probe-collision fuse (bounded/linear, not O(n^2)).
    assert!(
        bad4 <= bad1 * 2 && bad4 < 40_000_000,
        "colliding 4000 keys must stop early with bounded fuel: bad1={bad1}, bad4={bad4}"
    );

    // Even with maxObjectKeys=0 and maxTotalKeys=0, and DuplicateKeys.Error, colliding keys fail cleanly.
    load_object_doc(&mut p, &colliding[..4000]);
    for dup_mode in [0i32, 2i32] {
        let rc = as_i32(&p.call(
            "doc_parse_opts",
            &[Value::I32(0), Value::I32(0), Value::I32(dup_mode)],
        ));
        assert_eq!(rc, 0, "colliding keys with limit=0 dup={dup_mode} must fail cleanly");
        let tag = read_flood_str(&mut p, "err_len", "err_byte");
        let msg = read_flood_str(&mut p, "msg_len", "msg_byte");
        assert!(tag.starts_with("TooManyKeyCollisions@"), "got {tag}");
        assert_eq!(msg, "too many key collisions");
    }

    p.finish();
}

#[test]
fn ba_object_and_total_key_limits_and_zero_unlimited() {
    let benign: Vec<String> = (0..5000u64).map(|i| flood_key(i * 7_919 + 13)).collect();
    let mut p = prog_big(FLOOD_SRC);

    // Negative options must fail with InvalidOptions before UTF-8 validation in parseBytes.
    for (mo, mt) in [(-1, 65536), (4096, -1)] {
        assert_eq!(
            as_i32(&p.call("parse_bytes_bad_opts", &[Value::I32(mo), Value::I32(mt)])),
            0
        );
        let tag = read_flood_str(&mut p, "err_len", "err_byte");
        assert_eq!(tag, "InvalidOptions@0:1:1", "({mo},{mt}) -> {tag}");
    }

    // 5000 benign keys in one object: default maxObjectKeys=4096 rejects at key 4097 with linear fuel.
    load_object_doc(&mut p, &benign[..5000]);
    let rc_def = as_i32(&p.call("doc_parse", &[]));
    let f_rej = p.rt.last_fuel_used();
    assert_eq!(rc_def, 0, "5000 keys must fail default maxObjectKeys=4096");
    let tag_def = read_flood_str(&mut p, "err_len", "err_byte");
    assert!(
        tag_def.starts_with("KeyLimitExceeded@"),
        "expected KeyLimitExceeded, got {tag_def}"
    );
    // Exact byte offset of key #4097: "{" + 4096 * ("\"xxxxx\":1,") = 1 + 4096 * 10 = 40961
    assert_eq!(tag_def, "KeyLimitExceeded@40961:1:40962");
    assert!(f_rej < 150_000_000, "5000-key rejection fuel too high: {f_rej}");

    // maxObjectKeys = 0 disables the per-object limit: all 5000 benign keys succeed.
    let rc_unlim = as_i32(&p.call("doc_parse_opts", &[Value::I32(0), Value::I32(65536), Value::I32(0)]));
    assert_eq!(rc_unlim, 1, "maxObjectKeys=0 must allow 5000 benign keys");

    // 70,000 total keys across 700 objects of 100 keys each:
    // default maxTotalKeys=65536 fails cleanly with KeyLimitExceeded, while maxTotalKeys=0 succeeds.
    load_array_of_objects_doc(&mut p, 700, 100);
    let rc_tot_def = as_i32(&p.call("doc_parse", &[]));
    assert_eq!(rc_tot_def, 0, "70000 total keys must fail default maxTotalKeys=65536");
    let tag_tot = read_flood_str(&mut p, "err_len", "err_byte");
    assert!(
        tag_tot.starts_with("KeyLimitExceeded@"),
        "expected KeyLimitExceeded for maxTotalKeys, got {tag_tot}"
    );
    let rc_tot_unlim = as_i32(&p.call("doc_parse_opts", &[Value::I32(4096), Value::I32(0), Value::I32(0)]));
    assert_eq!(rc_tot_unlim, 1, "maxTotalKeys=0 must allow 70000 total keys across objects");

    p.finish();
}
