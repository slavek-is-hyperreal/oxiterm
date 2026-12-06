//! Tests for Step 1 (std module resolution) and Step 2 (`@intrinsic` gating and std/math).

use oxiscript_check::{check_program, check_source, CheckOptions, MapLoader};

fn opts() -> CheckOptions {
    CheckOptions::default()
}

#[test]
fn std_modules_resolve_with_check_source_and_all_std_files_check_cleanly() {
    let src = r#"
import * as m from "std/math";
import * as s from "std/string";
import * as a from "std/array";
import * as r from "std/result";
import * as c from "std/collections";
import * as dt from "std/date";
import * as csv from "std/csv";
import * as enc from "std/encoding";
import * as rnd from "std/random";
import * as re from "std/regex";
import * as js from "std/js";
import * as j from "std/json";

export function test(x: f64): f64 {
  const _a = s.isEmpty("");
  const _b = a.isEmpty([1, 2]);
  const _c = r.isOk(Ok<i32, string>(1));
  const _d = dt.isLeapYear(2024);
  const _e = csv.detectDelimiter("a,b\n1,2");
  const _enc = enc.utf16Length("ok");
  const _rnd = rnd.seedRng(1u64);
  const _re = re.escape("a+b");
  const _json = j.escapeString("hi");
  const _js = js.jsRound(x);
  return m.sqrt(m.abs(x)) + m.PI + _js;
}
"#;
    let ck = check_source(src, &opts());
    assert!(ck.ok(), "diagnostics: {:?}", ck.diagnostics);
}

#[test]
fn unknown_std_module_gives_clear_diagnostic() {
    let ck = check_source("import { foo } from \"std/nope\";\n", &opts());
    assert!(!ck.ok());
    let d = ck.errors().next().expect("expected error");
    assert_eq!(d.code, "OXS-E0302");
    assert!(
        d.message.contains("unknown standard library module") && d.message.contains("std/math"),
        "unexpected message: {}",
        d.message
    );
}

#[test]
fn user_cannot_shadow_std_module_via_loader() {
    let mut loader = MapLoader::default();
    loader.0.insert(
        "std/math".to_string(),
        "export function hacked(): i32 { return 1; }\n".to_string(),
    );
    let ck = check_program(
        "main",
        "import { hacked } from \"std/math\";\n",
        &mut loader,
        &opts(),
    );
    assert!(!ck.ok(), "loader must not shadow std/math");
    assert!(ck.errors().any(|d| d.code == "OXS-E0302"));
}

#[test]
fn intrinsic_attribute_is_rejected_in_user_code() {
    let src = "@intrinsic(\"sqrt\")\nexport function mySqrt(x: f64): f64 { return x; }\n";
    let ck = check_source(src, &opts());
    assert!(!ck.ok());
    let d = ck.errors().next().expect("expected error");
    assert_eq!(d.code, "OXS-E0123");
    assert!(
        d.message.contains("@intrinsic") && d.message.contains("standard library"),
        "unexpected message: {}",
        d.message
    );
}

#[test]
fn intrinsic_attribute_cannot_be_forged_by_entry_name() {
    let src = "@intrinsic(\"sqrt\")\nexport function mySqrt(x: f64): f64 { return x; }\n";
    let mut loader = MapLoader::default();
    let ck = check_program("std/math", src, &mut loader, &opts());
    assert!(!ck.ok(), "entry module named std/math must not be trusted for @intrinsic");
    assert!(ck.errors().any(|d| d.code == "OXS-E0123"));
}

#[test]
fn missing_method_existing_in_std_suggests_import() {
    // S5-R1-04: xs.join(",") points to std/array, xs.sort() points to std/array sort*,
    // s.padStart(...) points to std/string, r.unwrapOr(...) points to std/result,
    // and bare parseInt("1") points to std/string.
    let c_join = check_source("export function f(xs: string[]): string { return xs.join(\",\"); }\n", &opts());
    let d_join = c_join.errors().find(|d| d.code == "OXS-E0108").expect("OXS-E0108");
    assert!(
        d_join.fixes.iter().any(|fx| fx.title.contains("std/array") && fx.title.contains("import { join }")),
        "missing std/array import hint: {d_join:?}"
    );

    let c_sort = check_source("export function f(xs: i32[]): i32[] { return xs.sort(); }\n", &opts());
    let d_sort = c_sort.errors().find(|d| d.code == "OXS-E0108").expect("OXS-E0108");
    assert!(
        d_sort.fixes.iter().any(|fx| fx.title.contains("std/array") && fx.title.contains("sortBy")),
        "missing std/array sort hint: {d_sort:?}"
    );

    let c_pad = check_source("export function f(s: string): string { return s.padStart(4, \"0\"); }\n", &opts());
    let d_pad = c_pad.errors().find(|d| d.code == "OXS-E0108").expect("OXS-E0108");
    assert!(
        d_pad.fixes.iter().any(|fx| fx.title.contains("std/string") && fx.title.contains("import { padStart }")),
        "missing std/string import hint: {d_pad:?}"
    );

    let c_res = check_source("export function f(r: Result<i32, string>): i32 { return r.unwrapOr(0); }\n", &opts());
    let d_res = c_res.errors().find(|d| d.code == "OXS-E0108").expect("OXS-E0108");
    assert!(
        d_res.fixes.iter().any(|fx| fx.title.contains("std/result") && fx.title.contains("import { unwrapOr }")),
        "missing std/result import hint: {d_res:?}"
    );

    let c_pi = check_source("export function f(s: string): Result<i64, string> { return parseInt(s); }\n", &opts());
    let d_pi = c_pi.errors().find(|d| d.code == "OXS-E0300").expect("OXS-E0300");
    assert!(
        d_pi.fixes.iter().any(|fx| fx.title.contains("std/string") && fx.title.contains("import { parseInt }")),
        "missing std/string parseInt hint: {d_pi:?}"
    );
}
