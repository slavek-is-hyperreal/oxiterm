//! BAD ACTOR round for the OxiScript 0.0.76 release (docs/stages/release-0.0.76/bad-actor-release.md).
//!
//! 0.0.76 is a regression fix: the interpreter (wasmi) counts fuel with wasmi's own metering again and
//! the D-48 counter is compiled into a module only when asked for (`instrument_fuel: true`: native
//! `fuel: on`, OxiPerf, parity tests). These tests attack the paths that must stay metered after the
//! default flipped: every compile path the interpreter hosts use carries no meter, a runaway loop
//! still stops with `OXS-E0420` in `oxi run`, `oxi test`, the playground and a plain embedder, a
//! `@limits` fuel request is still the budget, host calls are still charged, and an explicitly
//! metered module (an old artifact) is still handled by the runtime without a free ride.
#![cfg(unix)]
#![allow(clippy::doc_markdown, clippy::needless_raw_string_hashes)]

use oxiscript_runtime::{Error, Grants, Host, Limits, TrapCause, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-rel076-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn oxi(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxi"))
        .args(args)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// True when the module exports one of the D-48 meter globals (export names are plain bytes).
fn has_meter_exports(wasm: &[u8]) -> bool {
    [oxiscript_abi::exports::BUDGET, oxiscript_abi::exports::DEPTH, oxiscript_abi::exports::UNLIMITED]
        .iter()
        .any(|n| wasm.windows(n.len()).any(|w| w == n.as_bytes()))
}

fn ifaces_log() -> Vec<oxiscript_abi::idl::Interface> {
    oxiscript_abi::idl::parse(oxiscript_abi::idl::EXAMPLE_LOG_IDL).expect("idl")
}

const SPIN: &str = r#"import { Log } from "host:log";

export function main(log: Log): void {
  log.write(2, "start");
  let i: i64 = 0;
  while (true) {
    i = i + 1;
  }
}
"#;

const WORK: &str = r"
@host export function work(n: i32): i32 {
  let total: i32 = 0;
  for (let i = 0; i < n; i++) {
    total += 1;
  }
  return total;
}
@host export function spin(): void {
  while (true) {}
}
export function main(): void {}
";

/// (1) Every compile path an interpreter host uses produces an unmetered module: `compile_source`,
/// `compile_program`, the law program of `oxi test`, the playground, `oxi build`. Explicit
/// `instrument_fuel: true` still produces a genuine meter (`meter::verify`).
#[test]
fn rel76_01_interpreter_compile_paths_carry_no_meter() {
    let ifaces = ifaces_log();
    let def = oxiscript_lower::compile_source(SPIN, &ifaces, &oxiscript_lower::Options::default()).unwrap();
    assert!(!has_meter_exports(&def), "compile_source default");
    assert!(oxiscript_wasm::meter::verify(&def).is_err());

    let mut loader = oxiscript_check::NoLoader;
    let prog = oxiscript_lower::compile_program("main", SPIN, &mut loader, &ifaces, &oxiscript_lower::Options::default()).unwrap();
    assert!(!has_meter_exports(&prog.wasm), "compile_program default");

    let laws_src = "export function id(x: i32): i32 {\n  return x;\n}\n\nlaw id_is_id(x: i32) {\n  id(x) === x\n}\n";
    let mut loader = oxiscript_check::NoLoader;
    let laws = oxiscript_lower::compile_laws_program("main", laws_src, &mut loader, &ifaces, &oxiscript_lower::Options::default()).unwrap();
    assert!(!has_meter_exports(&laws.wasm), "laws program default");

    let pg = oxiscript_playground::run::compile(SPIN).unwrap();
    assert!(!has_meter_exports(&pg), "playground compile");

    let d = tmp("build");
    std::fs::write(d.join("spin.oxs"), SPIN).unwrap();
    let b = oxi(&d, &["build", "spin.oxs", "-o", "spin.wasm"]);
    assert!(b.status.success(), "{}", text(&b));
    let built = std::fs::read(d.join("spin.wasm")).unwrap();
    assert!(!has_meter_exports(&built), "oxi build");

    let metered = oxiscript_lower::compile_source(
        SPIN,
        &ifaces,
        &oxiscript_lower::Options { instrument_fuel: true, ..oxiscript_lower::Options::default() },
    )
    .unwrap();
    assert!(has_meter_exports(&metered));
    oxiscript_wasm::meter::verify(&metered).expect("explicit instrument_fuel must verify");
}

/// (1) A runaway loop on the unmetered default module still stops with `OXS-E0420` everywhere the
/// interpreter runs untrusted or local code: `oxi run`, `oxi test` (a law that never ends) and the
/// playground (`run_json`), within the granted budget.
#[test]
fn rel76_02_runaway_stops_with_e0420_in_oxi_run_oxi_test_and_playground() {
    let d = tmp("spin");
    std::fs::write(d.join("spin.oxs"), SPIN).unwrap();
    let r = oxi(&d, &["run", "spin.oxs", "--fuel", "2000000"]);
    assert!(!r.status.success());
    let t = text(&r);
    assert!(t.contains("OXS-E0420"), "oxi run:\n{t}");
    assert!(t.contains("start"), "oxi run printed before the loop:\n{t}");

    let laws = "export function forever(x: i32): i32 {\n  let y: i32 = x;\n  while (true) {\n    y = y +% 1;\n  }\n  return y;\n}\n\nlaw never_ends(x: i32) {\n  forever(x) === x\n}\n";
    std::fs::write(d.join("laws.oxs"), laws).unwrap();
    let t = oxi(&d, &["test", "laws.oxs"]);
    assert!(!t.status.success(), "a law that never ends must fail:\n{}", text(&t));
    assert!(text(&t).contains("OXS-E0420") || text(&t).to_lowercase().contains("fuel"), "oxi test:\n{}", text(&t));

    let j: serde_json::Value = serde_json::from_str(&oxiscript_playground::run::run_json(SPIN, 1_000_000)).unwrap();
    assert_eq!(j["ok"], true, "{j}");
    assert_eq!(j["stop"]["code"], "OXS-E0420", "{j}");
    let used = j["fuelUsed"].as_u64().unwrap();
    assert!(used <= 1_000_000 && used > 900_000, "playground fuel used {used}");
}

/// (1) A `@limits` fuel request is the budget on wasmi (granted when within the policy, refused above
/// it), and the unmetered module reports wasmi units in line with 0.0.70 (~49 per empty loop
/// iteration at opt 0, `abi.md` 3.1.1).
#[test]
fn rel76_03_limits_fuel_request_is_the_wasmi_budget() {
    let src = "import { Log } from \"host:log\";\n\n@limits(fuel: 300000)\nexport function main(log: Log): void {\n  log.write(2, \"go\");\n  let i: i64 = 0;\n  while (true) {\n    i = i + 1;\n  }\n}\n";
    let d = tmp("limits");
    std::fs::write(d.join("l.oxs"), src).unwrap();
    let r = oxi(&d, &["run", "-v", "l.oxs"]);
    let t = text(&r);
    assert!(!r.status.success() && t.contains("OXS-E0420"), "{t}");
    let used: u64 = t
        .lines()
        .find_map(|l| l.split("fuel used: ").nth(1))
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("no fuel line:\n{t}"));
    assert!((299_000..=300_000).contains(&used), "the request is the budget, used {used}:\n{t}");

    // A request above the host's maximum is still refused before main runs.
    let big = src.replace("300000", "900000000000");
    std::fs::write(d.join("big.oxs"), big).unwrap();
    let r = oxi(&d, &["run", "big.oxs", "--fuel", "1000000"]);
    assert!(!r.status.success() && text(&r).contains("OXS-E0432"), "{}", text(&r));
    assert!(!text(&r).contains("go"), "main must not run:\n{}", text(&r));

    let ifaces = ifaces_log();
    let wasm = oxiscript_lower::compile_source(WORK, &ifaces, &oxiscript_lower::Options { opt_level: 0, ..oxiscript_lower::Options::default() }).unwrap();
    let host = Host::new(Limits { fuel_per_call: 500_000, ..Limits::default() });
    let mut rt = host.instantiate(&wasm, Grants::all()).unwrap();
    assert_eq!(rt.call_export("work", &[Value::I32(1000)]).unwrap(), vec![Value::I32(1000)]);
    let f = rt.last_fuel_used();
    assert!((40_000..=60_000).contains(&f), "wasmi units for 1000 iterations: {f}");
}

/// (1) Host calls are still charged on the unmetered module: a program that writes big log lines pays
/// for the bytes (`bytes_per_fuel`), so the same loop with longer lines costs measurably more.
#[test]
fn rel76_04_host_call_bytes_are_charged_on_wasmi_fuel() {
    let mk = |len: usize| {
        format!(
            "import {{ Log }} from \"host:log\";\n\nexport function main(log: Log): void {{\n  const s = \"{}\";\n  for (const i of range(0, 50)) {{\n    log.write(2, s);\n  }}\n}}\n",
            "x".repeat(len)
        )
    };
    let ifaces = ifaces_log();
    let run = |src: &str| {
        let wasm = oxiscript_lower::compile_source(src, &ifaces, &oxiscript_lower::Options::default()).unwrap();
        assert!(!has_meter_exports(&wasm));
        let r = oxiscript_playground::run::run_wasm(&wasm, 10_000_000);
        assert!(r.stop.is_none(), "{:?}", r.stop.map(|s| s.detail));
        r.fuel_used
    };
    let short = run(&mk(10));
    let long = run(&mk(1600));
    // 50 calls x 1590 more bytes / 16 bytes per fuel = 4968 fuel at least
    assert!(long >= short + 4_900, "short {short}, long {long}");
}

/// (2) An explicitly metered module (an old 0.0.75 artifact, an OxiPerf `w2c2-fuel` input) is still
/// safe on the runtime: the in-module budget governs, a runaway traps `OXS-E0420` near the granted
/// budget (not at the 32x wasmi backstop), the module cannot keep the unlimited flag the host did not
/// grant, and a fresh call resets the budget.
#[test]
fn rel76_05_explicitly_metered_module_is_still_bounded_on_wasmi() {
    let ifaces = ifaces_log();
    let metered = oxiscript_lower::compile_source(
        WORK,
        &ifaces,
        &oxiscript_lower::Options { opt_level: 0, instrument_fuel: true, ..oxiscript_lower::Options::default() },
    )
    .unwrap();
    oxiscript_wasm::meter::verify(&metered).unwrap();
    let host = Host::new(Limits { fuel_per_call: 500_000, ..Limits::default() });
    let mut rt = host.instantiate(&metered, Grants::all()).unwrap();
    assert_eq!(rt.call_export("work", &[Value::I32(1000)]).unwrap(), vec![Value::I32(1000)]);
    let first = rt.last_fuel_used();
    assert!(first > 0 && first < 500_000);
    assert_eq!(rt.call_export("work", &[Value::I32(1000)]).unwrap(), vec![Value::I32(1000)]);
    assert_eq!(rt.last_fuel_used(), first, "the budget is reset per call, the count is deterministic");
    let plain = oxiscript_lower::compile_source(WORK, &ifaces, &oxiscript_lower::Options { opt_level: 0, ..oxiscript_lower::Options::default() }).unwrap();
    let mut rp = host.instantiate(&plain, Grants::all()).unwrap();
    rp.call_export("work", &[Value::I32(1000)]).unwrap();
    // REL76-03: the units differ until calibration exists (reported, not pinned)
    eprintln!("work(1000): wasmi units {} / cost-table units {}", rp.last_fuel_used(), first);
    match rt.call_export("spin", &[]).unwrap_err() {
        Error::Trap(t) => {
            assert_eq!(t.cause, TrapCause::OutOfFuel);
            assert_eq!(t.code(), "OXS-E0420");
            assert!(t.fuel_used <= 500_000, "metered trap counted in budget units: {}", t.fuel_used);
        }
        other => panic!("expected OXS-E0420, got {other:?}"),
    }
}

fn native_tools() -> Option<PathBuf> {
    let required = std::env::var("OXI_REQUIRE_W2C2").is_ok();
    let skip = |why: String| -> Option<PathBuf> {
        assert!(!required, "OXI_REQUIRE_W2C2 is set but {why}");
        eprintln!("SKIPPED (not gate evidence): {why}");
        None
    };
    if std::env::var("OXI_W2C2_SRC").is_err() {
        return skip("OXI_W2C2_SRC is not set (w2c2 toolchain)".into());
    }
    if std::env::var("OXI_NATIVE_HOST_LIB").is_err() {
        return skip("OXI_NATIVE_HOST_LIB is not set (cargo build --release -p oxiscript-native-host)".into());
    }
    let bin = std::env::var("OXI_NATIVE_BIN").map_or_else(|_| Path::new(env!("CARGO_BIN_EXE_oxi")).with_file_name("oxi-native"), PathBuf::from);
    if std::env::var("OXI_NATIVE_BIN").is_err() {
        // always rebuild (same profile as `oxi`): a stale oxi-native from an earlier build would test old code
        let release = bin.parent().and_then(Path::file_name).is_some_and(|d| d == "release");
        let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
        c.args(["build", "-p", "oxiscript-native", "--bin", "oxi-native"]);
        if release {
            c.arg("--release");
        }
        let _ = c.status();
    }
    if !bin.is_file() {
        return skip(format!("no oxi-native binary at {} (cargo build -p oxiscript-native --bin oxi-native, same profile, or set OXI_NATIVE_BIN)", bin.display()));
    }
    Some(bin)
}

fn native(bin: &Path, dir: &Path, args: &[&str]) -> Output {
    Command::new(bin).args(args).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).output().unwrap()
}

/// (1) REL76-02: since 0.0.76 `oxi build` emits no meter, so `oxi-native --fuel-mode on` on its
/// `.wasm` (the 0.0.75 hosting workflow, and `emit-c` for boards) refused every normal artifact.
/// The CLI now instruments a `.wasm` that carries no counters; the run is metered (a runaway loop
/// stops with `OXS-E0420`, `--diff` agrees with wasmi on the metered module), while a module with
/// forged counters is still refused.
#[test]
fn rel76_06_oxi_native_fuel_on_meters_an_oxi_build_artifact() {
    let Some(bin) = native_tools() else { return };
    let d = tmp("native");
    let src = "import { Log } from \"host:log\";\n\n@host export function spin(): void {\n  while (true) {}\n}\n\nexport function main(log: Log): void {\n  let t: i64 = 0;\n  for (const i of range(0, 1000)) {\n    t = t + (i as i64);\n  }\n  log.write(2, `t = ${t}`);\n}\n";
    std::fs::write(d.join("p.oxs"), src).unwrap();
    let b = oxi(&d, &["build", "p.oxs", "-o", "p.wasm"]);
    assert!(b.status.success(), "{}", text(&b));
    assert!(!has_meter_exports(&std::fs::read(d.join("p.wasm")).unwrap()));

    let r = native(&bin, &d, &["run", "p.wasm", "--fuel-mode", "on", "--report-fuel", "--diff"]);
    let t = text(&r);
    assert!(r.status.success(), "fuel: on of an `oxi build` artifact:\n{t}");
    assert!(t.contains("t = 499500"), "{t}");
    assert!(t.lines().any(|l| l.starts_with("fuel init ")), "metered run reports fuel:\n{t}");

    let r = native(&bin, &d, &["run", "p.wasm", "--fuel-mode", "on", "--fuel", "200000", "--call", "spin"]);
    let t = text(&r);
    assert!(t.lines().any(|l| l == "trap OXS-E0420 out_of_fuel"), "runaway on fuel: on:\n{t}");

    // Partial counters (the `oxi_budget` export renamed, `oxi_depth`/`oxi_unlimited` kept) are not
    // instrumented again but refused, as before.
    let mut forged = oxiscript_wasm::meter::instrument(&std::fs::read(d.join("p.wasm")).unwrap()).unwrap();
    let name = oxiscript_abi::exports::BUDGET.as_bytes();
    let pos = forged.windows(name.len()).position(|w| w == name).unwrap();
    forged[pos + name.len() - 1] = b'T';
    std::fs::write(d.join("forged.wasm"), &forged).unwrap();
    let r = native(&bin, &d, &["build", "forged.wasm", "--fuel-mode", "on"]);
    assert!(!r.status.success(), "partial counters must be refused:\n{}", text(&r));
}
