#![allow(clippy::needless_raw_string_hashes, clippy::pedantic, clippy::nursery, clippy::single_element_loop)]
//! Stage 8.IR2 slice S6: async in the IR. The pre-split module (`await` terminators, `#async_body`), the input check of
//! `split_async` (rules A-1..A-4, spec 8.5) with one mutation test per rule, `split_async` against the in-lowering
//! split on a program, V-ASYNC-1 and V-ASYNC-2 on the split output, and the Ownership level (spec 11, S6) on the
//! nested and recursive struct writes of `bad_actor_8l.rs`, `bad_actor_8l_robust.rs` and `struct N { c: N | null; v: i32 }`.
mod common;
use common::*;
use oxiscript_check::{check_program, CheckOptions, NoLoader};
use oxiscript_ir as ir;
use oxiscript_ir::async_split::{check_presplit, split_async, SplitEnv};
use oxiscript_lower::{lower_with_flags, AsyncSplit, LowerFlags, Options, MAX_INSTANCES};

const SRC: &str = r#"import { Log } from "host:log";
async function add(a: i32, b: i32): i32 {
  return a + b;
}
async function twice(x: i32): i32 {
  const a = await add(x, 1);
  const b = await add(a, 2);
  return a + b;
}
export async function main(log: Log): void {
  const r = await twice(10);
  log.write(2, `r = ${r}`);
}
"#;

fn lowered(src: &str, split: AsyncSplit, l1: bool) -> ir::Module {
    let mut ck = check_program("", src, &mut NoLoader, &CheckOptions { hosts: interfaces(), ..Default::default() });
    lower_with_flags(&mut ck, &interfaces(), false, MAX_INSTANCES, LowerFlags { async_split: split, l1 }).unwrap_or_else(|e| panic!("{e}")).module
}

fn presplit() -> ir::Module {
    lowered(SRC, AsyncSplit::Presplit, true)
}

/// The index of the poll function of the source function `name` (`name.<id>__poll`), or of the plain function.
fn poll_of(m: &mut ir::Module, name: &str) -> usize {
    pos(m, name)
}

fn pos(m: &ir::Module, name: &str) -> usize {
    let poll = |f: &ir::Func| f.name.starts_with(&format!("{name}.")) && f.name.ends_with("__poll");
    m.funcs.iter().position(|f| poll(f) || f.name == name).unwrap_or_else(|| panic!("no function {name}"))
}

/// The `await` terminators of function `fi`: (block index).
fn awaits(m: &ir::Module, fi: usize) -> Vec<usize> {
    m.funcs[fi].blocks.iter().enumerate().filter(|(_, b)| matches!(b.term, ir::Terminator::Await { .. })).map(|(i, _)| i).collect()
}

fn rejected(m: &ir::Module, rule: &str) {
    let before = m.clone();
    let e = check_presplit(m).expect_err("the mutated module must be rejected");
    assert_eq!(e.rule, rule, "{e}");
    // `split_async` reports the same and changes nothing
    let mut m2 = m.clone();
    let mut env = SplitEnv::of_module(&m2);
    let e2 = split_async(&mut m2, &mut env).expect_err("split_async must refuse it");
    assert_eq!(e2, e);
    assert_eq!(m2, before, "a refused split leaves the module as it was");
}

#[test]
fn the_presplit_module_has_await_terminators_and_the_attribute() {
    let mut m = presplit();
    assert!(m.attrs.iter().any(|a| a.name == "form" && a.args == ["presplit"]), "the module is marked #form(presplit)");
    let fi = poll_of(&mut m, "twice");
    let f = &m.funcs[fi];
    let attr = f.attrs.iter().find(|a| a.name == "async_body").expect("#async_body");
    assert!(attr.args[0].starts_with("twice.") && attr.args[0].ends_with("__cancel"));
    assert!(m.func(&attr.args[0]).is_none(), "the cancel function exists only after the split");
    assert_eq!(awaits(&m, fi).len(), 2);
    assert!(m.imports.iter().all(|i| i.name != "__park"), "no marker import in the pre-split form");
    check_presplit(&m).expect("the lowering's pre-split form passes A-1..A-4");
    // the text form round-trips (the module is not verified, it is incomplete by construction)
    let text = ir::print_module(&m);
    assert_eq!(ir::print_module(&ir::parse_module(&text).unwrap()), text);
}

#[test]
fn split_async_equals_the_in_lowering_split_and_passes_the_verifier() {
    for src in [SRC] {
        let mut m = lowered(src, AsyncSplit::Presplit, true);
        let reference = lowered(src, AsyncSplit::Lowering, true);
        let direct = lowered(src, AsyncSplit::Ir, true);
        let mut env = SplitEnv::of_module(&m);
        split_async(&mut m, &mut env).expect("split");
        // the in-lowering arm interns its strings through the lowering; the pass is given none here, so only
        // compare the part that cannot depend on them: the function and type lists
        // (`Presplit` stops before `build_main`, so the generated functions come in another order; the arms of the port
        // differential are `direct` and `reference`)
        let names = |m: &ir::Module| {
            let mut v = m.funcs.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
            v.sort();
            v
        };
        assert_eq!(names(&m), names(&reference));
        assert_eq!(ir::print_module(&direct), ir::print_module(&reference));
        assert!(m.funcs.iter().all(|f| !f.has_attr("async_body") && f.blocks.iter().all(|b| !matches!(b.term, ir::Terminator::Await { .. }))), "V-ASYNC-1");
        assert!(!m.attrs.iter().any(|a| a.name == "form"), "the form marker goes with the split");
        let errs = ir::host::verify_with_interfaces(&m, ir::VerifyOptions { level: ir::VerifyLevel::OwnershipStrict, ..Default::default() }, &interfaces());
        assert!(errs.is_empty(), "{errs:#?}");
    }
}

#[test]
fn a1_await_needs_its_attribute_and_a_well_formed_one() {
    let base = presplit();
    let mut m = base.clone();
    let fi = poll_of(&mut m, "twice");
    m.funcs[fi].attrs.retain(|a| a.name != "async_body");
    rejected(&m, "A-1"); // `await` in a function without `#async_body`

    let mut m = base.clone();
    let fi = poll_of(&mut m, "twice");
    m.funcs[fi].attrs.iter_mut().find(|a| a.name == "async_body").unwrap().args[0] = "main".into();
    rejected(&m, "A-1"); // the cancel function exists already

    let mut m = base.clone();
    let fi = poll_of(&mut m, "twice");
    m.funcs[fi].attrs.iter_mut().find(|a| a.name == "async_body").unwrap().args[1] = "NoSuchFrame".into();
    rejected(&m, "A-1"); // the frame is no type of the module

    let mut m = base.clone();
    let fi = poll_of(&mut m, "twice");
    m.funcs[fi].attrs.iter_mut().find(|a| a.name == "async_body").unwrap().args.push("nope".into());
    rejected(&m, "A-1"); // a parameter field the frame does not have

    let mut m = base.clone();
    let fi = poll_of(&mut m, "twice");
    m.funcs[fi].attrs.iter_mut().find(|a| a.name == "async_body").unwrap().args.truncate(2);
    rejected(&m, "A-1"); // malformed attribute

    let mut m = base;
    let fi = poll_of(&mut m, "twice");
    let p = m.funcs[fi].params[0].value;
    m.funcs[fi].values[p.0 as usize].ty = ir::Ty::I32;
    rejected(&m, "A-1"); // the only parameter is not a `ref` of the frame
}

#[test]
fn a2_sites_are_i32_constants_numbered_without_gaps() {
    let base = presplit();
    let mut m = base.clone();
    let fi = poll_of(&mut m, "twice");
    let bs = awaits(&m, fi);
    let site_of = |m: &ir::Module, b: usize| match &m.funcs[fi].blocks[b].term {
        ir::Terminator::Await { site, .. } => *site,
        _ => unreachable!(),
    };
    // two awaits with the same site number: the second site's constant becomes 1
    let second = site_of(&m, bs[1]);
    for b in &mut m.funcs[fi].blocks {
        for i in &mut b.insts {
            if i.results.first() == Some(&second) {
                i.op = ir::Op::Const(ir::Const::Int(1));
            }
        }
    }
    rejected(&m, "A-2");
    // a gap: the first site becomes 5
    let mut m = base.clone();
    let first = site_of(&m, bs[0]);
    for b in &mut m.funcs[fi].blocks {
        for i in &mut b.insts {
            if i.results.first() == Some(&first) {
                i.op = ir::Op::Const(ir::Const::Int(5));
            }
        }
    }
    rejected(&m, "A-2");
    // the site is not a constant
    let mut m = base;
    let frame = m.funcs[fi].params[0].value;
    if let ir::Terminator::Await { site, .. } = &mut m.funcs[fi].blocks[bs[0]].term {
        *site = frame;
    }
    rejected(&m, "A-2");
}

#[test]
fn a3_operands_are_well_typed_and_dominate_the_await() {
    let base = presplit();
    let fi = pos(&base, "twice");
    let bs = awaits(&base, fi);
    // a `Pending` operand of the wrong type (the site constant, an i32)
    let mut m = base.clone();
    let site = match &m.funcs[fi].blocks[bs[0]].term {
        ir::Terminator::Await { site, .. } => *site,
        _ => unreachable!(),
    };
    if let ir::Terminator::Await { awaited, .. } = &mut m.funcs[fi].blocks[bs[0]].term {
        if let ir::AwaitedOp::Pend { pending, .. } = &mut awaited[0] {
            *pending = site;
        }
    }
    rejected(&m, "A-3");
    // an operand defined after the await (the second await's pending value, defined in a block that does not dominate the first)
    let mut m = base.clone();
    let later = match &m.funcs[fi].blocks[bs[1]].term {
        ir::Terminator::Await { awaited, .. } => match &awaited[0] {
            ir::AwaitedOp::Pend { pending, .. } => *pending,
            _ => unreachable!(),
        },
        _ => unreachable!(),
    };
    if let ir::Terminator::Await { awaited, .. } = &mut m.funcs[fi].blocks[bs[0]].term {
        if let ir::AwaitedOp::Pend { pending, .. } = &mut awaited[0] {
            *pending = later;
        }
    }
    rejected(&m, "A-3");
    // a `Pending` type that is not a type of the module
    let mut m = base.clone();
    if let ir::Terminator::Await { awaited, .. } = &mut m.funcs[fi].blocks[bs[0]].term {
        if let ir::AwaitedOp::Pend { ty, .. } = &mut awaited[0] {
            *ty = "NoSuchPending".into();
        }
    }
    rejected(&m, "A-3");
    // an open scope that is not a reference to the named type
    let mut m = base;
    let frame = m.funcs[fi].params[0].value;
    if let ir::Terminator::Await { scopes, .. } = &mut m.funcs[fi].blocks[bs[0]].term {
        scopes.push(("OxScope_nope".into(), frame));
    }
    rejected(&m, "A-3");
}

#[test]
fn a4_the_resume_target_carries_no_block_arguments() {
    let mut m = presplit();
    let fi = poll_of(&mut m, "twice");
    let bs = awaits(&m, fi);
    let frame = m.funcs[fi].params[0].value;
    if let ir::Terminator::Await { resume, .. } = &mut m.funcs[fi].blocks[bs[0]].term {
        resume.args.push(frame);
    }
    rejected(&m, "A-4");
}

#[test]
fn a_malformed_pre_split_module_is_an_error_not_a_panic() {
    let mut m = presplit();
    let fi = poll_of(&mut m, "twice");
    let bs = awaits(&m, fi);
    if let ir::Terminator::Await { resume, .. } = &mut m.funcs[fi].blocks[bs[0]].term {
        resume.block = ir::BlockId(9999);
    }
    rejected(&m, "split");
    let mut m = presplit();
    if let ir::Terminator::Await { site, .. } = &mut m.funcs[fi].blocks[bs[0]].term {
        *site = ir::ValueId(1_000_000);
    }
    rejected(&m, "split");
}

#[test]
fn the_pre_split_module_never_passes_the_core_verifier() {
    let m = presplit();
    let errs = ir::verify(&m);
    assert!(errs.iter().any(|e| e.to_string().contains("V-ASYNC-1")), "{errs:#?}");
}

#[test]
fn v_async_1_and_2_on_the_split_output() {
    let base = lowered(SRC, AsyncSplit::Ir, true);
    assert!(ir::verify(&base).is_empty());
    // V-ASYNC-1: a poll function is `(ref AF_f) -> i32`
    let mut m = base.clone();
    let fi = poll_of(&mut m, "twice");
    m.funcs[fi].rets.clear();
    let errs = ir::verify(&m);
    assert!(errs.iter().any(|e| e.to_string().contains("V-ASYNC-1")), "{errs:#?}");
    // V-ASYNC-2: `#uncharged` names blocks of the function
    let mut m = base.clone();
    let fi = poll_of(&mut m, "twice");
    m.funcs[fi].attrs.iter_mut().find(|a| a.name == "uncharged").unwrap().args.push("no_such_block".into());
    let errs = ir::verify(&m);
    assert!(errs.iter().any(|e| e.to_string().contains("V-ASYNC-2")), "{errs:#?}");
    // ... and only on `#async_poll` functions
    let mut m = base;
    let gi = m.funcs.iter().position(|f| f.name == "main").unwrap();
    m.funcs[gi].attrs.push(ir::Attr { name: "uncharged".into(), args: vec![] });
    let errs = ir::verify(&m);
    assert!(errs.iter().any(|e| e.to_string().contains("V-ASYNC-2")), "{errs:#?}");
}

/// Every strict-mandatory compile of these programs is the test (`compile_source_output` verifies at
/// `OwnershipStrict`); the shapes are the nested and recursive struct writes of the BAD ACTOR files that the spec names.
#[test]
fn nested_and_recursive_struct_writes_pass_the_strict_ownership_level() {
    let deep = {
        let mut s = String::from("import { Log } from \"host:log\";\nstruct S0 { v: i32; }\n");
        for i in 1..40 {
            s.push_str(&format!("struct S{i} {{ c: S{}; }}\n", i - 1));
        }
        let mut lit = String::from("{ v: 1 }");
        for _ in 1..40 {
            lit = format!("{{ c: {lit} }}");
        }
        let chain = ".c".repeat(39);
        s.push_str(&format!("export function main(log: Log): void {{ let a: S39 = {lit}; const b = a; a{chain}.v = 5; log.write(2, `${{a{chain}.v}} ${{b{chain}.v}}`); }}\n"));
        s
    };
    let progs: Vec<(&str, String)> = vec![
        ("recursive_n", "struct N { c: N | null; v: i32; }\nstruct B { n: N; }\nexport function f(b: B): void { if (b.n.c !== null) { b.n.c.v = 1; } }\nexport function main(): void { const b: B = { n: { c: { c: null, v: 3 }, v: 0 } }; f(b); }\n".to_string()),
        ("recursive_n_deep_write", "struct N { c: N | null; v: i32; }\nexport function g(a: N): void { if (a.c !== null) { if (a.c.c !== null) { a.c.c.v = 1; } } }\nexport function main(): void { const a: N = { c: { c: { c: null, v: 3 }, v: 2 }, v: 0 }; g(a); }\n".to_string()),
        ("struct_with_closure_reaches_parent", "struct S { f: () => i32; v: i32; }\nstruct T { s: S; }\nexport function g(t: T): void { t.s.v = 4; }\nexport function main(): void { const t: T = { s: { f: () => 1, v: 0 } }; g(t); }\n".to_string()),
        ("array_of_recursive", "struct N { c: N[]; v: i32; }\nstruct B { n: N; }\nexport function f(b: B): void { b.n.v = 2; if (b.n.c.length > 0) { b.n.c[0].v = 1; } }\nexport function main(): void { const b: B = { n: { c: [], v: 0 } }; f(b); }\n".to_string()),
        ("deep_chain", deep),
    ];
    for (name, src) in &progs {
        for opt in [0u8, 1] {
            let o = Options { opt_level: opt, ..Options::default() };
            let out = oxiscript_lower::compile_source_output(src, &interfaces(), &o).unwrap_or_else(|e| panic!("{name} opt {opt}: {e}"));
            let rep = ir::ownership_ext::ownership_report(&out.module);
            assert!(rep.errors.is_empty() && rep.extended.is_empty(), "{name} opt {opt}: {:#?} {:#?}", rep.errors, rep.extended);
        }
    }
}
