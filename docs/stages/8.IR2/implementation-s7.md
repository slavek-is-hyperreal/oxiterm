# 8.IR2 slice S7 "Bounds facts": what was done

Stage [8.IR2](spec.md), slice S7 (D-65), on top of S6 (branch `ir2-s7`). Two agents worked on it: the first wrote the verifier rules, the producer and the backend paths and ran out of context; the second fixed the producer, wrote the tests and ran the gate. All numbers below are from the final tree unless a line says otherwise.

## 0. Read this first

* **`OXI_FACTS=nonnull` is not "the S5 behaviour" any more.** It switches off the bounds producer only (`FactOptions::NONNULL_ONLY`). The widened F-2 (a branch on `not(is_null x)`, the lead decision of S5) is part of every arm, so `unopt_nonnull` is 437 in both arms (S5: 238). The before/after of section 4 therefore isolates the bounds and overflow facts; the gain of the `!== null` widening shows only against the S5 tree.
* **The yield on the corpus is small and the reason is the spec, not a bug.** Only a loop whose bound is `a.length` of the very array it indexes (for/for-of/`range(0, a.length)`) is justified (J3 b needs a length snapshot of the array); loops bounded by a parameter or a constant (`matmul`, `sieve`, `queens`, `permute`) have no candidate: that is versioning/hoisting, which belongs to 8.Direct (spec 6.5). Section 3 gives the counts and the classification.
* One existing test was changed (section 6) and one assertion style of mine is explained there (trap records carry the fuel used so far).

## 1. What exists

| Item | Where |
|---|---|
| J3 rules: `InBounds` from `lt(n)` + `ge(0)` where `n` is `array.len`/`str.len` of the same array (through `refine` roots) or `le(m)` of one; `ge(0)` from an unsigned type, a weaker bound, or after a trap-mode `x + 0|1` when `x` carries `lt(_)` and `ge(0)`; transitivity through constants only | `oxiscript-ir/src/verify.rs` (`check_refine`, `snapshot_of`) |
| F-6: length snapshot staleness at the refine, at carry-over and at **every use** (`array.get/set`, `str.byte`, `assert.fact`): inside one block the instructions between; else the innermost natural loop containing definition and use; else the whole function | `verify.rs`, resize summaries in `oxiscript-ir/src/bounds.rs` (`module_resz`: transitive over calls, import/closure/intrinsic/load/store resize every array, `await` too) |
| F-9: a trap-mode `add x, 0|1` cannot overflow when `x` carries `lt(n)` (`n` a value of the type, or a constant not above the type's maximum), shared by the verifier and the backend (`no_overflow_add`) | `bounds.rs` |
| F-2 widened by one `not` over `is_null` with the edges swapped (a double `not`, a `not` over another value, a `not` over a `cmp` give no guard) | `verify.rs` (`edge_guard`) |
| backend-only ops `ArrayGetNb`, `ArraySetNb`, `StrByteNb` (no text syntax, the verifier rejects them: F-7) | `oxiscript-ir/src/ops.rs`, `oxiscript-wasm/src/func.rs` |
| erasure: bounds test dropped when the index operand's type carries `InBounds` of the same array (through roots); overflow test dropped by F-9; `assert.fact` of `InBounds` checks `0 <= x < len` (trap `assert`); `erasure_counts(&Module)` for the PG-9 report | `oxiscript-wasm/src/erase.rs`, `func.rs` |
| producer: for the block after `lt idx n` (`n = array.len a`, `idx` a block parameter of type `i32`) with an access `a[idx]` it dominates: `refine idx {lt(n), ge(0), inbounds(a)}`, the accesses and branch arguments use it, an increment `idx + 0|1` (in a continue block or in the body) is refined `ge(0)`, the join parameters take the facts (J1b). **Every candidate is verified alone (`verify_func`); a refused one is rolled back and counted** (`bounds_rolled_back`), so a producer bug is a number, never a broken build. A cheap pre-test (`counter_starts_nonneg`) skips loops whose counter starts at a parameter or steps by an unknown amount | `oxiscript-ir/src/facts.rs` |
| check mode (`OXI_FACTS=check`): `assert.fact` after every refine and at every use of an `inbounds` fact; the module attribute `#check_facts` is set for the duration of the producer so the candidates verify | `facts.rs` |

## 2. Gate: behaviour differential

@@GATE@@

## 3. Run-time effect: checks removed (PG-9)

@@PG9@@

## 4. OxiPerf-style before/after (indicative)

@@PERF@@

## 5. PG-8 compile time

@@PG8@@

## 6. Tests, deviations, test changes

@@TESTS@@

## 7. For the BAD ACTOR round: the riskiest spots of S1-S7

* **`bounds.rs::no_overflow_add_ty` (S7, F-9)**: the backend reads only the operand's type. It trusts that `lt(%n)` has an `n` of the same width (checked by V-TYPE of the fact operand; a test pins it) and, since a review in this slice, that a constant bound is not above the type maximum (an `i8` 127 with `lt(1000)` keeps its test: `a_bound_above_the_type_maximum_does_not_remove_the_overflow_test`). Any other fact that implies `x < MAX` must go through the same predicate.
* **F-6 staleness (S7)**: the resize summary is keyed by the erased element type (arrays of different element types never alias) and is conservative for calls (a callee that pushes anywhere kills the facts of the loops that call it). Try: an array reached through a struct field that is pushed to by a callee, a closure that captures and pushes, a second reference to the same array under another type name (erased types must agree), `await` inside the loop.
* **Snapshots through `refine` roots (S7)**: `array.len` of a refined alias of the array counts as the same array; the root map follows `refine` only. A `refine` of `unopt` results or of block parameters is not followed.
* **The producer's loop shapes (S7)**: the in-body increment rewrite (`add idx, 0|1` operand replaced by the refined counter). It must never rewrite an `add` whose operand is the counter but which is not the counter's step.
* **Erasure of `InBounds` for strings (S7)**: strings are immutable so the snapshot never goes stale; check that no op can change the string behind a refined alias.
* **The effect table and the Ownership model (S4)**: `refine` aliases its operand (O-6); the new `*Nb` ops exist only after erasure, so the ownership model never sees them. A new op added to the backend only must have an entry in `op_effects` anyway (no wildcard arm).
* **The `oxb_*` prefix convention (S6)**: `Model::with_bridge_borrows` treats a `fn` argument of an import of module `oxi:rt` whose field starts with `oxb_` as borrowed, because `OxiFn` has no `Drop`. The rule keys on a string prefix. Try a user bridge (`rust:` crate) whose export name starts with `oxb_` but that stores the closure, and an `oxb_` import that is not a bridge export. If it is fragile, move the fact into the IDL/bindgen attribute.
* **Strict Ownership only in debug (S6)**: `compile_checked` runs the strict level in debug builds, tests, the gate and `OXI_OWNERSHIP != 0`; a release compile skips it. A release-only miscompilation of the ownership rules is therefore not caught at compile time; the corpus tests run `--release` too (the O-2 reference test runs only where the level is strict).
* **`split_async` (S6)**: port of the lowering's split, identical output on the manifest (2328/2328) and 8456 program pairs; the new checks A-1..A-4 and V-ASYNC-2 (made linear in S6). Fuzz it with deep nesting.
* **`edge_guard` and J1b (S5)**: counts edges (a `br_if` with both targets equal is two); a refined block parameter needs the fact on **every** incoming edge, carry-over included.
* **Layout and liveness (S2/S3)**: the one-pass/two-pass code generator and the removed peephole: the differential is byte-level (manifest) and behavioural, but a rare shape (irreducible after inlining, `br_table` plans with shared targets) is only covered by the generated modules.
* **IR origins (S6)**: operator ranges recorded in the Wasm bytes, off by default; the linker changes the bytes.
