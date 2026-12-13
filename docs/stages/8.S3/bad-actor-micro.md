# BAD ACTOR round: stage 8.S3 "First board: ESP32" (simulator part)

Scope: `oxi-native build --target micro` (`micro.rs`), the C host (`oxih_micro.c`, `main_micro.c`), the board scripts
(`scripts/boards/run-esp32.sh`, `esp32s3/script_h.py`). Round 1 was done by Gemini Neon (adversarial tests and fixes),
round 2 is the independent Claude review (D-31: Gemini is never the only security auditor). Tests:
`oxiscript/oxiscript-native/tests/bad_actor_8_s3_micro.rs` (6 tests) and the `ba_*.oxs` programs in `scripts/boards/programs/`.
The default path of `oxiscript-native` (no board variables) is unchanged: the whole package test run is green.

## Findings (Neon)

| Id | Sev | Finding | Fix | Test / evidence |
|---|---|---|---|---|
| BA-S3-01 | P1 | Tail recursion (also mutual) compiled by GCC into a jump: no `__cyg_profile_func_enter` call, no stack check, no `W2C2_LOOP_START`, so a program could spin forever without the timeout or the guard ever running. | `-fno-optimize-sibling-calls` on the generated Wasm sources; the log host call re-checks `g_oxi_timed_out` after a write. | `ba_s3_01_*` (generated CMake). QEMU: `ba_mutual_tail.oxs` `exit=125` (stack guard), PC reference `exit=124` (timeout); both clean, a documented board difference. `ba_tail_spin.oxs`: see BA-S3-C03. |
| BA-S3-02 | P1 | A single C frame larger than the 8 KiB redzone jumps below `stack_base` before the hook runs: silent corruption or FreeRTOS panic. | Task stack 64 KiB, redzone 16 KiB; `--target micro` refuses (`OXS-E0434`) a function frame above 1024 values (512 at `-O0`); a bottom-of-stack canary is checked at the end (`exit=125`, `CRITICAL`). | `ba_s3_02_*`. QEMU after the fix: see BA-S3-C02 (Neon's pre-fix runs did not report a result). |
| BA-S3-03 | P1 | Pre-flight measured the heap before `StateStore`, the instance struct and tables were allocated; a module at `initial_pages=125` plus `host:state` plus a 10 000 element table made the Wasm allocator `abort()`; ESP-IDF also silently moved the table to internal RAM. | `oxih_open` and `oxi_glue_new` run before the measurement; the table byte budget (`OXI_MICRO_TABLE_BYTES`, 16 bytes per element) and 8 KiB headroom are part of the check; refusal is `OXS-E0409` before instantiation. | `ba_s3_03_*`. QEMU (Neon): an ad hoc module of this shape (not kept in the repo) was refused with `OXS-E0409` (free PSRAM 8374632, table 160000 bytes). The accepting edge is BA-S3-C07. |
| BA-S3-04 | P2 | C host hardening and parity: NULL linear memory with `len==0`/`len>0` (`region_ok` did not look at the pointer), no per-import arity check against the import kind (a forged import signature indexed `args[]`/`res[]` out of range), import table capped at 32 (micro refused modules the PC host accepts), `OXI_MAX_NEEDS` 16 vs 32, an unknown `guest_raw` printed through an out-of-range name table lookup guarded only by `<= 10`, a partial `oxih_open` failure left state allocated, UTF-8 decoder bounds written as `i + k >= len` (cannot wrap while `len` is capped by `OXI_MAX_HOST_PAYLOAD`, hardening only). | `region_ok` takes the memory pointer; `check_imp_arity`; dynamic import table (4096); `OXI_MAX_NEEDS` 32; `unknown(N)` text; every error path resets; `len - i < k`. | `ba_s3_04_*` compiles `oxih_micro.c` natively with `-Wall -Wextra -Werror` and UBSan and replays UTF-8 edges, the 1024-byte cut, C1/bidi, the 64-line and 16 KiB budgets, state quotas. QEMU: `ba_log_edge.oxs` transcript identical to PC (27 lines, `exit=0`). |
| BA-S3-05 | P2 | Generator: paths with `"`, `$`, `;`, backslash, backtick, NUL reach CMake; `OXI_MICRO_TIMEOUT_MS` from the environment unchecked (CMake injection into `-D...`); timeout above 2e9 ms overflows `* 1000ULL`; symlinked `main/` accepted; `--call` names and arguments of `script_h.py` written into C unchecked; `file(GLOB)` order not sorted (nondeterministic build). | `valid_cmake_path`, `MICRO_MAX_TIMEOUT_MS`, numeric check in CMake, symlink refusal, `IDENT_RE`/range/hex checks in `script_h.py`, `list(SORT ...)`. | `ba_s3_05_*` (injection, determinism of two generations, script_h rejects). |
| BA-S3-06 | P2 | `esp_timer_create` / `esp_timer_start_once` failure ignored: the program ran with no wall-clock limit. | Fail closed: `OXS-E0409`, `exit=1`. | `ba_s3_06_*`. |
| BA-S3-07 | P3 | `mem_internal=true` still wrote `CONFIG_SPIRAM_USE_MALLOC=y`, so the "internal" placement silently used PSRAM. | A separate sdkconfig profile. | `ba_s3_03_*` (step 3). Not run on QEMU. |
| BA-S3-08 | P3 | `run-esp32.sh`: the sentinel matched a program line (spoofing `OXI-ESP-DONE` from the guest), `grep -q` under `pipefail` got SIGPIPE. | Exact line match with `awk`; the transcript is cut between exact `BEGIN`/`DONE` lines. | `ba_log_edge.oxs` (the guest logs marker look-alikes; sanitised). |

## Claude review

Method: read the whole diff, checked each fix against its test, ran the not yet verified QEMU cases, then the package tests,
clippy and the whole QEMU suite.

* BA-S3-C01 (verified, no new hole): C host. Every guest pointer goes through `region_ok(mem, ptr, len, mem_len)` (64-bit sum, reserved low
  bytes, NULL memory), `len` is bounded by `OXI_MAX_HOST_PAYLOAD` before it, arity is checked before any `args[]`/`res[]` access, the import
  table is allocated for exactly `n_imps`, `handles` is bounded by `OXI_MAX_NEEDS == 32 == g_handles`. No unchecked guest pointer left.
* BA-S3-C02 (verified on QEMU, P1 closed): stack guard with the largest accepted frame. A generated function with 1015 `i64` locals loaded
  from linear memory (live across the recursive call; the ELF shows `entry a1, 0x1ff0` = 8176 bytes of real frame for 1015 values, 8 bytes per value; a version computing the locals from constants is
  rematerialised by GCC and has no frame, so it proves nothing) called with depth 10: `native stack overflow (OXS-E0421)`, `exit=125`, no
  canary breach, no panic. The cap of 1024 values is about 8 KiB against a 16 KiB redzone (2x margin at `-O1..-Oz`). The `-O0` cap of 512 values was NOT exercised on QEMU.
  Residual risk: the margin is empirical (bytes per value depend on GCC and on spills); a frame that is both close to the cap and has
  many temporaries at `-O0` is covered only by the factor-of-two. The end-of-run canary turns a missed breach into `exit=125` instead of silence.
* BA-S3-C03 (verified on QEMU): `ba_mutual_tail.oxs` and `ba_tail_spin.oxs` end `exit=125` on the board (stack guard) while the PC reference ends `exit=124`
  (timeout). Both are clean traps; the exit codes differ by design (the PC build has a deeper stack). The runner reports the mismatch,
  it is a documented board difference, not a hole.
* BA-S3-C04 (verified on QEMU): `ba_mem_8mib.oxs` (`@limits(memory: 8)` = 128 pages, board has 126): refused before instantiation
  (`memory request 8 MiB (128 pages) exceeds available PSRAM`, transcript `reject OXS-E0432`), PC runs it.
* BA-S3-C05 (verified by reading): `main_micro.c` stops and deletes the timer on the `done:` path that every outcome (including trap and rejection) reaches. No change.
* BA-S3-C06 (open, P3): `mem_internal=true` (BA-S3-07) is covered by a generator test only; no QEMU run (internal placement of a 64 KiB
  page needs a different sdkconfig and a separate build).
* BA-S3-C07 (verified on QEMU, the accepting edge of BA-S3-03): a module with `initial_pages=125` (8 192 000 bytes, no state, no table) against
  a largest PSRAM block of 126 pages passes the pre-flight with its 8 KiB headroom, instantiates (`pages=125/126`) and ends `exit=0`, no allocator abort.

No new defect was found that needed a code change in this round; the Neon fixes are complete for the cases above.

## QEMU evidence (ESP32-S3, 8 MB octal PSRAM, one run at a time)

| Program | Result |
|---|---|
| `ba_log_edge.oxs` | transcript identical to PC (27 lines, `exit=0`) (Neon) |
| `ba_oom_preflight.wasm` (125 pages + `host:state` + 10 000 element table) | refused `OXS-E0409` before instantiation (Neon) |
| `ba_mutual_tail.oxs` | `OXS-E0421` stack guard, `exit=125` (PC: 124) (Claude) |
| `ba_mem_8mib.oxs` | refused, 128 pages > 126 (Claude) |
| 1015-local frame (generated by a throwaway test), depth 10 | `OXS-E0421`, `exit=125`, no canary breach (Claude) |
| `ba_tail_spin.oxs` (`--timeout-ms 3000`) | `OXS-E0421`, `exit=125` (PC: 124) (Claude) |
| module with `initial_pages=125` | instantiates, `exit=0` (Claude) |
| `run-esp32.sh suite` (does not include the `ba_*` programs) | 20 runs, transcript identical to the PC reference in 19, one board-specific run (`too_much_memory_board`, `--allow-board-diff`), `exit=124` (spin) and `exit=125` (stack overflow) identical to PC; no regression (Claude) |
