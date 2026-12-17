#![allow(clippy::doc_markdown, clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 slice S1: capability types, fact types and the new operations (text form, verifier rules, mutation
//! tests). Every verifier rule of the slice has a test here that applies one mutation to a valid module and checks
//! that the verifier rejects it with the rule's id.
use oxiscript_ir::*;

fn errs(src: &str) -> Vec<String> {
    let m = parse_module(src).unwrap_or_else(|e| panic!("{e}\n{src}"));
    verify(&m).into_iter().map(|e| e.to_string()).collect()
}

fn rejected(src: &str, rule: &str) {
    let e = errs(src);
    assert!(e.iter().any(|m| m.contains(rule)), "expected {rule}, got {e:#?}\n{src}");
}

const HDR: &str = "oxiir 2\nmodule \"t\"\n";

/// A valid v2 program: a capability from `main`, passed to a host import, kept in a struct and an array.
fn valid() -> String {
    format!(
        "{HDR}
type Holder = struct {{ log: cap \"host:log@1\" }}

import @log_write = \"host:log@1\" \"write\" (cap \"host:log@1\", u8, str) -> void

data @s = \"x\"

export func @main(%log: cap \"host:log@1\") -> void {{
entry:
  %h: ref Holder = alloc Holder
  setfield.init Holder.log %h, %log
  %none: cap \"host:log@1\" = cap.none
  %same: bool = eq %log, %none
  %pick: cap \"host:log@1\" = select %same, %none, %log
  %lvl: u8 = const 2
  %m: str = str.const @s
  call @log_write(%pick, %lvl, %m)
  %n: i32 = const 2
  %arr: [cap \"host:log@1\"] = array.new %n
  %zero: i32 = const 0
  %first: cap \"host:log@1\" = array.get %arr, %zero
  call @log_write(%first, %lvl, %m)
  release %arr
  release %h
  ret
}}
"
    )
}

#[test]
fn a_valid_capability_module_verifies_and_round_trips() {
    let src = valid();
    assert_eq!(errs(&src), Vec::<String>::new());
    let m = parse_module(&src).unwrap();
    assert!(m.uses_caps());
    assert_eq!(print_module(&m), src.trim_start_matches('\n'));
    assert_eq!(parse_module(&print_module(&m)).unwrap(), m);
}

#[test]
fn v1_text_reads_v1_and_rejects_v2_forms() {
    let v1 = "oxiir 1\nmodule \"t\"\n\nfunc @f() -> void {\nentry:\n  ret\n}\n";
    let m1 = parse_module(v1).unwrap();
    assert_eq!(print_module(&m1), v1.replacen("oxiir 1", "oxiir 2", 1));
    for (what, body) in [
        ("cap type", "func @f(%a: cap \"host:log@1\") -> void {\nentry:\n  ret\n}\n"),
        ("cap.none", "func @f() -> void {\nentry:\n  %a: i32 = cap.none\n  ret\n}\n"),
        ("refined type", "func @f(%n: i32) -> void {\nentry:\n  %a: i32!{lt(5)} = refine %n {lt(5)}\n  ret\n}\n"),
        ("refine", "func @f(%n: i32) -> void {\nentry:\n  %a: i32 = refine %n {lt(5)}\n  ret\n}\n"),
        ("await", "func @f(%n: i32) -> void {\nentry:\n  await %n [] scopes [], resume entry()\n}\n"),
    ] {
        let text = format!("oxiir 1\nmodule \"t\"\n{body}");
        let e = parse_module(&text).unwrap_err();
        assert!(e.msg.contains("oxiir 2"), "{what}: {e}");
        // the same text with the version 2 header parses
        assert!(parse_module(&text.replacen("oxiir 1", "oxiir 2", 1)).is_ok(), "{what}");
    }
}

#[test]
fn facts_and_await_round_trip() {
    let src = format!(
        "{HDR}
type OxPend_6 = struct {{ x: i32 }}

func @g(%n: i32, %a: [i32], %o: ref OxPend_6?) -> void {{
entry:
  %i: i32!{{lt(%n), ge(0), ne(-3)}} = refine %n {{lt(%n), ge(0), ne(-3)}}
  %j: i32!{{inbounds(%a)}} = refine %n {{inbounds(%a)}}
  %nn: ref OxPend_6?!{{nonnull}} = refine %o {{nonnull}}
  assert.fact %i {{ge(0)}}
  ret
}}

func @h(%site: i32, %p: ref OxPend_6, %sc: ref OxPend_6, %op: i32, %cap: cap \"host:timer@1\") -> void {{
entry:
  await %site [pend OxPend_6 %p, task %p, hostop @timer_cancel %cap, %op] scopes [OxPend_6 %sc], resume check(%p)
check(%x: ref OxPend_6):
  ret
}}
"
    );
    let m = parse_module(&src).unwrap();
    let again = print_module(&m);
    assert_eq!(again, src.trim_start_matches('\n'));
    assert_eq!(parse_module(&again).unwrap(), m);
    // the fact operands are reachable without being run-time operands
    let g = m.func("g").unwrap();
    assert_eq!(g.blocks[0].insts[0].op.fact_operands().len(), 1);
    assert_eq!(g.blocks[0].insts[0].op.operands().len(), 1);
    // the await terminator exposes its operands and its resume target
    let h = m.func("h").unwrap();
    assert_eq!(h.blocks[0].term.targets().len(), 1);
    assert_eq!(h.blocks[0].term.operands().len(), 1 + 1 + 1 + 2 + 1 + 1);
}

#[test]
fn c2_a_capability_is_never_forged() {
    // from a constant
    rejected(&valid().replace("%none: cap \"host:log@1\" = cap.none", "%none: cap \"host:log@1\" = const 0"), "constant does not fit");
    // by a conversion or a bitcast
    rejected(&valid().replace("%none: cap \"host:log@1\" = cap.none", "%k: i32 = const 0\n  %none: cap \"host:log@1\" = conv %k"), "conv");
    rejected(&valid().replace("%none: cap \"host:log@1\" = cap.none", "%k: i32 = const 0\n  %none: cap \"host:log@1\" = bitcast %k"), "bitcast");
    // a handle of another interface is not accepted where this one is expected
    let other = valid().replace("%lvl: u8 = const 2\n  %m: str = str.const @s\n  call @log_write(%pick,", "%lvl: u8 = const 2\n  %m: str = str.const @s\n  %o: cap \"host:fs@1\" = cap.none\n  call @log_write(%o,");
    rejected(&other, "argument 1 has type");
    // a handle cannot be nullable
    assert!(parse_module(&valid().replace("log: cap \"host:log@1\" }", "log: cap \"host:log@1\"? }")).is_err());
}

#[test]
fn c1_only_the_listed_instructions_produce_a_capability() {
    // array.const of a blob as `[cap]`: the element type is not a scalar
    let m = valid().replace("data @s = \"x\"", "data @s = \"x\"\nblob @b = \"01000000\"").replace("%arr: [cap \"host:log@1\"] = array.new %n", "%arr: [cap \"host:log@1\"] = array.const @b");
    rejected(&m, "array.const");
    // load of a capability from raw memory (trusted module, so that `load` is allowed at all)
    let raw = format!("{HDR}\nfunc @f(%p: ptr) -> void {{\nentry:\n  %c: cap \"host:log@1\" = load %p, 0\n  ret\n}}\n");
    let m = parse_module(&raw).unwrap();
    let e = verify_with(&m, VerifyOptions { allow_raw_memory: true, allow_user_bridge: false, ..VerifyOptions::default() });
    assert!(e.iter().any(|x| x.msg.contains("C-1")), "{e:?}");
    // an integer-to-capability conversion, a bitcast and `opt`/`unopt`/`is_null` on a capability
    rejected(&format!("{HDR}\nfunc @f(%n: i32) -> void {{\nentry:\n  %c: cap \"host:log@1\" = bitcast %n\n  ret\n}}\n"), "C-1");
    rejected(&format!("{HDR}\nfunc @f(%n: i32) -> void {{\nentry:\n  %c: cap \"host:log@1\" = conv %n\n  ret\n}}\n"), "C-1");
    rejected(&format!("{HDR}\nfunc @f(%c: cap \"host:log@1\") -> void {{\nentry:\n  %b: bool = is_null %c\n  ret\n}}\n"), "needs a nullable");
}

#[test]
fn c3_a_capability_is_never_converted_into_a_number() {
    for body in ["%n: i32 = conv %c", "%n: i32 = bitcast %c", "%n: i32 = add %c, %c", "%n: u32 = clz %c"] {
        rejected(&format!("{HDR}\nfunc @f(%c: cap \"host:log@1\") -> void {{\nentry:\n  {body}\n  ret\n}}\n"), "");
    }
}

#[test]
fn c3_no_arithmetic_or_ordering_on_capabilities() {
    rejected(&valid().replace("%same: bool = eq %log, %none", "%same: bool = lt %log, %none"), "ordering comparison");
    let add = valid().replace("%same: bool = eq %log, %none", "%x: cap \"host:log@1\" = add %log, %none\n  %same: bool = eq %log, %none");
    rejected(&add, "not defined");
    // eq between two interfaces
    let e = valid().replace("%same: bool = eq %log, %none", "%o: cap \"host:fs@1\" = cap.none\n  %same: bool = eq %log, %o");
    rejected(&e, "equal operand types");
}

#[test]
fn v_type_1_interface_names_and_placement() {
    rejected(&valid().replace("cap \"host:log@1\" }", "cap \"log\" }"), "V-TYPE-1");
    rejected(&valid().replace("cap \"host:log@1\" }", "cap \"host:log@0\" }"), "V-TYPE-1");
}

#[test]
fn v_op_capnone_needs_a_cap_result() {
    rejected(&valid().replace("%none: cap \"host:log@1\" = cap.none", "%none: i32 = cap.none"), "V-OP-CAPNONE");
}

#[test]
fn v_op_select_accepts_caps_of_one_interface_only() {
    let e = valid().replace("%pick: cap \"host:log@1\" = select %same, %none, %log", "%o: cap \"host:fs@1\" = cap.none\n  %pick: cap \"host:log@1\" = select %same, %o, %log");
    rejected(&e, "V-OP-SELECT");
}

#[test]
fn v_op_host_first_parameter_is_the_interface_capability() {
    // a module that uses capabilities passes them to imports; a plain i32 handle is rejected
    let bad = valid().replace("import @log_write = \"host:log@1\" \"write\" (cap \"host:log@1\",", "import @log_write = \"host:log@1\" \"write\" (i32,");
    rejected(&bad, "V-OP-HOST");
    // another interface's capability is rejected too
    let bad = valid().replace("import @log_write = \"host:log@1\" \"write\" (cap \"host:log@1\",", "import @log_write = \"host:log@1\" \"write\" (cap \"host:fs@1\",");
    rejected(&bad, "V-OP-HOST");
    // a v1 module (no capability anywhere) keeps its plain i32 handles
    let v1 = "oxiir 1\nmodule \"t\"\nimport @w = \"host:log@1\" \"write\" (i32, u8, str) -> void\nfunc @f() -> void {\nentry:\n  ret\n}\n";
    assert_eq!(errs(v1), Vec::<String>::new());
}

#[test]
fn v_type_2_facts_only_on_refine_results() {
    let ok_shape = format!("{HDR}\nfunc @f(%n: i32) -> void {{\nentry:\n  %a: i32!{{lt(5)}} = refine %n {{lt(5)}}\n  ret\n}}\n");
    // a refine with nothing that justifies its fact is not accepted: the only error is F-1
    let e = errs(&ok_shape);
    assert!(e.iter().all(|m| m.contains("F-1")) && !e.is_empty(), "{e:#?}");
    // a refined parameter, a refined constant, a refined block parameter: V-TYPE-2
    rejected(&format!("{HDR}\nfunc @f(%n: i32!{{lt(5)}}) -> void {{\nentry:\n  ret\n}}\n"), "V-TYPE-2");
    rejected(&format!("{HDR}\nfunc @f() -> void {{\nentry:\n  %a: i32!{{lt(5)}} = const 1\n  ret\n}}\n"), "V-TYPE-2");
    // a refined block parameter is justified by its incoming arguments since S5 (J1b): a constant that does not satisfy the
    // fact is not accepted, one that does is
    rejected(&format!("{HDR}\nfunc @f() -> void {{\nentry:\n  %c: i32 = const 9\n  br b(%c)\nb(%p: i32!{{lt(5)}}):\n  ret\n}}\n"), "V-TYPE-3");
    assert_eq!(errs(&format!("{HDR}\nfunc @f() -> void {{\nentry:\n  %c: i32 = const 1\n  br b(%c)\nb(%p: i32!{{lt(5)}}):\n  ret\n}}\n")), Vec::<String>::new());
    // the result type must be the base type with exactly the facts (a refine never changes the base type)
    rejected(&format!("{HDR}\nfunc @f(%n: i32) -> void {{\nentry:\n  %a: i64!{{lt(5)}} = refine %n {{lt(5)}}\n  ret\n}}\n"), "V-OP-REFINE");
    // kinds fit the base type; constants fit the base type
    rejected(&format!("{HDR}\nfunc @f(%n: f64) -> void {{\nentry:\n  %a: f64!{{lt(5)}} = refine %n {{lt(5)}}\n  ret\n}}\n"), "V-TYPE-2");
    rejected(&format!("{HDR}\nfunc @f(%n: i32) -> void {{\nentry:\n  %a: i32!{{lt(2147483648)}} = refine %n {{lt(2147483648)}}\n  ret\n}}\n"), "V-TYPE-2");
    rejected(&format!("{HDR}\nfunc @f(%n: i32) -> void {{\nentry:\n  %a: i32!{{nonnull}} = refine %n {{nonnull}}\n  ret\n}}\n"), "V-TYPE-2");
    // a fact about a value that is not defined before: not dominated
    rejected(&format!("{HDR}\nfunc @f(%n: i32) -> void {{\nentry:\n  %a: i32!{{lt(%b)}} = refine %n {{lt(%b)}}\n  %b: i32 = const 1\n  ret\n}}\n"), "dominated");
}

#[test]
fn fact_operand_ids_out_of_range_are_an_error_not_a_panic() {
    let m = parse_module(&format!("{HDR}\nfunc @f(%n: i32) -> void {{\nentry:\n  %a: i32!{{lt(5)}} = refine %n {{lt(5)}}\n  ret\n}}\n")).unwrap();
    let mut bad = m.clone();
    let f = &mut bad.funcs[0];
    f.values[1].ty = Ty::Refined(Box::new(Ty::I32), FactSet(vec![Fact::Lt(FactOperand::Val(ValueId(77)))]));
    assert!(verify(&bad).iter().any(|e| e.to_string().contains("out of range")));
    let mut bad = m;
    if let Op::Refine { facts, .. } = &mut bad.funcs[0].blocks[0].insts[0].op {
        facts.0.push(Fact::InBounds(ValueId(1000)));
    }
    assert!(verify(&bad).iter().any(|e| e.to_string().contains("out of range")));
    // printing a module with a bad id does not panic either
    let _ = print_module(&bad);
}

#[test]
fn v_type_3_subtyping() {
    let t = |f: Vec<Fact>| Ty::Refined(Box::new(Ty::I32), FactSet(f));
    let lt = Fact::Lt(FactOperand::Int(5));
    let ge = Fact::Ge(FactOperand::Int(0));
    assert!(t(vec![lt.clone(), ge.clone()]).is_subtype_of(&t(vec![lt.clone()])));
    assert!(!t(vec![lt.clone()]).is_subtype_of(&t(vec![lt.clone(), ge])));
    assert!(t(vec![lt]).is_subtype_of(&Ty::I32));
    assert!(!Ty::I32.is_subtype_of(&t(vec![Fact::NonNull])));
    assert!(Ty::I32.is_subtype_of(&Ty::I32));
}

#[test]
fn v_op_assert_needs_the_module_attribute_and_a_refined_operand() {
    let m = format!("{HDR}\nfunc @f(%n: i32) -> void {{\nentry:\n  assert.fact %n {{ge(0)}}\n  ret\n}}\n");
    rejected(&m, "V-OP-ASSERT");
    rejected(&m.replace("module \"t\"", "module \"t\" #check_facts"), "V-OP-ASSERT");
}

#[test]
fn v_type_4_leaf_is_recomputed() {
    let ok = format!("{HDR}\ntype P #leaf = struct {{ x: i32 }}\nfunc @f() -> void {{\nentry:\n  ret\n}}\n");
    assert_eq!(errs(&ok), Vec::<String>::new());
    rejected(&ok.replace("{ x: i32 }", "{ s: str }"), "V-TYPE-4");
}

#[test]
fn v_cfg_2_no_edge_enters_the_entry_block() {
    rejected(&format!("{HDR}\nfunc @f() -> void {{\nentry:\n  br entry()\n}}\n"), "V-CFG-2");
    assert_eq!(errs(&format!("{HDR}\nfunc @f() -> void {{\nentry:\n  br loop()\nloop:\n  br loop()\n}}\n")), Vec::<String>::new());
}

#[test]
fn v_async_1_await_does_not_pass_the_core_verifier() {
    rejected(&format!("{HDR}\nfunc @f(%n: i32) -> void {{\nentry:\n  await %n [] scopes [], resume next()\nnext:\n  ret\n}}\n"), "V-ASYNC-1");
    rejected(&format!("{HDR}\nfunc @f() -> void #async_body(c, F, 0) {{\nentry:\n  ret\n}}\n"), "V-ASYNC-1");
}

#[test]
fn flat_and_scalar_differ_for_caps() {
    let cap = Ty::Cap("host:log@1".into());
    assert!(cap.is_flat() && !cap.is_scalar() && !cap.is_managed());
    assert!(Ty::I32.is_flat() && Ty::I32.is_scalar());
    assert!(!Ty::Str.is_flat());
}

// ---- SG-2 / SG-8 without libFuzzer: mutated goldens never panic the parser, verifier or printer ----------------

#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

#[test]
fn mutated_goldens_never_panic_and_accepted_text_round_trips() {
    let seeds: Vec<String> = [
        include_str!("programs/host.oxir"),
        include_str!("programs_v2/host.oxir"),
        include_str!("programs_v2/rc.oxir"),
        include_str!("programs_v2/closure.oxir"),
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([valid()])
    .chain(std::iter::once(
        "oxiir 2\nmodule \"f\"\nfunc @g(%n: i32, %a: [i32]) -> void {\nentry:\n  %i: i32!{lt(%n), ge(0)} = refine %n {lt(%n), ge(0)}\n  %j: i32!{inbounds(%a)} = refine %n {inbounds(%a)}\n  await %n [pend X %a] scopes [S %a], resume entry()\n}\n".to_string(),
    ))
    .collect();
    let mut x: u64 = fuzz_seed::seed("mutated_goldens_never_panic", 0x1234_5678_9ABC_DEF1);
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let (mut parsed, mut total) = (0, 0);
    for s in &seeds {
        let bytes = s.as_bytes();
        for _ in 0..600 {
            let mut b = bytes.to_vec();
            for _ in 0..1 + next() % 3 {
                let i = (next() as usize) % b.len();
                match next() % 5 {
                    0 => b[i] = { let a = b"%@#!{}(),:[]=? \n0123456789xyz."; a[(next() as usize) % a.len()] },
                    1 => {
                        b.remove(i);
                    }
                    2 => b.insert(i, b"!{}%"[(next() as usize) % 4]),
                    3 => b.truncate(i.max(1)),
                    _ => {
                        let j = (next() as usize) % b.len();
                        b.swap(i, j);
                    }
                }
                if b.is_empty() {
                    b.push(b' ');
                }
            }
            let Ok(t) = String::from_utf8(b) else { continue };
            total += 1;
            let Ok(m) = parse_module(&t) else { continue };
            parsed += 1;
            let _ = verify_with(&m, VerifyOptions::default());
            let _ = verify_with(&m, VerifyOptions { allow_raw_memory: true, allow_user_bridge: true, ..VerifyOptions::default() });
            let text = print_module(&m);
            assert_eq!(parse_module(&text).as_ref(), Ok(&m), "parse(print(m)) != m for\n{t}");
        }
    }
    assert!(parsed > 50 && total > 1000, "{parsed}/{total}");
}

#[test]
fn v_type_1_a_cap_names_a_granted_interface() {
    let itfs = oxiscript_abi::idl::parse(oxiscript_abi::idl::EXAMPLE_LOG_IDL).unwrap();
    let m = parse_module(&valid()).unwrap();
    assert_eq!(host::verify_with_interfaces(&m, VerifyOptions::default(), &itfs), vec![]);
    // an interface the host did not grant, used only as a type
    let m = parse_module(&valid().replace("%none: cap \"host:log@1\" = cap.none", "%o: cap \"host:fs@1\" = cap.none\n  %none: cap \"host:log@1\" = cap.none")).unwrap();
    let e = host::verify_with_interfaces(&m, VerifyOptions::default(), &itfs);
    assert!(e.iter().any(|x| x.msg.contains("V-TYPE-1") && x.msg.contains("host:fs@1")), "{e:?}");
    // the typed boundary: the import signature of the interface has the capability first
    let sig = host::import_sig(itfs[0].find_fn("write").unwrap(), &itfs[0]);
    assert_eq!(sig.params[0], Ty::Cap("host:log@1".into()));
}
