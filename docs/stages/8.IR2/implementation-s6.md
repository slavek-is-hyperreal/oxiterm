# 8.IR2 slice S6 "Async in the IR": what was done (WIP, gate not met)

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

