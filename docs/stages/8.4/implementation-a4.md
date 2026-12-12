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

## 3. Not done / open

* Reason codes `W0801..W0803` (blocking import inside an `async` function) are not emitted: the IDL has no `blocking` marker yet; left for A3/8.4 proper.
* Wasm-level lowering of `name_async` (calling `*_begin` with a `DoneEnv` closure and the cell protocol) is A3's job; until then it is refused with `OXS-E0700`.
* Per-op fuel: begin calls are charged exactly like the blocking call; the polling steps are not charged (waiting is free, AS-63). Time: net timeouts are the per-op deadline; proc uses `--proc-timeout`; fs is synchronous at begin.
* The blocking-time overrun noted in abi.md 5.10 does not apply to the async forms (no host call blocks).
