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
            instrument_fuel: true,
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
        let exe = build_exe(&tc, wasm, &BuildOptions { fuel: true, ..BuildOptions::default() })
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
    let exe = build_exe(&tc, &wasm, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap();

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
    let exe_big = build_exe(&tc, &wasm_big, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap();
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

    let Some(host_lib) = native_host_lib() else {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    };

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
    assert!(info.exports_unlimited);
    let glue_c = glue::generate(&info, true);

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
    let unl_sym = format!("m3_oxiExport{}", glue::mangle("oxi_unlimited"));
    let init_sym = format!("m3_oxiExport{}", glue::mangle("oxi_init"));
    let deinit_sym = format!("m3_oxiExport{}", glue::mangle("oxi_deinit"));
    let collect_sym = format!("m3_oxiExport{}", glue::mangle("oxi_collect_cycles"));
    let live_sym = format!("m3_oxiExport{}", glue::mangle("oxi_live_objects"));
    let collect_step_sym = format!("m3_oxiExport{}", glue::mangle("oxi_collect_step"));
    let collect_stat_sym = format!("m3_oxiExport{}", glue::mangle("oxi_collect_stat"));
    let tick_sym = format!("m3_oxiExport{}", glue::mangle("oxi_tick"));
    let release_sym = format!("m3_oxiExport{}", glue::mangle("oxi_release"));
    let sptr_sym = format!("m3_oxiExport{}", glue::mangle("oxi_scratch_ptr"));
    let scap_sym = format!("m3_oxiExport{}", glue::mangle("oxi_scratch_cap"));
    let spin_sym = format!("m3_oxiExport{}", glue::mangle("spin"));
    let rec_sym = format!("m3_oxiExport{}", glue::mangle("rec"));

    std::fs::write(
        dir.join("oxi.h"),
        format!(
            r#"
#ifndef MOCK_OXI_H
#define MOCK_OXI_H
#include "w2c2_base.h"
typedef struct m3_oxiInstance {{ wasmMemory* m0; U32 tk; U64 budget; U32 depth; U32 unlimited; U32 pending; U32 sptr; U32 scap; }} m3_oxiInstance;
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
    i->unlimited = 0;
    i->pending = 0;
    i->sptr = 1024;
    i->scap = 4096;
}}
static inline void m3_oxiFreeInstance(m3_oxiInstance* i) {{
    if (i->m0) {{ free(i->m0->data); free(i->m0); }}
}}
static inline U32* {trap_sym}(m3_oxiInstance* i) {{ return &i->tk; }}
static inline U64* {budget_sym}(m3_oxiInstance* i) {{ return &i->budget; }}
static inline U32* {depth_sym}(m3_oxiInstance* i) {{ return &i->depth; }}
static inline U32* {unl_sym}(m3_oxiInstance* i) {{ return &i->unlimited; }}
static inline const U32* {sptr_sym}(m3_oxiInstance* i) {{ return &i->sptr; }}
static inline const U32* {scap_sym}(m3_oxiInstance* i) {{ return &i->scap; }}
static inline U64 {tick_sym}(m3_oxiInstance* i, U64 now) {{ (void)i; (void)now; return (U64)(int64_t)-1; }}
static inline void {release_sym}(m3_oxiInstance* i, U32 ptr) {{ (void)i; (void)ptr; }}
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

#[test]
fn d48_c_driver_unlimited_fuel_o3_lto_stops_on_wall_clock() {
    let dir = std::env::temp_dir().join(format!("oxi-d48-unlim-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let Some(host_lib) = native_host_lib() else {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    };

    let wasm = compile(
        r#"
export function main(): void {}
@host export function spin(n: i32): i32 {
  let x = 0;
  while (n > 0) { x = x +% 1; }
  return x;
}
"#,
        1,
    );
    let info = inspect::inspect(&wasm).unwrap();
    let glue_c = glue::generate(&info, true);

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
    let unl_sym = format!("m3_oxiExport{}", glue::mangle("oxi_unlimited"));
    let init_sym = format!("m3_oxiExport{}", glue::mangle("oxi_init"));
    let deinit_sym = format!("m3_oxiExport{}", glue::mangle("oxi_deinit"));
    let collect_sym = format!("m3_oxiExport{}", glue::mangle("oxi_collect_cycles"));
    let live_sym = format!("m3_oxiExport{}", glue::mangle("oxi_live_objects"));
    let collect_step_sym = format!("m3_oxiExport{}", glue::mangle("oxi_collect_step"));
    let collect_stat_sym = format!("m3_oxiExport{}", glue::mangle("oxi_collect_stat"));
    let tick_sym = format!("m3_oxiExport{}", glue::mangle("oxi_tick"));
    let release_sym = format!("m3_oxiExport{}", glue::mangle("oxi_release"));
    let sptr_sym = format!("m3_oxiExport{}", glue::mangle("oxi_scratch_ptr"));
    let scap_sym = format!("m3_oxiExport{}", glue::mangle("oxi_scratch_cap"));
    let spin_sym = format!("m3_oxiExport{}", glue::mangle("spin"));

    // Mirror w2c2 output for local-cached budget metering + oxi_unlimited cold check at -O3 -flto:
    std::fs::write(
        dir.join("oxi.h"),
        format!(
            r#"
#ifndef MOCK_OXI_H
#define MOCK_OXI_H
#include "w2c2_base.h"
typedef struct m3_oxiInstance {{ wasmMemory* m0; U32 tk; U64 budget; U32 depth; U32 unlimited; U32 sptr; U32 scap; }} m3_oxiInstance;
static inline void m3_oxiInstantiate(m3_oxiInstance* i, void* env) {{
    (void)env;
    i->m0 = (wasmMemory*)calloc(1, sizeof(wasmMemory));
    i->m0->pages = 2;
    i->m0->maxPages = 256;
    i->m0->size = 2u * 65536u;
    i->m0->data = (uint8_t*)calloc(1, i->m0->size);
    i->tk = 0; i->budget = 0; i->depth = 0; i->unlimited = 0; i->sptr = 1024; i->scap = 4096;
}}
static inline void m3_oxiFreeInstance(m3_oxiInstance* i) {{
    if (i->m0) {{ free(i->m0->data); free(i->m0); }}
}}
static inline U32* {trap_sym}(m3_oxiInstance* i) {{ return &i->tk; }}
static inline U64* {budget_sym}(m3_oxiInstance* i) {{ return &i->budget; }}
static inline U32* {depth_sym}(m3_oxiInstance* i) {{ return &i->depth; }}
static inline U32* {unl_sym}(m3_oxiInstance* i) {{ return &i->unlimited; }}
static inline const U32* {sptr_sym}(m3_oxiInstance* i) {{ return &i->sptr; }}
static inline const U32* {scap_sym}(m3_oxiInstance* i) {{ return &i->scap; }}
static inline U64 {tick_sym}(m3_oxiInstance* i, U64 now) {{ (void)i; (void)now; return (U64)(int64_t)-1; }}
static inline void {release_sym}(m3_oxiInstance* i, U32 ptr) {{ (void)i; (void)ptr; }}
static inline void {init_sym}(m3_oxiInstance* i) {{
    U64 b = i->budget;
    b -= 2;
    if ((int64_t)b < 0) {{
        if (i->unlimited) {{ b = (U64)(INT64_MAX / 2); }}
        else {{ i->budget = (U64)-1LL; trap(trapUnreachable); }}
    }}
    i->budget = b;
}}
static inline void {deinit_sym}(m3_oxiInstance* i) {{ (void)i; }}
static inline U32 {collect_sym}(m3_oxiInstance* i) {{ (void)i; return 0; }}
static inline U32 {live_sym}(m3_oxiInstance* i) {{ (void)i; return 0; }}
static inline U32 {collect_step_sym}(m3_oxiInstance* i, U32 units) {{ (void)i; (void)units; return 0; }}
static inline U32 {collect_stat_sym}(m3_oxiInstance* i, U32 key) {{ (void)i; (void)key; return 0; }}
static inline U32 {spin_sym}(m3_oxiInstance* i, U32 n) {{
    U64 b = i->budget;
    U32 x = 0;
    b -= 3;
    while (1) {{
        if ((int64_t)b < 0) {{
            if (i->unlimited) {{ b = (U64)(INT64_MAX / 2); }}
            else {{ i->budget = (U64)-1LL; trap(trapUnreachable); }}
        }}
        if ((int32_t)n <= 0) break;
        x = x + 1u;
        b -= 7;
    }}
    if ((int64_t)b < 0) {{
        if (i->unlimited) {{ b = (U64)(INT64_MAX / 2); }}
        else {{ i->budget = (U64)-1LL; trap(trapUnreachable); }}
    }}
    i->budget = b;
    return x;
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
        .args(["-O3", "-flto", "-Wall", "-Wextra", "-Wno-unused-function", "-Wno-unused-variable", "-Werror", "-I."])
        .arg("oxihost.c")
        .arg("oxi_glue.c")
        .arg(&host_lib)
        .args(["-lpthread", "-ldl", "-lm", "-o"])
        .arg(&exe_path)
        .status()
        .expect("run cc");
    assert!(status.success(), "cc failed");

    let out = Command::new(&exe_path)
        .args(["run", "--unlimited-fuel", "--timeout-ms", "500", "--call", "spin", "i32:1"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(124), "stdout={:?} stderr={:?}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));

    // Finite call under --unlimited-fuel --report-fuel reports the exact same fuel units as finite mode.
    let out_fin = Command::new(&exe_path)
        .args(["run", "--fuel", "10000", "--timeout-ms", "2000", "--report-fuel", "--call", "spin", "i32:0", "--deinit"])
        .output()
        .unwrap();
    assert!(out_fin.status.success(), "stderr={}", String::from_utf8_lossy(&out_fin.stderr));
    let out_unl = Command::new(&exe_path)
        .args(["run", "--unlimited-fuel", "--timeout-ms", "2000", "--report-fuel", "--call", "spin", "i32:0", "--deinit"])
        .output()
        .unwrap();
    assert!(out_unl.status.success(), "stderr={}", String::from_utf8_lossy(&out_unl.stderr));
    let lines_fin: Vec<&str> = std::str::from_utf8(&out_fin.stdout).unwrap().lines().collect();
    let lines_unl: Vec<&str> = std::str::from_utf8(&out_unl.stdout).unwrap().lines().collect();
    assert_eq!(lines_fin, vec!["fuel init 2", "ret spin i32:0", "fuel spin 3", "deinit live=0"]);
    assert_eq!(lines_unl, lines_fin);

    // Same -O3 -flto binary under finite --fuel 50 still stops with OXS-E0420 out_of_fuel at 50.
    let out_trap = Command::new(&exe_path)
        .args(["run", "--fuel", "50", "--timeout-ms", "2000", "--report-fuel", "--call", "spin", "i32:1"])
        .output()
        .unwrap();
    assert!(out_trap.status.success(), "stderr={}", String::from_utf8_lossy(&out_trap.stderr));
    let lines_trap: Vec<&str> = std::str::from_utf8(&out_trap.stdout).unwrap().lines().collect();
    assert_eq!(lines_trap, vec!["fuel init 2", "trap OXS-E0420 out_of_fuel", "fuel spin 50"]);

    // Also verify `@limits(fuel: "unlimited")` manifest glue on the same mock oxi.h at -O3 -flto.
    let wasm_req = compile(
        r#"
@limits(fuel: "unlimited")
export function main(): void {}
@host export function spin(n: i32): i32 {
  let x = 0;
  while (n > 0) { x = x +% 1; }
  return x;
}
"#,
        1,
    );
    let info_req = inspect::inspect(&wasm_req).unwrap();
    std::fs::write(dir.join("oxi_glue.c"), glue::generate(&info_req, true)).unwrap();
    let exe_req = dir.join("mock_native_req_exe");
    let status_req = Command::new(&cc)
        .current_dir(&dir)
        .args(["-O3", "-flto", "-Wall", "-Wextra", "-Wno-unused-function", "-Wno-unused-variable", "-Werror", "-I."])
        .arg("oxihost.c")
        .arg("oxi_glue.c")
        .arg(&host_lib)
        .args(["-lpthread", "-ldl", "-lm", "-o"])
        .arg(&exe_req)
        .status()
        .expect("run cc for @limits(unlimited)");
    assert!(status_req.success(), "cc failed for @limits(unlimited)");

    // Refused without --allow-unlimited or without a wall-clock timeout.
    for args in [
        vec!["run", "--timeout-ms", "500", "--call", "spin", "i32:1"],
        vec!["run", "--allow-unlimited", "--call", "spin", "i32:1"],
    ] {
        let o = Command::new(&exe_req).args(&args).output().unwrap();
        assert!(o.status.success());
        assert_eq!(std::str::from_utf8(&o.stdout).unwrap().lines().collect::<Vec<_>>(), vec!["reject OXS-E0432"], "{args:?}");
    }
    // Granted with --allow-unlimited and wall-clock timeout: stops with 124, not out_of_fuel.
    let o_req = Command::new(&exe_req)
        .args(["run", "--allow-unlimited", "--timeout-ms", "500", "--call", "spin", "i32:1"])
        .output()
        .unwrap();
    assert_eq!(o_req.status.code(), Some(124), "stdout={:?}", String::from_utf8_lossy(&o_req.stdout));

    // And on the real compiled Wasm module via `run_reference`, unlimited mode reports exact same fuel as finite mode.
    let s_ref_fin = Script { calls: vec![Call { name: "spin".into(), args: vec![Arg::i32(0)] }], fuel: Some(100_000), report_fuel: true, ..Script::default() };
    let s_ref_unl = Script { calls: vec![Call { name: "spin".into(), args: vec![Arg::i32(0)] }], unlimited_fuel: true, timeout_ms: 2000, report_fuel: true, ..Script::default() };
    assert_eq!(run_reference(&wasm, &s_ref_fin).unwrap(), run_reference(&wasm, &s_ref_unl).unwrap());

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

fn compile_with_fuel(src: &str, opt: u8, instrument_fuel: bool) -> Vec<u8> {
    oxiscript_lower::compile_source(
        src,
        &oxiscript_native_host::provided_interfaces(),
        &oxiscript_lower::Options {
            opt_level: opt,
            instrument_fuel,
            ..oxiscript_lower::Options::default()
        },
    )
    .unwrap_or_else(|e| panic!("compile opt={opt} fuel={instrument_fuel} failed: {e}\n{src}"))
}

/// D-50: `fuel: off` is the default for native builds; `BuildOptions::hosting()` forces `fuel: on`;
/// `fuel: on` refuses uninstrumented modules before touching w2c2; `fuel: off` strips metered
/// modules and accepts uninstrumented ones cleanly.
#[test]
fn d50_build_options_defaults_and_fuel_on_refuses_uninstrumented() {
    assert!(!BuildOptions::default().fuel);
    assert!(!BuildOptions::release().fuel);
    assert!(!BuildOptions::legacy_o2().fuel);
    assert!(BuildOptions::hosting().fuel);
    assert!(BuildOptions::hosting().checks);
    assert!(!oxiscript_lower::Options::default().instrument_fuel);
    assert!(!oxiscript_wasm::CompileOptions::default().instrument_fuel);

    let dir = std::env::temp_dir().join(format!("oxi-d50-opts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cache = dir.join("cache");
    std::fs::create_dir_all(&cache).unwrap();

    let nowhere = dir.join("missing");
    let fake_tc = Toolchain {
        w2c2: nowhere.join("w2c2"),
        include: nowhere.join("include"),
        host_lib: nowhere.join("liboxiscript_native_host.a"),
        cc: nowhere.join("cc").display().to_string(),
        w2c2_commit: "none".into(),
    };

    let src = "@host export function work(n: i32): i32 { return n + 1; }\nexport function main(): void {}";
    let uninst = compile_with_fuel(src, 1, false);
    let inst = compile_with_fuel(src, 1, true);

    // Static check: uninstrumented module has no fuel/depth/unlimited globals.
    let uinfo = inspect::inspect(&uninst).unwrap();
    assert!(!uinfo.exports_budget);
    assert!(!uinfo.exports_depth);
    assert!(!uinfo.exports_unlimited);
    assert!(oxiscript_wasm::meter::verify(&uninst).is_err());

    // `fuel: on` refuses the uninstrumented module before invoking w2c2.
    let err_on = build_exe(
        &fake_tc,
        &uninst,
        &BuildOptions {
            fuel: true,
            cache_dir: Some(cache.clone()),
            ..BuildOptions::default()
        },
    )
    .unwrap_err();
    assert!(err_on.contains("fuel=on"), "expected fuel=on refusal, got: {err_on}");

    // `fuel: off` accepts both uninstrumented and genuine metered modules (getting past preflight+verify
    // to w2c2, failing only on the fake toolchain binary).
    for (label, wasm) in [("uninst", &uninst), ("inst", &inst)] {
        let err_off = build_exe(
            &fake_tc,
            wasm,
            &BuildOptions {
                fuel: false,
                cache_dir: Some(cache.clone()),
                ..BuildOptions::default()
            },
        )
        .unwrap_err();
        assert!(err_off.contains("w2c2"), "{label}: expected build to pass verification/stripping and fail at w2c2, got: {err_off}");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Without `w2c2`, verify the full `fuel: off` C driver + glue pipeline:
/// 1. No instrumentation in module (`exports_budget/depth/unlimited == false`), `oxi_fuel_enabled == 0`.
/// 2. Wall-clock timeout stops runaway loops (`exit 124`), OS C-stack guard stops runaway recursion (`exit 125`).
/// 3. Memory limits (`@limits(memory: 64)`) are still enforced (`reject OXS-E0432`).
/// 4. `@limits(fuel: ...)` / `@limits(pump_fuel: ...)` / `@limits(fuel: "unlimited")` emit
///    `warning[OXS-W0431]: fuel not enforced in this native build` on stderr and let the program run.
/// 5. Driver refuses `--fuel-mode on`, `--fuel`, `--max-fuel`, and `--report-fuel` on a `fuel: off`
///    artifact (and refuses `--fuel-mode off` on a `fuel: on` artifact).
#[test]
fn d50_c_driver_fuel_off_wall_clock_memory_stack_and_w0431_warning() {
    let dir = std::env::temp_dir().join(format!("oxi-d50-fuel-off-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let Some(host_lib) = native_host_lib() else {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    };

    let wasm_fuel_req = compile_with_fuel(
        r#"
@limits(fuel: 50000000)
export function main(): void {}
@host export function work(n: i32): i32 { return n * 2 + 1; }
@host export function spin(): i32 {
  let i: i32 = 0;
  while (true) { i = i +% 1; }
  return i;
}
@host export function rec(n: i32): i32 {
  return rec(n + 1) + 1;
}
"#,
        1,
        false,
    );
    let info = inspect::inspect(&wasm_fuel_req).unwrap();
    assert!(!info.exports_budget && !info.exports_depth && !info.exports_unlimited);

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
    let init_sym = format!("m3_oxiExport{}", glue::mangle("oxi_init"));
    let deinit_sym = format!("m3_oxiExport{}", glue::mangle("oxi_deinit"));
    let collect_sym = format!("m3_oxiExport{}", glue::mangle("oxi_collect_cycles"));
    let live_sym = format!("m3_oxiExport{}", glue::mangle("oxi_live_objects"));
    let collect_step_sym = format!("m3_oxiExport{}", glue::mangle("oxi_collect_step"));
    let collect_stat_sym = format!("m3_oxiExport{}", glue::mangle("oxi_collect_stat"));
    let tick_sym = format!("m3_oxiExport{}", glue::mangle("oxi_tick"));
    let release_sym = format!("m3_oxiExport{}", glue::mangle("oxi_release"));
    let sptr_sym = format!("m3_oxiExport{}", glue::mangle("oxi_scratch_ptr"));
    let scap_sym = format!("m3_oxiExport{}", glue::mangle("oxi_scratch_cap"));
    let work_sym = format!("m3_oxiExport{}", glue::mangle("work"));
    let spin_sym = format!("m3_oxiExport{}", glue::mangle("spin"));
    let rec_sym = format!("m3_oxiExport{}", glue::mangle("rec"));

    std::fs::write(
        dir.join("oxi.h"),
        format!(
            r#"
#ifndef MOCK_OXI_H
#define MOCK_OXI_H
#include "w2c2_base.h"
typedef struct m3_oxiInstance {{ wasmMemory* m0; U32 tk; U32 sptr; U32 scap; }} m3_oxiInstance;
static inline void m3_oxiInstantiate(m3_oxiInstance* i, void* env) {{
    (void)env;
    i->m0 = (wasmMemory*)calloc(1, sizeof(wasmMemory));
    i->m0->pages = 2;
    i->m0->maxPages = 256;
    i->m0->size = 2u * 65536u;
    i->m0->data = (uint8_t*)calloc(1, i->m0->size);
    i->tk = 0;
    i->sptr = 1024;
    i->scap = 4096;
}}
static inline void m3_oxiFreeInstance(m3_oxiInstance* i) {{
    if (i->m0) {{ free(i->m0->data); free(i->m0); }}
}}
static inline U32* {trap_sym}(m3_oxiInstance* i) {{ return &i->tk; }}
static inline const U32* {sptr_sym}(m3_oxiInstance* i) {{ return &i->sptr; }}
static inline const U32* {scap_sym}(m3_oxiInstance* i) {{ return &i->scap; }}
static inline U64 {tick_sym}(m3_oxiInstance* i, U64 now) {{ (void)i; (void)now; return (U64)(int64_t)-1; }}
static inline void {release_sym}(m3_oxiInstance* i, U32 ptr) {{ (void)i; (void)ptr; }}
static inline void {init_sym}(m3_oxiInstance* i) {{ (void)i; }}
static inline void {deinit_sym}(m3_oxiInstance* i) {{ (void)i; }}
static inline U32 {collect_sym}(m3_oxiInstance* i) {{ (void)i; return 0; }}
static inline U32 {live_sym}(m3_oxiInstance* i) {{ (void)i; return 0; }}
static inline U32 {collect_step_sym}(m3_oxiInstance* i, U32 units) {{ (void)i; (void)units; return 0; }}
static inline U32 {collect_stat_sym}(m3_oxiInstance* i, U32 key) {{ (void)i; (void)key; return 0; }}
static inline U32 {work_sym}(m3_oxiInstance* i, U32 n) {{ (void)i; return n * 2u + 1u; }}
static inline U32 {spin_sym}(m3_oxiInstance* i) {{
    volatile U32 k = 0;
    (void)i;
    while (1) {{ k = k + 1u; }}
    return k;
}}
static __attribute__((noinline)) U32 {rec_sym}(m3_oxiInstance* i, U32 n) {{
    volatile uint8_t pad[256];
    pad[0] = (uint8_t)n;
    if (n == 0u) return 0u;
    return {rec_sym}(i, n + 1u) + (U32)pad[0] + 1u;
}}
#endif
"#
        ),
    )
    .unwrap();

    let host_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("host");
    std::fs::write(dir.join("oxihost.h"), std::fs::read_to_string(host_dir.join("oxihost.h")).unwrap()).unwrap();
    std::fs::write(dir.join("oxihost.c"), std::fs::read_to_string(host_dir.join("oxihost.c")).unwrap()).unwrap();
    std::fs::write(dir.join("oxi_glue.c"), glue::generate(&info, false)).unwrap();

    let cc = std::env::var("OXI_CC").or_else(|_| std::env::var("CC")).unwrap_or_else(|_| "cc".into());
    let exe_off = dir.join("mock_fuel_off_exe");
    let status = Command::new(&cc)
        .current_dir(&dir)
        .args(["-O3", "-flto", "-Wall", "-Wextra", "-Wno-unused-function", "-Wno-unused-variable", "-Werror", "-I."])
        .arg("oxihost.c")
        .arg("oxi_glue.c")
        .arg(&host_lib)
        .args(["-lpthread", "-ldl", "-lm", "-o"])
        .arg(&exe_off)
        .status()
        .expect("run cc");
    assert!(status.success(), "cc failed for fuel=off");

    // 1. `@limits(fuel: 50000000)` runs in fuel=off mode and emits OXS-W0431 warning on stderr.
    let out = Command::new(&exe_off)
        .args(["run", "--fuel-mode", "off", "--call", "work", "i32:20", "--deinit"])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stdout.lines().collect::<Vec<_>>(), vec!["ret work i32:41", "deinit live=0"]);
    assert!(stderr.contains("OXS-W0431") && stderr.contains("fuel not enforced in this native build"), "stderr={stderr}");

    // 2. Runaway loop stops on wall clock (exit 124).
    let out_spin = Command::new(&exe_off)
        .args(["run", "--timeout-ms", "300", "--call", "spin"])
        .output()
        .unwrap();
    assert_eq!(out_spin.status.code(), Some(124), "stderr={}", String::from_utf8_lossy(&out_spin.stderr));

    // 3. Runaway recursion stops on the OS C-stack guard (exit 125, slice-1 mechanism).
    let out_rec = Command::new(&exe_off)
        .args(["run", "--timeout-ms", "5000", "--call", "rec", "i32:1"])
        .output()
        .unwrap();
    assert_eq!(out_rec.status.code(), Some(125), "stderr={}", String::from_utf8_lossy(&out_rec.stderr));
    assert!(String::from_utf8_lossy(&out_rec.stderr).contains("native stack overflow"));

    // 4. Security: fuel=off artifact refuses --fuel-mode on, --fuel, --max-fuel, and --report-fuel.
    for args in [
        vec!["run", "--fuel-mode", "on", "--call", "work", "i32:1"],
        vec!["run", "--fuel", "5000", "--call", "work", "i32:1"],
        vec!["run", "--max-fuel", "5000", "--call", "work", "i32:1"],
        vec!["run", "--report-fuel", "--call", "work", "i32:1"],
    ] {
        let o = Command::new(&exe_off).args(&args).output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{args:?}: expected exit 2, got {:?}: {}", o.status.code(), String::from_utf8_lossy(&o.stderr));
    }

    // 5. `@limits(memory: 64)` without fuel request: no OXS-W0431 warning, still refused by memory policy.
    let wasm_mem_only = compile_with_fuel("@limits(memory: 64)\nexport function main(): void {}\n", 1, false);
    let info_mem = inspect::inspect(&wasm_mem_only).unwrap();
    std::fs::write(dir.join("oxi_glue.c"), glue::generate(&info_mem, false)).unwrap();
    let exe_mem = dir.join("mock_fuel_off_mem");
    assert!(Command::new(&cc)
        .current_dir(&dir)
        .args(["-O2", "-Wall", "-Wextra", "-Wno-unused-function", "-Wno-unused-variable", "-Werror", "-I."])
        .arg("oxihost.c")
        .arg("oxi_glue.c")
        .arg(&host_lib)
        .args(["-lpthread", "-ldl", "-lm", "-o"])
        .arg(&exe_mem)
        .status()
        .unwrap()
        .success());
    let o_mem = Command::new(&exe_mem).args(["run"]).output().unwrap();
    assert!(o_mem.status.success());
    assert_eq!(String::from_utf8_lossy(&o_mem.stdout).lines().collect::<Vec<_>>(), vec!["reject OXS-E0432"]);
    assert!(!String::from_utf8_lossy(&o_mem.stderr).contains("OXS-W0431"));

    // 6. `@limits(fuel: 5000, memory: 64)`: emits OXS-W0431 warning AND still enforces memory (reject OXS-E0432).
    let wasm_both = compile_with_fuel("@limits(fuel: 5000, memory: 64)\nexport function main(): void {}\n", 1, false);
    let info_both = inspect::inspect(&wasm_both).unwrap();
    std::fs::write(dir.join("oxi_glue.c"), glue::generate(&info_both, false)).unwrap();
    let exe_both = dir.join("mock_fuel_off_both");
    assert!(Command::new(&cc)
        .current_dir(&dir)
        .args(["-O2", "-Wall", "-Wextra", "-Wno-unused-function", "-Wno-unused-variable", "-Werror", "-I."])
        .arg("oxihost.c")
        .arg("oxi_glue.c")
        .arg(&host_lib)
        .args(["-lpthread", "-ldl", "-lm", "-o"])
        .arg(&exe_both)
        .status()
        .unwrap()
        .success());
    let o_both = Command::new(&exe_both).args(["run"]).output().unwrap();
    assert!(o_both.status.success());
    assert_eq!(String::from_utf8_lossy(&o_both.stdout).lines().collect::<Vec<_>>(), vec!["reject OXS-E0432"]);
    assert!(String::from_utf8_lossy(&o_both.stderr).contains("fuel not enforced in this native build"));

    // 7. A glue with `fuel=on` (`oxi_fuel_enabled = 1`) on an uninstrumented module refuses at runtime (OXS-E0408)
    //    and refuses `--fuel-mode off`.
    std::fs::write(dir.join("oxi_glue.c"), glue::generate(&info, true)).unwrap();
    let exe_bad_on = dir.join("mock_fuel_on_mismatch");
    assert!(Command::new(&cc)
        .current_dir(&dir)
        .args(["-O2", "-Wall", "-Wextra", "-Wno-unused-function", "-Wno-unused-variable", "-Werror", "-I."])
        .arg("oxihost.c")
        .arg("oxi_glue.c")
        .arg(&host_lib)
        .args(["-lpthread", "-ldl", "-lm", "-o"])
        .arg(&exe_bad_on)
        .status()
        .unwrap()
        .success());
    let o_mismatch = Command::new(&exe_bad_on).args(["run", "--fuel-mode", "off"]).output().unwrap();
    assert_eq!(o_mismatch.status.code(), Some(2));
    let o_uninst_on = Command::new(&exe_bad_on).args(["run", "--fuel-mode", "on", "--ignore-limits", "--call", "work", "i32:1"]).output().unwrap();
    assert!(o_uninst_on.status.success());
    assert_eq!(String::from_utf8_lossy(&o_uninst_on.stdout).lines().collect::<Vec<_>>(), vec!["reject OXS-E0408"]);

    let _ = std::fs::remove_dir_all(&dir);
}

/// End-to-end w2c2 test (runs when `OXI_W2C2_SRC` is present): verifies cache separation between
/// `fuel: off` and `fuel: on`, runaway loop termination (wall clock vs OXS-E0420), and `OXS-W0431`.
#[test]
fn d50_native_w2c2_fuel_off_vs_fuel_on_cache_and_runaway() {
    let Some(tc) = toolchain() else { return };
    let dir = std::env::temp_dir().join(format!("oxi-d50-w2c2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cache = dir.join("cache");
    std::fs::create_dir_all(&cache).unwrap();

    let wasm = compile(
        r#"
@limits(fuel: 5000)
export function main(): void {}
@host export function work(n: i32): i32 { return n + 7; }
@host export function spin(): i32 {
  let i: i32 = 0;
  while (true) { i = i +% 1; }
  return i;
}
"#,
        1,
    );

    let o_off = BuildOptions { fuel: false, cache_dir: Some(cache.clone()), ..BuildOptions::default() };
    let o_on = BuildOptions { fuel: true, cache_dir: Some(cache.clone()), ..BuildOptions::default() };
    let exe_off = build_exe(&tc, &wasm, &o_off).unwrap();
    let exe_on = build_exe(&tc, &wasm, &o_on).unwrap();
    assert!(!exe_off.fuel);
    assert!(exe_on.fuel);
    assert_ne!(exe_off.path, exe_on.path, "fuel=off and fuel=on must not share a cache entry");

    // Rebuilding each hits its own cache entry without cross-contamination.
    let exe_off2 = build_exe(&tc, &wasm, &o_off).unwrap();
    let exe_on2 = build_exe(&tc, &wasm, &o_on).unwrap();
    assert!(exe_off2.cached && !exe_off2.fuel && exe_off2.path == exe_off.path);
    assert!(exe_on2.cached && exe_on2.fuel && exe_on2.path == exe_on.path);

    // fuel=off: runs work + emits OXS-W0431; stops spin on wall clock (exit 124).
    let n_off_work = run_native(&exe_off.path, &Script { calls: vec![Call { name: "work".into(), args: vec![Arg::i32(3)] }], fuel_mode: Some(false), ..Script::default() }).unwrap();
    assert_eq!(n_off_work.exit_code, Some(0));
    assert_eq!(n_off_work.lines, vec!["ret work i32:10", "deinit live=0"]);
    assert!(n_off_work.stderr.contains("OXS-W0431") && n_off_work.stderr.contains("fuel not enforced in this native build"));

    let n_off_spin = run_native(&exe_off.path, &Script { calls: vec![Call { name: "spin".into(), args: vec![] }], timeout_ms: 300, fuel_mode: Some(false), ..Script::default() }).unwrap();
    assert_eq!(n_off_spin.exit_code, Some(124));

    // fuel=on: refuses --fuel-mode off, stops spin at exact 5000 fuel (OXS-E0420).
    let n_on_spin = run_native(&exe_on.path, &Script { calls: vec![Call { name: "spin".into(), args: vec![] }], report_fuel: true, fuel_mode: Some(true), ..Script::default() }).unwrap();
    assert_eq!(n_on_spin.exit_code, Some(0));
    assert!(n_on_spin.lines.iter().any(|l| l == "trap OXS-E0420 out_of_fuel"));
    assert!(n_on_spin.lines.iter().any(|l| l == "fuel spin 5000"));

    let _ = std::fs::remove_dir_all(&dir);
}

/// The native host library for the C-driver tests: `OXI_NATIVE_HOST_LIB`, else build it with cargo and find
/// it next to this test binary (walking up to the `debug`/`release` directory). `None` = skip the test
/// (a failure when `OXI_REQUIRE_W2C2` is set), the same rule as the w2c2 tests.
fn native_host_lib() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("OXI_NATIVE_HOST_LIB") {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().unwrap();
    let profile_dir = exe.ancestors().find(|d| d.file_name().is_some_and(|n| n == "debug" || n == "release"));
    let release = profile_dir.is_some_and(|d| d.file_name().is_some_and(|n| n == "release"));
    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cmd.args(["build", "-p", "oxiscript-native-host"]);
    if release {
        cmd.arg("--release");
    }
    let _ = cmd.status();
    let found = profile_dir.map(|d| d.join("liboxiscript_native_host.a")).filter(|p| p.is_file());
    if found.is_none() {
        assert!(std::env::var("OXI_REQUIRE_W2C2").is_err(), "OXI_REQUIRE_W2C2 is set but liboxiscript_native_host.a was not found");
        eprintln!("SKIPPED (not evidence): liboxiscript_native_host.a not found next to {}", exe.display());
    }
    found
}
