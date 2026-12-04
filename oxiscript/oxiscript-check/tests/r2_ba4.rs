#![allow(clippy::format_push_string)]
//! 8.S5 round R2, BA-4: what is accepted and what stays `OXS-E0110`.
mod common;
use common::*;

fn ok(src: &str) {
    assert_eq!(codes(src), Vec::<(String, u32)>::new(), "{}", show(src));
}

fn e0110(src: &str, line: u32) {
    assert_eq!(codes(src), vec![("OXS-E0110".to_string(), line)], "{}", show(src));
}

#[test]
fn null_narrowed_local_equals_plain_value() {
    ok("function f(x: i32 | null, y: i32): bool {\n  if (x === null) {\n    return x === y;\n  }\n  return false;\n}");
    ok("function f(x: string | null, y: string): bool {\n  if (x === null) {\n    return y !== x;\n  }\n  return false;\n}");
    ok("class C {}\nfunction f(x: C | null, y: C): bool {\n  if (x === null) {\n    return x === y;\n  }\n  return false;\n}");
    ok("enum E { A, B }\nfunction f(x: E | null): bool {\n  if (x === null) {\n    return x === E.A;\n  }\n  return false;\n}");
}

#[test]
fn still_rejected() {
    // the literal null against a non-null value is a mistake, not a narrowed variable
    e0110("function f(y: i32): bool {\n  return y === null;\n}", 2);
    e0110("function f(y: i32): bool {\n  return null === y;\n}", 2);
    // a narrowed field path keeps the old error (the lowering has no null value for it)
    e0110("struct S { f: string | null; }\nfunction f(s: S, y: string): bool {\n  if (s.f === null) {\n    return s.f === y;\n  }\n  return false;\n}", 4);
    // mixed types: the declared `i32 | null` against an `i64`, a string against a number, two classes
    e0110("function f(x: i32 | null, y: i64): bool {\n  if (x === null) {\n    return x === y;\n  }\n  return false;\n}", 3);
    e0110("function f(x: string | null): bool {\n  if (x === null) {\n    return x === 5;\n  }\n  return false;\n}", 3);
    e0110("class C {}\nclass D {}\nfunction f(x: C | null, y: D): bool {\n  if (x === null) {\n    return x !== y;\n  }\n  return false;\n}", 5);
    // no equality on a struct, narrowed null or not
    e0110("struct S { n: i32; }\nfunction f(x: S | null, y: S): bool {\n  if (x === null) {\n    return x === y;\n  }\n  return false;\n}", 4);
    // a non-null variable against a plain one of another type
    e0110("function f(x: i32, y: string): bool {\n  return x === y;\n}", 2);
}
