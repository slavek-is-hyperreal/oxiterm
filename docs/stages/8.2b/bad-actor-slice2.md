# 8.2b slice 2: BAD ACTOR report (D-48 fuel in native code)

Date: 2026-12-09. Branch `ba-8-2b-slice2` on top of `gemini-8-2b-slice2`. Reviewer: lead Claude (BAD ACTOR role).
Tests: `oxiscript/oxiscript-native/tests/bad_actor_8_2b_slice2.rs` (`r_*` = a finding, `probe_*` = an attack that held),
`oxiscript/oxiscript-wasm/tests/meter_d48.rs` (`verify_accepts_only_genuine_meter_output`, cost table v2).

Threat model: the program (OxiScript source, or a `.wasm` handed to `oxi-native` / the runtime) is hostile. It wants
unbounded CPU, to run past its `@limits`, or to make the D-48 unit count differ between wasmi and native w2c2.

## Findings

| ID | Sev | Class | Status | Test |
|---|---|---|---|---|
| BA-2b2-01 | P0 | Native build of a module without `oxi_budget`/`oxi_depth` ran with no fuel at all (fail-open: only a wall clock, and the C driver's default is none). wasmi metered the same module with its own fuel. | fixed | `r_native_refuses_a_module_without_fuel_counters` |
| BA-2b2-02 | P0 native / P2 wasmi | Executors trusted counters the module brings itself: a hand-made `oxi_budget` export that is never charged, or genuine meter output with an edited block cost, ran unmetered natively; on wasmi it ran to the 32x backstop and reported `fuel spin 0`. | fixed natively; wasmi residual (below) | `r_native_refuses_forged_fuel_counters`, `verify_accepts_only_genuine_meter_output` |
| BA-2b2-03 | P1 | Bulk memory operations had a flat cost (`memory.copy`/`fill`/`init` 4, `memory.grow` 16) whatever the length. An ordinary OxiScript program copying a 4 MiB string in a loop did about 600x the native work per unit, and wasmi's per-byte fuel (the backstop) stopped it first: 3,677,197 units on wasmi against 10,000,000 natively at the trap. | fixed | `r_bulk_memory_work_is_charged_by_length` |
| BA-2b2-04 | P1 | Function entry did not pay for zeroing its declared locals (wasmi charges `ceil(n/8)`, native C zeroes them too): a call to a function with thousands of locals cost a few units, and wasmi's backstop fired first at a different unit count. | fixed | `r_function_entry_pays_for_its_locals` |
| BA-2b2-05 | P2 | Cost table v1 made `local.set`, `local.tee`, `drop` and `nop` free, so a body of them did unbounded work per unit (any module put through the meter; compiler output rarely). | fixed (table v2) | `r_every_executed_instruction_costs_at_least_one_unit`, `cost_table_has_version_and_deterministic_block_costs` |
| BA-2b2-06 | P2 | Native deinit gave its three steps `max(pump_fuel, fuel)` (30M by default); `Runtime::deinit` gives each the per-call budget. A graph released at deinit trapped on wasmi and finished natively. | fixed | `r_native_deinit_uses_the_per_call_budget` |
| BA-2b2-07 | P3 | `oxi-native run --fuel 0` (or a value above `i64::MAX`, also `--max-fuel`) was accepted by the Rust CLI, which built the executable before the C driver refused the value. | fixed | `r_cli_rejects_out_of_range_fuel` |
| BA-2b2-08 | P3 | The C driver's operator switch `--unlimited-fuel` without `--timeout-ms` had no wall clock; the runtime forces 60 s (`Limits::unlimited_wall_micros`). | fixed | `r_native_unlimited_fuel_keeps_a_wall_clock` (ignored by default: waits 60 s) |
| BA-2b2-09 | P1 | After a successful call the runtime runs host housekeeping (drains the deferred destruction queue, steps the cycle collector; never charged to the guest). The native driver has none, so later guest calls pay for the queue themselves: after dropping a 25,000-node list a small call used 277,982 units natively against 2,862 on wasmi, and deinit ran out of fuel only natively. | **open** | `r_native_housekeeping_matches_the_runtime` (ignored, documented) |

## Fixes

* **Cost table v2** (`oxiscript-wasm/src/cost.rs`, `COST_TABLE_VERSION = 2`). Only `block`, `loop`, `else` and `end` are
  free. `nop`, `drop`, `local.set`, `local.tee` now cost 1, like every other executed instruction.
* **Length-dependent charges** (`meter.rs`, `emit_dynamic_charge`). Before `memory.copy`, `memory.fill` and `memory.init`
  the meter charges `len >> 6` units, and before `memory.grow` it charges `pages << 10`. That is wasmi's own default of
  64 bytes per fuel, so wasmi's fuel never outruns the budget on bulk work.
  * The check is inline: the length goes into one scratch `i32` local that the meter appends to the function. It is not a
    helper call, because a helper call would add a Wasm frame and break the 512-frame parity with wasmi.
* **Entry charge for locals.** A function's first block pays `ceil(declared_locals / 8)`. It is charged even when the
  function starts with a `loop`, so it is paid once per call and never per iteration.
* **Hardening.** The meter refuses operators it does not understand as control flow (exceptions, GC branches,
  `call_ref`), and code after the end of a body, instead of metering them wrongly. No engine of the ABI enables them.
* **`meter::verify`** (BA-2b2-02) works in four steps:
  1. Strip the meter's sequences, the scratch local and the two trailing counter globals and exports.
  2. Validate the stripped module. This means it cannot refer to the counters or the scratch local.
  3. Re-instrument it.
  4. Accept only a byte-identical result.

  Soundness rests on that equality, not on the stripper: anything accepted *is* meter output. `oxiscript_native::build_exe`
  calls it after the loader preflight and before the build cache is consulted, so a cached executable cannot skip it.
  Modules without counters are refused (fail-closed). The hand-made modules of `bad_actor_8_2b.rs` now go through the
  meter like compiled programs.
* **Native driver** (`oxihost.c`):
  * every deinit step gets the per-call budget;
  * `--unlimited-fuel` without `--timeout-ms` gets 60 s.
* **CLI** (`oxi-native`): `--fuel` and `--max-fuel` take `1..=i64::MAX`, checked before anything is built.

## Residual risks

* **BA-2b2-09 (open, P1 for D-48).** The native driver needs the runtime's housekeeping policy
  (`Runtime::maybe_collect_cycles`: `drain_pending`, step sizing, cooldown and backoff, `GC_FUEL_PER_UNIT`) run between
  calls with the same budgets. Until then, per-call units can differ natively in any program whose turn leaves deferred
  destruction or collector candidates, and a trap can move from one call to another. Results of programs that stay well
  inside their budget are unaffected (the existing corpus differential passes). Porting the policy exactly is a design
  task of its own (abi.md section 4), so it was not attempted in this round.
* **BA-2b2-02 on wasmi (P2).** `oxiscript-runtime` still believes a module's own `oxi_budget` for reporting
  (`last_fuel_used`, pump accounting) and for its exhaustion. CPU stays bounded: wasmi's fuel is a backstop at 32x the
  budget (at least 100,000) and the wall clock stays. A hand-made module can therefore under-report its units, and run up
  to 32x its budget.
  * Every production path (OxiTerm page scripts, the playground, `oxi run` of a source file) compiles the source itself,
    so the counters there are the meter's.
  * Closing this for raw `.wasm` loads means running `meter::verify` (or the meter itself) in the runtime's loader. That
    needs `wasm-encoder` and a second `wasmparser` version in the runtime, which matters for the browser build. Left to
    the lead.
* **wasmi's own stack limits (P3, untested here).**
  * `Limits::max_recursion_depth` is configurable on wasmi, while the in-module limit is fixed at 512. An embedder that
    lowers it gets wasmi's `stack_overflow` before the in-module one.
  * wasmi's value stack (`max_stack_height`, 256K values) can overflow before 512 frames when every frame holds hundreds
    of locals, and the native C stack can likewise run out first.
  * A probe with a 600-local OxiScript recursion stalled the LTO build for minutes and was dropped. It is worth a
    hand-made metered module later.
* **Tables.** `table.fill`/`table.copy`/`table.init`/`table.grow` keep a flat cost of 4: tables are small and bounded by
  the loader. Note only.

## Attacks that held

* **Exact cut-off.** `probe_at_the_limit_units_are_exact`: for a linked list, a bulk copy, a 509-deep recursion and a
  `local.tee` loop, the units N a call needs succeed identically on both engines at fuel N, and fail with the identical
  `out_of_fuel` transcript at N - 1. There is no backstop firing first, no off-by-one in the check, and no charge placed
  after its block.
* **Charge placement.** Loop back-edges, `br_table` targets and post-`if` continuations are all charged on entry to the
  block they start. Every reachable cycle pays at least 1. The budget global starts at 0 (fail-closed), uses signed
  checks only, and never wraps: the start value is at most `i64::MAX / 2` for unlimited, and every charge is at most
  2^42.
* **Call depth.** The existing tests (`r_native_moderate_recursion_gives_the_same_result`, 510 / 511 / 600 frames, with
  log lines) still pass. Because both engines execute the same in-module guard, wasmi's own 512-frame limit is never the
  one that fires for metered code.
* **Host calls.** `host_call_fuel` and `len / bytes_per_fuel` are charged in the same order on both sides, before
  argument validation.
* **Earlier fixes.** The existing slice-1 BAD ACTOR suite, the D-48 corpus (AWFY, std, opt 0 and opt 1) and the
  differential suite pass with table v2.

## Static metering overhead (no benchmarks)

`probe_static_metering_overhead` counts the instructions of the metering sequences in compiled OxiPerf workloads: block
charges are 12 instructions each, bulk length charges 20, depth guards 16. See the numbers in the stage report of the
lead's merge. The table-v2 changes add no dynamic instructions to ordinary blocks: they change the constants of the
existing charges. The extra code is one 20-instruction check per bulk operation site and nothing per function entry
(the locals charge is folded into the first block's constant).
