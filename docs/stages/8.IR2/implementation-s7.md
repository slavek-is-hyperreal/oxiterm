# 8.IR2 slice S7 "Bounds facts": what was done

Stage [8.IR2](spec.md), slice S7 (D-65), on top of S6 (branch `ir2-s7`). Two agents worked on it: the first wrote the verifier rules, the producer and the backend paths and ran out of context; the second fixed the producer, wrote the tests and ran the gate. All numbers below are from the final tree unless a line says otherwise.

## 0. Read this first

* **`OXI_FACTS=nonnull` is not "the S5 behaviour" any more.** It switches off the bounds producer only (`FactOptions::NONNULL_ONLY`). The widened F-2 (a branch on `not(is_null x)`, the lead decision of S5) is part of every arm, so the null tests removed are 437 of 1006 on the corpus (S5: 238; the widened guard is what moves this). The before/after of section 4 therefore isolates the bounds and overflow facts; the gain of the `!== null` widening shows only against the S5 tree.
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

Base for the comparisons: the S6 head (`9c2cd45`) for compile time and the manifest; "without facts" in the corpus differential is the compiler with no producer at all, so its numbers include the S5 null-test gain and the widened `not(is_null)` guard as well as S7.

| Oracle | Result |
|---|---|
| facts off (`OXI_FACTS=0`), manifest of 97 programs x opt 0/1 x device/web/server x plain/metered x reuse/noreuse | **2328 of 2328 byte-identical to the S5/S6 manifest** (nothing but the producers changed output) |
| facts on, same matrix | 2328 compilations, 0 refused, 0 text round-trip failures; **456 compilations differ from facts off, in 38 programs, all opt 1, none at opt 0** (S5: 300 in 25). `OXI_FACTS=nonnull` differs from off in 324 (27 programs); the bounds producer adds 192 more (16 programs) |
| corpus behaviour (`perf_8perf::facts_on_and_off_agree_on_the_corpus`, debug runtime, opt 1, both pipelines, plain and metered, plus the `#check_facts` build) | **576 program runs, identical results, trap kinds, log lines and leak counts; 148 compile to different Wasm; 494 calls compared (first call included), 0 dearer, 104 cheaper; fuel 287 987 537 -> 285 075 491 (-1.0 %); 117 516 function frames, 0 larger, 14 smaller; 144 `#check_facts` runs, no assert fired** (13 ran out of fuel in the check build only, as in S5). Identical for `OXI_TARGET=device`, `web` and `server` |
| ownership, strict (`ir2_diff` pass over the compiler's output, modules with their refines, unerased) | 194 modules, **7794 functions checked, 128 exempt (the same as S6), 0 model errors, 0 extended reports**; table answers compared with v1: 1 579 366 |
| alpha equivalence v1 against v2 pipeline | 94 944 bodies: 93 780 equal, 1 164 shorter, 0 longer, 0 different; declared locals v1 1 385 484, v2 1 020 324 |
| native w2c2, generated array/loop modules (`oxiscript-native/tests/s7_generated.rs`, 30 modules, fixed seeds, `fuel: on`, templates: step in a continue block, step in the body, `dst[i] += src[i]` with a shorter `src` (the other array keeps its check), an index bound by the other array's length, a push to an array of the same type (facts refused) and of another type (facts kept), a counter starting at a parameter) | 120 native builds, **1200 calls, all compared** facts S5-only against production, on wasmi and native, native against wasmi; **394 trapping (out-of-bounds traps at the same call)**; 56 compilations differ; loops kept 59, rolled back 8; 1200 `#check_facts` runs, no assert fired; **0 calls dearer on either engine, 540 native calls cheaper, native fuel 895 178 -> 848 540 (-5.2 %)** |
| native suite (`cargo test --release -p oxiscript-native`, w2c2 sources) | all green after the re-recording of `fuel_cost_t7` (section 6) |
| package suites, debug and `--release` (remote builder, one run each) | debug: **1507 passed, 0 failed, 82 ignored** (S5: 1461); release: **1562 passed, 0 failed, 27 ignored** |
| mutation tests (`oxiscript-ir/tests/ir2_s7.rs`, 24 tests; `oxiscript-wasm/tests/ir2_s7_bounds.rs`, 5) | all pass: a `push` in the loop, a snapshot taken before a resize, an index refined against another array's length, a push in a callee and two levels deeper, carry-over after a resize, missing `ge(0)` or `lt`, the constant 2, `add.wrap`, transitivity through a variable, an array fact on a block parameter, three F-2 mutations, `Nb` ops in a module, the producer, check mode |
| overflow elision per width (`i8 u8 i16 u16 i32 u32 i64 u64`) | the increment of a bounded counter loses its test at every width, result equal, fuel strictly lower; an unbounded `i8` counter still traps at 127 + 1; `lt(1000)` on an `i8` and `lt(%n)` with an `i32` `%n` on an `i8` never drop the test |

Risks of the handoff: (a) the producer drops a candidate whose counter may be negative: now a cheap pre-test (`counter_starts_nonneg`) skips them before the clone and verification, which cut the rolled-back loops on the corpus from 185 to 19 (candidates 207 -> 41); (b) overflow elision for 8/16-bit widths: see the last row (a first version accepted `lt(k)` for `k` above the type maximum; fixed in `no_overflow_add_ty`, with a test); (c) `add 1, x` (constant on the left) is not covered, on purpose (the lowering emits the constant on the right); (d) any call of a module function that pushes anywhere kills the facts of the loops that call it (conservative; a callee with a summary that cannot resize the array's type keeps them).


## 3. Run-time effect: checks removed (PG-9)

`perf_8perf::bounds_report_on_the_corpus` (126 programs, opt 1, what the backend leaves out, counted on the IR the compiler emits):

| | corpus (126 programs) | OxiPerf suites (26) |
|---|---|---|
| `array.get` | 22 of 658 without bounds test | 5 of 155 |
| `array.set` | 1 of 343 | 1 of 68 |
| `str.byte` | 0 of 355 | 0 of 3 |
| trap-mode `add` without overflow test | 22 of 1487 | 5 of 381 |
| `unopt` without null test (S5 + `!== null`) | 437 of 1006 (S5: 238) | 340 of 854 |
| loops: candidates / kept / refused by the verifier | 41 / 22 / 19 | 24 / 5 / 19 |

So **23 of 1356 array accesses (1.7 %) lose their bounds test, and as many increments lose their overflow test**. Where: `awfy_bounce` (1 access, 1 add), `awfy_nbody` (2 accesses, 2 adds), `awfy_havlak` (2 accesses, 1 add), `string_template` (1, 1). **PG-9 on the AWFY loops and `matmul`:** `matmul`, `sieve`, `queens`, `permute`, `mandelbrot`, `list`, `richards`, `towers`, `storage` have **0** accesses covered. The reasons, from the sources: their loop bounds are a parameter or a constant (`i < n`, `i < 5000`, `k <= 5000`, `i < n * n`), not the length of the indexed array, so J3 (b) has no `n` that is a snapshot of the array: covering them needs hoisting or loop versioning, which is 8.Direct (spec 6.5) and not this slice; `permute` and `queens` also count down (`i >= 0`) or use `<=`. `awfy_cd`, `awfy_deltablue`, `awfy_json`, `json_tokenize`: the producer finds loops, the verifier refuses them (19 of 24): the array is resized in the loop or in a callee (F-6, "the length snapshot may be stale"), or the counter does not provably start at a constant >= 0. **These numbers are an honest result: the spec's J3 is narrow on purpose, and the yield on these workloads is small; the bigger yield is for 8.Direct.**

## 4. OxiPerf-style before/after (indicative)

One release `oxiperf` binary, the producers switched by `OXI_FACTS` (`nonnull` = S5-level facts, no bounds producer; default = production), so both arms are the same compiler otherwise. Workloads whose Wasm changes: `awfy_bounce`, `awfy_nbody`, `awfy_havlak`, `string_template`; for `matmul`, `sieve`, `permute`, `queens`, `mandelbrot`, `list` the Wasm is **identical** in both arms (0 kept loops, section 3; the manifest nonnull -> on differs in 16 programs, none of them these), so there is nothing to measure. Engines `oxiscript-wasmi` (fuel, round 1 only), `oxiscript-wasmi-nofuel`, `oxiscript-w2c2` (checks on, fuel off), `--invocations 3 --iters 5 --warmup 1`, `taskset -c 2,3`, `--pin-core 2`, five rounds alternating (the order swapped in rounds 2 and 4), under `host-measurement.lock` and `PERF_RUNNING`; nothing else of mine ran during the rounds (the native suite had finished; a first schedule where they could overlap was stopped before any round started). One machine, **indicative**.

**Fuel (deterministic, the headline), wasmi, `run(n)`:**

| Workload | S5-level facts | production | change |
|---|---|---|---|
| awfy_bounce | 201 707 684 | 190 345 184 | **-5.6 %** |
| string_template | 163 984 211 | 156 769 826 | **-4.4 %** |
| awfy_nbody | 984 025 461 | 957 025 371 | **-2.7 %** |
| awfy_havlak | 8 237 754 950 | 8 228 153 945 | -0.12 % |

**Wall time**, median over the five rounds of the per-round median iteration time, ratio production / S5-level (`< 1` = faster):

| Workload | wasmi-nofuel | w2c2 |
|---|---|---|
| awfy_bounce | 0.948 | 0.978 |
| awfy_nbody | 0.987 | 0.988 |
| awfy_havlak | 0.996 | 1.003 |
| string_template | 0.976 | **1.066** |

Reading: bounce is 2 to 5 % faster, in line with its fuel; nbody about 1 % faster (the `wasmi` fuel-on column of round 1 shows 1.041 for nbody on a single round, which I do not trust); havlak is flat. **`string_template` on w2c2 is 6.6 % slower with the facts although its Wasm has one check less and wasmi-nofuel is 2.4 % faster**: the Wasm differs in one loop, the native executable is a different compile, and I did not chase the cause (code layout under `-O3 -flto` is the usual suspect, as in S5's havlak); I do not claim either direction for w2c2 there. Wall-time conclusion: **a few percent on the workloads that have a covered loop, none elsewhere; fuel is the reliable number.**

## 5. PG-8 compile time

Debug build, the S3-S6 method (pinned `taskset -c 3`, arms alternating, five runs, medians, seconds), the driver's reduced corpus matrix (`ir2_diff`, opt 0 and 1, device) and `f1_frames`; base = the S6 head (a detached worktree, removed afterwards), both with the strict Ownership level on (a debug build):

| Arm | corpus driver | `f1_frames` |
|---|---|---|
| base (S6 head) | 39.28 | 31.81 |
| S7 production | 39.50 | 32.15 |
| S7 `OXI_FACTS=nonnull` (no bounds producer) | 38.88 | 32.10 |
| **ratio production / base** | **1.006** | **1.011** |
| ratio nonnull / base | 0.990 | 1.009 |

**Cumulative against v1:** S6 ended at 1.195 with strict Ownership on (1.11 to 1.15 with it off); 1.195 x 1.006 = **1.20** (corpus), limit 2x (D-67, amended 2026-12-17). **Where the increase comes from:** the bounds producer costs 0.6 % on the corpus (the nonnull arm is within noise of the base): it runs only on functions that have an array access and an `array.len`, with at least three blocks; each of its candidates costs a `Func` clone, `layout::analyze` and `verify_func`, and before the pre-test (`counter_starts_nonneg`) 185 of 207 candidates were rolled back (known risk (a)); now 19 of 41. The resize summaries are computed once per module, lazily.

## 6. Tests, deviations, test changes

Commands (per package, `CARGO_BUILD_JOBS=2`, `ulimit -c 0`, pool target dirs, `nice -n 19`): `cargo test -p oxiscript-ir --test ir2_s7`; `-p oxiscript-wasm --test ir2_s7_bounds`; `-p oxiscript-lower --test perf_8perf fact -- --nocapture` (and `bounds_report`, device/web/server); `ir2_diff` with `OXI_IR2_DIFF_OUT`/`OXI_IR2_OWN_OUT`/`OXI_IR2_ALPHA_OUT`; the package suites through the remote builder; `cargo test --release -p oxiscript-native` with `OXI_W2C2_SRC`, `OXI_REQUIRE_W2C2=1`, `OXI_NATIVE_HOST_LIB`; clippy `-D warnings` on `oxiscript-ir -wasm -lower -native -cli`; `node scripts/check-docs.mjs`.

Test changes that are not additions, each with its reason:

* `oxiscript-ir/tests/ir2_s4.rs`, `samples()`: three samples of the new backend-only variants (`ArrayGetNb`, `ArraySetNb`, `StrByteNb`); the test needs a sample of every `Op` variant. Nothing else of S4 changed.
* `oxiscript-native/tests/fuel_cost_t7.rs`, `RECORDED`, five entries, all opt 1, all decreases (D-55: a newer compiler lowering units is accepted): `awfy_richards` run 174 749 681 -> 172 794 629 (-1.1 %), `awfy_towers` 10 573 438 -> 10 475 830 (-0.9 %), `awfy_deltablue` init 42 436 -> 42 250 and run 361 263 -> 359 052, `awfy_list` 1 901 393 -> 1 793 093 (-5.7 %), `awfy_bounce` 3 631 193 -> 3 406 193 (-6.2 %). **Cause: the bounds and overflow facts (bounce) and the widened `not(is_null)` guard (richards, towers, deltablue, list: `if (x !== null)` sites), not bounds alone.** Opt 0 unchanged to the unit.
* `oxiscript-lower/tests/perf_8perf.rs`: one new test, `bounds_report_on_the_corpus` (the PG-9 report); existing tests unchanged.
* `oxiscript-wasm/tests/ir2_s7_bounds.rs`, `run()`: the trap record of a runtime error carries the fuel used so far, which is lower with the facts by design; the helper strips that field before comparing the trap kind and call. This compares the same trap at the same call; the fuel is compared separately (`a.1 <= b.1`). It is the test's own choice, not a weakened rule.
* No existing assertion was weakened.

Deviations from the spec: (1) the producer handles only the loop shape `idx < array.len a` with `idx` a block parameter (for, for-of, `range(0, a.length)`, while); other shapes keep their checks. (2) F-9 is implemented for `add x, 0|1` only (the increment); other overflow tests stay. (3) The F-6 summary treats a call of any module function that pushes to the array's element type as a resize (conservative). (4) `OXI_FACTS=nonnull` keeps the widened F-2.

## 7. For the BAD ACTOR round: the riskiest spots of S1-S7

* **`bounds.rs::no_overflow_add_ty` (S7, F-9)**: the backend reads only the operand's type. It trusts that `lt(%n)` has an `n` of the same width (checked by V-TYPE of the fact operand; a test pins it: `a_bound_of_a_wider_type_does_not_remove_the_overflow_test`) and, since a review in this slice, that a constant bound is not above the type maximum (an `i8` 127 with `lt(1000)` keeps its test: `a_bound_above_the_type_maximum_does_not_remove_the_overflow_test`). Any other fact that implies `x < MAX` must go through the same predicate.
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

## Lead decisions (2026-12-17)

1. **The narrow J3 producer is accepted** (loops of the shape `idx < array.len a`, `idx` a block parameter starting at a non-negative constant). Loops bounded by a parameter or a constant (matmul, sieve, queens, permute, mandelbrot) need hoisting or loop versioning, which the spec keeps out of the Wasm path in 8.IR2 (6.5); they are 8.Perf / 8.Direct items, not S7 debts.
2. **`string_template` on w2c2 (+6.6 % wall time with -4.4 % fuel and -2.4 % on wasmi) is recorded, not blocking.** The measurement is indicative and the Wasm differs in one loop; the native slowdown is most likely code layout in the C compiler, but it is unexplained. It is the first item of the 8.Perf measurement list: reproduce with more rounds, then compare the generated C and the machine code of that loop.
3. **The `fuel_cost_t7` re-record is accepted:** five entries, all decreases at opt 1, each explained.
4. `OXI_FACTS=nonnull` no longer reproduces S5 exactly (the widened F-2 runs in both arms); accepted, and the switch is documented as "no bounds facts", not "S5".
