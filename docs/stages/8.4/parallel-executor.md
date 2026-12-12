# 8.4 Parallel executor for isolates (task T4)

Status: implemented on the native side as `oxiscript-runtime/src/iso_parallel/`; the browser backend is a design only (section 5). Spec basis: `docs/stages/8.4a/async-spec.md` sections 9 (determinism), 10 (isolates, channels, deadlock) and 11 (execution per target).

## 1. What it is

An executor that runs the isolates of one network on a pool of OS threads. The model (channels with one sender and one reader, declared capacity, blocking send, close, per-isolate fuel) follows the spec; the language support (`isolate f(...)`, `Network`) does not exist yet, so the executor is written against a small stand-in interface:

| Piece | Where | Role |
|---|---|---|
| `Isolate` (`step(&mut Ctx) -> Step`) | `iso_parallel/mod.rs` | a resumable body; one call is a turn that ends parked, done, trapped or out of fuel |
| `Ctx` | same | the channel operations (`send`, `recv`, `close`, `select`, `try_send`), `charge`, the wait recorded for a park |
| `Network`, `Executor`, `Outcome`, `Stop`, `ChoiceLog` | same | the network description and the result |
| `exec::Parallel`, `exec::Sequential` | `iso_parallel/exec.rs` | the thread pool, and a single-threaded oracle for tests |
| `wasmi_iso::WasmiIsolate` | `iso_parallel/wasmi_iso.rs` | an isolate backed by its own wasmi `Store` and a poll-style guest |

**To be replaced by the deterministic executor's trait at merge:** `Isolate`, `Executor`, `Network`/`ChanSpec`/`IsoSpec`, `Outcome`/`Stop`/`IsolateError` and `ChoiceLog`. The scheduler and the adapter only use those names.

## 2. Concurrency design

* **One scheduler mutex** protects the run queue, the state of every isolate, every channel queue, the choice log and the running count. Guest code runs outside the lock.
* A worker pops a runnable isolate, **takes its body out of the shared state** (so exactly one thread owns it; a wasmi `Store` is `Send` and moves between threads only here), runs one turn, locks again and parks or finishes it.
* **Park against arrival race:** a park re-checks its wait condition under the same lock that every channel operation and wake-up holds, so a message that arrived between the failed try and the park makes the isolate runnable at once. Spurious wake-ups are allowed; bodies must be idempotent on re-poll (no fuel charged for a poll that only finds the channel still blocked).
* **Deadlock:** run queue empty and no worker running, evaluated under the lock, with at least one isolate not finished. No timeouts. The report lists every isolate in id order with what it waits for, so it is byte-identical whichever thread noticed it, and (for a Kahn-clean network) identical to the sequential run. The header text is `DEADLOCK_HEADER` (reason code E0880 is registered by the isolate-model task, not here).
* **Trap / fuel / panic in one isolate:** its ends are closed (its outgoing channels end, its incoming channels refuse further sends); the others continue. A panic in a body is caught and becomes a trap of that isolate. The result is `Err(IsolateError::{Trapped, OutOfFuel, ...})`.
* **Fuel** is per isolate (`Ctx::charge`); exceeding the budget stops that isolate at a point on its own path, so the fuel figure of a Kahn-clean network is schedule independent. For wasmi isolates the engine fuel of polling turns is also charged (AS-63), so only results and histories are compared there.
* **Time limit:** the embedder's monotonic `Clock` (the D-50 mechanism of `Runtime`) is checked between turns and every 5 ms while waiting; a body is stopped cooperatively at its next turn boundary (a wasmi guest by its per-turn fuel slice). Time limits are inherently not deterministic.
* **Shutdown:** `std::thread::scope`; on stop (finish, deadlock, divergence, time limit) all workers are woken and return; unfinished isolates are reported `Cancelled` (or `TimeLimit`).

## 3. Determinism and the choice log

For a network without `select`/`try_send` the following equal the sequential run for any thread count (tests: 1, 2, 4): per-channel token histories, per-isolate results and fuel, the stop reason and the deadlock report. Global interleavings are not compared (and not reproducible).

`select` (first ready arm in arm order) and `try_send` (sent / busy / closed) append `{isolate, per-isolate sequence number, kind, site, chosen}`; the log is sorted by `(isolate, seq)`, which is well defined for a parallel recording. `RunOptions::replay` forces the recorded choices: a `select` waits until the recorded arm is ready, a recorded "busy" is returned without looking at the queue. A choice that can never be honoured (the network reaches quiescence while an isolate waits on a forced choice) ends the run with `Stop::Divergence`, a report and not a trap (AS-61). A kind/site mismatch is reported the same way.

**Finding for AS-58 (stop of one isolate).** When an isolate stops by itself (trap, fuel exhaustion), its own result and fuel and everything downstream of it are schedule independent, but an isolate upstream of it (or a sibling fed by an upstream one) learns of the stop only through a closed channel, and how many messages it sent or processed before that depends on timing. If two isolates of one chain can both stop, even *whether* the upstream one stops by its own fuel or by the closed channel depends on timing. AS-58 should say "for a network in which no isolate stops" (or: the stop of an isolate makes the isolates upstream of it schedule dependent). The stress tests compare the full view for networks without a stop and the downstream view with one stop.

## 4. Tests

`oxiscript-runtime/tests/iso_parallel.rs`: random Kahn networks (pipelines, split/join diamonds, random capacities) compared sequential vs parallel with 1, 2 and 4 threads; the same with per-isolate fuel budgets; trap and fuel stop in one isolate; panic as trap; deadlock across threads (two isolates waiting on each other while a third pair runs); producer blocked on a full channel; select recording and replay (parallel and sequential); try_send replay; divergence; wall-clock limit; wasmi isolates (producer, doubler, summer as three stores moved between threads), wasmi trap and fuel.

Default sizes are small (10 seeds); `OXI_ISO_STRESS=1` runs 400 seeds. Run in release with debug assertions:
`RUSTFLAGS="-C debug-assertions" cargo test --release -p oxiscript-runtime --test iso_parallel`. `loom` was not used: it would need the scheduler state behind loom's own primitives, which is not cheap.

## 5. Browser backend (design, not implemented)

Basis: AS-97, AS-94. The browser core is wasmi compiled to wasm32 inside the page core; there is no shared memory (no cross-origin isolation is assumed, so no `SharedArrayBuffer`).

* **One Web Worker per isolate.** Each worker loads the same core build (`oxiterm-core` with `oxiscript-runtime`) and runs exactly one `Runtime` (own wasmi `Store`, own fuel, own memory). The main thread plays the role of the scheduler for the network: it owns the channel table (queues, capacities, closed flags, per-channel ends) and the isolate states; the workers only run turns.
* **Turn protocol over `postMessage`:** main to worker: `{turn, wakeBatch}` with the messages delivered since the last turn (the receiving end's inbox); worker to main: `{park: wait, outbox: [{ch, data}], fuel_used}` or `{done, result}` or `{trap, kind}`. Capacity is enforced on the main side from the counts of messages in flight plus queued; a worker never sends more than the credit it was granted (credit-based flow control), so `send` on a full channel parks exactly as natively.
* **Blocks** travel as transferable `ArrayBuffer`s (`postMessage(msg, [buf])`): the sender's buffer is detached by the engine (the semantic move of AS-75); plain data is copied. Without zero-copy blocks (AS-77) the data is copied into the guest memory on `recv` anyway.
* **Deadlock** is evaluated on the main thread under the same rule as natively: no worker has a turn in flight, no inbox batch is undelivered, no outside source (timer, fetch, UI event registration) is pending, every isolate is parked. Because the main thread is single threaded, the check is trivially atomic.
* **Determinism:** identical to native for Kahn-clean networks (the channel state machine is the same Rust code compiled in the main core); `select` and `try_send` choices are made on the main thread and logged in the same format, so `--replay` works across targets.
* **Fuel and limits:** per worker (`Runtime` limits); the time limit is a main-thread timer that terminates the worker (`Worker.terminate()`), reported `TimeLimit`.
* **Trap propagation:** a worker error or `terminate()` is an `Err(IsolateError)` result and closes the isolate's channel ends, as natively.
* **Not done and why:** the build of a second core instance per worker, the JS bridge in `oxiterm-web` and the worker bootstrap are separate work in other crates; the channel core of `iso_parallel/mod.rs` is written to be reusable on the main thread unchanged (it only needs `Mutex`, which is uncontended there).

## 6. Risky spots for review

* The lock-release window between `take body` and `after_turn`: wakes for a Running isolate are ignored on purpose; `park` re-checks.
* `Shared::into_outcome_owned` is also what breaks the `Net -> Shared -> Ctx -> Net` `Arc` cycle.
* Replay of `try_send` with recorded "sent" while the receiver is gone is reported as a divergence and returns "closed".
* Time limit granularity is one turn.
