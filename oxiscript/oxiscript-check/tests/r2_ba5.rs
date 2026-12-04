#![allow(clippy::format_push_string)]
//! 8.S5 round R2, BA-5: a `switch` over `enum | null` or `bool | null` that names every value plus `null` is
//! exhaustive; a missing value is still `OXS-E0101`.
mod common;
use common::*;

fn ok(src: &str) {
    assert_eq!(codes(src), Vec::<(String, u32)>::new(), "{}", show(src));
}

fn e0101(src: &str, line: u32) {
    // the missing return that follows from a non-exhaustive switch may be reported too
    let c: Vec<_> = codes(src).into_iter().filter(|(c, _)| c != "OXS-E0114").collect();
    assert_eq!(c, vec![("OXS-E0101".to_string(), line)], "{}", show(src));
}

const ENUM: &str = "enum Color { Red, Green, Blue }\n";

#[test]
fn enum_or_null_all_values_and_null() {
    ok(&format!("{ENUM}function f(c: Color | null): i32 {{\n  switch (c) {{\n    case Color.Red: return 1;\n    case Color.Green: return 2;\n    case Color.Blue: return 3;\n    case null: return 0;\n  }}\n}}"));
    // grouped labels, null first
    ok(&format!("{ENUM}function f(c: Color | null): i32 {{\n  switch (c) {{\n    case null:\n    case Color.Red: return 1;\n    case Color.Green:\n    case Color.Blue: return 2;\n  }}\n}}"));
    ok("function f(b: bool | null): i32 {\n  switch (b) {\n    case true: return 1;\n    case false: return 2;\n    case null: return 0;\n  }\n}");
    // a default still works, also with everything named
    ok(&format!("{ENUM}function f(c: Color | null): i32 {{\n  switch (c) {{\n    case Color.Red: return 1;\n    case null: return 0;\n    default: return 9;\n  }}\n}}"));
}

#[test]
fn missing_value_is_still_e0101() {
    e0101(&format!("{ENUM}function f(c: Color | null): i32 {{\n  switch (c) {{\n    case Color.Red: return 1;\n    case Color.Green: return 2;\n    case null: return 0;\n  }}\n}}"), 3);
    e0101(&format!("{ENUM}function f(c: Color | null): i32 {{\n  switch (c) {{\n    case Color.Red: return 1;\n    case Color.Green: return 2;\n    case Color.Blue: return 3;\n  }}\n}}"), 3);
    e0101("function f(b: bool | null): i32 {\n  switch (b) {\n    case true: return 1;\n    case null: return 0;\n  }\n}", 2);
    e0101("function f(b: bool | null): i32 {\n  switch (b) {\n    case true: return 1;\n    case false: return 1;\n  }\n}", 2);
    // other inner types are open: all values cannot be named
    e0101("function f(n: i32 | null): i32 {\n  switch (n) {\n    case 1: return 1;\n    case null: return 0;\n  }\n}", 2);
}
