#![allow(clippy::doc_markdown)]
//! 8.IR2 BAD ACTOR round 1, BA-IR2-07: a code-generator temporary that an IR value aliases (the `conv` of a constant
//! whose result is read by a later call) carries that value across blocks; its live range must include the loop back
//! edge. Before the fix the temporary got the hull of its references only, a value defined after the read in the loop
//! body took its slot, and the next iteration read that value instead (v2 returned `513` for `f(2)`, v1 `512`).
//! Here: v1 and v2 at opt 0 and 1 on wasmi and on native w2c2 with `fuel: on` give the same results.
use oxiscript_ir::parse_module;
use oxiscript_native::{build_exe, run_native, run_reference, Arg, BuildOptions, Call, Script, Toolchain};
use oxiscript_wasm::{compile, CompileOptions, Pipeline};
use std::process::Command;

const MODULE: &str = "oxiir 2
module \"ba07\"

export func @g(%v0: u64) -> u64 {
b0:
  %v1: u64 = const 1
  %v2: u64 = add.wrap %v0, %v1
  ret %v2
}

export func @f(%v0: i32) -> u64 {
b0:
  %v1: i16 = const 255
  %v2: u64 = conv %v1
  %v3: i32 = const 0
  %v4: u64 = const 0
  br b1(%v3, %v4)
b1(%v5: i32, %v6: u64):
  %v7: bool = lt %v5, %v0
  br_if %v7, b2(), b3()
b2:
  %v8: u64 = call @g(%v2)
  %v9: u64 = add.wrap %v6, %v8
  %v10: i32 = const 1
  %v11: i32 = add.wrap %v5, %v10
  br b1(%v11, %v9)
b3:
  ret %v6
}
";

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

fn results(lines: &[String]) -> Vec<&String> {
    lines.iter().filter(|l| !l.starts_with("fuel ")).collect()
}

#[test]
fn ba_ir2_07_aliased_temporary_survives_the_loop_back_edge_on_wasmi_and_native() {
    let m = parse_module(MODULE).unwrap();
    let calls: Vec<Call> = [0, 1, 2, 3, 5].iter().map(|n| Call { name: "f".into(), args: vec![Arg::i32(*n)] }).collect();
    let s = Script { calls, fuel: Some(1_000_000), ..Script::default() };
    let tc = toolchain();
    for opt in [0u8, 1] {
        let co = |pipeline| CompileOptions { opt, instrument_fuel: true, pipeline, ..CompileOptions::default() };
        let (w1, w2) = (compile(&m, &co(Pipeline::V1)).unwrap(), compile(&m, &co(Pipeline::V2)).unwrap());
        let (r1, r2) = (run_reference(&w1, &s).unwrap(), run_reference(&w2, &s).unwrap());
        eprintln!("opt {opt} wasmi v1 {:?}\nopt {opt} wasmi v2 {:?}", results(&r1), results(&r2));
        if let Some(tc) = &tc {
            let b = BuildOptions { fuel: true, ..BuildOptions::default() };
            let (e1, e2) = (build_exe(tc, &w1, &b).unwrap(), build_exe(tc, &w2, &b).unwrap());
            let (n1, n2) = (run_native(&e1.path, &s).unwrap(), run_native(&e2.path, &s).unwrap());
            eprintln!("opt {opt} native v1 {:?}\nopt {opt} native v2 {:?}", results(&n1.lines), results(&n2.lines));
            assert_eq!(results(&n1.lines), results(&n2.lines), "opt {opt}: native results differ between v1 and v2");
            assert_eq!(results(&n2.lines), results(&r2), "opt {opt}: native and wasmi differ");
        }
        assert_eq!(results(&r1), results(&r2), "opt {opt}: wasmi results differ between v1 and v2");
        assert!(r1.iter().any(|l| l.contains("1280")), "opt {opt}: f(5) = 5 * 256 expected in {r1:?}");
    }
}
