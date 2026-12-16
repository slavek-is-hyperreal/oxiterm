# 8.IR2 slice S2 "Placement in the IR": what was done

Stage [8.IR2](spec.md) (OxiIR v2, owner decision D-65), slice S2, implemented against the accepted specification r14, on top of S1 ([implementation-s1.md](implementation-s1.md)). Branch `ir2-s2` (from `dev`). Author: Claude Sonnet 5.5 (implementation); review and the BAD ACTOR round are the lead's.

## 0. Read this first: where S2 differs from the spec

1. **`place_wasm` does not decide on the IR before emission (spec 4.3).** It reads the decisions of the byte peephole off a first emission in v1's shape (every value in its own local) and states them per IR value as a `Place`; the code generator then emits a second time from the placement. Reason: the shape of the code an operation emits (how often it reads an operand, the raw locals `arith`, `divrem` and `shift` take, `set d; get d` inside one instruction, the order of `moves`) is the code generator's, spread over 1100 lines; a hand-written profile per operation would be a second description to keep in step with it, and the byte oracle of this slice would find every slip only one function at a time. S3 has to replace the derivation (an emission profile per operation, or the temporaries as pseudo-values) before `peephole.rs` can go; the `Place` type, the `Body` that carries a placement out and `layout::order` are what S3 builds on. This is the point the lead has to rule on.
2. **The byte-identity of S2 is guaranteed by a self-check, not by `place_wasm`.** `gen_func` uses the body emitted from a placement only when the bytes it ends at (after the byte peephole restricted to the code generator's temporaries) are exactly the bytes v1 ended at (the full peephole on the first emission). Otherwise the first emission with the full peephole is used, which is v1. So a defect in `place_wasm` or in `Body`'s skip and retract logic **lowers coverage and cannot change the output**; reviewers should audit that logic for coverage, not for correctness. The gate that tests the placement is therefore not the byte comparison alone but section 2.3: how many functions are emitted from a placement and how many rewrites the byte peephole would still make on the locals of IR values. The self-check goes away with the v1 path in S3.
3. **The gate "zero peephole rewrites on IR-value locals" holds for 94.3% of the functions, not for all, and that is not met as the spec states it.** v1's byte peephole has a round cap (at most 4 rounds); it binds in 5.7% of the functions (2688 of 47472) and in those v1's own output is not a fixpoint of its own peephole (a `set t; get t` pair, a `get x; drop` pair are left undone). Zero rewrites and byte identity cannot both hold there, and byte identity was chosen: in 1524 of the 2364 cap-hit functions that were emitted from a placement nothing is left over, in 840 the unrestricted byte peephole would still rewrite IR-value locals (1464 rewrites; it is kept from doing so), and in 324 the placed bytes differed from v1's and the function took the old path. In addition 12 functions with the cap not bound take the old path for reasons that are not explained (7). The numbers are in 2.3 and 2.4.
4. **`Place` alone does not describe everything.** A code-generator temporary that is a copy or a constant (rules A and D hold for any local written once) and an IR value that is a copy of such a temporary go through `Placement::extra` as (local, `Act`) pairs; `Place::Drop` has a variant `DropKeep` that is only an `Act` (v1 left the `drop` behind its push when the cap stopped the peephole). In S3 the temporaries become pseudo-values and `extra` disappears.
5. **`layout::order` takes the `Layout` and returns a `Result`** (`order(f, &Layout) -> Result<Vec<BlockId>, String>`), because the structuring has a depth limit (`MAX_DEPTH` = 300, an error for a deeper function) and needs the switch plans. `layout::layout(f)` bundles `analyze`, the plans and the forced labels. The spec's `place_wasm(f, order, fx)` has no `fx` (the effect table is S4) and no `order` (the derivation does not need it).
6. **Only `opt >= 1` places anything** (the peephole runs only there); at opt 0 every value is a `Slot` and the code generator emits as before.

## 1. What S2 contains

| Spec item (section 11, row S2) | Where | State |
|---|---|---|
| `layout::order` moved from `cfg.rs` to the IR | `oxiscript-ir/src/layout.rs` (`Cfg`, `analyze`, `layout`, `SwitchPlan`, `brif_shape`, `order`); `cfg.rs` of `oxiscript-wasm` deleted; `func.rs` takes the structure from `layout`, the arms of `br_if` from `brif_shape` and, in debug builds, asserts that the blocks it emits are exactly `order` (`func.rs`, every debug test checks it) | done |
| `Place` | `oxiscript-ir/src/place.rs` (`Remat`, `Stack`, `Tee`, `Alias(ValueId)`, `Slot`, `Drop`) | done |
| `place_wasm` reproduces the peephole's decisions | `oxiscript-wasm/src/place.rs` (`place_wasm`, `acts`), decisions from `peephole.rs` (`run`, `Decisions`, `Dec`) | done, derivation differs from the spec (0.1) |
| codegen emits from `Place` with one local per `Slot` value | `func.rs` (`gen_func`: first emission, decisions, second emission from the acts, self-check; `emit`), `body.rs` (`Act`, `Body::get`/`set`: alias, constant, stack, tee, drop) | done; local numbering and declarations exactly as in v1 (the declared locals of removed values stay, as with `reuse_locals = false` in v1) |
| byte peephole keeps running for what the IR does not see | `Body::peephole_temporaries`: the peephole on the placed body with the locals of IR values opaque | done |
| gate | section 2 | **byte identity met** (2328 of 2328 compilations, 6410 of 6410 recorder keys); **zero IR-value rewrites not met** for the cap-hit functions and 12 unexplained ones (0.3, 7): the lead has to rule on it |

## 2. The gate, shown

### 2.1 Instruments, committed first

Commit `d6228c7` (instruments only, no change of output) is the pre-S2 compiler for every comparison: the byte peephole writes statistics per function (`peep-<pid>.tsv` with `OXI_IR2_DIFF_DIR`: rounds, whether the 4-round cap bound, rewrites on IR-value locals and on temporaries, cross-class copies, rules B/C on multi-written locals), and the corpus driver `ir2_diff` has a `reuse_locals = false` dimension (`oxiscript_lower::Options::reuse_locals`, rows `...|noreuse`): matrix opt 0/1 x device/web/server x plain/metered x reuse on/off = **2328 compilations of 97 programs**. The base is a detached worktree of that commit (removed afterwards with `git worktree remove`).

Findings of the instruments over the base (47472 function bodies of the matrix at opt 1) that shaped the design: the 4-round cap binds in 2688 (5.7%); the peephole copies an IR local into a temporary or the reverse in 1104; the coupling "a temporary's A/D delays an IR-value B/C" occurs in 12 bodies. (The counter for rules B and C on locals written more than once also counted temporaries, so it says nothing about IR values; the answer is the final run: no function was declined because a decision covered only some writes of a local.)

### 2.2 Byte identity

| Check | Result |
|---|---|
| corpus driver, final tree against the base manifest (2328 compilations, with `reuse_locals` on and off) | **0 differences** (`compared 2328 entries against the base manifest, 0 differences`); 0 refused; 0 text round-trip failures |
| recorder over the test suites of `oxiscript-lower`, `oxiscript-wasm`, `oxiscript-hostio`, `oxiscript-cli` (feature `ir2-diff`), base and new | see 2.4 |
| the debug assertion `layout::order` = emitted block order, over every debug test and the recorder run | no failure |

These comparisons hold by construction wherever a function takes the old path (0.2); what tests the placement is 2.3.

### 2.3 What the placement covers (the second half of the gate)

Over the full matrix (47472 function bodies at opt 1), from the recorder of the final tree:

| Class | Functions | Share | Unrestricted byte peephole would still rewrite IR-value locals |
|---|---|---|---|
| emitted from a placement, v1 cap not hit | 41988 | 88.4% | **0** |
| nothing to place (no decision on any IR value) | 2796 | 5.9% | 0 |
| emitted from a placement, v1 cap hit | 2364 | 5.0% | 840 functions, 1464 rewrites (they are `set x; get x` and `get x; drop` pairs v1's cap left undone) |
| placement declined by the self-check (the bytes differ from v1's) | 324 | 0.7% | all cap-hit functions; v1 bytes kept (67452 rewrites on IR locals, the v1 path) |
| a decision could not be carried out / the decisions do not describe the rewrite | 0 | 0% | |

So 94.3% of the functions have **zero** rewrites left for the byte peephole on IR-value locals, and every function where something is left is a function in which v1's own round cap bound (2688 = 2364 + 324, all of the cap-hit functions). In the placed bodies the byte peephole now runs with the locals of IR values opaque (otherwise the 840 functions above would be rewritten *more* than v1 rewrote them and the bytes would differ); the figures in the last column come from an extra unrestricted run that only the `ir2-diff` feature makes.

The same classes on the reduced matrix and per reason were tracked while developing: the first version of the placement covered 86%; the gains came from carrying out the skip of an aliased copy, a stack of values waiting on the operand stack (`set a; set b; get b; get a`), reads that a later copy takes back, `Drop` that keeps its `drop` (`DropKeep`), copies of IR values into temporaries, and the quadratic `bounds` bookkeeping (a pop instead of a `retain`).

### 2.4 Recorder over the test suites

The test suites of `oxiscript-lower`, `oxiscript-wasm`, `oxiscript-hostio` and `oxiscript-cli` (feature `ir2-diff`, `OXI_IR2_DIFF_DIR`; every `compile_with_stats` call of the generators with fixed seeds, the perf equivalence set, `bad_actor_*`, `std_*`, `async_*`, the CLI), on the base worktree and on the final tree, (`cargo test -p oxiscript-lower -p oxiscript-wasm -p oxiscript-hostio -p oxiscript-cli --features oxiscript-wasm/ir2-diff --no-fail-fast`):

| Check | Result |
|---|---|
| tests | base 1213 passed, 0 failed; new 1225 passed, 0 failed (the 12 more are the S2 tests) |
| compilations recorded | base 8882, new 8907; distinct (module, options) keys 6410 and 6421 |
| **keys common to both** | **6410, all with the identical result (identical Wasm hash, or the identical refusal code; 121 are refusals)**; no key has two different results at either side |
| keys not common | base only 0; new only 11 (the programs of the new test `s2_placement.rs`) |
| `layout::order` assertion | no failure over any of the 1225 tests (all of them run in debug) |

Placement over those suites (96091 function bodies at opt 1, `peep-*.tsv`): emitted from a placement 86335 (89.8%), nothing to place 9304 (9.7%), kept on the old path 452 (0.47%): 440 where v1's round cap bound (438 byte differences and 2 declines in which only some of a local's dead writes kept their `drop`), and **12 with the cap not bound, which are not explained**: 6 `skip: not adjacent` in the generated async poll functions `main.1__poll` and `work.4__poll` (a value left on the operand stack across something the placed emission did not take back) and 6 byte differences in the generated frame shapes `f0` and `f1` of `f1_frames.rs`. Each of those takes the old path and has the bytes of v1; they are listed as an open item (section 7). The functions where the unrestricted byte peephole would still rewrite an IR-value local are the cap-hit ones plus those 12 (2713 + 2 + 6 + 6 + 438 functions), which is the same picture as 2.3.

### 2.5 PG-8 compile time

Debug build, no `ir2-diff` feature in either tree, pinned to one core (`taskset -c 3`), base and new alternating, five runs each; medians:

| Workload | Base | New | Ratio |
|---|---|---|---|
| corpus driver (97 programs, opt 0 and 1, device, plain, reuse on: 194 compilations, lowering to linked Wasm and the text round trip) | 33.7 s | 36.0 s | **1.07** (best of 5: 30.8 s, 32.6 s, 1.06) |
| `oxiscript-wasm` test `f1_frames` (the 12 000-statement and 3000-case shapes, compile and run) | 28.2 s | 31.4 s | **1.11** (best of 5: 27.6 s, 28.7 s, 1.04) |

Limit 1.15. The machine was shared with other agents during the runs (the spread of the five base runs of `f1_frames` is 14%), so 1.11 is within noise of the limit; the new debug build also runs the `layout::order` assertion on every function, so the ratios are upper bounds. The additions at opt 1 are a second emission of every body that has something to place, one more peephole run restricted to temporaries, and a comparison of the two byte strings; at opt 0 nothing changes. `f1_frames` holds the largest functions we have and is the one near the limit; its time includes running the compiled programs, which does not change. S3, which removes the first emission and the byte peephole, should bring it back.

## 3. How the placement works

* **First emission** (`emit(..., None)`): the body in v1's shape, every IR value in its own local, locals declared in the order v1 declared them (parameters, then values by type i32, i64, f32, f64, then the temporaries as they are first needed).
* **Decisions** (`peephole::run` with a `Decisions` recorder): the round machine of the peephole is unchanged (rule A constants, D copies, B and C `set x; get x`, dead writes, `get; drop`, at most four rounds). Besides rewriting it records, per local, which rule decided it. The decisions are accepted when each holds for all writes of the local (hits equal writes) and no `drop` of a dead write is left behind a push for only some of the writes (all left: `DropKeep`).
* **`place_wasm`** turns them into a `Place` per IR value (a local that is not an IR value, and an IR value that copies one, go to `extra`).
* **Second emission** (`emit(..., Some(acts))`): `Body::get` and `Body::set` carry the placement out: a read of an alias reads its target, a read of a constant emits it again, a write of a constant or a copy takes the push that fed it back (found by decoding from the last emitting call), a write that stays on the stack is not emitted and the next read of that local is not either (a stack of waiting values: two definitions can wait at once, `set a; set b; get b; get a`), a `Tee` is a `local.tee` whose next read is consumed, a dead write takes a plain push back or drops. A read that is neither on top nor taken back later, or a push that is not consumed, marks the body inconsistent and the first emission stands.
* **Self-check and the temporaries.** The byte peephole then runs on the second emission with the locals of IR values opaque, so it only rewrites the code generator's temporaries (`set t; get t` inside one instruction, the copies `tf32` and `t64` make). Its result must equal v1's bytes.

`layout::order` reproduces the structuring (`do_tree`, `node_body`, the arms of `if`, the switch cases) without emitting; `brif_shape` and `SwitchPlan` are used by both, so only the traversal is written twice, and the debug assertion compares the two on every function compiled by a debug test.

## 4. Tests

| Test | What |
|---|---|
| `oxiscript-ir/tests/layout_s2.rs` (3) | `order` of a counted loop (every reachable block once), of a diamond (merge last), of a dense switch (table plan, forced labels) |
| `oxiscript-wasm/src/body.rs` unit tests (7) | slot, constant, alias, stack and tee, an unconsumed stack value, a dead write that takes a push back or drops, `DropKeep` |
| `oxiscript-wasm/src/peephole.rs` unit tests (2) | the decisions of the peephole on two byte sequences (an alias whose source is teed, a dead copy that leaves a `drop`) |
| `oxiscript-wasm/tests/s2_placement.rs` (3) | five hand-written modules at opt 1, reuse on and off: no function takes the old path, `PlacementStats` (placed, declined, inconsistent, mismatched), opt 0 places nothing, compilation is deterministic |
| `ir2_diff` (`oxiscript-lower/tests`) | the harness with the `reuse_locals` dimension and `OXI_IR2_DIFF_ONLY` |
| debug assertion in `func.rs` | `layout::order` equals the emitted block order, on every function of every debug test |

Commands and results: section 5. `oxiscript-lower/tests/ir2_diff.rs` (from S1) was extended with the `|noreuse` rows and `OXI_IR2_DIFF_ONLY`; no assertion of any test was weakened.

## 5. Test results

All per package, `CARGO_BUILD_JOBS=2`, `ulimit -c 0`, `TMPDIR` and `CARGO_TARGET_DIR` on the pool, `nice -n 19`.

* `scripts/oxiscript-gate.sh quick`: **GREEN** (version check; tests of `oxiscript-syntax`, `-abi`, `-canvas`, `-hostio`, `-ir`, `-rc`, `-runtime`, `-check`, `-wasm`, `-lower` (1267 s), `-cli`, `-playground`; `oxiscript-runtime --features bench-unmetered`; `oxiscript-perf`; the `targets-web` run of `oxiscript-wasm` and `oxiscript-lower` with `OXI_TARGET=web` (1095 s); clippy `-D warnings` over all twelve crates with all targets). This covers `cargo test -p oxiscript-ir -p oxiscript-lower -p oxiscript-wasm -p oxiscript-runtime -p oxiscript-cli`.
* Also `cargo clippy -p oxiscript-wasm -p oxiscript-lower --features oxiscript-wasm/ir2-diff --all-targets -- -D warnings`: clean (the recorder is not in the gate's clippy step).
* Native differential with w2c2 (`OXI_W2C2_SRC`, `OXI_REQUIRE_W2C2=1`, `cargo build --release -p oxiscript-native-host`, `OXI_NATIVE_HOST_LIB` = the `liboxiscript_native_host.a` it produced, `cargo test --release -p oxiscript-native`): **132 passed, 0 failed** (this is the release-mode run of the placed path, the double emission included).
* The recorder over the suites of `oxiscript-lower`, `-wasm`, `-hostio`, `-cli` (2.4): 1225 passed, 0 failed.
* `node scripts/check-docs.mjs`: ok.

## 6. Risky spots for the BAD ACTOR round

* `Body::retract` and the skip/consumed stacks (`body.rs`): cannot change the output (0.2), but a bug lowers coverage silently; the recorder `why` column and `PlacementStats` show it.
* The self-check compares byte strings of the body before `reuse_locals`; if S3 moves the locals pass before the comparison it must compare the same stage.
* `layout::order` is a second traversal of the structuring; any change of `func.rs`'s `do_tree`, `node_body`, `term` must change `layout.rs` too, the debug assertion is what catches a drift.
* `Cx` is emitted twice per function: `closure_index`, `sig_type` and `helper` are idempotent (looked up before created), so the second emission creates nothing; a new mutation of `Cx` inside `inst` would have to be idempotent as well.

## 7. Open items

* 12 functions (0.01%) that take the old path with v1's cap not bound (6 `skip: not adjacent` in the async poll functions of two tests, 6 byte differences in generated shapes of `f1_frames.rs`); the recorder files `why-*.tsv`, `mm-*.tsv` and `OXI_IR2_DIFF_DUMP` reproduce them.
* The 1 h fuzz runs of S1 (`oxir_parse`, `oxir_verify`) are still open (nightly toolchain).
* Of the instructions in 0.3: S3's gate wording "the instruction sequence of every body equal to v1's up to a renaming of local indices" cannot hold for the 5.7% of functions in which v1's cap left rewrites undone; S3 should say whether it reproduces them or accepts fewer instructions (fuel only drops).

## 8. What S3 must know

* `place_wasm` does not run on the IR before emission (0.1). S3 replaces the derivation (an emission profile per operation, or pseudo-values for the temporaries) before `peephole.rs` and the self-check go. What stays: `Place` (`oxiscript-ir/src/place.rs`), `Body`'s acts (`body.rs`: a `Place` becomes what `get`/`set` emit), `layout::order`/`Layout`/`Cfg` (`oxiscript-ir/src/layout.rs`), the local numbering of `func.rs::emit` (values by type i32, i64, f32, f64 after the parameters, `Body::ir_end` = the first temporary).
* The self-check of `gen_func` (0.2) is the only reason the output is byte-identical where the placement is wrong; S3's alpha-equivalence gate replaces it. Remove the first emission (`emit(.., None)`) and `peephole_decide` with it, and the statistics in `PlacementStats`.
* v1's 4-round cap (5.7% of the functions) leaves rewrites undone that no per-value placement or liveness reproduces; S3's wording "instruction sequence equal up to renaming" needs an exception for them (fuel only drops), or S3 reproduces the residue (not recommended).
* `Place` cannot name a code-generator temporary or an IR value that copies one (`Placement::extra`, 0.4); `Place::Drop` means "take the dead write's push back when it is a plain `get` or constant, else `drop`"; `DropKeep` is an `Act` only.
* Multi-written locals (block parameters of merges): a decision is accepted only when it covers all writes of the local; over the corpus and the suites no function was declined for that reason except the 2 `dead-drop-left` ones, so the per-value `Place` is exact there.
* `layout::order(f, &Layout) -> Result` (depth limit 300); `brif_shape` and `SwitchPlan` are shared by the emitter and `order`; the debug assertion in `func.rs` is the drift check.
* Recorder: `ir2-diff` writes `peep-<pid>.tsv` per function (rounds, v1 cap, IR and temporary rewrites, why 0 placed / 2 nothing to place / 3 inconsistent / 4 mismatch, decline reason, v1 cap), `mm-`, `why-` and with `OXI_IR2_DIFF_DUMP` op dumps; `ir2_diff` has the `|noreuse` rows and `OXI_IR2_DIFF_ONLY`.
* Cleanup that is not in the tree: the base worktree and the extra target directories of this slice are removed after the gate.

## Lead decisions (2026-12-16)

1. **Placement derived from the first emission is accepted for S2 as a transitional step.** Output identity is guaranteed by the self-check in `gen_func` (the placement body is used only when it yields the v1 bytes), so a placement error can only lower coverage, never change output. S3 must replace the derivation with a real IR-side model (an emission profile per operation, or codegen temporaries as pseudo-values) before `peephole.rs` leaves the default path.
2. **Functions where the v1 peephole stops at its 4-round limit (about 5.7 %) are an accepted exception to S3's "same instruction sequence as v1 up to local names" check.** For them S3 uses the functional criterion it already has for code-changing slices: identical results, traps, log lines and leaks on the corpus and the generated programs, fuel never higher, every fuel difference explained (spec 10.2). Reproducing v1's round-limit leftovers is not a goal.
3. **The 12 functions that fall back to the old path without hitting the round limit stay open and must be explained by S3 before its gate** (6 generated async poll functions with "skip: not adjacent", 6 byte differences in `f1_frames.rs` f0/f1).
