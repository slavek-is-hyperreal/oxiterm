# 8.Perf.2b RC elision in class code (rule R5 relaxed)

Branch `perf2b`, on top of `dev`. Measurement is done on GitHub with `oxiperf-ab.yml` (compiler mode, below); no benchmark numbers are claimed here.

## What changed

1. **Rule R5 is removed** (`oxiscript-ir/src/opt.rs`, end of `try_pair`; the helper `Model::acyclic` went with it). Until now every retain/release pair of a value whose type can lie on a cycle (any class, any struct with managed fields, closures) was kept. Class code now goes through the same rules R1-R4 as strings and scalar arrays. R1-R4 are unchanged, so every guard against use-after-free (R2: a borrow needs an owned count or no dropping operation in the window; R3: no `is_unique` in the window; R4: inner pairs first) applies to classes as before.
2. **The out-of-memory collection no longer depends on the candidate distribution** (runtime, `oxiscript-rc`). This was the survey's prerequisite (section 4.1.2 of `docs/research/oxiscript-optimization-survey.md`). Two separate causes were found, both reproduced and fixed:
   * `Rt::oom_collect` ran its first `gc_step` with `batch = u32::MAX` (the whole candidate buffer in one trial). A trial over thousands of candidates exceeds the 2,048-unit step, is undone and halves the batch; with the 8,192-unit attempt budget only four such halvings fit, so the first out-of-memory event on a large buffer freed nothing and trapped. Which events came first depended on how many candidates were buffered (opt 0 buffers two candidates per dead 2-cycle, opt 1 without R5 one). Now `oom_collect` starts with `batch = min(batch, OOM_FIRST_BATCH = 32)`; `gc_step` already doubles the batch after every cheap trial, so only the starting point changes. The work bound per attempt (8,192 units, so under the default per-call fuel) is unchanged. The survey's alternative, a full unbounded `collect_cycles` before reporting OOM, was **not** taken: `abi.md` 3.1 and `8.M-link/fixes-2.md` bound the in-call recovery on purpose (a full collection can cost far more than the call's fuel and would turn a clean `out_of_memory` into `out_of_fuel`).
   * The slab allocator (`oxiscript-rc/src/wasm.rs`, `new_slab`) could fail an allocation while free memory existed. Slabs that become empty go back to `dlmalloc` as aligned 4096-byte chunks; `new_slab` took the first chunk of that size, which may be an unaligned free chunk (freed again, it comes back first on every try), then asked for an aligned block, which needs more than one chunk of room. With the heap at its limit that failed although plenty of aligned slabs were free (measured: 200,000 self-cycles at 64 pages, opt 0 and opt 1, `alloc(24)` failed while class 32 had free blocks). New last resort `new_slab_from_free_chunks`: hold up to 64 unaligned chunks (not freeing them) until an aligned one turns up, then give all held chunks back. It runs only after the old two attempts failed, so the common path, and with it the fuel of every program that does not hit the limit, is unchanged.

## Safety argument

* **Elision itself.** R5 never protected against use-after-free or double free; its only stated reason (`implementation.md`, risk 1) was that removing a release removes a `dec-to-nonzero` candidate mark and so changed which garbage the bounded OOM collection saw. For Bacon-Rajan the candidate mark of a *balanced* pair is a false alarm: the decrement that really leaves a garbage cycle with nonzero count is never part of a removed pair (the pair's `retain` and `release` cancel; the count that remains after the last real owner is gone is unchanged). So correctness of the collector is not affected, only the order and number of candidates; the remaining question was resource behaviour at the memory limit, which is what the runtime fixes address.
* **Equivalence rule** (`ir.md`: opt 1 may complete where opt 0 traps out of memory or fuel, never the reverse). This is checked empirically, not proved. A scratch sweep of 3 cycle shapes (self, 2-cycle, self-capturing closure) x 8 heap sizes x 3 iteration counts x opt 0/opt 1 (144 runs) gave, with R5 removed: old runtime 43 traps (most of them at opt 1 only, for the 2-cycle shape); slab fix alone (first batch unchanged) 40 traps; both fixes 2 traps, both at opt 0 only (opt 1 survived). The permanent test (`probe_perf2b_oom_grid_opt1_survives_wherever_opt0_does`) uses a 5 x 3 sub-grid of the same shapes and asserts the one-directional rule. The residual risk is the one named under "Left out".
* **Traps, results, leaks.** The differential harness (`perf_8perf` corpus: logs, results, trap kinds, leak counts after `deinit`, Linked and LinkedDebug with `stale_object` detection) runs unchanged over class-heavy programs and passes; new class-graph probes (ring, doubly linked pair, escape into an array and a field, overwrite of the field a borrow came from, self-capturing closure) compare opt 0 and opt 1 and require zero live objects after `deinit`.
* **Fuel (D-48).** Fuel of an optimised program goes down or stays (fewer RC calls); the differential (first-call fuel never above opt 0) passes. The runtime changes touch only paths that run after an allocation failure, with one narrow side effect: `oom_collect` lowers `Rt::batch` to at most 32, and that value stays until the host's later `gc_step` calls double it back, so the first collection steps after an out-of-memory event examine fewer candidates per trial (a different split of the same work, no change of the per-call bounds). Programs that never hit the memory limit run exactly the same runtime code as before. The *attribution* of deferred destruction work to a call does depend on the number of `release` calls the call makes, so a test that reads `last_fuel_used` of one call right after a call that dropped a large structure can see different numbers: `d57_eq::fuel_linearity_on_derived_struct_and_tree_equality` now measures the steady state (the fuel of two consecutive calls equal; the steady values are exactly linear, 6197, 12047, 23747, 47147 for depths 50 to 400); its old single-call reading included a share of the previous tree's destruction and only held by accident of the old release count.

## Tests

* Unit (IR text, `oxiscript-lower/tests/perf_8perf.rs`): `pass_moves_cycle_capable_types_like_any_other` (was `pass_keeps_moves_of_cycle_capable_types`; now `(0,0)` retain/release), `pass_removes_class_borrow_pair_without_barrier_and_keeps_it_across_a_call`; negative: `pass_keeps_class_borrow_pair_across_a_managed_store_that_can_drop_it` (aliasing), `pass_keeps_class_pair_when_the_value_escapes_into_a_field_and_is_used_after`, `pass_keeps_class_pair_when_the_value_escapes_into_an_array_and_is_used_after`; the existing `pass_does_not_move_a_borrowed_value_it_cannot_own` still holds for classes. Closure escape and cycles are covered end to end below (the IR syntax of closures needs the lowering).
* Runtime (`oxiscript-rc/tests/perf2b_oom.rs`): 600,000 dead 2-cycles in a 16 MiB simulated heap, with both candidate distributions; the optimised one trapped at iteration 244,720 before the fix.
* Runtime gates run with `--release` (the sweeps are release-only: `cfg_attr(debug_assertions, ignore)`).
* End to end (`oxiscript-lower/tests/bad_actor_8perf.rs`): `probe_perf2b_oom_grid_opt1_survives_wherever_opt0_does`, `probe_perf2b_self_cycles_at_64_pages_survive_at_both_levels` (needs both fixes), `probe_perf2b_class_graphs_agree_with_opt0`; `probe_perf_r5_relaxed_cycle_capable_pairs_are_elided` replaces the R5 probe. `r_perf_side_self_capturing_closure_cycles_defeat_oom_collection` (P-04 in `bad-actor.md`, 20,000 self-capturing closures at 16 pages) now passes and is no longer ignored in release builds: the closure cycle failure was the same allocator problem.

## Left out

* The survey's full-collection fallback (unbounded, fuel-unsafe), type-graph reachability for `dangerous` (2c), cursors (2d), inlining.
* The runtime still cannot promise survival at the memory limit in general: recovery is bounded (8,192 units per attempt) by design, and a heap that is full of live data plus fragmentation can still trap `out_of_memory` where a larger recovery would have survived. The fixes remove the two ways the *candidate distribution* decided the outcome that were found; other shapes (e.g. long live lists sharing a tail with many candidates) were not changed.
* Measurement: not run locally. Dispatch `oxiperf-ab.yml` by hand on the branch: `gh workflow run oxiperf-ab.yml --ref perf2b -f base_ref=dev` (compiler mode: A = base ref compiler and runtime, B = this branch, same default native flags, both on this branch's workload sources; the base build has its own target directory and does not use the cache, so the first run is slower; without `base_ref` the flags mode runs as before).

## What was elided: static retain/release counts (opt 1, whole module, release build)

Deterministic, from the `oxiperf` AWFY ports and three own workloads. Each cell is `retain/release`. "R5" is opt 1 with the old rule, "new" is opt 1 now; opt 0 is the unoptimised lowering.

| port | opt 0 | R5 (before) | new | removed by this stage |
|---|---:|---:|---:|---|
| awfy_cd | 604/642 | 600/622 | 402/424 | 198/198 |
| awfy_havlak | 235/249 | 223/232 | 161/170 | 62/62 |
| awfy_deltablue | 243/265 | 243/257 | 153/167 | 90/90 |
| awfy_richards | 90/119 | 86/104 | 58/76 | 28/28 |
| awfy_json | 64/63 | 42/45 | 30/33 | 12/12 |
| awfy_nbody | 10/14 | 6/10 | 5/9 | 1/1 |
| awfy_list | 12/24 | 12/24 | 7/19 | 5/5 |
| awfy_towers | 8/9 | 8/9 | 6/7 | 2/2 |
| awfy_storage | 4/7 | 4/7 | 2/5 | 2/2 |
| awfy_bounce | 2/4 | 2/4 | 2/4 | 0 |
| awfy_permute, awfy_queens, map_set, tree, sort, mandelbrot, sieve | unchanged | | | 0 |

Reading: the static gain is real on object-heavy code (CD, Havlak, DeltaBlue, Richards lose a third to a half of their pairs), small on List and Towers. List keeps most of its RC because its remaining pairs are protected by rule R2 (calls and managed stores in the window), which needs the type-graph reachability of sub-stage 2c, not R5. `run(1)` fuel per port was not recorded (the measurement belongs to the A/B run). These are static counts, not time.

## BAD ACTOR

See [bad-actor-perf2b.md](bad-actor-perf2b.md). Two corrections to the text above: the per-call fuel claim did not hold (BA-P2b-01: deferred destruction moved into a later call; fixed in the host housekeeping, and the original single-call d57 test is restored instead of the steady-state reading), and the one-directional out-of-memory rule is violated by a generated program (BA-P2b-03, open for a lead decision).
