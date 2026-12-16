//! 8.IR2 slice S3, PG-2: slot assignment never costs fuel. Per program and per call, the fuel of the v1 pipeline minus
//! the fuel of the v2 pipeline is exactly the sum, over the functions entered, of the difference of the locals-entry
//! charge, computed as each counter computes it (wasmi: `ceil(declared / 8)`; the native meter:
//! `locals_entry_cost(declared + 2 * has_bulk)`, `has_bulk` = a bulk-memory operator in the body). Never negative;
//! results and trap kinds identical. The number of times a function is entered is measured, not assumed: giving one
//! function eight more declared locals adds exactly one unit of wasmi fuel per entry.
#![allow(clippy::pedantic)]
mod common;

use common::gen::{edge_consts, gen_module, sig_of, Rng};
use common::*;
use oxiscript_runtime::{Host, Limits, Value};
use oxiscript_wasm::alpha::{self, Relation};
use oxiscript_wasm::{compile, cost, CompileOptions, Pipeline};
use wasm_encoder::reencode::{self, Reencode};

/// Eight more declared locals in the `target`-th defined function.
struct ExtraLocals {
    target: usize,
    seen: usize,
}

impl Reencode for ExtraLocals {
    type Error = std::convert::Infallible;
    fn new_function_with_parsed_locals(&mut self, func: &wasmparser::FunctionBody<'_>) -> Result<wasm_encoder::Function, reencode::Error<Self::Error>> {
        let mut locals = Vec::new();
        for pair in func.get_locals_reader()? {
            let (cnt, ty) = pair?;
            locals.push((cnt, self.val_type(ty)?));
        }
        if self.seen == self.target {
            locals.push((8, wasm_encoder::ValType::I32));
        }
        self.seen += 1;
        Ok(wasm_encoder::Function::new(locals))
    }
}

fn with_extra_locals(wasm: &[u8], target: usize) -> Vec<u8> {
    let mut m = wasm_encoder::Module::new();
    ExtraLocals { target, seen: 0 }.parse_core_module(&mut m, wasmparser::Parser::new(0), wasm).expect("reencode");
    m.finish()
}

/// (declared locals, has a bulk-memory operator) of every defined function.
fn declared(wasm: &[u8]) -> Vec<(u64, bool)> {
    let mut out = Vec::new();
    for p in wasmparser::Parser::new(0).parse_all(wasm) {
        if let wasmparser::Payload::CodeSectionEntry(b) = p.unwrap() {
            let n: u64 = b.get_locals_reader().unwrap().into_iter().map(|l| u64::from(l.unwrap().0)).sum();
            let mut bulk = false;
            let mut r = b.get_operators_reader().unwrap();
            while !r.eof() {
                bulk |= matches!(
                    r.read().unwrap(),
                    wasmparser::Operator::MemoryCopy { .. } | wasmparser::Operator::MemoryFill { .. } | wasmparser::Operator::MemoryInit { .. } | wasmparser::Operator::MemoryGrow { .. }
                );
            }
            out.push((n, bulk));
        }
    }
    out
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

fn call(h: &Host, wasm: &[u8], name: &str, args: &[Value]) -> Result<(String, u64), String> {
    let mut rt = h.instantiate(wasm, oxiscript_runtime::Grants::all()).map_err(|e| format!("load: {e}"))?;
    match rt.call_export(name, args) {
        Ok(x) => Ok((format!("{x:?}"), rt.last_fuel_used())),
        Err(oxiscript_runtime::Error::Trap(t)) => Err(format!("trap {:?}", t.guest_kind)),
        Err(e) => Err(format!("{e:?}")),
    }
}

fn opts_for(opt: u8, meter: bool, pipeline: Pipeline) -> CompileOptions {
    CompileOptions { opt, instrument_fuel: meter, pipeline, ..opts() }
}

#[derive(Default)]
struct Tally {
    calls: usize,
    exact: usize,
    /// calls of modules with a function whose v2 body is shorter than v1's (listed below): the difference is at least
    /// the entry term
    explained: usize,
    shorter_fns: std::collections::BTreeMap<String, usize>,
    fuel_v1: u64,
    fuel_v2: u64,
    traps: usize,
    modules: usize,
}

/// The random modules of the differential suite, v1 against v2.
#[test]
fn per_call_fuel_difference_is_exactly_the_locals_entry_term() {
    let n = fuzz_scale(5000, 60);
    let mut t = Tally::default();
    for seed in 0..n as u64 {
        let m = gen_module(seed + 1, 3);
        for opt in [0u8, 1] {
            let (v2r, reps) = alpha::collect(|| compile(&m, &opts_for(opt, false, Pipeline::V2)));
            let v2 = v2r.unwrap();
            let v1 = compile(&m, &opts_for(opt, false, Pipeline::V1)).unwrap();
            for r in &reps {
                // v1's own byte peephole stopped at its round limit in this function: checked functionally (lead
                // decision 2 of S2); everywhere else the instructions are the same or v2's are fewer
                assert!(
                    r.v1_cap_hit || matches!(r.relation, Relation::Equal | Relation::Shorter),
                    "seed {seed} opt {opt} {}: {:?} {}",
                    r.name,
                    r.relation,
                    r.detail
                );
                assert!(r.same_flow != Some(false), "seed {seed} opt {opt} {}: the data flow differs", r.name);
                assert!(r.relation != Relation::Longer || r.v1_cap_hit, "seed {seed} {}: v2 has more instructions", r.name);
            }
            // a function whose v2 body is shorter than v1's: v1's rules stopped short (its four-round limit or the
            // order of its rules) and v2's fixpoint went on, so fuel is lower by more than the entry term
            let shorter: Vec<&str> = reps.iter().filter(|r| r.relation != Relation::Equal).map(|r| r.name.as_str()).collect();
            for r in reps.iter().filter(|r| r.relation != Relation::Equal) {
                *t.shorter_fns.entry(format!("{} (v1 round limit: {})", r.name, r.v1_cap_hit)).or_insert(0) += 1;
            }
            let (m1, m2) = (compile(&m, &opts_for(opt, true, Pipeline::V1)).unwrap(), compile(&m, &opts_for(opt, true, Pipeline::V2)).unwrap());
            t.modules += 1;
            let (d1, d2) = (declared(&v1), declared(&v2));
            assert_eq!(d1.len(), d2.len());
            // the functions whose entry charge differs, per counter
            let wasmi_delta: Vec<i64> = d1.iter().zip(&d2).map(|(a, b)| cost::locals_entry_cost(a.0) as i64 - cost::locals_entry_cost(b.0) as i64).collect();
            let native_delta: Vec<i64> = d1
                .iter()
                .zip(&d2)
                .map(|(a, b)| cost::locals_entry_cost(a.0 + 2 * u64::from(a.1)) as i64 - cost::locals_entry_cost(b.0 + 2 * u64::from(b.1)) as i64)
                .collect();
            assert!(wasmi_delta.iter().all(|d| *d >= 0) && native_delta.iter().all(|d| *d >= 0), "seed {seed}: a function declares more locals under v2");
            let touched: Vec<usize> = (0..d1.len()).filter(|&k| wasmi_delta[k] != 0 || native_delta[k] != 0).collect();
            let h = Host::with_options(Limits { fuel_per_call: 2_000_000, ..Limits::default() }, test_host_options());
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
                    let (a, b) = (call(&h, &v1, &f.name, &args), call(&h, &v2, &f.name, &args));
                    t.calls += 1;
                    let (ma, mb) = (call(&h, &m1, &f.name, &args), call(&h, &m2, &f.name, &args));
                    match (&a, &b) {
                        (Ok((ra, fa)), Ok((rb, fb))) => {
                            assert_eq!(ra, rb, "seed {seed} opt {opt} {} {args:?}", f.name);
                            // how often each function with a different entry charge was entered
                            let mut want_wasmi = 0i64;
                            let mut want_native = 0i64;
                            for &k in &touched {
                                let base = *fb;
                                let bumped = call(&h, &with_extra_locals(&v2, k), &f.name, &args).expect("same call").1;
                                let entries = bumped as i64 - base as i64;
                                want_wasmi += entries * wasmi_delta[k];
                                want_native += entries * native_delta[k];
                            }
                            let exact = shorter.is_empty();
                            let (dw, dn) = (*fa as i64 - *fb as i64, 0);
                            let _ = dn;
                            if exact {
                                assert_eq!(dw, want_wasmi, "seed {seed} opt {opt} {} {args:?}: wasmi fuel {fa} v1, {fb} v2", f.name);
                            } else {
                                assert!(
                                    dw >= want_wasmi,
                                    "seed {seed} opt {opt} {} {args:?}: wasmi fuel {fa} v1, {fb} v2, entry term {want_wasmi}; functions that differ: {:?}",
                                    f.name,
                                    reps.iter().filter(|r| r.relation != Relation::Equal).map(|r| (&r.name, r.relation, r.v1_cap_hit, r.v1_instrs, r.v2_instrs, &r.detail)).collect::<Vec<_>>()
                                );
                            }
                            match (ma, mb) {
                                (Ok((rma, fma)), Ok((rmb, fmb))) => {
                                    assert_eq!(rma, rmb, "metered results, seed {seed}");
                                    let dn = fma as i64 - fmb as i64;
                                    if exact {
                                        assert_eq!(dn, want_native, "seed {seed} opt {opt} {} {args:?}: metered fuel {fma} v1, {fmb} v2", f.name);
                                    } else {
                                        assert!(dn >= want_native, "seed {seed} opt {opt} {} {args:?}: metered fuel {fma} v1, {fmb} v2, entry term {want_native}", f.name);
                                    }
                                }
                                (x, y) => panic!("seed {seed}: metered {x:?} vs {y:?}"),
                            }
                            if exact {
                                t.exact += 1;
                            } else {
                                t.explained += 1;
                            }
                            t.fuel_v1 += fa;
                            t.fuel_v2 += fb;
                        }
                        (Err(x), Err(y)) => {
                            assert_eq!(x, y, "seed {seed} opt {opt} {} {args:?}", f.name);
                            t.traps += 1;
                        }
                        (x, y) => panic!("seed {seed} opt {opt} {} {args:?}: {x:?} vs {y:?}", f.name),
                    }
                }
            }
        }
    }
    eprintln!(
        "PG-2: {} modules, {} calls ({} trapped identically), {} with exactly the entry-term difference (wasmi and native meter), {} in modules with a shorter v2 function (at least the entry term); wasmi fuel v1 {} v2 {}; shorter functions: {:?}",
        t.modules, t.calls, t.traps, t.exact, t.explained, t.fuel_v1, t.fuel_v2, t.shorter_fns
    );
    assert!(t.exact > 0 && t.exact + t.explained + t.traps >= t.calls, "every call is either trapped identically or compared");
}

/// PG-3: per function, the frame (`frame::frame_values` of the finished module: parameters, results, declared locals and
/// the deepest operand stack) under v2 is not larger than under v1, plain and metered, at opt 0 and 1.
#[test]
fn frames_are_not_larger_than_v1() {
    use oxiscript_ir::parse_module;
    let mut modules: Vec<oxiscript_ir::Module> = Vec::new();
    for src in [
        include_str!("../../oxiscript-ir/tests/programs/arith.oxir"),
        include_str!("../../oxiscript-ir/tests/programs/closure.oxir"),
        include_str!("../../oxiscript-ir/tests/programs/loop.oxir"),
        include_str!("../../oxiscript-ir/tests/programs/rc.oxir"),
        include_str!("../../oxiscript-ir/tests/programs/structs.oxir"),
    ] {
        modules.push(parse_module(src).unwrap());
    }
    for n in [50usize, 400, 3000] {
        modules.push(parse_module(&straight(n)).unwrap());
    }
    for seed in 0..fuzz_scale(2000, 40) as u64 {
        modules.push(gen_module(seed + 1, 3));
    }
    let (mut functions, mut smaller, mut v1_sum, mut v2_sum) = (0usize, 0usize, 0u64, 0u64);
    for (i, m) in modules.iter().enumerate() {
        for opt in [0u8, 1] {
            for meter in [false, true] {
                let o = |p| CompileOptions { allow_raw_exports: true, ..opts_for(opt, meter, p) };
                let (a, b) = (compile(m, &o(Pipeline::V1)).unwrap(), compile(m, &o(Pipeline::V2)).unwrap());
                let (fa, fb) = (oxiscript_wasm::frame::frame_values(&a).unwrap(), oxiscript_wasm::frame::frame_values(&b).unwrap());
                assert_eq!(fa.len(), fb.len());
                for (k, (x, y)) in fa.iter().zip(&fb).enumerate() {
                    assert!(y <= x, "module {i} opt {opt} meter {meter} function {k}: frame {y} under v2, {x} under v1");
                    functions += 1;
                    smaller += usize::from(y < x);
                    v1_sum += u64::from(*x);
                    v2_sum += u64::from(*y);
                }
            }
        }
    }
    eprintln!("PG-3: {functions} function frames compared, {smaller} smaller under v2; sum of frame values v1 {v1_sum} v2 {v2_sum}");
}

fn straight(n: usize) -> String {
    use std::fmt::Write as _;
    let mut s = String::from("oxiir 1\nmodule \"st\"\nexport func @f(%a: i32) -> i32 {\ne:\n");
    let mut prev = "%a".to_string();
    for i in 0..n {
        let _ = writeln!(s, "  %c{i}: i32 = const {}\n  %t{i}: i32 = mul.wrap %a, %c{i}\n  %v{i}: i32 = add.wrap {prev}, %t{i}", i % 7 + 1);
        prev = format!("%v{i}");
    }
    let _ = write!(s, "  ret {prev}\n}}");
    s
}
