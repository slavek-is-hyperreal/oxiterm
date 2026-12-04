#![allow(clippy::format_push_string)]
//! 8.S5 round R2: checker side of the language fixes from R1.
mod common;
use common::*;

fn ok(src: &str) {
    assert_eq!(codes(src), Vec::<(String, u32)>::new(), "{}", show(src));
}

#[test]
fn index_accepts_every_integer_type_only() {
    for ty in ["i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64"] {
        ok(&format!("function f(i: {ty}): i32 {{\n  const a: i32[] = [1];\n  a[i] = 2;\n  return a[i];\n}}"));
    }
    for ty in ["f64", "f32", "bool", "string"] {
        let c = codes(&format!("function f(i: {ty}): i32 {{\n  const a: i32[] = [1];\n  return a[i];\n}}"));
        assert!(!c.is_empty(), "{ty} must not index");
    }
    // a negative literal is still rejected, a suffixed literal is fine
    ok("function f(): i32 {\n  const a: i32[] = [1];\n  return a[0u8];\n}");
    assert_eq!(codes("function f(): i32 {\n  const a: i32[] = [1];\n  return a[-1];\n}").len(), 1);
}
