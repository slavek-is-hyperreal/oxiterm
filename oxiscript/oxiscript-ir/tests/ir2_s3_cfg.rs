#![allow(clippy::doc_markdown, clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 slice S3: V-CFG-3 (the reachable CFG is reducible) and its mutation test.
use oxiscript_ir::*;

const HDR: &str = "oxiir 2\nmodule \"t\"\n";

fn errs(src: &str) -> Vec<String> {
    let m = parse_module(src).unwrap_or_else(|e| panic!("{e}\n{src}"));
    verify(&m).into_iter().map(|e| e.to_string()).collect()
}

/// entry branches to `a` or `b`; with `mutate` they also branch to each other: a loop with two entries, the classic
/// irreducible shape. Every other rule holds in both versions.
fn two_entry_loop(mutate: bool) -> String {
    let (a_to, b_to) = if mutate { ("b()", "a()") } else { ("exit()", "exit()") };
    format!(
        "{HDR}export func @f(%c: bool, %d: bool) -> i32 {{
entry:
  br_if %c, a(), b()
a:
  br_if %d, {a_to}, exit()
b:
  br_if %d, {b_to}, exit()
exit:
  %r: i32 = const 0
  ret %r
}}
"
    )
}

#[test]
fn a_two_entry_loop_is_irreducible_and_rejected_with_its_rule() {
    let ok = errs(&two_entry_loop(false));
    assert!(ok.is_empty(), "the unmutated function is valid: {ok:#?}");
    let bad = errs(&two_entry_loop(true));
    assert_eq!(bad.iter().filter(|m| m.contains("V-CFG-3")).count(), 1, "exactly one V-CFG-3 report per function: {bad:#?}");
    assert_eq!(bad.len(), 1, "no other rule fires: {bad:#?}");
}

#[test]
fn natural_loops_are_reducible() {
    let src = format!(
        "{HDR}export func @f(%n: i32) -> i32 {{
entry:
  %z: i32 = const 0
  br head(%z)
head(%i: i32):
  %c: bool = lt %i, %n
  br_if %c, body(), exit()
body:
  %one: i32 = const 1
  %j: i32 = add %i, %one
  br head(%j)
exit:
  ret %i
}}
"
    );
    let e = errs(&src);
    assert!(e.is_empty(), "{e:#?}");
}
