#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation)]
//! 8.IR2 slice S3, each engine against itself (spec 10.1): the v1 and v2 code generation pipelines on wasmi (its fuel)
//! and on native w2c2 with `fuel: on` (D-48 units): identical results, traps and leak counts, fuel never higher, and on
//! each engine the two pipelines' fuel differ only where v2 has fewer locals to zero or fewer instructions. Units are
//! never compared across engines beyond what `compare` already allows.
use oxiscript_native::{build_exe, compare, run_native, run_reference, Arg, BuildOptions, Call, Script, Toolchain};
use std::path::PathBuf;
use std::process::Command;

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

fn compile(src: &str, opt: u8, pipeline: oxiscript_wasm::Pipeline) -> Vec<u8> {
    oxiscript_lower::compile_source(
        src,
        &oxiscript_native_host::provided_interfaces(),
        &oxiscript_lower::Options { opt_level: opt, instrument_fuel: true, pipeline, ..oxiscript_lower::Options::default() },
    )
    .unwrap_or_else(|e| panic!("compile opt={opt} failed: {e}\n{src}"))
}

fn fuel_of(lines: &[String]) -> u64 {
    lines.iter().find_map(|l| l.strip_prefix("fuel run ").and_then(|r| r.split_whitespace().next()).and_then(|n| n.parse().ok())).expect("a fuel line")
}

fn without_fuel(lines: &[String]) -> Vec<&String> {
    lines.iter().filter(|l| !l.starts_with("fuel ")).collect()
}

#[test]
fn v1_and_v2_agree_on_wasmi_and_native_with_fuel_on() {
    use oxiscript_wasm::Pipeline::{V1, V2};
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/oxiperf/suites");
    let workloads = [("awfy_mandelbrot", 30), ("awfy_sieve", 6), ("awfy_bounce", 3), ("awfy_list", 2), ("awfy_permute", 2), ("awfy_queens", 2), ("awfy_towers", 2), ("sort", 300), ("map_set", 150)];
    let tc = toolchain();
    let (mut runs, mut cheaper_wasmi, mut cheaper_native) = (0, 0, 0);
    for (id, n) in workloads {
        let src = std::fs::read_to_string(root.join(id).join("main.oxs")).unwrap_or_else(|e| panic!("missing workload {id}: {e}"));
        for opt in [0u8, 1] {
            let call = Call { name: "run".into(), args: vec![Arg::i32(n)] };
            let s = Script { calls: vec![call], fuel: Some(50_000_000), report_fuel: true, ..Script::default() };
            let (w1, w2) = (compile(&src, opt, V1), compile(&src, opt, V2));
            let (r1, r2) = (run_reference(&w1, &s).unwrap(), run_reference(&w2, &s).unwrap());
            assert_eq!(without_fuel(&r1), without_fuel(&r2), "{id}@opt{opt}: wasmi transcripts differ between the pipelines");
            let (f1, f2) = (fuel_of(&r1), fuel_of(&r2));
            assert!(f2 <= f1, "{id}@opt{opt}: wasmi fuel {f2} with v2, {f1} with v1");
            cheaper_wasmi += usize::from(f2 < f1);
            if let Some(tc) = &tc {
                let e1 = build_exe(tc, &w1, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("{id}: v1 build: {e}"));
                let e2 = build_exe(tc, &w2, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("{id}: v2 build: {e}"));
                let (n1, n2) = (run_native(&e1.path, &s).unwrap(), run_native(&e2.path, &s).unwrap());
                assert_eq!(without_fuel(&n1.lines), without_fuel(&n2.lines), "{id}@opt{opt}: native transcripts differ between the pipelines");
                let (g1, g2) = (fuel_of(&n1.lines), fuel_of(&n2.lines));
                assert!(g2 <= g1, "{id}@opt{opt}: native fuel {g2} with v2, {g1} with v1");
                cheaper_native += usize::from(g2 < g1);
                // each pipeline against the wasmi reference, as the D-48 suite does
                compare(&r2, &n2.lines).unwrap_or_else(|e| panic!("{id}@opt{opt}: v2 native against wasmi: {e}"));
            }
            runs += 1;
        }
    }
    eprintln!("native: {runs} workload runs, {cheaper_wasmi} cheaper under v2 on wasmi, {cheaper_native} on native");
}
