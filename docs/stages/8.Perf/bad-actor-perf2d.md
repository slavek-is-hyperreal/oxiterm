# BAD ACTOR 8.Perf.2d: cursors (borrowed block parameters)

Reviewer: Claude Opus (BAD ACTOR). Target: branch `gemini-perf2d` ([perf2d.md](perf2d.md)), implemented by Gemini: `borrow` block parameters in the IR (`types.rs`, `build.rs`, text format, `verify.rs`), their rules in the static RC model (`opt.rs`, `check_func`) and cursor inference (`opt.rs`, `infer_cursors`). This round adds tests, three fixes and this report (branch `ba-perf2d`).

Harness: `oxiscript-lower/tests/bad_actor_perf2d_r1.rs` (reproducers, speed-up accounting, generator), the shared generator `oxiscript-lower/tests/common/perf2d_gen.rs`, `oxiscript-ir/tests/perf2d_bad_actor.rs` (negative IR for the model), and `ba_p2d_native_single_owner_chain_walks` in `oxiscript-native/tests/bad_actor_perf2d.rs` (wasmi against w2c2). Convention as in [bad-actor.md](bad-actor.md): `ba_p2d_NN_*` = finding (the reproducer; passes once fixed), `ba_p2d_*` without a number = attack or measurement that holds, `probe_*` = ignored measurement.

```
cargo test --release -p oxiscript-lower --test bad_actor_perf2d_r1 -- --nocapture
OXI_BA2D_GEN=1500 cargo test --release -p oxiscript-lower --test bad_actor_perf2d_r1 generated
cargo test --release -p oxiscript-lower --test bad_actor_perf2d_r1 probe_compile_time -- --ignored --nocapture
cargo test --release -p oxiscript-ir --test perf2d_bad_actor
OXI_REQUIRE_W2C2=1 cargo test --release -p oxiscript-native --test bad_actor_perf2d   # w2c2 toolchain + native host lib
```

## Verdict

**One P0 use-after-free at the default optimisation level, fixed.** Inference turned a loop variable into a cursor (no count of its own) and then passed it as a borrowed argument to a call that could drop the walked structure. A callee may assume its borrowed parameters stay alive for the whole call, so a callee that cleared the holder freed the node it then read. `opt 1` returned 154 where `opt 0` returned 78. `awfy_richards` contains this pattern (`Scheduler.schedule` passes the cursor to `runTask`), and that is where most of its measured gain came from. A second, related hole in the model is closed too. A third finding is compile time cubic in the number of loops. After the fixes, the stage's main speed-up (`awfy_list`) is unchanged and proven to be retain/release elision: identical results, no stale object, no leak, and executed RC instructions counted.

| ID | Severity | What | Status |
|---|---|---|---|
| BA-P2d-01 | P0 | A cursor passed uncounted as a borrowed argument to a call (direct, method `this`, closure) that can drop its referent: use-after-free in the callee, wrong results at opt 1. Inferred in `awfy_richards::Scheduler.schedule` | Fixed (`check_func`: such a call operand is rejected, so inference keeps the web owned) |
| BA-P2d-02 | P1 | The model accepted any *uncounted load* (for example `getfield` of a cursor) passed to a call that can drop it when no back edge re-checked it. It is the same hole as 01 for values derived from a cursor. The lowering retains these today, so it is not reachable from source, but the model is the stage's soundness oracle and "the verifier must reject every unsafe cursor" did not hold | Fixed (the rule of 01 covers every uncounted operand that is not a borrowed function parameter) |
| BA-P2d-03 | P2 | Cursor inference cubic in the number of loops it rejects: each validation round stopped at the first bad block, dropped one web and re-ran the model over the whole function. 200 rejected loops in one function: 5.9 s against 27 ms with cursors off | Fixed (blame from all blocks per round; no borrow-set tracking in functions without cursors): 0.26 s |

Hardening without a finding: the optimiser now re-checks a function with the model after the pair-elision pass that runs after cursor promotion, and falls back to the pre-cursor form if the model cannot explain it. No case was found where it triggers.

## The speed-up: what it is and what it is not

The concern was that a retain that should have happened but was skipped looks exactly like a speed-up. `ba_p2d_speedup_is_rc_elision_static_and_dynamic` settles it on the fixed branch. For every OxiPerf suite it lowers once and optimises twice in-process: cursors off (`optimize_with_cursors(.., false)`, exactly the 8.Perf.2c pass on the same build) and cursors on.

**Static.** It lists every function whose retain/release count changed and requires each one to have a cursor or to call (transitively) a function that has one.

| Suite | opt 0 ret/rel | cursors off | cursors on | Functions that changed |
|---|---:|---:|---:|---|
| `awfy_list` | 12/24 | 7/19 | 3/13 | `isShorterThan` 4/6 -> 0/0 (6 borrow params) |
| `awfy_richards` | 90/119 | 57/75 | 54/72 (Gemini: 52/70) | `append` 6/3 -> 3/0; `Scheduler.schedule` 4/2 -> 2/0 only before the fix (BA-P2d-01) |
| `awfy_deltablue` | 243/265 | 112/126 | 96/109 | `Dict.at` (x2), `Dict.getKeys`, `Constraint.inputsKnown` (cursors); `Planner.change`, `chainTest`, `projectionTest`, `init.globals` (indirect, see below) |
| `awfy_havlak` | 235/249 | 109/118 | 107/115 | `BBDict.at` 2/3 -> 0/0 |
| all others | | | unchanged | none |

In the indirect functions, a callee lost releases that belonged to its own cursors. Its drop summary (8.Perf.2c `CallGraphDrops`) therefore no longer contains those types, and a pair around the call became removable under the 2c rules. One example is `retain %v4; call @makeEdit(.., %v4, ..); release %v4` in `Planner.change`. This is correct: `makeEdit` no longer executes any release that can reach `Sym`. The rule of BA-P2d-02 rechecks it (the borrow into the call is accepted only because the call cannot drop it).

**Dynamic.** The test inserts a counter increment after every `retain`/`release`. It does this *after* optimisation, so the count cannot influence it. Then it runs each version and reads the counter. Results are identical at opt 0, cursors off and cursors on, and under the debug runtime (which traps `stale_object` on a retain or release of a freed object). Live objects after `collect_cycles` + `deinit` are 0 in all of them.

| `run(1)` | fuel opt 0 | fuel off | fuel on | executed RC ops opt 0 | off | on |
|---|---:|---:|---:|---:|---:|---:|
| `awfy_list` | 16,502,202 | 6,706,161 | 1,214,438 | 243,369 | 91,885 | 8,449 |
| `awfy_richards` | 205,374,063 | 117,839,884 | 115,937,690 (Gemini: 102,764,888) | 2,621,818 | 1,361,725 | 1,320,537 (Gemini: 1,107,327) |
| `awfy_deltablue` (`run(5)`) | 1,257,544 | 872,213 | 864,171 | 9,973 | 5,315 | 5,125 |

In `awfy_list` the cursors remove 83,436 executed RC instructions per `run(1)` and 5.49 M fuel, about 66 fuel per removed instruction. That is the cost of an out-of-line `oxi_retain`/`oxi_release`. A non-final release of `Element` (a type that can form cycles) also buffers a cycle candidate, which is why candidates drop from 93 to 63 in perf2d.md's table. Fuel 6.71 M -> 1.21 M is a factor of 5.5, matching the measured native 5.6x (`awfy_list` 0.178). Every one of the removed instructions belongs to `isShorterThan`: `x.next`/`y.next` walks with no store, call or release in the loop. Both lists are kept alive by `tail`'s parameters for the whole call, so no retain is needed.

**`awfy_richards` was mostly the bug.** On Gemini's branch, 213,210 of the 254,398 removed RC instructions came from `Scheduler.schedule`. That loop calls `cur.runTask()` with the cursor as borrowed `this`. `runTask` (transitively) can release a `TaskControlBlock`, so a callee that unlinked the current task would read a freed object. Nothing in the benchmark does that, so the benchmark's results were right, but the inference had no proof. With the fix, richards keeps only the `append` cursors: fuel 117.8 M -> 115.9 M (1.6 %), not 12.8 %. **The measured 0.878 for richards (and part of the 0.932 geomean) will not survive. Re-measure on GitHub.** `awfy_list` and `awfy_havlak` (`BBDict.at`) are unaffected; `awfy_deltablue` keeps all its cursors (96/109).

## Findings

### BA-P2d-01 P0 (fixed): cursor passed to a call that can drop it

`ba_p2d_01_cursor_as_borrowed_arg_to_dropping_call` (source), `ba_p2d_01c_*` (the same in a `Result` walk, where the callee reuses the freed slot and retains the node: `stale_object` trap), `ba_p2d_01_checker_rejects_cursor_passed_to_dropping_call`, `..._to_closure_call`, `ba_p2d_01_inference_keeps_owned_cursor_passed_to_dropping_call` (IR).

```oxs
function clearAndRead(h: Holder, n: Node): i32 { h.head = null; const pad = new Node(77, null); return n.v + pad.v; }
function walk(h: Holder, stop: i32): i32 {
  let cur = h.head; let s = 0;
  while (cur !== null) {
    if (cur.v === stop) { return s + clearAndRead(h, cur); }
    s += cur.v; cur = cur.next;
  }
  return s;
}
```

At opt 0 the loop parameter holds a count, so the node survives `h.head = null`. As a cursor it holds none: the whole chain is freed, `pad` takes the node's slot, and `n.v` reads 77. `check_func` checked a cursor operand *before* applying the instruction's invalidation, which is right for every operation except a call: the callee runs *while* it uses the argument. The only check after a dangerous operation was "a later use of the invalidated cursor". A cursor whose last use is the call argument (`return`, `break`, end of loop) therefore passed.

Fix (`Model::step`): an operand of `call`/`call_closure` (host imports included) that is not consumed, has static count 0, is not a borrowed function parameter, and whose type the call can drop (`invalidates_borrow`, that is `CallGraphDrops` or `TOP`) is a model violation. It is blamed on the cursor, so inference reverts that web to owned (`retain`/`release` restored). A cursor with a count (`retain p; call; release p`) is accepted.

### BA-P2d-02 P1 (fixed): uncounted loads into dropping calls

`ba_p2d_02_checker_rejects_field_of_cursor_passed_to_dropping_call`: `%nx = getfield N.next %u` (`%u` a cursor), `call @clear(%h, %nx)`, `ret`. The model inserts `getfield` results into the protected-borrow set and only checks them where they flow into a `borrow` parameter, so this passed. ir.md already says such a borrow must be retained before any call that can drop it. The lowering does that (`ba_p2d_01b_derived_borrow_to_dropping_call` holds at both levels), so it is not reachable from OxiScript today. But `check_func` is the stage's soundness oracle for hand-written and future IR. The rule of 01 is therefore not limited to cursor roots. It applies to every uncounted operand except borrowed function parameters, which the caller keeps alive.

Does it reject legitimate lowering? The whole `oxiscript-lower` and `oxiscript-wasm` suites pass with it, including the `check_module` corpus of `perf_8perf` (opt 0 output still explained, opt 1 still explained). `ba_p2d_02_rule_skips_no_lowered_function` shows that it makes the optimiser skip no function in a program with host calls, closures, methods and dropping helpers fed with field loads, or in any single-file OxiPerf suite.

### BA-P2d-03 P2 (fixed): cubic compile time

`ba_p2d_03_cursor_inference_is_not_cubic_in_rejected_loops` and `probe_compile_time_many_loops` (`k` sequential list walks in one function, release build; "hostile" = each loop passes the cursor to a dropping call in a `return`):

| k | off | on, before | on, after | benign on, after |
|---:|---:|---:|---:|---:|
| 50 | 3 ms | 107 ms | 24 ms | 18 ms |
| 100 | 9 ms | 758 ms | 86 ms | 63 ms |
| 200 | 27 ms | 5.9 s | 262 ms | 122 ms |

The fixed-point loop of `infer_cursors` is sound, but each round dropped only the web blamed at the first bad block. With `W` rejected webs that is `W` rounds of a model run over the whole function, and every run copies the protected-borrow set (which grows with every `getfield`) on every edge. The trial run now continues past bad blocks and returns the blame of all of them, so all of them are dropped in one round. That is sound, because dropping a web only restores retains/releases and the accepted result is still the one the model passes. A function without `borrow` parameters no longer tracks the set. The rest is quadratic (`build_web_plan` scans the function once per web, and set copies per edge), and the backend's nesting limit (`OXS-E0603`) stops a function at about 300 sequential loops.

## Attacks that held

* **Escapes.** These are rejected by the model and never inferred: return, `setfield`/`array.set`/`array.push`/`global.set` value, `closure.new` capture, `own` argument, host `fn` argument, laundering into an owned block parameter with or without `retain` (Gemini's `rc_verifier_rejects_every_cursor_escape`), and capture in a closure (`walkAndEscape`).
* **Mutation of the walked structure in the loop.** These invalidate the cursor through the 2c type graph: store into the list (`cur.next = nx.next`), clearing the holder field, the global or the array slot (`h.head = null`, `gHead = null`, `h.arr[0] = ..`, `pop`), dropping calls, closures, methods and recursion. A later use or back edge is then rejected and the web stays owned. Allocation drains only objects that are already dead. A cursor's referent is reachable from a counted owner, so trial deletion cannot free it.
* **Loop variable not a borrow on every edge.** This covers `cur = new Node(..)` on one edge, an owned call result, `uninit`, an owner released before the branch, and the same value passed to an owned and a borrowed parameter on one edge. `build_web_plan` needs a matching retain on every external edge, and the model checks liveness after the edge's own consumption.
* **`is_unique` / copy-on-write.** A struct cursor could make `is_unique` answer "unique" where opt 0 sees a shared value. The model invalidates the cursor at `is_unique` of its type, and every copy-on-write sequence also releases the old value (a drop of that type in the callee's summary), so mutation in place through a cursor alias cannot be followed by a use.
* **The generator** (`ba_p2d_generated_single_owner_chain_walks`). Each node is held only by its predecessor, and the head by a holder field, a global or an array slot. The 29 statement kinds include all the above, `?` early return, `switch` over a union, nested walks of the same type, break/continue/return, and allocation on one edge. Dropping helpers allocate pads into the freed slots and then retain the node, so a stale cursor changes the result or traps `stale_object` in the debug runtime. 4 calls per program, Linked and LinkedDebug, opt 0 against opt 1: results/traps, live objects after `collect_cycles`+`deinit`, fuel (opt 1 never higher), deterministic output, IR text round trip of the optimised module. 1,500 programs (about 70 % with a cursor) pass on the fixed branch. On Gemini's code it fails at seed 159, which is BA-P2d-01. Gemini's own generator could not see that: its nodes are all held by an array for the whole walk, so no drop in a loop ever freed one.
* **Native.** `ba_p2d_native_single_owner_chain_walks` runs 16 generated programs at opt 1, alternating release and debug runtime, under wasmi and as w2c2 executables (`OXI_REQUIRE_W2C2=1`). Gemini's four native tests also pass, which Gemini could not run. Native code has no fuel meter. For fuel, `ba_p2d_fuel_same_on_every_target_and_first_call_not_dearer` runs 24 generated chain programs compiled for the device, web and server targets at opt 0 and opt 1. Fuel per call is identical on all three targets, and the first call at opt 1 never costs more than at opt 0.
* **IR text format.** `borrow` prints and parses (`%p: borrow ref T`), and every optimised generated module round-trips exactly. The verifier rejects `borrow` on a scalar and mismatched flag lengths. The backend ignores the flag (block parameters are Wasm locals), so no codegen path depends on it.

## Residual risks

* **Soundness rests on the 2c type graph.** That means exact store typing, no subtyping/interfaces/covariant arrays, and callees never taking ownership except a `mutating` `this` (bad-actor-perf2c.md). A cursor's protection is "no instruction that can drop a reachable type", so any future way to drop an object that the graph does not see breaks cursors as well as R2 pairs.
* **Uncounted `getfield` results used after a dangerous instruction**, other than as a call argument or a `borrow` edge argument, are still not checked by the model. That is the pre-existing 8.M contract ("Unprotected borrows": the lowering retains them). Cursor inference removes only retains on edges into its own webs, and every value it touches is re-checked at the edge.
* **Precision lost by the fix.** A loop that passes its cursor to any call that can drop the cursor's type stays owned (richards `schedule`). A cheaper fix, a `retain`/`release` around just that call, would save nothing there: it is one pair per iteration, as before.
* Compile time of inference is still quadratic in the number of loops per function (about 0.12 s for 200 benign loops). The `OXS-E0603` nesting limit bounds it.
* Clippy: the machine has clippy 1.98, not 1.100. `-D warnings` is clean on `oxiscript-ir`, `oxiscript-lower` and `oxiscript-native` with all targets.
* Test runs on this branch: all of `oxiscript-ir`, `oxiscript-lower` and `oxiscript-wasm` (release, `--no-fail-fast`, 99 test binaries), and `oxiscript-native --test bad_actor_perf2d` with w2c2. One exception: `oxiscript-lower/tests/bad_actor_link2.rs::in_call_oom_collect_scales_linearly` fails (per-cycle wall time grows 2.4x from 500k to 4M cycles). It fails the same way with Gemini's unmodified `opt.rs`, with identical fuel at every size, so it is not caused by this round. It is a wall-clock scaling test and was run on a loaded machine. Not investigated further.
