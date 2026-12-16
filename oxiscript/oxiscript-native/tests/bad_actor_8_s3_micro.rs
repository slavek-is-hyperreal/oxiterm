#![allow(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::needless_raw_string_hashes,
    clippy::doc_markdown,
    clippy::case_sensitive_file_extension_comparisons,
    clippy::format_push_string,
    clippy::format_collect,
    clippy::single_char_add_str,
    clippy::cast_possible_wrap,
    clippy::unwrap_used
)]
//! BAD ACTOR adversarial test suite for Stage 8.S3 (`--target micro`, ESP32-S3 QEMU).
//!
//! Each test probes a concrete attack surface in `oxih_micro.c`, `main_micro.c`,
//! `oxi_micro_hooks.h`, `micro.rs`, `script_h.py`, and `run-esp32.sh`.

use oxiscript_native::{build_micro, micro_provided_interfaces, MicroOptions, Toolchain};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQ: AtomicUsize = AtomicUsize::new(0);

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "ba8s3-{}-{}-{tag}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn wty(t: oxiscript_abi::WasmTy) -> &'static str {
    match t {
        oxiscript_abi::WasmTy::I32 => "i32",
        oxiscript_abi::WasmTy::I64 => "i64",
        oxiscript_abi::WasmTy::F32 => "f32",
        oxiscript_abi::WasmTy::F64 => "f64",
        _ => unreachable!(),
    }
}

struct Wat<'a> {
    needs: &'a [&'a str],
    pages: u32,
    max_pages: Option<u32>,
    user: &'a str,
    init_body: &'a str,
}

impl Default for Wat<'_> {
    fn default() -> Self {
        Wat {
            needs: &[],
            pages: 1,
            max_pages: None,
            user: "",
            init_body: "",
        }
    }
}

fn build_wat_module(w: &Wat) -> Vec<u8> {
    use oxiscript_abi::exports::{ExportKind, EXPORTS};
    let mut manifest = format!(
        "oxi-manifest 1\\0aabi {}.{}\\0aedition 2026\\0aprofile default\\0a",
        oxiscript_abi::layout::ABI_VERSION >> 16,
        oxiscript_abi::layout::ABI_VERSION & 0xFFFF
    );
    for n in w.needs {
        let ty = if n.starts_with("host:log") { "Log" } else { "State" };
        manifest.push_str(&format!("needs {n} {ty}\\0a"));
    }
    let mut m = String::from("(module\n");
    m.push_str(&format!("  (@custom \"oxi.manifest\" \"{manifest}\")\n"));
    m.push_str(w.user);
    m.push('\n');
    for spec in EXPORTS {
        match spec.kind {
            ExportKind::Memory => {
                let max = w.max_pages.map_or_default(|x| format!(" {x}"));
                m.push_str(&format!("  (memory (export \"memory\") {}{max})\n", w.pages));
            }
            ExportKind::Global | ExportKind::MutGlobal => {
                let v = match spec.name {
                    oxiscript_abi::exports::ABI_VERSION => oxiscript_abi::layout::ABI_VERSION,
                    oxiscript_abi::exports::SCRATCH_PTR => 1024,
                    oxiscript_abi::exports::SCRATCH_CAP => 4096,
                    _ => 0,
                };
                let ty = if spec.kind == ExportKind::MutGlobal { "(mut i32)" } else { "i32" };
                m.push_str(&format!("  (global (export \"{}\") {ty} (i32.const {v}))\n", spec.name));
            }
            ExportKind::Func => {
                let params: String = if spec.name == oxiscript_abi::exports::INIT {
                    w.needs.iter().map(|_| " i32").collect()
                } else {
                    spec.params.iter().map(|t| format!(" {}", wty(*t))).collect()
                };
                let p = if params.is_empty() { String::new() } else { format!(" (param{params})") };
                let r: String = spec.results.iter().map(|t| format!(" {}", wty(*t))).collect();
                let rs = if r.is_empty() { String::new() } else { format!(" (result{r})") };
                let body: String = if spec.name == oxiscript_abi::exports::INIT {
                    w.init_body.to_string()
                } else {
                    spec.results.iter().map(|t| format!(" ({}.const 0)", wty(*t))).collect()
                };
                m.push_str(&format!("  (func (export \"{}\"){p}{rs} {body})\n", spec.name));
            }
        }
    }
    m.push(')');
    wat::parse_str(&m).unwrap_or_else(|e| panic!("wat: {e}\n{m}"))
}

fn big_frame_rec(n: usize) -> String {
    let mut f = String::from("(func $f (export \"f\") (param i32) (result i64)\n");
    for _ in 0..n {
        f.push_str("(local i64)");
    }
    f.push('\n');
    for k in 0..n {
        f.push_str(&format!(
            "(local.set {} (i64.extend_i32_u (i32.add (local.get 0) (i32.const {k}))))\n",
            k + 1
        ));
    }
    f.push_str("(if (i32.gt_u (local.get 0) (i32.const 0)) (then (local.set 1 (i64.add (local.get 1) (call $f (i32.sub (local.get 0) (i32.const 1)))))))\n");
    f.push_str("(local.get 1)\n");
    for k in 1..n {
        f.push_str(&format!("(local.get {}) i64.add\n", k + 1));
    }
    f.push(')');
    f
}

/// Create a tiny executable fake w2c2 script for testing generator output when real w2c2 is optional.
fn fake_w2c2(dir: &Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let inc = dir.join("w2c2_inc");
    std::fs::create_dir_all(&inc).unwrap();
    std::fs::write(inc.join("w2c2_base.h"), "/* stub */\n").unwrap();
    let bin = dir.join("fake_w2c2.sh");
    std::fs::write(
        &bin,
        "#!/bin/sh\necho '/* stub oxi.h */' > oxi.h\necho '/* stub oxi.c */' > oxi.c\n",
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    (bin, inc)
}

fn simple_log_wasm() -> Vec<u8> {
    oxiscript_lower::compile_source(
        "import { Log } from \"host:log\";\nexport function main(log: Log): void { log.write(2, \"ok\"); }\n",
        &micro_provided_interfaces(),
        &oxiscript_lower::Options::default(),
    )
    .unwrap()
}

/// BA-S3-01: Generated main/CMakeLists.txt MUST disable sibling/tail-call optimization on
/// OXI_WASM_SRCS so self-tail-recursion cannot turn into an uninstrumented infinite loop.
#[test]
fn ba_s3_01_cmake_disables_sibling_calls_on_wasm_srcs() {
    let dir = scratch("ba01");
    let (w2c2, inc) = fake_w2c2(&dir);
    let out = dir.join("app");
    build_micro(&w2c2, &inc, &simple_log_wasm(), &MicroOptions::default(), &out).unwrap();
    let cmake = std::fs::read_to_string(out.join("main/CMakeLists.txt")).unwrap();
    assert!(
        cmake.contains("-fno-optimize-sibling-calls"),
        "OXI_WASM_SRCS must compile with -fno-optimize-sibling-calls so tail recursion cannot bypass __cyg_profile_func_enter:\n{cmake}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// BA-S3-02: A module with a function whose stack frame exceeds the micro redzone safety cap
/// (e.g. 1200 live i64 locals -> >= 9.6 KiB frame vs 8 KiB redzone) must be refused at build time
/// with OXS-E0434 rather than corrupting DRAM below the guest task stack before __cyg_profile_func_enter runs.
#[test]
fn ba_s3_02_oversized_frame_for_micro_redzone_is_refused() {
    let dir = scratch("ba02");
    let (w2c2, inc) = fake_w2c2(&dir);
    let wasm = build_wat_module(&Wat {
        user: &big_frame_rec(1200),
        ..Wat::default()
    });
    // Confirm the module is within the PC MAX_FRAME_VALUES (2048) cap so it specifically tests micro's bound.
    let fv = oxiscript_runtime::frame::max_frame_values(&wasm).unwrap();
    assert!(fv > 1024 && fv <= oxiscript_abi::exports::MAX_FRAME_VALUES, "fv={fv}");
    let out = dir.join("app");
    let err = build_micro(&w2c2, &inc, &wasm, &MicroOptions::default(), &out)
        .expect_err("1200-i64 frame (> 9.6 KiB) must be refused by --target micro to protect redzone");
    assert!(err.contains("OXS-E0434"), "expected OXS-E0434, got: {err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// BA-S3-03: Memory edge cases:
/// - `initial_pages == 0` must be refused cleanly (OXS-E0410 scratch out of bounds).
/// - Generated CMake passes table allocation byte budget (`OXI_MICRO_TABLE_BYTES`) so pre-flight
///   accounts for tables in PSRAM before `oxi_glue_instantiate`.
/// - `MicroOptions { mem_internal: true }` must emit `sdkconfig.defaults` that actually places
///   allocations in internal RAM (`CONFIG_SPIRAM_USE_MALLOC=n`), not silently in PSRAM.
#[test]
fn ba_s3_03_memory_edge_cases_and_preflight_table_budget() {
    let dir = scratch("ba03");
    let (w2c2, inc) = fake_w2c2(&dir);

    // 1. initial_pages = 0 is rejected cleanly (OXS-E0410).
    let zero_mem = build_wat_module(&Wat {
        pages: 0,
        ..Wat::default()
    });
    let err0 = build_micro(&w2c2, &inc, &zero_mem, &MicroOptions::default(), &dir.join("zero"))
        .expect_err("initial_pages=0 must be rejected");
    assert!(err0.contains("OXS-E0410"), "expected OXS-E0410, got: {err0}");

    // 2. Module with a 10_000-element table must pass table byte budget to main_micro.c.
    let big_table = build_wat_module(&Wat {
        user: "(table 10000 funcref)",
        ..Wat::default()
    });
    let out_tbl = dir.join("tbl");
    build_micro(&w2c2, &inc, &big_table, &MicroOptions::default(), &out_tbl).unwrap();
    let cmake = std::fs::read_to_string(out_tbl.join("main/CMakeLists.txt")).unwrap();
    assert!(
        cmake.contains("OXI_MICRO_TABLE_BYTES="),
        "main/CMakeLists.txt must pass OXI_MICRO_TABLE_BYTES so pre-flight accounts for wasmTableAllocate:\n{cmake}"
    );
    // 10_000 entries * >= 12 bytes/entry >= 120_000 bytes
    let val_str = cmake
        .split("OXI_MICRO_TABLE_BYTES=")
        .nth(1)
        .unwrap()
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap();
    let tbl_bytes: u64 = val_str.parse().unwrap();
    assert!(tbl_bytes >= 120_000, "table bytes too small: {tbl_bytes}");

    // 3. mem_internal = true must not leave CONFIG_SPIRAM_USE_MALLOC=y (which routes calloc > 4 KiB to PSRAM).
    let out_int = dir.join("int");
    build_micro(
        &w2c2,
        &inc,
        &simple_log_wasm(),
        &MicroOptions {
            mem_internal: true,
            ..MicroOptions::default()
        },
        &out_int,
    )
    .unwrap();
    let sdk = std::fs::read_to_string(out_int.join("sdkconfig.defaults")).unwrap();
    assert!(
        !sdk.contains("CONFIG_SPIRAM_USE_MALLOC=y"),
        "mem_internal=true must not keep CONFIG_SPIRAM_USE_MALLOC=y (calloc(65536) would go to PSRAM):\n{sdk}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// BA-S3-04: Exhaustive C host parity (`oxih_micro.c`) compiled and run natively with strict warnings
/// (and UBSan when available): UTF-8 edge cases, 1024-byte cut boundaries, C1/bidi/invisible escapes,
/// ZWNJ/ZWJ preservation, 64-line and 16 KiB budgets, NULL linear memory + len==0 UB, integer overflow
/// in ptr+len, unknown guest_raw formatting (`unknown(99)`), > 32 host imports, and state quotas/cleanup.
#[test]
fn ba_s3_04_chost_adversarial_parity_and_memory_safety() {
    let dir = scratch("ba04");
    let host_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("host");
    std::fs::copy(host_dir.join("oxihost.h"), dir.join("oxihost.h")).unwrap();
    std::fs::copy(host_dir.join("oxi_micro.h"), dir.join("oxi_micro.h")).unwrap();
    std::fs::copy(host_dir.join("oxih_micro.c"), dir.join("oxih_micro.c")).unwrap();
    std::fs::write(
        dir.join("esp_cpu.h"),
        "#ifndef MOCK_ESP_CPU_H\n#define MOCK_ESP_CPU_H\n#include <stdint.h>\nstatic inline void* esp_cpu_get_sp(void) { return (void*)(uintptr_t)0x3fc90000u; }\n#endif\n",
    )
    .unwrap();

    let harness = r#"
#include <assert.h>
#include <setjmp.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "oxihost.h"
#include "oxi_micro.h"

static jmp_buf g_jb;
void oxi_trap_host(void) { longjmp(g_jb, 1); }
void oxi_micro_timeout_trap(void) { longjmp(g_jb, 2); }
void oxi_micro_stack_trap(void) { longjmp(g_jb, 3); }

static void expect_log_bad_utf8(uint32_t cap, uint8_t* mem, size_t mem_len, const uint8_t* bytes, uint32_t len) {
    memcpy(mem + 2048, bytes, len);
    uint64_t a[4] = {cap, 2, 2048, len};
    assert(oxih_call(0, mem, mem_len, a, 4, NULL, 0) == 1);
    oxih_t_trap(OXI_TRAP_HOST, 0);
}

int main(void) {
    // 1. Test > 32 host imports (40 imports of host:log@1.write, accepted on PC).
    {
        const char* needs[] = {"host:log@1"};
        const char* imod[40];
        const char* iname[40];
        uint32_t h[1] = {0};
        uint32_t imp_ids[40];
        for (int i = 0; i < 40; i++) {
            imod[i] = "host:log@1";
            iname[i] = "write";
        }
        assert(oxih_open(needs, 1, imod, iname, 40, h, imp_ids) == 0);
        assert(imp_ids[39] == 39);
        oxih_micro_reset();
    }

    // 2. Test oxih_open failure after allocating g_state leaves clean state.
    {
        const char* needs[] = {"host:state@1"};
        const char* imod[] = {"host:state@1"};
        const char* iname[] = {"watch"};
        uint32_t h[1] = {0};
        uint32_t imp_ids[1] = {0};
        assert(oxih_open(needs, 1, imod, iname, 1, h, imp_ids) == 6);
    }

    // 3. Open log + state normally.
    const char* needs[] = {"host:log@1", "host:state@1"};
    const char* imod[] = {
        "host:log@1",
        "host:state@1", "host:state@1", "host:state@1",
        "host:state@1", "host:state@1", "host:state@1", "host:state@1"
    };
    const char* iname[] = {
        "write", "open", "get_i64", "set_i64", "get_f64", "set_f64", "read_str", "write_str"
    };
    uint32_t h[2] = {0, 0};
    uint32_t imp_ids[8] = {0};
    assert(oxih_open(needs, 2, imod, iname, 8, h, imp_ids) == 0);

    uint8_t* mem = (uint8_t*)calloc(1, 131072);
    assert(mem != NULL);
    oxih_begin_turn();

    // 4. Unknown guest_raw > 10 MUST format as `unknown(99)` matching PC.
    oxih_t_trap(OXI_TRAP_UNREACHABLE, 99);

    // 5. Invalid UTF-8 sequences: overlong 2/3/4, surrogates, > U+10FFFF, truncated, lone cont.
    const uint8_t ov2[] = {0xC0, 0xAF};
    const uint8_t ov3[] = {0xE0, 0x80, 0xAF};
    const uint8_t ov4[] = {0xF0, 0x80, 0x80, 0xAF};
    const uint8_t sur1[] = {0xED, 0xA0, 0x80};
    const uint8_t sur2[] = {0xED, 0xBF, 0xBF};
    const uint8_t hi4[] = {0xF4, 0x90, 0x80, 0x80};
    const uint8_t tr2[] = {0xC2};
    const uint8_t tr3[] = {0xE2, 0x82};
    const uint8_t tr4[] = {0xF0, 0x9F, 0x98};
    const uint8_t cont[] = {0x80};
    const uint8_t inv[] = {0xF5, 0x80, 0x80, 0x80};
    expect_log_bad_utf8(h[0], mem, 131072, ov2, sizeof ov2);
    expect_log_bad_utf8(h[0], mem, 131072, ov3, sizeof ov3);
    expect_log_bad_utf8(h[0], mem, 131072, ov4, sizeof ov4);
    expect_log_bad_utf8(h[0], mem, 131072, sur1, sizeof sur1);
    expect_log_bad_utf8(h[0], mem, 131072, sur2, sizeof sur2);
    expect_log_bad_utf8(h[0], mem, 131072, hi4, sizeof hi4);
    expect_log_bad_utf8(h[0], mem, 131072, tr2, sizeof tr2);
    expect_log_bad_utf8(h[0], mem, 131072, tr3, sizeof tr3);
    expect_log_bad_utf8(h[0], mem, 131072, tr4, sizeof tr4);
    expect_log_bad_utf8(h[0], mem, 131072, cont, sizeof cont);
    expect_log_bad_utf8(h[0], mem, 131072, inv, sizeof inv);

    // 6. Pointer/length OOB, low memory, integer wrap-around, payload > 64 KiB, bad level.
    {
        uint64_t a[4];
        // ptr + len uint32 overflow
        a[0] = h[0]; a[1] = 2; a[2] = 0xFFFFFF00u; a[3] = 0x200u;
        assert(oxih_call(0, mem, 131072, a, 4, NULL, 0) == 1);
        // ptr in low reserved region (< 1024) with len > 0
        a[2] = 1023; a[3] = 1;
        assert(oxih_call(0, mem, 131072, a, 4, NULL, 0) == 1);
        // payload > 65536
        a[2] = 2048; a[3] = 65537;
        assert(oxih_call(0, mem, 131072, a, 4, NULL, 0) == 1);
        // bad level (-1 and 256)
        a[1] = (uint64_t)(uint32_t)-1; a[2] = 2048; a[3] = 0;
        assert(oxih_call(0, mem, 131072, a, 4, NULL, 0) == 1);
        a[1] = 256;
        assert(oxih_call(0, mem, 131072, a, 4, NULL, 0) == 1);
        // NULL mem with mem_len > 0 and len > 0 MUST NOT crash
        a[1] = 2; a[2] = 2048; a[3] = 4;
        assert(oxih_call(0, NULL, 131072, a, 4, NULL, 0) == 1);
        // NULL mem with len == 0 and nonzero ptr MUST NOT trigger NULL+ptr UB
        a[1] = 2; a[2] = 2048; a[3] = 0;
        assert(oxih_call(0, NULL, 0, a, 4, NULL, 0) == 0);
    }

    // 7. State write_str with NULL mem and len == 0 (UB check under UBSan) & read_str OOB wrap.
    {
        memcpy(mem + 2048, "k", 1);
        uint64_t sa[4] = {h[1], 2048, 1, 0};
        uint64_t res[2] = {0, 0};
        assert(oxih_call(1, mem, 131072, sa, 3, res, 2) == 0 && res[0] == 0);
        uint32_t slot = (uint32_t)res[1];
        // write_str with NULL mem and len == 0, nonzero ptr (used to compute NULL + 2048!)
        sa[1] = slot; sa[2] = 2048; sa[3] = 0;
        assert(oxih_call(7, NULL, 0, sa, 4, res, 1) == 0 && res[0] == 0);
        // read_str with out_ptr + out_cap overflow -> trap_bad_arg
        sa[2] = 0xFFFFF000u; sa[3] = 0x2000u;
        assert(oxih_call(6, mem, 131072, sa, 4, res, 2) == 1);
        // read_str with out_ptr < 1024 and out_cap > 0 -> trap_bad_arg
        sa[2] = 512; sa[3] = 10;
        assert(oxih_call(6, mem, 131072, sa, 4, res, 2) == 1);
        // read_str with out_ptr == 0 and out_cap == 0 on empty string -> OK len 0
        sa[2] = 0; sa[3] = 0;
        assert(oxih_call(6, NULL, 0, sa, 4, res, 2) == 0 && res[0] == 0 && res[1] == 0);
        // Invalid slot handles -> STATUS_DENIED (2)
        sa[1] = 0; sa[2] = 2048; sa[3] = 16;
        assert(oxih_call(6, mem, 131072, sa, 4, res, 2) == 0 && res[0] == 2);
        sa[1] = 0x20001u + 256u;
        assert(oxih_call(2, mem, 131072, sa, 2, res, 2) == 0 && res[0] == 2);
        // Invalid capability handle -> STATUS_DENIED (2), no trap
        uint64_t bad_cap[4] = {0xBADu, slot, 2048, 16};
        assert(oxih_call(6, mem, 131072, bad_cap, 4, res, 2) == 0 && res[0] == 2);
    }

    // 8. 1024-byte exact cut boundaries with 3-byte, 4-byte UTF-8 and 4/8/9-byte escapes.
    oxih_begin_turn();
    {
        uint8_t buf[1040];
        uint64_t a[4] = {h[0], 2, 2048, 0};
        // 1022 'a' + 3-byte EUR (0xE2 0x82 0xAC) -> cut at 1022
        memset(buf, 'a', 1022);
        buf[1022] = 0xE2; buf[1023] = 0x82; buf[1024] = 0xAC;
        memcpy(mem + 2048, buf, 1025);
        a[3] = 1025;
        assert(oxih_call(0, mem, 131072, a, 4, NULL, 0) == 0);

        // 1016 'b' + U+E007F (4-byte UTF-8 -> 9-byte escape "\u{e007f}") = 1025 -> cut at 1016
        memset(buf, 'b', 1016);
        buf[1016] = 0xF3; buf[1017] = 0xA0; buf[1018] = 0x81; buf[1019] = 0xBF;
        memcpy(mem + 2048, buf, 1020);
        a[3] = 1020;
        assert(oxih_call(0, mem, 131072, a, 4, NULL, 0) == 0);

        // 1015 'c' + U+E007F (9-byte escape) = 1024 -> kept!
        memset(buf, 'c', 1015);
        buf[1015] = 0xF3; buf[1016] = 0xA0; buf[1017] = 0x81; buf[1018] = 0xBF;
        memcpy(mem + 2048, buf, 1019);
        a[3] = 1019;
        assert(oxih_call(0, mem, 131072, a, 4, NULL, 0) == 0);
    }

    oxih_micro_reset();
    free(mem);
    return 0;
}
"#;
    std::fs::write(dir.join("ba_harness.c"), harness).unwrap();

    let cc = std::env::var("OXI_CC")
        .or_else(|_| std::env::var("CC"))
        .unwrap_or_else(|_| "cc".into());
    let exe = dir.join("ba_chost");
    // Try compiling with UBSan first to catch NULL pointer arithmetic UB; fall back if libubsan absent.
    let mut cmd = Command::new(&cc);
    cmd.current_dir(&dir)
        .args(["-O2", "-Wall", "-Wextra", "-Werror", "-fsanitize=undefined", "-fno-sanitize-recover=all", "-I."])
        .args(["oxih_micro.c", "ba_harness.c", "-o"])
        .arg(&exe);
    let st = cmd.status().expect("cc");
    if !st.success() {
        let st2 = Command::new(&cc)
            .current_dir(&dir)
            .args(["-O2", "-Wall", "-Wextra", "-Werror", "-I."])
            .args(["oxih_micro.c", "ba_harness.c", "-o"])
            .arg(&exe)
            .status()
            .expect("cc");
        assert!(st2.success(), "cc failed for oxih_micro.c");
    }

    let out = Command::new(&exe).output().unwrap();
    assert!(
        out.status.success(),
        "ba_chost failed (status={:?}):\nstderr={}\nstdout={}",
        out.status,
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();

    // Verify unknown(99) exact parity with oxiscript_native_host
    let want_unknown = format!(
        "trap {}",
        oxiscript_native_host::describe_trap(&oxiscript_runtime::TrapCause::Unreachable, 99)
    );
    assert_eq!(lines[0], want_unknown, "unknown guest_raw format mismatch");

    // Verify the 3 boundary sanitized log lines match Rust's sanitize_log_bounded byte-for-byte
    let expected_1 = format!(
        "log 2 {}",
        oxiscript_abi::sanitize::sanitize_log_bounded(&format!("{}€", "a".repeat(1022)), 1024)
    );
    let expected_2 = format!(
        "log 2 {}",
        oxiscript_abi::sanitize::sanitize_log_bounded(&format!("{}\u{e007f}", "b".repeat(1016)), 1024)
    );
    let expected_3 = format!(
        "log 2 {}",
        oxiscript_abi::sanitize::sanitize_log_bounded(&format!("{}\u{e007f}", "c".repeat(1015)), 1024)
    );
    let log_lines: Vec<&str> = lines.iter().copied().filter(|l| l.starts_with("log 2 ")).collect();
    assert_eq!(log_lines.len(), 4, "expected empty + 3 boundary log lines, got: {log_lines:?}");
    assert_eq!(log_lines[0], "log 2 ");
    assert_eq!(log_lines[1], expected_1);
    assert_eq!(log_lines[2], expected_2);
    assert_eq!(log_lines[3], expected_3);

    let _ = std::fs::remove_dir_all(&dir);
}

/// BA-S3-05: Generator `micro.rs` and `script_h.py` code injection, path safety, timeout overflow,
/// symlink refusal, and deterministic output.
#[test]
fn ba_s3_05_generator_injection_paths_determinism_and_script_h() {
    let dir = scratch("ba05");
    let (w2c2, inc) = fake_w2c2(&dir);
    let wasm = simple_log_wasm();

    // 1. CMake injection characters in `include` path must be rejected (`$`, `\`, `;`, `"`, newline).
    for bad_inc in [
        "/tmp/evil${CMAKE_COMMAND}",
        "/tmp/evil$ENV{PATH}",
        "/tmp/trailing_slash\\",
        "/tmp/semi;colon",
    ] {
        let out = dir.join("bad_inc_out");
        let r = build_micro(&w2c2, Path::new(bad_inc), &wasm, &MicroOptions::default(), &out);
        assert!(r.is_err(), "include path `{bad_inc}` should be rejected");
    }

    // 2. Output `dir` containing `;` or `$` would inject into COMPILE_OPTIONS in main/CMakeLists.txt.
    for bad_dir_name in ["out;injected", "out$env"] {
        let bad_dir = dir.join(bad_dir_name);
        let r = build_micro(&w2c2, &inc, &wasm, &MicroOptions::default(), &bad_dir);
        assert!(r.is_err(), "output dir `{bad_dir_name}` should be rejected");
    }

    // 3. timeout_ms overflow in C (`OXI_MICRO_TIMEOUT_MS * 1000ULL`) must be rejected.
    let overflow_opts = MicroOptions {
        timeout_ms: u64::MAX,
        ..MicroOptions::default()
    };
    assert!(
        build_micro(&w2c2, &inc, &wasm, &overflow_opts, &dir.join("tovf")).is_err(),
        "timeout_ms=u64::MAX must be rejected before overflowing C * 1000ULL"
    );

    // 4. Symlink at `dir/main` must be refused so clear_matching cannot delete files outside `dir`.
    {
        let victim = dir.join("victim");
        std::fs::create_dir_all(&victim).unwrap();
        std::fs::write(victim.join("main.c"), "precious").unwrap();
        let sym_out = dir.join("sym_out");
        std::fs::create_dir_all(&sym_out).unwrap();
        std::os::unix::fs::symlink(&victim, sym_out.join("main")).unwrap();
        let r = build_micro(&w2c2, &inc, &wasm, &MicroOptions::default(), &sym_out);
        assert!(r.is_err(), "symlinked main/ directory must be rejected");
        assert_eq!(
            std::fs::read_to_string(victim.join("main.c")).unwrap(),
            "precious",
            "victim/main.c must not be deleted through symlink"
        );
    }

    // 5. Hostile export / import names in raw Wasm must be refused before any C is generated.
    {
        let hostile_exp = build_wat_module(&Wat {
            user: "(func (export \"foo\\\"; system(\\\"id\\\"); //\") (result i32) (i32.const 1))",
            ..Wat::default()
        });
        let err = build_micro(&w2c2, &inc, &hostile_exp, &MicroOptions::default(), &dir.join("hexp"))
            .expect_err("hostile export name must be rejected");
        assert!(err.contains("not a plain identifier"), "{err}");
    }

    // 6. Deterministic output + sorted glob + validated OXI_MICRO_TIMEOUT_MS in CMakeLists.txt.
    {
        let out1 = dir.join("det1");
        let out2 = dir.join("det2");
        let (real_w2c2, real_inc) = match Toolchain::discover_translator() {
            Ok((w, i, _)) => (w, i),
            Err(_) => (w2c2.clone(), inc.clone()),
        };
        build_micro(&real_w2c2, &real_inc, &wasm, &MicroOptions::default(), &out1).unwrap();
        build_micro(&real_w2c2, &real_inc, &wasm, &MicroOptions::default(), &out2).unwrap();

        let cmake1 = std::fs::read_to_string(out1.join("main/CMakeLists.txt")).unwrap();
        assert!(
            cmake1.contains("list(SORT OXI_WASM_SRCS)"),
            "main/CMakeLists.txt must sort OXI_WASM_SRCS for deterministic link order:\n{cmake1}"
        );
        assert!(
            cmake1.contains("MATCHES \"^[0-9]+$\""),
            "main/CMakeLists.txt must validate ENV{{OXI_MICRO_TIMEOUT_MS}} is digits only:\n{cmake1}"
        );

        for rel in [
            "CMakeLists.txt",
            "sdkconfig.defaults",
            "main/CMakeLists.txt",
            "main/main.c",
            "main/oxih_micro.c",
            "main/oxi_micro.h",
            "main/oxi_micro_hooks.h",
            "main/oxihost.h",
            "main/oxi_glue.c",
            "main/oxi.wasm",
            "main/oxi.h",
            "main/oxi.c",
        ] {
            let b1 = std::fs::read(out1.join(rel)).unwrap();
            let b2 = std::fs::read(out2.join(rel)).unwrap();
            assert_eq!(b1, b2, "non-deterministic output in {rel}");
        }
    }

    // 7. scripts/boards/esp32s3/script_h.py must reject C injection in --call name, f64 value, and > 8 args.
    {
        let script_py = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/boards/esp32s3/script_h.py");
        let out_c = dir.join("calls.c");
        for bad_args in [
            vec!["--call", "foo\",0,{}}; system(\"id\"); //"],
            vec!["--call", "ok", "f64:0};evil();"],
            vec!["--call", "ok", "f32:nothex"],
            vec![
                "--call", "ok", "i32:1", "i32:2", "i32:3", "i32:4", "i32:5", "i32:6", "i32:7",
                "i32:8", "i32:9",
            ],
        ] {
            let _ = std::fs::remove_file(&out_c);
            let st = Command::new("python3")
                .arg("-I")
                .arg(&script_py)
                .arg(&out_c)
                .args(&bad_args)
                .status()
                .expect("python3");
            assert!(
                !st.success(),
                "script_h.py accepted malicious/invalid args: {bad_args:?}"
            );
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// BA-S3-06: main_micro.c must fail closed if esp_timer_create or esp_timer_start_once fails
/// (never silently disable the wall-clock timeout).
#[test]
fn ba_s3_06_main_micro_timer_failure_is_fail_closed() {
    let main_c = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("host/main_micro.c"),
    )
    .unwrap();
    assert!(
        main_c.contains("esp_timer_start_once") && main_c.contains("!= ESP_OK"),
        "main_micro.c must check both esp_timer_create and esp_timer_start_once for != ESP_OK and fail closed"
    );
}
