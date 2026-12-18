//! 8.IR2 BAD ACTOR round 1, BA-IR2-07: slot assignment and code-generator temporaries.
//!
//! The `conv` of a constant writes a code-generator temporary that its IR result then aliases (placement rule D), so
//! the reads of the IR value are reads of the temporary, in later blocks and around loop back edges. Before the fix
//! such a temporary got only the hull of its references in layout order: a value defined after the last read in a
//! loop body took its slot and the next iteration read that value (a P1 miscompile of release builds, which do not
//! run `slotcheck`; debug builds refused the module with `OXS-E0601`). The generated module of seed 2816 of the S3
//! gate (`gen_module(2817, 3)`) is where `slotcheck` found it; the hand-made module below makes the clobber observable.
#![allow(clippy::pedantic)]
mod common;

use common::gen::{edge_consts, gen_module, sig_of, Rng};
use common::*;
use oxiscript_ir::parse_module;
use oxiscript_runtime::Value;
use oxiscript_wasm::{compile, CompileOptions, Pipeline};

const LIVE: &str = "oxiir 2
module \"ba07\"

export func @g(%v0: u64) -> u64 {
b0:
  %v1: u64 = const 1
  %v2: u64 = add.wrap %v0, %v1
  ret %v2
}

export func @f(%v0: i32) -> u64 {
b0:
  %v1: i16 = const 255
  %v2: u64 = conv %v1
  %v3: i32 = const 0
  %v4: u64 = const 0
  br b1(%v3, %v4)
b1(%v5: i32, %v6: u64):
  %v7: bool = lt %v5, %v0
  br_if %v7, b2(), b3()
b2:
  %v8: u64 = call @g(%v2)
  %v9: u64 = add.wrap %v6, %v8
  %v10: i32 = const 1
  %v11: i32 = add.wrap %v5, %v10
  br b1(%v11, %v9)
b3:
  ret %v6
}
";

fn slotcheck_on() {
    // release builds skip `slotcheck` unless asked; every test of this file asks for it
    std::env::set_var("OXI_SLOTCHECK", "1");
}

fn o(opt: u8, pipeline: Pipeline) -> CompileOptions {
    CompileOptions { opt, pipeline, ..opts() }
}

#[test]
fn seed_2816_passes_slotcheck_at_every_level() {
    slotcheck_on();
    // the module as found (the generator may change; the file does not), and the generator's current output
    let found = parse_module(include_str!("data/ba_ir2_07_seed2816.oxir")).unwrap();
    for m in [found, gen_module(2817, 3)] {
        for opt in [0u8, 1] {
            for meter in [false, true] {
                compile(&m, &CompileOptions { instrument_fuel: meter, ..o(opt, Pipeline::V2) })
                    .unwrap_or_else(|e| panic!("opt {opt} meter {meter}: {e:?}"));
            }
        }
    }
}

#[test]
fn an_aliased_temporary_keeps_its_slot_around_the_loop_back_edge() {
    slotcheck_on();
    let m = parse_module(LIVE).unwrap();
    let h = host();
    for opt in [0u8, 1] {
        let v1 = compile(&m, &o(opt, Pipeline::V1)).unwrap();
        let v2 = compile(&m, &o(opt, Pipeline::V2)).unwrap_or_else(|e| panic!("opt {opt}: {e:?}"));
        for n in 0..6i32 {
            let args = [Value::I32(n)];
            let a = format!("{:?}", instantiate(&h, &v1).call_export("f", &args).unwrap());
            let b = format!("{:?}", instantiate(&h, &v2).call_export("f", &args).unwrap());
            assert_eq!(a, b, "opt {opt} f({n}): v1 and v2 differ");
            assert_eq!(b, format!("{:?}", [Value::I64(256 * i64::from(n))]), "opt {opt} f({n})");
        }
    }
}

fn to_value(c: &oxiscript_ir::Const, t: &oxiscript_ir::Ty) -> Value {
    use oxiscript_ir::{Const, Ty};
    match c {
        Const::Bool(b) => Value::I32(i32::from(*b)),
        Const::F32(b) => Value::F32(f32::from_bits(*b)),
        Const::F64(b) => Value::F64(f64::from_bits(*b)),
        Const::Int(v) => {
            if matches!(t, Ty::I64 | Ty::U64) {
                Value::I64(*v as i64)
            } else {
                Value::I32(*v as i64 as i32)
            }
        }
    }
}

fn run(h: &oxiscript_runtime::Host, wasm: &[u8], name: &str, args: &[Value]) -> String {
    let mut rt = instantiate(h, wasm);
    match rt.call_export(name, args) {
        Ok(x) => format!("{x:?}"),
        Err(oxiscript_runtime::Error::Trap(t)) => format!("trap {:?}", t.guest_kind),
        Err(e) => format!("{e:?}"),
    }
}

/// The sibling sweep (not part of the suites; `OXI_BA07_SEEDS=from..to`): every generated module at opt 0 and 1
/// through the v2 pipeline with `slotcheck` on, and v1 against v2 on wasmi with two edge-value calls per function.
/// Prints every failing seed and fails at the end.
#[test]
#[ignore = "sweep: OXI_BA07_SEEDS=from..to"]
fn sweep_generated_modules_with_slotcheck_and_the_v1_v2_differential() {
    slotcheck_on();
    let spec = std::env::var("OXI_BA07_SEEDS").unwrap_or_else(|_| "0..1000".into());
    let (a, b) = spec.split_once("..").expect("from..to");
    let (from, to): (u64, u64) = (a.parse().unwrap(), b.parse().unwrap());
    let h = oxiscript_runtime::Host::with_options(
        oxiscript_runtime::Limits { fuel_per_call: 2_000_000, ..oxiscript_runtime::Limits::default() },
        test_host_options(),
    );
    let (mut bad, mut calls) = (Vec::new(), 0usize);
    for seed in from..to {
        let m = gen_module(seed + 1, 3);
        for opt in [0u8, 1] {
            let v2 = match compile(&m, &o(opt, Pipeline::V2)) {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("SWEEP-FAIL seed {seed} opt {opt}: compile: {e:?}");
                    bad.push(seed);
                    continue;
                }
            };
            let v1 = compile(&m, &o(opt, Pipeline::V1)).unwrap();
            let mut rng = Rng(seed * 7919 + 13 + u64::from(opt));
            for f in &m.funcs {
                let (ps, _) = sig_of(&m, &f.name);
                for _ in 0..2 {
                    let args: Vec<Value> = ps
                        .iter()
                        .map(|p| {
                            let cs = edge_consts(p);
                            to_value(&cs[rng.below(cs.len())], p)
                        })
                        .collect();
                    let (x, y) = (run(&h, &v1, &f.name, &args), run(&h, &v2, &f.name, &args));
                    calls += 1;
                    if x != y {
                        eprintln!("SWEEP-FAIL seed {seed} opt {opt} {} {args:?}: v1 {x} v2 {y}", f.name);
                        bad.push(seed);
                    }
                }
            }
        }
    }
    eprintln!("SWEEP seeds {from}..{to}: {calls} calls, {} failures", bad.len());
    assert!(bad.is_empty(), "failing seeds: {bad:?}");
}
