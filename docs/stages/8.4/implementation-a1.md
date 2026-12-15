# Stage 8.4a Step A1 Implementation — Guest Scheduler, `OpCell`, and `host:timer@1`

**Scope:** Step A1 of [D-60 / async-spec.md](../8.4a/async-spec.md) (section 17, blocker 4): guest FIFO scheduler in `oxiscript-rc`, IR runtime contract (`OpCell` / `DoneEnv` / `@op_done` / `oxi_sched_*`), selective Wasm lifecycle integration in `oxiscript-wasm`, and `host:timer@1` with deterministic `VirtualClock` (tests) and monotonic wall clock (`oxi run`).

Out of scope for A1 (kept untouched for steps A2–A4):
* A2: `async`/`await`, `spawn`, `scope`/`tryScope`, `Channel` surface syntax and checker rules in `oxiscript-syntax` / `oxiscript-check` (no `E0800..E0880` codes emitted yet, so `codes.txt` remains unchanged and append-only).
* A3: Async state-machine lowering transform in `oxiscript-lower`.
* A4: `_async` variants of `host:proc@1`, `host:net@1`, `host:fs@1`.

---

## 1. What Was Built

### 1.1 Guest Task Scheduler (`oxiscript-rc`)
* Added [oxiscript/oxiscript-rc/src/sched.rs](../../oxiscript/oxiscript-rc/src/sched.rs) (`#![no_std]`, zero `.data` static cost) embedded into `Rt`:
  * **Lazy & growable backing buffer:** `Sched::new()` initialises all fields to zero (`0` bytes in `.data`, `0` heap allocations until the first `oxi_sched_spawn`), preserving pre-A1 linear-memory page counts (`2` pages for plain modules; `<= 8` pages for the 8.N bridge) and keeping plain modules `< 200 KB`.
  * On the first `oxi_sched_spawn`, `Rt` allocates one contiguous 8-aligned block via `Heap::alloc` starting at `INITIAL_CAP = 16` (`16 * 22 = 352` bytes) and doubles capacity on demand (`16 -> 32 -> 64 -> 128 -> 256 -> 512 -> 1024`) up to `MAX_TASKS = 1024` (`oxiscript_abi::exports::MAX_ASYNC_TASKS`), linearising the circular FIFO ready queue across growth and freeing the old block. On allocation failure, `Rt::alloc_internal_buf` drains/collects once and traps cleanly with `T_OOM` (`TrapKind::OutOfMemory`, spec section 12), leaving existing tasks intact.
  * Each slot is 16 bytes (`flags`, `gen: u32 >= 1`, `poll`, `cancel`) with `gen` incremented skipping `0` whenever a slot retires.
  * FIFO circular ready ring draining at most `MAX_POLLS_PER_TURN = 64` polls per `oxi_sched_drain()` call (`oxiscript_abi::exports::MAX_POLLS_PER_TURN`).
  * Slot states: `FREE`, `WAITING`, `QUEUED`, `POLLING` plus `wake_pending` (self-wake during `POLLING`) and `cancel_requested` (deferred self-cancel during `POLLING`).
  * `oxi_sched_spawn(poll: u32, cancel: u32) -> u64`: traps `T_NULL` on `poll == 0` or `T_OOM` (`TrapKind::OutOfMemory`) when all 1,024 slots are live or allocation fails; packs `(u64::from(gen) << 32) | u64::from(id)`. Consumes one reference each to `poll` and `cancel`.
  * `oxi_sched_wake(id, gen)`: silent no-op for out-of-range `id`, `FREE` slots, mismatched `gen`, unallocated scheduler, or during `deinit`; idempotent if already `QUEUED`; sets `wake_pending` if `POLLING`.
  * `oxi_sched_cancel(id, gen)`: removes queued tasks from the FIFO ring (preserving remaining FIFO order), retires waiting/queued slots synchronously, calls the `cancel` closure at most once outside `&mut Rt` borrows, and releases both `poll` and `cancel`. If called while `POLLING`, marks `cancel_requested` and performs retirement when `poll` returns.
  * `oxi_sched_cur_id() -> u32`, `oxi_sched_cur_gen() -> u32`, `oxi_sched_live_tasks() -> u32`, `oxi_sched_ready_count() -> u32`.
  * `oxi_sched_deinit()`: retires all live tasks on shutdown, invokes each task's `cancel` closure (so active host ops such as `host:timer` are cancelled), releases all task closures, and frees the scheduler backing block back to the runtime heap (`STAT_INTERNAL_BYTES` / `live_blocks()` return to `0`).
* Exposed in [oxiscript/oxiscript-rc/src/wasm.rs](../../oxiscript/oxiscript-rc/src/wasm.rs) with `call_poll_closure` / `call_cancel_closure` reading ABI `CLOSURE_OFF_FN = 0`, checking `idx != 0` (else `T_NULL`), and invoking via Wasm `call_indirect` while no `&mut Rt` borrow is held.

### 1.2 OxiIR API Contract for Step A3 (`oxiscript-ir`)
Added [oxiscript/oxiscript-ir/src/async_rt.rs](../../oxiscript/oxiscript-ir/src/async_rt.rs) and `sched_import_sig` in [oxiscript/oxiscript-ir/src/rt.rs](../../oxiscript/oxiscript-ir/src/rt.rs):
* `op_cell_decl()`: `type OpCell #acyclic = struct { done: bool, status: i32, value: i32, wid: u32, wgen: u32 }`
* `done_env_decl()`: `type DoneEnv #acyclic = closure { cell: ref OpCell }`
* `op_done_func("oxi_sched_wake")`: `func @op_done(%env: ref DoneEnv, %op: i32, %status: i32, %value: i32) -> void` setting `status`, `value`, `done = true`, and calling `@oxi_sched_wake(%id, %gen)`.
* Allow-listed `oxi:rt` imports (`check_rt_import_with` / `is_sched_import`):
  * `oxi_sched_spawn : (fn() -> i32, fn() -> void) -> u64`
  * `oxi_sched_wake : (u32, u32) -> void`
  * `oxi_sched_cancel : (u32, u32) -> void`
  * `oxi_sched_cur_id : () -> u32`
  * `oxi_sched_cur_gen : () -> u32`
  * `oxi_sched_live_tasks : () -> u32`
  * `oxi_sched_ready_count : () -> u32`
  * `oxi_sched_drain : () -> u32`
* Function attributes `#async_poll` and `#uncharged("...")` are verified and preserved identically across print/parse round-trips.
* Helper `module_uses_sched(&Module)` detects scheduler imports or `#async_poll` functions.

### 1.3 Selective Wasm Codegen & Linker Integration (`oxiscript-wasm`)
* In `oxiscript-wasm` ([lib.rs](../../oxiscript/oxiscript-wasm/src/lib.rs), [cx.rs](../../oxiscript/oxiscript-wasm/src/cx.rs), [wrap.rs](../../oxiscript/oxiscript-wasm/src/wrap.rs), [link.rs](../../oxiscript/oxiscript-wasm/src/link.rs)):
  * Non-async modules (`!module_uses_sched(m)`) are **byte-identical** (`golden_dumps` passes unchanged).
  * `RuntimeMode::Stub` refuses `uses_sched` modules with `E_CONFIG`.
  * When `uses_sched`:
    * `oxi_init` drains `oxi_sched_drain()` after `main`.
    * `oxi_deinit` calls `oxi_sched_deinit()` before releasing managed globals.
    * User exports and every `cb:` callback trampoline call `oxi_sched_drain()` on return.
    * `oxi_tick(now_ms)` calls `oxi_sched_drain()` and returns `now_ms` whenever `oxi_sched_ready_count() != 0` (AS-90 / A-25), else the `#tick` return or `-1`.

### 1.4 `host:timer@1`, Virtual Clock, and Capability Wiring
* **IDL:** [oxiscript/oxiscript-abi/idl/timer.idl](../../oxiscript/oxiscript-abi/idl/timer.idl) (`TimerProvider`, `handle Op`, `callback Done(op: Op, status: i32, value: i32)`, `sleep_begin(ms: u32, cb: Done) -> result<Op>`, `op_cancel(op: Op) -> result<void>`).
* **Runtime:** [oxiscript/oxiscript-runtime/src/caps/timer.rs](../../oxiscript/oxiscript-runtime/src/caps/timer.rs):
  * `TimerProvider::virtual_clock(VirtualClock)` and `TimerProvider::real_clock()`.
  * Deterministic tie-breaking by `(deadline_ms, creation_seq)`; `sleep(0)` arms at `now` and completes on the next `pump` turn.
  * `op_cancel(op)` returns `status 0` (`Ok(None)`) while `Pending`/`Inflight` (queueing `cb` closure for release once), `status 0` idempotently if already finished/cancelled (AS-22), `Denied` (`2`) for bogus handles, and `STATUS_LIMIT` (`18`) when `max_pending_ops` (256) is reached.
  * Added `Capability::is_event_valid(&mut self, &CallbackEvent) -> bool` (checked in `Runtime::pump` before `deliver` so cancelled in-flight completions are cleanly suppressed without double-release or bumping `dropped_events`), and release-queue draining in `Runtime::deinit()` before `collect_cycles()` / `live_objects()`.
  * Added `drive_virtual_clock(rt, ctrl, clock, max_turns)` which advances `VirtualClock` to `next_deadline_ms()` strictly only when all ready tasks are parked and no releases/callbacks remain.
* **Targets:**
  * `oxiscript-cli`: `host:timer@1` included in `builtin_hosts()`, `oxi check`/`needs` (`OXS-E0400`), and `oxi run` (real clock loop via `RunConfig::timer_control`).
  * **Playground & OxiUI page scripts:** intentionally excluded from `oxiscript-playground` (`host_interfaces` & `make_host`) and `oxiterm-core` page scripts, refusing with `OXS-E0302` at compile time and `OXS-E0400` at load time.

---

## 2. `unsafe` Code Audit
Two new `unsafe` calls were added, strictly confined to [oxiscript/oxiscript-rc/src/wasm.rs](../../oxiscript/oxiscript-rc/src/wasm.rs) (`#[cfg(target_arch = "wasm32")]`, where `oxiscript-rc` already holds linear-memory `unsafe` primitives):
1. `call_poll_closure`: `core::mem::transmute::<usize, extern "C" fn(u32) -> i32>(idx as usize)` after verifying `p != 0` and `idx != 0` from `CLOSURE_OFF_FN`. Wasm `call_indirect` checks table bounds and exact signature `(i32) -> i32` at runtime before entering guest code; no `&mut Rt` borrow is held across the call.
2. `call_cancel_closure`: identical invariant for `extern "C" fn(u32)`.

---

## 3. Known Limitations / Open Items (for Next Steps)
1. **D-48 per-block fuel & `#uncharged` enforcement (spec AS-63 / 8.2b slice 2):** Today `wasmi` charges raw Wasm instructions rather than the shared D-48 cost table, so `async-spec.md` AS-63's general schedule-independence guarantee awaits 8.2b slice 2's interpreter cost table (`fuel_waiting_is_free_and_wake_order_independent` verifies zero fuel spent while waiting and symmetric wake-order invariance today).
2. **`host:timer` on native (`oxiscript-native`):** `oxiscript-native` slice 1 does not implement `pump`, `oxi_tick`, or callback imports (`inspect.rs`: `"callbacks need the pump (slice 2)"`). Therefore `scheduler_differential_wasmi_vs_native` tests pure scheduler + `host:log@1` differential execution (`wasmi` == `w2c2`); timer callback differential tests unlock in 8.2b slice 2.
3. **A2–A4:** Surface syntax (`async`/`await`/`spawn`/`scope`/`Channel`) and `E0800..` diagnostics belong to A2; IR lowering belongs to A3; `proc`/`net`/`fs` `_async` variants belong to A4.
