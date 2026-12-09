# BAD ACTOR 8.Perf.2c: type-graph reachability (R2 relaxed, acyclic types green)

Reviewer: Claude Opus (BAD ACTOR). Target: branch `gemini-perf2c` ([perf2c.md](perf2c.md)), implemented by Gemini: `oxiscript-ir/src/type_graph.rs` (`TypeGraph`), `opt.rs` (`CallGraphDrops`, `Model::dangerous`, `#acyclic` marking), `oxiscript-wasm/src/modlayout.rs` (`TYPE_FLAG_ACYCLIC` from the graph at opt 1). This round adds tests, three fixes and this report (branch `ba-perf2c`).

Harness: `oxiscript-lower/tests/bad_actor_perf2c.rs` (below the line `BAD ACTOR round`), `oxiscript-ir/tests/perf2c_type_graph.rs` (`probe_p2c_01_*`), `oxiscript-wasm/tests/perf2c_acyclic.rs` (`r_p2c_02_*`). Convention as in [bad-actor.md](bad-actor.md): `r_p2c_*` = finding (the reproducer; passes once fixed), `probe_p2c_*` = attack that held, `measure_p2c_*` = ignored measurement.

```
cargo test --release -p oxiscript-lower --test bad_actor_perf2c
OXI_BA_GEN=3000 cargo test --release -p oxiscript-lower --test bad_actor_perf2c probe_p2c_generated_multi_type_graphs -- --exact --nocapture
cargo test --release -p oxiscript-lower --test bad_actor_perf2c measure_p2c -- --ignored --nocapture --test-threads=1
cargo test --release -p oxiscript-ir --test perf2c_type_graph
cargo test --release -p oxiscript-wasm --test perf2c_acyclic
```

## Verdict

**No use-after-free, no double free, no leak and no lost cycle candidate found.** The relaxed R2 rule and the green (acyclic) colouring held against 8,800 generated multi-type programs (Linked and LinkedDebug with stale-object detection, opt 0 against opt 1: results, traps, live objects after `collect_cycles` and after deinit), the targeted shapes below and the existing 8.L/8.Perf/8.Perf.2b harnesses. Three findings, all P3 and all fixed: compile time quadratic in the number of functions at opt 1 (with an unbounded type-graph size), the opt 0 colour of `#cyclic` pointer-free types, and a coverage gap: no source-level test had a green type with pointers holding a cycle.

| ID | Severity | What | Status |
|---|---|---|---|
| BA-P2c-01 | P3 | Opt 1 compile time quadratic in the number of functions (per-function callee map, whole-module summary fixpoint after every changed function); type-graph memory quadratic in the number of types, unbounded | Fixed (`opt.rs`: shared index, per-component refresh; `type_graph.rs`: conservative graph past 8,192 nodes) |
| BA-P2c-02 | P3 | Opt 0 changed: a pointer-free type with `#cyclic` lost its green flag (the doc says opt 0 is untouched) | Fixed (`modlayout.rs`: pointer-free is green whatever the hints, as before) |
| BA-P2c-03 | P3 | Coverage: every source-level 2c test type that held a cycle also reached a closure field, so it was never green; the new runtime path "green object with pointer slots holding a cycle" was only tested on hand-written IR | Fixed (new generator types `G`, `G2`, `Box<K>`, `D`; colour probe) |

## What was attacked, and why it held

**R2 (use-after-free through a relaxed borrow).** The relaxation is sound if every heap reference to an object of type `X` sits in a slot whose static type reaches `X` in the graph. Checked:

* The verifier makes `setfield`/`array.set`/`array.push` value types *equal* to the field/element type (`verify.rs`), so `dangerous` testing the value type is testing the slot type; `globalset` uses the global's type.
* Every `Op` that drops a reference is covered: `release`, `setfield` (not `.init`), `array.set`, `globalset`, calls (summary), `call_closure`/`intrinsic`/`load`/`store`/host imports (`TOP`). `array.pop` moves; `clone` retains (still treated as dangerous). Allocation drains only objects that are already dead; a borrowed value is kept alive by a live owner (ir.md section 4), and every drop of that owner is a release of a type that reaches `X`.
* Closures: any `fn` value is `TOP`, any type with a closure field reaches `TOP`. A closure that clears the field holding itself while it runs (`closure_drops_itself`), captures that are the only owner (`k{c}` cases), and calls through a closure (`viaF`) agree at both levels.
* Interfaces are monomorphised bounds (no interface values); generics are distinct declarations per instance (`Box<C>`, `Box<K>`, `Box<L>`).
* Call summaries: post-order, recursion (`rec`, mutual recursion in `probe_p2c_01_recursive_component_summaries_stay_exact`), drops through globals (`dropGW`, `dropGL`, `dropGC`, `dropGP`, `clearGLs`), through `pop` (`popLs`, `popWs`, `popGs`), stores in callees (`setWL`, `setPW`, `setGC`, `clearCs`), and non-dropping callees (`noDrop`, `deep`). Summaries only shrink when a pair is removed, and a removed pair's release can only have been the freeing point if something in its window dropped the other references, which stays in the summary.
* std/collections: `Map<string, C>` whose values hold the map, borrows across `set` (overwrite), `remove`, `clear` (`map_holding_its_owner`).

**Lost cycle candidates (the push class).** A garbage cycle needs every outside reference gone. An outside reference goes either by a `release` (a candidate on the cycle) or by a *move* into the cycle (`setfield`/`array.set`/`array.push`/closure capture then store). The last move has a receiver on the cycle; the receiver is either an owned local (released or moved later), a parameter (held by the caller, so not garbage) or a borrowed temporary, whose pair is kept because the moved value's type reaches the receiver's type (`dangerous` on `setfield`/`array.set`/`array.push`). Through a call this cannot happen at all: callees get borrowed references (the only `own` parameter the lowering emits is a `mutating` struct `this`, which is returned), so the caller still releases its own reference later. That is why `CallGraphDrops` not counting `array.push` is not a hole (`probe_p2c_cycle_closed_by_push_in_a_callee`, `mutating_struct_pushes_this`).

**Green colouring.** A type is green only if it cannot reach itself or `TOP`. The runtime frees a green object by walking its pointer map like any other (`drain`, `release_record_children`), and a child decremented to non-zero is buffered purple unless it is itself green (`dec`), so a cycle hanging off a green holder becomes a candidate when the holder dies. Exercised by BA-P2c-03's types: `G { c: K?, cs: K[] }` and `Box<K>` holding `K` cycles, dropped by overwrite, `pop`, `= []`, through globals, through a closure capture, and as a child of a dead outer cycle `D <-> D` (collected in a second round of `collect_cycles_inner` after the queue drain). `green_box_sole_holder_of_cycle` covers the same with a box reached only through a global and a `[Box<C>]`.

**Determinism.** The graph and summaries iterate `Vec`/`BTreeMap` in index order; components come from an index-ordered Tarjan. Fuel per call is identical on the device, web and server targets for 24 generated programs at both levels, and the first call at opt 1 never costs more than at opt 0 (`probe_p2c_fuel_same_on_every_target_and_first_call_not_dearer`).

## Findings

### BA-P2c-01 P3 (fixed): compile time quadratic in the number of functions; type graph unbounded

`measure_p2c_compile_time_chain`: a chain of `n` functions, each with a removable pair and a call to the previous one (release build, wall clock on the reviewer's machine, noisy):

| n | source | opt 0 | opt 1 before | opt 1 after |
|---:|---:|---:|---:|---:|
| 1,000 | 101 KB | 0.12 s | 0.20 s | 0.13 s |
| 2,000 | 204 KB | 0.24 s | 0.50 s | 0.26 s |
| 4,000 | 410 KB | 0.55 s | 1.47 s | 0.59 s |

The reproducer is the measurement itself (`measure_p2c_compile_time_chain`, ignored, the table above). The two IR tests named after this finding pin the fix, they do not reproduce it: the recursion test passes on Gemini's code as well (the rewrite keeps its precision) and the huge-module test uses API added by the fix.

Two causes. `Model::new` built a name map of *all* functions for every function (8.Perf slice 1, now called once per function in post-order), and `CallGraphDrops::update_func` re-ran the whole-module drop-summary fixpoint after every function that lost a pair. Fixes in `opt.rs`: the optimiser's `Model` looks callees up in the summary's shared index (`Model::callee`); summaries are refreshed per strongly connected component (`compute_sccs`, `refresh_scc`, `before_func`): the first member of a component recomputes the component's least fixpoint against its callees (already final, post-order), and so does every member that loses a pair. This gives exactly the summaries of the whole-module fixpoint for components of at most 64 functions (`SCC_REFRESH_MAX`); a larger recursive component keeps its initial (unoptimised, conservative) summary. `probe_p2c_01_recursive_component_summaries_stay_exact` checks both directions on a mutually recursive pair.

The reach sets are two `N x N` bit matrices (`N` = declared types + array types + 2), built once in the optimiser and once in `modlayout`. The backend's own limits stop a module at roughly 10,000 declarations (`OXS-E0603`: too many functions, or the layout traversal budget), so the worst case was about 25 MB per build; `measure_p2c_compile_many_types` with 8,000 classes: opt 0 3.4 s / 103 MiB peak, opt 1 6.7 s / 130 MiB. Not exploitable today, but nothing in the graph itself bounded it. `TypeGraph::build` now falls back to a conservative two-node graph (every managed type but `str` is `TOP`, nothing with pointers is green) past `MAX_GRAPH_NODES` (8,192) or when the per-function summary table would exceed `MAX_SUMMARY_WORDS` (2^21 words); `probe_p2c_01_huge_module_uses_the_conservative_graph`.

### BA-P2c-02 P3 (fixed): opt 0 colours changed for `#cyclic` pointer-free types

`modlayout` computed `acyc_attr || (!cyc_attr && (no pointer slots || graph))`, so at opt 0 too a pointer-free type marked `#cyclic` became black (it was green before 8.Perf.2c). Only hand-written IR can carry `#cyclic` (the lowering never emits it), and a pointer-free object cannot be on a cycle, so the effect is extra candidate work, but perf2c.md and ir.md promise an unchanged opt 0. Now `acyc_attr || no pointer slots || graph` (the graph already refuses `#cyclic` types). `r_p2c_02_opt0_colours_are_unchanged` fails on Gemini's `modlayout.rs` (`Manual #cyclic (pointer-free)`: flags 0) and passes with the fix; the opt 1 assertion for `Manual #cyclic` in `modlayout_sets_acyclic_flag_...` changed accordingly.

### BA-P2c-03 P3 (fixed): green types with pointers holding cycles were not tested from source

Before 8.Perf.2c, green meant "no pointer slots" in practice. 8.Perf.2c makes wrappers green, so the runtime now frees green objects with children and must buffer their cyclic children. The stage's source-level cycle tests all used types with a closure field (`f`, `cb`, `cbs`); a type reaching a closure field reaches `TOP` and is never green, so none of their holders was green (the generator's own first version had the same blind spot: `G { c: C }` with `C.f` stayed black; `probe_p2c_generator_colours` caught it). Fixed by the generator types `K` (cyclic, closure-free), `G`, `G2`, `Box<K>` (green, holding `K`) and `D` (cyclic outer holder), and the colour probe that pins which generator types are green. No runtime defect was found.

## Measurements of the generator

`probe_p2c_generated_multi_type_graphs`, 69 statement kinds over 11 types (`L W P C G G2 D K Box<C> Box<L> Box<K>`, union `U`), 4 calls per program (`f(0) f(1) f(3) f(17)`), Linked and LinkedDebug: 3,300 programs of the final version (seeds 0..300 and 10000..13000), 0 rejected, 0 differences; 5,500 more with the earlier versions (without `K`, with `G` holding `C`), 1 rejected (a local name clash, fixed), 0 differences.

Does the generator hit the relaxation at all? `measure_p2c_generator_elisions_due_to_the_graph` optimises each program's opt 0 module twice, once as is and once padded with 8,200 pointer-free types, which forces the conservative graph (every managed type but `str` reaches everything, roughly the pre-2c strictness). Over 200 programs: 111 have retain/release pairs in the generated body that only the type graph removes (157 pairs, of 1,056 removed in the bodies), and the shared helpers lose one more pair per program. So the differential runs do execute borrows across disjoint-type drops, not only the pairs the old rule already removed.

## Residual risks

* **Precision, not safety:** any type that can reach a closure field anywhere is never green and every release of it is dangerous for every borrow (`TOP`). Programs with callbacks in their object graph get little from 2c.
* Recursive components of more than 64 functions keep their unoptimised summaries (more pairs kept than the exact fixpoint would allow), as do modules past the graph budget.
* The soundness argument rests on the verifier's exact typing of stores and on there being no interface values, `extends` or raw-memory stores of managed references outside `#raw_memory` modules. A future IR change that adds subtyping, covariant arrays or interface objects must revisit `TypeGraph` (an edge per possible runtime type of a slot) and `Model::dangerous`.
* The cycle-candidate argument relies on the lowering never moving a reference into a callee except a `mutating` struct `this` that comes back as a result. A future `own` parameter inference (or the 8.Perf.2e inliner) must count `array.push`/`setfield` of a value that reaches the receiver as cycle-closing in the call summaries.
