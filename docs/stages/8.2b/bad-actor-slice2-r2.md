# 8.2b part 2: BAD ACTOR round 2 (the `fuel: on|off` scheme)

Date: 2026-12-09. Branch `ba-8-2b-r2`: 8.2b part 2 merged with `dev`, then with `boards-sim` (board simulators). Reviewer:
lead Claude (BAD ACTOR role).

Scope: the scheme after the first round ([bad-actor-slice2.md](bad-actor-slice2.md)). That covers:
- the native `fuel: on|off` option of D-50 as amended by the owner, with `off` the default;
- cost table v2, `meter::verify` and `meter::strip`, `oxi_fuel_enabled` and the cache separation;
- unlimited fuel, native housekeeping, and the `fuel: off` guards (wall clock, memory, C stack, OXS-W0431);
- the OxiPerf row `oxiscript-w2c2-fuel`;
- from `boards-sim`: `OXI_NATIVE_RUNNER`, `OXI_NATIVE_TIMEOUT_SCALE`, `oxi-native emit-c`.

The findings of round 1 (BA-2b2-01..09) were rechecked and none came back. The slice-1, slice-2, D-48 and
differential suites pass (see Tests).

Tests:
- `oxiscript/oxiscript-native/tests/bad_actor_8_2b_r2.rs`: the native tests skip cleanly without `OXI_W2C2_SRC`, and
  the `run_native` tests need no toolchain at all.
- `oxiscript/oxiscript-wasm/tests/bad_actor_8_2b_r2.rs`: needs no w2c2.

`r_*` tests reproduce a finding and pass once it is fixed. The C-driver tests were run against the unfixed driver
first, and both failed there. `probe_*` tests are attacks that held, or measurements.

Threat model: the program is hostile, whether it is OxiScript source or a `.wasm` handed to the native build. The
environment of a trusted launcher may be unusual (signal mask, resource limits), but it is not hostile. Anyone who
controls the environment of `oxi-native` already controls `PATH` and the C compiler.

## Merge of `boards-sim`

There was one conflict, in `oxi-native.rs`: `parse_args`/`ParsedArgs` and `--fuel-mode` on one side, the `emit-c`
subcommand on the other. Both were kept. `emit-c` now goes through the same module preparation as `build_exe`
(`tool::prepare`):
- **`--fuel-mode off`** (the default): an instrumented `.wasm` is verified and stripped, and the C gets
  `oxi_fuel_enabled = 0`.
- **`--fuel-mode on`**: only genuine meter output is accepted, and the C gets `oxi_fuel_enabled = 1`.
  - The firmware must then set the budget through `oxi_glue_budget_ptr` before each call.
  - The budget global starts at 0, so a firmware that never sets it (the minimal ESP32-S3 shim) traps `out_of_fuel` at
    once. That is fail-closed.
  - On a board, `fuel: off` is the useful mode until a shim drives the budget.

## Findings

| ID | Sev | Class | Status | Test |
|---|---|---|---|---|
| BA-2b2r2-01 | P1 | `emit-c` (from a branch without fuel modes) wrote any `.wasm` as it came: neither the verified metered module nor the stripped one, and forged counters were not refused. | fixed in the merge | `r_emit_c_honours_the_fuel_mode_and_leaves_no_stale_sources` |
| BA-2b2r2-02 | P2 | `emit-c` into a directory that already held output left the old run's w2c2 split files (`<prefix>.sNNNNNNNNNN.c`). The ESP-IDF build globs `*.c`, so it compiled stale sources. A symlink under a generated name was followed when writing, and a world-writable output directory was accepted. | fixed | same |
| BA-2b2r2-03 | P1 | The signal mask survives `exec`. A launcher with SIGALRM blocked disabled the wall clock, which is the only bound of a `fuel: off` build and of granted unlimited fuel: `spin` with `--timeout-ms 300` ran until killed from outside. Rust's `std::process::Command` on this toolchain does **not** reset the mask (checked: the child inherits `SigBlk` from the spawning thread), so `run_native` callers were exposed too. | fixed | `r_wall_clock_survives_an_inherited_blocked_sigalrm` |
| BA-2b2r2-04 | P1 | Under an inherited `ulimit -s unlimited`, the runaway recursion of a `fuel: off` build grew the C stack to 3 GB before the guard's exit 125. That 3 GB was the test's own `ulimit -v` cap; without a cap it grows until the machine runs out of memory. The memory limit of `fuel: off` did not hold. | fixed | `r_unlimited_stack_limit_is_capped` |
| BA-2b2r2-05 | P2 | `run_native` (library code) read `OXI_NATIVE_RUNNER` and `OXI_NATIVE_TIMEOUT_SCALE` itself, so any embedder could be redirected by its environment. A scale of `0` sent `--timeout-ms 0`, which means no clock for a `fuel: on` build; garbage silently meant `1`. | fixed | `r_runner_and_timeout_scale_are_explicit_script_fields` |
| BA-2b2r2-06 | P2 | `run_native` waited for the child with no deadline of its own. A child whose clock was defeated (BA-2b2r2-03) or a hung runner (QEMU) blocked the caller forever. | fixed | `r_run_native_kills_a_child_its_own_clock_did_not_stop` |
| BA-2b2r2-07 | P3 | The driver's `bench` mode accepted `--fuel-mode` without comparing it with the build, so a perf row could not assert the mode it reports. | fixed | `r_wall_clock_survives_an_inherited_blocked_sigalrm` (second half) |
| BA-2b2r2-08 | P2 (determinism, design) | The 512-frame depth counter bounds frames, not bytes. A metered module that keeps 3,000 values live per frame overflows wasmi's value stack after a few dozen frames (`trap OXS-E0421`), while the native `fuel: on` build returns a value. Same module, two transcripts. With larger frames the native side ends in exit 125 with no transcript line. | open, recommendation | `probe_large_frames_outrun_the_depth_counter` (pins the divergence) |
| BA-2b2r2-09 | P2 (cost) | The implementation note and the D-50 row quote about 1.42x. The owner's GitHub run of the same scheme measured 1.45x at OxiScript `opt 0` and 1.86x at `opt 1`. The cost sits in the per-call bookkeeping, not in per-block checks. | analysis and proposal below | `probe_where_native_metering_cost_goes` |
| BA-2b2r2-10 | P2 | Call sites did not check `b < 0`, so a loop-free recursive descent could run up to 511 frames (~16.7M units) past exhaustion before trapping at the deepest exit or depth guard (wasmi's 32x/100k backstop stopped it first). The call-site guard now combines `(depth >= 511) \| (b < 0)` in one register branch, bounding overrun to one linear segment per exhausted call (`COST_TABLE_VERSION` stays `2`: instruction costs and completing-call unit counts are unchanged). | fixed | `probe_loop_free_descent_overrun`, `r_loop_free_descent_overrun_is_bounded_to_one_segment` |
| BA-2b2r2-11 | P2 | `BuildOptions { fuel: true, checks: false }` built without runtime memory/table bounds checks (`W2C2_RUNTIME_CHECKS` off turns OOB accesses into C UB in hosting/untrusted mode). `build_exe` and `emit_c` now refuse `fuel && !checks` unless `BuildOptions::allow_unchecked_untrusted` is explicitly `true` (default `false`); `NativeExe` exposes `checked` / `is_checked()`. | fixed | `r_fuel_on_with_checks_false_is_refused_without_opt_in`, `fuel_on_with_checks_false_requires_allow_unchecked_untrusted` |
| BA-2b2r2-12 | P3 | A trap in the middle of a function (out of bounds, division by zero) reports the budget as of the last sync (function entry or the last call), not up to the trapping instruction. Both engines run the same module, so both report the same, lower number. | noted | none |
| BA-2b2r2-13 | P3 | `bench` mode of a `fuel: off` executable had no default wall clock when `--timeout-ms` was omitted (`install_signals(0)`). It now defaults to 60 s (`timeout_ms = 60000`), matching `run`. | fixed | `r_bench_fuel_off_gets_default_wall_clock` |
| BA-2b2r2-14 | P3 (test) | `bad_actor_8n_slice3_native` (from `dev`) built with `BuildOptions::default()`, which is `fuel: off` since D-50, and compared the result with fuel-counting wasmi. wasmi ran out of fuel on a Rust-crate call that ran to completion natively, so the suite failed after the merge. A differential test against wasmi must build with `fuel: on`. | fixed (test builds `fuel: on`) | `ba_8n3_rust_crates_identical_under_wasmi_and_w2c2` |

## Fixes

- **Driver (`oxihost.c`, `install_signals`):**
  - unblocks SIGALRM, SIGSEGV and SIGBUS (`sigprocmask(SIG_UNBLOCK)`);
  - installs the SIGALRM handler on the alternate stack, so an alarm that lands on a nearly full C stack still ends
    in 124, not 125;
  - lowers an *infinite* soft `RLIMIT_STACK` to 64 MiB, says so on stderr, and does this before reading the stack
    bounds. A finite limit the operator chose is kept (inform, don't forbid).
- **`bench`:** refuses a `--fuel-mode` that differs from `oxi_fuel_enabled`. OxiPerf now passes `--fuel-mode on` for
  `oxiscript-w2c2-fuel` and `off` for the other w2c2 rows. For `fuel: off` builds without `--timeout-ms`, `bench` now defaults to the same 60 s wall clock as `run` (BA-2b2r2-13).
- **Call-site meter guard (`meter.rs`, BA-2b2r2-10):** `emit_depth_guard_and_call` combines `(depth >= 511) | (b < 0)` in one register branch; the cold path runs `emit_check` first (`OXS-E0420` or unlimited refill) and traps `OXS-E0421` only when `depth >= 511`. `strip` pattern lengths (`CACHED_GUARD_PRE_LEN = 35`, `UNCACHED_GUARD_PRE_LEN = 37`) are updated accordingly; `COST_TABLE_VERSION` stays `2` because instruction weights and completing-call unit counts are unchanged.
- **Unchecked untrusted builds (`tool.rs`, BA-2b2r2-11):** `build_exe` and `emit_c` refuse `fuel: true` with `checks: false` unless `BuildOptions::allow_unchecked_untrusted` (default `false`) is explicitly set; `NativeExe` exposes `checked` and `is_checked()`.
- **`run_native`** (an interactive Ctrl-C of `oxi-native` no longer reaches the executable, which runs in its own
  process group and still ends at its own wall clock):
  - `Script::runner` and `Script::timeout_scale` are explicit fields.
  - `Script::with_board_env()` fills them from `OXI_NATIVE_RUNNER` / `OXI_NATIVE_TIMEOUT_SCALE` (`1..=1000`, anything
    else is an error). Only the `oxi-native` command line and the differential test harness call it.
  - The child runs in its own process group; 10 s after the run's timeout the whole group is killed (a runner's own
    children included), the exit code is then `None` and stderr says why.
  - The ARMv6 suite (`scripts/boards/run-armv6.sh suite`) keeps working through the harness opt-in. It was not rerun
    in this round, because the QEMU suites take 10-25 min.
- **`emit_c`:**
  - shares `prepare` with `build_exe`;
  - refuses an output directory that is not the user's own or is world-writable;
  - removes only its own earlier files (`oxi.wasm`, `oxi.c`, `oxi.h`, `oxi_glue.c`, `oxihost.c`, `oxihost.h`, and
    w2c2 split files) and refuses a non-regular file under those names.

## Attacks that held

- **Strip and verify.** `probe_strip_restores_the_uninstrumented_module_exactly` checks a program with loops,
  recursion, a call in a loop and a division, at opt 0 and 1, with the stub and with the linked `oxiscript-rc`
  runtime:
  - `strip(instrumented)` is byte-identical to the same program compiled with `instrument_fuel: false`, so strip
    removes neither too much nor too little;
  - a stripped module never verifies as metered.

  `probe_verify_refuses_user_code_that_touches_the_counters` takes genuine output, injects user code that resets
  `oxi_budget`, lowers `oxi_depth`, switches `oxi_unlimited` on, or only reads the budget, and checks that each one is
  refused.
- **Mode confusion.**
  - The cache key hashes the mode, and an entry records `fuel_mode`, which `entry_ok` checks next to the executable's
    hash.
  - `oxi_fuel_enabled` is compiled into the executable, and the driver refuses mismatches in both directions.
  - A forged or partial counter set is refused by `fuel: off` too, so it cannot be stripped into an unmetered build.
  - A `.wasm` exporting `oxi_budget` as a *function* is not taken for a counter (the inspection requires a global),
    and in `fuel: on` it fails `verify`.
  - Linker-level symbol collisions with `oxi_fuel_enabled` fail the link (fail-closed).

  Residual: a `Script` with `fuel_mode: None` does not assert the mode at run time. A hosting embedder builds with
  `BuildOptions::hosting()`, which decides the artifact, and should also set `fuel_mode: Some(true)`.
- **Counter arithmetic.**
  - `--fuel` and `--max-fuel` are `1..=i64::MAX`, the unlimited refill is `i64::MAX / 2`, and a single charge is at
    most 2^42.
  - The host's `charge` refuses `cur < need` before subtracting.
  - No path wraps the signed counter.
- **Unlimited fuel.**
  - A granted `@limits(fuel: "unlimited")` without a clock is refused (`decide`, `has_clock`).
  - The operator's `--unlimited-fuel` and every `fuel: off` run get 60 s when no timeout is given.
- **Transcript parity at exhaustion.** Out-of-fuel traps report the start budget on both engines, and host calls
  are checkpoints, so when the meter and wasmi's own backstop stop a call at different instructions the transcripts
  are still identical.

## Recommendation for BA-2b2r2-08

Make the frame bound a byte bound, decided at build or load time.

1. **Compute the frame size.** For every function, take `params + locals + max operand height` (values). Weight the
   depth guard by it: add `ceil(frame_values / 64)` instead of 1 at each call, with the limit scaled so that ordinary
   frames still allow 512 calls. The trap stays OXS-E0421 on every engine.
2. **Size the engines from it.** Give wasmi a value stack and the native guest a C stack (a guest thread with an
   explicit stack size) large enough for 512 frames of the module's largest frame. Refuse a module whose bound
   exceeds a fixed ceiling, with a reason code at load.

## Where the cost of `fuel: on` goes (BA-2b2r2-09)

**Generated code.** Read from the C that w2c2 generates for `fuel: on`.

A loop iteration costs one register subtraction per linear segment and one `b < 0` test at the loop header, with no
memory traffic. That matches the measurements: Mandelbrot and Sieve are about 1.0x.

A **call** to a non-import function costs:
- in the caller:
  - the depth guard: a compare, on a register when the depth is cached;
  - a store of the budget to the instance (`i->g13 = b`);
  - a store of `depth + 1`;
  - the call;
  - a store restoring the depth;
  - a reload of the budget;
- in the callee:
  - a load of the budget (and of the depth, when cached) in the prologue;
  - a `b < 0` test and a store of the budget at every exit.

That is 4 stores, 2-3 loads and 2 compares per call. The instance fields cannot stay in registers: linear memory is
accessed through `U8*`, which aliases everything, and the cold trap paths read the instance. For a getter or a small
method of Richards, Towers or Permute this doubles or triples the work of the call. The call-heavy workloads lead the
list (Richards 4.0x, Towers 3.75x, Permute 3.7x, DeltaBlue 3.25x).

`opt 1` raises the ratio (1.86x against 1.45x at `opt 0`) because the optimiser removes program work (retain/release
pairs, cursors), while the per-call bookkeeping stays the same. Neither the opt level nor the run of the 1.42x quoted by the
implementation note and the D-50 row (27 workloads) is recorded in the repository. It is consistent with the 1.45x at
`opt 0`. The 1.45x / 1.86x and the per-workload figures come from the owner's GitHub run, whose results are not in the
repository. **For the owner:** amend the D-50
row with both numbers; it is not edited here.

**Static shape.** From `probe_where_native_metering_cost_goes`:

| workload | opt | defined functions | leaf functions | direct call sites | to leaves | to branch-free leaves |
|---|---|---|---|---|---|---|
| awfy_richards | 0 / 1 | 209 | 32 | 890 / 807 | 109 | 87 |
| awfy_towers | 0 / 1 | 186 | 30 | 635 / 627 | 107 | 87 |
| awfy_deltablue | 0 / 1 | 254 | 41 / 42 | 1379 / 1076 | 144 / 148 | 87 |
| awfy_mandelbrot | 0 / 1 | 178 | 30 | 594 | 107 | 87 |

- A leaf makes no call and has no loop and no bulk or grow operation.
- About 87 of the leaf call sites are the linked runtime's own small helpers, the same in every program. None of the
  leaves is exported or in a table, so direct calls are their only entry.
- Static counts say nothing about how often a site runs. Before choosing among the proposals, add a dynamic call
  count per callee class: a counting pass over the stripped module, run on wasmi.

### Proposal: cheaper calls with the same safety argument

**A. Units unchanged, small.**
- **Change:** a call to a leaf callee keeps the depth *compare*, but drops the store of `depth + 1` and the restore.
- **Safety:**
  - Nothing below a leaf reads `oxi_depth`.
  - The frame count stays exactly as today, because the guard still refuses the call at 511, so wasmi's 512-frame
    parity holds.
  - Trap classification only tests `oxi_depth < 0`, which a leaf never writes.
- **Saving:** 2 of the 4 stores per leaf call.
- `meter::strip` must learn the shorter call-site form. `verify`'s equality argument is unchanged, because it
  re-instruments with the same rule.

**B. Units unchanged, medium: uninstrumented branch-free leaves.**
- **Change:** a leaf with no branch is one linear segment, so its cost C is exact and known at build time.
  - The meter leaves the body uninstrumented.
  - It adds C to the caller's pending segment at each direct call site.
  - It omits the caller's budget sync and reload around that call.
  - A leaf call is then a register compare and a call.
- **Safety:**
  - Units of every completed call are identical to today's.
  - The leaf's execution is bounded by its size: no loop, no call.
  - C enters the caller's `unchecked_cost`, so the 32,768-unit check interval still holds.
  - A leaf that is exported or in a table, or that calls an import, keeps an instrumented body, or gets an
    instrumented twin for those entries.
- **Behaviour change:** a trap inside such a leaf reports the caller's last synced budget. That is P3 reporting
  (BA-2b2r2-12), the same on both engines.

**C. Cost table v3: leaves with branches.**
- **Change:** charge the leaf's longest path at the call site.
- **Safety:** it over-charges and never under-charges, and it is deterministic. It does change the units, so it needs
  a cost-table version bump.

**D. Larger, proposal only: pass budget and depth as a parameter and an extra result of every internal function.**
- **Saving:** this removes all instance memory traffic from calls, and is the only one of the four that also helps
  non-leaf calls (Richards' `runTask` chains).
- **Cost:**
  - It needs multi-value results in w2c2, or a pointer to a stack slot instead.
  - Exports need wrappers.
  - It is a deeper change of the meter and of `strip`/`verify`.

A first step that is safe and small: A, then B for branch-free leaves only, each with the existing exact-cut-off
probes (`probe_at_the_limit_units_are_exact`) and the D-48 corpus as the gate. None of them is implemented in this
round.
