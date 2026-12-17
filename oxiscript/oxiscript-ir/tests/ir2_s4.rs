#![allow(clippy::doc_markdown, clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 slice S4: the effect table, the Ownership level of the verifier and its rules. Every rule has a
//! mutation test: a valid module, one change, and the rule's id in the answer. The table is compared with the
//! predicates of v1 (`v1_oracle`) on every program of `tests/programs`.
use oxiscript_ir::effects::*;
use oxiscript_ir::ownership_ext::{final_fields, ownership_report};
use oxiscript_ir::type_graph::TypeGraph;
use oxiscript_ir::*;

fn module(src: &str) -> Module {
    parse_module(src).unwrap_or_else(|e| panic!("{e}\n{src}"))
}

fn strict(m: &Module) -> Vec<VerifyError> {
    verify_with(m, VerifyOptions { level: VerifyLevel::OwnershipStrict, ..VerifyOptions::default() })
}

fn rules(m: &Module) -> Vec<String> {
    strict(m).iter().map(|e| format!("{}|{}", e.rule, e.msg)).collect()
}

fn has_rule(m: &Module, rule: &str) -> bool {
    strict(m).iter().any(|e| e.rule == rule)
}

const HDR: &str = "oxiir 2\nmodule \"t\"\n";

/// The base program: a string field read before a call that frees strings, kept alive by a retain; a `#final` link
/// read across a call that frees its target's type.
fn base() -> String {
    format!(
        r#"{HDR}
type Cell = struct {{ v: i32, name: str }}
type Env #final(p) = struct {{ p: ref Cell }}

data @d = "x"
global @g: ref Cell?

export func @clobber(%c: ref Cell, %new: own str) -> void {{
entry:
  setfield Cell.name %c, %new
  ret
}}

export func @dropg() -> void {{
entry:
  %null: ref Cell? = null
  global.set @g, %null
  ret
}}

export func @ok(%c: ref Cell) -> i32 {{
entry:
  %n: str = getfield Cell.name %c
  retain %n
  %d: str = str.const @d
  call @clobber(%c, %d)
  %l: i32 = str.len %n
  release %n
  ret %l
}}

export func @viaenv(%e: ref Env) -> i32 {{
entry:
  %p: ref Cell = getfield Env.p %e
  call @dropg()
  %v: i32 = getfield Cell.v %p
  ret %v
}}

export func @mk(%q: own ref Cell) -> ref Env {{
entry:
  %e: ref Env = alloc Env
  setfield.init Env.p %e, %q
  ret %e
}}
"#
    )
}

#[test]
fn the_base_program_passes_every_level() {
    let m = module(&base());
    assert_eq!(rules(&m), Vec::<String>::new());
    let rep = ownership_report(&m);
    assert_eq!((rep.errors.len(), rep.extended.len()), (0, 0), "{rep:#?}");
    assert!(final_fields(&m).contains("Env..p"));
}

#[test]
fn o1_a_leak_is_an_ownership_error() {
    let src = base().replace("  release %n\n", "");
    let m = module(&src);
    assert!(verify(&m).is_empty(), "Core accepts it");
    let e = verify_with(&m, VerifyOptions { level: VerifyLevel::Ownership, ..VerifyOptions::default() });
    assert!(e.iter().any(|e| e.rule == "O-1" && e.msg.contains("leak at ret")), "{e:#?}");
}

#[test]
fn o2_a_loaded_value_used_after_a_call_that_frees_its_type() {
    // without the retain/release pair the loaded string is only borrowed from `%c`, and `@clobber` frees strings
    let src = base().replace("  retain %n\n", "").replace("  release %n\n", "");
    let m = module(&src);
    let rep = ownership_report(&m);
    assert!(rep.errors.is_empty(), "the v1 model accepts it: {:#?}", rep.errors);
    assert!(rep.extended.iter().any(|e| e.rule == "O-2" && e.func.as_deref() == Some("ok")), "{:#?}", rep.extended);
    // at the plain Ownership level it is only reported
    assert!(verify_with(&m, VerifyOptions { level: VerifyLevel::Ownership, ..VerifyOptions::default() }).is_empty());
    assert!(has_rule(&m, "O-2"));
}

#[test]
fn o1_a_retain_of_an_unprotected_loaded_value() {
    // the retain moved behind the call: the load is no longer protected there
    let src = base().replace("  retain %n\n  %d: str = str.const @d\n  call @clobber(%c, %d)\n", "  %d: str = str.const @d\n  call @clobber(%c, %d)\n  retain %n\n");
    let m = module(&src);
    assert!(ownership_report(&m).extended.iter().any(|e| matches!(e.rule, "O-1" | "O-2")), "{:#?}", ownership_report(&m));
}

#[test]
fn o4_a_borrowed_operand_the_call_can_free() {
    let src = base().replace("  retain %n\n", "").replace("  release %n\n", "").replace("call @clobber(%c, %d)", "call @take(%n, %c)")
        + r#"
export func @take(%s: str, %c: ref Cell) -> void {
entry:
  %d: str = str.const @d
  setfield Cell.name %c, %d
  ret
}
"#;
    let m = module(&src);
    // BA-P2d-01 (v1's rule, kept in the model): an uncounted borrow handed to a call that can drop it
    let rep = ownership_report(&m);
    assert!(rep.errors.iter().any(|e| e.rule == "O-4" && e.msg.contains("passed to a call that can drop it")), "{:#?}", rep);
}

#[test]
fn o4b_a_final_chain_is_alive_while_its_root_is() {
    // `@viaenv` reads `Env.p` after a call that frees `Cell`: accepted because `Env.p` is `#final` (base program)
    let m = module(&base());
    assert!(!has_rule(&m, "O-2") && !has_rule(&m, "O-4"));
    // a non-init write of `Env.p` anywhere removes `#final`: the read is then unprotected
    let src = base()
        + r#"
export func @repoint(%e: ref Env, %q: own ref Cell) -> void {
entry:
  setfield Env.p %e, %q
  ret
}
"#;
    let src = src.replace("type Env #final(p)", "type Env");
    let m = module(&src);
    assert!(!final_fields(&m).contains("Env..p"));
    let rep = ownership_report(&m);
    assert!(rep.extended.iter().any(|e| e.rule == "O-2" && e.func.as_deref() == Some("viaenv")), "{:#?}", rep.extended);
}

#[test]
fn v_attr_3_final_is_recomputed() {
    // the attribute claims `p` is final, but a non-init setfield exists
    let src = base()
        + r#"
export func @repoint(%e: ref Env, %q: own ref Cell) -> void {
entry:
  setfield Env.p %e, %q
  ret
}
"#;
    let m = module(&src);
    assert!(strict(&m).iter().any(|e| e.rule == "V-ATTR-3" && e.msg.contains("Env")), "{:#?}", rules(&m));
    // a second `setfield.init` of the same field on the same object
    let src = base().replace("  setfield.init Env.p %e, %q\n", "  setfield.init Env.p %e, %q\n  retain %q\n  setfield.init Env.p %e, %q\n");
    let m = module(&src);
    assert!(strict(&m).iter().any(|e| e.rule == "V-ATTR-3" && e.msg.contains("second")), "{:#?}", rules(&m));
}

fn effects_src(attr: &str) -> String {
    format!(
        r#"{HDR}
import @log_write = "host:log@1" "write" (i32, u8, str) -> void
data @d = "x"

func @hello(%l: i32) -> void {{
entry:
  %lvl: u8 = const 2
  %s: str = str.const @d
  call @log_write(%l, %lvl, %s)
  ret
}}

export func @f(%n: i32, %l: i32) -> [i32] {attr} {{
entry:
  %a: [i32] = array.new %n
  jmp()
  ret %a
}}
"#
    )
    .replace("  jmp()\n", "")
}

#[test]
fn v_attr_2_effects_must_list_the_computed_effects() {
    let ok = module(&effects_src("#effects(alloc, panic)"));
    assert_eq!(verify(&ok), vec![]);
    // no attribute: unknown, not checked
    assert_eq!(verify(&module(&effects_src(""))), vec![]);
    let bad = module(&effects_src("#effects(alloc)"));
    let e = verify(&bad);
    assert!(e.iter().any(|e| e.rule == "V-ATTR-2" && e.msg.contains("panic")), "{e:#?}");
    // through a call: `@g` calls `@hello`, which uses host:log
    let src = effects_src("#effects(alloc, panic)") + "\nexport func @g(%l: i32) -> void #effects(panic) {\nentry:\n  call @hello(%l)\n  ret\n}\n";
    let e = verify(&module(&src));
    assert!(e.iter().any(|e| e.rule == "V-ATTR-2" && e.msg.contains("host:log")), "{e:#?}");
    let src = src.replace("#effects(panic)", "#effects(panic, host:log)");
    assert_eq!(verify(&module(&src)), vec![]);
}

#[test]
fn v_attr_2_loops_and_recursion_have_names_but_no_bits() {
    let src = format!(
        r#"{HDR}
export func @spin(%n: i32) -> i32 #effects(panic) {{
entry:
  br head(%n)
head(%i: i32):
  %z: i32 = const 0
  %c: bool = le %i, %z
  br_if %c, done(%i), body(%i)
body(%j: i32):
  %one: i32 = const 1
  %k: i32 = sub %j, %one
  br head(%k)
done(%r: i32):
  ret %r
}}

export func @rec(%n: i32) -> i32 #effects(panic) {{
entry:
  %r: i32 = call @rec(%n)
  ret %r
}}
"#
    );
    let m = module(&src);
    let e = verify(&m);
    assert!(e.iter().any(|e| e.rule == "V-ATTR-2" && e.msg.contains("`loops`")), "{e:#?}");
    assert!(e.iter().any(|e| e.rule == "V-ATTR-2" && e.msg.contains("`recursion`")), "{e:#?}");
}

// ---- the table -------------------------------------------------------------------------------------------------

/// One instance of every `Op` variant over the parameters of `@t(%0: ref Cell, %1: i32, %2: [ref Cell], %3: str,
/// %4: ref Cell?, %5: f64)`.
fn samples() -> Vec<Op> {
    let v = |i: u32| ValueId(i);
    let fr = FieldRef { ty: "Cell".into(), variant: None, field: "name".into() };
    vec![
        Op::Const(Const::Int(1)),
        Op::Null,
        Op::Uninit,
        Op::Bin { op: BinOp::Div, ovf: Ovf::Trap, a: v(1), b: v(1) },
        Op::Un { op: UnOp::Neg, ovf: Ovf::Trap, a: v(1) },
        Op::Cmp { op: CmpOp::Lt, a: v(1), b: v(1) },
        Op::Conv { ovf: Ovf::Trap, a: v(1) },
        Op::Bitcast { a: v(1) },
        Op::Select { cond: v(1), a: v(0), b: v(0) },
        Op::Alloc(TypeRef { ty: "Cell".into(), variant: None }),
        Op::GetField { field: fr.clone(), obj: v(0) },
        Op::SetField { field: fr.clone(), obj: v(0), val: v(3), init: false },
        Op::Tag { obj: v(0) },
        Op::IsUnique { obj: v(0) },
        Op::Clone { obj: v(0) },
        Op::ArrayNew { len: v(1) },
        Op::ArrayLen { arr: v(2) },
        Op::ArrayGet { arr: v(2), idx: v(1) },
        Op::ArraySet { arr: v(2), idx: v(1), val: v(0) },
        Op::ArrayPush { arr: v(2), val: v(0) },
        Op::StrConst { data: "d".into() },
        Op::StrLen { s: v(3) },
        Op::StrFromUtf8 { bytes: v(2), len: v(1) },
        Op::StrConcat { a: v(3), b: v(3) },
        Op::StrEq { a: v(3), b: v(3) },
        Op::StrCmp { a: v(3), b: v(3) },
        Op::StrSlice { s: v(3), lo: v(1), hi: v(1) },
        Op::StrByte { s: v(3), idx: v(1) },
        Op::StrFromF64 { x: v(5) },
        Op::StrFromF32 { x: v(5) },
        Op::ArrayEmpty,
        Op::ArrayConst { data: "d".into() },
        Op::ArrayPop { arr: v(2) },
        Op::IsNull { val: v(4) },
        Op::Opt { val: v(0) },
        Op::Unopt { val: v(4) },
        Op::ClosureNew { env: "Cell".into(), func: "t".into(), captures: vec![v(0)] },
        Op::Call { callee: "t".into(), args: vec![v(0), v(1), v(2), v(3), v(4), v(5)] },
        Op::CallClosure { callee: v(0), args: vec![] },
        Op::Intrinsic { name: "x".into(), args: vec![] },
        Op::Retain { val: v(0) },
        Op::Release { val: v(0) },
        Op::GlobalGet { name: "g".into() },
        Op::GlobalSet { name: "g".into(), val: v(4) },
        Op::Load { ptr: v(1), offset: 0 },
        Op::Store { ptr: v(1), offset: 0, val: v(1) },
        Op::Refine { val: v(1), facts: FactSet::default() },
        Op::AssertFact { val: v(1), facts: FactSet::default() },
        Op::CapNone,
        Op::ArrayGetNb { arr: v(2), idx: v(1) },
        Op::ArraySetNb { arr: v(2), idx: v(1), val: v(0) },
        Op::StrByteNb { s: v(3), idx: v(1) },
    ]
}

fn table_module() -> Module {
    module(&format!(
        r#"{HDR}
type Cell = struct {{ v: i32, name: str }}
global @g: ref Cell?
export func @t(%0: ref Cell, %1: i32, %2: [ref Cell], %3: str, %4: ref Cell?, %5: f64) -> void {{
entry:
  ret
}}
"#
    ))
}

#[test]
fn every_op_variant_has_an_entry() {
    // SG-4: `op_effects` has no wildcard arm (adding a variant does not compile); this test builds one instance of
    // every variant and checks the table's answers are consistent with the older per-op predicates.
    let ops = samples();
    let mut seen = vec![false; OP_VARIANTS];
    for op in &ops {
        seen[op_variant_index(op)] = true;
    }
    assert!(seen.iter().all(|s| *s), "a variant has no sample: {seen:?}");
    assert_eq!(ops.len(), OP_VARIANTS);
    let m = table_module();
    let tg = TypeGraph::build(&m);
    let cs = CallSummaries::build(&m, &tg);
    let ctx = EffectCtx { m: &m, tg: &tg, func_ix: &cs.func_ix, drops: Some(&cs.drops) };
    let f = &m.funcs[0];
    let tys: Vec<&Ty> = f.values.iter().map(|v| &v.ty).collect();
    for op in &ops {
        let e = op_effects(&ctx, f, op);
        assert_eq!(e.effects.contains(Effects::TRAP), op.may_trap() || e.effects.contains(Effects::TRAP), "{op:?}");
        if op.may_trap() {
            assert!(e.effects.contains(Effects::TRAP), "{op:?}: may_trap without TRAP");
        }
        if op.allocates() {
            assert!(e.effects.contains(Effects::ALLOC), "{op:?}: allocates without ALLOC");
        }
        // frees is a subset of dangerous, for every type of the function
        for t in &tys {
            if e.frees_ty(&tg, t) {
                assert!(e.dangerous_for(&tg, t) || e.effects.contains(Effects::CALL), "{op:?} frees {t:?} but is not dangerous");
            }
        }
    }
    // spot checks of the bits
    let by = |i: usize| op_effects(&ctx, f, &ops[i]).effects;
    assert!(by(41).contains(Effects::RC | Effects::DROP), "release");
    assert!(by(40) == Effects::RC, "retain");
    assert!(by(13).contains(Effects::UNIQUE_TEST), "is_unique");
    assert!(by(19).contains(Effects::RESIZE | Effects::WRITE_HEAP | Effects::ALLOC), "array.push");
    assert!(by(10).contains(Effects::READ_HEAP) && !by(10).contains(Effects::DROP), "getfield");
    assert!(by(42).contains(Effects::READ_GLOBAL) && by(43).contains(Effects::WRITE_GLOBAL));
    assert!(by(38).contains(Effects::CALL));
    assert_eq!(terminator_effects(&Terminator::Await { site: ValueId(0), awaited: vec![], scopes: vec![], resume: Target { block: BlockId(0), args: vec![] } }).effects, Effects::all());
}

#[test]
fn an_import_call_has_host_and_every_barrier() {
    let m = module(&effects_src(""));
    let tg = TypeGraph::build(&m);
    let cs = CallSummaries::build(&m, &tg);
    let ctx = EffectCtx { m: &m, tg: &tg, func_ix: &cs.func_ix, drops: Some(&cs.drops) };
    let f = m.funcs.iter().find(|f| f.name == "hello").unwrap();
    let call = f.blocks[0].insts.iter().find(|i| matches!(i.op, Op::Call { .. })).unwrap();
    let e = op_effects(&ctx, f, &call.op);
    assert!(e.effects.contains(Effects::HOST | Effects::CALL));
    assert_eq!(e.host, Some("host:log@1"));
    assert!(matches!(e.dangerous, TypeSet::All));
}

#[test]
fn the_table_reproduces_the_predicates_of_v1() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs");
    let mut total = 0u64;
    for e in std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()) {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "oxir") {
            let m = module(&std::fs::read_to_string(&p).unwrap());
            let (n, bad) = ownership::v1_oracle::compare(&m);
            assert!(bad.is_empty(), "{}: {bad:#?}", p.display());
            total += n;
        }
    }
    assert!(total > 100, "{total}");
}

// ---- O-4b: the count needed is that of the root, per consumption ----------------------------------------------

fn final_chain_src(body: &str) -> String {
    format!(
        r#"{HDR}
type Cell = struct {{ v: i32, name: str }}
type Env #final(p) = struct {{ p: ref Cell }}

export func @take2(%a: own ref Env, %c: ref Cell) -> void {{
entry:
  release %a
  ret
}}

export func @bad(%e: own ref Env) -> void {{
entry:
  %p: ref Cell = getfield Env.p %e
{body}
  ret
}}
"#
    )
}

#[test]
fn o4b_a_call_that_consumes_the_root_needs_one_more_count() {
    // `%e` has count 1 and the call consumes it, so the child read from its `#final` field is not kept alive by it
    let m = module(&final_chain_src("  call @take2(%e, %p)"));
    let rep = ownership_report(&m);
    assert!(rep.errors.iter().any(|e| e.rule == "O-4" && e.func.as_deref() == Some("bad")), "{rep:#?}");
    // with a count of its own (retain before, release after) the root outlives the call: accepted
    let m = module(&final_chain_src("  retain %e\n  call @take2(%e, %p)\n  %q: ref Cell = getfield Env.p %e\n  release %e"));
    let rep = ownership_report(&m);
    assert!(rep.errors.is_empty() && rep.extended.is_empty(), "{rep:#?}");
}

// ---- effect miscompilation tests (spec 3.6, "Wrong = conservative") ------------------------------------------------

/// One case per barrier of the table: `retain %n; <op>; use %n; release %n` where `%n` is a string borrowed from a
/// field. The pair may only be removed when `<op>` cannot free a string; every case below can, so the optimiser must
/// keep the retain. If the table lost the bit of that operation, the retain would be elided and the use after the op
/// would read a freed string (a miscompilation the opt-0/opt-1 differential of the wasm suites would catch at run
/// time; here the optimiser's decision is checked directly). The control case (`const`) shows the test can see the
/// elision.
fn barrier_case(extra_params: &str, op: &str, tail: &str) -> String {
    format!(
        r#"{HDR}
type Cell = struct {{ v: i32, name: str }}
global @g: str?
import @imp = "host:log@1" "w" (i32, str) -> void

export func @freer(%c: ref Cell, %s: own str) -> void {{
entry:
  setfield Cell.name %c, %s
  ret
}}

export func @f(%c: ref Cell, %arr: [str], %o: own str, %cl: fn() -> void{extra_params}) -> i32 {{
entry:
  %n: str = getfield Cell.name %c
  retain %n
{op}
  %l: i32 = str.len %n
  release %n
{tail}
  ret %l
}}
"#
    )
}

#[test]
fn every_barrier_of_the_table_keeps_a_protecting_retain() {
    let rel = "  release %o";
    let cases: Vec<(&str, String, bool)> = vec![
        ("release", barrier_case("", "  release %o", ""), true),
        ("setfield", barrier_case("", "  setfield Cell.name %c, %o", ""), true),
        ("array.set", barrier_case("", "  %z: i32 = const 0\n  array.set %arr, %z, %o", ""), true),
        ("array.push", barrier_case("", "  array.push %arr, %o", ""), true),
        ("array.pop", barrier_case("", "  %p: str = array.pop %arr", &format!("  release %p\n{rel}")), true),
        ("global.set", barrier_case("", "  %op: str? = opt %o\n  global.set @g, %op", ""), true),
        ("call (summary reaches str)", barrier_case("", "  call @freer(%c, %o)", ""), true),
        ("import call", barrier_case("", "  %lv: i32 = const 2\n  call @imp(%lv, %o)", rel), true),
        ("call_closure", barrier_case("", "  call_closure %cl()", rel), true),
        ("clone", barrier_case("", "  %cc: ref Cell = clone %c", &format!("  release %cc\n{rel}")), true),
        ("is_unique", barrier_case("", "  %u: bool = is_unique %c", rel), true),
        // control: nothing in the window can free anything, the pair is elided
        ("const (control)", barrier_case("", "  %k: i32 = const 1", rel), false),
    ];
    for (name, src, keeps) in cases {
        let mut m = module(&src);
        assert_eq!(verify(&m), vec![], "{name}: the case must be a valid module\n{src}");
        let rep = ownership_report(&m);
        assert!(rep.errors.is_empty(), "{name}: {:#?}\n{src}", rep.errors);
        let before = opt::count_rc(&m).0;
        opt::optimize(&mut m, 1);
        let after = opt::count_rc(&m).0;
        assert_eq!(after < before, !keeps, "{name}: retains {before} -> {after}\n{}", print_module(&m));
        assert!(ownership_report(&m).errors.is_empty(), "{name}: the optimised module breaks the model");
    }
}
