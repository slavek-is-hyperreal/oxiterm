# 8.2b slice 2: deterministic in-module fuel and `@limits` in native code (D-48)

Date: 2026-12-08. Roadmap block: [8.2b](../../roadmap/oxiscript.md#s-8-2b) (D-44, D-48). Status: host/w2c2 fuel metering & `@limits` enforcement done; `--target micro --board esp32s3` and playground board switch deferred (section 6).

Slice 1 compiled Core Wasm through `w2c2` to C without fuel metering (`runaway` stopped only by `--timeout-ms`) and ignored `@limits` requests natively. Slice 2 moves fuel counting directly into the compiled Wasm module so **every** engine (`wasmi`, `wasmtime`, native `w2c2`) executes the exact same basic-block budget decrements and consumes the exact same unit counts.

## 1. Compiler cost table and Wasm instrumentation

| Piece | Where | Purpose |
|---|---|---|
| Single versioned Wasm cost table | `oxiscript/oxiscript-wasm/src/cost.rs` | Defines `COST_TABLE_VERSION = 1` (version 2 after BAD ACTOR: no free instructions except block structure, bulk ops by length, locals at entry; see `bad-actor-slice2.md`), `op_cost(&Operator)`, and `block_cost(&[Operator])`. Structural delimiters (`block`, `loop`, `else`, `end`) and local-write/drop plumbing (`local.set`, `local.tee`, `nop`, `drop`) cost `0`; basic ALU (including mul, f32/f64 add/sub/mul), loads/stores, branches, `local.get`/globals/consts cost `1`; int div/rem and `call` cost `2`; `call_indirect` and float div/sqrt/min/max/rounding cost `3`; bulk memory/table ops cost `4`; `memory.grow` costs `16`. |
| Linear-region Wasm instrumentation | `oxiscript/oxiscript-wasm/src/meter.rs` | Enabled by `CompileOptions::instrument_fuel` (default `true`; set to `false` only in `tests/golden.rs` to keep uninstrumented codegen shape dumps). Runs after `cx.assemble()` and `link::merge()` so user functions, compiler helpers/wrappers, and statically linked `oxiscript-rc` (and `rust-bridge`) functions are all metered under the same cost table and guarded by the same 512-frame `oxi_depth` call counter. Uses a function-local `i64` budget register, branch-free linear segment subtraction (`b -= cost`), and cold `b < 0` checks at loop headers, exits, and entry traps. |
| Optional ABI global exports | `oxiscript/oxiscript-abi/src/exports.rs` | Adds `exports::BUDGET = "oxi_budget"` (`(mut i64)`, initialized fail-closed to `0`) and `exports::DEPTH = "oxi_depth"` (`(mut i32)`, `MAX_RECURSION_DEPTH = 512`). |

In the initial basic-block scheme, every basic block emitted a 12-instruction sequence reading and writing the `$oxi_budget` global twice per block, which measured `1.909x` slower on average natively (`3.75x` on `lib_stackblur`, `3.15x` on `awfy_richards`, `2.75x` on `awfy_cd`, `1.01x` on `awfy_mandelbrot`) because `-fno-strict-aliasing` prevented C compilers from hoisting `i->g_oxi_budget` into a register across linear-memory stores.

To eliminate global memory traffic and per-block branches from hot loops while keeping exact deterministic unit counts under `COST_TABLE_VERSION = 2`:

1. **Function-local budget & depth registers:** Each function loads `oxi_budget` into a local `i64` variable `$b` in its prologue (`global.get $oxi_budget; local.set $b`) and synchronizes `$b` back to `$oxi_budget` only at `call` / `call_indirect`, `return` / `return_call` / `return_call_indirect` / reachable body `end`, and traps. Functions with `>= 2` non-import calls or any non-import call inside a loop also cache `oxi_depth` and `oxi_depth + 1` in `i32` locals at entry; single cold call sites (e.g. `oxi_trap` in bounds checks) touch `oxi_depth` only inside the cold branch.
2. **Branch-free linear segment subtraction & region-boundary checks:** Instead of checking at every basic block (`if`/`else`/`br_if`/untargeted `block`), each linear segment emits only `local.get $b; i64.const C; i64.sub; local.set $b` (4 Wasm ops, 1 register `sub` in native code, no branches or globals). Untargeted `Block` boundaries merge into the enclosing linear segment.
3. **Single comparison + cold trap path:** `local.get $b; i64.const 0; i64.lt_s; if; i64.const -1; global.set $oxi_budget; unreachable; end` (8 ops) is placed only at `loop` headers (once per iteration), function exits (`return`/`return_call`/`unreachable`/body `end`), `memory.grow`, before `global.set` on first entry, at `32_768`-unit intervals for huge synthetic acyclic blocks, and inside the cold `depth >= 511` trap path at call sites. Because `$oxi_budget` starts in `0..=i64::MAX` (`budget.min(i64::MAX as u64)`), signed subtraction never wraps, stack height stays untouched, and exhaustion stores `-1` and traps `unreachable` with `oxi_trap_kind = 0` so both runtimes classify it as `OXS-E0420 out_of_fuel`.

### Static metering instruction counts (before vs after)

Measured with `oxiscript_native::bad_actor_8_2b_slice2::probe_static_metering_overhead` across the full linked Wasm modules (`oxiscript-rc` included; `meter` = `total - stripped` for the new scheme):

| Workload | Before total (meter, %) | After total | Program ops | After meter (%) | Budget `global.get`/`set` (before -> after) | Depth `global.get`/`set` (before -> after) |
|---|---|---|---|---|---|---|
| `awfy_sieve` | `80,048` (`52,088`, `65.1%`) | `63,446` | `27,954` | `35,492` (`55.9%`) | `6,952 / 3,425` -> `801 / 2,378` | `1,869 / 1,246` -> `242 / 1,869` |
| `awfy_richards` | `90,582` (`60,696`, `67.0%`) | `73,541` | `29,880` | `43,661` (`59.4%`) | `7,824 / 3,861` -> `1,043 / 3,019` | `2,502 / 1,668` -> `283 / 2,502` |
| `lib_stackblur` | *(not in pre-patch probe)* | `75,729` | `32,823` | `42,906` (`56.7%`) | `-> 923 / 3,049` | `-> 258 / 2,202` |

Other probed workloads (after): `awfy_mandelbrot` `63,467` (`55.7%`, was `80,122` / `64.9%`), `awfy_bounce` `64,838` (`56.3%`, was `81,569` / `65.2%`), `awfy_list` `64,554` (`56.7%`, was `81,004` / `65.5%`), `sort` `64,733` (`56.0%`, was `81,510` / `65.1%`), `map_set` `73,722` (`57.0%`, was `91,984` / `65.5%`). Crucially, the remaining `global.get`/`set` instructions live at call boundaries and cold trap paths; hot loops without calls now execute **zero** `global.get`/`global.set` instructions and **one** `b < 0` comparison per iteration.

## 2. Relation to `wasmi` fuel and housekeeping

* **`oxiscript-runtime` (`wasmi`):** When the loaded module exports `oxi_budget`, `Instance::invoke` sets `oxi_budget` before entry and reads `start_budget - remaining` after return/trap as the authoritative budget count (`last_fuel_used()`, `TrapInfo::fuel_used`). Host capability imports (`host.rs::charge`) deduct `host_call_fuel`, `bytes / bytes_per_fuel`, and `take_fuel_cost()` from `oxi_budget` first. `wasmi`'s internal fuel stays active on the `Store` solely as a wall-clock interrupt timer (`WALL_FUEL_SLICE = 10_000` / `UNLIMITED_FUEL_SLICE = 2_000_000` for `call_wall_micros`) and a `32x` defensive safety backstop against malformed external inputs; legitimate compiled modules always exhaust `oxi_budget` first. Uninstrumented raw WAT test modules (without `oxi_budget`) keep using `wasmi` fuel directly.
* **Housekeeping (`collect_step`, `drain_pending`):** `invoke_internal_args` sets `oxi_budget` to the step's planned backstop (`units * GC_FUEL_PER_UNIT * 4 + GC_STEP_FUEL_BASE`, where `GC_FUEL_PER_UNIT = 500`) and reads deterministic `spent` from `oxi_budget` while keeping `last_fuel_used` untouched (`fixes_link2::collector_step_fuel_per_unit_stays_under_the_backstop` passes).
* **`oxiscript-perf` (`Wt`):** Initializes `oxi_budget` to `i64::MAX / 4` before `oxi_init` and `run` so benchmark measurements do not trip `0` initial fail-closed budget.

## 3. Native path (`w2c2`), `@limits`, and bounded runaway termination

* **Host-call fuel, call-depth, housekeeping & trap decoding (`oxiscript-native-host`):** `oxihost` adds `oxih_set_budget_ptr`, `oxih_reset_budget`, `oxih_set_depth_ptr`, `oxih_reset_depth`, `oxih_take_fuel_used`, `oxih_t_fuel`, `oxih_resolve_limits`, and the shared incremental housekeeping entry points (`oxih_hk_init`, `oxih_hk_begin`, `oxih_hk_step`, `oxih_reset_internal_budget`, `oxih_take_internal_fuel_used`, driven by `oxiscript_runtime::Housekeeping` so native `--call` turns run the exact same deferred-destruction drain, step escalation, cooldown, and backoff policy as `Runtime::maybe_collect_cycles`, without charging the guest call; BA-2b2-09). `trampoline` charges `host_call_fuel`, `len / bytes_per_fuel`, and capability `take_fuel_cost()` against `*budget_ptr` in the exact same order as `oxiscript-runtime/src/host.rs`, trapping via `OXS-E0420 out_of_fuel` on exhaustion. `oxih_t_trap` maps `(TRAP_UNREACHABLE, guest_raw == 0, *depth_ptr < 0)` to `TrapCause::StackOverflow` (`OXS-E0421 stack_overflow`) and `(TRAP_UNREACHABLE, guest_raw == 0, *budget_ptr < 0)` to `TrapCause::OutOfFuel` (`OXS-E0420 out_of_fuel`).
* **`@limits` / `[limits]` enforcement (ABI 3.7):** `glue.rs` emits manifest limit constants (`oxi_req_has_fuel`, `oxi_req_fuel`, `oxi_req_has_pump_fuel`, `oxi_req_pump_fuel`, `oxi_req_has_memory_mib`, `oxi_req_memory_mib`) plus `oxi_glue_has_budget`, `oxi_glue_budget_ptr`, `oxi_glue_has_depth`, `oxi_glue_depth_ptr`, `oxi_glue_has_collector`, `oxi_glue_collect_step`, and `oxi_glue_collect_stat`. Before instantiation, `oxihost.c` calls `oxih_resolve_limits`, which calls `oxiscript_runtime::decide` directly — sharing the exact `PolicyMode::{Refuse, GrantLess, Grant}`, `max_fuel`, `max_pages`, and `allow_unlimited` + clock safety logic (refusing ungranted/excess requests with `reject OXS-E0432` before allocation). Build-time `loader_preflight` keeps `ignore_limit_requests: true` + 1-fuel init cap so building binaries that request higher `@limits` succeeds at compile time while enforcement occurs at runtime.
* **Bounded infinite-loop termination time:** With finite default fuel (`10_000_000` units/call, where each tight loop iteration costs ~4–6 units), a native infinite loop exhausts `oxi_budget` in under ~10 ms (far below the 20 s test timeout and without waiting for `--timeout-ms`) and terminates cleanly (`exit 0`, transcript line `trap OXS-E0420 out_of_fuel`). Under `--unlimited-fuel` or granted `@limits(fuel: "unlimited")`, `--timeout-ms` (`SIGALRM`, exit `124`) still enforces the wall-clock ceiling.

## 4. CLI flags & test runner controls

`oxihost.c`, `oxi-native`, and `oxiscript_native::Script` support:
* `--fuel N`, `--max-fuel N`, `--max-pages N`, `--timeout-ms N`
* `--limits-mode refuse|grant-less|grant`, `--allow-unlimited`, `--unlimited-fuel`, `--ignore-limits`
* `--report-fuel` (prints `fuel <phase> <units>` matching `wasmi` `run_reference`)

## 5. Verification highlights

* `oxiscript-wasm`: `meter_d48` (cost table version, `oxi_budget` / `OXS-E0420`, `opt 0`/`opt 1` result preservation), `golden` (unchanged codegen shapes), `diff` (3000 random IR programs), `bad_actor_8g_*`, `programs*`, `corpus`, `targets`.
* `oxiscript-runtime`: `runtime`, `limits_8lim`, `bad_actor_8r`, `bad_actor_8lim`, `bad_actor_nofuel`, `sec_8sec`.
* `oxiscript-lower` (`--release`): `fixes_link2` (collector step backstop, OOM recovery, `bl2_08_stable_sort_fuel_stub_vs_linked`), `perf_8perf` (`opt_differential_linked`, `opt_differential_linked_debug`, `sort_30k_fuel`, `fuel_table_stub_linked_opt0_opt1`), `limits_8lim`.
* `oxiscript-native`: `fuel_d48` (corpus AWFY + `std` differential `opt 0`/`opt 1` fuel parity, native runaway `OXS-E0420`, `@limits` enforcement, and strict `-Wall -Wextra -Werror` C compilation + execution of `oxihost.c` + `oxi_glue.c` + `liboxiscript_native_host.a`), `bad_actor_8lim` (`bad_actor_8lim_differential_reference_applies_the_request` updated for 8.2b part 2 `@limits` enforcement on both engines), `differential`, `bad_actor_8_2b`. Note: in environments without `OXI_W2C2_SRC`, tests requiring the external `w2c2` translator print `SKIPPED` for the `w2c2` binary step while `wasmi`, `oxiscript-wasm`, `oxiscript-runtime`, `oxiscript-lower`, and the direct `cc` C-driver/glue harness still execute and verify end-to-end.

## 6. Deferred items from D-48

* `--target micro --board esp32s3` flash/RAM budget emulation report ("fits / does not fit" statically against board memory map) and the playground board-target toggle.
* Remaining slice 1 items outside fuel (`bad_actor_8_2b` N11 strict raw-NaN bit canonicalization, `8.Mem` micro target calibration; N5 deterministic 512-frame depth counter is now implemented and `r_native_moderate_recursion_gives_the_same_result` is enabled).
