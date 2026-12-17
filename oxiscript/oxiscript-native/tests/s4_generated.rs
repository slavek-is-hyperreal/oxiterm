#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation, clippy::pedantic)]
//! 8.IR2 slice S4 (lead decision after S3): a sample of the *generated* modules (the random scalar OxiIR of the
//! differential suite of `oxiscript-wasm`) on native w2c2 with `fuel: on`, v1 against v2 and each against the wasmi
//! reference: identical results and traps, fuel never higher, and the native transcript equal to the wasmi one
//! (`compare`). S4 changes no byte of the output, so this also pins the generated-module coverage S3 left open.
//! `OXI_S4_NATIVE_MODULES` sets the number of modules (default 40: 40 x 2 opt levels x 3 functions x 4 argument sets
//! = 960 calls scripted, about half of them compared).
use oxiscript_ir::{Const, Module, Ty};
use oxiscript_native::{build_exe, compare, run_native, run_reference, Arg, BuildOptions, Call, Script, Toolchain};
use oxiscript_wasm::{compile, CompileOptions, Pipeline};
use std::process::Command;

#[path = "../../oxiscript-wasm/tests/common/gen.rs"]
mod gen;

fn toolchain() -> Option<Toolchain> {
    if std::env::var("OXI_NATIVE_HOST_LIB").is_err() {
        let _ = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())).args(["build", "-p", "oxiscript-native-host"]).status();
    }
    match Toolchain::discover() {
        Ok(t) => Some(t),
        Err(e) => {
            assert!(std::env::var("OXI_REQUIRE_W2C2").is_err(), "OXI_REQUIRE_W2C2 is set but the toolchain is missing: {e}");
            eprintln!("SKIPPED (not gate evidence): w2c2 toolchain unavailable: {e}");
            None
        }
    }
}

fn arg(c: &Const, t: &Ty) -> Arg {
    match c {
        Const::Bool(b) => Arg::i32(i32::from(*b)),
        Const::F32(b) => Arg::f32(f32::from_bits(*b)),
        Const::F64(b) => Arg::f64(f64::from_bits(*b)),
        Const::Int(v) => {
            if matches!(t, Ty::I64 | Ty::U64) {
                Arg::i64(*v as i64)
            } else {
                Arg::i32(*v as i64 as i32)
            }
        }
    }
}

fn fuel_lines(lines: &[String]) -> Vec<u64> {
    lines.iter().filter_map(|l| l.strip_prefix("fuel ").and_then(|r| r.split_whitespace().nth(1)).and_then(|n| n.parse().ok())).collect()
}

fn without_fuel(lines: &[String]) -> Vec<&String> {
    lines.iter().filter(|l| !l.starts_with("fuel ")).collect()
}

/// One script per call: a trap ends a native run (the wasmi runner goes on), so each call is its own run.
fn scripts(m: &Module) -> Vec<Script> {
    let mut v = Vec::new();
    for f in &m.funcs {
        let (params, _) = gen::sig_of(m, &f.name);
        let edges: Vec<Vec<Const>> = params.iter().map(gen::edge_consts).collect();
        for k in 0..4usize {
            let args = params.iter().zip(&edges).enumerate().map(|(i, (t, e))| arg(&e[(k + i) % e.len()], t)).collect();
            v.push(Script { calls: vec![Call { name: f.name.clone(), args }], fuel: Some(50_000_000), report_fuel: true, ..Script::default() });
        }
    }
    v
}

#[test]
fn generated_modules_agree_on_native_and_wasmi() {
    let Some(tc) = toolchain() else { return };
    let n: u64 = std::env::var("OXI_S4_NATIVE_MODULES").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
    let (mut calls, mut builds, mut dearer, mut traps, mut unsupported, mut compared) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    for seed in 0..n {
        let m = gen::gen_module(seed * 7 + 1, 3);
        for opt in [0u8, 1] {
            let co = |p| CompileOptions { opt, instrument_fuel: true, pipeline: p, ..CompileOptions::default() };
            let (w1, w2) = (compile(&m, &co(Pipeline::V1)).unwrap(), compile(&m, &co(Pipeline::V2)).unwrap());
            let e2 = build_exe(&tc, &w2, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("seed {seed}: v2 build: {e}"));
            let e1 = build_exe(&tc, &w1, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("seed {seed}: v1 build: {e}"));
            let ss = scripts(&m);
            let k = ss.len();
            for (ci, s) in ss.iter().enumerate() {
                let (r1, r2) = (run_reference(&w1, s).unwrap(), run_reference(&w2, s).unwrap());
                assert_eq!(without_fuel(&r1), without_fuel(&r2), "seed {seed} opt {opt} call {ci}: wasmi transcripts differ between the pipelines");
                let (n1, n2) = (run_native(&e1.path, s).unwrap(), run_native(&e2.path, s).unwrap());
                assert_eq!(without_fuel(&n1.lines), without_fuel(&n2.lines), "seed {seed} opt {opt} call {ci}: native transcripts differ between the pipelines");
                if n2.stderr.contains("no such export") || n1.stderr.contains("no such export") {
                    // the native driver exposes only the exports of the shapes its table knows; counted, not hidden
                    assert_eq!(n1.stderr, n2.stderr, "seed {seed} opt {opt} call {ci}");
                    unsupported += 1;
                    continue;
                }
                compare(&r2, &n2.lines).unwrap_or_else(|e| panic!("seed {seed} opt {opt} call {ci}: v2 native against wasmi: {e}\n{r2:?}\n{:?} exit {:?} sig {:?} stderr {} args {:?}", n2.lines, n2.exit_code, n2.signal, n2.stderr, s.calls[0].args));
                compared += 1;
                if r2.iter().any(|l| l.starts_with("trap")) {
                    traps += 1;
                }
                let (a, b) = (fuel_lines(&n1.lines), fuel_lines(&n2.lines));
                assert_eq!(a.len(), b.len());
                for (x, y) in a.iter().zip(&b) {
                    if y > x {
                        dearer += 1;
                    }
                }
                assert_eq!(dearer, 0, "seed {seed} opt {opt} call {ci}: v2 costs more native fuel than v1: {a:?} / {b:?}");
            }
            builds += 2;
            calls += k;
        }
    }
    eprintln!("native generated: {n} modules, {builds} native builds, {calls} calls scripted, {compared} compared (v1 and v2 on wasmi and on native, native against wasmi; {traps} of them trapping, trap line included), {unsupported} not exported by the native driver (skipped), {dearer} dearer");
    assert!(compared >= 300, "only {compared} calls were compared");
}
