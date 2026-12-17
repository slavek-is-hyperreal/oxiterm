#![allow(clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 slice S7: bounds facts. J3 (b)-(d), F-6 (the per-loop resize check, at every use), F-9, the widened F-2
//! (`not(is_null)`), the producer, and the unchecked accesses that only the backend may create.
use oxiscript_ir::facts::{produce, FactOptions};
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

fn rejected(src: &str, rule: &str) {
    let e = errs(src);
    assert!(e.iter().any(|m| m.contains(rule)), "expected {rule}, got {e:#?}\n{src}");
}

fn f(body: &str) -> String {
    format!("{HDR}\n{body}\n")
}

/// The loop the producer builds for `for (i = 0; i < a.length; i++) s += a[i]`, with the snapshot in the header.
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

/// The same loop with the snapshot taken before it (`for (const i of range(0, dst.length))`), over two arrays.
const ADD_INTO: &str = "func @addInto(%p0: [f64], %p1: [f64]) -> void {
entry0:
  %v2: i32 = const 0
  %v3: i32 = array.len %p0
  br join1(%v2)
join1(%j4: i32!{ge(0)}):
  %v7: bool = lt %j4, %v3
  br_if %v7, body5(), join2(%j4)
join2(%j5: i32!{ge(0)}):
  ret
join3(%j6: i32!{lt(%v3), ge(0)}):
  %v11: i32 = const 1
  %v12: i32 = add %j6, %v11
  %v12n: i32!{ge(0)} = refine %v12 {ge(0)}
  br join1(%v12n)
body5:
  %j4n: i32!{lt(%v3), ge(0), inbounds(%p0)} = refine %j4 {lt(%v3), ge(0), inbounds(%p0)}
  %v8: f64 = array.get %p0, %j4n
  %v9: f64 = array.get %p1, %j4
  %v10: f64 = add %v8, %v9
  array.set %p0, %j4n, %v10
  br join3(%j4n)
}";

#[test]
fn j3_accepts_the_loops_of_the_spec() {
    ok(&f(SUM));
    ok(&f(ADD_INTO));
}

// ---- the three mutation tests of the spec, and the shapes around them

#[test]
fn a_push_in_the_loop_makes_the_snapshot_stale() {
    // snapshot in the header, `push` of the same array type in the loop: the length can have grown, but it can also
    // have been used to shrink via pop: either way the snapshot is stale at the refine and at the access
    rejected(&f(&SUM.replace("  %v11: i32 = array.get %p0, %j3n\n", "  array.push %p0, %v11x\n  %v11: i32 = array.get %p0, %j3n\n").replace("body5:\n", "body5:\n  %v11x: i32 = const 7\n")), "F-6");
    rejected(&f(&ADD_INTO.replace("  %v10: f64 = add %v8, %v9\n", "  %v10: f64 = add %v8, %v9\n  array.push %p0, %v10\n")), "F-6");
}

#[test]
fn a_push_of_another_array_type_does_not_kill_the_fact() {
    ok(&f(&ADD_INTO.replace("func @addInto(%p0: [f64], %p1: [f64])", "func @addInto(%p0: [f64], %p1: [f64], %q: [i32])").replace("  %v10: f64 = add %v8, %v9\n", "  %v10: f64 = add %v8, %v9\n  %k: i32 = const 1\n  array.push %q, %k\n")));
}

#[test]
fn a_snapshot_taken_before_a_resize_is_stale_afterwards() {
    // the snapshot is in the entry block, the resize between it and the loop
    rejected(&f(&ADD_INTO.replace("  br join1(%v2)\njoin1", "  %z: f64 = const 1.0\n  array.push %p0, %z\n  br join1(%v2)\njoin1")), "F-6");
    // a resize after the loop: no loop contains both the snapshot and the use, so the whole function is the region
    rejected(&f(&ADD_INTO.replace("join2(%j5: i32!{ge(0)}):\n  ret", "join2(%j5: i32!{ge(0)}):\n  %z: f64 = const 1.0\n  array.push %p0, %z\n  ret")), "F-6");
}

#[test]
fn an_index_refined_against_another_arrays_length_is_refused() {
    // `lt(%v3)` with `%v3 = len(%p0)` does not make the index in bounds for `%p1`
    rejected(&f(&ADD_INTO.replace("refine %j4 {lt(%v3), ge(0), inbounds(%p0)}", "refine %j4 {lt(%v3), ge(0), inbounds(%p1)}").replace("ge(0), inbounds(%p0)} = refine", "ge(0), inbounds(%p1)} = refine")), "F-4");
}

#[test]
fn a_push_inside_a_callee_kills_the_fact() {
    let m = f(&format!(
        "func @grow(%a: [f64]) -> void {{
entry:
  %z: f64 = const 1.0
  array.push %a, %z
  ret
}}
func @noop(%a: [f64]) -> void {{
entry:
  ret
}}
{}",
        ADD_INTO.replace("  %v10: f64 = add %v8, %v9\n", "  %v10: f64 = add %v8, %v9\n  call @CALLEE(%p0)\n")
    ));
    rejected(&m.replace("@CALLEE", "@grow"), "F-6");
    ok(&m.replace("@CALLEE", "@noop"));
}

#[test]
fn a_call_that_reaches_a_push_two_levels_down_kills_the_fact() {
    let m = f(&format!(
        "func @grow(%a: [f64]) -> void {{
entry:
  %z: f64 = const 1.0
  array.push %a, %z
  ret
}}
func @mid(%a: [f64]) -> void {{
entry:
  call @grow(%a)
  ret
}}
{}",
        ADD_INTO.replace("  %v10: f64 = add %v8, %v9\n", "  %v10: f64 = add %v8, %v9\n  call @mid(%p0)\n")
    ));
    rejected(&m, "F-6");
}

#[test]
fn a_restated_inbounds_fact_is_checked_for_staleness_too() {
    // a carried fact restated after a resize in the same block
    rejected(
        &f(&ADD_INTO.replace(
            "  %v10: f64 = add %v8, %v9\n  array.set %p0, %j4n, %v10\n",
            "  %v10: f64 = add %v8, %v9\n  array.push %p0, %v10\n  %again: i32!{inbounds(%p0)} = refine %j4n {inbounds(%p0)}\n  array.set %p0, %again, %v10\n",
        )),
        "F-6",
    );
}

#[test]
fn the_fact_of_one_array_does_not_remove_the_check_of_another_and_is_not_an_error() {
    // `%p1[%j4n]` with an index that is in bounds for `%p0` only: nothing is claimed about `%p1`
    ok(&f(&ADD_INTO.replace("array.get %p1, %j4\n", "array.get %p1, %j4n\n")));
}

// ---- the derivation rules

#[test]
fn j3_b_needs_both_the_upper_and_the_lower_bound() {
    // no `ge(0)`: refused (the index can be negative)
    rejected(&f(&ADD_INTO.replace("%j4: i32!{ge(0)}", "%j4: i32").replace("%j6: i32!{lt(%v3), ge(0)}", "%j6: i32!{lt(%v3)}")), "not justified");
    // no `lt`: the snapshot is not an upper bound of the index
    rejected(
        &f("func @g(%a: [i32], %i: i32) -> i32 {
entry:
  %z: i32 = const 0
  %c: bool = ge %i, %z
  br_if %c, body(), out()
body:
  %r: i32!{ge(0), inbounds(%a)} = refine %i {ge(0), inbounds(%a)}
  %x: i32 = array.get %a, %r
  ret %x
out:
  ret %z
}"),
        "F-4",
    );
}

#[test]
fn j3_b_accepts_a_guard_written_by_hand_and_a_string() {
    ok(&f("func @g(%a: [i32], %i: i32) -> i32 {
entry:
  %n: i32 = array.len %a
  %z: i32 = const 0
  %c0: bool = ge %i, %z
  br_if %c0, mid(), out()
mid:
  %i0: i32!{ge(0)} = refine %i {ge(0)}
  %c: bool = lt %i0, %n
  br_if %c, body(), out()
body:
  %r: i32!{lt(%n), ge(0), inbounds(%a)} = refine %i0 {lt(%n), ge(0), inbounds(%a)}
  %x: i32 = array.get %a, %r
  ret %x
out:
  ret %z
}"));
    ok(&f("func @g(%s: str, %i: i32) -> u8 {
entry:
  %n: i32 = str.len %s
  %z: i32 = const 0
  %c0: bool = ge %i, %z
  br_if %c0, mid(), out()
mid:
  %i0: i32!{ge(0)} = refine %i {ge(0)}
  %c: bool = lt %i0, %n
  br_if %c, body(), out()
body:
  %r: i32!{lt(%n), ge(0), inbounds(%s)} = refine %i0 {lt(%n), ge(0), inbounds(%s)}
  %x: u8 = str.byte %s, %r
  ret %x
out:
  %q: u8 = const 0
  ret %q
}"));
}

#[test]
fn j3_b_a_snapshot_refined_with_le_of_another_snapshot() {
    ok(&f("func @g(%a: [i32], %i: i32, %n: i32) -> i32 {
entry:
  %m: i32 = array.len %a
  %z: i32 = const 0
  %cn: bool = le %n, %m
  br_if %cn, one(), out()
one:
  %n1: i32!{le(%m)} = refine %n {le(%m)}
  %c0: bool = ge %i, %z
  br_if %c0, two(), out()
two:
  %i0: i32!{ge(0)} = refine %i {ge(0)}
  %c: bool = lt %i0, %n1
  br_if %c, body(), out()
body:
  %r: i32!{lt(%n1), ge(0), inbounds(%a)} = refine %i0 {lt(%n1), ge(0), inbounds(%a)}
  %x: i32 = array.get %a, %r
  ret %x
out:
  ret %z
}"));
}

#[test]
fn j3_d_the_increment_needs_lt_and_ge() {
    // `add j, 1` of a value that carries `ge(0)` but no `lt`: it can overflow, `ge(0)` is not derived
    rejected(&f(&SUM.replace("join3(%j7: i32!{lt(%v9), ge(0)}, %j8: i32):", "join3(%j7: i32!{ge(0)}, %j8: i32):").replace("br join3(%j3n, %v12)", "br join3(%j3n, %v12)")), "not justified");
    // the constant 2 is not in 0..=1
    rejected(&f(&SUM.replace("%v13: i32 = const 1", "%v13: i32 = const 2")), "not justified");
    // a wrapping add is not trap mode: the derivation does not apply
    rejected(&f(&SUM.replace("%v14: i32 = add %j7, %v13", "%v14: i32 = add.wrap %j7, %v13")), "not justified");
}

#[test]
fn j3_c_transitivity_through_constants_only() {
    ok(&f("func @g(%i: i32) -> i32 {
entry:
  %c5: i32 = const 5
  %ok: bool = lt %i, %c5
  br_if %ok, body(), out()
body:
  %a: i32!{lt(5)} = refine %i {lt(5)}
  %b: i32!{lt(9), le(4)} = refine %a {lt(9), le(4)}
  ret %i
out:
  ret %c5
}"));
    // a bound that does not follow
    rejected(&f("func @g(%i: i32) -> i32 {
entry:
  %c5: i32 = const 5
  %ok: bool = lt %i, %c5
  br_if %ok, body(), out()
body:
  %a: i32!{lt(5)} = refine %i {lt(5)}
  %b: i32!{lt(3)} = refine %a {lt(3)}
  ret %i
out:
  ret %c5
}"), "not justified");
}

#[test]
fn array_facts_on_block_parameters_stay_refused() {
    rejected(&f("func @g(%a: [i32]) -> i32 {
entry:
  %z: i32 = const 0
  br b(%z)
b(%p: i32!{inbounds(%a)}):
  ret %p
}"), "F-");
}

// ---- F-2 widened to `not(is_null)`

const NOT_NULL: &str = "type N = struct { v: i32 }
func @f(%o: ref N?) -> i32 {
entry:
  %c: bool = is_null %o
  %d: bool = not %c
  br_if %d, some(), none()
some:
  %nn: ref N?!{nonnull} = refine %o {nonnull}
  %x: ref N = unopt %nn
  %k: i32 = const 1
  ret %k
none:
  %z: i32 = const 0
  ret %z
}";

#[test]
fn f2_accepts_the_not_of_an_is_null_with_the_edges_swapped() {
    ok(&f(NOT_NULL));
    // the non-null fact on the wrong edge is refused
    rejected(&f(&NOT_NULL.replace("br_if %d, some(), none()", "br_if %d, none(), some()")), "not justified");
}

#[test]
fn f2_a_not_over_a_different_value_gives_no_guard() {
    rejected(
        &f(&NOT_NULL.replace("func @f(%o: ref N?)", "func @f(%o: ref N?, %p: ref N?)").replace("%c: bool = is_null %o", "%c: bool = is_null %p")),
        "not justified",
    );
}

#[test]
fn f2_a_double_not_gives_no_guard() {
    rejected(
        &f(&NOT_NULL.replace("  %d: bool = not %c\n", "  %e: bool = not %c\n  %d: bool = not %e\n").replace("br_if %d, some(), none()", "br_if %d, none(), some()")),
        "not justified",
    );
}

#[test]
fn f2_a_not_over_a_comparison_gives_no_guard() {
    rejected(
        &f("func @g(%i: i32, %n: i32) -> i32 {
entry:
  %c: bool = lt %i, %n
  %d: bool = not %c
  br_if %d, a(), b()
a:
  %r: i32!{lt(%n)} = refine %i {lt(%n)}
  ret %i
b:
  ret %n
}"),
        "not justified",
    );
}

// ---- the unchecked accesses exist only in the backend

#[test]
fn a_module_cannot_contain_an_unchecked_access() {
    let mut m = parse_module(&f(ADD_INTO)).expect("parses");
    assert!(verify(&m).is_empty());
    for b in &mut m.funcs[0].blocks {
        for i in &mut b.insts {
            if let Op::ArrayGet { arr, idx } = i.op.clone() {
                i.op = Op::ArrayGetNb { arr, idx };
            }
        }
    }
    let e: Vec<String> = verify(&m).into_iter().map(|e| e.to_string()).collect();
    assert!(e.iter().any(|m| m.contains("F-7")), "{e:#?}");
    // and there is no text form to ask for one
    assert!(parse_module(&f(&ADD_INTO.replace("array.get %p1, %j4", "array.get.nb %p1, %j4"))).is_err());
}

// ---- the producer

#[test]
fn the_producer_builds_the_loop_of_the_spec_from_the_plain_one() {
    let plain = "func @addInto(%p0: [f64], %p1: [f64]) -> void {
entry0:
  %v2: i32 = const 0
  %v3: i32 = array.len %p0
  br join1(%v2)
join1(%j4: i32):
  %v7: bool = lt %j4, %v3
  br_if %v7, body5(), join2(%j4)
join2(%j5: i32):
  ret
join3(%j6: i32):
  %v11: i32 = const 1
  %v12: i32 = add %j6, %v11
  br join1(%v12)
body5:
  %v8: f64 = array.get %p0, %j4
  %v9: f64 = array.get %p1, %j4
  %v10: f64 = add %v8, %v9
  array.set %p0, %j4, %v10
  br join3(%j4)
}";
    let mut m = parse_module(&f(plain)).expect("parses");
    let st = produce(&mut m, FactOptions::PRODUCTION);
    assert_eq!((st.bounds_candidates, st.bounds_kept, st.bounds_rolled_back, st.inbounds_refines, st.incr_refines), (1, 1, 0, 1, 1), "{st:?}");
    assert!(verify(&m).is_empty(), "{:#?}\n{}", verify(&m), print_module(&m));
    let text = print_module(&m);
    assert!(text.contains("inbounds(%p0)"), "{text}");
    assert!(text.contains("array.get %p1, %j4\n"), "the other array keeps its index: {text}");
    // facts off at the producer: no change
    let mut m2 = parse_module(&f(plain)).expect("parses");
    produce(&mut m2, FactOptions::NONNULL_ONLY);
    assert_eq!(print_module(&m2), print_module(&parse_module(&f(plain)).expect("parses")));
}

#[test]
fn the_producer_gives_up_where_the_counter_may_be_negative() {
    // the counter starts at -1: `ge(0)` cannot hold, the verifier refuses the candidate, nothing changes
    let src = "func @g(%a: [i32]) -> i32 {
entry0:
  %m: i32 = const -1
  %s: i32 = const 0
  br join1(%m, %s)
join1(%j: i32, %t: i32):
  %n: i32 = array.len %a
  %c: bool = lt %j, %n
  br_if %c, body(), done(%t)
done(%r: i32):
  ret %r
body:
  %x: i32 = array.get %a, %j
  %t2: i32 = add %t, %x
  %one: i32 = const 1
  %j2: i32 = add %j, %one
  br join1(%j2, %t2)
}";
    let mut m = parse_module(&f(src)).expect("parses");
    let before = print_module(&m);
    let st = produce(&mut m, FactOptions::PRODUCTION);
    assert!(verify(&m).is_empty());
    assert_eq!(st.bounds_kept, 0, "{st:?}");
    assert_eq!(print_module(&m), before);
}

#[test]
fn the_producer_keeps_a_loop_with_a_push_of_another_type_and_drops_one_with_the_same_type() {
    let body = |push: &str| {
        format!(
            "func @g(%a: [i32], %q: [i32], %r: [u8]) -> i32 {{
entry0:
  %z: i32 = const 0
  br join1(%z)
join1(%j: i32):
  %n: i32 = array.len %a
  %c: bool = lt %j, %n
  br_if %c, body(), done()
done():
  ret %z
body:
  %x: i32 = array.get %a, %j
  {push}
  %one: i32 = const 1
  %j2: i32 = add %j, %one
  br join1(%j2)
}}"
        )
    };
    let mut keep = parse_module(&f(&body("%b: u8 = const 1\n  array.push %r, %b"))).expect("parses");
    let st = produce(&mut keep, FactOptions::PRODUCTION);
    assert_eq!((st.bounds_kept, st.bounds_rolled_back), (1, 0), "{st:?}");
    assert!(verify(&keep).is_empty());
    let mut drop = parse_module(&f(&body("array.push %q, %x"))).expect("parses");
    let st = produce(&mut drop, FactOptions::PRODUCTION);
    assert_eq!(st.bounds_kept, 0, "{st:?}");
    assert!(verify(&drop).is_empty());
}

#[test]
fn check_mode_asserts_after_every_refine_and_at_every_use() {
    let plain = ADD_INTO
        .replace("!{ge(0)}", "")
        .replace("!{lt(%v3), ge(0)}", "")
        .replace("!{lt(%v3), ge(0), inbounds(%p0)}", "")
        .lines()
        .filter(|l| !l.contains("refine"))
        .map(|l| l.replace("%j4n", "%j4").replace("%v12n", "%v12"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut m = parse_module(&f(&plain)).expect("parses");
    assert!(verify(&m).is_empty(), "{:#?}", verify(&m));
    let st = produce(&mut m, FactOptions::CHECK);
    assert!(verify(&m).is_empty(), "{:#?}\n{}", verify(&m), print_module(&m));
    assert!(m.has_attr("check_facts"));
    let text = print_module(&m);
    // one assert after each refine (the index, the increment) and one at each of the two accesses of `%p0`
    assert!(text.matches("assert.fact").count() >= 4, "{text}");
    assert!(text.contains("assert.fact") && text.contains("inbounds(%p0)"), "{text}");
}
