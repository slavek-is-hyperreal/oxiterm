#![allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
//! Stage 8.2b, task T7: measurement harness (ignored by default; numbers are in `docs/stages/8.2b/cost-t7.md`).
//! `OXI_T7_TAG=<label> taskset -c 3 cargo test -p oxiscript-native --test fuel_time_t7 -- --ignored --nocapture`
//! prints module sizes (plain / metered) and the median native wall time of `run` with `fuel: off` and
//! `fuel: on`. Uses only the public API, so it also compiles against the meter of an older commit.

use oxiscript_native::{build_exe, run_native, Arg, BuildOptions, Call, Script, Toolchain};
use std::path::PathBuf;
use std::fmt::Write as _;
use std::time::Instant;

fn source(id: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/oxiperf/suites");
    std::fs::read_to_string(root.join(id).join("main.oxs")).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn compile(src: &str, instrument_fuel: bool) -> Vec<u8> {
    oxiscript_lower::compile_source(
        src,
        &oxiscript_native_host::provided_interfaces(),
        &oxiscript_lower::Options { opt_level: 1, instrument_fuel, ..oxiscript_lower::Options::default() },
    )
    .unwrap_or_else(|e| panic!("compile: {e}"))
}

#[test]
#[ignore = "measurement"]
fn t7_time() {
    let tag = std::env::var("OXI_T7_TAG").unwrap_or_else(|_| "new".into());
    let tc = Toolchain::discover().expect("w2c2 toolchain");
    let tmp = std::env::temp_dir().join(format!("t7-time-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    for (id, n) in [("awfy_richards", 20), ("awfy_towers", 100), ("awfy_permute", 200), ("awfy_mandelbrot", 3000)] {
        let src = source(id);
        let (plain, metered) = (compile(&src, false), compile(&src, true));
        let mut row = format!("T7 {tag} {id} plain={} metered={} ratio={:.2}", plain.len(), metered.len(), metered.len() as f64 / plain.len() as f64);
        for (label, wasm, fuel) in [("off", &plain, false), ("on", &metered, true)] {
            let exe = build_exe(&tc, wasm, &BuildOptions { opt: "1".into(), fuel, cache_dir: Some(tmp.join(format!("{id}-{label}"))), ..Default::default() }).unwrap_or_else(|e| panic!("{id}: {e}"));
            let script = Script { calls: vec![Call { name: "run".into(), args: vec![Arg::i32(n)] }], fuel: fuel.then_some(50_000_000_000), timeout_ms: 120_000, ..Script::default() };
            let mut t: Vec<f64> = (0..5)
                .map(|_| {
                    let s = Instant::now();
                    let o = run_native(&exe.path, &script).expect("run");
                    assert!(o.exit_code == Some(0) && !o.lines.is_empty(), "{:?} {:?}", o.lines, o.stderr);
                    s.elapsed().as_secs_f64()
                })
                .collect();
            t.sort_by(f64::total_cmp);
            let _ = write!(row, " fuel_{label}={:.3}s", t[2]);
        }
        println!("{row}");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Size of the program that links every bundled Rust crate (the source is the one of `bad_actor_8n_slice3_native`).
#[test]
#[ignore = "measurement"]
fn t7_size_rust_crates() {
    let tag = std::env::var("OXI_T7_TAG").unwrap_or_else(|_| "new".into());
    let t = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/bad_actor_8n_slice3_native.rs")).unwrap();
    let a = t.find("const SRC: &str = r#\"").unwrap() + "const SRC: &str = r#\"".len();
    let src = &t[a..a + t[a..].find("\"#;").unwrap()];
    let crates = ["glam", "jiff", "sha2", "crc32fast", "url", "image", "semver", "unicode_segmentation", "regex"];
    let go = |instrument_fuel: bool| {
        oxiscript_lower::compile_source(
            src,
            &oxiscript_native_host::provided_interfaces(),
            &oxiscript_lower::Options {
                runtime: oxiscript_wasm::RuntimeMode::Linked,
                rust: oxiscript_check::RustPolicy::allow(crates.iter().copied()),
                instrument_fuel,
                ..oxiscript_lower::Options::default()
            },
        )
        .unwrap_or_else(|e| panic!("compile: {e}"))
        .len()
    };
    let (p, m) = (go(false), go(true));
    println!("T7 {tag} rust_crates plain={p} metered={m} ratio={:.2}", m as f64 / p as f64);
}
