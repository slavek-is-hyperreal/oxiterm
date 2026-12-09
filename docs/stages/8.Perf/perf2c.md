# 8.Perf.2c Type-graph reachability for `dangerous` (R2) and `acyclic`

Branch `perf2c`. Measurement on native targets is done on GitHub with `oxiperf-ab.yml`; no wall-clock benchmark numbers are claimed here.

## What changed

1. **Type-graph reachability (`oxiscript-ir/src/type_graph.rs`, `TypeGraph`).**
   Builds a deterministic directed graph over all managed types of an OxiIR `Module`:
   * Declared types (`TypeKind::Struct`, `TypeKind::Closure`, `TypeKind::Union` across all variants) have edges to all managed field/capture types.
   * Array types `[T]` (collected from declarations, globals, imports, and function signatures/locals) have an edge to their element type `T`.
   * Nullability (`Ty::Opt`) is transparent (stripped to its inner managed type).
   * Closure values (`Ty::Fn`) and unknown `Ty::Ref` names map to a conservative `TOP` node (`NodeId::TOP`) that reaches every managed type in the module, because closures may capture arbitrary types not visible in their signature.
   * Computes `reach1` (reachable in `>= 1` step) and `reach0` (reflexive-transitive, `>= 0` steps) via deterministic `Vec`/`BTreeMap` traversal and `u64` bitsets.
   * Derives per-type acyclicity: a declared type is acyclic iff it has no `#cyclic` attribute and cannot reach itself or `NodeId::TOP` in `>= 1` step (`is_acyclic_decl`); an array `[T]` is acyclic iff `[T]` cannot reach itself or `NodeId::TOP` in `>= 1` step (`is_acyclic_array`).

2. **Type-graph-aware rule R2 (`oxiscript-ir/src/opt.rs`, `Model::dangerous`, `CallGraphDrops`).**
   * Computes a transitive drop-reachability bitset per internal function (`CallGraphDrops`) across the call graph: direct drops come from `Release`, `SetField { init: false }` on managed fields, `ArraySet` on managed elements, `GlobalSet` on managed globals, and `ArrayPop` on managed arrays; `CallClosure`, `Intrinsic`, `Load`, `Store`, host imports, and unknown callees map conservatively to `TOP` (all types).
   * Functions are optimised in deterministic bottom-up post-order of the call graph (`compute_post_order`); whenever pairs are removed in a callee, its drop summary is updated so callers see the tighter summary.
   * Inside `try_pair`, `Model::dangerous(op, xty)` returns `false` when `op` is a `Release`, `SetField { init: false }`, `ArraySet`, `ArrayPush`, `GlobalSet`, `ArrayPop`, or internal `Call` whose reachable drop/target set does not contain `xty`. `ArrayPush { val, .. }` never releases an old element, but it still checks `can_reach_ty(val, xty)` because pushing a value whose type can reach the receiver array can close a reference cycle; keeping the receiver's `retain`/`release` pair when `val` is moved ensures Bacon-Rajan still receives a candidate on the cycle (`bad_actor_perf2b::probe_p2b_cycles_closed_by_moves_are_still_collected`). `SetField { init: true }` only writes into a freshly allocated object with zero incoming references and does not mark danger (direct consumption of the pair root is still guarded by R1). `CallClosure`, `Intrinsic`, `Clone`, `Load`, `Store`, host imports, and unknown callees remain unconditionally dangerous.

3. **Acyclic candidate skipping (`oxiscript-ir/src/opt.rs`, `oxiscript-wasm/src/modlayout.rs`).**
   * At `opt >= 1`, `oxiscript_ir::opt::optimize` attaches `#acyclic` to every `TypeDecl` that lacks `#acyclic`/`#cyclic` and satisfies `TypeGraph::is_acyclic_decl` (checked afterwards by `oxiscript_ir::verify` via `check_colour_hints`).
   * At `opt >= 1`, `modlayout::Layout::build_at` sets `TYPE_FLAG_ACYCLIC` (`GREEN`) on acyclic declared types (respecting `#cyclic`) and on acyclic `[T]` array descriptors (`TypeGraph::is_acyclic_array`), including `[str]` and `[Node?]` when `Node` does not point back to `[Node?]`.

4. **Pipeline helper (`oxiscript-lower/src/driver.rs`).**
   * Added `compile_source_output` returning `CompileOutput` (Wasm, IR module, and `OptStats`).

## Safety argument

* **Disjoint types and conservative unknowns.** OxiIR has no inheritance (`extends`), no interface values (`dyn`), and invariant arrays; distinct `TypeDecl`s and distinct `[T]` element types cannot alias the same heap object. Whenever static type information is open-ended (`Ty::Fn`, unknown `Ty::Ref`, `CallClosure`, host imports, `Intrinsic`, `Load`/`Store`), `TypeGraph` and `CallGraphDrops` fall back to `TOP` (reaches/drops every managed type).
* **Deferred destruction queue (`oxiscript-rc`).** By the contract of `docs/oxiscript/ir.md` section 4, a borrowed value `x` (`b < 1 && !param_borrowed`) must be kept alive at `retain %x` by a live container/owner (never solely by an already-freed object sitting on `q_head`). Any operation inside the `[retain %x, use %x]` window that could release `x`'s container or any type transitively reaching `xty` (immediately or later via `q_head` when an allocation drains it) is marked `dangerous` at the release/store/call itself (`danger_since = true` through the rest of the window). Thus an unrelated `alloc`/`release` cannot free `x` before its borrowing use.
* **`GREEN` (`TYPE_FLAG_ACYCLIC`) in Bacon-Rajan.** An object allocated `GREEN` (`TYPE_FLAG_ACYCLIC`) is never buffered in `roots` (`buffer_purple`) and never traced by `mark_gray`/`scan_black`. This is sound because `is_acyclic_decl` / `is_acyclic_array` forbids any `>= 1`-step path back to the type itself or to `NodeId::TOP` (`Ty::Fn`), matching `verify.rs::check_colour_hints`. When an acyclic (`GREEN`) wrapper points to a cyclic (`BLACK`) subgraph and is itself held by an outer cycle: `trial_inner` Pass A decrements untraced (`GREEN`) children of collected dead cycles (`rt.rs`), putting dead `GREEN` wrappers onto `q_head`; `collect_cycles_inner` drains `q_head` at the top of every iteration (`rt.rs`), decrementing and buffering any newly exposed cyclic children before checking whether `roots` is empty. Genuine leaks of `GREEN` objects remain counted in `live_objects` after `deinit`.
* **Equivalence (`ir.md` section 4).** `opt == 0` is untouched (`modlayout` also skips `TypeGraph` when `opt == 0`, keeping unoptimised goldens identical). At `opt >= 1`, `TypeGraph` is deterministic (`Vec`/`BTreeMap`, no hash-order dependence), `opt::check_module` verifies RC balance on every optimised module, and `verify_ok` verifies every `#acyclic` attribute.

## Static retain/release counts (opt 0 vs perf2b vs perf2c)

Measured on the `bench/oxiperf/suites` workloads via `oxiscript-native/tests/bad_actor_perf2c.rs::awfy_static_rc_counts_and_differential`. Each cell is `retain/release`. `perf2b` column is taken from [perf2b.md](perf2b.md) ("unchanged" there means unchanged relative to slice 1).

| port | opt 0 | perf2b (before) | perf2c (after) | removed by 2c | wasmi `run(n)` fuel (opt 0 -> opt 1) | candidates (opt 0 -> opt 1) |
|---|---:|---:|---:|---|---|---|
| awfy_cd | 604/642 | 402/424 | 320/342 | 82/82 | 28,273,274 -> 18,043,820 | 0 -> 0 |
| awfy_havlak | 235/249 | 161/170 | 109/118 | 52/52 | (not run; 11.9 G baseline) | |
| awfy_deltablue | 243/265 | 153/167 | 112/126 | 41/41 | 1,257,544 -> 872,213 | 263 -> 166 |
| awfy_richards | 90/119 | 58/76 | 57/75 | 1/1 | 205,374,063 -> 117,839,884 | 28 -> 22 |
| awfy_json | 64/63 | 30/33 | 19/22 | 11/11 | 36,669,758 -> 22,347,791 | 0 -> 0 |
| awfy_nbody | 10/14 | 5/9 | 4/8 | 1/1 | 34,115 -> 29,420 | 1 -> 0 |
| awfy_list | 12/24 | 7/19 | 7/19 | 0 | 49,485,060 -> 20,096,967 | 93 -> 93 |
| awfy_towers | 8/9 | 6/7 | 4/5 | 2/2 | 34,814,993 -> 20,470,699 | 45 -> 42 |
| awfy_storage | 4/7 | 2/5 | 2/5 | 0 | 56,660,015 -> 50,838,933 | 0 -> 0 |
| awfy_bounce | 2/4 | 2/4 | 2/4 | 0 | 4,708,009 -> 4,129,467 | 3 -> 0 |
| awfy_permute | 3/4 | (unchanged from slice 1) | 0/1 | 0 | 11,326,428 -> 4,174,808 | 0 -> 0 |
| awfy_queens | 8/9 | (unchanged from slice 1) | 0/1 | 0 | 8,178,267 -> 4,439,993 | 0 -> 0 |
| awfy_mandelbrot | 0/0 | (unchanged from slice 1) | 0/0 | 0 | 19,614,493 -> 17,746,215 | 0 -> 0 |
| awfy_sieve | 0/1 | (unchanged from slice 1) | 0/1 | 0 | 15,336,886 -> 12,464,727 | 0 -> 0 |
| map_set | 24/28 | (unchanged from slice 1) | 0/4 | 0 | 1,376,017 -> 989,993 | 0 -> 0 |
| tree | 4/9 | (unchanged from slice 1) | 4/5 | 0 | 1,272,434 -> 1,170,528 | 808 -> 808 |
| sort | 0/2 | (unchanged from slice 1) | 0/2 | 0 | 1,248,991 -> 1,081,374 | 0 -> 0 |

Reading: `awfy_towers` loses the two protective `piles` retains around `array.set` in `pushDisk`/`popDiskFrom`; `awfy_cd`, `awfy_havlak`, `awfy_deltablue`, and `awfy_json` drop 11 to 82 additional pairs each because calls and stores on disjoint types no longer block borrow elision. `awfy_list`'s remaining `7/19` pairs are loop-carried variables in `isShorterThan` (owned by sub-stage `8.Perf.2d` cursors).

## Tests

* `oxiscript/oxiscript-ir/tests/perf2c_type_graph.rs` (10 unit tests): cycles through fields, array elements (`N -> [N] -> N`, `N -> [M] -> M -> N`, nested `[[N]]`), union variants, closures, optionals, monomorphised generics, conservative unknown/interface types, `#cyclic` preservation, positive R2 elisions (including Towers `pop`, disjoint `SetField`/`GlobalSet`/`ArrayPop`/multi-hop `Call`, acyclic `ArrayPush`, and bottom-up post-order callee refinement), and negative tests (alias drops via wrapper, `ArrCyc`, cyclic `ArrayPush`, `CallClosure`, host import, closure field).
* `oxiscript/oxiscript-wasm/tests/perf2c_acyclic.rs` (2 tests): verifies `TYPE_FLAG_ACYCLIC` emission for acyclic records, closures, and `[str]`/`[Node?]` arrays at `opt 1`, and runtime candidate-skipping (`STAT_CANDIDATES == 0`) alongside mixed acyclic-wrapper/cyclic-target collection (`live == 0`).
* `oxiscript/oxiscript-native/tests/bad_actor_perf2c.rs` (4 tests): static counts + opt 0 vs opt 1 differential across the 17 workloads above, acyclic candidate skipping on `.oxs` classes/generics/unions/arrays, multi-class + interface-bound + closure differential, and 200 seeded generated multi-class-graph differential programs.
* `oxiscript/oxiscript-lower/tests/bad_actor_perf2c.rs` (4 tests): Linked + LinkedDebug (`stale_object`) differential checks for disjoint Towers-like stores, aliasing wrapper/closure negatives, cycles closed by moves through arrays/fields (`probe_p2c_cycles_closed_by_moves_are_still_collected`), and all cycle-closing mechanisms (mutual array push, `ArraySet` optional, closure push/field, union array, generic box array).
* `oxiscript/oxiscript-lower/tests/perf_8perf.rs`: adjusted `pass_removes_class_borrow_pair_without_barrier_and_keeps_it_across_a_call` so `@touch` can actually drop `N` (`setfield N.next %n, %nl`) because an empty callee is no longer a barrier in 8.Perf.2c, and added `pass_removes_class_borrow_pair_across_non_dropping_call` to cover the new non-dropping-call elision behaviour.

## Left out / next steps

* `8.Perf.2d` (cursors / borrowed block parameters) for `awfy_list`'s `isShorterThan` walk loop.
* `8.Perf.2e` (small-function IR inliner) for `awfy_havlak` / `awfy_richards` / `awfy_deltablue`.
* GitHub `oxiperf-ab.yml` wall-clock measurement.

## After the BAD ACTOR round

See [bad-actor-perf2c.md](bad-actor-perf2c.md). Three P3 fixes: drop summaries are refreshed per strongly connected component of the call graph instead of a whole-module fixpoint after every changed function, and the optimiser no longer builds a callee map per function (compile time was quadratic in the number of functions); `TypeGraph` falls back to a conservative two-node graph past 8,192 nodes; a pointer-free type is green whatever its `#cyclic`/`#acyclic` hints (opt 0 colours are exactly the pre-2c ones). The static counts in the table above are unchanged.

## A/B measurement (GitHub, one runner)

Workflow `oxiperf-ab.yml` with `base_ref` (run 48180338486): A = `dev` with 8.Perf.2b, B = this stage before the BAD ACTOR fixes (the fixes change compile time and opt-0 colours only; static RC counts are identical), native `oxiscript-w2c2`, three alternating rounds, per-call steady-state medians, ratio B/A:

| workload | B/A |
|---|---|
| awfy_towers | 0.750 |
| awfy_cd | 0.842 |
| awfy_havlak | 0.855 |
| awfy_deltablue | 0.938 |
| awfy_richards | 0.974 |
| the other 22 | 0.968 - 1.007 |
| geometric mean (27) | **0.972** |

`awfy_list` is unchanged (1.002): its walk loop waits for 8.Perf.2d (cursors). Program checksums are identical on both sides.
