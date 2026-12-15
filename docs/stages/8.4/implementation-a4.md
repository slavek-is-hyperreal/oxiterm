# Stage 8.4 Step A4 Implementation: `async fn` in the IDL and awaitable host operations

**Scope:** step A4 of D-60 (`docs/stages/8.4a/async-spec.md` section 5, AS-21..AS-26, owner decision Q-ASYNC-11: additive in `@1`, member `name_async`). The host side is tested with hand-written Wasm/IR (A3, the lowering of `await`, is done in parallel); the checker side is tested by type-checking `await net.recv_async(...)`.

## 1. What was built

* **`oxiscript-abi` `idl.rs`**: `async fn` is parsed and expanded (`Interface::asyncs`, `IdlAsync`; `expand_asyncs`). Explicit `Op` / `Done` / `op_cancel` of the generated shape are accepted, other shapes are refused, as are results that do not fit one `i32`, a parameter named `cb`, and name collisions. `timer.idl` now uses the sugar and expands to exactly the A1 members. `net.idl` (connect, accept, recv, write), `proc.idl` (run) and `fs.idl` (read, read_str, write_file, append) gained `async fn`s; the existing members are untouched, so their imports keep their types.
* **`oxiscript-check`**: `HostSig::{asyncs, hidden}`; `name_async` is a member whose type is `(params) => Pending<Result<T, i32>>` (index appended after the interface's own functions, so `Res::HostFn` indices stay valid); generated members are hidden (`OXS-E0108`). No new reason code.
* **`oxiscript-runtime` `caps::asyncop`**: `Ops<M>`, the shared life cycle (Running, Ready, Inflight, Completed), generational handles, bounded release queue, `OpGauge`. `TimerControl::watch(gauge)` lets the host loop keep pumping for non-timer operations. `sleep_begin` now releases its closure when it fails (A1 leaked it).
* **`oxiscript-hostio`**: `NetCap` (non-blocking polling state machines, `rustix` `net` feature for the non-blocking connect), `ProcCap` (`Launched::wait` on a worker thread, abort flag kills the group), `FsCap` (work done at begin, completion at the next pump). `oxi run` wires the gauges (`runcmd.rs`).
* Playground and OxiUI page scripts: unchanged, still no fs/net/proc (`not_linked.rs` passes).

## 2. Tests

* `oxiscript-abi` lib: `async_fn_*` (3 tests). `oxiscript-check/tests/async_a4.rs` (5). `oxiscript-lower/tests/async_a4_host_members.rs` (naming a member without async syntax is `OXS-E0700`).
* `oxiscript-hostio/tests/async_a4.rs`: net (connect/recv/write, timeout 18, cancel before and after completion, double completion refused, forged handle, one op per direction, close, accept, cancelled connect, bounded table), proc (run, cancel kills, time limit per op, per-turn runs), fs (deliver at pump, pull repeatable, errors keep closure balance, cancel does not undo, bounded). `async_a4_e2e.rs`: hand-written IR module through `oxiscript-wasm` and `Runtime::pump`, `deinit` reports 0 live objects.

## 3. Fuel and time

* **Per-op fuel.** The begin call is charged like the blocking call (`OP_FUEL`). The polling that moves bytes (a `recv` that completes at a pump) runs at `Runtime::pump`, outside any guest call, so it is not billed there: the bytes (`BYTE_FUEL` per byte) accrue in the capability and are billed by the runtime at the end of the **next host call on that same capability** (`take_fuel_cost`, read after every call, `host.rs`), for example the `chunk` / `take` call that fetches the data. The polling itself and the waiting are free (AS-63). Edge: a program that never calls that capability again never pays for those bytes (they are bounded by the per-op buffer limits, so this is a bounded undercharge, not a hole). The tests check `take_fuel_cost() >= 5` after a 5-byte recv and 0 afterwards.
* **Time (D-63, owner decision 2026-12-12: waiting is not running).** `oxi run --time-limit` (default 60 s) counts the time the program *runs* (guest turns and the host loop), not the time the loop waits for a timer or an external operation (accept, recv, sleep, proc run). A server parked in `accept_async` is therefore not stopped at 60 s. A separate operator switch, `--wall-limit SECONDS` (off by default), bounds the total wall time from before `main` runs, waiting included, and stops with `OXS-E0443` (`time_limit`; F1 moved it off `OXS-E0424`, whose registry meaning is "Capability denied"); it is checked between turns of the loop (inside one guest call the per-call fuel and time limits still apply). A loop turn that delivered nothing, released nothing and used almost no fuel (`IDLE_TURN_FUEL`) is charged to waiting whole (sleep and bookkeeping), so an idle server never uses up the run-time budget; unit test `run_clock_tests`. The CLI prints the code (`OXS-E0443`) and names which limit fired. Other bounds on waiting stay: every net operation has its own deadline (at most `MAX_TIMEOUT_MS`, 30 s), `proc` has `--proc-timeout`, and every guest turn that re-arms an operation is charged fuel. Tests: `oxiscript-cli/tests/io_8io.rs::waiting_is_not_running_the_wall_limit_is_the_total_bound`.

## 4. What the lowering (task T1, `oxiscript-lower`) must read

* `oxiscript_check::HostSig::asyncs: Vec<HostAsync>` of the imported interface (`hosts[def]`). `HostAsync { member, index, begin, take }`: `member` is the name the program calls (`recv_async`), `index` is its position in `HostSig::fns` (appended after the interface's own functions, so `Res::HostFn { index }` of ordinary calls is unchanged and a member call that resolves to an index >= the number of ordinary functions is an async member), `begin` is the ABI import name (`recv_begin`), `take` is `Some("recv_take")` when the result is `str` / `bytes` (pulled with the out-buffer protocol, repeatable until `op_cancel`).
* The ABI functions come from the expanded `Interface` (`oxiscript_abi::idl`, `Interface::asyncs`): `name_begin(params..., cb: Done) -> Op`-style (status in the usual `Result` form), `name_take(op)` and the shared `op_cancel(op)` (`idl::ASYNC_CANCEL_FN`). The `Done` callback type is `(op: Op, status: i32, value: i32) => void`; the value is the `i32` result, or the length of the payload to pull with `take`.
* `HostSig::hidden` lists the generated names the program must not name (`OXS-E0108`); the lowering calls them through the imports regardless.
* **Contract for the scheduler of T1:** the guest scheduler's teardown (`oxi_sched_deinit`) must call `op_cancel` on every in-flight host operation. The host cannot release the `Done` closure it holds without calling into the guest, so a compiled program torn down mid-`accept_async` would otherwise leak that closure (`async_a4_e2e.rs` `deinit_after_the_guest_cancelled_its_operation_is_leak_free` models the correct guest by cancelling by hand; the A1 timer does it in `async_a1.rs`).
* Until the lowering exists, naming a `name_async` member is refused with `OXS-E0700` (`oxiscript-lower/tests/async_a4_host_members.rs`).

`host:timer@1` exception: its `sleep_begin` / `op_cancel` were nameable members since A1 and stay nameable (the checker does not hide them for that module: a string match on `host:timer`, listed for the BAD ACTOR round; a data-driven rule "do not hide names a shipped interface already had" would be cleaner); every other interface hides the generated names.

## 5. Not done / open

* Reason codes `W0801..W0803` (blocking import inside an `async` function) are not emitted: the IDL has no `blocking` marker yet; left for A3/8.4 proper.
* Wasm-level lowering of `name_async` (calling `*_begin` with a `DoneEnv` closure and the cell protocol) is A3's/T1's job.
* The blocking-time overrun noted in abi.md 5.10 does not apply to the async forms (no host call blocks).

## 6. Test changes (each explained)

* `fs_async_operations_are_bounded`: the read of the path `""` returns 17 (bad path, `split_path` refuses the empty path before the file is opened), not 19; 19 (`FsErr::Refused`) is what `open_regular` answers for a directory, so the test now reads a real directory `sub`. The final check is tightened from `<= 32` to `== 32` (exactly `MAX_ASYNC_OPS`).
* `net_rig` (`async_a4.rs`): the connect is driven by the polling, so the pump comes first and the std listener accepts afterwards (the old order blocked in `accept` for ever).
* `async_a4_e2e.rs` deinit test: renamed, it now cancels first (see the T1 contract above); the property "host teardown releases a closure still in flight" is NOT tested.
* `io_8io.rs` new test asserts `OXS-E0443` and the named limit (and that `OXS-E0424` is not used).
