#![allow(clippy::doc_markdown)]
//! BAD ACTOR, stage 8.Lim (D-44): the native path (8.2b) and resource requests.
//!
//! The brief of 8.Lim says a native build ignores a request (it has no fuel at all). In fact the
//! native build runs the wasmi loader as a preflight (`loader_preflight`, BAD ACTOR N1/N3/N9) on a
//! host with `fuel_per_call: 1` and the default policy, whose maxima ARE those limits: so every
//! program that asks for more than 1 instruction of fuel, for unlimited fuel, or for more memory
//! than its own initial pages is refused with OXS-E0432 before any C is written. The wasmi
//! reference runner of the differential tests (`run_reference`) applies the request too, so a
//! request lowers its "huge" budget and a memory request above 16 MiB is refused.
//!
//! These tests need no w2c2 toolchain: the preflight runs before the toolchain is touched, so a
//! fake `Toolchain` is enough to see which error comes back.
//!
//! Convention: `bad_actor_8lim_*` FAILS today (a finding). Report: `docs/stages/8.Lim/bad-actor-2026-12-01.md`.
use oxiscript_native::{build_exe, run_reference, BuildOptions, Script, Toolchain};
use std::path::PathBuf;

fn compile(src: &str) -> Vec<u8> {
    oxiscript_lower::compile_source(src, &oxiscript_native_host::provided_interfaces(), &oxiscript_lower::Options::default())
        .unwrap_or_else(|e| panic!("compile failed: {e}\n{src}"))
}

fn prog(attr: &str, body: &str) -> String {
    format!("import {{ Log }} from \"host:log\";\n\n{attr}\nexport function main(log: Log): void {{\n{body}\n}}\n")
}

const HELLO: &str = "  log.write(2, \"hello\");";

fn fake_toolchain() -> Toolchain {
    let nowhere = PathBuf::from("/nonexistent/oxi-8lim-bad-actor");
    Toolchain {
        w2c2: nowhere.join("w2c2"),
        include: nowhere.join("include"),
        host_lib: nowhere.join("liboxiscript_native_host.a"),
        cc: "/nonexistent/oxi-8lim-bad-actor/cc".into(),
        w2c2_commit: "none".into(),
    }
}

fn cache_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ba8lim-native-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The error `build_exe` returns with a toolchain that does not exist: it tells whether the
/// loader preflight refused the module (OXS-E0432) or the build got past it.
fn build_error(src: &str, tag: &str) -> String {
    let dir = cache_dir(tag);
    let o = BuildOptions { opt: "1".into(), cache_dir: Some(dir.clone()), ..BuildOptions::default() };
    let r = build_exe(&fake_toolchain(), &compile(src), &o);
    let _ = std::fs::remove_dir_all(&dir);
    match r {
        Ok(_) => panic!("built with a fake toolchain?"),
        Err(e) => e,
    }
}

/// L-01: a native build refuses every program that makes a resource request.
#[test]
fn bad_actor_8lim_native_build_refuses_programs_that_make_a_request() {
    // control: without a request the preflight passes and the build fails later on the fake toolchain
    let e = build_error(&prog("", HELLO), "ctl");
    assert!(!e.contains("OXS-E0432"), "control: {e}");
    let mut refused = Vec::new();
    for attr in ["@limits(fuel: 50000000)", "@limits(fuel: 2)", "@limits(fuel: \"unlimited\")", "@limits(memory: 64)", "@limits(pump_fuel: 100000000)"] {
        let e = build_error(&prog(attr, HELLO), "req");
        if e.contains("OXS-E0432") {
            refused.push(format!("{attr}: {e}"));
        }
    }
    assert!(refused.is_empty(), "the native build must ignore a request (no fuel there), but refused:\n{}", refused.join("\n"));
}

/// L-01 (second half): the wasmi reference of the differential tests applies the request, so a
/// fuel request turns its "huge fuel" into a small budget (a false out-of-fuel divergence against
/// native, which has no fuel) and a memory request above `Script::max_pages` refuses the module.
#[test]
fn bad_actor_8lim_differential_reference_applies_the_request() {
    let body = "  let i: i64 = 0;\n  while (i < 20000) {\n    i = i + 1;\n  }\n  log.write(2, \"done\");";
    // control: without a request the reference finishes
    let t = run_reference(&compile(&prog("", body)), &Script::default()).unwrap();
    assert!(t.iter().any(|l| l.contains("done")) && !t.iter().any(|l| l.starts_with("trap") || l.starts_with("reject")), "control: {t:?}");
    let mut bad = Vec::new();
    for attr in ["@limits(fuel: 5000)", "@limits(memory: 64)"] {
        let t = run_reference(&compile(&prog(attr, body)), &Script::default()).unwrap_or_else(|e| vec![format!("error {e}")]);
        if t.iter().any(|l| l.starts_with("trap") || l.starts_with("reject") || l.starts_with("error")) {
            bad.push(format!("{attr}: {t:?}"));
        }
    }
    assert!(bad.is_empty(), "the reference runner changed behaviour because of a request:\n{}", bad.join("\n"));
}
