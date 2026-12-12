# Stage 8.4 Step F2 Implementation: await chains without a stack, block-scoped `defer`, `let x: T;` across an `await`

**Scope:** the async fixes before the BAD ACTOR round, after A1..A4 (`docs/stages/8.4/implementation-a3.md` section 6, items 1, 3, 4, 5b). Owner rule: predictable and convenient for programmers and LLMs. Touched: `oxiscript-lower` (`async_fn.rs`, `async_types.rs`, `async_split.rs`, `async_expr.rs`, `fx.rs`, `driver.rs`, `call.rs`), the checker's `defer` wording, docs. No IR construct was added; `oxiscript-wasm`, `oxiscript-runtime` and `oxiscript-rc` are unchanged.

## 1. An awaited async call does not use stack per level

Before: `await p` polled the callee's frame inside the caller's poll, so a chain of n awaited calls (and async recursion) nested 2 to 3 Wasm frames per level on every wake: 200 levels worked, 400 trapped `StackOverflow` at the 512-frame bound, below what ordinary calls reach.

Now (all in the `poll` closure that every `Pending` carries, `async_wrappers`; the code of an `await` site is unchanged, so the size of an async function is unchanged):

* The module global `@async.depth` counts the awaited callees that are being polled inside one another. The `poll` closure of a callee that has not run yet (`state == 0`) checks it: below `AWAIT_INLINE_LIMIT` (64 levels, 2 frames each) it polls the frame inline (counter + 1 around the call, restored after it), exactly as before.
* At the limit the callee is **handed to a driver task**: the frame gets `mode = 1`, the id and generation of the polling task as the waiter (`wid`, `wgen`) and a new scheduler task (`did`, `dgen`) whose poll thunk (`f__drvpoll`) polls the frame and, when it is done, wakes the waiter. The `poll` closure returns "not done", the awaiting frame parks like for any pending child. Every later poll of the closure only reports `state == done` (a spurious wake is harmless), `take` still reads the frame's `res`. The decision is taken once, when the callee is first polled; the frame never changes mode.
* One scheduler task per 64 levels, so the limit of a chain is the task count: **about 64 x 1022 levels**, then the scheduler's out-of-memory trap (`T_OOM`), a clean error. Memory, not the stack, is the limit; fuel per guest entry is the next one (see the measurements).
* `await` of such a callee always suspends once (AS-43 allowed "may finish without suspending", it never promised it).
* **Cancel.** The cancel of a frame that was handed over (the `cancel` closure of its `Pending`) cancels the driver task (`@async.cancel_task`), whose cancel thunk (`f__drvcancel`) cancels the frame; `f__cancel` of an already cancelled frame is a no-op (new case `-2`). Cancelling a chain recursed through every level (2 frames per level), so `@async.cancel_task` queues the cancels that are requested while another one is running (global `@async.cdepth`, a queue of packed task ids) and the outermost call runs them after its own cancel returns: a chain is cancelled one 64-level segment after the other, never nested deeper than one segment.
* **Order, documented deviation from AS-52** (leaf first): within a segment innermost first as always; across segments the outer segment's `defer`s run before the inner segment's. It matters only for chains deeper than 64 awaits that are cancelled while parked.
* `select` arms and `s.spawn(p)` poll the same closure, so they are bounded too (a `select` arm polling an async callee counts as a level).
* The depth counter is balanced by construction (restored after the inline call); a trap ends the instance. The scheduler runs a task poll from the top, so a driver or any task starts at the counter of its caller of `oxi_sched_drain`, which is 0 on every entry.

### Measured (wasmi, `OXI_RUNTIME=linked` and `linked-debug`)

| Test (`oxiscript-lower/tests/async_f2.rs`, `async_a3.rs`) | Result |
|---|---|
| chain of 100, 500, 2000 awaited calls, fuel 20e9 per entry | works, every run leak free (debug runtime) |
| chain with the **default** 10M fuel per entry (`deep_await_chains_are_not_bounded_by_the_stack`) | 2400 works, 3200 stops with `OXS-E0420` out of fuel: a drain turn polls up to 64 tasks, each building 64 levels; raise the fuel with `@limits` |
| chain of 2000 cancelled by `t.cancel()`, twice in a row | works, the tasks are freed (the second chain would not fit otherwise at the limit) |
| chain of 2000 cancelled by the exit of its scope through `?` (a `defer` in the leaf runs) | works |
| a `tryScope` 150 levels down in a chain, a sibling fails while its body awaits a 300-level chain | the body returns `Err`, the chain is cancelled |
| the real limit (`the_limit_of_an_await_chain_is_a_clear_error`, `--ignored`, about 90 s in a debug build) | 70000 levels: `OXS-E0425` trap `out_of_memory` (the 1024-task table is full), not a stack overflow |
| depth counter after 50 chains of 100 | stays balanced |
| ordinary recursion | 512 frames (`OXS-E0421`), unchanged |

`a_function_with_hundreds_of_awaits_compiles_quickly_and_thousands_are_refused_cleanly` passes unchanged: an early design that put the decision at every `await` site doubled the locals per await (E0603 at 300 awaits), so it was dropped; `f__poll` is exactly the code of A3.

Cost: shallow awaits add one global read and write around the inline poll and a mode check (a few instructions each); fuel is not schedule independent anyway (A3 section 5). Every frame has five more fields (`mode`, `wid`, `wgen`, `did`, `dgen`, 20 bytes).

## 2. `defer` runs at the end of its enclosing block (also in ordinary functions)

* **Rule** (spec AS-45 revised, `grammar.md` 3.5): at the end of the enclosing block, and on `return`, `?`, `break`, `continue`; last registered first; interleaved with the release of the block's locals in reverse declaration order; once per iteration in a loop body; `return v` evaluates `v` first; a `defer` sees the current value of the locals it names; a defer in the body of a `scope` literal runs when the body ends, before the scope cancels its children; on cancellation of an async task the defers of the blocks that are still open run, innermost first.
* **How.** A `defer` statement adds a key to the lowering scope (`Fx::scopes`) next to the block's locals; `release_scope` (used by the block end and by every early exit through `release_scopes_from`) runs it. A defer that was lowered before an exit point has run its statement on every path to that point (it is directly in the block), so the number to run at each exit is static. In an ordinary function the closure lives in an SSA slot of the scope. In an `async` function the closure is on the frame's `defers` stack (as before: that stack is what `f__cancel` runs); leaving the block pops and runs it (the top of the stack is always the innermost open defer). No runtime marks are needed.
* **Ordinary functions, methods, closures:** `defer` was refused in lowering with `OXS-E0700`; now it works (`collect_defer_cells` makes the locals a defer names shared cells, in every function kind). The checker's message for `await` in a `defer` no longer says "runs while the task is cancelled".
* The old end-of-function run (`run_defers_inline`) is gone: `async_return` runs the defers through `release_scopes_from(0)`.

## 3. `let x: T;` without initialiser across an `await`

`Op::Uninit` (the zero reference of a non-null `Ref`/`Fn` declaration without initialiser) is re-created at each use like a constant (`async_split` `remat`) instead of being stored in a non-null frame field; definite assignment guarantees it is only released or overwritten. `OXS-E0700` for this case is gone (the lowering refusal list shrinks by two).

## 4. Playground and native

* `oxiscript-playground/tests/async_f2.rs`: an `async` main finishes on the playground without timers (`run_json`); with `host:timer` granted by the embedder (`RunConfig::extra_providers` + `timer_control`, the run path of `oxi run`) a program with sleeps, `select` against a timer, cancellation of sleeping children and a 1000-level chain of sleeps runs on a `VirtualClock` that a helper thread advances to the control's next deadline, so the test takes no real time and checks the virtual end time (200 ms).
* **`oxi-native` has no pump.** The generated glue never calls `oxi_tick`, the export dispatch skips every `oxi_` name, and `host:timer` is not provided (`needs host:timer@1, which the native host does not provide`, refused at build time). An async program without host operations gets the one scheduler drain that `oxi_init` and every export call perform (at most 64 task polls): it is complete for a few tasks, **not** for a program that needs more polls (hundreds of children, a chain of more than about 64 awaits now needs one poll per segment). A clear refusal could not be added without a marker in the module (the wasm exports `oxi_tick` for every module), which is `oxiscript-wasm`'s file; a real pump is a loop in `oxihost.c` calling a new `oxi_glue_tick` under the same budget/depth reset as a call (about 60 lines of C and glue plus a transcript convention for the clock): left for a native slice, noted here and in the report.

## 5. Tests and what changed in existing ones

* New: `oxiscript-lower/tests/async_f2.rs` (7), `async_f2_defer.rs` (10), `oxiscript-playground/tests/async_f2.rs` (2).
* Changed existing assertions (each stated reason): `async_a3_compiles.rs`: the `defer` in a sync function is no longer refused (removed the `OXS-E0700` assertion and the skip); `async_a3.rs::deep_await_chains_trap_cleanly_at_the_stack_limit` expected `StackOverflow` at about 400 levels, now `deep_await_chains_are_not_bounded_by_the_stack` (2000 levels must pass, the end of the ladder is out of fuel, never a stack overflow); `async_a3_twice.oxir` re-blessed (the `poll` closure and the frame type changed).

## 6. Open questions, risky spots (for the BAD ACTOR round)

1. **Cancel order beyond 64 levels** (section 1): a deliberate deviation from AS-52; owner may prefer leaf-first with a deeper stack (not possible) or accept.
2. **`@async.cancel_task` queue** is global module state (`@async.cdepth`, `@async.pcancel` an `Opt<[u64]>` global): check re-entrancy with `oxi_sched_deinit` cancelling all tasks while a queue is draining, and a trap inside a `defer` while the queue has entries (the instance is poisoned anyway).
3. **A cancel request for the task that is currently polling** is deferred by the scheduler (`FLAG_CANCEL_REQUESTED`): a frame handed to a driver whose waiter cancels it from inside the driver's own poll cannot happen (the waiter is another task), but a `scope` body that cancels its own parent's driver... not constructible with the affine `Task` API; worth a fuzz.
4. **Defer stack LIFO assumption in async functions**: `run_defer` pops the top of the frame stack and assumes it is the closure of the scope being left. It holds because every exit releases inner scopes first; an exit path that skipped a scope would run a wrong closure. `release_scopes_from` is the only path; `async_return` and `fail_fast_check` (`emit_return`) use it.
5. **Native** (section 4): no pump; chains longer than about 64 awaits or programs with many tasks can end early there.
6. `defer` bodies still cannot `await` (E0805); a `defer` inside a loop that uses `continue` is covered by a test, a labelled `break` out of two blocks with defers in both is not.
