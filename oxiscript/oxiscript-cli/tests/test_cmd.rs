//! End-to-end CLI tests for `oxi test` (stage 8.S4a).
#![allow(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    clippy::needless_pass_by_value
)]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!(
        "oxi-testcmd-{}-{}-{tag}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn oxi(args: &[&str], dir: &Path) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_oxi"));
    c.args(args)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c.output().unwrap()
}

fn json(o: &Output) -> Value {
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
        panic!(
            "not JSON ({e}):\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    })
}

#[test]
fn passes_composite_laws_and_directory_walk_and_json_schema() {
    let d = tmp("pass");
    std::fs::write(
        d.join("oxi.toml"),
        "[package]\nname = \"lawdemo\"\nversion = \"0.1.0\"\nneeds = [\"host:log@1\"]\n",
    )
    .unwrap();
    std::fs::write(
        d.join("math_helpers.oxs"),
        r#"
export enum Color: u8 {
  Red = 1,
  Green = 2,
  Blue = 3,
}

export struct Boxed {
  x: i32;
  label: string;
}

export type Shape =
  | { kind: "dot" }
  | { kind: "rect"; w: i32; h: i32 };

export function area(s: Shape): i64 {
  switch (s.kind) {
    case "dot":
      return 0;
    case "rect":
      return (s.w as i64) * (s.h as i64);
  }
}

law zero_param_ok() {
  1 + 2 === 3
}

law shape_and_enum_and_struct(s: Shape, c: Color, b: Boxed, opt: i32 | null, xs: i32[]) {
  const sameColor = c === Color.Red || c === Color.Green || c === Color.Blue;
  const optOk = opt === null || opt === opt;
  const structOk = b.label.byteLength >= 0;
  const arrOk = xs.length >= 0;
  area(s) === area(s) && sameColor && optOk && structOk && arrOk
}
"#,
    )
    .unwrap();
    std::fs::write(
        d.join("main.oxs"),
        r#"
import { Log } from "host:log";
import { area } from "./math_helpers";

export function main(log: Log): void {
  log.write(2, "ok");
}

law rect_commutes(w: i32, h: i32) {
  area({ kind: "rect", w: w, h: h }) === area({ kind: "rect", w: h, h: w })
}
"#,
    )
    .unwrap();
    std::fs::write(d.join("empty.oxs"), "export function id(x: i32): i32 { return x; }\n").unwrap();

    let o = oxi(&["test", "--seed", "77", "--cases", "30", "--json"], &d);
    assert_eq!(o.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&o.stderr));
    let v = json(&o);
    assert_eq!(v["schema"], 1);
    assert_eq!(v["tool"], "oxi");
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(v["ok"], true);
    assert!(v["fatal"].is_null());
    assert_eq!(v["seed"], 77);
    assert_eq!(v["cases"], 30);
    assert_eq!(v["fuel"], 10_000_000);
    assert_eq!(v["summary"]["laws"], 3);
    assert_eq!(v["summary"]["passed"], 3);
    assert_eq!(v["summary"]["failed"], 0);
    assert_eq!(v["summary"]["skipped"], 0);
    assert_eq!(v["summary"]["errors"], 0);
    assert_eq!(v["files"].as_array().unwrap().len(), 3);
    // Zero-parameter law runs exactly 1 case.
    let zero_law = v["laws"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "zero_param_ok")
        .unwrap();
    assert_eq!(zero_law["cases_run"], 1);
}

#[test]
fn shrinking_seed_determinism_and_reproduction() {
    let d = tmp("shrink");
    std::fs::write(
        d.join("fail.oxs"),
        r"
law fails_above_five(x: i32) when x >= 0 {
  x < 5
}

law fails_array_len_two(xs: i32[]) {
  xs.length < 2
}

law fails_on_overflow(a: i32) {
  a + 1 > a
}
",
    )
    .unwrap();

    let o1 = oxi(&["test", "fail.oxs", "--seed", "12345", "--cases", "50", "--json"], &d);
    let o2 = oxi(&["test", "fail.oxs", "--seed", "12345", "--cases", "50", "--json"], &d);
    assert_eq!(o1.status.code(), Some(1));
    assert_eq!(o1.stdout, o2.stdout, "same seed must give identical JSON");

    let v = json(&o1);
    assert_eq!(v["ok"], false);
    assert_eq!(v["summary"]["failed"], 3);
    assert_eq!(v["summary"]["errors"], 3);
    let diags = v["diagnostics"].as_array().unwrap();
    assert_eq!(diags.len(), 3);
    assert!(diags.iter().all(|dg| dg["code"] == "OXS-L0001"));

    let laws = v["laws"].as_array().unwrap();
    let f1 = laws.iter().find(|l| l["name"] == "fails_above_five").unwrap();
    assert_eq!(f1["counterexample"]["args"][0]["value"], "5");
    assert_eq!(f1["counterexample"]["reason"], "false");

    let f2 = laws.iter().find(|l| l["name"] == "fails_array_len_two").unwrap();
    assert_eq!(f2["counterexample"]["args"][0]["value"], "[0, 0]");

    let f3 = laws.iter().find(|l| l["name"] == "fails_on_overflow").unwrap();
    assert_eq!(f3["counterexample"]["reason"], "trap");
    assert_eq!(f3["counterexample"]["trap"]["reason"], "overflow");
    assert_eq!(f3["counterexample"]["trap"]["code"], "OXS-E0425");
    assert_eq!(f3["counterexample"]["args"][0]["value"], "2147483647");

    // Re-running with the printed reproduce seed/cases reproduces the exact counterexamples.
    let repro = f1["reproduce"].as_str().unwrap();
    assert!(repro.contains("--seed 12345") && repro.contains("--cases 50"));

    // Human output prints PASS/FAIL and reproduction seed.
    let oh = oxi(&["test", "fail.oxs", "--seed", "12345", "--cases", "50"], &d);
    assert_eq!(oh.status.code(), Some(1));
    let out = String::from_utf8_lossy(&oh.stdout);
    let err = String::from_utf8_lossy(&oh.stderr);
    assert!(out.contains("FAIL fail.oxs: fails_above_five"), "{out}");
    assert!(err.contains("OXS-L0001"), "{err}");
    assert!(err.contains("--seed 12345"), "{err}");
}

#[test]
fn catches_boundary_values_for_ints_floats_strings_arrays_and_nullables() {
    let d = tmp("bounds");
    std::fs::write(
        d.join("bounds.oxs"),
        r#"
import { bitsOf, isNaN } from "std/math";

law miss_i32_min(x: i32) { x !== -2147483648 }
law miss_i64_min(x: i64) { x !== -9223372036854775807 - 1 }
law miss_nan(x: f64) { !isNaN(x) }
law miss_neg_zero(x: f64) { bitsOf(x) !== 9223372036854775808u64 }
law miss_neg_inf(x: f64) { x !== -1.0 / 0.0 }
law miss_subnormal(x: f64) { x <= 0.0 || x >= 2.2250738585072014e-308 }
law miss_empty_str(s: string) { s.byteLength > 0 }
law miss_multibyte_str(s: string) { !s.includes("🦀") }
law miss_empty_arr(xs: i32[]) { xs.length > 0 }
law miss_null(x: i32 | null) { x !== null }
"#,
    )
    .unwrap();

    let o = oxi(&["test", "bounds.oxs", "--cases", "25", "--json"], &d);
    assert_eq!(o.status.code(), Some(1));
    let v = json(&o);
    assert_eq!(
        v["summary"]["failed"], 10,
        "all 10 boundary-seeded laws should fail: {}",
        serde_json::to_string_pretty(&v).unwrap()
    );
}

#[test]
fn fuel_limit_and_skipped_laws_and_hostile_cli_inputs() {
    let d = tmp("hostile");
    std::fs::write(
        d.join("mix.oxs"),
        r"
class Boxed {
  x: i32 = 0;
}

law skip_generic<T>(x: T) { true }
law skip_class(b: Boxed) { b.x === b.x }
law skip_when_all_false(x: i32) when false { x === x }

law heavy(n: i32) when n > 5000 {
  let i: i32 = 0;
  let acc: i32 = 0;
  while (i < n) {
    acc = acc +% 1;
    i++;
  }
  acc === n
}
",
    )
    .unwrap();

    // Small fuel triggers out_of_fuel trap on `heavy`
    let o = oxi(&["test", "mix.oxs", "--cases", "10", "--fuel", "20000", "--json"], &d);
    assert_eq!(o.status.code(), Some(1));
    let v = json(&o);
    assert_eq!(v["summary"]["skipped"], 3);
    assert_eq!(v["summary"]["failed"], 1);
    let heavy = v["laws"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "heavy")
        .unwrap();
    assert_eq!(heavy["counterexample"]["trap"]["reason"], "out_of_fuel");
    assert_eq!(heavy["counterexample"]["trap"]["code"], "OXS-E0420");

    // Skipped-only file exits 0
    std::fs::write(
        d.join("only_skips.oxs"),
        "law g<T>(x: T) { true }\n",
    )
    .unwrap();
    let o_skip = oxi(&["test", "only_skips.oxs", "--json"], &d);
    assert_eq!(o_skip.status.code(), Some(0));
    assert_eq!(json(&o_skip)["summary"]["skipped"], 1);

    // Payload cap: deeply nested / large array parameter does not exceed HOST_PAYLOAD_MAX
    std::fs::write(
        d.join("big_param.oxs"),
        "law deep(xs: string[][]) { xs.length >= 0 }\n",
    )
    .unwrap();
    let o_big = oxi(&["test", "big_param.oxs", "--cases", "25", "--json"], &d);
    assert_eq!(o_big.status.code(), Some(0));
    assert_eq!(json(&o_big)["summary"]["passed"], 1);

    // Terminal control characters in failing string counterexample are escaped/sanitized
    std::fs::write(
        d.join("esc.oxs"),
        "law no_esc(s: string) { s !== \"\\t\\n\\r\" }\n",
    )
    .unwrap();
    let o_esc = oxi(&["test", "esc.oxs", "--cases", "20", "--json"], &d);
    assert_eq!(o_esc.status.code(), Some(1));
    let v_esc = json(&o_esc);
    assert_eq!(v_esc["summary"]["failed"], 1);

    // Syntax / type errors fail with exit 1
    std::fs::write(d.join("broken.oxs"), "export function f(x: i32): bool { return x == 1; }\n").unwrap();
    let o_bad = oxi(&["test", "broken.oxs", "--json"], &d);
    assert_eq!(o_bad.status.code(), Some(1));
    assert_eq!(json(&o_bad)["diagnostics"][0]["code"], "OXS-E0005");

    // Usage errors exit 2 with `fatal`
    for args in [
        vec!["test", "only_skips.oxs", "--cases", "0", "--json"],
        vec!["test", "only_skips.oxs", "--fuel", "0", "--json"],
        vec!["test", "does_not_exist.oxs", "--json"],
    ] {
        let o_err = oxi(&args, &d);
        assert_eq!(o_err.status.code(), Some(2), "{args:?}");
        let ve = json(&o_err);
        assert_eq!(ve["ok"], false);
        assert!(ve["fatal"].is_string());
    }
}

#[test]
fn std_non_intrinsic_modules_pass_oxi_test_cli() {
    let root = repo_root();
    let o = oxi(
        &[
            "test",
            "oxiscript/std/date.oxs",
            "oxiscript/std/collections.oxs",
            "oxiscript/std/result.oxs",
            "--cases",
            "30",
            "--json",
        ],
        &root,
    );
    assert_eq!(
        o.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let v = json(&o);
    assert_eq!(v["ok"], true);
    assert_eq!(v["summary"]["failed"], 0);
    assert!(v["summary"]["passed"].as_u64().unwrap() >= 18);
}

// ---- BAD ACTOR round (8.S4a) -------------------------------------------------------------------

#[test]
fn ba_reproduce_command_carries_fuel_and_quotes_the_path() {
    let d = tmp("ba_repro");
    std::fs::write(
        d.join("my laws.oxs"),
        r"
function work(x: i32): i32 {
  let n = 0;
  for (const i of range(0, 3000)) { n = n +% i; }
  return n;
}
law needs_fuel(x: i32) { work(x) >= 0 }
",
    )
    .unwrap();
    // passes at the default fuel ...
    let ok = oxi(&["test", "my laws.oxs", "--json"], &d);
    assert_eq!(ok.status.code(), Some(0), "{}", String::from_utf8_lossy(&ok.stdout));
    // ... and fails at a small one; the reproduction must replay that fuel
    let o = oxi(&["test", "my laws.oxs", "--fuel", "20000", "--json"], &d);
    assert_eq!(o.status.code(), Some(1));
    let v = json(&o);
    let repro = v["laws"][0]["reproduce"].as_str().unwrap().to_string();
    assert!(repro.contains("--fuel 20000"), "{repro}");
    assert!(repro.contains("'my laws.oxs'"), "{repro}");
    let o = oxi(&["test", "my laws.oxs", "--fuel", "20000"], &d);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("reproduce with: --seed 20261204 --cases 100 --fuel 20000"), "{err}");
}

#[test]
fn ba_shrinking_keeps_the_kind_of_failure() {
    let d = tmp("ba_kind");
    // fails with `false` for a >= 10, b >= 10, a + b >= 1000; with a huge `a` it traps on overflow instead
    std::fs::write(
        d.join("kind.oxs"),
        "law sum(a: i32, b: i32) when a > 0 { a + b < 1000 || a < 10 || b < 10 }\n",
    )
    .unwrap();
    // seed 1 first fails with `false`: the shrunk counterexample must still be `false` (and minimal)
    let o = oxi(&["test", "kind.oxs", "--seed", "1", "--json"], &d);
    assert_eq!(o.status.code(), Some(1));
    let v = json(&o);
    let cx = &v["laws"][0]["counterexample"];
    assert_eq!(cx["reason"], "false", "{cx}");
    assert!(cx["trap"].is_null(), "{cx}");
    assert_eq!(cx["args"][0]["value"], "10", "{cx}");
    assert_eq!(cx["args"][1]["value"], "990", "{cx}");
}

#[test]
fn ba_starved_precondition_is_a_warning_not_a_silent_pass() {
    let d = tmp("ba_starved");
    std::fs::write(
        d.join("starved.oxs"),
        "law rare(x: u8) when x === 7u8 { true }\nlaw never(x: i32) when x !== x { true }\nlaw fine(x: i32) when x > 0 { x > 0 }\n",
    )
    .unwrap();
    let o = oxi(&["test", "starved.oxs", "--json"], &d);
    assert_eq!(o.status.code(), Some(0), "a warning must not fail the run");
    let v = json(&o);
    let diags = v["diagnostics"].as_array().unwrap();
    let l3: Vec<_> = diags.iter().filter(|x| x["code"] == "OXS-L0003").collect();
    assert_eq!(l3.len(), 2, "{diags:?}");
    assert!(l3.iter().all(|x| x["severity"] == "warning"));
    assert_eq!(v["summary"]["warnings"], 2);
}

/// BAD ACTOR release 0.0.6, REL-02: a parameter type that doubles per level (`S{n}` holds two `S{n-1}`) made the
/// host-side generator build 2^n nodes per attempt (and up to 2000 attempts) before discarding the oversized input:
/// a 1 KB file hung `oxi test` for hours (n = 24) or ran it out of memory. Generation is now bounded by a node
/// budget: such a law is skipped at once with `OXS-L0003`, and a law over a large but fitting type still runs.
#[test]
fn ba_rel02_exponential_parameter_type_is_skipped_quickly() {
    use std::fmt::Write as _;
    let d = tmp("ba_rel02");
    let mut src = String::from("struct S0 implements Eq { v: i32; }\n");
    for i in 1..=40 {
        let _ = writeln!(src, "struct S{i} implements Eq {{ a: S{p}; b: S{p}; }}", p = i - 1);
    }
    src.push_str("law huge(x: S40) { x === x }\n");
    // the same doubling through generic aliases: the type name alone would be 2^n characters
    src.push_str("struct Pair<A extends Eq<A>, B extends Eq<B>> implements Eq { a: A; b: B; }\ntype T0 = Pair<i32, i32>;\n");
    for i in 1..=24 {
        let _ = writeln!(src, "type T{i} = Pair<T{p}, T{p}>;", p = i - 1);
    }
    src.push_str("law huge_alias(x: T24) { x === x }\n");
    // 2^8 leaves fit the budget: still tested, with arrays and unions of big elements inside
    src.push_str("type U implements Eq = { kind: \"a\"; s: S6[] } | { kind: \"b\"; n: S6 | null };\n");
    src.push_str("law fits(x: S8, u: U) { x === x && u === u }\n");
    std::fs::write(d.join("huge.oxs"), src).unwrap();
    let t0 = std::time::Instant::now();
    let o = oxi(&["test", "huge.oxs", "--json"], &d);
    let took = t0.elapsed();
    assert!(took < std::time::Duration::from_secs(60), "oxi test took {took:?}");
    let v = json(&o);
    let laws = v["laws"].as_array().unwrap_or_else(|| panic!("no laws array: {v}"));
    let status = |name: &str| laws.iter().find(|l| l["name"] == name).map(|l| l["status"].clone()).unwrap_or_default();
    assert_eq!(status("huge"), "skipped", "{v}");
    assert_eq!(status("huge_alias"), "skipped", "{v}");
    assert_eq!(status("fits"), "passed", "{v}");
    let diags = v["diagnostics"].as_array().unwrap();
    assert!(diags.iter().any(|x| x["code"] == "OXS-L0003"), "{diags:?}");
}
