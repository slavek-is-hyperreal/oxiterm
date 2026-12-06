//! End-to-end tests, RFC 8259 conformance, adversarial inputs, differential tests
//! against `serde_json`, and fuel-per-byte linearity measurements for `std/json`.
#![allow(clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use common::{run_log, Prog};
use oxiscript_runtime::{Limits, Value};

fn as_i32(v: &[Value]) -> i32 {
    match v[0] {
        Value::I32(n) => n,
        ref o => panic!("expected I32, got {o:?}"),
    }
}

fn as_u64_bits(v: &[Value]) -> u64 {
    match v[0] {
        Value::I64(n) => n as u64,
        ref o => panic!("expected I64, got {o:?}"),
    }
}

/// Converts a `serde_json::Value` into an OxiScript-compatible canonical JSON representation
/// (mapping integers outside `i64` to `f64`, and sorting/preserving structure for comparison).
fn serde_to_canonical_json(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "null".to_string(),
        serde_json::Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else {
                let f = n.as_f64().unwrap();
                let mut s = format!("{f:?}");
                if s.ends_with(".0") {
                    // keep ".0" so float variant stays float
                } else if !s.contains('.') && !s.contains('e') && !s.contains('E') {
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
                out.push_str(&serde_to_canonical_json(item));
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
                out.push_str(&serde_to_canonical_json(val));
            }
            out.push('}');
            out
        }
    }
}

#[test]
fn rfc8259_values_numbers_unicode_and_stringify() {
    let src = r#"
import { Log } from "host:log";
import { Map } from "std/collections";
import { bitsOf, F64_MAX, F64_MIN_POSITIVE, I64_MIN, I64_MAX, NAN, INF, NEG_INF } from "std/math";
import {
  JsonValue, DuplicateKeys,
  parse, validate, stringify, stringifyStrict, escapeString, quoteString,
  jNull, jBool, jInt, jFloat, jStr, jArr, jObj, jObjFrom,
  isNull, asBool, asInt, asFloat, asNumber, asString, asArray, asObject,
  getField, getIndex, equals, clone
} from "std/json";
import { isErr } from "std/result";

function mustParse(s: string): JsonValue {
  const r = parse(s);
  switch (r.kind) {
    case "ok": return r.value;
    case "err": return jNull();
  }
}

export function main(log: Log): void {
  // Primitives & constructors
  log.write(2, `prim=${isNull(mustParse("null"))},${asBool(mustParse("true")) ?? false},${asBool(mustParse("false")) ?? true}`);

  // Int vs float distinction & 64-bit integer precision (Snowflake ID, I64_MIN, I64_MAX)
  const vInt = mustParse("505874924095815680");
  const vMin = mustParse("-9223372036854775808");
  const vMax = mustParse("9223372036854775807");
  const vOverMax = mustParse("9223372036854775808");
  const vUnderMin = mustParse("-9223372036854775809");
  const vNegZero = mustParse("-0");
  const vPosZero = mustParse("0");
  const vFloatZero = mustParse("0.0");
  const vOneFloat = mustParse("1.0");
  const vSub = mustParse("5e-324");
  const vMaxF = mustParse("1.7976931348623157e308");

  log.write(2, `i64=${asInt(vInt) ?? -1}|${asInt(vMin) === I64_MIN}|${asInt(vMax) === I64_MAX}|${vOverMax.kind}|${vUnderMin.kind}`);
  log.write(2, `zero=${vPosZero.kind}|${vNegZero.kind}:${bitsOf(asFloat(vNegZero) ?? 1.0)}|${vFloatZero.kind}:${bitsOf(asFloat(vFloatZero) ?? 1.0)}|${vOneFloat.kind}`);
  log.write(2, `sub=${bitsOf(asFloat(vSub) ?? 0.0) === 1u64}|maxf=${asFloat(vMaxF) === F64_MAX}`);
  log.write(2, `num=${asNumber(jInt(42)) ?? 0.0},${asNumber(jFloat(3.5)) ?? 0.0},${asFloat(jInt(42)) === null},${asInt(jFloat(3.0)) === null}`);

  // Escapes, surrogates, UTF-8, escapeString, quoteString
  const esc = mustParse("\"\\\"\\\\\\/\\b\\f\\n\\r\\t\\u0041\\u0105\\uD83D\\uDE00\\uD834\\uDD1E\"");
  log.write(2, `esc=${asString(esc) ?? ""}`);
  log.write(2, `escs=${escapeString("a\nb\tc\"d\\e\x01\x1f")}|${quoteString("a\nb")}`);

  // Object insertion order & nested accessors
  const obj = mustParse("{\"z\":1,\"a\":[true,null,\"hi\",3.5],\"m\":{\"k\":-7}}");
  log.write(2, `compact=${stringify(obj)}`);
  log.write(2, `pretty=\n${stringify(obj, 2)}`);
  log.write(2, `get=${asInt(getField(obj, "z") ?? jNull()) ?? 0},${asString(getIndex(getField(obj, "a") ?? jNull(), 2) ?? jNull()) ?? ""}`);

  // Empty containers in pretty mode stay [] and {}
  log.write(2, `empty=${stringify(mustParse("{\"e\":[],\"o\":{}}"), 2)}`);

  // Round-trip stringify -> parse preserves variant & bits (including 1.0, -0.0, 1e15, 1e16)
  const rtSrc = [jNull(), jBool(true), jInt(0), jInt(I64_MIN), jInt(I64_MAX), jFloat(0.0), jFloat(-0.0), jFloat(1.0), jFloat(1e15), jFloat(1e16), jFloat(F64_MIN_POSITIVE), jFloat(F64_MAX), jStr("zażółć 😀\n\t\"\\")];
  let rtOk = true;
  for (const item of rtSrc) {
    const s = stringify(item);
    const p = mustParse(s);
    if (!equals(item, p)) {
      rtOk = false;
    }
  }
  log.write(2, `rt=${rtOk}`);

  // Non-finite floats in stringify vs stringifyStrict
  log.write(2, `nonfin=${stringify(jArr([jFloat(NAN), jFloat(INF), jFloat(NEG_INF)]))},${isErr(stringifyStrict(jFloat(NAN)))},${isErr(stringifyStrict(jFloat(INF)))}`);

  // Clone does not alias mutations
  const orig = mustParse("{\"xs\":[1,2]}");
  const cloned = clone(orig);
  const xs = asArray(getField(cloned, "xs") ?? jNull());
  if (xs !== null) {
    xs.push(jInt(3));
  }
  log.write(2, `clone=${stringify(orig)}|${stringify(cloned)}|${equals(orig, cloned)}`);

  // validate parity on valid input
  log.write(2, `val_ok=${validate("{\"a\":[1,2,true,false,null]}") === null}`);
}
"#;
    run_log(
        src,
        &[
            "prim=true,true,false",
            "i64=505874924095815680|true|true|float|float",
            "zero=int|float:9223372036854775808|float:0|float",
            "sub=true|maxf=true",
            "num=42,3.5,true,true",
            "esc=\"\\/\\x08\\x0c\\x0a\\x0d\\x09Aą😀𝄞",
            "escs=a\\nb\\tc\\\"d\\\\e\\u0001\\u001f|\"a\\nb\"",
            "compact={\"z\":1,\"a\":[true,null,\"hi\",3.5],\"m\":{\"k\":-7}}",
            "pretty=\\x0a{\\x0a  \"z\": 1,\\x0a  \"a\": [\\x0a    true,\\x0a    null,\\x0a    \"hi\",\\x0a    3.5\\x0a  ],\\x0a  \"m\": {\\x0a    \"k\": -7\\x0a  }\\x0a}",
            "get=1,hi",
            "empty={\\x0a  \"e\": [],\\x0a  \"o\": {}\\x0a}",
            "rt=true",
            "nonfin=[null,null,null],true,true",
            "clone={\"xs\":[1,2]}|{\"xs\":[1,2,3]}|false",
            "val_ok=true",
        ],
    );
}

#[test]
fn strict_rfc8259_errors_positions_depth_duplicates_and_parse_bytes() {
    let src = r#"
import { Log } from "host:log";
import {
  DuplicateKeys, JsonErrorCode, ParseOptions,
  defaultOptions, parse, parseBytes, validate, stringify, asInt, getField, jNull
} from "std/json";
import { isOk } from "std/result";

function errTag(s: string, opts: ParseOptions = defaultOptions()): string {
  const r = parse(s, opts);
  const v = validate(s, opts);
  switch (r.kind) {
    case "ok":
      return v === null ? "OK" : "MISMATCH_OK_ERR";
    case "err": {
      if (v === null) {
        return "MISMATCH_ERR_OK";
      }
      const e = r.error;
      if (e.code !== v.code || e.offset !== v.offset || e.line !== v.line || e.col !== v.col) {
        return `MISMATCH:${e.offset}!=${v.offset}`;
      }
      let cname = "?";
      switch (e.code) {
        case JsonErrorCode.UnexpectedEof: cname = "EOF";
        case JsonErrorCode.UnexpectedToken: cname = "TOK";
        case JsonErrorCode.TrailingData: cname = "TRAIL";
        case JsonErrorCode.InvalidNumber: cname = "NUM";
        case JsonErrorCode.NumberOverflow: cname = "OVF";
        case JsonErrorCode.InvalidEscape: cname = "ESC";
        case JsonErrorCode.InvalidSurrogate: cname = "SUR";
        case JsonErrorCode.UnescapedControlChar: cname = "CTRL";
        case JsonErrorCode.InvalidUtf8: cname = "UTF8";
        case JsonErrorCode.DepthExceeded: cname = "DEPTH";
        case JsonErrorCode.DuplicateKey: cname = "DUP";
        case JsonErrorCode.KeyLimitExceeded: cname = "KEYLIM";
        case JsonErrorCode.TooManyKeyCollisions: cname = "COLL";
        case JsonErrorCode.InvalidOptions: cname = "OPT";
      }
      return `${cname}@${e.offset}:${e.line}:${e.col}`;
    }
  }
}

function bytesErrTag(bytes: u8[]): string {
  const r = parseBytes(bytes);
  switch (r.kind) {
    case "ok": return "OK";
    case "err": {
      const e = r.error;
      return `${e.code === JsonErrorCode.InvalidUtf8 ? "UTF8" : "OTHER"}@${e.offset}:${e.line}:${e.col}`;
    }
  }
}

export function main(log: Log): void {
  // Empty, whitespace, comments, trailing commas, trailing data, BOM
  log.write(2, `e1=${errTag("")}|${errTag("  \n\t ")}|${errTag("// hi\n1")}|${errTag("/* x */1")}|${errTag("[1,]")}|${errTag("{\"a\":1,}")}|${errTag("1 2")}|${errTag("\u{feff}1")}`);

  // Error positions across lines and UTF-8 scalar columns
  log.write(2, `pos=${errTag("{\n  \"ą\": @}")}|${errTag("{\"a\":1,\n \"b\": 01}")}`);

  // Strict numbers
  log.write(2, `num=${errTag("+1")}|${errTag("01")}|${errTag("-01")}|${errTag(".5")}|${errTag("1.")}|${errTag("1e")}|${errTag("1e+")}|${errTag("1e500")}|${errTag("NaN")}|${errTag("Infinity")}|${errTag("-")}`);

  // Strict strings, escapes, control chars, surrogates (note DEL 0x7f is allowed!)
  log.write(2, `str=${errTag("\"\x00\"")}|${errTag("\"\n\"")}|${errTag("\"\x7f\"")}|${errTag("\"\\'\"")}|${errTag("\"\\u123\"")}|${errTag("\"\\u123")}|${errTag("\"\\u123g\"")}|${errTag("\"\\uD800\"")}|${errTag("\"\\uDC00\"")}|${errTag("\"\\uD800a\"")}|${errTag("\"\\uD800\\u0041\"")}`);

  // Depth limits: default 128 allows 128, rejects 129; custom maxDepth = 0, 1, -1
  let d128 = "";
  let d128c = "";
  for (let i = 0; i < 128; i++) {
    d128 = `${d128}[`;
    d128c = `${d128c}]`;
  }
  const ok128 = `${d128}1${d128c}`;
  const fail129 = `[${ok128}]`;
  log.write(2, `depth=${errTag(ok128)}|${errTag(fail129)}|${errTag("42", { maxDepth: 0, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 65536 })}|${errTag("[]", { maxDepth: 0, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 65536 })}|${errTag("1", { maxDepth: -1, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 65536 })}`);

  // Key count limits: maxObjectKeys, maxTotalKeys, 0 = unlimited, negative = InvalidOptions
  log.write(
    2,
    `keys=${errTag("{\"a\":1,\"b\":2}", { maxDepth: 128, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 2, maxTotalKeys: 65536 })}|${errTag("{\"a\":1,\"b\":2,\"c\":3}", { maxDepth: 128, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 2, maxTotalKeys: 65536 })}|${errTag("{\"a\":1,\"b\":2,\"c\":3}", { maxDepth: 128, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 0, maxTotalKeys: 65536 })}|${errTag("[{\"a\":1,\"b\":2},{\"c\":3}]", { maxDepth: 128, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 3 })}|${errTag("[{\"a\":1,\"b\":2},{\"c\":3,\"d\":4}]", { maxDepth: 128, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 3 })}|${errTag("[{\"a\":1,\"b\":2},{\"c\":3,\"d\":4}]", { maxDepth: 128, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 0 })}|${errTag("1", { maxDepth: 128, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: -1, maxTotalKeys: 65536 })}|${errTag("1", { maxDepth: 128, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: -1 })}`
  );

  // Duplicate key policies: LastWins (default), FirstWins, Error
  const dupInput = "{\"a\":1,\"b\":2,\"a\":3}";
  const rLast = parse(dupInput);
  const rFirst = parse(dupInput, { maxDepth: 128, duplicateKeys: DuplicateKeys.FirstWins, maxObjectKeys: 4096, maxTotalKeys: 65536 });
  let lastVal: i64 = -1;
  let firstVal: i64 = -1;
  let lastOut = "";
  switch (rLast.kind) {
    case "ok": {
      lastVal = asInt(getField(rLast.value, "a") ?? jNull()) ?? -1;
      lastOut = stringify(rLast.value);
    }
    case "err": {}
  }
  switch (rFirst.kind) {
    case "ok":
      firstVal = asInt(getField(rFirst.value, "a") ?? jNull()) ?? -1;
    case "err": {}
  }
  const dupErr = errTag("{\"a\":1,\"a\":BAD}", { maxDepth: 128, duplicateKeys: DuplicateKeys.Error, maxObjectKeys: 4096, maxTotalKeys: 65536 });
  log.write(2, `dup=${lastVal},${lastOut}|${firstVal}|${dupErr}`);

  // parseBytes: valid UTF-8 and invalid UTF-8 without trapping
  const validUtf8: u8[] = [123u8, 34u8, 0xc4u8, 0x85u8, 34u8, 58u8, 49u8, 125u8]; // {"ą":1}
  const bad1: u8[] = [34u8, 0x80u8, 34u8];
  const badOverlong: u8[] = [34u8, 0xc0u8, 0xafu8, 34u8];
  const badSurrogate: u8[] = [34u8, 0xedu8, 0xa0u8, 0x80u8, 34u8];
  const badHigh: u8[] = [10u8, 34u8, 0xf4u8, 0x90u8, 0x80u8, 0x80u8, 34u8];
  const badTrunc: u8[] = [34u8, 0xe2u8, 0x82u8];
  log.write(2, `pb=${isOk(parseBytes(validUtf8))}|${bytesErrTag(bad1)}|${bytesErrTag(badOverlong)}|${bytesErrTag(badSurrogate)}|${bytesErrTag(badHigh)}|${bytesErrTag(badTrunc)}`);
}
"#;
    run_log(
        src,
        &[
            "e1=EOF@0:1:1|EOF@5:2:3|TOK@0:1:1|TOK@0:1:1|TOK@3:1:4|TOK@7:1:8|TRAIL@2:1:3|TOK@0:1:1",
            "pos=TOK@10:2:8|NUM@15:2:8",
            "num=TOK@0:1:1|NUM@1:1:2|NUM@2:1:3|TOK@0:1:1|EOF@2:1:3|EOF@2:1:3|EOF@3:1:4|OVF@0:1:1|TOK@0:1:1|TOK@0:1:1|EOF@1:1:2",
            "str=CTRL@1:1:2|CTRL@1:1:2|OK|ESC@1:1:2|ESC@6:1:7|EOF@6:1:7|ESC@6:1:7|SUR@1:1:2|SUR@1:1:2|SUR@1:1:2|SUR@7:1:8",
            "depth=OK|DEPTH@128:1:129|OK|DEPTH@0:1:1|OPT@0:1:1",
            "keys=OK|KEYLIM@13:1:14|OK|OK|KEYLIM@22:1:23|OK|OPT@0:1:1|OPT@0:1:1",
            "dup=3,{\"a\":3,\"b\":2}|1|DUP@7:1:8",
            "pb=true|UTF8@1:1:2|UTF8@1:1:2|UTF8@1:1:2|UTF8@2:2:2|UTF8@1:1:2",
        ],
    );
}

#[test]
fn deep_nesting_iterative_stack_safety() {
    let src = r#"
import { Log } from "host:log";
import { DuplicateKeys, parseBytes, validate, stringify, equals, clone } from "std/json";

export function main(log: Log): void {
  const ob: u8[] = [];
  for (let i = 0; i < 2500; i++) { ob.push(91u8); }
  ob.push(49u8);
  for (let i = 0; i < 2500; i++) { ob.push(93u8); }
  const r = parseBytes(ob, { maxDepth: 3000, duplicateKeys: DuplicateKeys.LastWins, maxObjectKeys: 4096, maxTotalKeys: 65536 });
  switch (r.kind) {
    case "ok": {
      const s = stringify(r.value);
      const c = clone(r.value);
      const eq = equals(r.value, c);
      log.write(2, `deep=${s.byteLength}|${eq}`);
    }
    case "err":
      log.write(2, `err=${r.error.message}`);
  }
}
"#;
    let wasm = common::compile(src);
    let mut p = Prog::from_wasm_limits(
        wasm,
        Limits {
            fuel_per_call: 50_000_000,
            ..Limits::default()
        },
    );
    assert_eq!(p.log(), vec!["deep=5001|true"]);
    p.finish();
}

#[test]
fn differential_against_serde_json_and_tricky_floats() {
    let mut seed = fuzz_seed::seed("std_json_serde_diff", 0x51a7_7504_0000_0001);
    let mut next_u64 = || -> u64 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };

    // 1. Differential test of 2,000+ tricky floats & ints against serde_json
    let float_src = r#"
import { Log } from "host:log";
import { bitsOf } from "std/math";
import { parse, validate, asFloat, asInt } from "std/json";

@host export function parse_num_kind(s: string): i32 {
  const v = validate(s);
  const r = parse(s);
  switch (r.kind) {
    case "err":
      return v === null ? -2 : -1;
    case "ok":
      if (v !== null) { return -3; }
      switch (r.value.kind) {
        case "int": return 1;
        case "float": return 2;
        default: return 0;
      }
  }
}

@host export function parse_float_bits(s: string): u64 {
  const r = parse(s);
  switch (r.kind) {
    case "ok": return bitsOf(asFloat(r.value) ?? 0.0);
    case "err": return 0u64;
  }
}

@host export function parse_int_val(s: string): i64 {
  const r = parse(s);
  switch (r.kind) {
    case "ok": return asInt(r.value) ?? 0i64;
    case "err": return 0i64;
  }
}

export function main(log: Log): void {
  log.write(2, "ok");
}
"#;
    let wasm = common::compile(float_src);
    let mut p = Prog::from_wasm_limits(
        wasm,
        Limits {
            fuel_per_call: 50_000_000,
            ..Limits::default()
        },
    );

    let mut num_cases: Vec<String> = vec![
        "0".into(),
        "-0".into(),
        "0.0".into(),
        "-0.0".into(),
        "1".into(),
        "-1".into(),
        "1.0".into(),
        "-1.0".into(),
        "9223372036854775807".into(),
        "-9223372036854775808".into(),
        "9223372036854775808".into(),
        "-9223372036854775809".into(),
        "18446744073709551615".into(),
        "18446744073709551616".into(),
        "5e-324".into(),
        "2.4703282292062327e-324".into(),
        "2.4703282292062328e-324".into(),
        "2.2250738585072014e-308".into(),
        "2.225073858507201e-308".into(),
        "1.7976931348623157e308".into(),
        "1.7976931348623159e308".into(),
        "1e309".into(),
        "-1e309".into(),
        "1e-325".into(),
        "-1e-325".into(),
        "0e999999999".into(),
        "-0e999999999".into(),
        "9007199254740991".into(),
        "9007199254740992".into(),
        "9007199254740993".into(),
        "9007199254740992.5".into(),
        "9007199254740993.5".into(),
        "0.1".into(),
        "0.2".into(),
        "0.3".into(),
        "0.12345678901234567".into(),
        "0.12345678901234568".into(),
        "1.234567890123456789012345e-10".into(),
        format!("0.{}1", "0".repeat(310)),
        format!("0.{}5", "0".repeat(323)),
        format!("1{}e-300", "0".repeat(300)),
        // Invalid numbers
        "+1".into(),
        "01".into(),
        "-01".into(),
        ".5".into(),
        "1.".into(),
        "1e".into(),
        "1e+".into(),
        "1e-".into(),
        "-".into(),
        "NaN".into(),
        "Infinity".into(),
    ];

    for _ in 0..1800 {
        let neg = if (next_u64() & 1) == 0 { "" } else { "-" };
        let mode = next_u64() % 5;
        let tok = match mode {
            0 => {
                // Random integer up to 22 digits
                let len = 1 + (next_u64() % 21) as usize;
                let mut s = String::from(neg);
                s.push((b'1' + (next_u64() % 9) as u8) as char);
                for _ in 1..len {
                    s.push((b'0' + (next_u64() % 10) as u8) as char);
                }
                s
            }
            1 => {
                // Decimal float like canada.json (-79.3831843)
                let int_part = next_u64() % 1000;
                let frac_len = 1 + (next_u64() % 18) as usize;
                let mut s = format!("{neg}{int_part}.");
                for _ in 0..frac_len {
                    s.push((b'0' + (next_u64() % 10) as u8) as char);
                }
                s
            }
            2 => {
                // Scientific notation spanning subnormals to near-overflow
                let m = 1 + (next_u64() % 9_999_999_999_999_999);
                let exp = ((next_u64() % 680) as i32) - 340;
                let e_ch = if (next_u64() & 1) == 0 { 'e' } else { 'E' };
                let plus = if exp >= 0 && (next_u64() & 1) == 0 { "+" } else { "" };
                format!("{neg}{m}{e_ch}{plus}{exp}")
            }
            3 => {
                // Long 30-60 digit mantissa (exercises Eisel-Lemire / BigUint fallback)
                let len = 25 + (next_u64() % 35) as usize;
                let mut s = String::from(neg);
                s.push((b'1' + (next_u64() % 9) as u8) as char);
                s.push('.');
                for _ in 1..len {
                    s.push((b'0' + (next_u64() % 10) as u8) as char);
                }
                let exp = ((next_u64() % 40) as i32) - 20;
                s.push('e');
                s.push_str(&exp.to_string());
                s
            }
            _ => {
                // Round-trip from random f64 bits (finite)
                let mut bits = next_u64();
                let exp = (bits >> 52) & 0x7ff;
                if exp == 0x7ff {
                    bits &= !(1u64 << 52);
                    bits -= 1u64 << 52;
                }
                let f = f64::from_bits(bits);
                if f.is_finite() {
                    format!("{f:?}")
                } else {
                    "0.5".into()
                }
            }
        };
        num_cases.push(tok);
    }

    for tok in &num_cases {
        let sj: Result<serde_json::Value, _> = serde_json::from_str(tok);
        let kind = as_i32(&p.call("parse_num_kind", &[Value::Str(tok.clone())]));
        assert!(kind >= -1, "validate/parse mismatch for `{tok}`: kind={kind}");
        match sj {
            Err(_) => {
                assert_eq!(kind, -1, "expected Err for `{tok}`");
            }
            Ok(serde_json::Value::Number(n)) => {
                if let Some(iv) = n.as_i64() {
                    assert_eq!(kind, 1, "expected int for `{tok}`");
                    let got_i = match p.call("parse_int_val", &[Value::Str(tok.clone())])[0] {
                        Value::I64(v) => v,
                        ref o => panic!("expected I64, got {o:?}"),
                    };
                    assert_eq!(got_i, iv, "i64 mismatch for `{tok}`");
                } else {
                    // Compare against Rust std::str::parse::<f64> (correctly rounded Eisel-Lemire)
                    // because serde_json without the `float_roundtrip` feature uses multi-step division.
                    let want_f: f64 = tok.parse().unwrap();
                    assert!(want_f.is_finite());
                    assert_eq!(kind, 2, "expected float for `{tok}` (serde_json f64={want_f:?})");
                    let got_bits = as_u64_bits(&p.call("parse_float_bits", &[Value::Str(tok.clone())]));
                    assert_eq!(
                        got_bits,
                        want_f.to_bits(),
                        "f64 bit mismatch for `{tok}`: got={} ({:#018x}), want={} ({:#018x})",
                        f64::from_bits(got_bits),
                        got_bits,
                        want_f,
                        want_f.to_bits()
                    );
                }
            }
            Ok(other) => panic!("unexpected serde_json value {other:?} for `{tok}`"),
        }
    }
    p.finish();

    // 2. Differential test on 200 random structured JSON documents + 200 adversarial documents
    fn gen_doc(next: &mut dyn FnMut() -> u64, depth: usize) -> String {
        let kind = if depth >= 4 {
            next() % 5
        } else {
            next() % 7
        };
        match kind {
            0 => "null".into(),
            1 => if (next() & 1) == 0 { "true" } else { "false" }.into(),
            2 => {
                let v = (next() as i64) >> ((next() % 48) as u32);
                v.to_string()
            }
            3 => {
                let raw = ((next() % 200_000) as f64 - 100_000.0) / 137.0;
                format!("{raw:.6}")
            }
            4 => {
                let pool = [
                    "\"\"",
                    "\"hello\"",
                    "\"a\\nb\\tc\\\"d\\\\e\\/f\\b\\r\\f\"",
                    "\"za\\u017c\\u00f3\\u0142\\u0107\"",
                    "\"emoji:\\uD83D\\uDE00\"",
                    "\"zażółć gęślą jaźń 😀\"",
                    "\"key_1\"",
                    "\"key_2\"",
                ];
                pool[(next() as usize) % pool.len()].to_string()
            }
            5 => {
                let len = (next() % 5) as usize;
                let mut out = String::from("[");
                for i in 0..len {
                    if i > 0 {
                        out.push(',');
                    }
                    if (next() & 3) == 0 {
                        out.push_str(" \n\t");
                    }
                    out.push_str(&gen_doc(next, depth + 1));
                }
                out.push(']');
                out
            }
            _ => {
                let len = (next() % 5) as usize;
                let mut out = String::from("{");
                let keys = ["\"a\"", "\"b\"", "\"c\"", "\"ą\"", "\"x\\ny\"", "\"z\""];
                for i in 0..len {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(keys[(next() as usize) % keys.len()]);
                    out.push(':');
                    if (next() & 3) == 0 {
                        out.push(' ');
                    }
                    out.push_str(&gen_doc(next, depth + 1));
                }
                out.push('}');
                out
            }
        }
    }

    let mut docs: Vec<String> = Vec::new();
    for _ in 0..180 {
        docs.push(gen_doc(&mut next_u64, 0));
    }
    // Adversarial / malformed cases
    let mut bad_docs: Vec<String> = vec![
        "".into(),
        "   ".into(),
        "null null".into(),
        "[1,]".into(),
        "{\"a\":1,}".into(),
        "{1:2}".into(),
        "{\"a\" 1}".into(),
        "\"unterminated".into(),
        "\"\\x20\"".into(),
        "\"\\uD800\"".into(),
        "\"\\uDC00\"".into(),
        "\"\\uD800\\u0041\"".into(),
        "\"\x01\"".into(),
        "// comment\n1".into(),
        "/* c */ 1".into(),
        "+1".into(),
        "01".into(),
        ".5".into(),
        "1.".into(),
        "1e500".into(),
    ];
    for doc in docs.iter().take(120) {
        let mut bytes = doc.as_bytes().to_vec();
        if !bytes.is_empty() {
            let idx = (next_u64() as usize) % bytes.len();
            match next_u64() % 4 {
                0 => bytes.truncate(idx),
                1 => bytes[idx] = b'@',
                2 => bytes.insert(idx, b','),
                _ => bytes[idx] = 0x07,
            }
            if let Ok(s) = String::from_utf8(bytes) {
                bad_docs.push(s);
            }
        }
    }

    // Batch-test docs through main(log: Log) so we get full stringified output back!
    let mut all_docs = Vec::new();
    all_docs.extend(docs);
    all_docs.extend(bad_docs);
    for chunk in all_docs.chunks(40) {
        let mut lits = String::new();
        for (i, d) in chunk.iter().enumerate() {
            if i > 0 {
                lits.push_str(", ");
            }
            // Encode as OxiScript string literal over chars with \xHH escapes for control chars so OXS-E0018 never fires on source
            lits.push('"');
            for ch in d.chars() {
                match ch {
                    '"' => lits.push_str("\\\""),
                    '\\' => lits.push_str("\\\\"),
                    '\n' => lits.push_str("\\n"),
                    '\r' => lits.push_str("\\r"),
                    '\t' => lits.push_str("\\t"),
                    c if (c as u32) < 0x20 || (c as u32) == 0x7f => {
                        lits.push_str(&format!("\\x{:02x}", c as u32));
                    }
                    c => lits.push(c),
                }
            }
            lits.push('"');
        }
        let batch_src = format!(
            r#"
import {{ Log }} from "host:log";
import {{ parse, validate, stringify }} from "std/json";

export function main(log: Log): void {{
  const cases: string[] = [{lits}];
  for (const s of cases) {{
    const v = validate(s);
    const r = parse(s);
    switch (r.kind) {{
      case "err":
        if (v === null || v.code !== r.error.code || v.offset !== r.error.offset) {{
          log.write(2, "MISMATCH");
        }} else {{
          log.write(2, "ERR");
        }}
      case "ok":
        if (v !== null) {{
          log.write(2, "MISMATCH");
        }} else {{
          log.write(2, `OK:${{stringify(r.value)}}`);
        }}
    }}
  }}
}}
"#
        );
        let mut bp = Prog::new(&batch_src);
        let got = bp.log();
        assert_eq!(got.len(), chunk.len());
        for (idx, (raw, out)) in chunk.iter().zip(got.iter()).enumerate() {
            let sj: Result<serde_json::Value, _> = serde_json::from_str(raw);
            match sj {
                Err(_) => {
                    assert_eq!(out, "ERR", "expected ERR on case {idx}: {raw:?}");
                }
                Ok(expected_val) => {
                    let rest = out
                        .strip_prefix("OK:")
                        .unwrap_or_else(|| panic!("expected OK on case {idx}: {raw:?}, got {out}"));
                    let got_val: serde_json::Value = serde_json::from_str(rest)
                        .unwrap_or_else(|e| panic!("invalid JSON output `{rest}`: {e}"));
                    // Compare canonicalized values (handles u64 -> f64 promotion if any, and object key order)
                    assert_eq!(
                        serde_to_canonical_json(&got_val),
                        serde_to_canonical_json(&expected_val),
                        "value mismatch for input `{raw}`"
                    );
                }
            }
        }
        bp.finish();
    }
}

#[test]
fn fuel_per_byte_and_linearity_on_synthetic_datasets() {
    let src = r#"
import { Log } from "host:log";
import { byteAt, fromUtf8 } from "std/string";
import { JsonValue, parse, validate, stringify } from "std/json";

function mkStr(bytes: u8[]): string {
  const r = fromUtf8(bytes);
  switch (r.kind) {
    case "ok": return r.value;
    case "err": return "";
  }
}

function pushAscii(buf: u8[], s: string): void {
  const n = s.byteLength;
  for (let i = 0; i < n; i++) {
    buf.push(byteAt(s, i));
  }
}

function pushI32(buf: u8[], v: i32): void {
  pushAscii(buf, v.toString());
}

// Synthetic twitter.json-like payload: nested objects, 64-bit snowflake IDs, UTF-8 text, escapes, bool, null
function genTwitterLike(records: i32): string {
  const buf: u8[] = [];
  pushAscii(buf, "{\"statuses\":[");
  for (let i = 0; i < records; i++) {
    if (i > 0) { pushAscii(buf, ","); }
    pushAscii(buf, "{\"id\":50587492409581");
    pushI32(buf, 1000 + i);
    pushAscii(buf, ",\"text\":\"Hello OxiScript \\\"world\\\"! zażółć #");
    pushI32(buf, i);
    pushAscii(buf, "\",\"retweeted\":false,\"in_reply_to\":null,\"user\":{\"id\":1000");
    pushI32(buf, i);
    pushAscii(buf, ",\"name\":\"user_");
    pushI32(buf, i);
    pushAscii(buf, "\",\"followers\":");
    pushI32(buf, (i * 17) % 10000);
    pushAscii(buf, "},\"hashtags\":[\"json\",\"wasm\",\"oxiscript\"]}");
  }
  pushAscii(buf, "]}");
  return mkStr(buf);
}

// Synthetic canada.json-like payload: GeoJSON coordinate rings of high-precision floats
function genCanadaLike(points: i32): string {
  const buf: u8[] = [];
  pushAscii(buf, "{\"type\":\"FeatureCollection\",\"features\":[{\"type\":\"Feature\",\"geometry\":{\"type\":\"Polygon\",\"coordinates\":[[");
  for (let i = 0; i < points; i++) {
    if (i > 0) { pushAscii(buf, ","); }
    const lon = -79.3831843 - ((i % 50) as f64) * 0.012345;
    const lat = 43.653226 + ((i % 40) as f64) * 0.009876;
    pushAscii(buf, "[");
    pushAscii(buf, lon.toString());
    pushAscii(buf, ",");
    pushAscii(buf, lat.toString());
    pushAscii(buf, "]");
  }
  pushAscii(buf, "]]}}]}");
  return mkStr(buf);
}

// Synthetic citm_catalog.json-like payload: indented catalog with repeated keys, ints, arrays, nulls
function genCitmLike(items: i32): string {
  const buf: u8[] = [];
  pushAscii(buf, "{\n  \"events\": {\n");
  for (let i = 0; i < items; i++) {
    if (i > 0) { pushAscii(buf, ",\n"); }
    pushAscii(buf, "    \"");
    pushI32(buf, 10000 + i);
    pushAscii(buf, "\": {\n      \"id\": ");
    pushI32(buf, 10000 + i);
    pushAscii(buf, ",\n      \"name\": \"Concert #");
    pushI32(buf, i);
    pushAscii(buf, "\",\n      \"subTopicIds\": [1, 2, 3],\n      \"topicIds\": [10, 20],\n      \"logo\": null\n    }");
  }
  pushAscii(buf, "\n  }\n}");
  return mkStr(buf);
}

function genKind(kind: i32, count: i32): string {
  if (kind === 0) { return genTwitterLike(count); }
  if (kind === 1) { return genCanadaLike(count); }
  return genCitmLike(count);
}

@host export function measure_gen_only(kind: i32, count: i32): i32 {
  const s = genKind(kind, count);
  return s.byteLength;
}

@host export function measure_parse(kind: i32, count: i32): i32 {
  const s = genKind(kind, count);
  const r = parse(s);
  switch (r.kind) {
    case "ok": return s.byteLength;
    case "err": return -1;
  }
}

@host export function measure_validate(kind: i32, count: i32): i32 {
  const s = genKind(kind, count);
  const e = validate(s);
  return e === null ? s.byteLength : -1;
}

@host export function measure_parse_and_stringify(kind: i32, count: i32): i32 {
  const s = genKind(kind, count);
  const r = parse(s);
  switch (r.kind) {
    case "ok": return stringify(r.value).byteLength;
    case "err": return -1;
  }
}

export function main(log: Log): void {
  log.write(2, "bench_ready");
}
"#;
    let wasm = common::compile(src);
    let mut p = Prog::from_wasm_limits(
        wasm,
        Limits {
            fuel_per_call: 500_000_000,
            ..Limits::default()
        },
    );

    let workloads = [
        ("twitter_like", 0i32, 80i32, 320i32),
        ("canada_like", 1i32, 300i32, 1200i32),
        ("citm_like", 2i32, 100i32, 400i32),
    ];

    for (name, kind, n_small, n_large) in workloads {
        let mut measure = |count: i32| -> (i32, u64, u64, u64, i32) {
            let bytes = as_i32(&p.call("measure_gen_only", &[Value::I32(kind), Value::I32(count)]));
            let f_gen = p.rt.last_fuel_used();

            let b2 = as_i32(&p.call("measure_parse", &[Value::I32(kind), Value::I32(count)]));
            assert_eq!(b2, bytes);
            let f_parse = p.rt.last_fuel_used().saturating_sub(f_gen);

            let b3 = as_i32(&p.call("measure_validate", &[Value::I32(kind), Value::I32(count)]));
            assert_eq!(b3, bytes);
            let f_val = p.rt.last_fuel_used().saturating_sub(f_gen);

            let out_bytes =
                as_i32(&p.call("measure_parse_and_stringify", &[Value::I32(kind), Value::I32(count)]));
            assert!(out_bytes > 0);
            let f_str = p.rt.last_fuel_used().saturating_sub(f_gen + f_parse);

            (bytes, f_parse, f_val, f_str, out_bytes)
        };

        let (bs, fp_s, fv_s, fs_s, obs) = measure(n_small);
        let (bl, fp_l, fv_l, fs_l, obl) = measure(n_large);

        let parse_fpb_s = fp_s as f64 / bs as f64;
        let parse_fpb_l = fp_l as f64 / bl as f64;
        let val_fpb_s = fv_s as f64 / bs as f64;
        let val_fpb_l = fv_l as f64 / bl as f64;
        let str_fpb_s = fs_s as f64 / obs as f64;
        let str_fpb_l = fs_l as f64 / obl as f64;

        eprintln!(
            "[{name}] small={bs}B parse={parse_fpb_s:.1} fuel/B validate={val_fpb_s:.1} fuel/B stringify={str_fpb_s:.1} fuel/B | large={bl}B parse={parse_fpb_l:.1} fuel/B validate={val_fpb_l:.1} fuel/B stringify={str_fpb_l:.1} fuel/B"
        );

        assert!(
            parse_fpb_l <= parse_fpb_s * 1.25,
            "{name} parse non-linear: small={parse_fpb_s:.1}, large={parse_fpb_l:.1}"
        );
        assert!(
            val_fpb_l <= val_fpb_s * 1.25,
            "{name} validate non-linear: small={val_fpb_s:.1}, large={val_fpb_l:.1}"
        );
        assert!(
            str_fpb_l <= str_fpb_s * 1.25,
            "{name} stringify non-linear: small={str_fpb_s:.1}, large={str_fpb_l:.1}"
        );
    }

    p.finish();
}

#[test]
fn accessors_equals_stringify_options_and_hostile_edge_cases() {
    let src = r#"
import { Log } from "host:log";
import { Map } from "std/collections";
import { I64_MIN, I64_MAX, NAN, INF, NEG_INF } from "std/math";
import {
  DuplicateKeys, JsonErrorCode, JsonValue, ParseOptions,
  defaultOptions, parse, parseBytes, validate, stringify, stringifyStrict,
  escapeString, quoteString,
  jNull, jBool, jInt, jFloat, jStr, jArr, jObj, jObjFrom,
  isNull, asBool, asInt, asFloat, asNumber, asString, asArray, asObject,
  getField, getIndex, equals, clone
} from "std/json";
import { isErr, isOk } from "std/result";

function codeName(c: JsonErrorCode): string {
  switch (c) {
    case JsonErrorCode.UnexpectedEof: return "EOF";
    case JsonErrorCode.UnexpectedToken: return "TOK";
    case JsonErrorCode.TrailingData: return "TRAIL";
    case JsonErrorCode.InvalidNumber: return "NUM";
    case JsonErrorCode.NumberOverflow: return "OVF";
    case JsonErrorCode.InvalidEscape: return "ESC";
    case JsonErrorCode.InvalidSurrogate: return "SUR";
    case JsonErrorCode.UnescapedControlChar: return "CTRL";
    case JsonErrorCode.InvalidUtf8: return "UTF8";
    case JsonErrorCode.DepthExceeded: return "DEPTH";
    case JsonErrorCode.DuplicateKey: return "DUP";
    case JsonErrorCode.KeyLimitExceeded: return "KEYLIM";
    case JsonErrorCode.TooManyKeyCollisions: return "COLL";
    case JsonErrorCode.InvalidOptions: return "OPT";
  }
}

function parityTag(s: string, dup: DuplicateKeys = DuplicateKeys.LastWins): string {
  const opts: ParseOptions = { maxDepth: 128, duplicateKeys: dup, maxObjectKeys: 4096, maxTotalKeys: 65536 };
  const r = parse(s, opts);
  const v = validate(s, opts);
  switch (r.kind) {
    case "ok":
      return v === null ? "OK" : "MISMATCH_OK_ERR";
    case "err": {
      if (v === null) { return "MISMATCH_ERR_OK"; }
      if (r.error.code !== v.code || r.error.offset !== v.offset || r.error.line !== v.line || r.error.col !== v.col) {
        return "MISMATCH_DETAIL";
      }
      return `${codeName(r.error.code)}@${r.error.offset}:${r.error.line}:${r.error.col}`;
    }
  }
}

export function main(log: Log): void {
  const def = defaultOptions();
  log.write(2, `def=${def.maxDepth},${def.duplicateKeys === DuplicateKeys.LastWins},${def.maxObjectKeys},${def.maxTotalKeys}`);

  // Accessors on mismatched types & bounds
  const m = new Map<string, JsonValue>();
  m.set("k", jInt(7));
  const obj = jObjFrom(m);
  const arr = jArr([jInt(10), jStr("x")]);
  log.write(
    2,
    `acc=${isNull(jNull())},${isNull(jInt(0))},${asBool(jInt(1)) === null},${asString(jBool(true)) === null},${asArray(obj) === null},${asObject(arr) === null},${getField(arr, "k") === null},${getField(obj, "missing") === null},${getIndex(obj, 0) === null},${getIndex(arr, -1) === null},${getIndex(arr, 2) === null},${asInt(getIndex(arr, 0) ?? jNull()) ?? -1}`
  );

  // equals edge cases
  const o1 = jObj();
  const m1 = asObject(o1);
  if (m1 !== null) {
    m1.set("a", jArr([jFloat(NAN), jFloat(-0.0)]));
  }
  const o2 = clone(o1);
  const m2 = asObject(o2);
  if (m2 !== null) {
    m2.set("b", jInt(1));
  }
  log.write(
    2,
    `eq=${equals(jInt(1), jFloat(1.0))},${equals(jFloat(-0.0), jFloat(0.0))},${equals(jFloat(NAN), jFloat(NAN))},${equals(o1, clone(o1))},${equals(o1, o2)},${equals(jArr([jInt(1)]), jArr([jInt(1), jInt(2)]))}`
  );

  // stringify i64 extremes, negative/clamped indent, and nested strict non-finite rejection
  const ints = jArr([jInt(0), jInt(-1), jInt(1), jInt(I64_MIN), jInt(I64_MAX)]);
  log.write(2, `ints=${stringify(ints, -5)}`);
  const nested = jObj();
  const nm = asObject(nested);
  if (nm !== null) {
    nm.set("a", jArr([jFloat(INF)]));
    nm.set("b", jFloat(NEG_INF));
  }
  log.write(2, `strict=${stringify(nested)},${isErr(stringifyStrict(nested))},${isOk(stringifyStrict(ints, 64))}`);
  const pretty64 = stringify(jArr([jInt(1)]), 64);
  log.write(2, `clamp=${pretty64.byteLength}`);

  // escapeString fast path (unchanged) & control chars
  const plain = "hello zażółć 😀";
  log.write(2, `esc=${escapeString("") === ""},${escapeString(plain) === plain},${quoteString("\x00\x1b")}`);

  // validate vs parse parity on long non-Clinger float, boundary 1.8e308, nested & truncated duplicate keys
  log.write(
    2,
    `par=${parityTag("1.7976931348623157e308")}|${parityTag("1.7976931348623159e308")}|${parityTag("1.8e308")}|${parityTag("0.123456789012345678901234567890")}|${parityTag("{\"x\":{\"a\":1,\"a\":2}}", DuplicateKeys.Error)}|${parityTag("{\"a\":1,\"a\"", DuplicateKeys.Error)}`
  );

  // parseBytes edge cases: empty, BOM, multi-byte UTF-8 before bad byte
  const pbEmpty = parseBytes([]);
  const pbBom = parseBytes([0xefu8, 0xbbu8, 0xbfu8, 0x31u8]);
  const pbBadCol = parseBytes([0x22u8, 0xc4u8, 0x85u8, 0x80u8, 0x22u8]);
  let emptyTag = "OK";
  switch (pbEmpty.kind) {
    case "ok": {}
    case "err": emptyTag = `${codeName(pbEmpty.error.code)}@${pbEmpty.error.offset}`;
  }
  let bomTag = "OK";
  switch (pbBom.kind) {
    case "ok": {}
    case "err": bomTag = `${codeName(pbBom.error.code)}@${pbBom.error.offset}`;
  }
  let colTag = "OK";
  switch (pbBadCol.kind) {
    case "ok": {}
    case "err": colTag = `${codeName(pbBadCol.error.code)}@${pbBadCol.error.offset}:${pbBadCol.error.line}:${pbBadCol.error.col}`;
  }
  log.write(2, `pb=${emptyTag}|${bomTag}|${colTag}`);
}
"#;
    let indent32 = format!("[\n{}1\n]", " ".repeat(32));
    run_log(
        src,
        &[
            "def=128,true,4096,65536",
            "acc=true,false,true,true,true,true,true,true,true,true,true,10",
            "eq=false,true,true,true,false,false",
            "ints=[0,-1,1,-9223372036854775808,9223372036854775807]",
            "strict={\"a\":[null],\"b\":null},true,true",
            &format!("clamp={}", indent32.len()),
            "esc=true,true,\"\\u0000\\u001b\"",
            "par=OK|OVF@0:1:1|OVF@0:1:1|OK|DUP@12:1:13|DUP@7:1:8",
            "pb=EOF@0|TOK@0|UTF8@3:1:3",
        ],
    );
}


