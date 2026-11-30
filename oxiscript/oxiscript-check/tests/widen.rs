#![allow(clippy::format_push_string)]
//! 8.Widen (D-37): implicit lossless numeric widening at an assignment, a call argument and a
//! `return`, and nowhere else. The allowed table below is written out by hand from the decision,
//! independently of the checker's own rule.
mod common;
use common::*;

const TYPES: [&str; 10] = ["i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "f32", "f64"];

/// The pairs D-37 allows, spelled out.
const ALLOWED: &[(&str, &str)] = &[
    ("i8", "i16"), ("i8", "i32"), ("i8", "i64"), ("i16", "i32"), ("i16", "i64"), ("i32", "i64"),
    ("u8", "u16"), ("u8", "u32"), ("u8", "u64"), ("u16", "u32"), ("u16", "u64"), ("u32", "u64"),
    ("u8", "i16"), ("u8", "i32"), ("u8", "i64"), ("u16", "i32"), ("u16", "i64"), ("u32", "i64"),
    ("f32", "f64"),
    ("i8", "f32"), ("i16", "f32"), ("u8", "f32"), ("u16", "f32"),
    ("i8", "f64"), ("i16", "f64"), ("i32", "f64"), ("u8", "f64"), ("u16", "f64"), ("u32", "f64"),
];

fn allowed(a: &str, b: &str) -> bool {
    ALLOWED.contains(&(a, b))
}

/// One program per site; `a` is the source type, `b` the target.
fn sites(a: &str, b: &str) -> Vec<(&'static str, String)> {
    vec![
        ("init", format!("function f(x: {a}): void {{\n  const y: {b} = x;\n}}")),
        ("assign", format!("function f(x: {a}): void {{\n  let y: {b} = 0;\n  y = x;\n}}")),
        ("field", format!("struct S {{ v: {b}; }}\nfunction f(x: {a}, s: S): void {{\n  s.v = x;\n}}")),
        ("arg", format!("function g(y: {b}): void {{}}\nfunction f(x: {a}): void {{\n  g(x);\n}}")),
        (
            "method_arg",
            format!("class C {{ m(y: {b}): void {{}} }}\nfunction f(x: {a}, c: C): void {{\n  c.m(x);\n}}"),
        ),
        (
            "ctor_arg",
            format!("class C {{ constructor(y: {b}) {{}} }}\nfunction f(x: {a}): void {{\n  const c = new C(x);\n}}"),
        ),
        ("return", format!("function f(x: {a}): {b} {{\n  return x;\n}}")),
        ("arrow_return", format!("function f(x: {a}): void {{\n  const h: () => {b} = () => x;\n}}")),
        ("default_param", format!("const K: {a} = 0;\nfunction f(y: {b} = K): void {{}}")),
        ("global_init", format!("const A: {a} = 0;\nconst B: {b} = A;")),
        ("field_init", format!("const K: {a} = 0;\nclass C {{ v: {b} = K; }}")),
    ]
}

#[test]
fn every_pair_at_every_site() {
    let mut bad = String::new();
    for a in TYPES {
        for b in TYPES {
            if a == b {
                continue;
            }
            for (site, src) in sites(a, b) {
                let got: Vec<String> = codes(&src).into_iter().map(|c| c.0).filter(|c| c.starts_with("OXS-E")).collect();
                let want: Vec<&str> = if allowed(a, b) { vec![] } else { vec!["OXS-E0100"] };
                if got != want {
                    bad.push_str(&format!("{a} -> {b} at {site}: want {want:?} got {got:?}\n{}\n", show(&src)));
                }
            }
        }
    }
    assert!(bad.is_empty(), "\n{bad}");
}

#[test]
fn allowed_table_has_29_pairs() {
    assert_eq!(ALLOWED.len(), 29);
}

#[test]
fn host_call_argument() {
    // `Log.write(level: i32, ..)`: a u8 level widens into the host parameter
    assert_ok(
        "import { Log } from \"host:log\";\nexport function main(log: Log): void {\n  const lv: u8 = 2u8;\n  log.write(lv, \"x\");\n}",
    );
    // i64 does not narrow into i32
    run_cases(&[(
        "host_narrow",
        "import { Log } from \"host:log\";\nexport function main(log: Log): void {\n  const lv: i64 = 2i64;\n  log.write(lv, \"x\"); //! E0100\n}",
    )]);
}

#[test]
fn never_inside_operators() {
    run_cases(&[
        ("add", "function f(a: i32, b: i64): i64 {\n  return a + b; //! E0110\n}"),
        ("add_float", "function f(a: i32, b: f64): f64 {\n  return a * b; //! E0110\n}"),
        ("compare", "function f(a: i32, b: i64): bool {\n  return a < b; //! E0110\n}"),
        ("equal", "function f(a: i32, b: i64): bool {\n  return a === b; //! E0110\n}"),
        ("compound", "function f(a: i64, b: i32): void {\n  let x: i64 = a;\n  x += b; //! E0110\n}"),
    ]);
}

#[test]
fn never_for_array_element_types() {
    run_cases(&[
        ("array_assign", "function f(a: i32[]): i64[] {\n  return a; //! E0100\n}"),
        ("array_init", "function f(a: i32[]): void {\n  const b: f64[] = a; //! E0100\n}"),
        ("array_arg", "function g(a: i64[]): void {}\nfunction f(a: i32[]): void {\n  g(a); //! E0100\n}"),
        ("array_lit_elem", "function f(n: i32): void {\n  const a: i64[] = [n]; //! E0100\n}"),
    ]);
}

#[test]
fn only_the_exact_value_type_widens() {
    run_cases(&[
        ("nullable", "function f(a: i32 | null): i64 | null {\n  return a; //! E0100\n}"),
        ("value_into_nullable", "function f(a: i32): i64 | null {\n  return a; //! E0100\n}"),
        ("object_field", "struct P { x: i64; }\nfunction f(n: i32): P {\n  return { x: n }; //! E0100\n}"),
    ]);
}

#[test]
fn generics_do_not_widen_into_a_type_argument() {
    run_cases(&[
        (
            "two_args",
            "function pick<T>(a: T, b: T): T { return a; }\nfunction f(x: i32, y: i64): i64 {\n  return pick(x, y); //! E0100\n}",
        ),
        (
            "expected_type",
            "function mk<T>(a: T): T[] { return [a]; }\nfunction f(x: i32): i64[] {\n  return mk(x); //! E0100\n}",
        ),
    ]);
    // a parameter type known before inference widens: explicit type arguments, an instantiated class
    assert_ok("function id<T>(a: T): T { return a; }\nfunction f(x: i32): i64 {\n  return id<i64>(x);\n}");
    // a non-generic parameter of a generic function still widens
    assert_ok("function g<T>(a: T, k: i64): T { return a; }\nfunction f(x: i32, k: i32): i32 {\n  return g(x, k);\n}");
}

#[test]
fn literals_and_narrowing_unchanged() {
    assert_ok("function f(): f64 {\n  const a: f64 = 1;\n  const b: i64 = 3;\n  return a;\n}");
    run_cases(&[
        ("lit_range", "function f(): void {\n  const x: u8 = 256; //! E0102\n}"),
        ("lit_float_int", "function f(): void {\n  const x: i32 = 1.5; //! E0100\n}"),
    ]);
}

#[test]
fn the_flow_type_of_a_widened_local_stays_declared() {
    assert_ok(
        "function f(x: i32): i64 {\n  let y: i64 = 0;\n  y = x;\n  return y + 1i64;\n}\nfunction g(x: i32): i64 {\n  let y: i64 = x;\n  return y + 1i64;\n}",
    );
}

#[test]
fn as_still_works_and_is_the_fix() {
    assert_ok("function f(n: i64): f64 {\n  return n as f64;\n}\nfunction g(n: i32): i64 {\n  return n as i64;\n}");
    let s = show("function f(n: i64): f64 {\n  return n;\n}");
    assert!(s.contains("OXS-E0100"), "{s}");
}

#[test]
fn other_expression_forms() {
    // refused: the value of `? :`, `??`, `Ok(..)` and array literals is not a widening site
    run_cases(&[
        ("cond", "function c(c: bool, a: i32, b: i64): i64 {\n  return c ? a : b; //! E0100\n}"),
        ("coalesce", "function c(a: i32 | null, b: i64): i64 {\n  return a ?? b; //! E0100\n}"),
        ("ok", "function c(n: i32): Result<i64, string> {\n  return Ok(n); //! E0100\n}"),
        ("array_literal", "function c(n: i32): i64[] {\n  return [n]; //! E0100\n}"),
    ]);
    // accepted: a call argument of a built-in method, and an element store (an assignment)
    assert_ok("function c(a: i64[], n: i32): void {\n  a.push(n);\n  a[0] = n;\n}");
}

fn apply_first_fix(src: &str, code: &str) -> String {
    let c = oxiscript_check::check_source(src, &hosts());
    let d = c.diagnostics.iter().find(|d| d.code == code).unwrap_or_else(|| panic!("no {code} in:\n{src}\n{}", show(src)));
    let edits = d.fixes.first().expect("a fix").edits.clone();
    oxiscript_syntax::diag::apply_edits(src, &edits).unwrap()
}

fn assert_clean(src: &str) {
    let c = oxiscript_check::check_source(src, &hosts());
    assert!(c.diagnostics.is_empty(), "{src}\n{}", show(src));
}

#[test]
fn w0006_integer_operation_widened_after_computing() {
    for (src, fixed) in [
        (
            "function f(a: i32, b: i32): f64 {\n  const m: f64 = a / b;\n  return m;\n}",
            "function f(a: i32, b: i32): f64 {\n  const m: f64 = (a as f64) / (b as f64);\n  return m;\n}",
        ),
        (
            "function f(a: i32, b: i32): i64 {\n  return a * b + 1;\n}",
            "function f(a: i32, b: i32): i64 {\n  return (a as i64) * (b as i64) + 1;\n}",
        ),
        (
            "function f(a: i32, b: i32): f64 {\n  return (a + b) % 3;\n}",
            "function f(a: i32, b: i32): f64 {\n  return ((a as f64) + (b as f64)) % 3;\n}",
        ),
        (
            "function g(x: i16): i16 { return x; }\nfunction f(a: i16): i32 {\n  return g(a) - a;\n}",
            "function g(x: i16): i16 { return x; }\nfunction f(a: i16): i32 {\n  return (g(a) as i32) - (a as i32);\n}",
        ),
        (
            "function f(x: i64, b: i32): f64 {\n  return (x as i32) / b;\n}",
            "function f(x: i64, b: i32): f64 {\n  return ((x as i32 as f64)) / (b as f64);\n}",
        ),
        (
            "function f(a: i32, b: i32): f64 {\n  return -a / b;\n}",
            "function f(a: i32, b: i32): f64 {\n  return -(a as f64) / (b as f64);\n}",
        ),
    ] {
        let got = apply_first_fix(src, "OXS-W0006");
        assert_eq!(got, fixed);
        assert_clean(&got);
    }
}

#[test]
fn w0006_not_for_plain_values_floats_or_explicit_wrapping() {
    for src in [
        "function f(a: i32): f64 {\n  return a;\n}",
        "function f(a: i32): i64 {\n  return 7;\n}",
        "function f(a: f32, b: f32): f64 {\n  return a * b;\n}",
        "function f(a: i32, b: i32): i64 {\n  return (a +% b);\n}",
        "function f(a: i32, b: i32): i64 {\n  return (a as i64) * (b as i64);\n}",
        "function f(a: i32, b: i32): bool {\n  return a / b === 1;\n}",
    ] {
        let c = oxiscript_check::check_source(src, &hosts());
        assert!(!c.diagnostics.iter().any(|d| d.code == "OXS-W0006"), "{src}\n{}", show(src));
    }
}

#[test]
fn f4_branch_fixes_widen_the_narrower_arm() {
    for (src, want) in [
        (
            "function f(c: bool, n: i32, k: i64): i64 {\n  const x: i64 = c ? n : k;\n  return x;\n}",
            Some("(n as i64)"),
        ),
        (
            "function f(c: bool, n: i32, k: i64): i64 {\n  const x: i64 = c ? k : n;\n  return x;\n}",
            Some("(n as i64)"),
        ),
        ("function f(c: bool, n: i32, k: u32): i64 {\n  const x: i64 = c ? n : k;\n  return x;\n}", None),
        ("function f(a: i32 | null, k: i64): i64 {\n  return a ?? k;\n}", None),
        ("function f(a: i64 | null, n: i32): i64 {\n  return a ?? n;\n}", Some("(n as i64)")),
    ] {
        let c = oxiscript_check::check_source(src, &hosts());
        let errs: Vec<_> = c.diagnostics.iter().filter(|d| d.is_error()).collect();
        for d in &errs {
            for f in &d.fixes {
                if f.edits.is_empty() {
                    continue;
                }
                let fixed = oxiscript_syntax::diag::apply_edits(src, &f.edits).unwrap();
                assert!(!fixed.contains("k as i32") && !fixed.contains("as i32)"), "narrowing fix:\n{fixed}");
                if let Some(w) = want {
                    assert!(fixed.contains(w), "{fixed}");
                }
            }
        }
        if want.is_some() {
            assert!(!errs.is_empty() && errs.iter().any(|d| d.fixes.iter().any(|f| !f.edits.is_empty())), "{src}");
        }
    }
}
