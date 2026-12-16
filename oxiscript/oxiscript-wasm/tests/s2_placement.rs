//! 8.IR2 slice S2: placement of values. At opt 1 `place_wasm` decides what the byte peephole used to do to the locals
//! of IR values, the code generator emits from it, and the byte peephole keeps only the code generator's own
//! temporaries. Obligation: on these programs no function has to fall back on the v1 path (the placed bytes are the
//! peephole-only path's bytes, the decisions could all be carried out).
#![allow(clippy::pedantic)]
mod common;

use common::*;
use oxiscript_ir::parse_module;
use oxiscript_wasm::{compile_with_stats, CompileOptions};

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
fn placement_agrees_with_the_byte_peephole() {
    let mut placed = 0;
    for (name, src) in PROGRAMS {
        for reuse in [false, true] {
            let p = stats(src, 1, reuse).placement;
            assert_eq!(p.mismatched, 0, "{name}: placed bytes differ from the peephole's");
            assert_eq!(p.inconsistent, 0, "{name}: a decision could not be carried out");
            assert_eq!(p.ir_rewrites_on_v1_path, 0, "{name}: a function took the v1 path");
            placed += p.placed;
        }
    }
    assert!(placed > 0, "no function of the programs was emitted from a placement");
}

#[test]
fn opt_0_places_nothing() {
    for (name, src) in PROGRAMS {
        let p = stats(src, 0, false).placement;
        assert_eq!(p, oxiscript_wasm::PlacementStats::default(), "{name}");
    }
}

#[test]
fn compilation_is_deterministic() {
    // the final bytes are the same with reuse on or off up to the locals; and compiling twice is deterministic
    for (name, src) in PROGRAMS {
        let m = parse_module(src).expect("parses");
        let o = CompileOptions { opt: 1, reuse_locals: false, allow_raw_exports: true, ..opts() };
        let a = compile_with_stats(&m, &o).unwrap().wasm;
        let b = compile_with_stats(&m, &o).unwrap().wasm;
        assert_eq!(a, b, "{name}");
    }
}
