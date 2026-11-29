#![allow(clippy::format_push_string, clippy::pedantic)]
//! BAD ACTOR for 8.Widen (D-37), checker side. `probe_widen_*` = attack held; `r_widen_*` = finding
//! (fails until fixed).
mod common;
use common::*;
use oxiscript_syntax::diag::apply_edits;

const TYPES: [&str; 10] = ["i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "f32", "f64"];

fn lossless(a: &str, b: &str) -> bool {
    let bits = |t: &str| t[1..].parse::<u32>().unwrap();
    let signed = |t: &str| t.starts_with('i');
    match (&a[..1], &b[..1]) {
        ("f", "f") => a == "f32" && b == "f64",
        ("f", _) => false,
        (_, "f") => {
            let mant = if b == "f32" { 24 } else { 53 };
            bits(a) - u32::from(signed(a)) <= mant
        }
        _ => {
            if a == b {
                return false;
            }
            match (signed(a), signed(b)) {
                (true, false) => false,
                _ => bits(b) > bits(a),
            }
        }
    }
}

fn errs(src: &str) -> Vec<String> {
    codes(src).into_iter().map(|c| c.0).filter(|c| c.starts_with("OXS-E")).collect()
}

fn refused_sites(a: &str, b: &str) -> Vec<(&'static str, String)> {
    vec![
        ("init", format!("function f(x: {a}): void {{\n  const y: {b} = x;\n}}")),
        ("return_expr", format!("function f(x: {a}, z: {a}): {b} {{\n  return x + z;\n}}")),
        ("arg", format!("function g(y: {b}): void {{}}\nfunction f(x: {a}): void {{\n  g(x);\n}}")),
        ("assign", format!("function f(x: {a}): void {{\n  let y: {b} = 0;\n  y = x;\n}}")),
    ]
}

/// Independent oracle (a second hand-written rule, not the checker's) over all 90 pairs and four
/// sites; every refused pair has an `as` fix that, applied, makes the program check clean.
#[test]
fn probe_widen_refused_pairs_keep_a_working_as_fix() {
    let mut bad = String::new();
    for a in TYPES {
        for b in TYPES {
            if a == b || lossless(a, b) {
                continue;
            }
            for (site, src) in refused_sites(a, b) {
                let c = check_source_for_fix(&src);
                let es: Vec<_> = c.iter().filter(|d| d.0 == "OXS-E0100" || d.0 == "OXS-E0110").collect();
                if es.is_empty() {
                    bad.push_str(&format!("{a}->{b} {site}: not refused\n{src}\n"));
                    continue;
                }
                // apply the first fix of the first error and recheck: it must not need a second round
                let (_, edits) = es[0];
                if let Some(edits) = edits {
                    let fixed = apply_edits(&src, edits).unwrap();
                    let left = errs(&fixed);
                    if !left.is_empty() {
                        bad.push_str(&format!("{a}->{b} {site}: fix leaves {left:?}\n{fixed}\n"));
                    }
                    if !fixed.contains(" as ") {
                        bad.push_str(&format!("{a}->{b} {site}: fix without `as`\n{fixed}\n"));
                    }
                } else {
                    bad.push_str(&format!("{a}->{b} {site}: no fix offered\n{src}\n"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "\n{bad}");
}

/// (code, first fix edits) of every error diagnostic.
fn check_source_for_fix(src: &str) -> Vec<(String, Option<Vec<oxiscript_syntax::diag::TextEdit>>)> {
    let c = oxiscript_check::check_source(src, &hosts());
    c.diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| (d.code.to_string(), d.fixes.first().map(|f| f.edits.clone())))
        .collect()
}

/// The oracle itself matches the 29-pair count of the decision.
#[test]
fn probe_widen_oracle_has_29_pairs() {
    let n = TYPES.iter().flat_map(|a| TYPES.iter().map(move |b| (a, b))).filter(|(a, b)| lossless(a, b)).count();
    assert_eq!(n, 29);
}

#[test]
fn probe_widen_return_of_a_sum_fix_parenthesises() {
    let src = "function f(a: i64, b: i64): f64 {\n  return a + b;\n}";
    let c = check_source_for_fix(src);
    let edits = c[0].1.clone().expect("a fix");
    let fixed = apply_edits(src, &edits).unwrap();
    // `as` binds looser than `+`, so `(a + b as f64)` is `((a + b) as f64)`: valid, and not `a + (b as f64)`
    assert!(errs(&fixed).is_empty(), "{fixed}");
}

#[test]
fn probe_widen_no_implicit_in_nullable_assignment_or_compound() {
    run_cases(&[
        ("nullable_assign", "function f(x: i32, p: i64 | null): void {\n  let y: i64 | null = p;\n  y = x; //! E0100\n}"),
        ("nullable_arg", "function g(a: i64 | null): void {}\nfunction f(x: i32): void {\n  g(x); //! E0100\n}"),
        ("compound_array", "function f(a: i64[], n: i32): void {\n  a[0] += n; //! E0110\n}"),
        ("index_position", "function f(a: i64[], u: u8): i64 {\n  return a[u]; //! E0100\n}"),
        ("enum_to_int", "enum Color { Red, Green }\nfunction f(c: Color): i64 {\n  return c; //! E0100\n}"),
        ("iface_ret", "interface I { m(): i64; }\nclass C implements I { //! E0117\n  m(): i32 { return 1; }\n}"),
        ("iface_param", "interface J { m(x: i32): void; }\nclass D implements J { //! E0117\n  m(x: i64): void {}\n}"),
        (
            "fn_value_ret",
            "function f(g: () => i32): () => i64 {\n  return g; //! E0100\n}",
        ),
        ("fn_value_param", "function f(g: (x: i64) => void): (x: i32) => void {\n  return g; //! E0100\n}"),
        ("let_infers_source", "function f(x: i32): void {\n  let w: i32 = 1;\n  w = 2i64; //! E0100\n}"),
        ("var_keeps_type", "function f(x: i32, k: i64): void {\n  let y = x;\n  y = k; //! E0100\n}"),
        ("const_keeps_type", "function f(x: i32): i64 {\n  const y = x;\n  const z: i32 = y;\n  return y + 1i64; //! E0110\n}"),
        ("two_generics", "function pick<T>(a: T, b: T): T { return a; }\nfunction f(x: u8, y: i32): i32 {\n  return pick(x, y); //! E0100\n}"),
        ("result_err", "function f(n: i32): Result<i32, i64> {\n  const e: i32 = 1;\n  return Err(e); //! E0100\n}"),
    ]);
}

#[test]
fn probe_widen_flow_type_after_widening_assignment() {
    // after `y = x` the local stays i64: i32-only operations must not apply to it
    run_cases(&[(
        "stays_i64",
        "function f(x: i32, k: i32): i32 {\n  let y: i64 = 0i64;\n  y = x;\n  return y + k; //! E0110\n}",
    )]);
    assert_ok("function f(x: i32): i64 {\n  let y: i64 = 0i64;\n  y = x;\n  y = y * 3000000000i64;\n  return y;\n}");
}

// ---------------------------------------------------------------- findings

/// LOW (inconsistency): the stage notes say `id<i64>(n)` is refused ("no widening into an explicit
/// type argument") and it is, but the same widening into an explicit type argument of a generic
/// class (constructor and method) is accepted, because the `solve` test only looks at parameters
/// still being inferred at that call. Runtime is correct (lossless), so pick one rule and document it.
#[test]
fn r_widen_explicit_class_type_argument_is_not_a_widening_site() {
    run_cases(&[
        (
            "free_fn_refused",
            "function id<T>(a: T): T { return a; }\nfunction f(x: i32): i64 {\n  return id<i64>(x); //! E0100\n}",
        ),
        (
            "class_ctor",
            "class Box<T> { v: T; constructor(v: T) { this.v = v; } }\nfunction f(x: u32): void {\n  const b = new Box<i64>(x); //! E0100\n}",
        ),
        (
            "class_method",
            "class Box<T> { v: T; constructor(v: T) { this.v = v; } set(v: T): void { this.v = v; } }\nfunction f(x: u32, b: Box<i64>): void {\n  b.set(x); //! E0100\n}",
        ),
    ]);
}

/// LOW (inconsistency): `ap(n, (t) => t)` with an expected `i64` infers `U = i64` from the expected
/// type, then the closure result (an `i32`) widens into it; likewise `a.map((v) => v)` into `i64[]`.
/// That is widening into an inferred type argument, which `mk(n)` -> `i64[]` and `pick(x, y)` refuse.
#[test]
fn r_widen_closure_result_into_inferred_type_argument() {
    run_cases(&[
        (
            "ap",
            "function ap<T, U>(x: T, f: (t: T) => U): U { return f(x); }\nfunction f(n: i32): i64 {\n  return ap(n, (t) => t); //! E0100\n}",
        ),
        (
            "map",
            "function f(a: i32[]): i64[] {\n  return a.map((v) => v); //! E0100\n}",
        ),
    ]);
}

/// MEDIUM (design hazard, silent): `const mean: f64 = total / count` with `i32` operands used to be
/// an `OXS-E0100` that made the author write `as`; now it compiles and does INTEGER division
/// (7/2 -> 3.0), the opposite of what a TypeScript author means. The decision (no promotion inside
/// operators) is intact, but the new silence hides a logic error. Suggested fix: a warning
/// (new `OXS-W....`, append-only registry) when the whole right side of a widening is an integer
/// `/` or `%`, or an integer `*`/`+`/`-` into a float or a wider integer (it can still overflow in
/// the source type), with an `as` fix on the operands.
#[test]
fn r_widen_integer_division_into_float_gives_no_warning() {
    for src in [
        "function f(a: i32, b: i32): f64 {\n  const m: f64 = a / b;\n  return m;\n}",
        "function f(a: i32, b: i32): f64 {\n  return a / b;\n}",
        "function f(a: i32, b: i32): i64 {\n  return a * b;\n}",
    ] {
        let c = oxiscript_check::check_source(src, &hosts());
        assert!(c.diagnostics.iter().any(|d| !d.is_error() && d.code != "OXS-W0001" && d.code != "OXS-W0004"), "no warning for the silent integer operation:\n{src}");
    }
}

/// LOW (diagnostic quality): `c ? n : k` with `n: i32`, `k: i64` into an `i64` joins to the first
/// arm's `i32` and the fix says `k as i32`, i.e. it NARROWS the wider arm (it can lose range, and
/// it is flagged maybe-incorrect). The right repair is `n as i64`. The root is the pre-existing
/// join-to-first-arm rule; the widening stage makes the narrowing fix compile clean in one step, so
/// an agent now applies it. Same for `a ?? k` with `a: i32 | null`.
#[test]
fn r_widen_ternary_fix_narrows_the_wider_arm() {
    for src in [
        "function f(c: bool, n: i32, k: i64): i64 {\n  const x: i64 = c ? n : k;\n  return x;\n}",
        "function f(a: i32 | null, k: i64): i64 {\n  return a ?? k;\n}",
    ] {
        let d = check_source_for_fix(src);
        assert!(!d.is_empty(), "expected a refusal:\n{src}");
        let edits = d[0].1.clone().expect("a fix");
        let fixed = apply_edits(src, &edits).unwrap();
        assert!(!fixed.contains("k as i32"), "the fix narrows the i64 arm:\n{fixed}");
    }
}
