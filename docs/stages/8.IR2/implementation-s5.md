# 8.IR2 slice S5 "Facts core": what was done

Stage [8.IR2](spec.md) (OxiIR v2, owner decision D-65), slice S5, implemented against the accepted specification r14, on top of S4 ([implementation-s4.md](implementation-s4.md)). Branch `ir2-s5` (S4 plus `dev`). Author: Claude Sonnet 5.5 (implementation); review and the BAD ACTOR round are the lead's. **S5 is the first slice of the stage that changes what runs** (spec 10.2, "Optimisation"): results, trap kinds, log lines and leak counts are identical, fuel is never higher, the Wasm is not byte-identical.

## 0. Read this first: where S5 differs from the spec

1. **J1 does not see through `not`.** The lowering emits `x !== null` as `not(is_null x)` followed by a `br_if` (`expr.rs` `binary`), and F-2 (spec 8.6) accepts a `br_if` whose condition is a `cmp` or an `is_null`. The producer therefore covers `?.`, `?.method()`, `??`, `switch` on `null` and every other shape that branches directly on `is_null`, and not the `if (x !== null)` statement. The `unopt` sites it leaves are counted (`FactStats::unopt_via_not`, section 3.1: 199 against the 238 it covers, an upper bound): **DECISION FOR THE LEAD** (section 7, item 1); I did not widen F-2 on my own.
2. **Integer facts are produced only in `#check_facts` builds.** Nothing consumes them before S7 (`InBounds`, F-9), so in production they would be compile time and no gain (PG-8 has 0.02 of margin). `FactOptions::PRODUCTION` = `NonNull` only; `FactOptions::CHECK` = every kind, each followed by an `assert.fact`. The verifier accepts both (the mutation tests and the check builds exercise the integer rules).
3. **The J1b producer exists and finds nothing in the corpus** (`params_refined` 0): the arguments of a join are the plain values, not the refined ones, and a loop-carried value needs S7's `add` rule. The verifier side of J1b (fact-set subtyping, constants, dominance of the fact operands) is complete and tested.
4. **Not accepted until S7, by an explicit rule**: derived facts and `InBounds` (F-4), array facts on block parameters (F-6), F-9. Their rejection has tests.
5. **Producers run after the reference-count optimiser, at opt 1 only** (`oxiscript_lower::Options::facts`, `oxiscript_ir::facts::produce`, called by the driver after `opt::optimize`). Opt 0 stays exactly what the lowering emitted. The lowering splits `async` before `opt` in this tree, so every function the producers see is split-form (spec 6.0).
6. **The backend reads the fact off the operand's type** (F-7) in `erase_caps`, the step that already runs before layout: an `unopt` whose operand's type carries `NonNull` becomes the plain `opt` alias (`get; set`), a `refine` result is replaced by its operand everywhere and the instruction is dropped (no code, no local), and `renumber` closes the numbering. There is no side table.
7. **`unopt` rewrite instead of a new op.** After erasure the null-test-free unwrapping is `Op::Opt` (same code as `unopt` without the test); no `Op` variant was added.

## 1. What S5 contains

| Spec item (row S5) | Where | State |
|---|---|---|
| `refine` (split form only) accepted by the verifier | `verify.rs`: `check_refine`, `edge_guard`, `guard_gives`, `const_satisfies`; the operand-type closure of `inst` uses `base()`; `check_args`/`ret` use `is_subtype_of` | done |
| `fact_operands` accessors and `renumber` over value types | `build::renumber` rewrites `Op::fact_operands_mut` and the facts inside every `f.values[*].ty`; `Ty::map_ref_names` visits `Refined`; `Terminator::targets_mut` | done |
| producers J0/J1/J1b | `oxiscript-ir/src/facts.rs`: J1 `NonNull` (production), J1 integer comparison facts (check builds), J1b (`refine_params`); J0 is accepted by the verifier (a constant satisfies an integer fact with a constant operand) | done (J0 has no producer of its own, a `refine` of a constant has no use; the J1b producer uses it for a constant argument, `const_satisfies`) |
| F-rules in the verifier | F-1, F-2 (`check_refine`), F-4 carry-over only (J3 a), F-6 for block parameters, F-7 (`erase.rs`), V-TYPE-3 (`check_args`) | done; F-9 and the derivations of J3 (b)-(d) are S7 |
| backends omit `unopt` null tests on `NonNull` | `oxiscript-wasm/src/erase.rs` (`erase_facts`), both pipelines | done |
| `#check_facts` and `assert.fact` | module attribute, `FactOptions::CHECK` (`OXI_FACTS=check`), `func.rs` `Op::AssertFact` (traps `assert`) | done |
| ownership model: `refine` aliases (O-6) | `ownership.rs` (`Model::with_drops` alias list), exemption of functions with `refine`/`assert.fact` removed from `Model` and `ownership_ext::is_exempt` | done |
| mutation tests for every F-rule | `oxiscript-ir/tests/ir2_s5.rs` | done |

## 2. Rules and how they are checked

| Rule | Check (verifier unless noted) | Mutation test (`oxiscript-ir/tests/ir2_s5.rs`) |
|---|---|---|
| F-1 | every fact of a `refine` has one justification: J0 (a constant satisfying an integer fact with a constant operand), J1 (an edge guard, F-2) or carry-over of a fact the operand's type carries (J3 a) | `f1_a_fact_without_a_justification_is_rejected` (no guard; a refine that claims `ge(0)` the operand does not carry; the wrong polarity; a comparison about other values; a stronger fact than the comparison gives), `j0_...` (a constant that does not satisfy) |
| F-2 | the `refine` is in a block with exactly one predecessor *edge* (a `br_if` with both targets in the block is two edges), that edge the `then` or `els` of a `br_if` on an `is_null` or an integer `cmp` of the refined value, and the fact follows from the comparison on that edge (the negation on the `els` edge, the mirror for the right operand, weaker facts implied, a constant named by the other side) | `f2_...` (two predecessors; both edges of a `br_if`; a `br` edge) and the accepted forms in `j1_accepts_...` |
| F-4 | derived facts: only carry-over exists; `InBounds` and the other derivations arrive with S7 and are refused with F-4 | `f4_derived_facts_arrive_with_slice_s7` |
| F-6 | integer facts and `NonNull` never become stale; array facts on a block parameter are refused until S7's per-loop resize check | `j1b_...` (the `inbounds` parameter) |
| F-7 | a backend relies only on the facts the operand's type carries at the use; no side table | `oxiscript-wasm/tests/ir2_s5_facts.rs` (`f7_...`: a refine next to an `unopt` of the plain value changes nothing) |
| J1b / V-TYPE-3 | an argument is accepted for a refined block parameter if its type is a subtype (`Ty::is_subtype_of`: the same base, a superset of the facts) or a constant that satisfies the facts; the fact operands are defined strictly before the block | `j1b_a_block_parameter_is_justified_by_every_incoming_argument` (a plain argument; an argument with weaker facts; a constant that satisfies / does not; a fact about a value of the block itself) |
| V-TYPE-2 | a refined type is the type of a `refine` result or of a block parameter of a block other than the entry | `tests/ir2_s1.rs` (the refined-block-parameter case was a V-TYPE-2 rejection in S1 and is a V-TYPE-3 rejection or an acceptance now; the only edited assertion of S1) |
| renumber | `build::renumber` rewrites the fact operands of `refine`/`assert.fact` and of every value type | `renumber_rewrites_fact_operands_in_ops_and_in_value_types`, `a_stale_fact_operand_is_rejected_whichever_value_it_names` (a stale type, a stale operation and type together naming a dominating value, an id outside the table) |
| O-6 | `Model::with_drops` makes a `refine` result an alias of its operand (the count is per root, like `opt`/`unopt`); `assert.fact` is a borrow | `o6_a_refine_aliases_...`, `o6_releasing_through_the_refined_name_...` (a leak and a double release through the refined name are found), and the harness's ownership pass over the compiler's output (3.3) |
| F-9 | not in S5 (S7) | |

A refined value is accepted wherever its base type is: the operand-type closure of `Verifier::inst` reads `base()`, `check_args`, branch arguments and `ret` use `is_subtype_of`; exact type equality remains for the result of a `refine` (V-OP-REFINE) and for `assert.fact`.

## 3. The gate, shown

Base for every comparison: the S5 head before the slice (S4 plus `dev`, `8005054`), a detached worktree, removed afterwards; both trees built with the same flags, debug (the harness) or release (OxiPerf, native), `CARGO_INCREMENTAL=0`.

### 3.1 The null tests removed (the run-time effect on the corpus)

`perf_8perf::fact_report_on_the_corpus` (126 programs of the corpus compiled at opt 1, every function the lowering emits, std included): **1006 `unopt` instructions, 238 of them (23.7 %) without a null test** (152 `refine {nonnull}` in 92 functions; 20 of the 126 programs have at least one); `params_refined` 0. **199 more `unopt` sites sit behind `if (x !== null)`** (`not(is_null x)`, section 0.1): an upper bound, because a site that an `is_null` guard already covers can appear in both counts. In the ir2_diff matrix 25 programs change at opt 1 (300 of 2328 compilations), none at opt 0.

Run-time effect on the OxiPerf workloads whose Wasm changed (`oxiperf`, release, one binary, the facts switched with `OXI_FACTS`, **indicative**, section 3.7): wasmi fuel of `run(n)`: richards 115 497 303 -> 114 653 322 (-0.73 %), deltablue 220 479 860 -> 220 215 647 (-0.12 %), havlak 8 289 873 932 -> 8 277 817 139 (-0.15 %); native w2c2 D-48 units of the `fuel_cost_t7` workloads at opt 1: list -6.0 %, towers -1.4 %, richards -0.6 %, deltablue and map_set under 0.1 %. Wall time: no effect outside the noise (3.7).

### 3.2 Behaviour differential (spec 10.1): facts off against facts on

`perf_8perf::facts_on_and_off_agree_on_the_corpus` (debug runtime so a use of a freed object traps; every corpus program, opt 1, both pipelines, plain and with the native meter; the check build is compared on the plain V2 run): **576 program runs** (126 programs x 2 pipelines x plain/metered, plus the check runs), identical results, trap kinds, log lines and leak counts in all of them; **80 runs compile to different Wasm**; **494 calls compared, first call included, 0 dearer, 36 cheaper**, wasmi/meter fuel 287 987 537 -> 286 712 819 (-0.44 %); **117 516 function frames compared, 0 larger** (and 0 smaller: facts cost no local); 144 `#check_facts` runs, no assert fired (13 of them ran out of fuel in the check build only)

The same test under `OXI_TARGET=web` and `OXI_TARGET=server` (the target of the compiled module and of the host): **web: the same 576 runs, 80 different, 494 calls, 0 dearer, 36 cheaper, fuel 287 987 537 -> 286 712 819, 117 516 frames, 0 larger; server: the same numbers.** The same test on the remote builder gave the same counts with fuel 287 983 351 -> 286 708 633 (the total of the corpus differs from the local run by 4 186 units on the remote builder, in both arms alike; I did not chase the cause, each run compares its own two arms).

The `#check_facts` build (every fact kind, an `assert.fact` after every refine) gives the results of the module without facts on every program; a call that runs out of fuel only in the check build ends the comparison of that program there (the checks cost fuel; counted in the line above). No assert fired.

### 3.3 ir2_diff matrix

| Oracle | Result |
|---|---|
| facts off (`OXI_FACTS=0`): the manifest of the 97 programs x opt 0/1 x device/web/server x plain/metered x reuse/noreuse (2328 compilations) against the base tree | **2328 of 2328 byte-identical**: nothing but the producers changed the output |
| facts on: the same matrix | 2328 compilations, 0 refused, 0 text round-trip failures (the printed module with its `refine`s and refined types parses back equal); **300 compilations differ from the base, in 25 programs, all at opt 1, none at opt 0**; the matrix is a *compile* matrix (the std programs have an empty `main`), so behaviour is shown by 3.2, 3.5 and 3.6 |
| ownership pass over the compiler's output (opt 0 and opt 1, device, plain; modules **with** their refines, unerased) | 194 modules, 7794 functions checked, 128 exempt (the same 128 as in S4: split-generated bodies), **0 errors of the model, 0 extended reports** |
| alpha-equivalence (S3's oracle, v1 against v2 pipeline, both with facts) | 94 944 function bodies: 93 780 equal, 1 164 shorter (v1 round limit), 0 longer, 0 different; declared locals v1 1 385 598, v2 1 020 606 |

### 3.4 PG-2 / PG-3: fuel and frames

* **Fuel never higher, per call, the first call included**: the corpus differential above (every call of every program, both pipelines, plain and metered); the OxiPerf workloads on wasmi and native with `fuel: on` (`oxiscript-native/tests/s5_pipelines.rs`, 3.5); the generated modules (3.6). 0 calls dearer anywhere.
* **Frames never larger**: the corpus differential compares `frame::frame_values` of every function with and without facts (PG-3), counted in the line of 3.2.

### 3.5 Native w2c2 with fuel on, OxiPerf workloads

`oxiscript-native/tests/s5_pipelines.rs`: 13 workloads (richards, deltablue, havlak, list, towers, json, cd, `map_set`, `lib_semver`, `lib_duration`, `lib_stackblur`, `awfy_mandelbrot`, `sort`) x opt 0/1, facts off and on, the metered module on wasmi (the in-module counter) and the native w2c2 build with `fuel: on`: **26 workload runs, identical transcripts everywhere, 0 dearer on either engine, the native build equal to its wasmi reference (`compare`) every time; 11 runs have different Wasm (all at opt 1, 11 of the 13 workloads: `awfy_mandelbrot` and `sort` have no optional-chain null test), 160 null tests removed in them, fuel 5 940 932 039 -> 5 934 766 979 (-0.10 %), 11 cheaper on wasmi and 11 on native**; the executables differ exactly when the Wasm does (asserted: a native build cached under a key that ignored the Wasm would have shown identical executables). Per workload at opt 1 (null tests removed, fuel before -> after): list 4, 3 028 370 -> 2 846 876 (**-6.0 %**); towers 3, 16 075 685 -> 15 854 528 (-1.4 %); richards 17, 87 916 149 -> 87 382 986 (-0.61 %); deltablue 10, 593 257 -> 592 720; havlak 10, 1 834 893 916 -> 1 832 118 658 (-0.15 %); cd 97, 12 631 674 -> 12 608 421 (-0.18 %); json 2; `map_set` 1; `lib_semver` 10; `lib_duration` 5; `lib_stackblur` 1, 644 953 391 -> 642 526 895 (-0.38 %). Both columns are the D-48 meter's units (the wasmi side runs the same metered module, so the two engines report the same count here; units are never compared across engines beyond `compare`).

### 3.6 Native w2c2, generated modules (lead decision after S3)

`oxiscript-native/tests/s5_generated.rs` (30 modules of each kind, fixed seeds, `fuel: on`):

* **pointer modules** (a generator of OxiIR text: six null-guard templates, among them a guarded `unopt`, nested guards, a join parameter, a loop with a guard in its body, an `unopt` on the null edge and an unguarded `unopt` that trap on null, composed at random behind integer-only exports): **30 modules, 120 native builds (opt 0/1, facts off/on), 1080 calls (9 argument sets x 2 exports), all 1080 compared** on wasmi and native, facts off and on, native against wasmi, 58 of them trapping with the trap line in the transcript (a null operand reaching an unguarded `unopt` traps `null_deref` identically with and without facts); 94 null tests removed; **0 calls dearer on native, 0 on wasmi (2160 fuel readings), 664 native calls cheaper**, native fuel 393 166 -> 389 326 (-0.98 %)
* **scalar modules through the `#check_facts` producer** (the differential suite's random modules, integer refines + `assert.fact`): 30 modules, 294 integer refines each followed by an `assert.fact`, **512 calls compared** on wasmi and native (216 trapping), no assert fired, results those of the module without facts

### 3.7 PG-8 compile time

Debug build, the S3/S4 method (pinned to one core, `taskset -c 3`, base and new alternating, five runs, medians): the S5 head before the slice (S4 plus `dev`, a detached worktree) against this tree, three arms alternating, the driver's reduced corpus matrix (`ir2_diff`, opt 0 and 1, device) and `f1_frames`; five runs each, medians (seconds):

| Arm | corpus driver | `f1_frames` |
|---|---|---|
| base (before S5) | 36.28 (39.7, 36.6, 36.2, 36.3, 36.1) | 32.02 (34.6, 32.2, 31.7, 31.8, 32.0) |
| S5, facts on (default) | 36.51 (43.5, 38.7, 36.3, 36.5, 36.5) | 31.41 (32.6, 31.2, 31.3, 31.4, 31.6) |
| S5, facts off (`OXI_FACTS=0`) | 36.68 (38.7, 37.0, 36.6, 36.7, 36.3) | 31.55 (32.5, 31.7, 31.6, 31.5, 31.4) |
| **ratio on / base** | **1.006** | **0.981** |
| ratio off / base | 1.011 | 0.985 |

The first run of each arm is slower (a cold page cache after the builds); the medians ignore it. **Cumulative against v1**, without discounting S4's 0.99 (S3 left 1.13 on the corpus and 1.10 on `f1_frames`): 1.13 x 1.006 = **1.137** and 1.10 x 0.981 = 1.079, limit 1.15 (D-67): **the margin on the corpus is 0.013**. This is the third measurement of the slice: the first, with a producer that ran the dominator analysis on every function with block parameters, a `Func` clone per function for the debug-only SG-3 check and a scan of every instruction in `erase_caps`, gave **1.035** (corpus) and 1.022; the early-outs of the producer (no analysis without a guard), the lazy SG-3 context and the one-scan `uses_facts` brought it to 1.004 / 0.998 and then to the 1.006 / 0.981 above. The ratios of the three arms differ by about the noise of the machine (the rounds of one arm differ by 0.5 to 1 %), so the facts-off arm showing 1.011 is noise or layout, not work done by the facts code (it does none).

### 3.8 OxiPerf-style before/after (indicative)

Method: one release `oxiperf` binary, the producers switched by `OXI_FACTS` (`0` = the S4 behaviour, default = facts on), so both arms are the same compiler otherwise; the three OxiPerf workloads whose Wasm changed (`awfy_richards`, `awfy_deltablue`, `awfy_havlak`; the Wasm shrinks by 187, 110 and 111 bytes), engines `oxiscript-wasmi` (fuel), `oxiscript-wasmi-nofuel` and `oxiscript-w2c2` (checks on, fuel off, `-O3 -flto`), `--invocations 3 --iters 5 --warmup 1`, `taskset -c 2,3`, `--pin-core 2`, the two arms alternating. Five rounds: rounds 1 to 3 (off, on; the tail of round 1 and part of round 2 overlapped a native test run of mine on cores 0 and 1, which shares the L3 cache) and two **clean** rounds `c1` (off, on) and `c2` (on, off: the order swapped), nothing else of mine running. This is one machine, so it is **indicative**, not an OxiPerf result.

**Fuel (deterministic, the headline)**, wasmi's in-process counter of `run(n)` with n = 1, 2000, 1: richards 115 497 303 -> 114 653 322 (**-0.73 %**), deltablue 220 479 860 -> 220 215 647 (**-0.12 %**), havlak 8 289 873 932 -> 8 277 817 139 (**-0.15 %**).

**Wall time**, median over rounds of the per-round median iteration time, on/off ratio (`< 1` = facts faster):

| Workload | engine | all five rounds | the two clean rounds |
|---|---|---|---|
| richards | wasmi-nofuel | 0.985 | 0.976 |
| richards | w2c2 | 0.999 | 0.977 |
| deltablue | wasmi-nofuel | 0.996 | 0.979 |
| deltablue | w2c2 | 1.003 | 0.997 |
| havlak | wasmi-nofuel | 1.015 | 1.005 |
| havlak | w2c2 | 1.078 | 1.060 |

Reading: richards and deltablue are 0 to 2.4 % faster, which is the size of the fuel difference (0.1 to 0.7 %) plus noise (the rounds of one arm differ by 1 to 4 %); **havlak on w2c2 is 6 to 8 % slower with facts in the medians but its rounds spread by 10 % (705 to 875 ms for the same arm) and the sign flips between rounds 2, 3 and the others**, so I do not claim a slowdown or a gain; the Wasm differs in all three (the artifact sizes above) and the cache key of a native build includes the Wasm; the *sizes* of the deltablue and havlak executables are equal in both arms, which does not show equal bytes (page padding can absorb a small `.text` change) and which I did not check byte for byte there; `s5_pipelines` does compare the bytes of the fuel-on executables and asserts they differ exactly when the Wasm does. Conclusion: **the producers save 0.1 to 0.7 % of the fuel of these workloads and no wall-time effect can be shown at this resolution**; the gain is largest where the lowering's optional chains are hot (`awfy_list` -6 % units on w2c2, 3.1).

### 3.9 Where the time went: local and remote, the race (owner's request)

The first heavy suite of this slice ran **remote-only** (no local half) while the code was still changing; the race below is the required one, run **once, on the final code** (commit `ffe19fd`, before this document was added), after both targets were warmed (`cargo test ... --no-run` locally with `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=2`, and remotely through `rb.sh` into a fresh target volume), the same command started at the same moment on both sides, each timed from outside:

`cargo test -p oxiscript-ir -p oxiscript-lower -p oxiscript-wasm -p oxiscript-runtime -p oxiscript-cli --no-fail-fast`

| Side | Wall time | Test binaries | Passed | Failed | Ignored |
|---|---|---|---|---|---|
| local (i5, 4 cores, 2 jobs) | **1882 s** (31.4 min) | 188 | 1461 | 0 | 81 |
| remote (`rb.sh`, 6 cpus, container, rsync of the code included) | **1044 s** (17.4 min) | 188 | 1461 | 0 | 81 |

Results identical: the same totals, and the same list of 1541 test lines except one that the remote log merges with a `note:` line of the test itself (it passed on both sides). The remote run was **1.8 times faster** with a warm target volume. Remote costs: the target volume of the five packages is 21 GB, and the VPS root filled to 100 % twice while I used it (the gate quick of 12 crates and clippy on the same volume took it to 45 GB); I removed my own volume each time and removed it at the end of the slice.

## 4. Tests and commands

All per package, `CARGO_BUILD_JOBS=2`, `ulimit -c 0`, `TMPDIR` and `CARGO_TARGET_DIR` on the pool, `nice -n 19`.

| What | Command | Result |
|---|---|---|
| IR: F rules, J0/J1/J1b, producers, O-6, renumber | `cargo test -p oxiscript-ir --test ir2_s5` (17 tests) | ok |
| Wasm: erasure, F-7, assert.fact | `cargo test -p oxiscript-wasm --test ir2_s5_facts` (4 tests) | ok |
| corpus behaviour, check build, report | `cargo test -p oxiscript-lower --test perf_8perf fact -- --nocapture` (device; `OXI_TARGET=web`, `OXI_TARGET=server`) | ok |
| harness, facts off and on | `OXI_FACTS=0 OXI_IR2_DIFF_OUT=.. cargo test -p oxiscript-lower --test ir2_diff`; with facts on `OXI_IR2_DIFF_OUT=.. OXI_IR2_OWN_OUT=.. OXI_IR2_ALPHA_OUT=..` | 2328 of 2328 identical to the base (off); 300 differ, all opt 1 (on); 0 model errors |
| package suites | `cargo test -p oxiscript-ir -p oxiscript-lower -p oxiscript-wasm -p oxiscript-runtime -p oxiscript-cli --no-fail-fast` | local and remote, the race of 3.9: **1461 passed, 0 failed, 81 ignored** (S4 had 1438: the new tests) |
| other crates, web target, clippy | `cargo test -p <crate>` for `hostio check playground`, `OXI_TARGET=web cargo test -p oxiscript-wasm -p oxiscript-lower`, `cargo test -p oxiscript-perf`, `-p oxiscript-runtime --features bench-unmetered --test bad_actor_nofuel`, `cargo clippy ... -D warnings` for the 12 crates of the gate | all ok |
| native | `cargo test --release -p oxiscript-native --no-fail-fast` with `OXI_W2C2_SRC`, `OXI_REQUIRE_W2C2=1`, `OXI_NATIVE_HOST_LIB` | `oxiscript-native` complete: **137 passed, 0 failed, 4 ignored** (the ignored ones are measurements); `fuel_cost_t7` passes with the re-recorded table; the new `s5_generated` (2 tests) and `s5_pipelines` (1) run |
| clippy, docs | `cargo clippy -p oxiscript-ir -p oxiscript-wasm -p oxiscript-lower -p oxiscript-native -p oxiscript-cli --all-targets -- -D warnings`, `node scripts/check-docs.mjs` | clean (clippy 1.100); `check-docs: ok` |

Test changes that are not additions, each with its reason:

* `oxiscript-ir/tests/ir2_s1.rs`, `v_type_2_facts_only_on_refine_results`: the refined-block-parameter case (`b(%p: i32!{lt(5)})` fed by the constant 1) was a V-TYPE-2 rejection in S1, and is a valid module since J1b (S5). The case now feeds the constant 9, which does not satisfy the fact (V-TYPE-3), and a second assertion checks that the constant 1 is accepted. The comment of the first assertion (a `refine` is rejected "until S5") was updated. Nothing else of S1 changed.
* `oxiscript-native/tests/fuel_cost_t7.rs`, `RECORDED`: five entries, all opt 1, all decreases (D-55: a newer compiler lowering units is accepted): `awfy_richards` run 175 816 007 -> 174 749 681 (-0.61 %), `awfy_towers` 10 720 876 -> 10 573 438 (-1.38 %), `awfy_deltablue` init 42 466 -> 42 436 and run 361 548 -> 361 263, `awfy_list` 2 022 389 -> 1 901 393 (-5.98 %), `map_set` 526 570 -> 526 408. Cause: the null test of an `unopt` in the guarded block of `?.`/`??`/`switch null` is gone (3.1); opt 0 is unchanged to the unit. The doc comment of `RECORDED` names the slice.
* `oxiscript-lower/tests/perf_8perf.rs`: `run_module` delegates to the new `run_module_facts` (one more parameter); the existing tests call it as before.

## 5. Risky spots for the BAD ACTOR round

* **`erase_facts`** (`oxiscript-wasm/src/erase.rs`): an `unopt` whose operand's type carries `NonNull` loses its test. Everything that gives an operand that type is the verifier (V-OP-REFINE / F-1 / F-2 for a `refine` result, V-TYPE-3 for a block parameter). A producer bug is a verifier error, never a miscompilation; a verifier bug is a missing null test (the `#check_facts` build shows it in the differential).
* **`edge_guard`**: counts *edges* (a `br_if` with both targets equal is two), requires the block not to be the entry, and reads the condition's definition through the `def` table, so the condition must be an `is_null` or an integer `cmp` itself (no `not`).
* **`check_args` / `ret`** now use `Ty::is_subtype_of`; the exact comparison remains for `refine`/`assert.fact`.
* **`renumber`** rewrites the facts inside value types after the value table is complete; a dangling fact id still indexes `map` (as every operand id did before): the ids pre-pass of the verifier runs before any rewrite in compiled code.
* **`facts::produce`** under `debug_assertions`/`OXI_OWNERSHIP`: SG-3 asserts that a function the ownership model explained before is explained after; the clone of the function and the type graph are built only for functions that have a candidate.
* **Check mode** adds `assert.fact` after the `refine`, not at each use; harmless for facts that never go stale, wrong for S7's array facts (section 6).

## 6. What S6 and S7 must know

* S7: `edge_guard`/`guard_gives`/`const_satisfies` are `pub(crate)` in `verify.rs` for J3; the rules (b)-(d) go into `check_refine` after the carry-over test, where `InBounds` is refused today (F-4). F-6 for arrays (the per-loop resize bit set) must be checked at *each use* of an array fact, and `#check_facts` must assert at each such use. F-9 (`no_overflow`) is shared by the verifier and `erase_facts`. The bounds test of `array.get` is dropped where `erase_facts` reads `InBounds` off the index operand's type.
* S6: facts exist only in the split form; nothing of S5 touches `await`. `Model::entry_states` still refuses functions with `await`, and `ownership_ext::is_exempt` still exempts them and the poll/cancel bodies: nothing else is exempt.
* The `x !== null` shape (section 7, item 1) decides how much of the null-test gain the lowering's own `if` statements get.

## 7. Decisions the lead should take

1. **`if (x !== null)` is not a J1 guard (199 sites against 238 covered).** (a) Widen F-2 to see through `not` (one `Un { Not }` of an `is_null`, polarity flipped): small, but it grows the trusted base by a rule that is not in the spec. (b) Keep F-2 as specified and make the lowering branch on `is_null` directly with the targets swapped (`br_if isnull, else, then`): a lowering change outside S5 that changes opt-0 bytes (the `not` instruction disappears: only fuel lower, but a representation change with its own differential). Recommendation: (a) in S7 together with the J3 rules, because it is one line in `guard_gives` with the same proof.
2. **Integer facts are produced only in `#check_facts` builds.** Production would add refines nobody consumes before S7 (PG-8 had 0.02 of margin, and the first measurement of the producer with the extra analysis cost 1.035). Accept, or ask for them in production now.
3. **Opt 0 gets no facts** (it is "exactly what the lowering emitted", the reference of every differential).
4. **The producers run in the driver, not inside `opt::optimize`**, so the 40 existing tests of the optimiser keep their meaning; the cost is one more call in `compile_checked`.
5. **The remote builder volume** (section 3.9): the VPS root filled twice while I used `rb.sh` (my target volume reached 45 GB; the gate quick of 12 crates plus clippy rebuilds everything); I removed my own volume each time. `rb.sh` should print the volume size and stop at 20 GB, or the gate should be run locally.

## 8. Lead decisions (2026-12-17)

1. **`x !== null` guards (199 sites): option (a), in S7.** F-2 is widened to accept a branch on `not(is_null x)` with the edges swapped, together with the J3 work, with its own mutation tests (a `not` over a different value, a double `not`). Option (b) changes opt 0 bytes and is not taken.
2. **Integer facts in production only from S7: accepted.** They have no consumer before S7; `#check_facts` keeps exercising them.
3. **No facts at opt 0: accepted.** Opt 0 is the fast-compile level (D-67); it keeps v1 bytes.
4. **Producer in the driver after `opt::optimize`: accepted.** The optimiser's own tests keep their meaning; the SG-3 recheck covers the producer's output.
5. **Remote builder volume:** the lead caps the per-worktree target volume (it is recreated when it exceeds the cap) and keeps one remote run at a time; `gate quick` stays local.

Run-time effect as measured: fuel -0.44 % on the corpus, -0.10 % on the OxiPerf workloads (awfy_list -6.0 %), wall time within noise. This is the expected size for S5: most of 8.IR2's speed-up is in S7 (bounds facts) and in 8.Perf.
