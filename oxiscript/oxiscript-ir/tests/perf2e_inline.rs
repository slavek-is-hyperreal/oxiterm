#![allow(clippy::pedantic, clippy::nursery)]
//! Stage 8.Perf.2e: the small-function IR inliner on hand-written IR (shapes the lowering does not always produce):
//! what is inlined, what never is, ownership after the splice, determinism, and the retain/release counts.
use oxiscript_ir::inline::{InlineOptions, SitePolicy};
use oxiscript_ir::{opt, parse_module, print_module, verify_with, Module, VerifyLevel, VerifyOptions};

fn ir(text: &str) -> Module {
    let m = parse_module(text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(oxiscript_ir::verify(&m), vec![], "{text}");
    m
}

fn strict(m: &Module) {
    let errs = verify_with(m, VerifyOptions { level: VerifyLevel::OwnershipStrict, ..VerifyOptions::default() });
    assert_eq!(errs, vec![], "{}", print_module(m));
}

fn any() -> InlineOptions {
    InlineOptions { sites: SitePolicy::Any, ..InlineOptions::DEFAULT }
}

const TYPES: &str = "oxiir 2\nmodule \"p\"\ntype Node = struct { v: i32, next: ref Node? }\n";

fn calls(m: &Module, f: &str) -> usize {
    print_module(m).split("func @").find(|s| s.starts_with(f)).map_or(0, |s| s.split("\n}\n").next().unwrap().matches("call @").count())
}

#[test]
fn a_one_block_callee_is_spliced_and_the_module_stays_consistent() {
    let mut m = ir(&format!(
        "{TYPES}
func @val(%n: ref Node) -> i32 {{
entry:
  %v: i32 = getfield Node.v %n
  ret %v
dead:
  trap unreachable
}}
func @mk(%v: i32) -> ref Node {{
entry:
  %n: ref Node = alloc Node
  setfield.init Node.v %n, %v
  ret %n
}}
export func @f(%k: i32) -> i32 #export_name(f) {{
entry:
  %n: ref Node = call @mk(%k)
  %a: i32 = call @val(%n)
  %b: i32 = call @val(%n)
  %s: i32 = add.wrap %a, %b
  release %n
  ret %s
}}
"
    ));
    let st = opt::optimize_with(&mut m, 1, &any());
    assert_eq!(st.inline.inlined, 3, "{:?}", st.inline);
    assert_eq!(calls(&m, "f("), 0, "{}", print_module(&m));
    assert_eq!(opt::check_module(&m), Vec::<String>::new());
    strict(&m);
    // the callees stay (exports and closure targets name functions)
    assert!(m.func("val").is_some() && m.func("mk").is_some());
}

#[test]
fn a_borrowed_argument_without_a_count_gets_a_protective_pair_that_the_elision_removes() {
    // `p` is a borrowed parameter of the caller: alive without a count, so no pair; `%x` is a load without a count
    let mut m = ir(&format!(
        "{TYPES}
func @val(%n: ref Node) -> i32 {{
entry:
  %v: i32 = getfield Node.v %n
  ret %v
}}
func @f(%p: ref Node, %q: [ref Node]) -> i32 {{
entry:
  %a: i32 = call @val(%p)
  %z: i32 = const 0
  %x: ref Node = array.get %q, %z
  retain %x
  %b: i32 = call @val(%x)
  release %x
  %s: i32 = add.wrap %a, %b
  ret %s
}}
"
    ));
    let before = opt::count_rc(&m);
    let st = opt::optimize_with(&mut m, 1, &any());
    assert_eq!(st.inline.inlined, 2);
    let after = opt::count_rc(&m);
    assert!(after.0 <= before.0 && after.1 <= before.1, "{before:?} -> {after:?}\n{}", print_module(&m));
    assert_eq!(opt::check_module(&m), Vec::<String>::new());
    strict(&m);
}

#[test]
fn never_inlined_recursion_exports_attributes_and_the_itoa_helper() {
    let mut m = ir(&format!(
        "{TYPES}
func @fact(%n: i32) -> i32 {{
entry:
  %one: i32 = const 1
  %c: bool = le %n, %one
  br_if %c, base(), rec()
base:
  ret %one
rec:
  %m: i32 = sub %n, %one
  %r: i32 = call @fact(%m)
  %p: i32 = mul %n, %r
  ret %p
}}
func @ping(%n: i32) -> i32 {{
entry:
  %r: i32 = call @pong(%n)
  ret %r
}}
func @pong(%n: i32) -> i32 {{
entry:
  %r: i32 = call @ping(%n)
  ret %r
}}
export func @exp(%n: i32) -> i32 #export_name(exp) {{
entry:
  ret %n
}}
func @tagged(%n: i32) -> i32 #note(x) {{
entry:
  ret %n
}}
func @lw.itoa(%x: i64) -> i64 {{
entry:
  ret %x
}}
func @f(%n: i32) -> i32 {{
entry:
  %a: i32 = call @fact(%n)
  %b: i32 = call @ping(%n)
  %c: i32 = call @exp(%n)
  %d: i32 = call @tagged(%n)
  %w: i64 = conv %n
  %e: i64 = call @lw.itoa(%w)
  %f: i32 = conv.wrap %e
  %s: i32 = add.wrap %a, %b
  %t: i32 = add.wrap %s, %c
  %u: i32 = add.wrap %t, %d
  %v: i32 = add.wrap %u, %f
  ret %v
}}
"
    ));
    let st = opt::optimize_with(&mut m, 1, &any());
    assert_eq!(st.inline.inlined, 0, "{:?}\n{}", st.inline, print_module(&m));
    assert_eq!(calls(&m, "f("), 5);
}

#[test]
fn is_unique_on_a_borrowed_parameter_is_never_spliced() {
    let mut m = ir(&format!(
        "{TYPES}
func @shared(%n: ref Node) -> bool {{
entry:
  %u: bool = is_unique %n
  ret %u
}}
func @f(%n: ref Node) -> bool {{
entry:
  %b: bool = call @shared(%n)
  ret %b
}}
"
    ));
    let st = opt::optimize_with(&mut m, 1, &any());
    assert_eq!(st.inline.inlined, 0);
}

#[test]
fn several_blocks_only_behind_the_flag_and_the_result_verifies() {
    let text = format!(
        "{TYPES}
func @abs(%x: i32) -> i32 {{
entry:
  %z: i32 = const 0
  %c: bool = lt %x, %z
  br_if %c, neg(), pos()
neg:
  %n: i32 = neg.wrap %x
  ret %n
pos:
  ret %x
}}
func @f(%a: i32) -> i32 {{
entry:
  %r: i32 = call @abs(%a)
  %one: i32 = const 1
  %s: i32 = add.wrap %r, %one
  ret %s
}}
"
    );
    let mut off = ir(&text);
    assert_eq!(opt::optimize_with(&mut off, 1, &any()).inline.inlined, 0);
    let mut on = ir(&text);
    let st = opt::optimize_with(&mut on, 1, &InlineOptions { multi_block: true, ..any() });
    assert_eq!(st.inline.inlined, 1, "{:?}", st.inline);
    assert_eq!(calls(&on, "f("), 0);
    strict(&on);
    assert_eq!(opt::check_module(&on), Vec::<String>::new());
}

#[test]
fn the_pass_is_deterministic_and_off_changes_nothing() {
    let text = format!(
        "{TYPES}
func @val(%n: ref Node) -> i32 {{
entry:
  %v: i32 = getfield Node.v %n
  ret %v
}}
func @f(%n: ref Node) -> i32 {{
entry:
  %a: i32 = call @val(%n)
  %b: i32 = call @val(%n)
  %s: i32 = add.wrap %a, %b
  ret %s
}}
"
    );
    let (mut a, mut b, mut c, mut d) = (ir(&text), ir(&text), ir(&text), ir(&text));
    opt::optimize_with(&mut a, 1, &any());
    opt::optimize_with(&mut b, 1, &any());
    assert_eq!(print_module(&a), print_module(&b));
    opt::optimize_with(&mut c, 1, &InlineOptions::OFF);
    opt::optimize(&mut d, 1);
    assert_eq!(print_module(&c), print_module(&d));
    // opt 0 does nothing
    let mut z = ir(&text);
    opt::optimize_with(&mut z, 0, &any());
    assert_eq!(print_module(&z), print_module(&ir(&text)));
}
