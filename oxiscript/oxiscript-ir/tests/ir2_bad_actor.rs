#![allow(clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 BAD ACTOR round 1: hand-written IR that tries to get a fact, a capability or an unchecked access past
//! the verifier. Every module here must be rejected (or, for the controls, accepted).
use oxiscript_ir::*;

const HDR: &str = "oxiir 2\nmodule \"t\"\n";

fn errs(src: &str) -> Vec<String> {
    let m = parse_module(src).unwrap_or_else(|e| panic!("{e}\n{src}"));
    verify(&m).into_iter().map(|e| e.to_string()).collect()
}

fn ok(src: &str) {
    let e = errs(src);
    assert!(e.is_empty(), "{e:#?}\n{src}");
}

fn rejected(src: &str) {
    let e = errs(src);
    assert!(!e.is_empty(), "accepted:\n{src}");
}

/// Rejected by the parser or by the verifier.
fn refused(src: &str) {
    if let Ok(m) = parse_module(src) {
        assert!(!verify(&m).is_empty(), "accepted:\n{src}");
    }
}

fn f(body: &str) -> String {
    format!("{HDR}\n{body}\n")
}

/// The spec loop (a snapshot in the header): the control every probe mutates.
const SUM: &str = "func @sum(%p0: [i32]) -> i32 {
entry0:
  %v1: i32 = const 0
  %v2: i32 = const 0
  br join1(%v2, %v1)
join1(%j3: i32!{ge(0)}, %j4: i32):
  %v9: i32 = array.len %p0
  %v10: bool = lt %j3, %v9
  br_if %v10, body5(), join2(%j3, %j4)
join2(%j5: i32!{ge(0)}, %j6: i32):
  ret %j6
join3(%j7: i32!{lt(%v9), ge(0)}, %j8: i32):
  %v13: i32 = const 1
  %v14: i32 = add %j7, %v13
  %v14n: i32!{ge(0)} = refine %v14 {ge(0)}
  br join1(%v14n, %j8)
body5:
  %j3n: i32!{lt(%v9), ge(0), inbounds(%p0)} = refine %j3 {lt(%v9), ge(0), inbounds(%p0)}
  %v11: i32 = array.get %p0, %j3n
  %v12: i32 = add %j4, %v11
  br join3(%j3n, %v12)
}";

#[test]
fn control_is_accepted() {
    ok(&f(SUM));
}

#[test]
fn a_switch_edge_cannot_feed_a_refined_parameter_with_a_plain_value() {
    // the entry reaches the header through a switch whose argument is a plain parameter (could be negative)
    let m = SUM
        .replace("func @sum(%p0: [i32]) -> i32 {", "func @sum(%p0: [i32], %k: i32) -> i32 {")
        .replace("  br join1(%v2, %v1)\n", "  switch %k, [0: join1(%v2, %v1)], default join1(%k, %v1)\n");
    rejected(&f(&m));
}

#[test]
fn refined_types_outside_refine_results_and_block_params() {
    // a struct field, a global, a function parameter, a result, an array element, a closure signature, an import
    refused(&f("type S = struct { x: i32!{ge(0)} }\nfunc @g() -> void {\nentry:\n  ret\n}"));
    refused(&f("global @gl: i32!{ge(0)} = 0\nfunc @g() -> void {\nentry:\n  ret\n}"));
    refused(&f("func @g(%x: i32!{ge(0)}) -> void {\nentry:\n  ret\n}"));
    refused(&f("func @g() -> i32!{ge(0)} {\nentry:\n  %c: i32 = const 1\n  ret %c\n}"));
    refused(&f("func @g(%a: [i32!{ge(0)}]) -> void {\nentry:\n  ret\n}"));
    refused(&f("func @g(%a: fn(i32!{ge(0)}) -> void) -> void {\nentry:\n  ret\n}"));
    refused(&f("import @h = \"host:log@1\" \"x\" (i32!{ge(0)}) -> void\nfunc @g() -> void {\nentry:\n  ret\n}"));
    // any instruction result other than `refine`
    refused(&f("func @g(%a: [i32]) -> i32 {\nentry:\n  %c: i32 = const 0\n  %x: i32!{inbounds(%a)} = array.len %a\n  %y: i32 = array.get %a, %x\n  ret %y\n}"));
}

#[test]
fn a_refine_in_the_entry_block_has_no_edge() {
    rejected(&f("func @g(%a: [i32], %i: i32) -> i32 {\nentry:\n  %n: i32 = array.len %a\n  %r: i32!{lt(%n), ge(0), inbounds(%a)} = refine %i {lt(%n), ge(0), inbounds(%a)}\n  %y: i32 = array.get %a, %r\n  ret %y\n}"));
}

#[test]
fn a_guard_on_another_value_gives_no_fact() {
    // `lt %j, %n` guards the edge, the refine names `%k`
    rejected(&f("func @g(%a: [i32], %j: i32, %k: i32) -> i32 {
entry:
  %n: i32 = array.len %a
  %z: i32 = const 0
  %c0: bool = ge %k, %z
  br_if %c0, b1(), out()
b1:
  %k0: i32!{ge(0)} = refine %k {ge(0)}
  %c: bool = lt %j, %n
  br_if %c, b2(), out()
b2:
  %r: i32!{lt(%n), ge(0), inbounds(%a)} = refine %k0 {lt(%n), ge(0), inbounds(%a)}
  %y: i32 = array.get %a, %r
  ret %y
out:
  ret %z
}"));
}

#[test]
fn an_unsigned_guard_does_not_give_inbounds() {
    // a `u32` index below a `u32` bound: `inbounds` needs an `i32`
    rejected(&f("func @g(%a: [i32], %i: u32, %m: u32) -> i32 {
entry:
  %c: bool = lt %i, %m
  %z: i32 = const 0
  br_if %c, b(), out()
b:
  %r: u32!{lt(%m), inbounds(%a)} = refine %i {lt(%m), inbounds(%a)}
  ret %z
out:
  ret %z
}"));
}

/// `@f0 -> @f1 -> ... -> @f{n-1}`, the last one pushes when `push`; the loop of `SUM` calls `@f0` in its body.
fn chain(n: usize, push: bool, reverse: bool) -> String {
    let mut fs: Vec<String> = (0..n)
        .map(|i| {
            if i + 1 == n {
                let body = if push { "  %z: i32 = const 1\n  array.push %a, %z\n" } else { "" };
                format!("func @f{i}(%a: [i32]) -> void {{\nentry:\n{body}  ret\n}}\n")
            } else {
                format!("func @f{i}(%a: [i32]) -> void {{\nentry:\n  call @f{}(%a)\n  ret\n}}\n", i + 1)
            }
        })
        .collect();
    if reverse {
        fs.reverse();
    }
    let sum = SUM.replace("  %v12: i32 = add %j4, %v11\n", "  %v12: i32 = add %j4, %v11\n  call @f0(%p0)\n");
    f(&format!("{}{sum}", fs.concat()))
}

#[test]
fn ba_ir2_01_resize_summaries_follow_long_call_chains_in_linear_time() {
    // correctness in both declaration orders
    for reverse in [false, true] {
        let e = errs(&chain(50, true, reverse));
        assert!(e.iter().any(|m| m.contains("F-6")), "{e:#?}");
        assert!(errs(&chain(50, false, reverse)).is_empty());
    }
    // a cycle: @f0 -> @f1 -> @f0, and @f1 pushes
    let cyc = format!(
        "func @f0(%a: [i32]) -> void {{\nentry:\n  call @f1(%a)\n  ret\n}}\nfunc @f1(%a: [i32]) -> void {{\nentry:\n  call @f0(%a)\n  %z: i32 = const 1\n  array.push %a, %z\n  ret\n}}\n{}",
        SUM.replace("  %v12: i32 = add %j4, %v11\n", "  %v12: i32 = add %j4, %v11\n  call @f0(%p0)\n")
    );
    let e = errs(&f(&cyc));
    assert!(e.iter().any(|m| m.contains("F-6")), "{e:#?}");
    // the round-robin fixpoint took one round per link of the chain (20 000 links: minutes); one pass over the
    // components is linear
    let src = chain(20_000, true, false);
    let m = parse_module(&src).unwrap();
    let t = std::time::Instant::now();
    let e = verify(&m);
    assert!(e.iter().any(|x| x.to_string().contains("F-6")));
    assert!(t.elapsed() < std::time::Duration::from_secs(20), "verify took {:?}", t.elapsed());
}

/// `k` loops `for (i = 0; i < a.length; i++) a[i]` one after the other, after `pad` constants in the entry block.
fn many_loops(k: usize, pad: usize) -> String {
    let mut s = String::from("func @loops(%p0: [i32]) -> void {\nentry:\n");
    for j in 0..pad {
        s.push_str(&format!("  %pad{j}: i32 = const {j}\n"));
    }
    s.push_str("  %z0: i32 = const 0\n  br h0(%z0)\n");
    for j in 0..k {
        s.push_str(&format!(
            "h{j}(%i{j}: i32):\n  %n{j}: i32 = array.len %p0\n  %c{j}: bool = lt %i{j}, %n{j}\n  br_if %c{j}, b{j}(), x{j}()\nb{j}:\n  %g{j}: i32 = array.get %p0, %i{j}\n  %o{j}: i32 = const 1\n  %a{j}: i32 = add %i{j}, %o{j}\n  br h{j}(%a{j})\nx{j}:\n"
        ));
        if j + 1 == k {
            s.push_str("  ret\n");
        } else {
            s.push_str(&format!("  %z{}: i32 = const 0\n  br h{}(%z{})\n", j + 1, j + 1, j + 1));
        }
    }
    s.push_str("}\n");
    f(&s)
}

#[test]
fn ba_ir2_03_the_bounds_producer_has_a_work_budget_per_function() {
    use oxiscript_ir::facts::{produce, FactOptions, BOUNDS_WORK_BUDGET};
    // a small function keeps every candidate (the batch verifies)
    let mut m = parse_module(&many_loops(64, 0)).unwrap();
    assert!(verify(&m).is_empty());
    let st = produce(&mut m, FactOptions::PRODUCTION);
    assert_eq!((st.bounds_candidates, st.bounds_kept), (64, 64), "{st:?}");
    assert!(verify(&m).is_empty(), "{:#?}", verify(&m));
    // a function far above the budget: at most budget / size candidates, each costing work linear in the function
    let mut m = parse_module(&many_loops(64, 40_000)).unwrap();
    let size: usize = m.funcs[0].blocks.iter().map(|b| b.insts.len() + 1).sum();
    let st = produce(&mut m, FactOptions::PRODUCTION);
    assert!(st.bounds_candidates >= 1 && st.bounds_candidates <= (BOUNDS_WORK_BUDGET / size).max(1), "{st:?} size {size}");
    assert!(verify(&m).is_empty(), "{:#?}", verify(&m));
}
