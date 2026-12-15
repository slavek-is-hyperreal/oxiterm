# Stage 8.4, task F3: awaitable channels, the isolate kill switch, a panic-safe parallel executor, `oxi run` for isolates

Owner decisions D-63 (1), D-64 (servers, first part). Code: `oxiscript-runtime/src/iso/`, `src/iso_parallel/`, IDL `oxiscript-abi/idl/{iso,tx,rx}.idl`, `oxiscript-cli/src/isorun.rs`, `oxiscript/std/supervise.oxs`.

## 1. Channel and isolate operations can be awaited

`tx.send`, `rx.recv`, `iso.start`, `iso.start2` and the new `iso.start_supervised` are now `async fn` in the IDL (the A4 sugar, same as `host:timer`). A program writes `await tx.send_async(data)?`, `await rx.recv_async()`, `await iso.start_async(entry, chan, end, arg)?`. The expansion is exactly the imports the hand-written fixtures always used (`send_begin`, `recv_begin`, `start_begin`, `start2_begin`, `op_cancel`), so it is additive in `@1`; `oxiscript-abi` has a test that every pre-F3 import keeps its wasm type. The expanded names (`*_begin`, `recv_take`, `op_cancel`) are hidden from programs (`OXS-E0108`); `try_send`, `close`, `channel`, `channel_with_length`, `failure_isolate`, `failure_report` stay ordinary members. Checker tests: `oxiscript-check/tests/async_f3.rs`.

* `rx.recv_async()` is `Result<bytes, i32>`. The end of the stream is `Err(20)` (`RX_END`): the receive completes with `status 0, value -1`, the host retires the operation, and `recv_take` of a retired receive answers 20 (before, a lowered `await rx.recv_async()` at the end of a stream would have got `Denied`). `Err(19)` (`RX_CLOSED`) means the sending isolate stopped without closing its end; `Err(16)` is a declared-length stream cut short. The older name `take` of hand-written modules is unchanged.
* `oxi check` knows `host:iso`, `host:tx`, `host:rx` (`project.rs` `builtin_hosts`); the playground's `host_interfaces()` does not, so `import ... from "host:iso"` is an unknown module there.

* `recv_take` is repeatable (the lowering starts with a 64-byte out-buffer and repeats the call when the item is bigger): the capability keeps the last four taken items for the retry (`RETRY_ITEMS`), so no item is lost and no completed receive stays in the op table. Test `recv_take_can_be_repeated_with_a_bigger_buffer_without_losing_the_item`. The legacy `take` is still destructive.
* The `host:net`, `host:proc` and `host:fs` capabilities now answer `has_external_pending` (`Ops::undelivered`): before, a network root parked in `accept_async` (or waiting for a child process) was counted idle and finished silently, because only the single-run loop looked at the operation gauges. Tests: `iso_f3.rs::a_network_root_parked_in_an_accept_gets_its_timeout_not_a_silent_exit` (and the timer one).

## 2. D-63 kill switch

> **Superseded in part by G2 (`isolate-failed-g2.md`):** a supervised failure is now `Err(IsolateFailed { .. })` with `Done` carrying `status` = reason and `value` = id; the status packing (`reason + 256 * id`), `std/supervise.failureOf` and `reasonName` described below are gone.

When an isolate stops by itself (trap, out of fuel, out of memory, time limit; not a cancel) and was not started supervised, the whole network stops: `StopReason::IsolateFailed`, code `OXS-E0889`, `Outcome::root` is `Err(reason)`, and the report text names the isolate path, its name and the reason (first line of the engine's message), with no fuel or time numbers.

* Where it is decided: `Network::finish_slot` records the failure (before the isolate's capabilities drop) and sets `kill_requested`. The executors look at it, like `root_finished`, **at the end of a round**, never in the middle: `DetExecutor` used to return in the middle of a round when the root finished, a parallel round cannot do that reproducibly, so both now finish the round first. That is also the answer to "rounds must not let isolates take an extra turn after the root finished": under every executor each unfinished slot takes exactly one turn in the round in which the root finishes (test `no_executor_gives_an_isolate_an_extra_turn_after_the_root_finished`, which counts `IsolateSummary::turns`).
* Which isolate is named: the smallest `IsoPath` among the failures recorded by the end of that round, so it does not depend on the order of the turns inside the round.
* **What is and is not deterministic** (the AS-58 finding of `parallel-executor.md`, now settled by D-63): the report is identical across executors, thread counts and random orders when the failing isolates fail by their own input in the same round (a trapping leaf, a stage that traps on its first turn, two failing leaves). If *which* isolate fails, or *in which round*, depends on how many messages an upstream isolate sent before it saw a closed channel, the stop is still one trap with one report, but the report may name a different isolate under another schedule. Tests compare the stop, the report and the result of the network (not channel histories or other isolates' results).
* Supervised: `iso.start_supervised_async(entry, chan, end, arg)`. The isolate's failure does not stop the network. The start operation completes with `Err(status)`: `status & 255` is the reason (16..20), the bits above are the id of the failure (`(status >> 8) & 0xFFFFF`) for `iso.failure_isolate(id)` (its path, `0.2`) and `iso.failure_report(id)` (one line: isolate, name, reason, engine message). The id has to travel in the status because the lowering of an awaited host operation keeps only the status of an `Err` (the completion `value` is dropped); the id is the child's number under its parent (path `0.N` is id N), not a count of deliveries (a delivery counter made the status depend on which completion the schedule delivered first; the tests assert the exact statuses under shuffled orders). The first child started has id 0 and a status that is exactly 16..20, so programs compare `failureOf(status).reason`, never `status === 16`. `std/supervise.failureOf` splits it. A receiver of a stream whose sender isolate stopped gets `Err(19)` after the items sent before the stop; a sender whose receiver stopped gets `Closed` (17), as before.
* Tests that changed meaning: `a_stopped_child_is_an_error_for_the_parent_never_a_trap` (`tests/iso.rs`) and `a_stopped_child_is_an_error_for_the_parent_on_every_executor` (`tests/iso_parallel.rs`) started their children with the plain start; by D-63 that now stops the network, so they use `start_supervised_begin` (renamed `a_stopped_supervised_child_...`). They now assert the exact statuses the parent sees (trapper = child 0: 16; spinner = child 1: 17 + 256) and, in `iso_parallel.rs`, under 24 shuffled orders as well as the three executors. Nothing was weakened.

## 3. ParExecutor robustness

* `ParExecutor::run` wraps the coordinator in `catch_unwind` and always runs the shutdown (set `stop`, release the barrier the workers are at: `end` if the coordinator unwound inside a round, then `start`), then re-raises: the panic of a turn first (the root cause), otherwise the coordinator's. Before, a panic in `admit`, `stall`, `wait_external` or `finish` (all outside the catch) left the workers at a barrier and the scope never ended.
* `finish`, `stall` and `admit` no longer turn a poisoned slot lock (a panic inside a turn) into a second panic (`lock_slot`).
* Tests (`tests/iso_parallel.rs::a_panic_in_the_coordinator_or_in_a_turn_ends_the_run_instead_of_hanging_the_workers`): a panic in `admit` (a provider whose `instantiate` panics), in a turn (the `External` clock read inside a turn, slot lock poisoned) and in the coordinator between rounds (`External::advance`), each at 1, 2 and 4 threads, with a 60 s watchdog thread that fails the test if the run does not end. (A panic inside a capability `call` aborts the process ("panic in a function that cannot unwind") in the wasmi host-call boundary; that is outside this task.)

## 4. `oxi run` for isolates

A program whose module needs `host:iso@1`, `host:tx@1` or `host:rx@1` runs as the root of a network (`isorun.rs`).

* `--sched det|par|par:N` (default `det`; `par` = cores, at most 8; N from 1 to 64), `--replay LOG`, `--choice-log FILE`, `[runtime] choice_log = false` in `oxi.toml`. The flags on a program without isolates are exit 2.
* `host:iso` is granted to the root only by this function (`EntryDef::grant_iso`); a child never has it. Children get `host:log` and their channel ends, nothing else.
* `--time-limit` for a network is the time all isolates together spent inside turns, `--wall-limit` the total wall time (`OXS-E0424`), both checked between rounds (`Network::limit_hit`).
* The report: the stop (`error[OXS-E0889]`, `error[OXS-E0880]`, ...), and per isolate fuel, peak memory, time inside turns, turns, how it ended and whether it was supervised (with `-v`, and always when the network did not complete). `turns` and time depend on the schedule. When the program needs `host:net@1` and an unsupervised isolate stopped it, the report adds the D-64 hint to use `start_supervised_async` for one isolate per connection.
* **Gap:** nothing compiled from `.oxs` can start an isolate yet (`isolate f(...)` is `OXS-E0900`, and the compiler does not emit the `oxi.isolates` section that numbers the entries), so from source a program can create channels and see `ISO_BAD_ENTRY`. The isolate path of `oxi run` is tested with hand-written modules (`isorun.rs` unit tests), the same fixtures as the runtime tests.

## 5. D-64 servers: what is in and what is missing

**Update (task G3, `servers-g3.md`):** items 1 to 3 and the template, `drain` and the `[limits.connection]` of item 4 are done there (`@isolate_entry`, `net.detach` / `iso.start_conn_supervised`, `std/serve`, `oxi new --template server`); per-connection replay and the restart of a connection (item 5) are still open.

In: the supervised start with failure reports and counters per isolate (section 2 and 4), `std/supervise` with `failureOf`, `reasonName`, `Supervisor` (`restart(maxRestarts, windowMs)`, `ignore()`, `escalate()`, `decide(now)`), the diagnostic hint.

Missing, exactly:
1. `iso.spawnSupervised(entry, conn)` and `serve(listener, handler, limits)`: a `host:net` connection (`Conn`) cannot be moved into another isolate. Providers are per entry (`EntryDef::providers`), `start_begin` moves channel ends only; a handle-transfer ("move a capability value into the child") is a design of its own (it must close the parent's handle, keep generations, and decide who owns the host-side socket).
2. A way to name an isolate entry from OxiScript: `isolate f(args)` is `OXS-E0900` and no `oxi.isolates` section is emitted (task T1/F2 lowering).
3. `[limits.connection]` / `@limits(connection: ...)` and the spawn-time limits of a connection isolate (per entry `Limits` exist in `EntryDef`; there is no manifest syntax).
4. `drain(timeout)`, per-connection `--replay LOG --isolate <path>` (the choice log is per network today), `oxi new --template server`, the same example in AGENTS.md / llms.txt / the skill.
5. `restart` cannot restart anything from OxiScript until (2) exists; `Supervisor` is the policy half.

* Guard test: `oxiscript-hostio/tests/not_linked.rs::only_oxi_run_and_the_runtime_grant_the_isolate_capability` scans every `.rs` of the repository: only `oxiscript-runtime`, `oxiscript-cli/src/isorun*.rs` mention `grant_iso`, `iso::Network` or `iso_parallel`.

## 6. Risky spots for the BAD ACTOR round

* `Network::finish_slot`: failure recording, `failed` flag, then drop of the runtime; lock order slot, then shared state.
* The packed failure id in the start status (`caps.rs` `take_events`): 20 bits, wraps; reasons live in the low 8 bits.
* `ParExecutor::run` shutdown protocol (`in_round`), and the claim that every coordinator panic is caught.
* `DetExecutor` now finishes the round before looking at `root_finished` (behaviour change: children of the root's round take their turn).
* `RxCap::taken` / `ended` (bounded rings), `Ops::undelivered` in `oxiscript-runtime/src/caps/asyncop.rs` and the three `has_external_pending` in `oxiscript-hostio`.
* A completed awaited host operation is never `op_cancel`led by the lowering (`host_await` only releases the cell), so an `Ops` table that holds a pulled result until `op_cancel` (fs `read_take`) fills up after `MAX_ASYNC_OPS` awaited reads: a lowering follow-up for the async owner, not changed here.
* `limit_hit`: sums the time of turns over all isolates; with 4 threads that is up to 4x wall time.
* `TxCap::drop` scans `isolates` for the owner path (linear in the number of isolates, at most `max_isolates` = 64).
