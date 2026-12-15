# 8.S3 ESP32-S3 `--target micro` (QEMU simulator)

Date: 2026-12-13. Roadmap block: [8.S3](../../roadmap/oxiscript.md#s-8-s3) (D-27, D-28, D-36, D-48, Q-DX-7). Status: implemented and verified on Espressif's QEMU (`esp32s3` with 8 MB octal PSRAM); real hardware flashing, display/LCD, touch, GPIO, and Wokwi are out of scope here.

This document describes the complete `--target micro` firmware generator in `oxiscript-native`, replacing the manual `scripts/boards/esp32s3/` prototype from [simulators.md](simulators.md).

## 1. CLI shape: `oxi-native build --target micro`

`oxi-native` implements `oxi-native build FILE.(oxs|wasm) --target micro -o DIR`:

```text
oxi-native build FILE.(oxs|wasm) --target micro -o DIR [--opt 0|1|2|3|s|z] [--split N] [--unchecked] [--timeout-ms N] [--max-pages N] [--max-module-mib N]
```

**Why `--target micro` under `build` instead of a new subcommand:**
* Matches the target ordering in [D-28](../../roadmap/oxiscript.md#d-28) (`micro < device < web < server`) and the user-facing `oxi build --target <t>` convention.
* Keeps `oxi-native build` as the single artifact-producing verb (`--target native` emits a host executable; `--target micro` emits a complete ESP-IDF application directory), while `oxi-native emit-c` remains available as the low-level raw-C emitter.
* `run --target micro` and `--fuel-mode on` with `--target micro` are explicitly rejected (D-27 / D-28: `micro` builds without fuel; `run` requires a local host runner or board script).

**Generated ESP-IDF project layout (`oxiscript/oxiscript-native/src/micro.rs`):**
* `CMakeLists.txt` — top-level ESP-IDF project (`project(oxi_esp32s3)`).
* `sdkconfig.defaults` — ESP32-S3 N16R8 board profile (`CONFIG_IDF_TARGET="esp32s3"`, 4 MB flash, single large app partition, 8 MB octal PSRAM at 80 MHz, `CONFIG_SPIRAM_USE_MALLOC=y`, `CONFIG_SPIRAM_MALLOC_ALWAYSINTERNAL=4096`, `CONFIG_ESP_MAIN_TASK_STACK_SIZE=4096`, `CONFIG_ESP_TASK_WDT_EN=n`).
* `main/CMakeLists.txt` — component registration using `file(GLOB ...)` for `oxi.c` / `oxi.s*.c` and optional `oxi_test_calls.c`, `PRIV_REQUIRES esp_timer`, `-ffp-contract=off -fno-strict-aliasing`, `-DW2C2_RUNTIME_CHECKS=1` (unless `--unchecked`), and per-file `-finstrument-functions -include .../oxi_micro_hooks.h` on `OXI_WASM_SRCS` only.
* `main/main.c` (`host/main_micro.c`) — `app_main` allocates the guest task stack in internal DRAM, starts `oxi_task`, waits for `OXI-ESP-DONE` via task notification (so ESP-IDF's `Returned from app_main()` log never interleaves with the transcript), runs pre-flight memory checks, opens host capabilities, instantiates the module, invokes `oxi_init` (which executes the program's `main`), optionally runs `oxi_micro_run_calls` when `oxi_test_calls.c` is present for `--call` tests, runs the 3-step `deinit` sequence, and frees the instance. **No hardcoded call script is generated.**
* `main/oxih_micro.c`, `main/oxi_micro.h`, `main/oxi_micro_hooks.h`, `main/oxihost.h` — C host implementation and guard hooks.
* `main/oxi.wasm`, `main/oxi_glue.c`, `main/oxi.h`, `main/oxi.c` / `main/oxi.s*.c` — vetted (and meter-stripped if needed) Wasm module, glue, and `w2c2` C output.

`scripts/boards/run-esp32.sh prog` invokes `oxi-native build "$F" --target micro -o "$B"` directly, optionally writes `main/oxi_test_calls.c` via `scripts/boards/esp32s3/script_h.py` only when `--call` arguments are passed, builds with `idf.py`, boots QEMU, and compares exit code and transcript against the PC reference.

## 2. C host for `micro` (`oxih_micro.c`)

`oxih_micro.c` replaces `scripts/boards/esp32s3/main/oxih_min.c` and implements `oxihost.h` in C without Rust:

* **`host:log@1`:** Full UTF-8 decoding and validation (`trap OXS-E0423 host_bad_argument` on invalid UTF-8, out-of-bounds/low-memory region `< 1024`, payload `> 64 KiB`, or `level` outside `0..=255`), capability handle verification (`trap OXS-E0424 host_denied host:log@1.write`), exact parity with `oxiscript_abi::sanitize::sanitize_log_bounded` (escaping C0, DEL, C1, bidi overrides/isolates, invisible format characters, and Unicode line/paragraph separators while preserving `U+200C` ZWNJ and `U+200D` ZWJ), 1024-byte bounded output without splitting UTF-8 characters or escape sequences, and per-turn budget (`64` lines and `16 KiB` per turn).
* **`host:state@1`:** In-RAM `StateStore` matching `StateLimits::default()` (`256` keys, `64 KiB` namespace quota, `256`-byte max key, `16 KiB` max string, `256` open slots) and Rust status codes (`0` OK, `1` `BUFFER_TOO_SMALL`, `2` `DENIED`, `16` `NOT_SET`, `17` `TYPE_MISMATCH`, `18` `LIMIT`). `watch` callbacks are refused at build/open time (no scheduler pump on `micro` yet).
* **Unsupported host interfaces:** Refused at build time by `inspect::check_supported_micro` (and `oxi-native` compilation against `micro_provided_interfaces()`) with a clear error naming the interface and stating that `--target micro` supports `host:log@1` and `host:state@1` only; `oxih_open` also refuses any other interface fail-closed at run time.

## 3. No-fuel execution guards (8.2b / D-48)

Per D-27/D-28/D-50, `--target micro` compiles without in-module fuel counters (if an input `.wasm` is metered, `prepare_micro` verifies it with `meter::verify` and strips it with `meter::strip` before `w2c2`):

* **Infinite-loop wall-clock timeout (`OXS-E0443`, exit `124`):** `main_micro.c` starts a one-shot `esp_timer` (`OXI_MICRO_TIMEOUT_MS`, default `60000` ms, overridable via `--timeout-ms`). Its callback sets `volatile int g_oxi_timed_out = 1`. `oxi_micro_hooks.h` overrides `W2C2_LOOP_START` (which `w2c2` emits at every `loop` header) to branch to `oxi_micro_timeout_trap()`, and `__cyg_profile_func_enter` checks `g_oxi_timed_out` on generated function entry as well. On timeout, `oxi_micro_timeout_trap()` clears `g_oxi_timed_out` and `longjmp`s back to `run_guarded`, printing `oxiesp: wall-clock timeout (OXS-E0443)` and setting `oxiesp: exit=124`. Clearing `g_oxi_timed_out` and `g_oxi_stack_limit` before `oxi_glue_free` ensures `m3_oxiFreeInstance` (which is also in `OXI_WASM_SRCS`) never re-traps outside `run_guarded`.
* **Native stack overflow guard (`OXS-E0421`, exit `125`):** `app_main` allocates the `64 KiB` (`65536`-byte) task stack explicitly in internal DRAM via `heap_caps_malloc(..., MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT)` and `xTaskCreateStatic`, so its exact lowest stack address is known. `g_oxi_stack_limit` is set to `stack_base + 16384` (`OXI_STACK_REDZONE = 16384` bytes, BA-S3-02). `OXI_WASM_SRCS` is compiled with `-finstrument-functions`, and `__cyg_profile_func_enter` compares `esp_cpu_get_sp()` against `g_oxi_stack_limit`. When `sp < g_oxi_stack_limit`, `oxi_micro_stack_trap()` clears `g_oxi_stack_limit` and `longjmp`s cleanly back to `run_guarded`, reporting `oxiesp: native stack overflow (OXS-E0421)` with `oxiesp: exit=125` and **no FreeRTOS stack-canary panic**. Note: this protects against recursion across Wasm functions; a single C function whose frame exceeds the redzone would jump below `stack_base` before the hook runs, so `--target micro` additionally refuses (`OXS-E0434`) a function frame above 1024 values (512 at `-O0`), see `bad-actor-micro.md`. The task also checks a canary at the stack bottom at the end of the run (`exit=125`, `CRITICAL`).

## 4. Memory placement and pre-flight checks

* **Default placement:** Wasm linear memory is placed in **PSRAM by default** (`MicroOptions::mem_internal = false`, `CONFIG_SPIRAM_USE_MALLOC=y` with `CONFIG_SPIRAM_MALLOC_ALWAYSINTERNAL=4096`), keeping internal DRAM free for FreeRTOS stacks, small host state, and DMA.
* **Pre-instantiation check (preventing `w2c2` `abort()` on OOM):** Before `oxi_glue_instantiate` (since `w2c2`'s `wasmMemoryAllocate` calls `abort()` if `calloc` returns `NULL`), `main_micro.c` queries `heap_caps_get_free_size` and `heap_caps_get_largest_free_block` for `MALLOC_CAP_SPIRAM` (or `MALLOC_CAP_INTERNAL`), computes `board_max_pages = min(OXI_MICRO_MAX_PAGES, largest_block / 65536)`, checks `@limits(memory: N)` against `board_max_pages` (printing a human-readable diagnostic and `reject OXS-E0432` when exceeded), and checks `oxi_initial_pages` and `need_bytes + 4096 <= largest_block` (printing a human-readable diagnostic and `reject OXS-E0409` when exceeded).
* **Runtime growth clamp:** After instantiation, `oxi_glue_clamp_memory(inst, eff_max_pages)` caps `memory.grow` to `min(@limits(memory), board_max_pages)`; exceeding it triggers `trap OXS-E0425 unreachable guest=out_of_memory`.
* **Fuel `@limits` note:** If a module embeds `@limits(fuel: ...)` or `@limits(pump_fuel: ...)`, `main_micro.c` emits `oxiesp: warning[OXS-W0431]: fuel not enforced in this micro build` (matching `fuel: off` native PC builds) while still enforcing `@limits(memory: ...)`.

## 5. Verification results (QEMU ESP32-S3 vs PC reference)

All runs below executed sequentially under Espressif QEMU (`esp32s3`, 8 MB octal PSRAM) via `scripts/boards/run-esp32.sh` and compared line-for-line against `oxi-native run` on PC (with `oxi-native run --fuel-mode on --fuel 50000000 --diff` confirming `wasmi` == `x86 native` parity on non-timeout runs):

### 5.1 `board_smoke.oxs` and 8 OxiPerf workloads

| Program / workload | Calls | Transcript lines | Exit (PC / ESP32-S3) | Parity result |
|---|---|---|---|---|
| `scripts/boards/programs/board_smoke.oxs` | `main` only (no `--call` harness) | 3 | `0 / 0` | Identical to PC |
| `board_smoke.oxs` (non-trapping batch) | `fibo 20`, `divide 7 2`, `cycle 100`, `words 50`, `sorted 200`, `wrapAdd`, `sumDiff`, `third 10` | 11 | `0 / 0` | Identical to PC |
| `board_smoke.oxs` (4 trap runs) | `divide 1 0`, `at 5`, `checkedAdd i32::MAX+1`, `mulDiv` | 3 / 3 / 3 / 4 | `0 / 0` | Identical to PC (`div_by_zero`, `guest=bounds`, `int_overflow`, `f64` inf) |
| `bench/oxiperf/suites/awfy_mandelbrot/main.oxs` | `run(50)` | 2 (`ret run i32:15`, `deinit live=0`) | `0 / 0` | Identical to PC |
| `bench/oxiperf/suites/awfy_sieve/main.oxs` | `run(10)` | 2 (`ret run i32:6690`, `deinit live=0`) | `0 / 0` | Identical to PC |
| `bench/oxiperf/suites/sort/main.oxs` | `run(500)` | 2 | `0 / 0` | Identical to PC |
| `bench/oxiperf/suites/tree/main.oxs` | `run(6)` | 2 | `0 / 0` | Identical to PC |
| `bench/oxiperf/suites/matmul/main.oxs` | `run(12)` | 2 | `0 / 0` | Identical to PC |
| `bench/oxiperf/suites/map_set/main.oxs` | `run(200)` | 2 | `0 / 0` | Identical to PC |
| `bench/oxiperf/suites/string_template/main.oxs` | `run(100)` | 2 | `0 / 0` | Identical to PC |
| `bench/oxiperf/suites/json_tokenize/main.oxs` | `run(50)` | 2 | `0 / 0` | Identical to PC |

### 5.2 New feature test programs in `scripts/boards/programs/`

| Program | Scenario tested | Observed ESP32-S3 QEMU output / exit | Parity result |
|---|---|---|---|
| `state_smoke.oxs` | `host:state@1` (`open`, `set/get_i64`, `set/get_f64`, `read_str`/`write_str`, `NOT_SET` `16`, `TYPE_MISMATCH` `17`, `LIMIT` `18` on `17 KiB` string, `300`-byte key, empty key, and `256` slots) | 13 transcript lines (`log 2 ok 21`, ..., `log 2 opened 251 full 0`, `deinit live=0`), `exit=0` | Identical to PC |
| `log_smoke.oxs` | `host:log@1` sanitizer (ESC, NUL, BEL, DEL, C1 `\x9b`, bidi `\u{202e}`/`\u{2066}`, ZWNJ/ZWJ preservation, UTF-8, `1024`-byte truncation, `64`-line per-turn budget) | 65 transcript lines (`log ...` x 64 + `deinit live=0`), `exit=0` | Identical to PC |
| `spin_loop.oxs` (`--timeout-ms 500`) | Infinite `while (true)` loop stopped by `esp_timer` + `W2C2_LOOP_START` | `log 2 before spin`, `oxiesp: wall-clock timeout (OXS-E0443)`, `exit=124` | Identical to PC (1 line, `exit=124`) |
| `stack_overflow.oxs` | Unbounded recursion stopped by `-finstrument-functions` + `OXI_STACK_REDZONE` | `log 2 before recurse`, `oxiesp: native stack overflow (OXS-E0421)`, `exit=125` (no FreeRTOS panic) | Identical to PC (1 line, `exit=125`) |
| `too_much_memory.oxs` | `@limits(memory: 64)` exceeding both PC (16 MiB default) and ESP32-S3 PSRAM (8 MB) | `oxiesp: memory request 64 MiB (1024 pages) exceeds available PSRAM (126 pages max, largest block 8257536 bytes)`, `reject OXS-E0432`, `exit=0` | Identical to PC (1 line, `exit=0`) |
| `too_much_memory_board.oxs` | `@limits(memory: 16)` fitting PC default (16 MiB) but exceeding ESP32-S3 8 MB PSRAM (`--allow-board-diff`) | PC: `log 2 ran on pc`, `deinit live=0`; ESP32-S3: `oxiesp: memory request 16 MiB (256 pages) exceeds available PSRAM (126 pages max, largest block 8257536 bytes)`, `reject OXS-E0432`, `exit=0` | Expected board-specific `OXS-E0432` rejection |
| `oom_grow.oxs` | `@limits(memory: 2)` runtime growth via repeated string doubling past 32-page ceiling | `log 2 before grow`, `trap OXS-E0425 unreachable guest=out_of_memory` (`pages=23/32`), `exit=0` | Identical to PC (2 lines, `exit=0`) |

## 6. Size table (Q-DX-7; QEMU / linker measurements, not real board)

> **Note:** All firmware and heap numbers below come from ESP-IDF v5.5.6 (`idf.py size` / `oxi_esp32s3.bin` linker output) and Espressif QEMU (`esp32s3`, 8 MB octal PSRAM). They are **not** measurements on physical hardware; flash/heap calibration on a real N16R8 board remains pending hardware arrival.

| Workload | `.wasm` (bytes) | `app .bin` (bytes) | Flash Code (bytes) | Flash Data (bytes) | Static DIRAM (bytes) | Static IRAM (bytes) | Free internal RAM (before -> instantiate -> end, bytes) | Free PSRAM (before -> instantiate -> end, bytes) | Wasm pages (init / peak / max) |
|---|---:|---:|---:|---:|---:|---:|---|---|---|
| `board_smoke` (`main` only) | 80,376 | 447,136 | 306,730 | 62,308 | 64,359 | 16,384 | `325,207 -> 324,883 -> 324,883` | `8,386,156 -> 8,255,080 -> 8,189,544` | `2 / 3 / 126` |
| `awfy_mandelbrot 50` | 79,049 | 426,592 | 286,886 | 61,740 | 64,231 | 16,384 | `325,335 -> 325,011 -> 324,975` | `8,386,156 -> 8,255,080 -> 8,255,080` | `2 / 2 / 126` |
| `awfy_sieve 10` | 78,756 | 426,720 | 286,998 | 61,756 | 64,231 | 16,384 | `325,247 -> 324,923 -> 324,923` | `8,386,156 -> 8,255,080 -> 8,189,544` | `2 / 3 / 126` |
| `json_tokenize 50` | 80,298 | 460,048 | 320,174 | 61,900 | 64,231 | 16,384 | `325,335 -> 325,011 -> 325,011` | `8,386,156 -> 8,255,080 -> 8,189,544` | `2 / 3 / 126` |
| `state_smoke` | 84,014 | 457,120 | 315,998 | 63,156 | 64,263 | 16,384 | `325,215 -> 324,891 -> 316,519` | `8,386,156 -> 8,243,556 -> 8,046,948` | `2 / 5 / 126` |
