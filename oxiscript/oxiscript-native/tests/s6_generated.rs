#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation, clippy::pedantic)]
//! 8.IR2 slice S6 (lead decision after S3): *generated async programs* on native w2c2 with `fuel: on`. Each program of the
//! `ir2_gen_async` generator (shared with the port differential of `oxiscript-lower`) is compiled with the in-lowering
//! async split and with `split_async` at opt 0 and 1; the two modules must be byte-identical, and the executable built from
//! it must give on w2c2 the transcript wasmi gives (`compare`: log lines, traps, leaks, fuel phases), with fuel on each
//! engine never higher for the IR split than for the in-lowering one. The native runtime has a scheduler pump
//! (`oxi_glue_tick`), so no program is restricted to the first drain.
//! `OXI_S6_NATIVE_PROGRAMS` sets the number of programs (default 12), `OXI_S6_NATIVE_SEED` the first seed.
use oxiscript_lower::{compile_source, AsyncSplit, LowerFlags, Options};
use oxiscript_native::{build_exe, compare, run_native, run_reference, BuildOptions, Script, Toolchain};
use std::process::Command;

#[path = "../../oxiscript-lower/tests/common/gen_async.rs"]
mod gen_async;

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

fn compile(src: &str, split: AsyncSplit, opt: u8) -> Vec<u8> {
    compile_source(
        src,
        &oxiscript_native_host::provided_interfaces(),
        &Options { instrument_fuel: true, opt_level: opt, flags: LowerFlags { async_split: split, ..LowerFlags::default() }, ..Options::default() },
    )
    .unwrap_or_else(|e| panic!("compile failed ({split:?}, opt {opt}): {e}\n--- source ---\n{src}"))
}

fn fuel_lines(lines: &[String]) -> Vec<u64> {
    lines.iter().filter_map(|l| l.strip_prefix("fuel ").and_then(|r| r.split_whitespace().nth(1)).and_then(|n| n.parse().ok())).collect()
}

#[test]
fn generated_async_programs_agree_on_wasmi_and_native_for_both_splits() {
    let Some(tc) = toolchain() else { return };
    let n: u64 = std::env::var("OXI_S6_NATIVE_PROGRAMS").ok().and_then(|v| v.parse().ok()).unwrap_or(12);
    let first: u64 = std::env::var("OXI_S6_NATIVE_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let cache = std::env::temp_dir().join(format!("s6-native-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&cache);
    let script = Script { virtual_clock: true, report_fuel: true, fuel: Some(2_000_000_000), ..Script::default() };
    let (mut builds, mut compared, mut identical, mut dearer_native, mut dearer_wasmi, mut log_lines, mut fuel_a, mut fuel_b) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0u64, 0u64);
    for seed in first..first + n {
        let src = gen_async::program(seed);
        for opt in [0u8, 1] {
            let (wa, wb) = (compile(&src, AsyncSplit::Lowering, opt), compile(&src, AsyncSplit::Ir, opt));
            assert!(wa == wb, "seed {seed} opt {opt}: the two splits give different Wasm");
            identical += 1;
            let bo = BuildOptions { fuel: true, opt: "1".into(), lto: false, cache_dir: Some(cache.clone()), ..BuildOptions::default() };
            let exe_b = build_exe(&tc, &wb, &bo).unwrap_or_else(|e| panic!("seed {seed} opt {opt}: native build: {e}"));
            builds += 1;
            // the executable of the in-lowering arm is the same bytes, hence the same executable: run it as the arm A
            let (ra, rb) = (run_reference(&wa, &script).unwrap(), run_reference(&wb, &script).unwrap());
            let (na, nb) = (run_native(&exe_b.path, &script).unwrap(), run_native(&exe_b.path, &script).unwrap());
            assert_eq!(nb.exit_code, Some(0), "seed {seed} opt {opt}: native exit {:?}\n{}", nb.exit_code, nb.stderr);
            compare(&rb, &nb.lines).unwrap_or_else(|e| panic!("seed {seed} opt {opt}: native against wasmi: {e}\n  wasmi:  {rb:?}\n  native: {:?}\n--- source ---\n{src}", nb.lines));
            assert!(rb.iter().any(|l| l.starts_with("log ")), "seed {seed}: the program logged nothing: {rb:?}");
            log_lines += rb.iter().filter(|l| l.starts_with("log ")).count();
            compared += 1;
            for (x, y) in fuel_lines(&na.lines).iter().zip(fuel_lines(&nb.lines)) {
                dearer_native += usize::from(y > *x);
                fuel_a += x;
                fuel_b += y;
            }
            for (x, y) in fuel_lines(&ra).iter().zip(fuel_lines(&rb)) {
                dearer_wasmi += usize::from(y > *x);
            }
            assert_eq!((dearer_native, dearer_wasmi), (0, 0), "seed {seed} opt {opt}: the IR split costs more fuel");
        }
    }
    eprintln!("native generated async programs: {n} programs x opt 0/1, {identical} Wasm modules identical between the splits, {builds} native builds, {compared} transcripts compared with wasmi ({log_lines} log lines, fuel phases included), native fuel {fuel_a} (in-lowering) vs {fuel_b} (IR), {dearer_native} dearer native, {dearer_wasmi} dearer wasmi");
    let _ = std::fs::remove_dir_all(&cache);
}
