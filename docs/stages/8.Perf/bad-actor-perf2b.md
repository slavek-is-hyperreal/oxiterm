# BAD ACTOR 8.Perf.2b: RC elision in class code (rule R5 removed)

Reviewer: Claude Opus (BAD ACTOR). Target: branch `perf2b` ([perf2b.md](perf2b.md)): rule R5 removed from `oxiscript-ir/src/opt.rs`, `Rt::oom_collect` starting with a batch of at most 32 candidates, the slab fallback `new_slab_from_free_chunks`, and the changed `d57_eq::fuel_linearity_on_derived_struct_and_tree_equality`. This round adds tests, one runtime fix (BA-P2b-01) and this report.

Harness: `oxiscript-lower/tests/bad_actor_perf2b.rs`. Convention as in [bad-actor.md](bad-actor.md): `r_p2b_*` = finding (the reproducer; passes once fixed), `probe_p2b_*` = attack that held, `measure_p2b_*` = ignored measurement that prints a table. Heavy tests are `#[cfg_attr(debug_assertions, ignore)]`.

```
cargo test --release -p oxiscript-lower --test bad_actor_perf2b
cargo test --release -p oxiscript-lower --test bad_actor_perf2b measure_p2b -- --ignored --nocapture   # tables below
OXI_BA_GEN=3000 cargo test --release -p oxiscript-lower --test bad_actor_perf2b probe_p2b_generated_class_graphs -- --exact
cargo test --release -p oxiscript-lower --test bad_actor_perf2b -- --ignored r_p2b_03   # BA-P2b-03, fails (residual)
```

## Verdict

**No use-after-free, no double free, no leak and no missed cycle found.** The elision itself held against 3,000 generated class-graph programs (Linked and LinkedDebug), targeted cycle shapes and the AWFY/OxiPerf workloads (live objects after `collect_cycles` and after `deinit` are identical at opt 0 and opt 1). The speedups are explained by RC elision alone; the runtime changes never ran in the benchmarks.

Two resource-rule violations were found. BA-P2b-01 (a later call can cost more fuel at opt 1 and run out of fuel where opt 0 completes) is **fixed** in the host housekeeping. BA-P2b-03 (opt 1 traps `out_of_memory` where opt 0 survives) is **open and needs a lead decision**: it cannot be fixed in the optimiser without bringing R5 back, because the bounded in-call recovery flips on a single incidental candidate even at opt 0.

| ID | Severity | What | Status |
|---|---|---|---|
| BA-P2b-01 | P2 | Deferred destruction moves into a later call: opt 1 runs out of fuel where opt 0 completes; the d57 test change hid it | Fixed (`oxiscript-runtime` housekeeping), d57 test restored |
| BA-P2b-02 | P3 | The collector's candidate buffer is allocated one call later at opt 1 (about 2,200 fuel, once per instance) | Residual, documented |
| BA-P2b-03 | P2 | Opt 1 traps `out_of_memory` where opt 0 survives (18 and 20 pages); one elided candidate decides | Decided (owner 2026-12-08): the rule is relaxed in `ir.md` (best effort at the memory limit); robust recovery is an 8.M follow-up |
| BA-P2b-04 | P3 | The d57 steady-state loop accepted a non-converged reading (no assert after 64 calls) | Moot: the original single-call test is restored |

## Where the speedup comes from

**RC elision, not the allocator.** Fuel of one `run(n_quick)` call in wasmi (third call, steady state), opt 1 with R5 (scratch build with the old rule restored) against opt 1 on `perf2b`, next to the GitHub A/B wall-clock ratios:

| workload | static retain/release R5 -> new | fuel R5 | fuel new | fuel ratio | wall ratio (A/B) |
|---|---|---:|---:|---:|---:|
| lib_stackblur | 74/83 -> 16/25 | 1,735,364,492 | 740,981,454 | 0.427 | 0.385 |
| awfy_list | 12/24 -> 7/19 | 48,778,374 | 20,089,257 | 0.412 | 0.408 |
| awfy_richards | 86/104 -> 58/76 | 196,777,500 | 119,993,197 | 0.610 | 0.615 |
| awfy_deltablue | 243/257 -> 153/167 | 1,186,600 | 920,557 | 0.776 | 0.765 |
| lib_base64 | 29/46 -> 10/27 | 45,963,659 | 37,766,805 | 0.822 | 0.768 |
| awfy_cd | 600/622 -> 402/424 | 26,455,778 | 22,318,464 | 0.844 | 0.80 |
| awfy_havlak | 223/232 -> 161/170 | 11,909,855,543 | 10,117,709,690 | 0.850 | |
| lib_semver | 125/383 -> 112/370 | 8,059,361 | 7,989,111 | 0.991 | |
| workloads without class/union/closure pairs (sieve, mandelbrot, sort, map_set, matmul, hex, ...) | unchanged | | | 1.000 | ~1.0 |

* The fuel ratios track the wall ratios; fuel counts executed instructions, so the time saved is the RC calls (and their candidate bookkeeping) removed from hot loops. `lib_stackblur` walks a ring of `BlurStack` class objects in its inner loop (`stackIn.r = ...`, `stackIn = nx(stackIn)`); every pixel did several class retain/release pairs, now gone. `awfy_list` is the same story for its list nodes; its *static* change is small (5 pairs) but they sit in the recursive hot path.
* **The runtime changes never ran.** In every workload the number of out-of-memory collections (`STAT_COLLECTIONS` during the calls) is 0 and the peak memory is far below the 8,192-page limit of OxiPerf (stackblur 40 pages, havlak 3,435). `new_slab_from_free_chunks` is only reached after an aligned `dlmalloc` request failed, which needs `memory.grow` to fail, which happens only at the limit; `oom_collect` only after an allocation failed. So neither the first-batch change nor the slab fallback contributed.
* **Nothing that should happen was skipped.** Results identical; after `collect_cycles` and `deinit` the live-object counts are identical at opt 0 and opt 1 (deltablue 39 -> 0, cd 2 -> 0, havlak 5 -> 0, semver 0). Havlak's housekeeping frees fewer cycles during the calls at opt 1 (89,694 vs 134,555) but `collect_cycles` afterwards frees correspondingly more: 134,555 + 1,658,554 = 89,694 + 1,703,415 = 1,793,109, the same total; the candidates are only ordered differently.
* **lib_base64 carries deferred destruction across calls** (2,687 pending objects at the end of every call at opt 1, bounded, 0 at opt 0). This already happens with R5 (8.Perf.1, string arrays). With the BA-P2b-01 fix the host housekeeping now drains it between calls.

## Findings

### BA-P2b-01 P2 (fixed): deferred destruction moves into a later call; opt 1 runs out of fuel where opt 0 completes

**What happens.** A dropped structure is destroyed by the deferred destruction queue, and every `release` and every allocation drains a bounded share (256 units) of it. How much of the queue a call works off therefore depends on how many `release` calls it makes, and the optimiser removes `release` calls. Opt 1 leaves the rest in the queue, and the host's housekeeping did not drain a non-empty queue unless the candidate buffer was full, memory had grown or was under pressure. So the *next guest call* paid for it.

`r_p2b_01_deferred_destruction_shifts_fuel_into_a_later_call`: `drop` lets go of 60,000 class objects and then reads 4,000 class objects out of an array (borrow pairs: kept at opt 0, elided at opt 1); `work` allocates and computes. Fuel per call before the fix:

| call | opt 0 | opt 1 |
|---|---:|---:|
| `drop(4000)` | 27,831,309 | 329,575 |
| `work(4000)` | 16,152,058 | 39,363,931 |

With `fuel_per_call` at 1.02x the largest opt-0 call, opt 0 completes every call and opt 1's `work` traps `out_of_fuel`. That breaks `ir.md`'s rule (opt 1 may complete where opt 0 runs out of fuel, never the other way round), and the per-call claim of `perf2b.md` ("fuel of an optimised program goes down or stays").

**The d57 test change hid exactly this.** Per-call fuel of `cmp_trees` after each `prep_trees` (before the fix):

| depth | opt 0 calls 1..4 | opt 1 calls 1..4 |
|---|---|---|
| 200 | 27,623 / 27,361 / ... | 75,763 / 42,853 / 23,747 / 23,747 |
| 400 | 54,623 / 54,361 / ... | 96,217 / 101,173 / 96,481 / 84,935 |

The first calls at opt 1 cost up to 1.9x opt 0, while `prep_trees` at opt 1 is cheaper (403,216 vs 678,480). Cumulatively opt 1 is cheaper (970,610 vs 1,113,630 over prep and 8 calls at depth 400), so the author's explanation of the attribution is right, but the per-call consequence is a rule violation. The steady-state loop also accepted whatever value it had after 64 calls without asserting that it converged (BA-P2b-04).

**Fix** (`oxiscript-runtime/src/runtime.rs`, `maybe_collect_cycles` -> new `drain_pending`): before the collection decision, a turn that left work in the destruction queue has it drained with `oxi_collect_step` calls sized to the queue (`max(64, pending)` units, doubling while objects remain, at most the housekeeping budget) until the queue is empty or the budget is spent; the rest of the pass gets what is left of the same budget. The collection policy's state (triggers, cooldown, backoff, step size) is not touched, so a big drop cannot be mistaken for "a candidate too big for a full step" and push real collection into a backoff. A drain step that finishes the queue with budget left also runs candidate trials (that is how `gc_step` works); sizing the step to the queue bounds that extra work by about the queue size, so a small leftover queue does not become a full-budget collection pass below the collector's threshold. The work is charged to housekeeping, as the doc comment and `abi.md` section 4 already promised for collection work; `abi.md` describes the drain. After the fix:

* `r_p2b_01` passes, and every call of its sequence costs at most what it costs at opt 0 (`work` 13,488,044 at opt 1 vs 16,152,058).
* The **original** d57 test (single-call reading, as on `dev`) passes again at opt 1, so the test is restored; the pending queue is 0 after every call (`probe_p2b_d57_every_call_at_most_opt0`).
* D-48 (same fuel on every target) is not affected: the housekeeping is driven only by `oxiscript-runtime` (no other host drives `oxi_collect_step`; the native host does not run housekeeping), and it is not charged to `last_fuel_used`. `probe_p2b_fuel_is_the_same_on_every_target` compiles the d57 and BA-P2b-01 programs for device, web and server at both levels: identical per-call fuel.
* Housekeeping cost, before -> after the fix (wasmi, 4 to 6 calls, opt 1): deltablue, semver and richards run exactly the same housekeeping steps and fuel as before (they leave no pending work). `lib_base64` now runs one housekeeping step per call (about 1.07M fuel) that drains the 2,687 objects the call leaves behind; its guest fuel per call drops from 37.77M to 36.70M (the work moved out of the guest call, as intended).

Residual: the drain is bounded by the housekeeping budget `pump_fuel.max(fuel_per_call)`. A queue bigger than one budget still spills into the next guest call. At opt 0 the same call would then usually carry a spill too, but opt 1 still spills more by the shift, bounded by what one call at opt 0 drains itself; this is not covered by a test.

### BA-P2b-02 P3 (residual): the candidate buffer is allocated one call later

At depth 50 the first `cmp_trees` costs 8,405 at opt 1 against 7,111 at opt 0 (later calls 6,197 vs 7,111). `prep_trees` at opt 0 buffers 100 candidates and allocates the collector's candidate vector (`STAT_INTERNAL_BYTES` 512 after the call); at opt 1 its balanced pairs are elided, nothing is buffered (internal bytes 0) and the vector is allocated by the first candidate in `cmp_trees`. A one-time cost of about 2,200 fuel per instance, the same family as P-01 (first use of a size class) in [bad-actor.md](bad-actor.md); the rule's "first call never costs more" holds, a later call can cost this much more once. `probe_p2b_d57_every_call_at_most_opt0` allows exactly this (at most 4,096 extra fuel in total). Fix if wanted: allocate a small candidate buffer in `oxi_rt_init` at both levels (changes the init fuel and `internal_bytes` of every program, so it was not done here).

### BA-P2b-03 P2 (decided 2026-12-08: rule relaxed, 8.M follow-up): opt 1 traps out_of_memory where opt 0 survives

Found by `probe_p2b_generated_class_graphs_at_the_memory_limit` (seed 56, 20 pages, 20,000 iterations). Minimised (`r_p2b_03_one_elided_candidate_flips_oom_survival`):

```
const k15 = x3; x3.f = (): i32 => k15.v + 15; const h15 = x3.f; if (h15 !== null) { s = s + h15(); }
const k50 = x1; x1.f = (): i32 => k50.v + 50; const h50 = x1.f; if (h50 !== null) { s = s + h50(); }
s = s + swapA(x1, x0);
x2 = x2;
```

| pages | 16 | 18 | 20 | 22 | 24 |
|---|---|---|---|---|---|
| opt 0 | ok | ok | ok | ok | ok |
| opt 1 | ok | **out_of_memory** | **out_of_memory** | ok | ok |
| opt 1 with R5 (scratch) | | ok | ok | | |
| opt 0 without the line `x2 = x2;` | ok | out_of_memory | out_of_memory | ok | ok |

* The only IR difference between opt 1 with and without R5 is the elided `retain/release` of the no-op `x2 = x2` (the release made `x2` a collection candidate).
* Opt 0 itself flips on that source no-op (last row; an extra `x0 = x0;` does not help, `x0` is already a candidate). So the bounded in-call recovery decides on incidental candidates, and R5 was what kept the candidate buffers of opt 0 and opt 1 identical for cycle-capable types. Neither runtime change of this stage affects it (same results with the old first batch).
* The trap site (scratch build with a distinct trap kind per site) is `buffer_purple` -> `push_root`: the candidate buffer is full (every iteration buffers two closures that die later and stay in the buffer until a sweep reaches them), it cannot grow at this heap size, and one bounded collection (8,192 units) frees no slot. A swept-but-unfinished buffer frees at most one slot per attempt (`free_one_root_slot`), so whether a slot appears depends on what lies at the sweep cursor.
* Not a safety problem; it is the residual named in `perf2b.md` ("other shapes ... were not changed"), but it does break the one-directional rule, and the generator finds it on its own.

**Options for the lead** (I did not change the rule):

1. Restore R5 (all of it: keeping only move pairs does not help this case) and lose the speedups above (stackblur fuel 0.43, list 0.41, richards 0.61 back to 1.0).
2. Amend `ir.md` / `implementation.md`: survival at the memory limit is best effort; opt 1 and opt 0 may differ in either direction at the limit (results, traps other than `out_of_memory`, and leak counts must still agree). Then `probe_p2b_generated_class_graphs_at_the_memory_limit` and `r_p2b_03` become two-directional checks (only `out_of_memory` may differ).
3. Make the recovery not depend on incidental candidates (8.M): e.g. let `push_root` compact the swept gap in bulk instead of one slot, or reserve candidate-buffer headroom. That would fix opt 0's own flip too.

Both tests are `#[ignore]` with the reason until the lead decides; no non-ignored test fails on the branch.

## What held

1. **Use-after-free / double free through elided class pairs.** `probe_p2b_generated_class_graphs`: a generator of class graphs over four locals with 20 statement shapes: field and array aliasing, the only owner overwritten inside the window (`const o = x.a; x.a = y; o.v`), `arr[0]` overwritten while an element borrowed from it is read, `pop`, self-capturing closures stored in the captured object and called, method receivers that mutate `this` and store `this` in itself, a callee that overwrites the field its argument came from, hand-off through a global that a callee clears, two-cycles closed and dropped, optional chaining. 3,000 programs (300 in the default run) x 4 calls x Linked and LinkedDebug: results, traps, live objects after `collect_cycles` and after deinit identical at opt 0 and opt 1, no `stale_object`. Pairs are per block, so `?`, early return, `break`/`continue` and switch arms cannot span one; the generator still produces those joins through `if`.
2. **Cycles the collector could miss.** Removing a *move* pair (`retain x; store; release x` with the release as x's last) removes a dec-to-nonzero that buffered x. Attacked with cycles closed by moves through field chains, with an allocation between the first candidate and the closing store (`probe_p2b_cycles_closed_by_moves_are_still_collected`, 200,000 iterations at 24 pages). Held: the object of the closing store always gets a later release (its kept temp retain, because a managed store is a dropping operation for R2, or the local's own final release), so a candidate exists after the cycle is closed. Workload totals (havlak above) agree exactly.
3. **`OOM_FIRST_BATCH` against a shared live subgraph** (`probe_p2b_shared_live_subgraph_at_the_memory_limit`): 60,000 dead self-cycles that all point into one live list of 500 to 6,000 nodes, at 24, 40 and 64 pages. Identical outcomes at both levels and identical with the first-batch line removed (scratch): 24 pages traps at both levels either way, the rest survive with 0 live objects. The smaller first batch costs nothing here.
4. **`new_slab_from_free_chunks`** (code review): every held chunk is freed on every exit (found, `dl_malloc` = 0, 64 tries); the chain lives in the first word of a chunk that is not handed out; the alignment test cannot overflow (`p & 4095`). It may grow memory by a page while it holds chunks (plain `dl_malloc` can call `memory.grow`); pages never shrink, so a failed fallback can leave the instance slightly larger. Not reached by any workload.
5. **Fuel determinism (D-48).** Fuel is metered in the module; the housekeeping fix runs outside guest fuel and only in `oxiscript-runtime`; same per-call fuel for device, web and server (`probe_p2b_fuel_is_the_same_on_every_target`).
6. **Wasm vs native (w2c2).** `oxiscript-native/tests/bad_actor_perf2b_native.rs`: 30 generated class-graph programs at opt 1, wasmi vs a w2c2 native executable (default build flags): identical transcripts (results, traps, leak count after deinit). Needs `OXI_W2C2_SRC` and the native host staticlib; it skips loudly without them.

## Commits and tests

Commits on `ba-perf2b`: 6345bb9 (tests, first housekeeping fix, d57 restored), 7c5e3e5 (this report), 42add53 (fix narrowed to a separate drain phase `drain_pending`, native differential, cross-target fuel probe), and the final commit (drain steps sized to the queue, report).

Tests run (release, local): `-p oxiscript-runtime` and `-p oxiscript-rc` whole suites green; `-p oxiscript-lower`, `-p oxiscript-runtime` and `-p oxiscript-rc` whole suites green with the final version of the fix (101 test binaries, 0 failures); `bad_actor_perf2b` generator with 3,000 programs; native differential with 30 programs. Clippy `-D warnings --all-targets` clean on `oxiscript-runtime`, `oxiscript-lower`, `oxiscript-native`. No benchmarks were run (fuel numbers are wasmi `last_fuel_used`).
