//! 8.S5 round R2, BA-3: `null` is only for nullable types; the placeholder of `let x: T;` is the `uninit` op.
use oxiscript_ir::*;

fn msgs(src: &str) -> Vec<String> {
    let m = parse_module(src).unwrap_or_else(|e| panic!("{e}"));
    verify(&m).into_iter().map(|e| e.to_string()).collect()
}

const HEAD: &str = "oxiir 1\nmodule \"x\"\ntype P = struct { x: i32 }\n";

#[test]
fn null_of_a_non_null_reference_is_rejected() {
    let m = msgs(&format!("{HEAD}func @f() -> void {{\nentry:\n  %a: ref P = null\n  ret\n}}\n"));
    assert!(m.iter().any(|x| x.contains("nullable result type")), "{m:#?}");
    let m = msgs(&format!("{HEAD}func @f() -> void {{\nentry:\n  %a: str = null\n  ret\n}}\n"));
    assert!(m.iter().any(|x| x.contains("nullable result type")), "{m:#?}");
    let m = msgs(&format!("{HEAD}func @f() -> void {{\nentry:\n  %a: i32 = null\n  ret\n}}\n"));
    assert!(m.iter().any(|x| x.contains("nullable result type")), "{m:#?}");
    // still fine for a nullable
    assert_eq!(msgs(&format!("{HEAD}func @f() -> void {{\nentry:\n  %a: ref P? = null\n  ret\n}}\n")), Vec::<String>::new());
}

#[test]
fn uninit_is_for_non_null_refs_and_closures_only() {
    assert_eq!(msgs(&format!("{HEAD}func @f() -> void {{\nentry:\n  %a: ref P = uninit\n  release %a\n  ret\n}}\n")), Vec::<String>::new());
    for ty in ["i32", "str", "ref P?", "[i32]"] {
        let m = msgs(&format!("{HEAD}func @f() -> void {{\nentry:\n  %a: {ty} = uninit\n  ret\n}}\n"));
        assert!(m.iter().any(|x| x.contains("`uninit` needs")), "{ty}: {m:#?}");
    }
}

#[test]
fn uninit_round_trips() {
    let src = format!("{HEAD}func @f() -> void {{\nentry:\n  %a: ref P = uninit\n  release %a\n  ret\n}}\n");
    let m = parse_module(&src).expect("parse");
    let text = print_module(&m);
    assert!(text.contains("%a: ref P = uninit"), "{text}");
    assert_eq!(print_module(&parse_module(&text).expect("reparse")), text);
}
