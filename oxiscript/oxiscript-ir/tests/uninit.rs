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

/// BAD ACTOR R2: the placeholder may only be released or passed on as a branch argument; any read is rejected.
#[test]
fn uninit_is_never_read() {
    let cell = format!("{HEAD}type C = struct {{ v: ref P }}\nfunc @f() -> void {{\nentry:\n  %a: ref P = uninit\n  %c: ref C = alloc C\n  setfield.init C.v %c, %a\n  release %c\n  ret\n}}\n");
    assert!(!msgs(&cell).iter().any(|x| x.contains("placeholder")), "{:#?}", msgs(&cell));
    let ok = format!("{HEAD}func @f(%c: bool) -> i32 {{\nentry:\n  %a: ref P = uninit\n  br_if %c, j(%a), k()\nk:\n  release %a\n  %b: ref P = alloc P\n  br j(%b)\nj(%x: ref P):\n  release %x\n  %r: i32 = const 0\n  ret %r\n}}\n");
    assert!(!msgs(&ok).iter().any(|x| x.contains("placeholder")), "{:#?}", msgs(&ok));
    for body in [
        "  %v: i32 = getfield P.x %a\n  release %a\n  ret",
        "  retain %a\n  release %a\n  release %a\n  ret",
        "  %z: i32 = const 1\n  setfield P.x %a, %z\n  ret",
        "  call @g(%a)\n  ret",
    ] {
        let src = format!("{HEAD}func @g(%p: ref P) -> void {{\nentry:\n  ret\n}}\nfunc @f() -> void {{\nentry:\n  %a: ref P = uninit\n{body}\n}}\n");
        let m = msgs(&src);
        assert!(m.iter().any(|x| x.contains("placeholder %a is read")), "{body}: {m:#?}");
    }
    let src = format!("{HEAD}func @f() -> ref P {{\nentry:\n  %a: ref P = uninit\n  ret %a\n}}\n");
    assert!(msgs(&src).iter().any(|x| x.contains("placeholder %a is read")), "{:#?}", msgs(&src));
}
