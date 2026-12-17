#![allow(clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 slice S5: facts. The F rules of the verifier (spec 8.6) with one mutation test per rule, the
//! justifications that are accepted (J0, J1, J1b, carry-over), `renumber` over fact operands, the ownership model
//! over `refine` (O-6) and the fact producers.
use oxiscript_ir::build::renumber;
use oxiscript_ir::facts::{produce, FactOptions};
use oxiscript_ir::*;

const HDR: &str = "oxiir 2\nmodule \"t\"\ntype N = struct { v: i32 }\n";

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

/// `%i < %n` guards the `body` block.
const LT_LOOP: &str = "func @f(%i: i32, %n: i32) -> i32 {
entry:
  %ok: bool = lt %i, %n
  br_if %ok, body(), exit()
body:
  %i1: i32!{lt(%n)} = refine %i {lt(%n)}
  ret %i
exit:
  ret %n
}";

const NONNULL: &str = "func @f(%o: ref N?) -> i32 {
entry:
  %c: bool = is_null %o
  br_if %c, none(), some()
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
fn j1_accepts_the_edge_of_a_comparison_and_of_a_null_test() {
    ok(&f(LT_LOOP));
    ok(&f(NONNULL));
    // the false edge gives the negation, the other operand the mirror
    ok(&f(&LT_LOOP.replace("br_if %ok, body(), exit()", "br_if %ok, exit(), body()").replace("lt(%n)", "ge(%n)")));
    ok(&f(&LT_LOOP.replace("refine %i {lt(%n)}", "refine %n {gt(%i)}").replace("%i1: i32!{lt(%n)}", "%i1: i32!{gt(%i)}")));
    // a weaker fact implied by the comparison, and a constant operand named by the other side
    ok(&f(&LT_LOOP.replace("lt(%n)", "le(%n)")));
    ok(&f("func @f(%i: i32) -> i32 {
entry:
  %c5: i32 = const 5
  %ok: bool = lt %i, %c5
  br_if %ok, body(), exit()
body:
  %i1: i32!{lt(5)} = refine %i {lt(5)}
  ret %i
exit:
  ret %c5
}"));
}

#[test]
fn j0_a_constant_satisfies_an_integer_fact_with_a_constant_operand() {
    ok(&f("func @f() -> i32 {
entry:
  %k: i32 = const 3
  %r: i32!{lt(5), ge(0), ne(4)} = refine %k {lt(5), ge(0), ne(4)}
  ret %k
}"));
    rejected(&f("func @f() -> i32 {
entry:
  %k: i32 = const 7
  %r: i32!{lt(5)} = refine %k {lt(5)}
  ret %k
}"), "F-1");
}

#[test]
fn f1_a_fact_without_a_justification_is_rejected() {
    // no guard at all
    rejected(&f("func @f(%i: i32, %n: i32) -> i32 {
entry:
  %r: i32!{lt(%n)} = refine %i {lt(%n)}
  ret %i
}"), "F-1");
    // a refine that would inherit a fact: the operand carries `lt(%n)` and the refine claims `ge(0)` which nothing justifies
    rejected(&f(&LT_LOOP.replace("  ret %i\nexit", "  %i2: i32!{ge(0)} = refine %i1 {ge(0)}\n  ret %i\nexit")), "F-1");
    // restating what the operand carries is the carry-over (J3 a), accepted
    ok(&f(&LT_LOOP.replace("  ret %i\nexit", "  %i2: i32!{lt(%n)} = refine %i1 {lt(%n)}\n  ret %i\nexit")));
    // the wrong polarity: `nonnull` on the edge where the value is null
    rejected(&f(&NONNULL.replace("br_if %c, none(), some()", "br_if %c, some(), none()")), "F-1");
    // the comparison is about other values than the refined one and the fact's operand
    rejected(&f("func @f(%i: i32, %n: i32, %m: i32) -> i32 {
entry:
  %ok: bool = lt %i, %n
  br_if %ok, body(), exit()
body:
  %i1: i32!{lt(%m)} = refine %i {lt(%m)}
  ret %i
exit:
  ret %n
}"), "F-1");
    // a stronger fact than the comparison gives
    rejected(&f(&LT_LOOP.replace("lt %i, %n", "le %i, %n")), "F-1");
}

#[test]
fn f2_the_refine_must_sit_in_a_block_with_exactly_one_predecessor_edge() {
    // two predecessors
    rejected(&f("func @f(%i: i32, %n: i32) -> i32 {
entry:
  %ok: bool = lt %i, %n
  br_if %ok, body(), other()
other:
  br body()
body:
  %i1: i32!{lt(%n)} = refine %i {lt(%n)}
  ret %i
}"), "F-2");
    // both edges of the `br_if` lead to the block: two edges
    rejected(&f("func @f(%i: i32, %n: i32) -> i32 {
entry:
  %ok: bool = lt %i, %n
  br_if %ok, body(), body()
body:
  %i1: i32!{lt(%n)} = refine %i {lt(%n)}
  ret %i
}"), "F-2");
    // the single edge is a `br`, not a `br_if`
    rejected(&f("func @f(%i: i32, %n: i32) -> i32 {
entry:
  br body()
body:
  %i1: i32!{lt(%n)} = refine %i {lt(%n)}
  ret %i
}"), "F-1");
}

#[test]
fn f4_derived_facts_arrive_with_slice_s7() {
    rejected(&f("func @f(%i: i32, %n: i32, %a: [i32]) -> i32 {
entry:
  %ok: bool = lt %i, %n
  br_if %ok, body(), exit()
body:
  %i1: i32!{inbounds(%a)} = refine %i {inbounds(%a)}
  ret %i
exit:
  ret %n
}"), "F-4");
}

#[test]
fn fact_operands_must_be_defined_before() {
    rejected(&f("func @f(%i: i32) -> i32 {
entry:
  %r: i32!{lt(%m)} = refine %i {lt(%m)}
  %m: i32 = const 9
  ret %i
}"), "dominated");
}

const JOIN: &str = "func @f(%o: ref N?, %p: ref N?, %c: bool) -> i32 {
entry:
  %a: bool = is_null %o
  br_if %a, bail(), left()
left:
  %nn: ref N?!{nonnull} = refine %o {nonnull}
  br join(%nn)
bail:
  %z: i32 = const 0
  ret %z
join(%j: ref N?!{nonnull}):
  %x: ref N = unopt %j
  %k: i32 = const 1
  ret %k
}";

#[test]
fn j1b_a_block_parameter_is_justified_by_every_incoming_argument() {
    ok(&f(JOIN));
    // a plain value is not accepted where the refined type is required
    rejected(&f(&JOIN.replace("br join(%nn)", "br join(%p)")), "V-TYPE-3");
    // a refined parameter fed by a weaker fact (the argument carries `lt(5)`, the parameter wants `lt(5), ge(0)`)
    rejected(&f("func @f() -> i32 {
entry:
  %k: i32 = const 3
  %r: i32!{lt(5)} = refine %k {lt(5)}
  br b(%r)
b(%p: i32!{lt(5), ge(0)}):
  ret %p
}"), "V-TYPE-3");
    // a constant satisfies the facts (J0) or it does not
    ok(&f("func @f() -> i32 {
entry:
  %k: i32 = const 3
  br b(%k)
b(%p: i32!{lt(5), ge(0)}):
  ret %p
}"));
    rejected(&f("func @f() -> i32 {
entry:
  %k: i32 = const 9
  br b(%k)
b(%p: i32!{lt(5), ge(0)}):
  ret %p
}"), "V-TYPE-3");
    // the facts of a block parameter may not mention a value of the block itself
    rejected(&f("func @f(%n: i32) -> i32 {
entry:
  %k: i32 = const 3
  br b(%k, %n)
b(%p: i32!{lt(%q)}, %q: i32):
  ret %p
}"), "F-1");
    // array facts on a block parameter need the S7 staleness check
    rejected(&f("func @f(%a: [i32], %n: i32) -> i32 {
entry:
  %k: i32 = const 0
  br b(%k)
b(%p: i32!{inbounds(%a)}):
  ret %p
}"), "F-6");
}

#[test]
fn a_refined_value_is_accepted_where_its_base_type_is() {
    // as a call argument, a return value and an operand of an operation
    ok(&f("func @g(%i: i32) -> i32 {
entry:
  ret %i
}
func @f(%i: i32, %n: i32) -> i32 {
entry:
  %ok: bool = lt %i, %n
  br_if %ok, body(), exit()
body:
  %i1: i32!{lt(%n)} = refine %i {lt(%n)}
  %s: i32 = add %i1, %i1
  %r: i32 = call @g(%i1)
  ret %i1
exit:
  ret %n
}"));
}

#[test]
fn assert_fact_checks_what_the_operand_carries() {
    let m = |extra: &str| {
        f(&format!(
            "func @f(%i: i32, %n: i32) -> i32 {{
entry:
  %ok: bool = lt %i, %n
  br_if %ok, body(), exit()
body:
  %i1: i32!{{lt(%n)}} = refine %i {{lt(%n)}}
  assert.fact %i1 {{{extra}}}
  ret %i
exit:
  ret %n
}}"
        ))
        .replace("module \"t\"", "module \"t\" #check_facts")
    };
    ok(&m("lt(%n)"));
    rejected(&m("ge(0)"), "V-OP-ASSERT");
}

/// Renumber after a pass inserted a value before the ones the facts name.
#[test]
fn renumber_rewrites_fact_operands_in_ops_and_in_value_types() {
    let mut m = parse_module(&f(LT_LOOP)).unwrap();
    let before = print_module(&m);
    // define one more value in the entry block, ahead of everything (as a producer does), then renumber
    let func = &mut m.funcs[0];
    let new = ValueId(func.values.len() as u32);
    func.values.push(ValueInfo { name: "extra".into(), ty: Ty::I32 });
    func.blocks[0].insts.insert(0, Inst { results: vec![new], op: Op::Const(Const::Int(0)), loc: None });
    renumber(func);
    let after = print_module(&m);
    assert_ne!(before, after);
    // the facts still name `%n` and `%i`, in the refine and in the type of its result, and the module verifies
    assert!(after.contains("%i1: i32!{lt(%n)} = refine %i {lt(%n)}"), "{after}");
    assert!(verify(&m).is_empty(), "{:?}", verify(&m));
    let re = parse_module(&after).unwrap();
    assert_eq!(re, m);
}

/// The hazard `renumber` guards against: a fact operand that still holds the old id after the values moved. Starting from a
/// correct module, point the fact operand at another value (a stale id names *some* value, not necessarily a missing one).
#[test]
fn a_stale_fact_operand_is_rejected_whichever_value_it_names() {
    let m = parse_module(&f(LT_LOOP)).unwrap();
    assert!(verify(&m).is_empty());
    let id = |m: &Module, name: &str| ValueId(m.funcs[0].values.iter().position(|v| v.name == name).unwrap() as u32);
    let (i, n, i1) = (id(&m, "i"), id(&m, "n"), id(&m, "i1"));
    assert_ne!(i, n);
    let repoint = |t: &mut Vec<Fact>, to: ValueId| {
        for fact in t.iter_mut() {
            if let Fact::Lt(FactOperand::Val(v)) = fact {
                *v = to;
            }
        }
    };
    // (a) only the type of the refine result is stale: the result type is no longer base type + exactly the facts
    let mut a = m.clone();
    if let Ty::Refined(_, fs) = &mut a.funcs[0].values[i1.0 as usize].ty {
        repoint(&mut fs.0, i);
    }
    let e: Vec<String> = verify(&a).into_iter().map(|e| e.to_string()).collect();
    assert!(e.iter().any(|m| m.contains("V-OP-REFINE")), "{e:#?}");
    // (b) the operation and the type are stale together and name another value that dominates: no edge says that
    let mut b = m.clone();
    if let Ty::Refined(_, fs) = &mut b.funcs[0].values[i1.0 as usize].ty {
        repoint(&mut fs.0, i);
    }
    if let Op::Refine { facts, .. } = &mut b.funcs[0].blocks[1].insts[0].op {
        repoint(&mut facts.0, i);
    }
    let e: Vec<String> = verify(&b).into_iter().map(|e| e.to_string()).collect();
    assert!(e.iter().any(|m| m.contains("F-1")), "{e:#?}");
    // (c) an id outside the table is an error from the id pre-pass, not a panic
    let mut c = m.clone();
    if let Op::Refine { facts, .. } = &mut c.funcs[0].blocks[1].insts[0].op {
        repoint(&mut facts.0, ValueId(9999));
    }
    assert!(!verify(&c).is_empty());
}

// ---- the ownership model over `refine` (O-6) ---------------------------------------------------------------

#[test]
fn o6_a_refine_aliases_its_operand_in_the_ownership_model() {
    let src = "oxiir 2\nmodule \"t\"\ntype N = struct { v: i32 }\nfunc @f(%o: own ref N?) -> void {
entry:
  %c: bool = is_null %o
  br_if %c, none(), some()
some:
  %nn: ref N?!{nonnull} = refine %o {nonnull}
  %x: ref N = unopt %nn
  release %x
  ret
none:
  release %o
  ret
}
";
    let m = parse_module(src).unwrap();
    assert_eq!(verify(&m), vec![], "core");
    let o = VerifyOptions { level: VerifyLevel::Ownership, ..VerifyOptions::default() };
    assert!(verify_with(&m, o).is_empty(), "{:?}", verify_with(&m, o));
    // the function is no longer exempt: a leak in it is found
    let leaky = src.replace("  release %x\n  ret\n", "  ret\n");
    let m2 = parse_module(&leaky).unwrap();
    assert!(!verify_with(&m2, o).is_empty(), "the model must see through the refine and find the leak");
}

#[test]
fn o6_releasing_through_the_refined_name_counts_against_the_operand() {
    // the owned reference is released once through the refine result and once directly: the second is at count 0
    let src = "oxiir 2\nmodule \"t\"\ntype N = struct { v: i32 }\nfunc @f(%o: own ref N?) -> void {
entry:
  %c: bool = is_null %o
  br_if %c, none(), some()
some:
  %nn: ref N?!{nonnull} = refine %o {nonnull}
  release %nn
  release %o
  ret
none:
  release %o
  ret
}
";
    let m = parse_module(src).unwrap();
    assert_eq!(verify(&m), vec![], "core");
    let o = VerifyOptions { level: VerifyLevel::Ownership, ..VerifyOptions::default() };
    let e: Vec<String> = verify_with(&m, o).into_iter().map(|e| e.to_string()).collect();
    assert!(e.iter().any(|m| m.contains("release of %o at count 0")), "{e:#?}");
}

// ---- producers -------------------------------------------------------------------------------------------

#[test]
fn the_producer_adds_a_nonnull_refine_for_an_unopt_in_the_guarded_block() {
    let src = "oxiir 2\nmodule \"t\"\ntype N = struct { v: i32 }\nfunc @f(%o: ref N?) -> void {
entry:
  %c: bool = is_null %o
  br_if %c, none(), some()
some:
  %x: ref N = unopt %o
  ret
none:
  ret
}
";
    let mut m = parse_module(src).unwrap();
    let st = produce(&mut m, FactOptions::PRODUCTION);
    assert_eq!((st.nonnull_refines, st.unopt_total, st.unopt_nonnull), (1, 1, 1), "{st:?}");
    let t = print_module(&m);
    assert!(t.contains("refine %o {nonnull}") && t.contains("unopt %o.nn"), "{t}");
    assert!(verify(&m).is_empty(), "{:?}\n{t}", verify(&m));
    // verified at the Ownership level too
    let o = VerifyOptions { level: VerifyLevel::Ownership, ..VerifyOptions::default() };
    assert!(verify_with(&m, o).is_empty(), "{:?}", verify_with(&m, o));
    // nothing to guard: nothing changes
    let mut plain = parse_module(src).unwrap();
    plain.funcs[0].blocks[1].insts.clear();
    let before = plain.clone();
    let st2 = produce(&mut plain, FactOptions::PRODUCTION);
    assert_eq!(st2.nonnull_refines, 0);
    assert_eq!(plain, before);
}

#[test]
fn the_producer_does_not_use_the_wrong_edge_or_a_shared_block() {
    // `unopt` on the null edge (a program that traps there): no refine
    let src = "oxiir 2\nmodule \"t\"\ntype N = struct { v: i32 }\nfunc @f(%o: ref N?) -> void {
entry:
  %c: bool = is_null %o
  br_if %c, none(), some()
some:
  ret
none:
  %x: ref N = unopt %o
  ret
}
";
    let mut m = parse_module(src).unwrap();
    assert_eq!(produce(&mut m, FactOptions::PRODUCTION).nonnull_refines, 0);
    // a block reached by both edges
    let src2 = src.replace("br_if %c, none(), some()", "br_if %c, none(), none()");
    let mut m2 = parse_module(&src2).unwrap();
    assert_eq!(produce(&mut m2, FactOptions::PRODUCTION).nonnull_refines, 0);
}

#[test]
fn the_producer_gives_the_join_parameter_its_facts() {
    let src = "oxiir 2\nmodule \"t\"\ntype N = struct { v: i32 }\nfunc @f(%o: ref N?) -> void {
entry:
  %c: bool = is_null %o
  br_if %c, none(), some()
some:
  br join(%o)
none:
  ret
join(%j: ref N?):
  %x: ref N = unopt %j
  ret
}
";
    let mut m = parse_module(src).unwrap();
    let st = produce(&mut m, FactOptions::PRODUCTION);
    assert_eq!((st.nonnull_refines, st.params_refined, st.unopt_nonnull), (1, 1, 1), "{st:?}");
    let t = print_module(&m);
    assert!(t.contains("join(%j: ref N?!{nonnull})"), "{t}");
    assert!(verify(&m).is_empty(), "{:?}\n{t}", verify(&m));
}

#[test]
fn the_check_mode_adds_an_assert_after_every_refine_and_the_module_attribute() {
    let mut m = parse_module(&f(LT_LOOP).replace("  %i1: i32!{lt(%n)} = refine %i {lt(%n)}\n", "")).unwrap();
    let st = produce(&mut m, FactOptions::CHECK);
    assert!(st.int_refines >= 1 && st.asserts == st.int_refines, "{st:?}");
    assert!(m.has_attr("check_facts"));
    let t = print_module(&m);
    assert!(t.contains("assert.fact"), "{t}");
    assert!(verify(&m).is_empty(), "{:?}\n{t}", verify(&m));
    assert_eq!(parse_module(&t).unwrap(), m, "round trip");
}
