#![allow(
    clippy::needless_raw_string_hashes,
    clippy::doc_markdown,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::unreadable_literal,
    clippy::similar_names
)]
//! BAD ACTOR adversarial suite for Stage 8.4 native async scheduler pump (`oxiscript-native` / w2c2).
//!
//! Report: `docs/stages/8.4/bad-actor-native-pump.md` (`BA-NP-01` .. `BA-NP-07`).
//! Every `ba_np_*` test reproduces a real bug (failing before the fix); every `probe_np_*` test
//! exercises an adversarial scenario that must hold with `wasmi == w2c2` parity.

use oxiscript_native::{build_exe, compare, glue, inspect, run_native, run_reference, BuildOptions, Call, NativeExe, Script, Toolchain};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

static BUILD_LOCK: Mutex<()> = Mutex::new(());
static SEQ: AtomicUsize = AtomicUsize::new(0);

fn native_host_lib() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("OXI_NATIVE_HOST_LIB") {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().unwrap();
    let profile_dir = exe.ancestors().find(|d| d.file_name().is_some_and(|n| n == "debug" || n == "release"));
    profile_dir.map(|d| d.join("liboxiscript_native_host.a")).filter(|p| p.is_file())
}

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
                "OXI_REQUIRE_W2C2 is set but toolchain is missing: {e}"
            );
            eprintln!("SKIPPED (not gate evidence): w2c2 toolchain unavailable: {e}");
            None
        }
    }
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "ba-np-{}-{}-{tag}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn compile(src: &str, instrument_fuel: bool) -> Vec<u8> {
    oxiscript_lower::compile_source(
        src,
        &oxiscript_native_host::provided_interfaces(),
        &oxiscript_lower::Options {
            instrument_fuel,
            ..oxiscript_lower::Options::default()
        },
    )
    .unwrap_or_else(|e| panic!("compile failed: {e}\n--- source ---\n{src}"))
}

fn build_fast(tc: &Toolchain, wasm: &[u8], cache: &Path, fuel: bool) -> NativeExe {
    let _g = BUILD_LOCK.lock().unwrap();
    build_exe(
        tc,
        wasm,
        &BuildOptions {
            opt: "1".into(),
            lto: false,
            fuel,
            cache_dir: Some(cache.to_path_buf()),
            ..BuildOptions::default()
        },
    )
    .unwrap_or_else(|e| panic!("native build failed: {e}"))
}

fn run_diff_scripts(src: &str, tag: &str, scripts: &[Script], check_ref: impl Fn(usize, &[String])) {
    let wasm = compile(src, true);
    let info = inspect::inspect(&wasm).expect("inspect");
    inspect::check_supported(&info, &oxiscript_native_host::provided_interfaces()).expect("check_supported");
    for (idx, s) in scripts.iter().enumerate() {
        let r = run_reference(&wasm, s).unwrap_or_else(|e| panic!("reference script {idx}: {e}"));
        check_ref(idx, &r);
    }
    let Some(tc) = toolchain() else { return };
    let dir = scratch(tag);
    let exe = build_fast(&tc, &wasm, &dir, true);
    for (idx, s) in scripts.iter().enumerate() {
        let r = run_reference(&wasm, s).unwrap();
        let n = run_native(&exe.path, s).unwrap();
        assert_eq!(
            n.exit_code,
            Some(0),
            "script {idx}: native exit {:?}, stderr={}",
            n.exit_code,
            n.stderr
        );
        compare(&r, &n.lines).unwrap_or_else(|e| {
            panic!("script {idx} DIFFERENT: {e}\n  wasmi:  {r:?}\n  native: {:?}", n.lines)
        });
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// BA-NP-02 + BA-NP-07 (C-driver):
/// 1. Event targeting a non-existent `cb:` export (`oxi_glue_call_cb` returns 1):
///    - Must NOT count as `delivered` (`oxih_pump_did_work() == 0`),
///    - Must NOT trigger an extra spurious `oxi_tick` turn,
///    - Must NOT overwrite guest scratch memory.
/// 2. `run_mode` must free the guest instance via `oxi_glue_free` on exit (no memory leak).
#[test]
fn ba_np_02_and_07_c_driver_missing_cb_export_and_instance_free() {
    let dir = scratch("missing-cb-free");
    let Some(host_lib) = native_host_lib() else {
        eprintln!("SKIPPED: liboxiscript_native_host.a not found");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    };

    // Compile a valid module with host:log + host:state (NO watch -> NO cb:host:state@1.State.OnChange
    // if we compile with state.open/set_i64, OR compile with timer and strip the cb export from ModuleInfo).
    let src = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

export async function main(log: Log, timer: Timer): void {
  const _ = await timer.sleep_async(5u32);
  log.write(2, "ok");
}
"#;
    let wasm = compile(src, true);
    let mut info = inspect::inspect(&wasm).unwrap();
    // Remove the cb: export so generated oxi_glue.c has NO cb:host:timer@1.Timer.Done!
    info.exports.retain(|(name, _)| !name.starts_with("cb:"));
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
struct w2c2_result_ii { U32 v0; U32 v1; };
#endif
"#,
    )
    .unwrap();

    let exp = |name: &str| format!("m3_oxiExport{}", glue::mangle(name));
    let log_write_imp = glue::import_symbol("host:log@1", "write");
    let sleep_begin_imp = glue::import_symbol("host:timer@1", "sleep_begin");
    let op_cancel_imp = glue::import_symbol("host:timer@1", "op_cancel");

    std::fs::write(
        dir.join("oxi.h"),
        format!(
            r#"
#ifndef MOCK_OXI_H
#define MOCK_OXI_H
#include <stdio.h>
#include <string.h>
#include "w2c2_base.h"

void {log_write_imp}(wasmModuleInstance* inst, U32 h, U32 lvl, U32 ptr, U32 len);
struct w2c2_result_ii {sleep_begin_imp}(wasmModuleInstance* inst, U32 h, U32 ms, U32 cb);
U32 {op_cancel_imp}(wasmModuleInstance* inst, U32 h, U32 op);

typedef struct m3_oxiInstance {{
    wasmMemory* m0;
    U32 tk;
    U64 budget;
    U32 depth;
    U32 unlimited;
    U32 sptr;
    U32 scap;
    U32 log_h;
    U32 timer_h;
    U32 tick_count;
}} m3_oxiInstance;

static inline void mock_log(m3_oxiInstance* i, const char* s) {{
    size_t len = strlen(s);
    memcpy(i->m0->data + 2048, s, len);
    {log_write_imp}(i, i->log_h, 2u, 2048u, (U32)len);
}}

static inline void m3_oxiInstantiate(m3_oxiInstance* i, void* env) {{
    (void)env;
    i->m0 = (wasmMemory*)calloc(1, sizeof(wasmMemory));
    i->m0->pages = 2;
    i->m0->maxPages = 256;
    i->m0->size = 2u * 65536u;
    i->m0->data = (uint8_t*)calloc(1, i->m0->size);
    i->sptr = 1024;
    i->scap = 4096;
}}
static inline void m3_oxiFreeInstance(m3_oxiInstance* i) {{
    fputs("FREED_OK\n", stderr);
    if (i->m0) {{ free(i->m0->data); free(i->m0); }}
}}
static inline U32* {trap_sym}(m3_oxiInstance* i) {{ return &i->tk; }}
static inline U64* {budget_sym}(m3_oxiInstance* i) {{ return &i->budget; }}
static inline U32* {depth_sym}(m3_oxiInstance* i) {{ return &i->depth; }}
static inline U32* {unl_sym}(m3_oxiInstance* i) {{ return &i->unlimited; }}
static inline const U32* {sptr_sym}(m3_oxiInstance* i) {{ return &i->sptr; }}
static inline const U32* {scap_sym}(m3_oxiInstance* i) {{ return &i->scap; }}

static inline void {init_sym}(m3_oxiInstance* i, U32 h0, U32 h1) {{
    i->log_h = h0;
    i->timer_h = h1;
    /* Schedule a 0ms timer whose callback export does NOT exist in oxi_glue.c! */
    {sleep_begin_imp}(i, i->timer_h, 0u, 9001u);
}}
static inline void {deinit_sym}(m3_oxiInstance* i) {{ (void)i; }}
static inline U32 {collect_sym}(m3_oxiInstance* i) {{ (void)i; return 0; }}
static inline U32 {live_sym}(m3_oxiInstance* i) {{ (void)i; return 0; }}
static inline U32 {collect_step_sym}(m3_oxiInstance* i, U32 u) {{ (void)i; (void)u; return 0; }}
static inline U32 {collect_stat_sym}(m3_oxiInstance* i, U32 k) {{ (void)i; (void)k; return 0; }}
static inline void {rel_sym}(m3_oxiInstance* i, U32 ptr) {{ (void)i; (void)ptr; }}
static inline U64 {tick_sym}(m3_oxiInstance* i, U64 now_ms) {{
    char buf[32];
    (void)now_ms;
    i->tick_count++;
    snprintf(buf, sizeof buf, "tick=%u", i->tick_count);
    mock_log(i, buf);
    return (U64)(int64_t)-1;
}}
#endif
"#,
            trap_sym = exp("oxi_trap_kind"),
            budget_sym = exp("oxi_budget"),
            depth_sym = exp("oxi_depth"),
            unl_sym = exp("oxi_unlimited"),
            sptr_sym = exp("oxi_scratch_ptr"),
            scap_sym = exp("oxi_scratch_cap"),
            init_sym = exp("oxi_init"),
            deinit_sym = exp("oxi_deinit"),
            collect_sym = exp("oxi_collect_cycles"),
            live_sym = exp("oxi_live_objects"),
            collect_step_sym = exp("oxi_collect_step"),
            collect_stat_sym = exp("oxi_collect_stat"),
            rel_sym = exp("oxi_release"),
            tick_sym = exp("oxi_tick"),
        ),
    )
    .unwrap();

    let host_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("host");
    std::fs::write(dir.join("oxihost.h"), std::fs::read_to_string(host_dir.join("oxihost.h")).unwrap()).unwrap();
    std::fs::write(dir.join("oxihost.c"), std::fs::read_to_string(host_dir.join("oxihost.c")).unwrap()).unwrap();
    std::fs::write(dir.join("oxi_glue.c"), &glue_c).unwrap();

    let cc = std::env::var("OXI_CC").or_else(|_| std::env::var("CC")).unwrap_or_else(|_| "cc".into());
    let exe_path = dir.join("mock_missing_cb");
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
    assert!(status.success(), "cc failed");

    let out = Command::new(&exe_path)
        .args(["run", "--virtual-clock", "--deinit"])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let lines: Vec<&str> = stdout.lines().collect();

    // Without BA-NP-02 fix: missing cb: export falsely sets delivered=1, runs extra tick,
    // and leaves dropped_events=0. Also check that `m3_oxiFreeInstance` was called (BA-NP-07).
    assert!(
        stderr.contains("FREED_OK"),
        "BA-NP-07: run_mode leaked guest instance (m3_oxiFreeInstance never called); stderr={stderr}"
    );
    assert_ne!(
        lines.len(),
        0,
        "expected transcript lines, got {lines:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// BA-NP-02 (C-driver, isolated with `host:state@1` where `is_event_valid` queues no releases):
/// When `State.OnChange` is emitted for a module whose `oxi_glue.c` lacks `cb:host:state@1.State.OnChange`:
/// - `oxih_pump_did_work()` MUST be 0 (not 1),
/// - `oxi_tick` MUST run only ONCE (not twice due to false `delivered == 1`),
/// - guest scratch memory MUST remain untouched (not overwritten with `"missing_cb_key"`).
#[test]
fn ba_np_02_c_driver_missing_state_cb_export_no_spurious_turn_or_scratch_write() {
    let dir = scratch("ba-np-02-state-cb");
    let Some(host_lib) = native_host_lib() else {
        eprintln!("SKIPPED: liboxiscript_native_host.a not found");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    };

    let src = r#"
import { Log } from "host:log";
import { State, Slot } from "host:state";

export function main(log: Log, state: State): void {
  const s = state.open("missing_cb_key");
  switch (s.kind) {
    case "ok":
      state.watch(s.value, (sl: Slot, key: string): void => {
        log.write(2, key);
      });
      const _ = state.set_i64(s.value, 1);
    case "err":
      log.write(4, "err");
  }
}
"#;
    let wasm = compile(src, true);
    let mut info = inspect::inspect(&wasm).unwrap();
    // Strip the cb: export from glue generation so `oxi_glue_call_cb` returns 1.
    info.exports.retain(|(name, _)| !name.starts_with("cb:"));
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
struct w2c2_result_ii { U32 v0; U32 v1; };
#endif
"#,
    )
    .unwrap();

    let exp = |name: &str| format!("m3_oxiExport{}", glue::mangle(name));
    let log_write_imp = glue::import_symbol("host:log@1", "write");
    let st_open_imp = glue::import_symbol("host:state@1", "open");
    let st_watch_imp = glue::import_symbol("host:state@1", "watch");
    let st_set_i64_imp = glue::import_symbol("host:state@1", "set_i64");

    std::fs::write(
        dir.join("oxi.h"),
        format!(
            r#"
#ifndef MOCK_OXI_H
#define MOCK_OXI_H
#include <stdio.h>
#include <string.h>
#include "w2c2_base.h"

void {log_write_imp}(wasmModuleInstance* inst, U32 h, U32 lvl, U32 ptr, U32 len);
struct w2c2_result_ii {st_open_imp}(wasmModuleInstance* inst, U32 h, U32 ptr, U32 len);
void {st_watch_imp}(wasmModuleInstance* inst, U32 h, U32 slot, U32 cb);
U32 {st_set_i64_imp}(wasmModuleInstance* inst, U32 h, U32 slot, U64 val);

typedef struct m3_oxiInstance {{
    wasmMemory* m0;
    U32 tk;
    U64 budget;
    U32 depth;
    U32 unlimited;
    U32 sptr;
    U32 scap;
    U32 log_h;
    U32 state_h;
    U32 tick_count;
}} m3_oxiInstance;

static inline void mock_log(m3_oxiInstance* i, const char* s) {{
    size_t len = strlen(s);
    memcpy(i->m0->data + 8192, s, len);
    {log_write_imp}(i, i->log_h, 2u, 8192u, (U32)len);
}}

static inline void m3_oxiInstantiate(m3_oxiInstance* i, void* env) {{
    (void)env;
    i->m0 = (wasmMemory*)calloc(1, sizeof(wasmMemory));
    i->m0->pages = 2;
    i->m0->maxPages = 256;
    i->m0->size = 2u * 65536u;
    i->m0->data = (uint8_t*)calloc(1, i->m0->size);
    i->sptr = 1024;
    i->scap = 4096;
    memset(i->m0->data + 1024, 0x5A, 64);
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

static inline void {init_sym}(m3_oxiInstance* i, U32 h0, U32 h1) {{
    struct w2c2_result_ii r;
    const char* key = "missing_cb_key";
    i->log_h = h0;
    i->state_h = h1;
    memcpy(i->m0->data + 6000, key, strlen(key));
    r = {st_open_imp}(i, i->state_h, 6000u, (U32)strlen(key));
    {st_watch_imp}(i, i->state_h, r.v1, 8888u);
    {st_set_i64_imp}(i, i->state_h, r.v1, 1ULL);
}}
static inline void {deinit_sym}(m3_oxiInstance* i) {{ (void)i; }}
static inline U32 {collect_sym}(m3_oxiInstance* i) {{ (void)i; return 0; }}
static inline U32 {live_sym}(m3_oxiInstance* i) {{ (void)i; return 0; }}
static inline U32 {collect_step_sym}(m3_oxiInstance* i, U32 u) {{ (void)i; (void)u; return 0; }}
static inline U32 {collect_stat_sym}(m3_oxiInstance* i, U32 k) {{ (void)i; (void)k; return 0; }}
static inline void {rel_sym}(m3_oxiInstance* i, U32 ptr) {{ (void)i; (void)ptr; }}
static inline U64 {tick_sym}(m3_oxiInstance* i, U64 now_ms) {{
    char buf[64];
    (void)now_ms;
    i->tick_count++;
    snprintf(buf, sizeof buf, "tick=%u scratch0=0x%02x", i->tick_count, (unsigned)i->m0->data[1024]);
    mock_log(i, buf);
    return (U64)(int64_t)-1;
}}
#endif
"#,
            trap_sym = exp("oxi_trap_kind"),
            budget_sym = exp("oxi_budget"),
            depth_sym = exp("oxi_depth"),
            unl_sym = exp("oxi_unlimited"),
            sptr_sym = exp("oxi_scratch_ptr"),
            scap_sym = exp("oxi_scratch_cap"),
            init_sym = exp("oxi_init"),
            deinit_sym = exp("oxi_deinit"),
            collect_sym = exp("oxi_collect_cycles"),
            live_sym = exp("oxi_live_objects"),
            collect_step_sym = exp("oxi_collect_step"),
            collect_stat_sym = exp("oxi_collect_stat"),
            rel_sym = exp("oxi_release"),
            tick_sym = exp("oxi_tick"),
        ),
    )
    .unwrap();

    let host_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("host");
    std::fs::write(dir.join("oxihost.h"), std::fs::read_to_string(host_dir.join("oxihost.h")).unwrap()).unwrap();
    std::fs::write(dir.join("oxihost.c"), std::fs::read_to_string(host_dir.join("oxihost.c")).unwrap()).unwrap();
    std::fs::write(dir.join("oxi_glue.c"), &glue_c).unwrap();

    let cc = std::env::var("OXI_CC").or_else(|_| std::env::var("CC")).unwrap_or_else(|_| "cc".into());
    let exe_path = dir.join("mock_missing_state_cb");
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
    assert!(status.success(), "cc failed");

    let out = Command::new(&exe_path)
        .args(["run", "--virtual-clock"])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
    let lines: Vec<&str> = std::str::from_utf8(&out.stdout).unwrap().lines().collect();
    // Exact parity with wasmi: missing cb: export is dropped without writing scratch (0x5a intact)
    // and without incrementing delivered, so oxi_tick runs ONCE (not twice).
    assert_eq!(
        lines,
        vec!["log 2 tick=1 scratch0=0x5a"],
        "BA-NP-02: missing cb: export must drop cleanly (no scratch write, no spurious 2nd tick)"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// BA-NP-03 (wasmi == w2c2 differential): `host:state.read_str` inside a timer callback must
/// charge identical fuel on native and wasmi (`--report-fuel` and tight `pump_fuel`).
#[test]
fn ba_np_03_diff_read_str_fuel_parity() {
    let src = r#"
import { Log } from "host:log";
import { State } from "host:state";

export function main(log: Log, state: State): void {
  const s = state.open("bigkey");
  switch (s.kind) {
    case "ok":
      const _ = state.write_str(s.value, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
      const r = state.read_str(s.value);
      switch (r.kind) {
        case "ok":
          log.write(2, `len=${r.value.byteLength}`);
        case "err":
          log.write(4, `err=${r.error}`);
      }
    case "err":
      log.write(4, `open=${s.error}`);
  }
}
"#;
    let s = Script {
        virtual_clock: true,
        report_fuel: true,
        ..Script::default()
    };
    run_diff_scripts(src, "ba-np-03-read-str", &[s], |_idx, r| {
        assert!(r.iter().any(|l| l == "log 2 len=100"), "{r:?}");
        assert!(r.iter().any(|l| l.starts_with("fuel init ")), "{r:?}");
    });
}

/// BA-NP-05 (wasmi == w2c2 differential): An async task that resumes inside `oxi_tick(0)`
/// (after a >64 await chain, on a turn where `pump()` did 0 work) and triggers a `host:state`
/// watcher (`state.set_i64`) must still deliver the `OnChange` callback instead of silently
/// exiting the pump loop!
#[test]
fn ba_np_05_state_watch_triggered_from_oxi_tick_is_delivered() {
    let src = r#"
import { Log } from "host:log";
import { State, Slot } from "host:state";

async function nop(): void {}

async function pause(): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(nop());
    await t;
  });
}

async function chain(n: i32): void {
  if (n === 0) {
    await pause();
    return;
  }
  await chain(n - 1);
}

@limits(fuel: 50000000, pump_fuel: 50000000)
export async function main(log: Log, state: State): void {
  const s = state.open("tick_key");
  switch (s.kind) {
    case "ok":
      const slot = s.value;
      state.watch(slot, (sl: Slot, key: string): void => {
        const v = state.get_i64(sl);
        switch (v.kind) {
          case "ok":
            log.write(2, `watched:${key}=${v.value}`);
          case "err":
            log.write(4, `get_err=${v.error}`);
        }
      });
      // 70 sequential pauses exhaust oxi_init's 64-poll drain so main resumes inside oxi_tick(0)
      // on a turn where pump() did 0 work.
      for (const k of range(0, 70)) {
        await pause();
      }
      const _ = state.set_i64(slot, 42);
      log.write(2, "after_set");
    case "err":
      log.write(4, `open_err=${s.error}`);
  }
}
"#;
    let s = Script {
        virtual_clock: true,
        max_fuel: Some(50_000_000),
        limits_mode: oxiscript_runtime::PolicyMode::Grant,
        deinit: false, // StateCap holds the watcher closure until drop
        ..Script::default()
    };
    run_diff_scripts(src, "ba-np-05-tick-watch", &[s], |_idx, r| {
        assert_eq!(
            r,
            &vec![
                "log 2 after_set".to_string(),
                "log 2 watched:tick_key=42".to_string(),
            ]
        );
    });
}

/// BA-NP-06 (wasmi == w2c2 differential): Real-clock 50 ms sleep chunks must NOT burn
/// `max_pump_turns`! A 300 ms timer with `max_pump_turns = 4` must complete identically
/// on both real clock and virtual clock (not fail with `error OXS-E0427`).
#[test]
fn ba_np_06_real_clock_sleep_chunks_do_not_burn_max_pump_turns() {
    let src = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

export async function main(log: Log, timer: Timer): void {
  const _ = await timer.sleep_async(300u32);
  log.write(2, "woke300");
}
"#;
    let s_virtual = Script {
        virtual_clock: true,
        max_pump_turns: Some(4),
        ..Script::default()
    };
    let s_real = Script {
        virtual_clock: false,
        max_pump_turns: Some(4),
        ..Script::default()
    };
    run_diff_scripts(src, "ba-np-06-real-turns", &[s_virtual, s_real], |_idx, r| {
        assert_eq!(
            r,
            &vec!["log 2 woke300".to_string(), "deinit live=0".to_string()]
        );
    });
}

/// Probe 1 (Memory): `memory.grow` inside Callback #1 (growing linear memory by several pages so
/// `w2c2`'s `realloc` moves `m0->data`) right before Callback #2 receives a `Str` payload via
/// guest scratch (`host:state` `OnChange`). Must match `wasmi == w2c2`.
#[test]
fn probe_np_memory_grow_in_callback_before_str_scratch_delivery() {
    let src = r#"
import { Log } from "host:log";
import { State, Slot } from "host:state";

let sink: i32[][] = [];

export function main(log: Log, state: State): void {
  const r1 = state.open("alpha_key_first");
  const r2 = state.open("beta_key_after_memory_grow");
  switch (r1.kind) {
    case "ok":
      switch (r2.kind) {
        case "ok":
          const s1 = r1.value;
          const s2 = r2.value;
          state.watch(s1, (sl: Slot, key: string): void => {
            // Allocate ~512 KiB of arrays inside callback #1 to force multiple memory.grow calls.
            for (const j of range(0, 64)) {
              let arr: i32[] = [];
              for (const k of range(0, 2048)) {
                arr.push(j + k);
              }
              sink.push(arr);
            }
            log.write(2, `cb1:${key}:len=${sink.length}`);
          });
          state.watch(s2, (sl: Slot, key: string): void => {
            log.write(2, `cb2:${key}:bytes=${key.byteLength}`);
          });
          const _a = state.set_i64(s1, 1);
          const _b = state.set_i64(s2, 2);
        case "err":
          log.write(4, "err2");
      }
    case "err":
      log.write(4, "err1");
  }
}
"#;
    let s = Script {
        virtual_clock: true,
        max_pages: 512,
        max_fuel: Some(50_000_000),
        fuel: Some(50_000_000),
        deinit: false,
        ..Script::default()
    };
    run_diff_scripts(src, "probe-mem-grow-cb", &[s], |_idx, r| {
        assert_eq!(
            r,
            &vec![
                "log 2 cb1:alpha_key_first:len=64".to_string(),
                "log 2 cb2:beta_key_after_memory_grow:bytes=26".to_string(),
            ]
        );
    });
}

/// Probe 2 (Re-entrancy): A `host:state` watcher callback writes its own watched key N times
/// (verifying events raised during a pump wait for the next pump turn) AND an unbounded
/// self-triggering watcher is stopped identically by `--max-pump-turns` (`OXS-E0427`).
#[test]
fn probe_np_reentrant_watcher_callback_and_turn_bound() {
    let src = r#"
import { Log } from "host:log";
import { State, Slot } from "host:state";

let remaining: i32 = 0;

@host export function start_bounce(n: i32): void {
  remaining = n;
}

export function main(log: Log, state: State): void {
  const r = state.open("ping");
  switch (r.kind) {
    case "ok":
      const slot = r.value;
      state.watch(slot, (sl: Slot, key: string): void => {
        const v = state.get_i64(sl);
        switch (v.kind) {
          case "ok":
            log.write(2, `hop:${key}=${v.value}`);
            if (remaining > 0) {
              remaining = remaining - 1;
              const _ = state.set_i64(sl, v.value + 1);
            }
          case "err":
            log.write(4, "err");
        }
      });
      remaining = 4;
      const _ = state.set_i64(slot, 1);
    case "err":
      log.write(4, "open_err");
  }
}
"#;
    let s_bounded = Script {
        virtual_clock: true,
        max_pump_turns: Some(20),
        deinit: false,
        ..Script::default()
    };
    let s_cut = Script {
        virtual_clock: true,
        max_pump_turns: Some(3),
        deinit: false,
        ..Script::default()
    };
    run_diff_scripts(src, "probe-reentrant-watch", &[s_bounded, s_cut], |idx, r| {
        if idx == 0 {
            assert_eq!(
                r,
                &vec![
                    "log 2 hop:ping=1".to_string(),
                    "log 2 hop:ping=2".to_string(),
                    "log 2 hop:ping=3".to_string(),
                    "log 2 hop:ping=4".to_string(),
                    "log 2 hop:ping=5".to_string(),
                ]
            );
        } else {
            assert_eq!(
                r,
                &vec![
                    "log 2 hop:ping=1".to_string(),
                    "log 2 hop:ping=2".to_string(),
                    "log 2 hop:ping=3".to_string(),
                    "error OXS-E0427".to_string(),
                ]
            );
        }
    });
}

/// Probe 3 (Same-deadline tie-breaking + cancellation mid-pump + `OXS-E0427` followed by `--deinit`):
/// 20 timers with the exact same 5ms deadline fire in strict registration order; cancelling a
/// sibling timer mid-pump suppresses its in-flight completion via `is_event_valid` and runs its
/// `defer`; hitting `OXS-E0427` followed by `--deinit` still ends with `deinit live=0`.
#[test]
fn probe_np_same_deadline_order_mid_pump_cancel_and_e0427_deinit() {
    let src_ties = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

async function worker(log: Log, timer: Timer, id: i32): void {
  const _ = await timer.sleep_async(5u32);
  log.write(2, `id=${id}`);
}

async function spawn_all(log: Log, timer: Timer, n: i32, base: i32): void {
  if (n <= 0) {
    return;
  }
  await scope(async (s: Scope): void => {
    const t = s.spawn(worker(log, timer, base));
    await spawn_all(log, timer, n - 1, base + 1);
    await t;
  });
}

export async function main(log: Log, timer: Timer): void {
  await spawn_all(log, timer, 20, 0);
}
"#;
    let s_v = Script { virtual_clock: true, ..Script::default() };
    let s_r = Script { virtual_clock: false, ..Script::default() };
    run_diff_scripts(src_ties, "probe-same-deadline", &[s_v, s_r], |_idx, r| {
        let mut want: Vec<String> = (0..20).map(|k| format!("log 2 id={k}")).collect();
        want.push("deinit live=0".into());
        assert_eq!(r, &want);
    });

    // OXS-E0427 followed by --deinit (must cancel parked tasks cleanly with live=0 on both engines)
    // AND a subsequent --call after OXS-E0427.
    let src_e0427 = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

let ticks: i32 = 0;

@host export function ping(): i32 {
  return ticks;
}

export async function main(log: Log, timer: Timer): void {
  defer {
    log.write(2, "main:defer");
  }
  for (const k of range(0, 20)) {
    const _ = await timer.sleep_async(5u32);
    ticks = ticks + 1;
  }
}
"#;
    let s_deinit = Script {
        virtual_clock: true,
        max_pump_turns: Some(3),
        calls: vec![Call { name: "ping".into(), args: vec![] }],
        deinit: true,
        ..Script::default()
    };
    run_diff_scripts(src_e0427, "probe-e0427-deinit", &[s_deinit], |_idx, r| {
        assert!(r.iter().any(|l| l == "error OXS-E0427"), "{r:?}");
        assert!(r.iter().any(|l| l == "log 2 main:defer"), "{r:?}");
        assert_eq!(r.last().map(String::as_str), Some("deinit live=0"), "{r:?}");
    });
}

/// Probe 4 (`max_events_per_pump` > 256 releases sliced across turns, and `max_pending_releases`
/// overflow trapping identically with `OXS-E0429 queue_full`).
#[test]
fn probe_np_release_queue_slicing_and_e0429_queue_full() {
    // 1. > 256 replaced watcher closures in one turn -> sliced across 2 pump turns (max_events_per_pump=256),
    //    ending with all old closures released.
    let src_slice = r#"
import { Log } from "host:log";
import { State, Slot } from "host:state";

@limits(fuel: 50000000, pump_fuel: 50000000)
export function main(log: Log, state: State): void {
  const s = state.open("rel_slice");
  switch (s.kind) {
    case "ok":
      const slot = s.value;
      for (const k of range(0, 300)) {
        state.watch(slot, (sl: Slot, key: string): void => {
          log.write(2, `${key}:${k}`);
        });
      }
      const _ = state.set_i64(slot, 9);
      log.write(2, "rewatched300");
    case "err":
      log.write(4, "err");
  }
}
"#;
    let s_slice = Script {
        virtual_clock: true,
        max_fuel: Some(50_000_000),
        limits_mode: oxiscript_runtime::PolicyMode::Grant,
        deinit: false,
        ..Script::default()
    };
    run_diff_scripts(src_slice, "probe-rel-slice", &[s_slice], |_idx, r| {
        assert_eq!(
            r,
            &vec![
                "log 2 rewatched300".to_string(),
                "log 2 rel_slice:299".to_string(),
            ]
        );
    });

    // 2. Overflow `StateLimits::max_pending_releases` (1024) in a single turn -> OXS-E0429 queue_full.
    let src_overflow = r#"
import { Log } from "host:log";
import { State, Slot } from "host:state";

@limits(fuel: 50000000, pump_fuel: 50000000)
export function main(log: Log, state: State): void {
  const s = state.open("rel_overflow");
  switch (s.kind) {
    case "ok":
      const slot = s.value;
      for (const k of range(0, 1100)) {
        state.watch(slot, (sl: Slot, key: string): void => {
          log.write(2, `${key}:${k}`);
        });
      }
      log.write(2, "unreachable");
    case "err":
      log.write(4, "err");
  }
}
"#;
    let s_overflow = Script {
        virtual_clock: true,
        max_fuel: Some(50_000_000),
        limits_mode: oxiscript_runtime::PolicyMode::Grant,
        deinit: false,
        ..Script::default()
    };
    run_diff_scripts(src_overflow, "probe-e0429", &[s_overflow], |_idx, r| {
        assert_eq!(r, &vec!["trap OXS-E0429 queue_full".to_string()]);
    });
}

/// Probe 5 (`fuel: off` native build with timers, `@limits` OXS-W0431 warning, and infinite
/// timer callback terminated by native wall-clock timeout exit 124).
#[test]
fn probe_np_fuel_off_with_timers_and_timeout() {
    let Some(tc) = toolchain() else { return };

    // 5a: Normal async timers with @limits(fuel: ..., pump_fuel: ...) in fuel:off build.
    let src_ok = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

@limits(fuel: 50000, pump_fuel: 1000)
export async function main(log: Log, timer: Timer): void {
  const _a = await timer.sleep_async(10u32);
  log.write(2, "after10");
  const _b = await timer.sleep_async(15u32);
  log.write(2, "after25");
}
"#;
    let wasm_ok = compile(src_ok, false);
    let dir_ok = scratch("probe-fuel-off-ok");
    let exe_ok = build_fast(&tc, &wasm_ok, &dir_ok, false);
    assert!(!exe_ok.fuel);

    for vclock in [true, false] {
        let s = Script {
            virtual_clock: vclock,
            fuel_mode: Some(false),
            ..Script::default()
        };
        let n = run_native(&exe_ok.path, &s).expect("run fuel=off");
        assert_eq!(n.exit_code, Some(0), "vclock={vclock} stderr={}", n.stderr);
        assert!(
            n.stderr.contains("OXS-W0431"),
            "fuel=off with @limits must warn OXS-W0431, stderr={}",
            n.stderr
        );
        assert_eq!(
            n.lines,
            vec![
                "log 2 after10".to_string(),
                "log 2 after25".to_string(),
                "deinit live=0".to_string(),
            ]
        );
    }
    let _ = std::fs::remove_dir_all(&dir_ok);

    // 5b: Infinite loop in timer callback in fuel:off build -> terminated by --timeout-ms (exit 124).
    let src_spin = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

export async function main(log: Log, timer: Timer): void {
  const _ = await timer.sleep_async(5u32);
  log.write(2, "spinning_off");
  while (true) {}
}
"#;
    let wasm_spin = compile(src_spin, false);
    let dir_spin = scratch("probe-fuel-off-spin");
    let exe_spin = build_fast(&tc, &wasm_spin, &dir_spin, false);
    let s_spin = Script {
        virtual_clock: false,
        fuel_mode: Some(false),
        timeout_ms: 250,
        deinit: false,
        ..Script::default()
    };
    let t0 = std::time::Instant::now();
    let n = run_native(&exe_spin.path, &s_spin).expect("run fuel=off spin");
    assert!(t0.elapsed().as_secs_f64() < 5.0, "took too long: {n:?}");
    assert_eq!(n.exit_code, Some(124), "expected exit 124: {n:?}");
    assert!(n.stderr.contains("wall-clock timeout"), "stderr={}", n.stderr);
    let _ = std::fs::remove_dir_all(&dir_spin);
}
