# Stage 8.4 — Native Async Scheduler Pump (`oxiscript-native` / w2c2)

Owner decision `2026-12-13`: **native async pump = separate stage**.
Closes open item 2 of `docs/stages/8.4/implementation-a1.md`, removes the slice-1/slice-2 refusals noted in `docs/stages/8.4/implementation-f2.md` section 4 (`"oxi-native has no pump"`), and resolves `implementation-f2.md` open item 5 (`"chains longer than ~64 awaits or programs with many tasks end early"`).

## 1. Scope Implemented

1. **Scheduler pump & ABI parity in C driver + glue + native host**
   - `oxiscript-native-host` drives the same bounded `pump()` and `deinit()` state machines as `oxiscript_runtime::Runtime`:
     - `oxih_open_clock(..., virtual_clock)` registers `StreamLogProvider` (`host:log@1`), `StateProvider` (`host:state@1`), and `TimerProvider` (`host:timer@1`) and removes the callback-function refusal. `oxih_open` remains as the real-clock wrapper.
     - `oxih_pump_begin` and `oxih_pump_step` refill `pending_releases` (up to `max_pending_releases = 1024`) and `pending_events` (up to `max_events_per_pump = 256`) once per pump batch, alternate `oxi_release(ptr)` and callback delivery (`cb:...`) so neither starves, validate events with `Capability::is_event_valid`, write any `Str`/`Bytes` payload into guest scratch memory (`RESERVED_LOW_BYTES` and `scratch_cap` checked), guarantee at least one entry per pump (`!first`), stop cleanly on `pump_fuel` or `pump_wall_micros`, and track whether any release or callback executed (`oxih_pump_did_work`).
     - `oxih_deinit_next_release` drains queued and capability-held closure releases after `oxi_deinit` and before `oxi_collect_cycles`, matching `Runtime::deinit`.
     - `oxih_timer_now_ms`, `oxih_timer_after_turn`, and `oxih_t_error` coordinate `oxi_tick(now_ms)` turns, `VirtualClock` jumps when quiescent, chunked 50 ms real-clock sleeps, and the turn limit (`error OXS-E0427`).
   - `oxiscript-native::inspect`: tracks `exports_scratch_ptr` and `exports_scratch_cap`, lifts the `host:timer` and callback-parameter refusals, and validates every `cb:` export against `Interface::wasm_callback_exports()` of the manifest's needed interfaces. `check_supported` continues to fail closed on unprovided host interfaces.
   - `oxiscript-native::tool`: `loader_preflight` registers `TimerProvider` alongside `LogProvider` and `StateProvider` so `build_exe` and `emit_c` accept `host:timer@1` modules.
   - `oxiscript-native::glue`: emits `oxi_glue_has_tick`, `oxi_glue_tick`, `oxi_glue_has_release`, `oxi_glue_release`, `oxi_glue_scratch`, and `oxi_glue_call_cb` (while keeping `cb:` exports and reserved names out of user-callable `oxi_glue_call`).
   - `oxiscript-native/host/oxihost.{h,c}`: adds `--virtual-clock` and `--max-pump-turns N` (default `100000`), runs `run_pump_loop` (`run_pump_once` + single `run_housekeeping` iff work occurred + `oxi_tick(now_ms)` + `run_housekeeping` + `oxih_timer_after_turn` / `nanosleep`) after `oxi_init` and after every `--call`, re-reads `oxi_glue_scratch` after each guest call (safe across `memory.grow`), and drains `oxih_deinit_next_release` inside `--deinit`.
   - `oxiscript-native::run` + `oxi-native`: adds `Script::{virtual_clock, max_pump_turns}` (CLI `--virtual-clock`, `--max-pump-turns`), registers `TimerProvider` in `run_reference`, and runs matching `pump_after_turn` in `run_reference` after `instantiate` and after each `--call`.

2. **`host:timer@1` on native**
   - Reuses `oxiscript_runtime::caps::timer::TimerProvider`, giving native executables identical status codes (`0` OK, `2` denied on forged handles, `18` `STATUS_LIMIT` with closure release), `(deadline_ms, seq)` tie-breaking, idempotent `op_cancel`, `is_event_valid` stale-event suppression, and closure release ownership.

3. **Resolution of F2 Open Item 5 (`~64 await` chain & many tasks)**
   - In stage 8.4 step F2, `AWAIT_INLINE_LIMIT = 64` unwinds deep async chains into new `oxi_sched` tasks so the Wasm stack stays bounded, and spawning tasks queues them for `oxi_tick(now_ms)`. Because `oxi-native` previously never invoked `oxi_tick`, chains beyond ~64 awaits and multi-task programs ended right after `oxi_init`.
   - With `run_pump_loop` driving `pump` and `oxi_tick` until quiescent and free of future wakeups, deep await chains (`>= 1050` awaits in `native_pump_deep_await_chain_over_1000` and 1050 ticks in `c_driver_async_pump_timer_callbacks_deinit_release_and_budget`) and many-task fan-outs (`native_pump_many_tasks`, 128 leaf tasks / 255 concurrent tasks) complete with `deinit live=0`.

## 2. Semantics & `wasmi` Observations

`wasmi` runtime semantics and transcript formatting were kept untouched:

- **Pump wall-clock cap under deterministic `VirtualClock`**: `Limits::default().pump_wall_micros` is `50_000` us and is checked by `wasmi`'s `Runtime::pump()` whenever `host.clock.is_some()`. Under `VirtualClock` differential tests (where `pump_fuel` and `max_events_per_pump`, not host wall-clock jitter, determine batch boundaries), a slow debug `wasmi` run can hit 50 ms mid-batch while `-O3` native completes the batch. Without altering `wasmi`'s `Runtime::pump()`, both `run_reference` (`script.virtual_clock && !script.unlimited_fuel`) and `oxih_resolve_limits` (`!st.use_pump_wall && !eff.unlimited_fuel`) set `pump_wall_micros = 0` for metered virtual-clock runs.
- **Infinite loop in a timer callback with `unlimited_fuel`**: Under finite fuel, both `wasmi` and native trap identically with `trap OXS-E0420 out_of_fuel`. Under `unlimited_fuel` + `--timeout-ms`, `wasmi` stops inside `Instance::invoke` with `trap OXS-E0428 host_failure`, whereas native `w2c2` stops via POSIX `ITIMER_REAL`/`SIGALRM` with exit code `124` (`oxinative: wall-clock timeout`), matching existing synchronous runaway behavior.
- **Queued pump tails on `after_turn`**: Both `oxih_timer_after_turn` and `run_reference::pump_after_turn` continue immediately when `!pending_releases.is_empty() || !pending_events.is_empty()` in addition to `released > 0 || delivered > 0 || tick_ready_now || ctrl.has_due()`.

## 3. Verification

- `oxiscript-native-host/tests/trampoline.rs`: `timer_provider_statuses_cancel_and_pump_budget` verifies `host:timer@1` status codes (`0`, `2`), idempotent `op_cancel`, `oxih_pump_begin`/`oxih_pump_step` release/callback alternation and `pump_fuel` cutoff, `oxih_timer_after_turn` `VirtualClock` advancement, and `oxih_deinit_next_release`.
- `oxiscript-native/tests/async_pump_c_driver.rs`: compiles `oxihost.c`, `oxi_glue.c` (`glue::generate`), `oxihost.h`, and `liboxiscript_native_host.a` with `-Wall -Wextra -Werror` (without needing `w2c2`), verifying 1050-turn `oxi_tick`, `host:timer` callbacks + deadline ordering, pump & deinit `oxi_release`, `pump_fuel` cross-turn slicing (`@limits(fuel: 50000, pump_fuel: 400)`), `--max-pump-turns` (`OXS-E0427`), and infinite timer-callback termination (finite fuel `OXS-E0420` and real-clock `--timeout-ms` exit `124`).
- `oxiscript-native/tests/differential.rs`: adds 7 `wasmi == w2c2` differential tests (`native_pump_timers_virtual_clock`, `native_pump_deep_await_chain_over_1000`, `native_pump_many_tasks`, `native_pump_cancellation_with_defer`, `native_pump_host_async_fn`, `native_pump_budget_exceeded` covering finite fuel `OXS-E0420`, `--max-pump-turns` `OXS-E0427`, and `pump_fuel: 1` cross-turn slicing, and `native_pump_infinite_loop_in_timer_callback`). Every test checks `inspect::check_supported` and `run_reference` (`wasmi`) unconditionally; native execution compares `wasmi == w2c2` when `OXI_W2C2_SRC` is configured.

## 4. Open Items & BAD ACTOR Focus

- **Live `w2c2` differential run**: In offline environments without `OXI_W2C2_SRC`, `tests/differential.rs` runs `inspect::check_supported` and `wasmi` `run_reference` unconditionally and skips `w2c2` compilation/execution; the C driver + glue + host state machine is exercised independently by `tests/async_pump_c_driver.rs`. Run with `OXI_W2C2_SRC=... OXI_REQUIRE_W2C2=1 cargo test -p oxiscript-native --test differential` in an environment with `w2c2` built.
- **BAD ACTOR focus areas**:
  1. `c.rc != 0` in `oxihost.c` (`OXI_PUMP_CALL`): if a future host capability ever emitted a callback event without a matching `cb:` export, `oxiscript-native-host` increments `delivered` before returning `OXI_PUMP_CALL` (unlike `Runtime::deliver` which increments `dropped_events`); today `load::check` and `inspect::check_supported` forbid missing `cb:` exports for any imported callback-taking function.
  2. `OXS-E0427` continuation: hitting `--max-pump-turns` emits `error OXS-E0427` and returns cleanly from `run_pump_loop` / `pump_after_turn`, allowing subsequent `--call` / `--deinit` steps to run identically on both engines.
  3. Real-clock `SIGALRM` under `nanosleep`: `oxihost.c` uses `ITIMER_REAL` for `--timeout-ms` (exiting `124` via `_exit(124)`), whereas `wasmi` reports `trap OXS-E0428 host_failure`; also note `oxih_open_clock` disables `pump_wall_micros` for metered `VirtualClock` runs so debug `wasmi` vs `-O3` native stay deterministic.
  4. `fuel: off` native async builds: `pt.spent` stays `0`, so `pump()` batches remain bounded by `max_events_per_pump` (256), `pump_wall_micros` (50 ms on real clock), `max_pump_turns` (100 000), and `--timeout-ms` (60 s default).
