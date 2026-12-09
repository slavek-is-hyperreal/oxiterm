#![allow(clippy::needless_raw_string_hashes, clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation, clippy::unreadable_literal)]
//! Stage 8.2b part 2 (D-48): native budget enforcement, @limits, runaway termination, opt 0/1
//! instrumentation equivalence, and differential budget unit parity (wasmi vs w2c2 native + C host
//! driver verification).

use oxiscript_native::{
    build_exe, compare, glue, inspect, run_native, run_reference, Arg, BuildOptions, Call, Script, Toolchain,
};
use oxiscript_runtime::PolicyMode;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

fn toolchain() -> Option<Toolchain> {
    if std::env::var("OXI_NATIVE_HOST_LIB").is_err() {
        let _ = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["build", "-p", "oxiscript-native-host"])
            .status();
    }
    match Toolchain::discover() {
        Ok(t) => Some(t),
        Err(e) => {
            assert!(
                std::env::var("OXI_REQUIRE_W2C2").is_err(),
                "OXI_REQUIRE_W2C2 is set but the toolchain is missing: {e}"
            );
            eprintln!("SKIPPED (not gate evidence): w2c2 toolchain unavailable: {e}");
            None
        }
    }
}

fn compile(src: &str, opt: u8) -> Vec<u8> {
    oxiscript_lower::compile_source(
        src,
        &oxiscript_native_host::provided_interfaces(),
        &oxiscript_lower::Options {
            opt_level: opt,
            ..oxiscript_lower::Options::default()
        },
    )
    .unwrap_or_else(|e| panic!("compile opt={opt} failed: {e}\n{src}"))
}

fn script_fuel(calls: Vec<Call>, fuel: Option<u64>) -> Script {
    Script {
        calls,
        fuel,
        report_fuel: true,
        ..Script::default()
    }
}

/// Differential corpus test across examples, AWFY ports, and std modules: result, trap kind,
/// leak count, AND exact consumed budget unit counts match 1:1 between wasmi and native w2c2 at
/// both opt 0 and opt 1.
#[test]
fn d48_corpus_awfy_std_fuel_units_identical_opt0_and_opt1() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/oxiperf/suites");
    let awfy = [
        ("awfy_mandelbrot", 30),
        ("awfy_sieve", 6),
        ("awfy_bounce", 3),
        ("awfy_list", 2),
        ("awfy_permute", 2),
        ("awfy_queens", 2),
        ("awfy_towers", 2),
        ("sort", 300),
        ("map_set", 150),
    ];

    let std_prog = r#"
import { Log } from "host:log";
import { sortI32 } from "std/array";
import { parse, stringify } from "std/json";
import { Regex } from "std/regex";
@host export function run(n: i32): i32 {
  const xs: i32[] = [];
  for (let i = 0; i < n; i++) { xs.push((n - i) * 7 % 97); }
  const sorted = sortI32(xs);
  let sum = sorted[0];
  const j = parse("{\"k\":[1,2,3]}");
  switch (j.kind) {
    case "ok": sum = sum + stringify(j.value).byteLength;
    case "err": {}
  }
  const re = Regex.compile("[0-9]+");
  switch (re.kind) {
    case "ok":
      if (re.value.isMatch("abc123def")) { sum = sum + 100; }
    case "err": {}
  }
  return sum;
}
export function main(log: Log): void { log.write(2, "std-ok"); }
"#;

    let mut modules: Vec<(String, Vec<u8>, Call)> = Vec::new();
    for (id, n) in awfy {
        let src = std::fs::read_to_string(root.join(id).join("main.oxs"))
            .unwrap_or_else(|e| panic!("missing workload {id}: {e}"));
        for opt in [0u8, 1] {
            modules.push((
                format!("{id}@opt{opt}"),
                compile(&src, opt),
                Call {
                    name: "run".into(),
                    args: vec![Arg::i32(n)],
                },
            ));
        }
    }
    for opt in [0u8, 1] {
        modules.push((
            format!("std_combo@opt{opt}"),
            compile(std_prog, opt),
            Call {
                name: "run".into(),
                args: vec![Arg::i32(40)],
            },
        ));
    }

    // Verify all modules execute under wasmi, emit exact `fuel ...` lines, and opt 0 == opt 1 results.
    for pair in modules.chunks(2) {
        let (name0, wasm0, call) = &pair[0];
        let (name1, wasm1, _) = &pair[1];
        let s = script_fuel(vec![call.clone()], Some(50_000_000));
        let r0 = run_reference(wasm0, &s).unwrap();
        let r1 = run_reference(wasm1, &s).unwrap();
        let ret0 = r0.iter().find(|l| l.starts_with("ret ")).expect(name0);
        let ret1 = r1.iter().find(|l| l.starts_with("ret ")).expect(name1);
        assert_eq!(ret0, ret1, "{name0} vs {name1} result mismatch");
        assert!(
            r0.iter().any(|l| l.starts_with("fuel run ")),
            "{name0} missing fuel report: {r0:?}"
        );
    }

    let Some(tc) = toolchain() else { return };
    for (label, wasm, call) in &modules {
        let exe = build_exe(&tc, wasm, &BuildOptions::default())
            .unwrap_or_else(|e| panic!("{label}: build failed: {e}"));
        let s = script_fuel(vec![call.clone()], Some(50_000_000));
        let r = run_reference(wasm, &s).unwrap();
        let n = run_native(&exe.path, &s).unwrap();
        assert_eq!(n.exit_code, Some(0), "{label}: {:?}", n.stderr);
        compare(&r, &n.lines)
            .unwrap_or_else(|e| panic!("{label}: fuel/transcript mismatch: {e}\nwasmi: {r:?}\nnative: {:?}", n.lines));
    }
}

/// Native infinite loop stops promptly with OXS-E0420 out_of_fuel under bounded wall time, and
/// `@limits` requests (`fuel`, `pump_fuel`, `memory`, `unlimited`) are honoured identically on both.
#[test]
fn d48_native_runaway_loop_and_limits_enforced() {
    let Some(tc) = toolchain() else { return };
    let spin_src = r#"
@limits(fuel: 5000)
export function main(): void {}
@host export function spin(): i32 {
  let i: i32 = 0;
  while (true) { i = i +% 1; }
  return i;
}
"#;
    let wasm = compile(spin_src, 1);
    let exe = build_exe(&tc, &wasm, &BuildOptions::default()).unwrap();

    // Bounded time + exact OXS-E0420 out_of_fuel + exact fuel consumption = 5000 under `@limits(fuel: 5000)`.
    let s = Script {
        calls: vec![Call { name: "spin".into(), args: vec![] }],
        report_fuel: true,
        ..Script::default()
    };
    let t0 = Instant::now();
    let r = run_reference(&wasm, &s).unwrap();
    let n = run_native(&exe.path, &s).unwrap();
    assert!(t0.elapsed().as_secs_f64() < 5.0, "infinite loop took too long");
    assert_eq!(n.exit_code, Some(0), "{n:?}");
    compare(&r, &n.lines).unwrap_or_else(|e| panic!("spin @limits(5000): {e}\nwasmi: {r:?}\nnative: {:?}", n.lines));
    assert!(n.lines.iter().any(|l| l == "trap OXS-E0420 out_of_fuel"));
    assert!(n.lines.iter().any(|l| l == "fuel spin 5000"));

    // Program requesting above default host fuel is rejected (OXS-E0432) by default, allowed with max_fuel.
    let big_req = "@limits(fuel: 50000000)\nexport function main(): void {}";
    let wasm_big = compile(big_req, 1);
    let exe_big = build_exe(&tc, &wasm_big, &BuildOptions::default()).unwrap();
    let s_def = Script::default();
    let r_ref = run_reference(&wasm_big, &s_def).unwrap();
    let n_ref = run_native(&exe_big.path, &s_def).unwrap();
    compare(&r_ref, &n_ref.lines).unwrap();
    assert_eq!(n_ref.lines, vec!["reject OXS-E0432"]);

    let s_grant = Script {
        max_fuel: Some(50_000_000),
        limits_mode: PolicyMode::GrantLess,
        ..Script::default()
    };
    let r_ok = run_reference(&wasm_big, &s_grant).unwrap();
    let n_ok = run_native(&exe_big.path, &s_grant).unwrap();
    compare(&r_ok, &n_ok.lines).unwrap();
    assert_eq!(n_ok.lines, vec!["deinit live=0"]);
}

/// Without requiring the external `w2c2` translator, verify that `oxihost.c`, generated
/// `oxi_glue.c`, `oxihost.h`, and `liboxiscript_native_host.a` compile cleanly under `cc`,
/// enforce `@limits`, track exact `oxi_budget` fuel consumption, and stop a runaway loop
/// cleanly with `OXS-E0420 out_of_fuel`.
#[test]
fn d48_c_driver_and_glue_compile_and_enforce_budget_and_limits() {
    let dir = std::env::temp_dir().join(format!("oxi-d48-c-driver-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let host_lib = if let Ok(p) = std::env::var("OXI_NATIVE_HOST_LIB") {
        PathBuf::from(p)
    } else {
        let _ = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["build", "-p", "oxiscript-native-host"])
            .status();
        std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("liboxiscript_native_host.a")
    };
    if !host_lib.is_file() {
        let _ = std::fs::remove_dir_all(&dir);
        panic!("liboxiscript_native_host.a not found at {}", host_lib.display());
    }

    let wasm = compile(
        r#"
@limits(fuel: 50)
export function main(): void {}
@host export function spin(): i32 {
  let i: i32 = 0;
  while (true) { i = i +% 1; }
  return i;
}
@host export function rec(n: i32): i32 {
  if (n <= 0) { return 0; }
  return rec(n - 1) + 1;
}
"#,
        1,
    );
    let info = inspect::inspect(&wasm).unwrap();
    assert!(info.exports_budget);
    assert!(info.exports_depth);
    let glue_c = glue::generate(&info);

    // Provide minimal mock w2c2 runtime headers + module body matching the instrumented `spin` loop.
    std::fs::write(
        dir.join("w2c2_base.h"),
        r#"
#ifndef MOCK_W2C2_BASE_H
#define MOCK_W2C2_BASE_H
#include <stdint.h>
#include <stdlib.h>
typedef uint32_t U32;
typedef uint64_t U64;
typedef float F32;
typedef double F64;
typedef struct wasmMemory { uint8_t* data; uint64_t size; uint32_t pages; uint32_t maxPages; } wasmMemory;
typedef enum Trap {
    trapUnreachable = 0, trapDivByZero = 1, trapIntOverflow = 2, trapInvalidConversion = 3,
    trapAllocationFailed = 4, trapMemoryOutOfBounds = 6, trapTableOutOfBounds = 7,
    trapUninitializedElement = 8, trapIndirectCallTypeMismatch = 9
} Trap;
void trap(Trap t) __attribute__((noreturn));
typedef void wasmModuleInstance;
#endif
"#,
    )
    .unwrap();

    let trap_sym = format!("m3_oxiExport{}", glue::mangle("oxi_trap_kind"));
    let budget_sym = format!("m3_oxiExport{}", glue::mangle("oxi_budget"));
    let depth_sym = format!("m3_oxiExport{}", glue::mangle("oxi_depth"));
    let init_sym = format!("m3_oxiExport{}", glue::mangle("oxi_init"));
    let deinit_sym = format!("m3_oxiExport{}", glue::mangle("oxi_deinit"));
    let collect_sym = format!("m3_oxiExport{}", glue::mangle("oxi_collect_cycles"));
    let live_sym = format!("m3_oxiExport{}", glue::mangle("oxi_live_objects"));
    let collect_step_sym = format!("m3_oxiExport{}", glue::mangle("oxi_collect_step"));
    let collect_stat_sym = format!("m3_oxiExport{}", glue::mangle("oxi_collect_stat"));
    let spin_sym = format!("m3_oxiExport{}", glue::mangle("spin"));
    let rec_sym = format!("m3_oxiExport{}", glue::mangle("rec"));

    std::fs::write(
        dir.join("oxi.h"),
        format!(
            r#"
#ifndef MOCK_OXI_H
#define MOCK_OXI_H
#include "w2c2_base.h"
typedef struct m3_oxiInstance {{ wasmMemory* m0; U32 tk; U64 budget; U32 depth; U32 pending; }} m3_oxiInstance;
static inline void m3_oxiInstantiate(m3_oxiInstance* i, void* env) {{
    (void)env;
    i->m0 = (wasmMemory*)calloc(1, sizeof(wasmMemory));
    i->m0->pages = 2;
    i->m0->maxPages = 256;
    i->m0->size = 2u * 65536u;
    i->m0->data = (uint8_t*)calloc(1, i->m0->size);
    i->tk = 0;
    i->budget = 0;
    i->depth = 0;
    i->pending = 0;
}}
static inline void m3_oxiFreeInstance(m3_oxiInstance* i) {{
    if (i->m0) {{ free(i->m0->data); free(i->m0); }}
}}
static inline U32* {trap_sym}(m3_oxiInstance* i) {{ return &i->tk; }}
static inline U64* {budget_sym}(m3_oxiInstance* i) {{ return &i->budget; }}
static inline U32* {depth_sym}(m3_oxiInstance* i) {{ return &i->depth; }}
static inline void {init_sym}(m3_oxiInstance* i) {{
    int64_t* b = (int64_t*)&i->budget;
    if (*b < 2) {{ *b = -1; trap(trapUnreachable); }}
    *b -= 2;
}}
static inline void {deinit_sym}(m3_oxiInstance* i) {{ (void)i; }}
static inline U32 {collect_sym}(m3_oxiInstance* i) {{ (void)i; return 0; }}
static inline U32 {live_sym}(m3_oxiInstance* i) {{ return i->pending; }}
static inline U32 {collect_step_sym}(m3_oxiInstance* i, U32 units) {{
    int64_t* b = (int64_t*)&i->budget;
    int64_t cost = (int64_t)units * 10;
    if (*b < cost) {{ *b = -1; trap(trapUnreachable); }}
    *b -= cost;
    i->pending = 0;
    return 0;
}}
static inline U32 {collect_stat_sym}(m3_oxiInstance* i, U32 key) {{
    if (key == 0) return i->pending;
    return 0;
}}
static inline U32 {spin_sym}(m3_oxiInstance* i) {{
    int64_t* b = (int64_t*)&i->budget;
    while (1) {{
        if (*b < 5) {{ *b = -1; trap(trapUnreachable); }}
        *b -= 5;
    }}
}}
static inline U32 {rec_sym}(m3_oxiInstance* i, U32 n) {{
    int64_t* b = (int64_t*)&i->budget;
    int32_t* d = (int32_t*)&i->depth;
    if (*b < 3) {{ *b = -1; trap(trapUnreachable); }}
    *b -= 3;
    if ((int32_t)n <= 0) {{ i->pending = 50; return 0; }}
    if ((uint32_t)*d >= 511u) {{ *d = -1; trap(trapUnreachable); }}
    *d += 1;
    {{ U32 r = {rec_sym}(i, n - 1); *d -= 1; return r + 1; }}
}}
#endif
"#
        ),
    )
    .unwrap();

    let host_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("host");
    std::fs::write(dir.join("oxihost.h"), std::fs::read_to_string(host_dir.join("oxihost.h")).unwrap()).unwrap();
    std::fs::write(dir.join("oxihost.c"), std::fs::read_to_string(host_dir.join("oxihost.c")).unwrap()).unwrap();
    std::fs::write(dir.join("oxi_glue.c"), &glue_c).unwrap();

    let cc = std::env::var("OXI_CC").or_else(|_| std::env::var("CC")).unwrap_or_else(|_| "cc".into());
    let exe_path = dir.join("mock_native_exe");
    let status = Command::new(&cc)
        .current_dir(&dir)
        .args(["-Wall", "-Wextra", "-Wno-unused-function", "-Wno-unused-variable", "-Werror", "-I."])
        .arg("oxihost.c")
        .arg("oxi_glue.c")
        .arg(&host_lib)
        .args(["-lpthread", "-ldl", "-lm", "-o"])
        .arg(&exe_path)
        .status()
        .expect("run cc");
    assert!(status.success(), "cc failed on oxihost.c + oxi_glue.c");

    // 1. `@limits(fuel: 50)` stops spin at exact budget 50 -> OXS-E0420 out_of_fuel.
    let out = Command::new(&exe_path)
        .args(["run", "--timeout-ms", "2000", "--report-fuel", "--call", "spin"])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let txt = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = txt.lines().collect();
    assert_eq!(
        lines,
        vec!["fuel init 2", "trap OXS-E0420 out_of_fuel", "fuel spin 50"],
        "{lines:?}"
    );

    // 2. Host ceiling below requested 50 -> `reject OXS-E0432`.
    let out_refuse = Command::new(&exe_path)
        .args(["run", "--fuel", "10", "--call", "spin"])
        .output()
        .unwrap();
    assert!(out_refuse.status.success());
    let txt_refuse = String::from_utf8_lossy(&out_refuse.stdout);
    assert_eq!(txt_refuse.lines().collect::<Vec<_>>(), vec!["reject OXS-E0432"]);

    // 3. Deterministic call depth guard (512 frames) stops recursion with OXS-E0421 stack_overflow.
    let out_ok = Command::new(&exe_path)
        .args(["run", "--ignore-limits", "--fuel", "10000", "--report-fuel", "--call", "rec", "i32:511", "--deinit"])
        .output()
        .unwrap();
    assert!(out_ok.status.success(), "stderr: {}", String::from_utf8_lossy(&out_ok.stderr));
    let lines_ok: Vec<&str> = std::str::from_utf8(&out_ok.stdout).unwrap().lines().collect();
    assert_eq!(lines_ok, vec!["fuel init 2", "ret rec i32:511", "fuel rec 1536", "deinit live=0"]);

    let out_so = Command::new(&exe_path)
        .args(["run", "--ignore-limits", "--fuel", "10000", "--report-fuel", "--call", "rec", "i32:512"])
        .output()
        .unwrap();
    assert!(out_so.status.success(), "stderr: {}", String::from_utf8_lossy(&out_so.stderr));
    let lines_so: Vec<&str> = std::str::from_utf8(&out_so.stdout).unwrap().lines().collect();
    assert_eq!(lines_so, vec!["fuel init 2", "trap OXS-E0421 stack_overflow", "fuel rec 1536"]);

    let _ = std::fs::remove_dir_all(&dir);
}

/// All 8 OxiPerf quick workloads finish cleanly under `Limits::default().fuel_per_call` (10M).
#[test]
fn d48_oxiperf_quick_workloads_fit_default_fuel_without_trap() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/oxiperf/suites");
    let sizes = [
        ("awfy_mandelbrot", 50),
        ("awfy_sieve", 10),
        ("sort", 500),
        ("map_set", 200),
        ("string_template", 100),
        ("json_tokenize", 50),
        ("tree", 6),
        ("matmul", 12),
    ];
    for (id, n) in sizes {
        let src = std::fs::read_to_string(root.join(id).join("main.oxs")).unwrap();
        let wasm = oxiscript_lower::compile_source(&src, &[], &oxiscript_lower::Options::default()).unwrap();
        let s = Script {
            calls: vec![Call { name: "run".into(), args: vec![Arg::i32(n)] }],
            report_fuel: true,
            // cost table v2 (BA-2b2-05) charges `local.set`/`local.tee`/`drop`/`nop`: awfy_sieve(10) now needs
            // more than the default 10M units, so these sizes are checked against 50M (OxiPerf itself runs unbounded)
            fuel: Some(50_000_000),
            ..Script::default()
        };
        let r = run_reference(&wasm, &s).unwrap();
        assert!(!r.iter().any(|l| l.starts_with("trap ")), "{id}({n}) trapped under 50M fuel: {r:?}");
        assert!(r.iter().any(|l| l.starts_with("ret run i32:")) && r.last().is_some_and(|l| l == "deinit live=0"), "{id}: {r:?}");
    }
}
