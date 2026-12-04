//! BAD ACTOR, 8.S5 round R2: checker side of the BA-5 follow-ups (duplicate labels of a nullable `switch`, the
//! `OXS-E0101` text naming the missing inner value).
mod common;
use common::*;

const ENUM: &str = "enum Color { Red, Green, Blue }\n";

/// BA-R2-04: a duplicate enum label or a second `case null` in a `switch` over `Color | null` was accepted silently
/// (the same label on a plain `Color` is `OXS-E0116`). Pre-existing on main.
#[test]
fn nullable_switch_duplicate_labels() {
    let dup = |body: &str| -> Vec<(String, u32)> {
        let src = format!("{ENUM}function f(c: Color | null): i32 {{\n  switch (c) {{\n{body}\n  }}\n}}");
        codes(&src)
    };
    assert_eq!(
        dup("    case Color.Red: return 1;\n    case Color.Red: return 2;\n    case Color.Green: return 3;\n    case Color.Blue: return 4;\n    case null: return 0;"),
        vec![("OXS-E0116".to_string(), 5)]
    );
    assert_eq!(
        dup("    case Color.Red: return 1;\n    case Color.Green: return 3;\n    case Color.Blue: return 4;\n    case null:\n    case null: return 0;"),
        vec![("OXS-E0116".to_string(), 8)]
    );
    // bool | null kept its duplicate check
    let src = "function f(b: bool | null): i32 {\n  switch (b) {\n    case true: return 1;\n    case true: return 2;\n    case false: return 3;\n    case null: return 0;\n  }\n}";
    assert_eq!(codes(src), vec![("OXS-E0116".to_string(), 4)], "{}", show(src));
}

/// BA-R2-05: the `OXS-E0101` text for `Color | null` / `bool | null` names the missing members instead of
/// "non-null values"; an open inner type keeps the old text.
#[test]
fn nullable_switch_names_missing_values() {
    let src = format!("{ENUM}function f(c: Color | null): i32 {{\n  let r = 0;\n  switch (c) {{\n    case Color.Red: r = 1;\n    case null: r = 2;\n  }}\n  return r;\n}}");
    let s = show(&src);
    assert!(s.contains("OXS-E0101") && s.contains("Color.Green, Color.Blue") && !s.contains("non-null"), "{s}");
    let src = "function f(b: bool | null): i32 {\n  let r = 0;\n  switch (b) {\n    case true: r = 1;\n    case null: r = 2;\n  }\n  return r;\n}";
    let s = show(src);
    assert!(s.contains("OXS-E0101") && s.contains("does not handle: false"), "{s}");
    let src = "function f(b: Color | null): i32 {\n  return switch (b) { case Color.Red: 1, case Color.Blue: 2, case null: 0, };\n}";
    let s = show(&format!("{ENUM}{src}"));
    assert!(s.contains("OXS-E0101") && s.contains("Color.Green"), "{s}");
    let src = "function f(n: i32 | null): i32 {\n  let r = 0;\n  switch (n) {\n    case 1: r = 1;\n    case null: r = 2;\n  }\n  return r;\n}";
    assert!(show(src).contains("non-null values"), "{}", show(src));
}

/// BA-R2-02 (checker side): a `never` operand next to a value records the coercion the lowering needs; the
/// programs stay accepted.
#[test]
fn never_operands_stay_accepted() {
    let src = "function fail(): never { while (true) {} }\nexport function f(k: i32): bool {\n  let h: i32 | null = null;\n  if (h !== null) { const _w: i32 | null = h + 1; return h === 5; }\n  if (k > 3) { return fail() === 5; }\n  return k < 2;\n}";
    assert_eq!(codes(src), Vec::<(String, u32)>::new(), "{}", show(src));
}
