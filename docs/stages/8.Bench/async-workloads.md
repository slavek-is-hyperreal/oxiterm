# OxiPerf async workloads (stage 8.Bench, 2026-12-13)

Owner decision of 2026-12-13: the existing OxiPerf workloads stay exactly as they are (time series across versions); five async workloads are added so that the cost of async is measured **before** OxiIR v2 (stage 8.IR2, slice S6 ports the async split and must show identical output). This is the "before" measurement.

All five are `origin async` (a group of their own with its own geomean, so the `own` geomean of earlier runs keeps its meaning; never a headline; excluded from the calibration corpus of `oxiperf calibrate` / `calibrate-classes`, whose D-48 fit series stays as it was), track `base`, sources in `bench/oxiperf/suites/async_*/` (`main.oxs`, Rust twin `main.rs`, JavaScript twin `main.js`; no C twin: C has no futures, a hand-written state-machine port would not be the same work). Each returns a deterministic `u32` checksum that all executors must agree on, verified by the harness like every other workload.

## What each measures

| id | n means | one wasmi iteration (dev box) | measures |
|---|---|---:|---|
| `async_chain` | 10 000 spawn + await round trips | about 115 ms | one suspend + resume: spawn a child task in a scope, await it (parent parks, child runs, completion wakes the parent), one task alive at a time |
| `async_nest` | 20 chains of 1000 nested awaited calls | about 95 ms | deep `await` recursion including the await trampoline (every 64th level becomes a scheduler task) |
| `async_spawn` | 12 rounds of a 511-task binary tree | about 120 ms | scheduler cost with many tasks at once: every parent holds two children, every leaf yields once |
| `async_pingpong` | 3 000 round trips | about 115 ms | two tasks taking turns through a one-slot mailbox (server-like request/response) |
| `async_cancel` | 20 rounds of a 255-task tree | about 125 ms | cancellation with `defer` cleanup: 128 leaves started, the tree is cancelled, 255 defers run per round |

Checksums use only counts and commutative sums, never the completion order, so they do not depend on how a scheduler orders ready tasks (the three engines schedule differently).

## How they run

* The OxiScript twin has `@host export async function run(n: i32): void` (an async `@host` export returns `void`: it starts the root task) and `@host export function result(): u32`. The harness (`child::Wasmi`) recognises a `run` without a result, drives `oxi_tick` until no task is ready, then calls `result`. The reported fuel is the whole call: `run` plus every scheduler turn. No timers, no host operations; the harness grants the large per-call fuel it always uses.
* The yield used by `async_spawn`, `async_pingpong`, `async_cancel` is "spawn a trivial task and await it" in all three languages (`pause()`), so the languages do the same work. In OxiScript it also opens a scope (the only spelling today).
* **Rust twin**: std only, no Tokio, no crates: `bench/oxiperf/drivers/async_exec.rs`, a single-threaded executor (slab of boxed futures, FIFO ready queue, `Wake`, `JoinHandle` as a future). Dropping the handle of an unfinished task cancels it (its future is dropped, `Drop` guards play the `defer`), the Rust spelling of "leaving a scope cancels what was not awaited". `async_nest` polls the 1000 nested futures on the stack and never suspends (no trampoline in Rust), so it is the cheapest of the three.
* **JavaScript twin**: native `async`/`await` on Node. The module exports `async = true` and `run(n)` returns a Promise; `drivers/node_runner.js` has a separate `mainAsync` path for it (the synchronous path is untouched). Promises cannot be cancelled from outside, so `async_cancel` cancels cooperatively with a round token that every worker checks (`finally` is the `defer`).

## Engine coverage

| engine | async_* |
|---|---|
| `oxiscript-wasmi`, `oxiscript-wasmi-nofuel` | runs |
| `rust-native`, `js-node` | runs (twins) |
| `oxiscript-w2c2`, `-w2c2-fuel`, `-w2c2-unchecked` | **skipped by design**, and tried once to see the failure: the native bench glue requires `run: (i32) -> i32` (`oxinative: bench export run must be (i32) -> i32`, exit 2; it never calls `result()`), and the native glue has no scheduler pump yet (`docs/stages/8.4/implementation-f2.md` section 4: one drain per export is at most 64 task polls, which these programs exceed). The driver writes a `{"kind":"skip", ...}` row in `raw.jsonl` with the reason; no number is invented |
| `oxiscript-wasmtime` (opt-in feature) | skipped (the harness has no pump for it; not tried) |
| `c-gcc` | no C twin |

Re-enable the native engines by deleting `Workload::skip_reason` for them once `oxi-native` has its pump (slice S6 of 8.IR2 is the natural moment).

## Known limits

* No in-instance channel exists yet (channels belong to isolates and need the network executor), so `async_pingpong` uses a class mailbox and a yielding wait. When channels can be used inside one instance, a channel variant should be added next to it (a new id; this one stays).
* `async_serve` (`std/serve`) was **not** added: it needs real sockets, `host:net`, `host:iso` and `host:timer`, an isolate network driven by `oxi run`, and `@isolate_entry` functions; the harness runs one instance through `run(n)` with no sockets and no isolate executor, so it cannot be deterministic there. A serve benchmark belongs in the isolate/network tests (`oxiscript-cli/tests/servers_g3.rs`) or needs a loopback harness of its own.
* A scheduler instance holds at most 1024 tasks (`T_OOM` beyond): the tree workloads stay at 511 and 255 tasks per round; `async_nest` has a fixed depth of 1000 for the same reason.
* Observation to follow up, not fixed here: `async_nest` is about five times slower on `oxiscript-wasmi-nofuel` than on `oxiscript-wasmi` (about 480 ms against 95 ms per iteration in a quick local run, identical checksum). Every other async workload is within a few percent between the two.
* Smoke run only was done for this stage (no full measured set): the sizes are chosen for roughly 100 ms per wasmi iteration; the frozen plan is derived by the harness from its pilot as usual.

## Run it

```text
oxiperf run --quick --workloads async_chain,async_nest,async_spawn,async_pingpong,async_cancel
oxiperf run --workloads async_chain,async_nest,async_spawn,async_pingpong,async_cancel --engines oxiscript-wasmi,oxiscript-wasmi-nofuel,rust-native,js-node
```
