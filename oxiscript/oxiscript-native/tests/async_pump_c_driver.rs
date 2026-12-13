#![allow(clippy::needless_raw_string_hashes, clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation, clippy::unreadable_literal)]
//! Stage 8.4 native pump C-driver verification (works without the external `w2c2` binary):
//! compiles REAL `oxihost.c`, REAL `glue::generate(...)` (`oxi_glue.c`), `oxihost.h`, and
//! `liboxiscript_native_host.a` under `cc -Wall -Wextra -Werror`, exercising:
//! - multi-turn `oxi_tick(now_ms)` draining (>= 1000 turns, resolving F2 #5),
//! - `host:timer@1` (`sleep_begin`, `op_cancel`) + `cb:host:timer@1.Timer.Done` callbacks,
//! - cancellation releasing closures via `oxi_release` during pump AND `--deinit`,
//! - `pump_fuel` cutoff across turns (delivering 1st callback, yielding cleanly before 2nd),
//! - `--max-pump-turns` limit emitting `error OXS-E0427`,
//! - infinite loop inside a timer callback stopped by finite fuel (`OXS-E0420`) and real-clock wall
//!   timeout (`--unlimited-fuel --timeout-ms 250` -> exit 124).

use oxiscript_native::{glue, inspect};
use std::path::PathBuf;
use std::process::Command;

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
    profile_dir
        .map(|d| d.join("liboxiscript_native_host.a"))
        .filter(|p| p.is_file())
}

fn compile_timer_prog(limits_attr: &str) -> Vec<u8> {
    let src = format!(
        r#"
import {{ Log }} from "host:log";
import {{ Timer }} from "host:timer";

{limits_attr}
export async function main(log: Log, timer: Timer): void {{
  const _ = await timer.sleep_async(10u32);
  log.write(2, "ok");
}}
@host export function start_scenario(mode: i32): void {{}}
"#
    );
    oxiscript_lower::compile_source(
        &src,
        &oxiscript_native_host::provided_interfaces(),
        &oxiscript_lower::Options {
            instrument_fuel: true,
            ..oxiscript_lower::Options::default()
        },
    )
    .expect("compile OxiScript timer program cleanly without native refusal")
}

#[test]
fn c_driver_async_pump_timer_callbacks_deinit_release_and_budget() {
    let dir = std::env::temp_dir().join(format!("oxi-native-pump-c-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let Some(host_lib) = native_host_lib() else {
        eprintln!("SKIPPED (not gate evidence): liboxiscript_native_host.a not found");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    };

    let wasm = compile_timer_prog("");
    let info = inspect::inspect(&wasm).expect("inspect module with host:timer + callbacks");
    inspect::check_supported(&info, &oxiscript_native_host::provided_interfaces())
        .expect("check_supported must allow host:timer and callbacks");
    let glue_c = glue::generate(&info, true);

    let wasm_budget = compile_timer_prog("@limits(fuel: 50000, pump_fuel: 400)");
    let info_budget = inspect::inspect(&wasm_budget).expect("inspect budgeted timer module");
    inspect::check_supported(&info_budget, &oxiscript_native_host::provided_interfaces())
        .expect("check_supported must allow budgeted timer module");
    let glue_budget_c = glue::generate(&info_budget, true);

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
    U32 ticks_left;
    U32 spin_cb;
    U32 cancel_op;
    U32 pending_rel;
    U32 log_ticks;
}} m3_oxiInstance;

static inline void mock_log(m3_oxiInstance* i, const char* s) {{
    size_t len = strlen(s);
    memcpy(i->m0->data + 2048, s, len);
    {log_write_imp}(i, i->log_h, 2u, 2048u, (U32)len);
}}

static inline void mock_charge(m3_oxiInstance* i, int64_t cost) {{
    int64_t* b = (int64_t*)&i->budget;
    if (*b < cost) {{
        if (i->unlimited) {{ *b = (int64_t)(INT64_MAX / 2); return; }}
        *b = -1;
        trap(trapUnreachable);
    }}
    *b -= cost;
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
}}
static inline void {deinit_sym}(m3_oxiInstance* i) {{
    if (i->cancel_op) {{
        {op_cancel_imp}(i, i->timer_h, i->cancel_op);
        i->cancel_op = 0;
    }}
}}
static inline U32 {collect_sym}(m3_oxiInstance* i) {{ (void)i; return 0; }}
static inline U32 {live_sym}(m3_oxiInstance* i) {{ return i->pending_rel; }}
static inline U32 {collect_step_sym}(m3_oxiInstance* i, U32 u) {{ (void)i; (void)u; return 0; }}
static inline U32 {collect_stat_sym}(m3_oxiInstance* i, U32 k) {{ (void)i; (void)k; return 0; }}

static inline void {rel_sym}(m3_oxiInstance* i, U32 ptr) {{
    mock_charge(i, 5);
    if (i->pending_rel > 0) i->pending_rel--;
    if (ptr == 3003) mock_log(i, "released 3003");
    if (ptr == 4004) mock_log(i, "deinit released 4004");
}}

static inline U64 {tick_sym}(m3_oxiInstance* i, U64 now_ms) {{
    (void)now_ms;
    mock_charge(i, 2);
    if (i->log_ticks) mock_log(i, "tick");
    if (i->ticks_left > 0) {{
        i->ticks_left--;
        if (i->ticks_left == 0) mock_log(i, "ticks_done");
        return now_ms;
    }}
    return (U64)(int64_t)-1;
}}

static inline void {done_cb_sym}(m3_oxiInstance* i, U32 closure, U32 op, U32 st, U32 unused) {{
    (void)op; (void)st; (void)unused;
    mock_charge(i, 400);
    if (closure == 1001) mock_log(i, "cb 1001");
    else if (closure == 1002) mock_log(i, "cb 1002");
    else if (closure == 5005) {{
        mock_log(i, "spinning");
        while (1) {{
            mock_charge(i, 10);
        }}
    }}
}}

/* Mode:
 *  1 = 1050-turn tick chain (proves F2 #5 >64 turns works seamlessly)
 *  2 = two timers at 20ms + cancelled timer (closure 3003 released during pump) + timer 4004 cancelled on deinit
 *  3 = two due timers at t=5ms with heavy callbacks to hit pump_fuel cutoff across turns
 *  4 = endless tick ready at now_ms (tests --max-pump-turns OXS-E0427)
 *  5 = timer callback infinite loop at t=5ms
 */
static inline void {start_sym}(m3_oxiInstance* i, U32 mode) {{
    mock_charge(i, 5);
    if (mode == 1) {{
        i->ticks_left = 1050;
    }} else if (mode == 2) {{
        struct w2c2_result_ii r;
        i->pending_rel = 2;
        {sleep_begin_imp}(i, i->timer_h, 20u, 1001u);
        {sleep_begin_imp}(i, i->timer_h, 10u, 1002u);
        r = {sleep_begin_imp}(i, i->timer_h, 50u, 3003u);
        {op_cancel_imp}(i, i->timer_h, r.v1);
        r = {sleep_begin_imp}(i, i->timer_h, 50000u, 4004u);
        i->cancel_op = r.v1;
    }} else if (mode == 3) {{
        i->log_ticks = 1;
        {sleep_begin_imp}(i, i->timer_h, 5u, 1001u);
        {sleep_begin_imp}(i, i->timer_h, 5u, 1002u);
    }} else if (mode == 4) {{
        i->ticks_left = 1000000u;
    }} else if (mode == 5) {{
        {sleep_begin_imp}(i, i->timer_h, 5u, 5005u);
    }}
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
            done_cb_sym = exp("cb:host:timer@1.Timer.Done"),
            start_sym = exp("start_scenario"),
        ),
    )
    .unwrap();

    let host_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("host");
    std::fs::write(dir.join("oxihost.h"), std::fs::read_to_string(host_dir.join("oxihost.h")).unwrap()).unwrap();
    std::fs::write(dir.join("oxihost.c"), std::fs::read_to_string(host_dir.join("oxihost.c")).unwrap()).unwrap();
    std::fs::write(dir.join("oxi_glue.c"), &glue_c).unwrap();
    std::fs::write(dir.join("oxi_glue_budget.c"), &glue_budget_c).unwrap();

    let cc = std::env::var("OXI_CC").or_else(|_| std::env::var("CC")).unwrap_or_else(|_| "cc".into());
    let exe_path = dir.join("mock_pump_exe");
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
    assert!(status.success(), "cc failed on mock pump executable");

    let budget_exe_path = dir.join("mock_pump_budget_exe");
    let status_budget = Command::new(&cc)
        .current_dir(&dir)
        .args(["-Wall", "-Wextra", "-Wno-unused-function", "-Wno-unused-variable", "-Werror", "-I."])
        .arg("oxihost.c")
        .arg("oxi_glue_budget.c")
        .arg(&host_lib)
        .args(["-lpthread", "-ldl", "-lm", "-o"])
        .arg(&budget_exe_path)
        .status()
        .expect("run cc on budget exe");
    assert!(status_budget.success(), "cc failed on mock pump budget executable");

    // 1. 1050-turn oxi_tick chain completes cleanly with zero leaks.
    let out1 = Command::new(&exe_path)
        .args(["run", "--virtual-clock", "--call", "start_scenario", "i32:1", "--deinit"])
        .output()
        .unwrap();
    assert!(out1.status.success(), "stderr={}", String::from_utf8_lossy(&out1.stderr));
    let lines1: Vec<&str> = std::str::from_utf8(&out1.stdout).unwrap().lines().collect();
    assert_eq!(lines1, vec!["ret start_scenario void", "log 2 ticks_done", "deinit live=0"]);

    // 2. Two timers fire in deadline order (1002 at 10ms before 1001 at 20ms), cancelled closure
    // 3003 releases in pump, and timer 4004 cancelled inside oxi_deinit releases BEFORE oxi_live_objects.
    let out2 = Command::new(&exe_path)
        .args(["run", "--virtual-clock", "--call", "start_scenario", "i32:2", "--deinit"])
        .output()
        .unwrap();
    assert!(out2.status.success(), "stderr={}", String::from_utf8_lossy(&out2.stderr));
    let lines2: Vec<&str> = std::str::from_utf8(&out2.stdout).unwrap().lines().collect();
    assert_eq!(
        lines2,
        vec![
            "ret start_scenario void",
            "log 2 released 3003",
            "log 2 cb 1002",
            "log 2 cb 1001",
            "log 2 deinit released 4004",
            "deinit live=0",
        ]
    );

    // 3. `pump_fuel: 400` slices two due 400-fuel callbacks at t=5ms across separate turns
    // without trapping (`cb 1001` -> `tick` -> `cb 1002` -> `tick`).
    let out3 = Command::new(&budget_exe_path)
        .args(["run", "--virtual-clock", "--call", "start_scenario", "i32:3", "--deinit"])
        .output()
        .unwrap();
    assert!(out3.status.success(), "stderr={}", String::from_utf8_lossy(&out3.stderr));
    let lines3: Vec<&str> = std::str::from_utf8(&out3.stdout).unwrap().lines().collect();
    assert_eq!(
        lines3,
        vec![
            "ret start_scenario void",
            "log 2 tick",
            "log 2 cb 1001",
            "log 2 tick",
            "log 2 cb 1002",
            "log 2 tick",
            "log 2 tick",
            "log 2 tick",
            "deinit live=0",
        ]
    );

    // 3b. `--max-pump-turns 5` on endless ready tick -> `error OXS-E0427`.
    let out4 = Command::new(&exe_path)
        .args(["run", "--virtual-clock", "--max-pump-turns", "5", "--call", "start_scenario", "i32:4"])
        .output()
        .unwrap();
    assert!(out4.status.success(), "stderr={}", String::from_utf8_lossy(&out4.stderr));
    let lines4: Vec<&str> = std::str::from_utf8(&out4.stdout).unwrap().lines().collect();
    assert_eq!(lines4, vec!["ret start_scenario void", "error OXS-E0427"]);

    // 4. Infinite loop in timer callback:
    // 4a) Finite fuel -> OXS-E0420 out_of_fuel quickly.
    let out_spin_fuel = Command::new(&exe_path)
        .args(["run", "--virtual-clock", "--fuel", "600", "--call", "start_scenario", "i32:5"])
        .output()
        .unwrap();
    assert!(out_spin_fuel.status.success(), "stderr={}", String::from_utf8_lossy(&out_spin_fuel.stderr));
    let lines_spin_fuel: Vec<&str> = std::str::from_utf8(&out_spin_fuel.stdout).unwrap().lines().collect();
    assert_eq!(
        lines_spin_fuel,
        vec![
            "ret start_scenario void",
            "log 2 spinning",
            "trap OXS-E0420 out_of_fuel",
        ]
    );

    // 4b) Real clock + unlimited fuel + --timeout-ms 250 -> exit 124 (wall-clock timeout), bounded time.
    let out_spin_wall = Command::new(&exe_path)
        .args(["run", "--unlimited-fuel", "--timeout-ms", "250", "--call", "start_scenario", "i32:5"])
        .output()
        .unwrap();
    assert_eq!(out_spin_wall.status.code(), Some(124), "stderr={}", String::from_utf8_lossy(&out_spin_wall.stderr));
    assert!(String::from_utf8_lossy(&out_spin_wall.stderr).contains("wall-clock timeout"));

    let _ = std::fs::remove_dir_all(&dir);
}
