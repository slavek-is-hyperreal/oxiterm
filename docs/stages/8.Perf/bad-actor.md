# BAD ACTOR 8.Perf, slice 1

Reviewer: Claude Opus (BAD ACTOR). Target: branch `worktree-agent-a2f00f2641692125e` at 4ff4e48 (7519f82 + 4ff4e48): retain/release pair elision on OxiIR (`oxiscript-ir/src/opt.rs`), the exact-size array literal rewrite, the code generator's local peephole (`oxiscript-wasm/src/peephole.rs`) and the `lw.itoa` -> `oxi_str_from_i64` swap, all at `opt_level` 1. I wrote tests and this report only; no product code was changed.

Harness: `oxiscript-lower/tests/bad_actor_8perf.rs`. Every `probe_perf_*` program compiles the same source at opt 0 and opt 1 and runs it in Linked **and** LinkedDebug (`stale_object` trap 65, 0xDD poisoning); logs, results of every export over several seeds, trap kinds and the live-object count after deinit must be identical, and no run may hit `stale_object`. The probes print the static retain/release counts, so each one is known to actually lose pairs at opt 1 (for example 45/46 -> 25/26 in the collections probe, 8/10 -> 3/7 in the borrowed-parameter probe).

Convention: `r_perf_*` = finding (fails today), `probe_perf_*` = attack that held. Heavy tests are `#[cfg_attr(debug_assertions, ignore)]` and run in `--release`.

```
export TMPDIR=$SCRATCH/ba-perf CARGO_BUILD_JOBS=3
cargo test --release --offline -p oxiscript-lower --test bad_actor_8perf -- --test-threads=4
cargo test --release --offline -p oxiscript-lower --test bad_actor_8perf -- --ignored r_perf_side   # P-04, pre-existing
OXI_OPT=1 OXI_FUZZ_N=20000 cargo test --release --offline -p oxiscript-wasm --test diff -- --nocapture   # peephole vs the IR interpreter
```

## Verdict

**No source-reachable miscompilation found.** No use-after-free, no leak difference, no cycle-collector difference, no peephole miscompilation and no wrong decimal text in about 2,000 generated programs, 20,000 random IR modules (480,000 calls), 14 targeted probe programs and every integer type's edge values. There are two LOW findings and one latent soundness hole in the pass (P-02). Opt 1 **can become the default** once P-02 is closed: it is a one-line change to R2 and it should come first, because the pass's soundness must not depend on how the lowering happens to place blocks. P-01 must be written into the "only allowed difference" rule.

## Findings

### P-02 LOW (latent soundness hole): `array.pop` aliases are invisible to R2, so the pass deletes a protecting pair and creates a use-after-free

**Where:** `opt.rs` `Model::dangerous` / `try_pair` (R2).

**What happens:** `array.pop` moves the array's reference out as a **new root**. An element borrowed earlier with `array.get` and the popped value are then the same object under two roots. R2 does not count `array.pop` as a dropping operation, and the `release` of a popped string does not count either (it is a leaf type). So in

```
%e: str = array.get %arr, %z
retain %e
%p: str = array.pop %arr
release %p          ; frees the string: the array no longer holds it
%len: i32 = str.len %e
release %e
```

the model accepts the function (no count goes negative, nothing leaks), and the pass deletes `retain %e`/`release %e`. At opt 1 the `str.len` reads freed memory: the result is `-572662307` = `0xDDDDDDDD`, the debug runtime's poison. Opt 0 gives 4.

The debug runtime does **not** trap with `stale_object` here, because `str.len` is an inline load with no liveness check. So "no stale_object in LinkedDebug" alone does not prove there is no use-after-free. Only result comparison catches it.

**Why it is LOW today:** the lowering never puts `array.pop` in the same block as such a pair. `a.pop()` is lowered with a length test and a join, and pair elision works inside one block only. `probe_perf_pop_alias_and_reassigned_owner` (source level) holds. Slice 2 plans cross-block elision, and that would make this reachable from source.

**Fix:** in `dangerous`, return true for `Op::ArrayPop` whose array is managed with a managed element type. Or, more generally, treat as dangerous any `release` of a value whose type equals (or may alias) the protected root's type. Then add the test as a pass unit test.

**Test (fails):** `r_perf_ir_pop_alias_use_after_free`.

### P-01 LOW: the exact-size array literal costs more fuel than opt 0 on the first call of an instance

**What happens:** `const a: i32[] = [n, 1]` becomes `array.new 2`. That is a data-block size class that opt 0 never uses, because its first push allocates the growth capacity. The runtime therefore sets up an extra slab on the first call. Measured fuel:

| first call | opt 0 | opt 1 |
|---|---|---|
| `[n]` | 13,157 | 17,546 |
| `[n, 1]` + 20 pushes | 20,905 | 30,565 |
| `[n]` + `[n,n,n,n,n]` | 17,336 | 18,326 |

Every later call is cheaper at opt 1: 716 vs 917, 2,805 vs 2,902, and 792k vs 1,030k for 1,000 literals plus pushes. So the extra cost is a one-time cost per size class and instance.

**Consequence:** this breaks the stated rule that opt 1 only ever finishes where opt 0 ran out of fuel. With `fuel_per_call` set between the two numbers, opt 0 returns `22` and opt 1 traps OutOfFuel. The extra cost is bounded (a few thousand fuel per size class), so only a call that sits right at the limit is affected.

**Fix (pick one):** round the literal's allocation up to the growth path's first capacity (keeps the single allocation, matches opt 0's size classes). Or document the difference as "first call of an instance may cost up to N more fuel" and widen the differential harness accordingly.

**Test (fails):** `r_perf_array_literal_first_call_costs_more_fuel`.

### P-03 INFO: opt 1 can survive out-of-memory where opt 0 traps

`mixed-acyclic` (a scalar struct copy, an `[i, 1, 2]` literal and a self-cycle per iteration; 300k iterations, 32 pages): opt 0 traps out_of_memory and opt 1 finishes. The likely cause is the exact-size literals (smaller blocks), together with the known weakness of the bounded OOM collection (risk 1 / 8.M-link). This is in opt 1's favour, but it is a second resource-limit difference next to fuel. A harness that compares outcomes must allow "opt 0 OOM, opt 1 succeeded", as `cycle_diff` does. The reverse never happened.

### P-04 INFO (pre-existing, not 8.Perf): self-capturing closure cycles fail the in-call OOM collection on a small heap

`class P { f: (() => i32) | null ... }`, with `a.f = () => a.pad` repeated 20,000 times at 16 pages, traps out_of_memory at **both** opt levels. Plain self-cycles of the same class survive at the same size. 5,000 at 16 pages, 20,000 at 64 pages and 200,000 at 64 pages all succeed, and deinit reclaims everything. So the collector does find these cycles, but the bounded OOM recovery fails on a small, fragmented heap. This is the same family as 8.M-link BL2-02 and risk 1 of the implementation notes, and is for 8.M.

Ignored test: `r_perf_side_self_capturing_closure_cycles_defeat_oom_collection`. Fixed in 8.Perf.2b ([perf2b.md](perf2b.md)): the cause was the slab allocator failing to find an aligned slab among free chunks; the test passes now.

## What held

1. **Use-after-free through wrong elision:**
   - Covered shapes:
     - borrowed field strings after a store through a second name (`probe_perf_borrowed_field_string_after_store_through_alias`);
     - array elements (string and `i32[][]`) after aliasing `a[i] =`/`pop` (`..._array_element_after_aliasing_set`);
     - a global string and array replaced by a callee (`..._global_string_replaced_by_callee`);
     - a closure that mutates the captured object (`..._closure_capture_mutated_by_the_closure`);
     - copy-on-write with `mutating` receivers, struct copies, struct-in-array mutation and nested struct with string (`..._copy_on_write_with_mutating_receiver`);
     - re-entrant `forEach` mutating the map, plus `remove`/`set` (`..._collections_reentrant_callbacks`);
     - a class key whose `hash`/`equals` mutate a shared string array (`..._custom_hash_eq_reentrant`);
     - `?` early returns and an out-of-bounds trap mid-window (`..._try_early_return_and_trap_mid_window`);
     - union switch in a loop with `continue`/`break` and a string rebuilt in `if`/`else if` chains (`..._switch_loop_shapes`);
     - owner set to `null`, struct reassigned and `pop` aliasing at source level (`..._pop_alias_and_reassigned_owner`);
     - borrowed parameters whose container the callee overwrites, through two call levels (`..._strings_through_borrowed_params_and_container_mutation`).
   - All are identical in Linked and LinkedDebug, with equal live counts.
   - Reading the code: R5 limits elision to strings, scalar arrays and scalar-only records. Those are exactly the types the code generator gives `TYPE_FLAG_ACYCLIC` (`modlayout.rs`: `acyclic = #acyclic || ptr_slots.is_empty()`), so their releases can only free the object itself. The only non-dangerous way for the last holder to let go inside one block is `array.pop` (P-02).
   - `select` cannot alias managed values: the verifier allows scalar `select` only.
2. **R5 / cycle collector:**
   - Self-cycles, 2-cycles, 5-rings, self-capturing closures, strings on cyclic objects, mixed acyclic+cyclic work and a long kept list were run at 20k/16, 100k/24 and 300k/32 pages (`probe_perf_cycle_shapes_at_the_memory_limit`).
   - Opt 1 never trapped where opt 0 survived. The one difference goes the other way (P-03).
   - Every retain/release of a cycle-capable class survives the pass (`probe_perf_r5_keeps_every_cycle_capable_pair`).
   - `FLAG_ACYCLIC` is set for scalar-only structs (code review above), and `opt::acyclic` is the same predicate, except that it ignores `#acyclic`, which is conservative.
   - Unions and closures without managed fields are green at run time but R5 keeps their pairs. That is a missed optimisation, not a bug.
3. **Peephole:**
   - `oxiscript-wasm` `diff` at `OXI_OPT=1`: 20,000 random IR modules, 480,000 calls (234,182 trapping) agree with the reference interpreter, including trap kinds. This run was listed as "not run" in the implementation notes.
   - A new source-level generator (`probe_perf_generated_programs_short`/`_long`, 2,060 programs) produces locals written in several branches, `for` loops with `break`/`continue`, `switch` with default, early `return` and ternaries (block results). It also mixes in strings, struct copies and class field rewrites. Opt 0 and opt 1 agree on all of them, and every tenth program is also run under the debug runtime.
   - Reading the code: rules A and D require a single write. Codegen temps (`temp32`/`temp64`) and block parameters are written more than once, so they are excluded. Rule B/C only joins adjacent `set x; get x`. I found no codegen pattern that sets a local once and reads its zero default on another path.
4. **itoa swap:**
   - Covered: all 8 integer types, through template literals and `toString()` and mixed concatenation, over 0, ±1, every power of ten ±1, every power of two (and its negation and complement), type min/max and their neighbours, `i64::MIN`, and 20,000 random values. The guest's FNV hash of the text is compared with Rust's `to_string` (`probe_perf_itoa_edges_every_integer_type`, `..._random_every_integer_type`).
   - Results are identical at opt 0 and opt 1, with no leaks.
   - Results and trap kinds are the same at the memory limit and under the debug runtime (`probe_perf_itoa_debug_runtime_and_oom`).
   - The swap is much cheaper: 1,532 -> 465 fuel for a small number.
5. **Array-literal rewrite:**
   - Literals of `i32`, `u8`, `bool`, `f64` (including `-0.0`), `i64` and 65 elements; nested literals (outer not rewritten); literals of variables; literals followed by pushes past the exact capacity; `pop`; index assignment; and out-of-bounds reads all behave the same (`probe_perf_array_literal_semantics`).
   - Side-effecting elements (`[tick(1), tick(2), ...]`) keep their order. The rewrite does not apply there, because calls break the pattern.
   - At the memory limit both levels trap the same way (`probe_perf_array_literal_at_the_memory_limit`).
6. **Fuel:**
   - In steady state, opt 1 never costs more than opt 0 (`probe_perf_opt1_never_costs_more_fuel`, every call after the first). The exception is the first call (P-01).
   - Under a 3M fuel limit, results before opt 0 runs out are identical and logs are equal (`probe_perf_fuel_exhaustion_is_the_only_difference`).

## Recommendation

Opt 1 can become the default after:

1. P-02 is fixed in R2 (`array.pop` is dangerous) with its unit test. This is required before any cross-block elision (slice 2).
2. P-01 is either fixed (round the literal's allocation up to the growth path's first capacity) or written into the equivalence rule. The rule should then also cover P-03 (opt 1 may survive OOM where opt 0 traps).
3. The fuel tables in `std.md` are regenerated at opt 1, as the implementation notes already plan.

The two missed fuel gates (`struct in array` 1.91x, 30k sort) are performance questions, not safety ones. They do not block the default.
