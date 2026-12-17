#![allow(clippy::too_many_lines, clippy::cast_possible_truncation, clippy::unreadable_literal)]
//! Stage 8.2b, task T7: cheaper native fuel and thinner instrumentation.
//!
//! Gate: cost table v2 is unchanged, so the units every workload reports under the meter are
//! exactly the numbers the previous call-site scheme produced (recorded below before the change),
//! `meter::strip` returns the uninstrumented module byte for byte, `meter::verify` accepts the
//! meter's own output, and wasmi and native `fuel: on` agree. Report: `docs/stages/8.2b/cost-t7.md`.
//!
//! The native comparison needs the w2c2 toolchain (`OXI_W2C2_SRC`); without it that part SKIPs.

use oxiscript_native::{build_exe, compare, run_native, run_reference, Arg, BuildOptions, Call, Script, Toolchain};
use std::path::PathBuf;

fn workloads() -> Vec<(&'static str, i32)> {
    vec![
        ("awfy_richards", 2),
        ("awfy_towers", 2),
        ("awfy_permute", 2),
        ("awfy_deltablue", 2),
        ("awfy_mandelbrot", 30),
        ("awfy_queens", 2),
        ("awfy_sieve", 6),
        ("awfy_list", 2),
        ("awfy_bounce", 3),
        ("sort", 300),
        ("map_set", 150),
    ]
}

fn source(id: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/oxiperf/suites");
    std::fs::read_to_string(root.join(id).join("main.oxs")).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn compile(src: &str, opt: u8, instrument_fuel: bool) -> Vec<u8> {
    oxiscript_lower::compile_source(
        src,
        &oxiscript_native_host::provided_interfaces(),
        &oxiscript_lower::Options { opt_level: opt, instrument_fuel, ..oxiscript_lower::Options::default() },
    )
    .unwrap_or_else(|e| panic!("compile opt={opt}: {e}"))
}

fn script(n: i32) -> Script {
    Script { calls: vec![Call { name: "run".into(), args: vec![Arg::i32(n)] }], fuel: Some(500_000_000), report_fuel: true, timeout_ms: 60_000, ..Script::default() }
}

fn units(lines: &[String], name: &str) -> u64 {
    let p = format!("fuel {name} ");
    lines.iter().find_map(|l| l.strip_prefix(&p)).and_then(|v| v.parse().ok()).unwrap_or_else(|| panic!("no `{p}` line in {lines:?}"))
}

/// `(init units, run units)` per workload and opt level, recorded with the call-site scheme that
/// preceded T7 (cost table v2) re-recorded after F1 (local reuse), after 8.IR2 S3 (slot assignment on the IR, placement to its fixpoint instead of the byte peephole's four rounds) and after 8.IR2 S5 (fact producers: the null test of an `unopt` whose operand is known non-null is gone, opt 1 only; list -6.0%, towers -1.4%, richards -0.6%, `deltablue` and `map_set` under 0.1%, nothing at opt 0): the cost table is the same, but a function
/// with fewer declared locals pays less at entry (`ceil(locals / 8)`), so every number is equal or lower, never higher
/// (D-55: a newer compiler lowering units is accepted). Re-recorded in 8.IR2 S7 (bounds and overflow facts, `not(is_null)` guards): richards, towers, deltablue, list and bounce at opt 1, all decreases. Printed by `t7_print_units`.
const RECORDED: &[(&str, u8, u64, u64)] = &[
    ("awfy_richards", 0, 2393, 309171249),
    ("awfy_richards", 1, 2372, 172794629),
    ("awfy_towers", 0, 1185, 18374085),
    ("awfy_towers", 1, 1185, 10475830),
    ("awfy_permute", 0, 1001, 6207045),
    ("awfy_permute", 1, 1001, 2368333),
    ("awfy_deltablue", 0, 66689, 522937),
    ("awfy_deltablue", 1, 42250, 359052),
    ("awfy_mandelbrot", 0, 802, 3121182),
    ("awfy_mandelbrot", 1, 802, 2142493),
    ("awfy_queens", 0, 1168, 3746626),
    ("awfy_queens", 1, 1168, 1961018),
    ("awfy_sieve", 0, 873, 7660934),
    ("awfy_sieve", 1, 873, 6201770),
    ("awfy_list", 0, 930, 25942933),
    ("awfy_list", 1, 930, 1793093),
    ("awfy_bounce", 0, 1073, 4209130),
    ("awfy_bounce", 1, 1073, 3406193),
    ("sort", 0, 873, 567008),
    ("sort", 1, 873, 487474),
    ("map_set", 0, 1567, 743876),
    ("map_set", 1, 1567, 526408),
];

#[test]
fn t7_print_units() {
    for (id, n) in workloads() {
        for opt in [0u8, 1] {
            let w = compile(&source(id), opt, true);
            let r = run_reference(&w, &script(n)).expect("reference run");
            assert!(!r.iter().any(|l| l.starts_with("trap ")), "{id}: {r:?}");
            eprintln!("UNITS {id} {opt} {} {}", units(&r, "init"), units(&r, "run"));
        }
    }
}

/// The units are exactly the recorded ones (the call-site scheme changed, the cost table did not).
#[test]
fn t7_units_equal_the_recorded_cost_table_v2_numbers() {
    assert!(!RECORDED.is_empty(), "record the units first (t7_print_units)");
    for &(id, opt, init, run) in RECORDED {
        let n = workloads().iter().find(|w| w.0 == id).unwrap().1;
        let w = compile(&source(id), opt, true);
        let r = run_reference(&w, &script(n)).expect("reference run");
        assert_eq!((units(&r, "init"), units(&r, "run")), (init, run), "{id} opt {opt}");
    }
}

/// `strip` gives back exactly the uninstrumented module; `verify` accepts the meter's output; the
/// instrumented module is smaller than it would be with the full guard on every call (size recorded
/// in the stage doc by `t7_print_sizes`).
#[test]
fn t7_strip_is_exact_and_verify_accepts() {
    for (id, _) in workloads() {
        for opt in [0u8, 1] {
            let src = source(id);
            let plain = compile(&src, opt, false);
            let metered = compile(&src, opt, true);
            let stripped = oxiscript_wasm::meter::strip(&metered).unwrap_or_else(|e| panic!("{id} opt {opt}: {e}"));
            assert!(stripped == plain, "{id} opt {opt}: strip does not give back the uninstrumented module");
            oxiscript_wasm::meter::verify(&metered).unwrap_or_else(|e| panic!("{id} opt {opt}: {e}"));
        }
    }
}

#[test]
fn t7_print_sizes() {
    eprintln!("| workload | opt | plain | metered | ratio | free leaves | leaves | functions |");
    for (id, _) in workloads() {
        for opt in [0u8, 1] {
            let src = source(id);
            let plain = compile(&src, opt, false);
            let metered = compile(&src, opt, true);
            let (_, classes) = oxiscript_wasm::meter::call_classes(&plain).unwrap();
            let free = classes.iter().filter(|c| matches!(c, oxiscript_wasm::meter::CallClass::Free(_))).count();
            let leaf = classes.iter().filter(|c| matches!(c, oxiscript_wasm::meter::CallClass::Leaf)).count();
            eprintln!("SIZE | {id} | {opt} | {} | {} | {:.2} | {free} | {leaf} | {} |", plain.len(), metered.len(), metered.len() as f64 / plain.len() as f64, classes.len());
        }
    }
}

/// Dumps the uninstrumented modules for the dynamic call counting pass (`OXI_T7_DUMP=dir`).
#[test]
fn t7_dump_plain_modules() {
    let Ok(dir) = std::env::var("OXI_T7_DUMP") else { return };
    for (id, n) in workloads() {
        let w = compile(&source(id), 1, false);
        std::fs::write(PathBuf::from(&dir).join(format!("{id}.{n}.wasm")), w).unwrap();
    }
}

fn toolchain() -> Option<Toolchain> {
    match Toolchain::discover() {
        Ok(t) => Some(t),
        Err(e) => {
            assert!(std::env::var("OXI_REQUIRE_W2C2").is_err(), "OXI_REQUIRE_W2C2 is set but the toolchain is missing: {e}");
            eprintln!("SKIPPED (not evidence): w2c2 toolchain unavailable: {e}");
            None
        }
    }
}

/// wasmi and native `fuel: on` report the same result and the same units for the call-heavy workloads.
#[test]
fn t7_native_fuel_on_units_equal_wasmi() {
    let Some(tc) = toolchain() else { return };
    let tmp = std::env::temp_dir().join(format!("t7-native-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    for (id, n) in workloads().into_iter().filter(|w| ["awfy_richards", "awfy_towers", "awfy_permute", "awfy_deltablue", "awfy_mandelbrot"].contains(&w.0)) {
        let w = compile(&source(id), 1, true);
        let exe = build_exe(&tc, &w, &BuildOptions { opt: "1".into(), fuel: true, cache_dir: Some(tmp.join(id)), ..Default::default() }).unwrap_or_else(|e| panic!("{id}: {e}"));
        let r = run_reference(&w, &script(n)).expect("reference run");
        let nat = run_native(&exe.path, &script(n)).expect("native run");
        compare(&r, &nat.lines).unwrap_or_else(|e| panic!("{id}: {e}\nwasmi {r:?}\nnative {:?}", nat.lines));
    }
    let _ = std::fs::remove_dir_all(&tmp);
}
