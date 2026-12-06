//! Checker tests for D-57: opt-in structural equality (`implements Eq` / `HashEq`)
//! on structs and discriminated unions, float `Hash` rejection (`OXS-E0129`),
//! generic bounds (`Box<T extends Eq>`), recursive types, `Fix` edits, and `std/array`.
#![allow(clippy::pedantic)]

mod common;
use common::*;
use oxiscript_check::check_source;

fn apply_edits(src: &str, edits: &[oxiscript_syntax::TextEdit]) -> String {
    let mut es: Vec<(u32, u32, &str)> = edits
        .iter()
        .map(|e| (e.span.lo, e.span.hi, e.replacement.as_str()))
        .collect();
    es.sort_by_key(|x| (x.0, x.1));
    let mut out = String::new();
    let mut at = 0usize;
    for (lo, hi, rep) in es {
        let (lo, hi) = (lo as usize, hi as usize);
        out.push_str(&src[at..lo]);
        out.push_str(rep);
        at = hi;
    }
    out.push_str(&src[at..]);
    out
}

#[test]
fn accepts_derived_eq_and_hasheq_on_structs_unions_generics_and_recursion() {
    let cases = [
        // Basic struct with bare `implements Eq` and `implements Eq<S>`
        r#"
struct Point implements Eq {
  x: i32;
  y: i32;
}
struct PointExplicit implements Eq<PointExplicit> {
  x: i32;
  y: i32;
}
export function same(a: Point, b: Point, c: PointExplicit, d: PointExplicit): bool {
  return (a === b) && (a !== b) === false && a.equals(b) && (c === d);
}
"#,
        // Float fields allowed for `Eq` (IEEE semantics)
        r#"
struct Vec2f implements Eq {
  x: f64;
  y: f32;
}
type Measure implements Eq =
  | { kind: "exact"; v: f64 }
  | { kind: "approx"; v: f32 };
export function cmp(a: Vec2f, b: Vec2f, m1: Measure, m2: Measure): bool {
  return (a === b) && (m1 !== m2);
}
"#,
        // Discriminated union with `implements Eq` and `implements HashEq`, plus narrowed variants & nullable
        r#"
import { Map, Set, HashEq } from "std/collections";
type Shape implements HashEq =
  | { kind: "dot" }
  | { kind: "rect"; w: i32; h: i32 };
export function test(a: Shape, b: Shape | null): bool {
  const m = new Map<Shape, i32>();
  const s = new Set<Shape>();
  m.set(a, 1);
  s.add(a);
  const dot: Shape = { kind: "dot" };
  if (a.kind === "dot") {
    return a === dot;
  }
  return a === b || b === null;
}
"#,
        // Recursive union and recursive nullable struct
        r#"
type Tree implements Eq =
  | { kind: "leaf"; v: i32 }
  | { kind: "node"; left: Tree; right: Tree };
struct Node implements Eq {
  val: i32;
  next: Node | null;
}
export function eqTree(a: Tree, b: Tree, n1: Node, n2: Node): bool {
  return (a === b) && (n1 === n2);
}
"#,
        // Generic struct and generic union requiring `T extends Eq` / `T extends HashEq`
        r#"
import { Map } from "std/collections";
struct Box<T extends Eq> implements Eq {
  val: T;
}
struct KeyBox<T extends HashEq> implements HashEq {
  val: T;
}
type OptionBox<T extends Eq> implements Eq =
  | { kind: "some"; v: T }
  | { kind: "none" };
export function test(a: Box<f64>, b: Box<f64>, u1: OptionBox<i32>, u2: OptionBox<i32>): bool {
  const m = new Map<KeyBox<string>, i32>();
  m.set({ val: "hi" }, 1);
  return (a === b) && (u1 === u2) && m.has({ val: "hi" });
}
"#,
        // Struct with `implements Eq` and hand-written `equals` (or hand-written `hash`)
        r#"
import { Map, HashEq } from "std/collections";
struct CaseInsensitive implements HashEq<CaseInsensitive> {
  raw: string;
  equals(other: CaseInsensitive): bool {
    return this.raw === other.raw;
  }
  hash(): u64 {
    return this.raw.hash();
  }
}
export function test(a: CaseInsensitive, b: CaseInsensitive): bool {
  const m = new Map<CaseInsensitive, i32>();
  m.set(a, 1);
  return a === b && m.has(b);
}
"#,
        // Class keeps identity on `===` even with hand-written `equals`
        r#"
class Counter implements Eq<Counter> {
  n: i32 = 0;
  equals(other: Counter): bool {
    return this.n === other.n;
  }
}
export function test(a: Counter, b: Counter): bool {
  return (a === b) || a.equals(b);
}
"#,
        // `std/array` equals and clone
        r#"
import { equals, clone } from "std/array";
struct Pt implements Eq {
  x: i32;
  y: i32;
}
export function test(xs: Pt[]): bool {
  const ys = clone(xs);
  const zs = xs.clone();
  return equals(xs, ys) && equals(ys, zs);
}
"#,
    ];
    for (idx, src) in cases.iter().enumerate() {
        let c = check_source(src, &hosts());
        assert!(
            c.ok(),
            "case {idx} failed:\n{}\n--- src ---\n{src}",
            show(src)
        );
    }
}

#[test]
fn rejects_unsupported_eq_and_float_hash_with_expected_codes() {
    run_cases(&[
        (
            "struct_without_implements_eq",
            r#"struct Plain { x: i32; }
function f(a: Plain, b: Plain): bool {
  return a === b; //! E0110
}"#,
        ),
        (
            "union_without_implements_eq",
            r#"type U = { kind: "a" } | { kind: "b" };
function f(a: U, b: U): bool {
  return a !== b; //! E0110
}"#,
        ),
        (
            "array_eq_rejected",
            r#"function f(a: i32[], b: i32[]): bool {
  return a === b; //! E0110
}"#,
        ),
        (
            "struct_with_manual_equals_without_implements_eq",
            r#"struct S {
  x: i32;
  equals(o: S): bool { return this.x === o.x; }
}
function f(a: S, b: S): bool {
  return a === b; //! E0110
}"#,
        ),
        (
            "float_f64_in_derived_hash",
            r#"struct Bad implements HashEq {
  x: f64; //! E0129
}"#,
        ),
        (
            "float_f32_in_derived_hash_only",
            r#"struct Bad implements Hash {
  x: f32; //! E0129
}"#,
        ),
        (
            "float_in_array_in_derived_hash",
            r#"struct Bad implements HashEq {
  xs: f64[]; //! E0129
}"#,
        ),
        (
            "float_in_union_derived_hash",
            r#"type U implements HashEq =
  | { kind: "ok"; n: i32 }
  | { kind: "bad"; f: f64 }; //! E0129"#,
        ),
        (
            "generic_hash_instantiated_with_float",
            r#"struct Box<T extends HashEq> implements HashEq {
  val: T;
}
function f(): Box<f64> { //! E0129
  const b: Box<f64> = { val: 1.0 }; //! E0129
  return b;
}"#,
        ),
        (
            "generic_struct_missing_eq_bound",
            r#"struct Box<T> implements Eq { //! E0117
  val: T;
}"#,
        ),
        (
            "generic_union_missing_eq_bound",
            r#"type Opt<T> implements Eq = { kind: "some"; v: T } | { kind: "none" }; //! E0117"#,
        ),
        (
            "generic_struct_instantiated_with_non_eq",
            r#"struct NoEq { x: i32; }
struct Box<T extends Eq> implements Eq {
  val: T;
}
function f(a: Box<NoEq>, b: Box<NoEq>): bool { //! E0117 E0117
  return a === b;
}"#,
        ),
        (
            "struct_with_non_eq_field",
            r#"struct Inner { x: i32; }
struct Outer implements Eq { //! E0117
  inner: Inner;
}"#,
        ),
        (
            "struct_with_plain_class_field",
            r#"class Plain {}
struct Outer implements Eq { //! E0117
  c: Plain;
}"#,
        ),
        (
            "struct_with_fn_field",
            r#"struct FnHolder implements Eq { //! E0117
  f: (x: i32) => i32;
}"#,
        ),
        (
            "non_union_type_alias_implements",
            r#"type Num implements Eq = i32; //! E0123"#,
        ),
    ]);
}

#[test]
fn e0110_fix_adds_implements_eq_and_makes_program_pass() {
    let cases = [
        // Plain struct
        "struct Pt {\n  x: i32;\n  y: i32;\n}\nexport function same(a: Pt, b: Pt): bool {\n  return a === b;\n}\n",
        // Generic struct that already has `<T extends Eq>`
        "struct Box<T extends Eq> {\n  val: T;\n}\nexport function same(a: Box<i32>, b: Box<i32>): bool {\n  return a === b;\n}\n",
        // Struct that already implements another interface
        "interface Tagged { tag(): i32; }\nstruct Item implements Tagged {\n  id: i32;\n  tag(): i32 { return this.id; }\n}\nexport function same(a: Item, b: Item): bool {\n  return a === b;\n}\n",
        // Plain discriminated union
        "type Shape = { kind: \"c\"; r: f64 } | { kind: \"s\"; w: i32 };\nexport function same(a: Shape, b: Shape): bool {\n  return a === b;\n}\n",
    ];
    for (idx, src) in cases.iter().enumerate() {
        let c1 = check_source(src, &hosts());
        let d = c1
            .errors()
            .find(|d| d.code == "OXS-E0110")
            .unwrap_or_else(|| panic!("case {idx}: expected OXS-E0110, got {:?}", c1.diagnostics));
        assert_eq!(d.fixes.len(), 1, "case {idx}: expected 1 fix, got {:?}", d.fixes);
        assert!(
            !d.fixes[0].edits.is_empty(),
            "case {idx}: expected concrete edits in fix {:?}",
            d.fixes[0]
        );
        let fixed = apply_edits(src, &d.fixes[0].edits);
        assert!(
            fixed.contains("implements") && fixed.contains("Eq"),
            "case {idx}: fix did not add implements Eq:\n{fixed}"
        );
        let c2 = check_source(&fixed, &hosts());
        assert!(
            c2.ok(),
            "case {idx}: fixed code failed check:\n{}\n--- fixed ---\n{fixed}",
            show(&fixed)
        );
    }

    // Array `===` offers advice pointing to std/array equals
    let arr_src = "export function same(a: i32[], b: i32[]): bool {\n  return a === b;\n}\n";
    let ca = check_source(arr_src, &hosts());
    let da = ca.errors().find(|d| d.code == "OXS-E0110").unwrap();
    assert_eq!(da.fixes.len(), 1);
    assert!(da.fixes[0].edits.is_empty());
    assert!(da.fixes[0].title.contains("std/array"));
    assert!(da.fixes[0].title.contains("equals"));
}

#[test]
fn generic_missing_eq_bound_diagnostic_explains_bound() {
    let src = "struct Box<T> implements Eq {\n  val: T;\n}\n";
    let c = check_source(src, &hosts());
    let d = c.errors().find(|d| d.code == "OXS-E0117").unwrap();
    assert!(
        d.message.contains("Eq") && d.message.contains("T extends Eq"),
        "expected helpful bound hint in message: {}",
        d.message
    );
}
