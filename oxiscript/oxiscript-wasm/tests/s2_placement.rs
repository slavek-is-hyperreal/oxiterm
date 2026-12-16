//! 8.IR2 slices S2 and S3: placement of values and slot assignment. At opt 1 the model of `oxiscript_wasm::place`
//! decides what the byte peephole of v1 used to do to the locals (rematerialised constants, aliases, values on the
//! operand stack, `tee`s, dropped writes), the code generator emits from it, and the slot assignment shares locals
//! between values that are not live together. Obligations: no function falls back to emission with no placement; every
//! function is alpha-equivalent to what the v1 pipeline gives it (same instructions up to the local indices, same data
//! flow) except where v1's own rules stopped short, and it declares no more locals.
#![allow(clippy::pedantic)]
mod common;

use common::*;
use oxiscript_ir::parse_module;
use oxiscript_wasm::alpha::{self, Relation};
use oxiscript_wasm::{compile_with_stats, CompileOptions, Pipeline};

const PROGRAMS: &[(&str, &str)] = &[
    ("arith", include_str!("../../oxiscript-ir/tests/programs/arith.oxir")),
    ("closure", include_str!("../../oxiscript-ir/tests/programs/closure.oxir")),
    ("loop", include_str!("../../oxiscript-ir/tests/programs/loop.oxir")),
    ("rc", include_str!("../../oxiscript-ir/tests/programs/rc.oxir")),
    ("structs", include_str!("../../oxiscript-ir/tests/programs/structs.oxir")),
];

fn stats(src: &str, opt: u8, reuse: bool) -> oxiscript_wasm::Stats {
    let m = parse_module(src).expect("parses");
    let o = CompileOptions { opt, reuse_locals: reuse, allow_raw_exports: true, ..opts() };
    compile_with_stats(&m, &o).unwrap_or_else(|e| panic!("compile failed: {e}")).stats
}

#[test]
fn every_function_is_emitted_from_the_placement() {
    let mut placed = 0;
    for (name, src) in PROGRAMS {
        for reuse in [false, true] {
            let p = stats(src, 1, reuse).placement;
            assert_eq!(p.fell_back, 0, "{name}: a decision could not be carried out");
            assert_eq!(p.frozen_locals, 0, "{name}: a local the model could not decide as a whole");
            placed += p.placed;
        }
    }
    assert!(placed > 0, "no function of the programs was emitted from a placement");
}

#[test]
fn opt_0_places_nothing() {
    for (name, src) in PROGRAMS {
        let p = stats(src, 0, false).placement;
        assert_eq!(p.placed, 0, "{name}");
        assert_eq!(p.fell_back, 0, "{name}");
        assert!(p.not_placed > 0, "{name}");
    }
}

#[test]
fn compilation_is_deterministic() {
    for (name, src) in PROGRAMS {
        let m = parse_module(src).expect("parses");
        for reuse in [false, true] {
            let o = CompileOptions { opt: 1, reuse_locals: reuse, allow_raw_exports: true, ..opts() };
            let a = compile_with_stats(&m, &o).unwrap().wasm;
            let b = compile_with_stats(&m, &o).unwrap().wasm;
            assert_eq!(a, b, "{name}");
        }
    }
}

#[test]
fn bodies_are_alpha_equivalent_to_the_v1_pipeline_and_declare_no_more_locals() {
    let mut functions = 0;
    for (name, src) in PROGRAMS {
        let m = parse_module(src).expect("parses");
        for opt in [0u8, 1] {
            for reuse in [false, true] {
                let o = CompileOptions { opt, reuse_locals: reuse, allow_raw_exports: true, pipeline: Pipeline::V2, ..opts() };
                let (r, reps) = alpha::collect(|| compile_with_stats(&m, &o));
                r.unwrap_or_else(|e| panic!("{name}: {e}"));
                for rep in reps {
                    functions += 1;
                    let ok = rep.relation == Relation::Equal || (rep.relation == Relation::Shorter && (rep.v1_cap_hit));
                    assert!(ok, "{name} opt {opt} reuse {reuse} {}: {:?} {}", rep.name, rep.relation, rep.detail);
                    assert!(rep.same_flow != Some(false), "{name} {}: the data flow differs", rep.name);
                    assert!(rep.v2_locals <= rep.v1_locals, "{name} opt {opt} reuse {reuse} {}: {} locals against {}", rep.name, rep.v2_locals, rep.v1_locals);
                }
            }
        }
    }
    assert!(functions > 10);
}

#[test]
fn reuse_shares_slots_and_declares_fewer_locals() {
    let locals = |wasm: &[u8]| -> usize {
        let mut n = 0;
        for p in wasmparser::Parser::new(0).parse_all(wasm) {
            if let wasmparser::Payload::CodeSectionEntry(b) = p.unwrap() {
                n += b.get_locals_reader().unwrap().into_iter().map(|l| l.unwrap().0 as usize).sum::<usize>();
            }
        }
        n
    };
    let (mut with, mut without) = (0, 0);
    for (name, src) in PROGRAMS {
        let m = parse_module(src).expect("parses");
        let o = |reuse| CompileOptions { opt: 1, reuse_locals: reuse, allow_raw_exports: true, ..opts() };
        let (a, b) = (compile_with_stats(&m, &o(false)).unwrap().wasm, compile_with_stats(&m, &o(true)).unwrap().wasm);
        assert!(locals(&b) <= locals(&a), "{name}");
        with += locals(&b);
        without += locals(&a);
    }
    assert!(with < without, "slot sharing saved nothing over the programs ({with} against {without})");
}
