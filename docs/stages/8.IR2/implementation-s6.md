# 8.IR2 slice S6 "Async in the IR": what was done

Stage [8.IR2](spec.md), slice S6, on top of S5 plus `dev` (branch `ir2-s6`). **State: the port is done and proven identical; making the Ownership verifier mandatory is blocked by shapes outside the corpus (section 4). Reported to the lead.**

## 1. What exists

| Item | Where |
|---|---|
| lowering emits the `await` terminator and `#async_body(cancel, AF_f, defers, p0, ...)` | `oxiscript-lower/src/async_expr.rs` (`park_marker`), `async_fn.rs` |
| `split_async` (port of `async_split.rs`, identical output), input check A-1..A-4 (`check_presplit`), error type `SplitError` (OXS-E0700 in the driver, never a panic) | `oxiscript-ir/src/async_split.rs` |
| the in-lowering split behind `LowerFlags::async_split` (`Lowering`; default `Ir`; `Presplit` stops before the split, module attribute `#form(presplit)`); env `OXI_ASYNC_SPLIT=lowering|presplit|both` (`both` compiles every program both ways inside `compile_checked` and panics on a difference in printed IR or Wasm) | `oxiscript-lower/src/driver.rs` |
| builder `Fb` and `getf/setf/kint/load_field/fn_ty/field_ty`, `async.cancel_children`, `async.run_defers` moved to the IR crate | `oxiscript-ir/src/build.rs`, `async_rt.rs` |
| V-ASYNC-1 (poll signature `(ref AF) -> i32`) and V-ASYNC-2 (`#uncharged` names blocks of `#async_poll` functions) | `verify.rs` |
| L-1 (`LowerFlags::l1`, `OXI_L1=0` = pre-S6): retain the borrowed parent of a hop whose field type reaches the parent's type, release by `finish_place` | `oxiscript-lower/src/place.rs` |
| exemptions: only `#async_poll` and `*__cancel` remain (reason: the homing invariant, spec 5.3); functions with `await` are no longer exempt | `ownership_ext.rs` |
| compiler verifies at `OwnershipStrict` | `driver.rs` (`compile_checked`), `laws.rs` |

## 2. Gate numbers (this commit)

* **Port differential, corpus** (`ir2_diff`, full matrix, opt 0/1 x device/web/server x metered x noreuse, 2328 compilations): manifests of S5 head (facts on, facts off) and of this tree, with L-1 on and with L-1 off, facts on and off: **0 differences in 2328 of 2328** (byte-identical linked Wasm; the manifest also holds the text round trip). The in-lowering arm is the same code as S5, `OXI_ASYNC_SPLIT=both` additionally compares printed IR and Wasm inside the compiler.
* **`OXI_ASYNC_SPLIT=both` over `cargo test -p oxiscript-lower -p oxiscript-cli`** (remote): **8456 compile pairs, 546 of them with async bodies, all identical** (printed text and Wasm); no panic from the differential.
* **`ir2_gen_async`** (`tests/ir2_s6_gen_async.rs`, generator in `tests/common/gen_async.rs`): 40 programs (default 120) x opt 0/1, 80 compilation pairs identical, 40 wasmi runs with equal logs and 0 leaks, 3702 await sites. Native w2c2 version `oxiscript-native/tests/s6_generated.rs` written, not yet run.
* Ownership on the corpus: 7794 functions checked, 128 exempt (64 poll, 64 cancel), 426 async runtime functions checked through O-4b, 0 model errors, 0 extended reports, at opt 0 and 1, **strict**.
* Mutation tests A-1 (6), A-2 (3), A-3 (4), A-4, malformed ids, V-ASYNC-1/2 (`tests/ir2_s6_async.rs`, 10 tests, ok); L-1 shapes verified strict (5 programs incl. recursive `N`, closure-reaching, array-of-recursive, 39-deep chain); without L-1 the recursive nested write is refused (`ir2_s4_ownership.rs`).
* L-1 fuel test `perf_8perf::l1_changes_only_the_fuel_of_recursive_nested_writes` written, not run. On the corpus the Wasm with L-1 equals the Wasm without it (no corpus program has the shape).
* clippy 1.100 `-D warnings` on ir, lower, native: clean. `cargo test -p oxiscript-ir` ok.

## 3. Not done

PG-8, native w2c2 run, `gate quick`, native suite, check-docs, IR-origin records for 8.Direct (row S6 last item), the remaining remote failures below.

## 4. BLOCKER for the lead: shapes the mandatory Ownership level rejects

With `OwnershipStrict` in `compile_checked`, 11 existing tests fail (`bad_actor_release075`, `bad_actor_8n_slice3`, `rust_bindgen_e2e`, `bad_actor_link*`-style tests: everything that links Rust crates with callbacks). All messages are **model (O-1) errors, not the extended rules**:

* `@CompiledRegex_visitMatches`, `@IntBag_forEach/mutateEach`, `@visitStrings`, `@visitI32`: `consume: %p consumed at count 0` + `leak at ret`: a **borrowed `fn` parameter passed to an `oxi:rt` bridge import**, which the model counts as consumed (`ownership.rs` import rule: every `fn` argument of an import is consumed).
* `@sortBy`, `@filterBy`, `@binarySearchBy` (std/array generics instantiated in the bindgen tests): `release of %v3 at count 0`.

These functions are skipped by the v1 optimiser, so today nothing checks them. Making them pass means changing the model (or the lowering of bridge callbacks), which I did not do (the task says: stop and report). Options: (a) fix the lowering to retain a borrowed `fn` before passing it to a bridge import; (b) exempt functions that pass `fn` to an `oxi:rt` import, with a written reason; (c) keep `Ownership` (model) non-mandatory and make only the extended rules mandatory. Also `async_a3::a_function_with_thousands_of_awaits...` failed its 60 s limit on the remote run under `OXI_ASYNC_SPLIT=both` (two compilations per program, 30000 awaits refused after 63 s); the plain timing is measured in section 5.

## 5. PG-8 and the cost found on the way

Shape of the S6 row (300 awaits, `tests/pg8_awaits.rs`, debug build, median of 7, one tree after the other, same machine): base (S5 head) 0.665 s, S6 0.685 s (**1.03**); 3000 awaits 6.40 s against 6.58 s (**1.03**). The first measurement gave 9.3 s at 3000 (1.46): the new V-ASYNC-2 check looked every `#uncharged` name up in the block list linearly (a poll function with 3000 awaits has thousands of names and tens of thousands of blocks, run twice per compile); a label set made it linear. `split_async` itself takes 0.84 s at 3000 awaits (about as much as the in-lowering split). The strict Ownership pass costs about 60 ms there. The cumulative PG-8 against v1 (S5 left 1.137 on the corpus) is not re-measured: the corpus driver was not timed in this run.

The 30000-await refusal of `async_a3` (limit 60 s) must be re-timed without `OXI_ASYNC_SPLIT=both` and after the label fix (the 640 s run above had the quadratic check and a double compile).


## 6. Lead decisions (2026-12-17) and what came of them

**1. The 11 failing tests: a model error, not a memory error (option d).**
* (a) The ABI: the closure of an `oxb_*` bridge export is **borrowed** for the call. `oxi-bindgen` `OxiFn<'a, ..>` has no `Drop` and never releases the closure ("alive for `'a`, guaranteed by `eval_args`/`hold`", `callback.rs`), and the lowering passes the caller's borrowed value without a retain. `ir.md` 4 and `abi.md` 5.4 say a `fn` argument of a **host** import is consumed (the host keeps it); the model applied that to the bridge imports too.
* (b) Runtime: `rust_bindgen_e2e` (4 tests, among them `handles_deinit_no_leak_and_flat_memory_and_debug_poisoning` and the native-Rust differential) and the whole 5-package suite run clean (192 test binaries, 0 failed) with the debug runtime (`stale_object`, `live_objects` after `collect_cycles` + `deinit`), so there is no double release and no leak.
* (c) `sortBy`, `filterBy`, `binarySearchBy` are the generic wrappers of `rustlib/oxi_algo.oxs` (bridge calls with a comparator), not `std/array`: the same cause, the same fix, no separate double free.
* Fix: `Model::with_bridge_borrows` (verifier only, used by `ownership_report`): a `fn` argument of an import of module `oxi:rt` whose field starts with `oxb_` is a borrow. The optimiser's model is untouched (bytes unchanged, PG-1; those functions stay skipped by the optimiser as before). Tests `oxiscript-ir/tests/ir2_s6.rs`: a borrowed `fn` forwarded to a bridge export is accepted; an owned one must still be released (a missing release is a leak); a scheduler import (`oxi_sched_spawn`) given a borrowed `fn` is still rejected (O-1, consumed at count 0).

**2. Where "mandatory" runs.** `compile_checked` called the strict level in every build, release included. Measured (debug build, five runs, medians, pinned core, S5 head as base; base 36.5 s): strict on 1.074, strict off 1.036 (before the fix below). Cumulative against v1 with S5's 1.137 would be 1.22 / 1.18, over the 1.15 limit. Cost found in the off arm: L-1's `type_reaches` walked the type graph with a linear lookup of every type name on each nested field write; with a per-lowering cache and the existing name index the off arm is **0.979 of the S5 head** (cumulative 1.113). The origin recorder (always on at first) cost 1.12 on `f1_frames`; it is now an option (`record_origins`, off by default). **Decision recorded:** the strict Ownership level is mandatory in debug builds, in every test and gate run and with `OXI_OWNERSHIP=1` (`driver::ownership_level`), the same switch as the optimiser's SG-3 recheck; a release compile does not run it unless asked. See section 7 for the final numbers.

**4. IR origins (spec 7.3, row S6).** In scope, done: `oxiscript_wasm::origin` (`FuncOrigins`, `Origin::{Inst, Term, Glue}`), recorded by the v2 emitting pass when `CompileOptions::record_origins` (`Options::record_origins`, `CompileOutput::ir_origins`). Deviation, with its reason: ranges are in **Wasm operators, not bytes**, because the linker re-encodes call, global and type indices of program bodies (the bodies grow by LEB bytes: the first byte-based test failed on `init.globals` 755 -> 757), while the operator sequence is unchanged, so operator numbers survive linking and are what the meter walks. The sub-arms of one instruction (`array.push` fast/grow) are not subdivided: 8.Direct finds them from the operators of the instruction's range. Valid for the unmetered module (`instrument_fuel` adds code); v1 pipeline records nothing. Test: `ir2_diff` with `OXI_IR2_ORIGINS=1` checks that every program function's ranges tile `0..ops` and equal the operator count of its body in the linked module.

## 7. PG-8, compile time of the corpus driver (final numbers)

Debug build, `ir2_diff` reduced matrix, pinned to core 3 under the measurement lock, S5 head (detached worktree) against this tree, alternating, five runs, medians (s). Strict arm = `OXI_OWNERSHIP` unset (debug default: strict on); off arm = `OXI_OWNERSHIP=0` (what a release compile does).

| Arm | median | ratio to S5 head |
|---|---|---|
| S5 head | 36.54 | 1.000 |
| S6, strict off (release behaviour) | 37.07 | 1.014 |
| S6, strict on | 38.40 | 1.051 |
| `f1_frames` (no lowering), strict irrelevant | 31.9 vs 31.8 | 1.004 |

Earlier runs of the off arm gave 0.979 and 0.983 (the machine's run-to-run spread is about 3 %). Cumulative against v1 (S5: 1.137): off **1.11 to 1.15**, strict on **1.195**. After the owner's decision of 2026-12-17 the PG-8 limit for opt 0/1 is **2x v1** (D-67 amended on `dev`, merged here), so both arms are inside it with a wide margin. Where the increase comes from: the per-slice growth (S6 against S5 +1.4 % off, +5.1 % strict) is the strict Ownership pass (+3.6 %: type graph, call summaries, the count model and the extended checks over every function) and, in the off arm, `split_async` plus the L-1 bookkeeping (about +1 %, inside the spread); the first measurement of L-1 was +3.6 % until `type_reaches` got a cache (sections 2 and 6), and the origin recorder was +12 % until it became optional.

**Strict level in every build?** Not adopted. With the new limit it would fit (1.195 of 2.0), but the level checks the compiler's own output: a false positive of the checker would turn a valid user program into `OXS-E0702` in a release build, while in debug builds, tests and the gate the same finding shows up where it can be fixed. It stays as in ac8ec14 (debug, tests, gate, `OXI_OWNERSHIP` set and not `0`). The lead can flip `driver::ownership_level` to always-on at the cost measured above (+3.6 %).

## 8. Final gate state (commit of this document)

* `scripts/oxiscript-gate.sh quick` (local): every test step green (syntax, abi, canvas, hostio, ir, rc, runtime, check, wasm, lower 1858 s, cli, playground, runtime-bench, perf); the clippy step failed on two lints of this slice (a `?` rewrite in `ownership.rs`, an unneeded `mut` in `origin.rs`), fixed afterwards; clippy 1.100 `-D warnings` over the gate's 13 crates is clean; the touched crate `oxiscript-ir` tests were rerun, the rest are unchanged by the two-line fix.
* Remote `cargo test -p oxiscript-ir -p oxiscript-lower -p oxiscript-wasm -p oxiscript-runtime -p oxiscript-cli --no-fail-fast`: 192 test binaries ok, 0 failed (includes the 30000-await refusal test, within its 60 s limit, and the 11 tests of section 6).
* Native (`cargo test --release -p oxiscript-native`, w2c2): 138 passed, 0 failed, including `s6_generated` (12 generated async programs x opt 0/1, 24 modules identical between the splits, 24 native builds, 24 transcripts equal to wasmi, 590 log lines, native fuel 6 998 504 against 6 998 504, 0 dearer).
* L-1 fuel test: 576 program runs, 538 calls, fuel 782 936 835 on both sides; no corpus program has the recursive-write shape, so the pairs are 0 on the corpus. The pre-S6 lowering is refused by the strict level on that shape, so its fuel cannot be compared per program; L-1 adds one retain/release pair per borrowed reaching hop.
* `node scripts/check-docs.mjs`: ok.

## 9. Lead decisions (2026-12-17)

1. **Bridge `fn` arguments are borrowed in the verifier model: accepted.** The runtime leak and stale-object checks are clean and the bridge type has no `Drop`, so the model was wrong, not the code. The rule keys on the `oxb_*` import prefix; this is a convention, so the BAD ACTOR round must try a bridge import that keeps its `fn` and check that the IDL or the bindgen output cannot produce one under that prefix. Moving the fact from the name into the import's declaration (an IDL or bindgen attribute) is the preferred follow-up if the round finds the convention fragile.
2. **Strict ownership in debug, tests, gates and `OXI_OWNERSHIP`, not in every release build: accepted.** A false alarm of the verifier must not break a correct user program. The gate and the test suites run it on the whole compiler output.
3. **IR origins in Wasm operators, off by default: accepted** (byte offsets move in the linker; the operator sequence does not).
4. **PG-8:** within the amended limit (2x, D-67, 2026-12-17); every increase is explained above.
5. `gate quick` clippy findings were fixed after the run; the GitHub gate is the re-run.
