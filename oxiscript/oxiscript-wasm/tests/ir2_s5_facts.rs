#![allow(clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 slice S5: what the Wasm backend does with facts (spec 6.4, F-7). A `refine` has no code and no local;
//! an `unopt` whose operand carries `NonNull` has no null test; an `unopt` of a plain operand keeps it (the decision
//! is read off the type of the operand at the use, never from the instruction before it); `assert.fact` is a run-time
//! check that traps `assert`.
mod common;
use common::*;
use oxiscript_ir::parse_module;
use oxiscript_wasm::{compile, Pipeline};

const HDR: &str = "oxiir 2\nmodule \"t\"\ntype N = struct { v: i32 }\n";

fn module(body: &str) -> oxiscript_ir::Module {
    let m = parse_module(&format!("{HDR}{body}")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(oxiscript_ir::verify(&m), vec![], "{body}");
    m
}

/// `g(o)` unwraps `o` after the null test; `f(a)` calls it with a fresh object, or with null when `a` is negative
/// (exports take scalars only).
fn guarded(refined: bool) -> String {
    let r = if refined { "  %nn: ref N?!{nonnull} = refine %o {nonnull}\n  %x: ref N = unopt %nn\n" } else { "  %x: ref N = unopt %o\n" };
    format!(
        "func @g(%o: ref N?) -> i32 {{\nentry:\n  %c: bool = is_null %o\n  br_if %c, none(), some()\nsome:\n{r}  %v: i32 = getfield N.v %x\n  ret %v\nnone:\n  %z: i32 = const 0\n  ret %z\n}}\nexport func @f(%a: i32) -> i32 {{\nentry:\n  %z: i32 = const 0\n  %neg: bool = lt %a, %z\n  br_if %neg, mo(), so()\nmo:\n  %n: ref N? = null\n  %r: i32 = call @g(%n)\n  ret %r\nso:\n  %o1: ref N = alloc N\n  setfield N.v %o1, %a\n  %o2: ref N? = opt %o1\n  %r2: i32 = call @g(%o2)\n  release %o2\n  ret %r2\n}}\n"
    )
}

fn wat(m: &oxiscript_ir::Module, pipeline: Pipeline) -> String {
    let w = compile(m, &oxiscript_wasm::CompileOptions { pipeline, ..opts() }).unwrap_or_else(|e| panic!("{e}"));
    wasmprinter::print_bytes(&w).unwrap()
}

#[test]
fn a_refine_costs_nothing_and_an_unopt_of_a_nonnull_operand_has_no_null_test() {
    for pipeline in [Pipeline::V1, Pipeline::V2] {
        let plain = wat(&module(&guarded(false)), pipeline);
        let refined = wat(&module(&guarded(true)), pipeline);
        // the plain one traps on a null operand, the refined one cannot
        assert!(plain.matches("unreachable").count() > refined.matches("unreachable").count(), "{pipeline:?}\n{plain}\n{refined}");
        // the refine left no instruction behind: the refined module is the plain module minus the null test
        let (np, nr) = (plain.lines().count(), refined.lines().count());
        assert!(nr < np, "{pipeline:?}: {np} lines plain, {nr} refined");
    }
}

#[test]
fn f7_the_fact_is_read_off_the_operand_type_not_from_the_instruction_before() {
    // the refine exists, but the `unopt` uses the plain value: its test stays
    let m = module(
        &guarded(true).replace("unopt %nn", "unopt %o"),
    );
    let plain = wat(&module(&guarded(false)), Pipeline::V2);
    assert_eq!(wat(&m, Pipeline::V2), plain, "an unrelated refine changes nothing");
}

#[test]
fn run_time_results_and_fuel_with_and_without_the_fact() {
    let h = host();
    let run = |m: &oxiscript_ir::Module, arg: i32| {
        let w = build(m);
        let mut rt = instantiate(&h, &w);
        let r = rt.call_export("f", &[oxiscript_runtime::Value::I32(arg)]).map(|v| format!("{v:?}"));
        (r.map_err(|e| format!("{e:?}")), rt.last_fuel_used())
    };
    let (plain, refined) = (module(&guarded(false)), module(&guarded(true)));
    for arg in [-1, 0, 5] {
        let (a, b) = (run(&plain, arg), run(&refined, arg));
        assert_eq!(a.0, b.0, "argument {arg}");
        assert!(b.1 <= a.1, "fuel {} with the fact, {} without", b.1, a.1);
    }
}

#[test]
fn assert_fact_is_a_run_time_check_that_holds_for_justified_facts() {
    // a verified module's facts are justified, so the check never fires: results are those of the module without it; the
    // check itself is in the code (an `if` with a trap), which only a verifier bug could reach
    let src = |assert: &str| {
        format!("oxiir 2\nmodule \"t\" #check_facts\nexport func @f(%n: i32) -> i32 {{\nentry:\n  %k: i32 = const 3\n  %r: i32!{{lt(5), ge(0)}} = refine %k {{lt(5), ge(0)}}\n{assert}  ret %n\n}}\n")
    };
    let with = parse_module(&src("  assert.fact %r {lt(5), ge(0)}\n")).unwrap();
    let without = parse_module(&src("")).unwrap();
    assert_eq!(oxiscript_ir::verify(&with), vec![]);
    let (w, wo) = (wat(&with, Pipeline::V2), wat(&without, Pipeline::V2));
    assert!(w.len() > wo.len() && w.contains("unreachable"), "the check is compiled\n{w}");
    let h = host();
    for m in [&with, &without] {
        let mut rt = instantiate(&h, &build(m));
        let r = rt.call_export("f", &[oxiscript_runtime::Value::I32(9)]).map(|v| format!("{v:?}")).map_err(|e| format!("{e:?}"));
        assert_eq!(r, Ok("[I32(9)]".to_string()));
    }
}
