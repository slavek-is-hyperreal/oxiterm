#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation, clippy::pedantic)]
//! 8.IR2 slice S5, each engine against itself (spec 10.1): the fact producers off and on, on the OxiPerf workloads whose
//! Wasm they change (and a few they do not), on wasmi and on native w2c2 with `fuel: on` (D-48 units): identical
//! transcripts, results, traps and leak counts, fuel never higher per call on either engine, the native build against
//! the wasmi reference (`compare`), and the null tests the producers removed in the module (`FactStats`). Units are
//! never compared across engines beyond what `compare` already allows. The wasmi side runs the metered module (the
//! in-module counter of D-48), the same one the native build is made from.
use oxiscript_ir::facts::FactOptions;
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

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn compile(id: &str, opt: u8, facts: Option<FactOptions>) -> (Vec<u8>, usize) {
    let src = std::fs::read_to_string(root().join("bench/oxiperf/suites").join(id).join("main.oxs")).unwrap_or_else(|e| panic!("missing workload {id}: {e}"));
    let o = oxiscript_lower::Options { opt_level: opt, instrument_fuel: true, facts, ..oxiscript_lower::Options::default() };
    let out = if let Some(port) = id.strip_prefix("lib_") {
        let psrc = std::fs::read_to_string(root().join("std-preview").join(port).join(format!("{port}.oxs"))).unwrap();
        let mut loader = oxiscript_check::MapLoader([(port.to_string(), psrc)].into_iter().collect());
        oxiscript_lower::compile_program("main", &src, &mut loader, &oxiscript_native_host::provided_interfaces(), &o)
    } else {
        oxiscript_lower::compile_source_output(&src, &oxiscript_native_host::provided_interfaces(), &o)
    }
    .unwrap_or_else(|e| panic!("{id} opt={opt}: {e}"));
    (out.wasm, out.opt_stats.facts.unopt_nonnull)
}

fn fuel_of(lines: &[String]) -> u64 {
    lines.iter().find_map(|l| l.strip_prefix("fuel run ").and_then(|r| r.split_whitespace().next()).and_then(|n| n.parse().ok())).expect("a fuel line")
}

fn without_fuel(lines: &[String]) -> Vec<&String> {
    lines.iter().filter(|l| !l.starts_with("fuel ")).collect()
}

#[test]
fn facts_off_and_on_agree_on_wasmi_and_native_with_fuel_on() {
    let workloads = [
        ("awfy_list", 3),
        ("awfy_towers", 3),
        ("awfy_richards", 1),
        ("awfy_deltablue", 5),
        ("awfy_havlak", 1),
        ("awfy_json", 1),
        ("awfy_cd", 2),
        ("map_set", 200),
        ("lib_semver", 20),
        ("lib_duration", 30),
        ("lib_stackblur", 1),
        ("awfy_mandelbrot", 30),
        ("sort", 300),
    ];
    let tc = toolchain();
    let (mut runs, mut changed, mut cheaper_wasmi, mut cheaper_native, mut removed) = (0, 0, 0, 0, 0usize);
    let (mut fuel_off_w, mut fuel_on_w, mut fuel_off_n, mut fuel_on_n) = (0u64, 0u64, 0u64, 0u64);
    let mut rows = Vec::new();
    for (id, n) in workloads {
        for opt in [0u8, 1] {
            let call = Call { name: "run".into(), args: vec![Arg::i32(n)] };
            let s = Script { calls: vec![call], fuel: Some(20_000_000_000), report_fuel: true, ..Script::default() };
            let (w_off, _) = compile(id, opt, None);
            let (w_on, nn) = compile(id, opt, Some(FactOptions::PRODUCTION));
            removed += nn;
            changed += usize::from(w_off != w_on);
            let (r_off, r_on) = (run_reference(&w_off, &s).unwrap(), run_reference(&w_on, &s).unwrap());
            assert_eq!(without_fuel(&r_off), without_fuel(&r_on), "{id}@opt{opt}: wasmi transcripts differ with facts");
            let (f_off, f_on) = (fuel_of(&r_off), fuel_of(&r_on));
            assert!(f_on <= f_off, "{id}@opt{opt}: wasmi fuel {f_on} with facts, {f_off} without");
            cheaper_wasmi += usize::from(f_on < f_off);
            fuel_off_w += f_off;
            fuel_on_w += f_on;
            let mut native = String::from("-");
            if let Some(tc) = &tc {
                let e_off = build_exe(tc, &w_off, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("{id}: build: {e}"));
                let e_on = build_exe(tc, &w_on, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("{id}: build: {e}"));
                assert_eq!(w_off == w_on, std::fs::read(&e_off.path).unwrap() == std::fs::read(&e_on.path).unwrap(), "{id}@opt{opt}: the executables must differ exactly when the Wasm does (a build cached under the wrong key?)");
                let (n_off, n_on) = (run_native(&e_off.path, &s).unwrap(), run_native(&e_on.path, &s).unwrap());
                assert_eq!(without_fuel(&n_off.lines), without_fuel(&n_on.lines), "{id}@opt{opt}: native transcripts differ with facts");
                let (g_off, g_on) = (fuel_of(&n_off.lines), fuel_of(&n_on.lines));
                assert!(g_on <= g_off, "{id}@opt{opt}: native fuel {g_on} with facts, {g_off} without");
                cheaper_native += usize::from(g_on < g_off);
                fuel_off_n += g_off;
                fuel_on_n += g_on;
                compare(&r_on, &n_on.lines).unwrap_or_else(|e| panic!("{id}@opt{opt}: native against wasmi: {e}"));
                native = format!("{g_off} -> {g_on}");
            }
            rows.push(format!("{id}@opt{opt}: wasm {} -> {} bytes, wasmi fuel {f_off} -> {f_on}, native fuel {native}, null tests removed {nn}", w_off.len(), w_on.len()));
            runs += 1;
        }
    }
    for r in &rows {
        eprintln!("{r}");
    }
    eprintln!("native: {runs} workload runs, {changed} with different Wasm, {removed} null tests removed in them (opt 0 and 1), {cheaper_wasmi} cheaper with facts on wasmi, {cheaper_native} on native; wasmi fuel {fuel_off_w} -> {fuel_on_w}, native fuel {fuel_off_n} -> {fuel_on_n}");
}
