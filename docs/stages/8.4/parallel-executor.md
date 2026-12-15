# 8.4 Parallel executor for isolates (task T4)

Status: implemented as `oxiscript-runtime/src/iso_parallel/` (`ParExecutor`), merged onto the deterministic executor's trait (`iso/executor.rs`, task T3); the browser backend is a design only (section 5). Spec basis: `docs/stages/8.4a/async-spec.md` sections 9 (determinism), 10 (isolates, channels, deadlock) and 11 (execution per target).

## 1. What it is

`ParExecutor { threads }` implements `oxiscript_runtime::iso::Executor` and drives the same `Network` as `DetExecutor`. The network owns everything that gives a program its meaning (channels, the choice log, the deadlock decision, the `host:tx` / `host:rx` / `host:iso` ABI); an executor only decides who takes a turn and on which thread. The first version of T4 was written against a stand-in model (own channels, own `Isolate` trait, a made-up wasmi adapter) before the isolate model existed; at the merge that model was deleted, there is one channel implementation in the tree. Selected with `--sched=par` by the embedder (the CLI switch is not wired in this slice).

## 2. Concurrency design: barrier rounds

* One round: `admit()`; the unfinished slots go to a shared cursor; `threads` threads (the caller is one of them) call `Network::turn(slot)` on whatever they pull; join at a barrier.
* The barrier is the proof the contract demands before `stall()`: no turn is in flight. A round without progress and with an unchanged `epoch()` means every unfinished isolate was turned at the current epoch without effect; only then `stall()` is asked, and the answer is `wait_external` (a timer, a host-held end) or the final verdict. No timeouts decide a deadlock (AS-80).
* Per-slot serialisation, `Send`/`Sync` and the channel state are the network's business; a `Runtime` moves between threads only between turns.
* A panic inside a turn is caught (it must not leave the other threads at a barrier), the run ends with the round-limit verdict and the panic is re-raised on the caller's thread.
* Trade-off: a round waits for its slowest turn, so a long turn of one isolate idles the other threads. That keeps the quiescence argument trivial; a free-running pool with an in-flight counter is possible later without changing the trait.
* Not in this version: the wall-clock limit of the first T4 draft (the network has per-isolate limits and the embedder's clock handling), and `--sched=par` in `oxi run`.

## 3. Determinism

For a Kahn-clean network (no `try_send`, no `select` between channels) in which no isolate stops by itself, `ParExecutor` with any thread count gives the same results, per-channel token histories, deadlock verdict and deadlock report byte for byte, and the same choice log, as `DetExecutor` (round robin or shuffled). Global interleavings and engine fuel (AS-63) are not compared.

**Finding for AS-58 (stop of one isolate).** When an isolate stops by itself (trap, fuel exhaustion), its own result and everything downstream of it are schedule independent, but an isolate upstream of it learns of the stop only through a closed channel, and how many messages it sent before that depends on timing. If two isolates of one chain can both stop, even which one stops by itself depends on timing. AS-58 should say "for a network in which no isolate stops" (or: the stop of an isolate makes what is upstream of it schedule dependent). The tests compare leaf stops only (a trapping and a fuel-exhausted child that nothing feeds).

**Settled by D-63 and F3.** An isolate that stops by itself stops the whole network (one deterministic stop, `OXS-E0889`) unless it is supervised; the wording of AS-58 now says so. Both executors decide every stop (root finished, kill switch, quiescence) at the end of a round, so which isolates took a turn does not depend on the executor. The finding above stays true for what is *named*: the report is identical under every schedule when the failing isolates fail by their own input in the same round; see `isolate-failure-f3.md` section 2.

## 4. Tests

`oxiscript-runtime/tests/iso_parallel.rs`: guests are the WAT isolates of `tests/iso.rs` plus a relay. Every test runs the network with `DetExecutor` (round robin) as the oracle and compares its signature (results, channel histories, deadlock report, choice log) with `ParExecutor` at 1, 2 and 4 threads (three runs each) and with a shuffled `DetExecutor`: producer/consumer, pipelines through relays, random topologies (several independent pipelines, depth 0 to 3, random capacities and lengths; 6 seeds, `OXI_ISO_STRESS=1` runs 200), implicit close, deadlock beside a healthy pipeline, a trapping and a fuel-exhausted child, `try_send` logging and replay, a pending virtual timer. Run in release with debug assertions:
`OXI_ISO_STRESS=1 RUSTFLAGS="-C debug-assertions" cargo test --release -p oxiscript-runtime --test iso_parallel`.

Dropped at the merge (they tested the stand-in model, not the executor): select recording and replay on the stand-in's own `select`, the wall-clock limit of the stand-in, the panic-in-a-body test (the real guests cannot be made to panic), and the stand-in wasmi adapter tests. `try_send` replay, trap, fuel and deadlock are covered above on the real model; `select` of the real model is covered by T3's tests.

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

* Barrier protocol in `ParExecutor::run`: since F3 the coordinator runs under `catch_unwind` and the shutdown releases the barrier the workers are at (`in_round`), then re-raises; the panic of a turn wins over a later coordinator panic.
* A round finishes before `root_finished` is looked at, in both executors since F3 (`DetExecutor` used to return in the middle of a round): every unfinished slot takes exactly one turn in the round in which the root finishes.
* AS-58 wording (section 3).
