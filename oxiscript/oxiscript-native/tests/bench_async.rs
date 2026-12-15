#![allow(clippy::doc_markdown, clippy::cast_sign_loss)]
//! `oxinative bench` of an async OxiPerf workload (`run(n): void`, scheduler pump, `result(): u32`): the
//! checksum must equal the one wasmi gets with the harness' own protocol (`run`, `oxi_tick` until settled,
//! `result`). Needs the w2c2 toolchain (`OXI_W2C2_SRC`); without it the test SKIPs loudly
//! (`OXI_REQUIRE_W2C2=1` makes that a failure).

use oxiscript_native::{build_exe, BuildOptions, Toolchain};
use std::process::Command;

const SUITES: &[(&str, &str, i32)] = &[
    ("async_chain", include_str!("../../../bench/oxiperf/suites/async_chain/main.oxs"), 40),
    ("async_nest", include_str!("../../../bench/oxiperf/suites/async_nest/main.oxs"), 2),
    ("async_spawn", include_str!("../../../bench/oxiperf/suites/async_spawn/main.oxs"), 2),
    ("async_pingpong", include_str!("../../../bench/oxiperf/suites/async_pingpong/main.oxs"), 30),
    ("async_cancel", include_str!("../../../bench/oxiperf/suites/async_cancel/main.oxs"), 2),
];

const NOW_MS: i64 = 1_000_000;

fn wasmi_checksum(wasm: &[u8], n: i32) -> u32 {
    let host = oxiscript_runtime::Host::new(oxiscript_runtime::Limits { fuel_per_call: u64::MAX / 4, max_memory_pages: 8192, ..Default::default() });
    let mut rt = host.instantiate(wasm, oxiscript_runtime::Grants::all()).expect("instantiate");
    assert!(rt.call_export("run", &[oxiscript_runtime::Value::I32(n)]).expect("run").is_empty(), "async run returns void");
    for _ in 0..1_000_000 {
        if rt.tick(NOW_MS).expect("tick") != NOW_MS {
            return match rt.call_export("result", &[]).expect("result").first() {
                Some(oxiscript_runtime::Value::I32(v)) => *v as u32,
                other => panic!("unexpected result {other:?}"),
            };
        }
    }
    panic!("never settled");
}

#[test]
fn native_bench_runs_the_async_workloads_and_agrees_with_wasmi() {
    if std::env::var("OXI_NATIVE_HOST_LIB").is_err() {
        let _ = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())).args(["build", "-p", "oxiscript-native-host"]).status();
    }
    let tc = match Toolchain::discover() {
        Ok(t) => t,
        Err(e) => {
            assert!(std::env::var("OXI_REQUIRE_W2C2").is_err(), "OXI_REQUIRE_W2C2 is set but the toolchain is missing: {e}");
            eprintln!("SKIPPED (not evidence): w2c2 toolchain unavailable: {e}");
            return;
        }
    };
    let dir = std::env::temp_dir().join(format!("bench-async-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (id, src, n) in SUITES {
        let wasm = oxiscript_lower::compile_source(src, &[], &oxiscript_lower::Options::default()).unwrap_or_else(|e| panic!("{id}: {e}"));
        let expect = wasmi_checksum(&wasm, *n);
        // fuel: off, like the oxiscript-w2c2 engines of the harness
        let exe = build_exe(&tc, &wasm, &BuildOptions { opt: "1".into(), cache_dir: Some(dir.join(id)), checks: true, fuel: false, ..Default::default() }).unwrap_or_else(|e| panic!("{id}: build {e}"));
        let o = Command::new(&exe.path).args(["bench", "--max-pages", "8192", "--timeout-ms", "300000", "--fuel-mode", "off", "run", &n.to_string(), "0", "2", "0"]).output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        assert_eq!(o.status.code(), Some(0), "{id}: stdout {out} stderr {}", String::from_utf8_lossy(&o.stderr));
        assert!(out.contains(&format!("\"checksum\":{expect},")), "{id}: expected checksum {expect}, got {out}");
        assert!(out.contains("\"checksum_stable\":true"), "{id}: {out}");
        assert!(!out.contains("\"fuel\""), "{id}: no fuel is reported for async: {out}");
    }
    // the fuel-metered build refuses an async bench export instead of reporting a partial figure
    let (id, src, n) = SUITES[0];
    let wasm = oxiscript_lower::compile_source(src, &[], &oxiscript_lower::Options { instrument_fuel: true, ..Default::default() }).unwrap();
    let exe = build_exe(&tc, &wasm, &BuildOptions { opt: "1".into(), cache_dir: Some(dir.join("fuel")), fuel: true, ..Default::default() }).unwrap();
    let o = Command::new(&exe.path).args(["bench", "--fuel-mode", "on", "run", &n.to_string(), "0", "1", "0"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{id}: {}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stderr).contains("async"), "{}", String::from_utf8_lossy(&o.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}
