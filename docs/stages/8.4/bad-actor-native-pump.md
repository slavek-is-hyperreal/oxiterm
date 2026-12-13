# BAD ACTOR round: Native Async Scheduler Pump (`oxiscript-native` / `w2c2`, stage 8.4)

Adversarial review and fixes for the native async scheduler pump introduced in commit `7733751` (branch `gemini-native-pump`): `oxiscript-native` (`glue.rs`, `inspect.rs`, `run.rs`, `tool.rs`, `bin/oxi-native.rs`, `host/oxihost.{h,c}`) and `oxiscript-native-host` (`src/lib.rs`), evaluated against the `wasmi` reference runtime (`oxiscript-runtime`: `Runtime::pump`, `Runtime::deliver`, `Runtime::tick`, `Runtime::deinit`, `host.rs`, `Capability::is_event_valid`).

Severity: **P1** memory corruption / UB / escape; **P2** `wasmi == native` discrepancy, limit bypass, lost event/release, wrong fuel or turn count; **P3** hardening, resource leaks, CLI consistency.

## Findings

| Id | Sev | Where | What | Status |
|---|---|---|---|---|
| BA-NP-01 | P1 | `oxiscript-native-host/src/lib.rs` (`prepare_cb_delivery`, `oxih_call`) | `prepare_cb_delivery` copied `Str`/`Bytes` payloads into guest scratch memory **before** validating remaining callback args, `max_args`, `out_args != NULL`, or callback export existence (corrupting guest scratch on dropped events); empty payloads bypassed `RESERVED_LOW_BYTES`, 8-byte alignment, `SCRATCH_MIN_CAP`, and `scratch_ptr + scratch_cap <= mem_len` checks; `oxih_call` truncated `mem_len as usize` on 32-bit targets. | fixed |
| BA-NP-02 | P2 | `oxiscript-native-host/src/lib.rs` (`pump_advance`), `oxiscript-native/host/oxihost.c` (`run_pump_once`), `glue.rs` | `pump_advance` incremented `delivered` (and `released`) **before** the guest entry ran, and `oxihost.c` ignored `c.rc != 0` from `oxi_glue_call_cb`. An event for a non-existent `cb:` export corrupted scratch, ran `oxih_begin_turn()`, falsely set `oxih_pump_did_work() == 1`, left `dropped_events == 0`, and caused a spurious extra `oxi_tick` turn compared to `wasmi`'s `Runtime::deliver`. | fixed |
| BA-NP-03 | P2 | `oxiscript-native-host/src/lib.rs` (`trampoline`) | `IdlRet::Result(Some(IdlTy::Str \| IdlTy::Bytes))` (e.g. `host:state.read_str`) omitted the `len / bytes_per_fuel` output payload fuel charge present in `oxiscript-runtime/src/host.rs`, causing `wasmi` vs native `--report-fuel` and `pump_fuel` turn-slicing divergence (`wasmi 19041` vs `native 19029` on a 100-byte `read_str`). | fixed |
| BA-NP-04 | P2 | `oxiscript-native-host/src/lib.rs` (`oxih_open_clock`, `oxih_resolve_limits`, `pump_advance`) | `pump_advance` gated `pump_wall_micros` behind `st.use_pump_wall &&`, which is `false` whenever `--virtual-clock` is set — silently disabling the 50 ms `pump_wall_micros` cap under `--virtual-clock` + `--unlimited-fuel` (and under `fuel: off` + `--virtual-clock`) even though `oxih_resolve_limits` and `run_reference` intentionally keep it active. | fixed |
| BA-NP-05 | P2 | `oxiscript-native-host/src/lib.rs` (`oxih_timer_after_turn`), `oxiscript-native/src/run.rs` (`pump_after_turn`) | When `pump()` did 0 work and `oxi_tick(now_ms)` ran parked tasks (e.g. after exhausting `oxi_init`'s 64-poll drain) that queued a `host:state` watcher event or closure release and returned `-1`, the loop saw empty pre-tick queues and exited (`OXI_TURN_DONE`), silently dropping `state.watch` callbacks (or jumping virtual time before delivering them). | fixed |
| BA-NP-06 | P2 | `oxiscript-native/host/oxihost.c` (`run_pump_loop`), `oxiscript-native/src/run.rs` (`pump_after_turn`) | On the real clock, every 50 ms idle sleep chunk looped back to invoke `pump()` + `oxi_tick()` and incremented `turns++`, so waiting 300 ms with `--max-pump-turns 4` succeeded on `--virtual-clock` (2 turns) but failed with `error OXS-E0427` on real clock (6+ spurious turns). | fixed |
| BA-NP-07 | P2 | `oxiscript-native-host/src/lib.rs` (`oxih_open_clock`), `oxiscript-native/host/oxihost.c` (`make_instance`, `open_host`, `install_signals`, `run_mode`, `bench_mode`), `bin/oxi-native.rs` | FFI `oxih_open_clock` dereferenced NULL `needs`/`handles`/`imp_*` arrays (SIGSEGV) and panicked (`rc = 100`) on `n_needs > MAX_NEEDS`; `oxihost.c` did not check `oxi_glue_new() == NULL`, `oxi_n_needs > 64`, or `setitimer(...) != 0`, and leaked `inst` / `g_bench_inst` / `ns` on exit/error paths; `oxi-native` accepted `--max-pump-turns > i32::MAX` while `oxihost.c` rejected it. | fixed |

## Details

### BA-NP-01: Scratch corruption on dropped callbacks and incomplete scratch validation

- **Repro (fails without fix):** `oxiscript-native-host/tests/bad_actor_native_pump.rs::ba_np_01_prepare_cb_delivery_does_not_corrupt_scratch_or_accept_bad_region` queues a `host:state@1` `OnChange` event carrying `"secret_key"` and calls `oxih_pump_begin` with `max_args = 2`, `out_args = NULL`, out-of-bounds `(64000, 4096)` in a 65536-byte memory, and invalid scratch regions `(16, 4096)`, `(1025, 4096)`, `(1024, 64)`. Without the fix, guest scratch memory at `1024` was overwritten with `"secret_key"` despite the event being dropped, and out-of-bounds / unaligned / low-memory scratch regions were accepted.
- **Fix:** `prepare_cb_delivery` now performs pure validation first — checking `out_args != NULL`, callback export registration, argument count/types, `max_args`, and `validate_scratch` (`!mem.is_null()`, `scratch_ptr >= RESERVED_LOW_BYTES`, `scratch_ptr % 8 == 0`, `scratch_cap >= SCRATCH_MIN_CAP`, `u64::from(scratch_ptr) + u64::from(scratch_cap) <= mem_len.min(1u64 << 32).min(usize::MAX as u64)`, and payload length `<= HOST_PAYLOAD_MAX.min(scratch_cap)`). `std::ptr::copy_nonoverlapping` executes only after all checks pass. `oxih_call` also checks `usize::try_from(mem_len)` before forming a slice.

### BA-NP-02: Missing `cb:` export, premature `delivered` count, and ignored `c.rc`

- **Repro (fails without fix):**
  - `oxiscript-native/tests/bad_actor_native_pump.rs::ba_np_02_c_driver_missing_state_cb_export_no_spurious_turn_or_scratch_write` links real `oxihost.c`, generated `oxi_glue.c` (with `cb:` exports stripped so `oxi_glue_call_cb` returns `1`), and `liboxiscript_native_host.a`. Before the fix, the transcript was `["log 2 tick=1 scratch0=0x6d", "log 2 tick=2 scratch0=0x6d"]` — proving both scratch overwrite (`0x5a` -> `'m'`) and a spurious 2nd `oxi_tick` turn due to `delivered == 1`.
  - `oxiscript-native-host/tests/bad_actor_native_pump.rs::ba_np_02_missing_cb_export_and_step_rc_do_not_credit_delivered` tests both `oxih_set_cb_exports` pre-filtering and `oxih_pump_step_rc(..., last_rc = 2, ...)`.
- **Fix:**
  - `glue::generate` now emits `oxi_n_cbs` and `oxi_cb_names[]`; `oxihost.c` registers them via `oxih_set_cb_exports` in `open_host`. `prepare_cb_delivery` rejects unregistered `cb:` exports before touching scratch or returning `OXI_PUMP_CALL`.
  - `PumpTurn` tracks `in_flight: Option<PendingPumpOp>` instead of incrementing `delivered`/`released` eagerly. `oxih_pump_step_rc` credits `delivered`/`released` and fuel only when `last_rc == 0`, incrementing `dropped_events` otherwise (with `oxih_pump_step` kept as a `last_rc = 0` ABI wrapper). `oxihost.c` passes `c.rc` (and `1` when `!oxi_glue_has_release(inst)`). `oxih_t_trap` clears `pump_turn` and `pump_cb_name`.

### BA-NP-03: Missing output `Str`/`Bytes` fuel charge (`host:state.read_str`)

- **Repro (fails without fix):**
  - `oxiscript-native-host/tests/bad_actor_native_pump.rs::ba_np_03_read_str_output_payload_charges_fuel` expects `300` fuel (`200` `host_call_fuel` + `1600 / 16 = 100`), got `200` before the fix.
  - `oxiscript-native/tests/bad_actor_native_pump.rs::ba_np_03_diff_read_str_fuel_parity` (`wasmi == w2c2`) failed with `wasmi Some("fuel init 19041") / native Some("fuel init 19029")` (missing `2 * (100 / 16) = 12` fuel across the out-buffer size-probe and copy calls).
- **Fix:** Added `charge(st, u64::from(len) / st.limits.bytes_per_fuel.max(1))?;` in `oxiscript-native-host/src/lib.rs::trampoline` matching `oxiscript-runtime/src/host.rs` line 412.

### BA-NP-04: `pump_wall_micros` disabled under `--virtual-clock` + `--unlimited-fuel`

- **Repro (fails without fix):** `oxiscript-native-host/tests/bad_actor_native_pump.rs::ba_np_04_virtual_clock_unlimited_fuel_still_enforces_pump_wall_micros` opens with `virtual_clock = 1`, resolves `unlimited_fuel = 1`, arms two 0 ms timers, sleeps 65 ms after delivering the first callback, and asserts `oxih_pump_step` returns `OXI_PUMP_DONE` (50 ms wall cap). Before the fix it returned `OXI_PUMP_CALL` (2).
- **Fix:** `oxih_open_clock` sets `limits.pump_wall_micros = 0` when `virtual_clock != 0`; `oxih_resolve_limits` clears `eff.pump_wall_micros` only when `!st.use_pump_wall && !eff.unlimited_fuel && fuel_enabled != 0`; `pump_advance` enforces `lim.pump_wall_micros > 0` directly without the redundant `st.use_pump_wall &&` gate.

### BA-NP-05: Events/releases queued inside `oxi_tick` dropped on 0-work pump turns

- **Repro (fails without fix):** `oxiscript-native/tests/bad_actor_native_pump.rs::ba_np_05_state_watch_triggered_from_oxi_tick_is_delivered` registers `state.watch`, performs 70 sequential `pause()` awaits so `main` resumes inside `oxi_tick(0)` on a 0-work pump turn, and calls `state.set_i64(slot, 42)`. Before the fix, both `run_reference` and native exited early with `["log 2 after_set"]`, silently losing `"log 2 watched:tick_key=42"`.
- **Fix:** `oxih_timer_after_turn` calls `refill_queues(st)` when a turn looks quiescent; if any capability queued events or releases during `oxi_tick`, it returns `OXI_TURN_CONTINUE` without exiting or advancing the virtual clock. `run_reference::pump_after_turn` performs the matching quiescent `rt.pump()` probe (without changing `oxiscript-runtime`) when within `max_turns`.

### BA-NP-06: Real-clock 50 ms idle sleep chunks burned `max_pump_turns`

- **Repro (fails without fix):** `oxiscript-native/tests/bad_actor_native_pump.rs::ba_np_06_real_clock_sleep_chunks_do_not_burn_max_pump_turns` runs `await timer.sleep_async(300u32)` with `max_pump_turns = Some(4)` under both virtual and real clock. Before the fix, real clock failed with `["error OXS-E0427", "deinit live=0"]` while virtual clock succeeded with `["log 2 woke300", "deinit live=0"]`.
- **Fix:** Both `oxihost.c::run_pump_loop` and `run.rs::pump_after_turn` loop 50 ms sleep chunks until the wakeup deadline is reached (or a timer becomes due), without calling spurious `oxi_tick()` entries or incrementing `turns`.

### BA-NP-07: C host & FFI hardening (NULL checks, `n_needs`, `setitimer`, memory leaks, CLI range)

- **Repro (fails without fix):**
  - `oxiscript-native-host/tests/bad_actor_native_pump.rs::ba_np_07_open_clock_validates_null_pointers_and_max_needs` crashed with `SIGSEGV` (signal 11) on `needs == NULL` with `n_needs == 1`, and panicked (`rc = 100`) on `n_needs == 33 > MAX_NEEDS`.
  - `oxiscript-native/tests/bad_actor_native_pump.rs::ba_np_02_and_07_c_driver_missing_cb_export_and_instance_free` failed because `run_mode` never called `oxi_glue_free(inst)`.
  - `oxiscript-native/src/bin/oxi-native.rs::tests::fuel_mode_defaults_off_and_accepts_on_off` verified `--max-pump-turns 2147483648` is rejected to match `oxihost.c` (`0..=2147483647`).
- **Fix:** Validated `n_needs <= MAX_NEEDS` and non-null pointer arrays in `oxih_open_clock`; checked `oxi_n_needs <= 64`, `oxi_glue_new() != NULL`, and `setitimer(...) == 0` in `oxihost.c`; freed `inst` / `g_bench_inst` / `ns` on every exit path in `run_mode` and `bench_mode`; clamped `--max-pump-turns` in `oxi-native.rs` to `0..=2147483647`.

## Attacked without a finding (covered by probes)

All of the following adversarial scenarios were tested with real `w2c2 == wasmi` differential builds in `oxiscript-native/tests/bad_actor_native_pump.rs` and passed:

- **`memory.grow` in a callback before delivering a `Str` payload via scratch** (`probe_np_memory_grow_in_callback_before_str_scratch_delivery`): Callback #1 allocates 64 × 2048 `i32` arrays (~512 KiB, forcing `w2c2` `realloc` of `m0->data`), then Callback #2 receives `"beta_key_after_memory_grow"` via guest scratch — `oxi_glue_scratch` refreshes `mem` and `mem_len` after every guest entry and transcripts match `wasmi` line-for-line.
- **Re-entrant callback queueing new host events** (`probe_np_reentrant_watcher_callback_and_turn_bound`): a `host:state` watcher writing its own watched key executes one hop per pump turn (never looping inside a single pump) and stops cleanly at `--max-pump-turns` (`OXS-E0427`) identically on `wasmi` and `w2c2`.
- **Same-deadline timer tie-breaking, cancellation with `defer`, and `OXS-E0427` followed by `--call` + `--deinit`** (`probe_np_same_deadline_order_mid_pump_cancel_and_e0427_deinit`): 20 timers with identical 5 ms deadlines fire in strict `(deadline_ms, seq)` order on both virtual and real clocks; hitting `OXS-E0427` followed by `--call ping` and `--deinit` runs `main`'s `defer` and ends with `deinit live=0` identically on both engines.
- **`max_events_per_pump` (256) release slicing & `max_pending_releases` (1024) overflow** (`probe_np_release_queue_slicing_and_e0429_queue_full`): 300 replaced watcher closures slice across pump turns cleanly; 1100 replacements in one turn trap identically with `trap OXS-E0429 queue_full`.
- **`fuel: off` native async builds with timers, `@limits` warning, and infinite timer callback timeout** (`probe_np_fuel_off_with_timers_and_timeout`): `fuel: off` builds emit `warning[OXS-W0431]` for `@limits(fuel: ..., pump_fuel: ...)`, run timers to `deinit live=0` on both virtual and real clocks, and terminate an infinite loop inside a timer callback via `ITIMER_REAL`/`SIGALRM` with exit code `124`.

## Claude review (independent security audit, D-31)

Reviewer: Claude (second auditor after the Gemini Neon round). Reference: `oxiscript-runtime` (`Runtime::pump`, `deliver`, `invoke`, `tick`, `deinit`). Scope: the host side (`oxiscript-native-host/src/lib.rs`), the C driver (`host/oxihost.c`), the generated glue (`glue.rs`).

### Verification of the Neon fixes

| Fix | How verified | Result |
|---|---|---|
| BA-NP-01 (P1, scratch validated before any copy) | Two reverts, each in a scratch edit restored afterwards, test `ba_np_01_prepare_cb_delivery_does_not_corrupt_scratch_or_accept_bad_region`: (a) bounds half: `validate_scratch` forced to `true`; (b) ordering half: payload copy moved above the `cb_exports`/`out_args` checks | (a) fails ("scratch region extending past mem_len must be rejected"); (b) fails ("dropped event must not overwrite guest scratch memory", `ba_np_02_missing_cb_export_...` fails too). Both pass with the fix. Code read: `copy_nonoverlapping` runs only after `validate_scratch` (alignment, `>= RESERVED_LOW_BYTES`, `>= SCRATCH_MIN_CAP`, `ptr + cap <= mem_len` in u64), payload length `<= HOST_PAYLOAD_MAX.min(cap)`; the destination is always inside `mem[0..mem_len]`. |
| BA-NP-02..07 | Code read against `Runtime::pump`/`deliver`; all their regression tests run with the real w2c2 translator | Sound. Order of release/event alternation, `first`, `ev_n` counted before delivery and not for invalid events, `max_events_per_pump`, `pump_fuel`, drop counting all match `Runtime::pump`. |

Test run (real translator, `OXI_REQUIRE_W2C2=1`, `cargo test --release -p oxiscript-native -p oxiscript-native-host`): 133 passed, 0 failed (4 ignored by design). `cargo clippy -p oxiscript-native -p oxiscript-native-host --all-targets -- -D warnings`: clean.

### Hunt: areas checked without a finding

- Guest-controlled pointers/lengths: every `Str`/`Bytes` argument and out-buffer goes through `region()` (checked add, `mem.len()`), payload sizes through `max_host_payload`; no new unchecked guest pointer reaches Rust. `oxih_call` slices are built from the glue's own arrays and `usize::try_from(mem_len)`.
- `memory.grow` during a callback: `oxi_glue_scratch` is re-read before every `oxih_pump_step_rc`, and the payload is copied inside `pump_advance`, with no guest code running between the read and the copy, so no stale pointer is used.
- Re-entrancy: `pump_advance` runs inside the `RefCell` borrow but never calls guest code or the trampoline; events queued from a callback stay in the capability until the next `refill_queues` (same as `Runtime::pump`).
- Size math in `oxihost.c`: `cb_args[16]` is bounded by `max_args`, `oxi_n_needs` is checked against `g_handles`, no allocation sizes are computed from guest values.
- `OXS-E0427` / turn counting / idle sleeping: `turns` is incremented exactly once per `(pump, tick)` pair, sleeping does not burn turns; matches the reference loop.
- Resource handling: `cb_exports`, `pump_cb_name` (CString lives until the next advance, the C side only uses it during the call), `pump_turn` cleared by trap.

### Observations (P3, not changed; reference quirks or hostile-module-only)

- BA-NP-C01 (P3, reference quirk, not fixed): in `Runtime::pump` an event dropped by `deliver` still executes `spent += last_fuel_used` with the previous entry's value (nothing was invoked); the native pump adds nothing, so with a tiny `pump_fuel` the next event could be delivered one pump earlier. Reachability checked with a failing-first differential attempt (hand-edited module with the `cb:` export stripped): both engines refuse such a module at load (`OXS-E0406`, "export missing (an imported function takes this callback)"), and the loader validates the exact signature of every `cb:` export. The remaining drop causes need an event that breaks the IDL: payload above `HOST_PAYLOAD_MAX` (the shipped capabilities cannot produce it: state keys are at most 256 bytes, timer callbacks carry no payload) or a wrong argument count. So it is reachable only through an embedder's custom capability that violates its own IDL; no test can be written against the shipped host. Left as is: replicating a stale counter would copy a reference bug; if the owner wants bit-identical slicing for custom capabilities, fix it in the reference first (use the fuel of the entry that actually ran).
- BA-NP-C02 (closed, not an issue): `oxi_scratch_ptr`/`oxi_scratch_cap` are re-read from the exported globals on every delivery (wasmi reads them once at build). The loader requires them to be immutable (`ExportKind::Global`, `g.mutability() != want_mut` is refused in `load.rs`), so the values never change and both engines see the same scratch; the per-delivery re-validation is only defence in depth. `oxi_glue_call_cb` drops (rc 1/2) a delivery whose export is missing or mismatched, which the loader already excludes.
- Idle `--timeout-ms` is the process-wide `ITIMER_REAL` (exit 124) while the reference harness reports `trap OXS-E0428 host_failure`; documented behaviour of the C driver, unchanged.

No P1/P2 issue was found beyond Neon's list (BA-NP-C01 is P3 because the dropped-event path is unreachable with the shipped capabilities and loader-validated modules, see above); no code change and no new test were needed.
