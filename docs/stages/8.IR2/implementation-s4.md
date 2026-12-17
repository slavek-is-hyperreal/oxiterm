# 8.IR2 slice S4 "Effect table and Ownership verifier": what was done

Stage [8.IR2](spec.md) (OxiIR v2, owner decision D-65), slice S4, implemented against the accepted specification r14, on top of S3 ([implementation-s3.md](implementation-s3.md)). Branch `ir2-s4` (S3 plus `dev`). Author: Claude Sonnet 5.5 (implementation); review and the BAD ACTOR round are the lead's. S4 is a representation slice (spec 10.2): **the compiled Wasm is byte-identical to the compiler before the slice** (PG-1), nothing that runs changes.

## 0. Read this first: where S4 differs from the spec

1. **The extended checks report, they do not decide** (spec 11, S4 row). `verify_with` at `VerifyLevel::Ownership` runs the v1 count model (today's `opt::check_func`) on every function that is not exempt and returns its violations as errors; the extended checks (O-1 on every use, O-2, O-4/O-4b, V-ATTR-3) are returned by `ownership_ext::ownership_report` (`extended`) and become errors only at `VerifyLevel::OwnershipStrict`, which the mutation tests use and S6 will make the default for Ownership. The optimiser's skip decision is still v1's predicate (`Model::entry_states`).
2. **The `#final` rule O-4b is applied by the verifier's model only.** The optimiser's model never sees it (its decisions must not move). In the verifier the BA-P2d-01 check ("borrowed value passed to a call that can drop it") is relaxed for a value covered by a `#final` chain. Without that relaxation the 36 generated async thunk functions of the corpus (`async.spawn_poll.N`, `spawn_cancel`, `root_poll`, `root_cancel`, the shapes spec 8.4 O-4b names as its motivation) were reported by the v1 model.
3. **`#final` has no stored form.** `Field` carries no attributes and a printed attribute would change printed IR and the recorder keys, so `#final` is computed per module (`final_fields`: a declared field that no non-init `setfield` writes anywhere). A *type* attribute `#final(p, Variant.q)`, if a producer or a test writes one, must equal the recomputed set (V-ATTR-3, extended list). The "second `setfield.init` of one field of one object" and "an init after another use of the object" rules are checked per block (extended list).
4. **V-ATTR-2 is a Core rule** (spec 8.1), computed only when a function carries `#effects` (nothing in the compiler emits it yet): `alloc` needs ALLOC, `panic` needs TRAP, `host:<name>` is needed for every host interface a function or a callee uses, `loops` for a retreating edge, `recursion` for a call cycle (the last two have no bit; they are computed from the CFG and the call graph, `FuncEffects`). An absent attribute means "unknown" and is not checked.
5. **`VerifyError` has a `rule` field** (`""` for the v1 checks that have none; the rule id is shown by `Display` as `[O-2]`). `VerifyOptions` has a `level` field; the struct literals in `tests/ir2_s1.rs` (two) were extended with `..VerifyOptions::default()`, a mechanical change.
6. **Exempt functions**: `#async_poll` (`async_rt::ASYNC_POLL_ATTR`), names ending in `__cancel`, and functions with `await`, `refine` or `assert.fact` (the model does not explain them, as before). The generated thunks `async.*_poll.N` are not exempt: with O-4b they pass.
7. **`place.rs` is not switched to the table.** The S3 note said the table would enter as the legality condition of `Stack`/`Tee`; the S4 row names `opt` and cursor inference only, and the placement works on Wasm events (`E::Other` is any instruction), where an IR-level table has no key. Left for the slice that moves placement onto IR values.
8. **No `bitflags` dependency**: `Effects` is a hand-written `u32` newtype (the crate depends on `oxiscript-abi` only).

## 1. What S4 contains

| Spec item (row S4) | Where | State |
|---|---|---|
| `Effects`, `EffectInfo`, one table | `oxiscript-ir/src/effects.rs`: `op_effects` (a `match` without wildcard), `terminator_effects`, `TypeSet` (descriptors: none / all / one node / a borrowed reach row or callee summary, nothing allocated per query) | done |
| call summaries | `CallSummaries` in the same file: `CallGraphDrops` moved and renamed, same algorithm and same incremental protocol (`before_func`, `refresh_scc`, `update_func`), caps unchanged; `scan_func` reads `frees` and the call edge off the table | done |
| `opt` and cursor inference on the table | `Model::dangerous` and `invalidates_borrow` (used by `try_pair`, the cursor rules, `infer_cursors`) are one-line queries of `op_effects` | done |
| `check_func` moved into `verify` (Ownership level) | the model (`Model`, `step`, `entry_states`) lives in `oxiscript-ir/src/ownership.rs`; `opt::check_func`/`check_module` stay as the v1 predicate (many tests use them); `verify_with` at `Ownership` runs it through `ownership_ext::ownership_report` | done |
| extended: O-1 on every managed operand, O-2 on loads, O-4, O-4b, V-ATTR-3 | `oxiscript-ir/src/ownership_ext.rs`: forward dataflow of protected borrows (intersection at joins, invalidated by an operation whose `frees` reaches the type or that writes the source field, array or global) and a per-use aliveness test | done, report only |
| every `Op` has an entry (SG-4) | `op_effects` has no wildcard arm; `op_variant_index` is exhaustive; test `every_op_variant_has_an_entry` builds one instance of each of the 49 variants and checks `may_trap` => TRAP, `allocates` => ALLOC, `frees` is a subset of `dangerous` | done |
| V-ATTR-2 with its mutation test | `verify.rs::effects_attrs`, `effects::summarize_funcs`; `tests/ir2_s4.rs` | done |
| split-generated poll/cancel bodies exempt | `ownership_ext::is_exempt` | done |
| SG-3: every function a pass changed is checked after the pass | `opt::optimize_with_cursors` re-runs the model on every function it changed (debug builds, the test harnesses, `OXI_OWNERSHIP=1`; off in release as `slotcheck` is); the harness runs the whole compiler output (opt 0 = the lowering, opt 1 = after the optimiser) through `ownership_report` | done |

## 2. The gate, shown

Base for every comparison: the S3 head (this branch before S4, a detached worktree, removed afterwards); both trees built with the same flags, debug, `CARGO_INCREMENTAL=0`.

### 2.1 PG-1: byte identity

| Oracle | Result |
|---|---|
| `ir2_diff` driver, full matrix (97 programs, opt 0/1 x device/web/server x plain/metered x reuse/noreuse, 2328 compilations, length and 128-bit hash of the linked Wasm) | **2328 of 2328 identical** to the base manifest (run on the first S4 tree and again on the final tree), 0 text round-trip failures |
| recorder (`oxiscript-wasm` feature `ir2-diff`, the suites of `oxiscript-lower`, `-wasm`, `-hostio`, `-cli`: 11 310 compilations at base, 11 318 at S4) | **7851 of 7851 common keys identical**, 0 different, 0 keys with two results at either side; 0 base-only keys; 8 new-only keys, all from the new test `lowering_shapes_under_the_ownership_level` (4 programs x 2 opt levels) |

The recorder was run once, on the tree before the last review edits; those edits (rule ids, O-4b per-root count, the SG-3 re-check after `array_literals`, tests) touch the verifier side and a debug-only assertion, not the IR the optimiser produces; the final-tree harness run above confirms the bytes.

### 2.2 SG-4 and the table against v1

* `every_op_variant_has_an_entry`: the 49 variants, `may_trap` implies TRAP, `allocates` implies ALLOC, `frees` is a subset of `dangerous` for every type of the function.
* **The table reproduces v1's predicates**: `ownership::v1_oracle` is a copy of v1's `Model::dangerous`, `invalidates_borrow` and `CallGraphDrops::scan_func`; on every function of every compiler output of the harness (194 modules at opt 0 and 1, device, plain) and of the programs of `oxiscript-ir/tests/programs`, for every operation and every distinct managed type of the function (plus one scalar type): **1 549 632 answers compared, 0 differences** (and the direct call summary bits of every function equal).
* The table is sensitive: removing `dangerous` from `clone` or from `array.push` (done once by hand) fails `the_table_reproduces_the_predicates_of_v1` and `every_barrier_of_the_table_keeps_a_protecting_retain`.
* Effect miscompilation tests (spec 3.6): `every_barrier_of_the_table_keeps_a_protecting_retain` has one case per barrier (`release`, non-init `setfield`, `array.set`, `array.push`, `array.pop`, `global.set`, a call whose summary reaches the type, an import call, `call_closure`, `clone`, `is_unique`) of the shape `retain n; <op>; use n; release n` and checks that opt 1 keeps the retain, plus a control (`const`) where the pair is removed. This checks the optimiser's *decision*; the run-time opt-0/opt-1 differential of the existing suites (BA-P2c cycle `array.push`, BA-P2d-01 `ba_p2d_generated_single_owner_chain_walks`, `perf_8perf`) is the check that a wrong decision would show. They ran unchanged and pass.

### 2.3 SG-3 and the Ownership level on the compiler's output

The harness (with `OXI_IR2_OWN_OUT=<file>` set; not in a plain `cargo test`) runs `ownership_report` on every compiler output of the matrix at opt 0 (the lowering) and opt 1 (after the optimiser), device, plain: **194 modules, 7794 functions checked, 128 exempt (split-generated bodies and the pre-split/fact forms), 0 errors of the v1 model at both levels, 0 extended reports** on the corpus. In debug builds, the test harnesses and with `OXI_OWNERSHIP=1` the optimiser re-checks every function it changed (pair elision, cursor inference, array literals): no assertion fired in any suite.

**The report the S4 row asks for** (spec 11: every function that violates only the new checks): in the corpus there is none. Before rule O-4b was applied to the verifier's model, 36 generated async thunks (`async.spawn_poll.N`, `spawn_cancel.N`, `root_poll.N`, `root_cancel.N`) were reported by the v1 model; with O-4b they pass, as the spec predicts. The one lowering shape the extended checks reject is L-1 (`ir2_s4_ownership.rs`: `struct N { c: N | null; v: i32 }`, `struct B { n: N }`, `b.n.c.v = 1`): O-2 in the function that does the write, 3 reports per opt level; the index-of-call-result, derived `equals` and class chain programs give none. No entry blocks S6 beyond L-1.

### 2.4 PG-8 compile time

Debug build, pinned to one core (`taskset -c 3`), the S3 head and the S4 tree alternating, five runs each, medians (S3's method): **corpus driver 41.8 s -> 41.3 s, ratio 0.99; `f1_frames` 34.6 s -> 34.7 s, ratio 1.00** (runs 41.9, 41.8, 40.3, 41.7, 42.5 s and 40.7, 42.1, 39.9, 41.5, 41.3 s; `f1_frames` 34.5 .. 35.2 and 34.3 .. 35.8 s). This is per slice, against the S3 head; the S3 figure against v1 (1.13 corpus, 1.10 `f1_frames`) is unchanged by S4, so the cumulative margin to 1.15 is as S3 left it. The optimiser re-checks changed functions in a debug build (the measured trees did it); the summaries and the table add no allocation per query. No ownership pass runs in a release build.

### 2.5 Native w2c2 sample of generated modules (lead decision after S3)

`oxiscript-native/tests/s4_generated.rs`: 40 modules of the generated scalar OxiIR (`oxiscript-wasm/tests/common/gen.rs`, 3 exported functions each), opt 0 and 1, v1 and v2 pipelines, `fuel: on`: 160 native builds, 960 calls scripted (one script per call, 4 argument sets per function from the edge constants), **672 compared**: the v1 and v2 transcripts equal on wasmi and on native, the v2 native transcript equal to the wasmi one (`compare`, including the 300 calls that trap, whose trap line is part of the transcript), fuel on native never higher with v2, 0 dearer. 288 calls (functions the native driver does not export) were skipped and are counted. Result `ok` in 261 s (release).

### 2.6 Where the time went: local and remote (lead's request)

| Run | Local (i5, 2 jobs) | Remote (rb.sh, 6 cpus) | Faster |
|---|---|---|---|
| five packages, `cargo test ... --no-fail-fast` | 2035 s of test time in `gate quick` (ir 5, runtime 97, wasm 139, lower 1404, cli 389) plus builds; the first full run of the same suites took about 50 min | **1049 s** run, 1058 s with the rsync of the code (warm target volume: `RB_KEEP_TARGET=1`) | remote, about 2x on test time, 3x with builds |
| clippy, 5 packages, `--all-targets -D warnings` | not run locally | 66 s | remote |
| `ir2_diff` full matrix | 630 s | not run (needs the base manifest, which is local) | local only |
| native w2c2 tests | local only (needs the w2c2 source) | not run | local only |

The remote half of a race (same command at the same time) did not happen the first time: `rb.sh` refused with "not enough space (21G < 30G)" (its threshold, since lowered); the local run of that attempt was killed. The remote run above was started after the local `gate quick` had already finished, so it is not a simultaneous race: the table compares the two runs of the same suites on the same commit, with different job counts (2 local, 6 remote). Results are identical: local first full run 1436 passed, 0 failed, 81 ignored; remote 1438 passed, 0 failed, 81 ignored (the two extra tests are the ones added after the local run).


## 3. Tests and commands

All per package, `CARGO_BUILD_JOBS=2`, `ulimit -c 0`, `TMPDIR` and `CARGO_TARGET_DIR` on the pool, `nice -n 19`.

| What | Command | Result |
|---|---|---|
| IR unit and integration tests (effect table, Ownership level, mutation tests per rule) | `cargo test -p oxiscript-ir` (new: `tests/ir2_s4.rs`, 14 tests) | ok |
| the Ownership level on lowered programs, the L-1 shape | `cargo test -p oxiscript-lower --test ir2_s4_ownership` | ok |
| harness, full matrix against the S3 manifest, ownership pass, table against v1 | `OXI_IR2_DIFF_OUT=.. OXI_IR2_DIFF_BASE=<S3 manifest> OXI_IR2_OWN_OUT=.. cargo test -p oxiscript-lower --test ir2_diff -- --nocapture` | 2328 of 2328 identical, 7794 functions, 0 errors |
| recorder | `OXI_IR2_DIFF_DIR=.. cargo test -p oxiscript-lower -p oxiscript-wasm -p oxiscript-hostio -p oxiscript-cli --features oxiscript-wasm/ir2-diff --no-fail-fast` in both trees, compared by key | 7851 of 7851 identical |
| package suites | `cargo test -p oxiscript-ir -p oxiscript-lower -p oxiscript-wasm -p oxiscript-runtime -p oxiscript-cli --no-fail-fast` | 1438 passed, 0 failed, 81 ignored |
| gate | `scripts/oxiscript-gate.sh quick` | GREEN (every step ok, 4225 s) |
| native | `cargo test --release -p oxiscript-native --no-fail-fast` with `OXI_W2C2_SRC`, `OXI_REQUIRE_W2C2=1`, `OXI_NATIVE_HOST_LIB` | `oxiscript-native` complete: 134 passed, 0 failed, 4 ignored (the ignored ones are measurements), 271 s with a warm build |
| clippy, docs | `cargo clippy -p oxiscript-ir -p oxiscript-wasm -p oxiscript-lower -p oxiscript-native -p oxiscript-cli --all-targets -- -D warnings`, `node scripts/check-docs.mjs` | clean (clippy 1.100); `check-docs: ok` |

Test changes that are not additions: `tests/ir2_s1.rs` (two `VerifyOptions` literals got `..VerifyOptions::default()` because the struct has a new field; no assertion changed), `oxiscript-lower/tests/ir2_diff.rs` (the ownership pass, active only with `OXI_IR2_OWN_OUT`). No existing test was weakened or re-blessed.

To repeat the gate: `git worktree add --detach <dir> <S3 head>`; in both trees run the harness and the recorder as above; `python3` over the `rec-*.tsv` files compares them by key (column 1) and result (column 2).

## 4. Risky spots for the BAD ACTOR round

* `TypeSet::contains` of `All` is true for any *managed* type; callers must first resolve the type to a node (`dangerous_for`, `frees_ty` do). An unmanaged type is in no set (v1: `node_of_ty` is `None` returns false before the match, also for `call_closure` and unknown callees).
* `Model::with_finals` (O-4b) is used by the verifier only. If the optimiser ever uses a model built with it, its decisions change.
* The extended dataflow stops after `64 * blocks + 64` block visits as a guard; the sets only shrink, so the guard is not expected to bind.
* `summarize_funcs` is a naive fixpoint (quadratic worst case); it runs only when `#effects` is present.
* The extended checks have not been validated against hand-written IR other than the corpus and the mutation tests; a false negative there is a missed report, never a changed result.

## 5. What S5 and S6 must know

* S6 makes the extended checks mandatory: switch `OwnershipStrict` on for non-exempt functions and fix the shape listed in section 2.5 first (L-1).
* `Model::covered` implements O-4b with `c >= k + 1` for a root consumed `k` times by the instruction.
* `refine` is not RC-modelled (the model refuses a function with `refine`, as before); S5 must extend `Model` so a `refine` aliases its operand (O-6) before functions with facts can be verified.
* Summaries propagate `frees` only; the other bits of `Effects` are not summarised across calls except in `summarize_funcs` (V-ATTR-2).

## 6. Decisions the lead should take

1. **O-4b only in the verifier's model.** The optimiser's model is unchanged (PG-1). If S6 wants the optimiser to use `#final` chains too, that is an 8.Perf change with its own differential.
2. **`#final` has no printed form** (section 0.3). S6 can add one (a type attribute `#final(...)`, checked by V-ATTR-3 as built here) if a producer needs it.
3. **The remote half of the local/remote race** did not run as a simultaneous race (section 2.6).

## 7. Lead decisions (2026-12-17)

1. **O-4b only in the verifier's model: accepted.** The optimiser keeps the v1 model so S4 stays byte-identical (PG-1). Letting the optimiser use `#final` chains is an 8.Perf item with its own differential and fuel gate.
2. **No printed form of `#final`: accepted.** It is recomputed from the module, which V-ATTR-3 needs anyway. A printed attribute is added only when a producer needs it (S6 or later), together with a printer/parser round-trip test and a recorder key note.
3. **`place.rs` stays on Wasm events: accepted.** The S4 row names `opt` and cursor inference only.
4. **Extended checks report-only until S6: as specified.** S6 makes `OwnershipStrict` the default for non-exempt functions after fixing L-1; any new shape it rejects goes to the lead.
5. **Exemptions** (`#async_poll`, `*__cancel`, functions with `await`/`refine`/`assert.fact`): accepted for S4. S5 must extend `Model` for `refine` aliasing (O-6) before it removes the `refine`/`assert.fact` exemption; S6 removes the async exemptions. The BAD ACTOR round checks that no exemption survives past S7 without a written reason.
6. **Local/remote timing:** not a simultaneous race; the numbers in 2.6 are kept as indicative only (remote about 2x on test time). S5 runs the race properly (same commit, warm targets on both sides).
