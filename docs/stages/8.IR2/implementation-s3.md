# 8.IR2 slice S3 "Liveness and slots": what was done

Stage [8.IR2](spec.md) (OxiIR v2, owner decision D-65), slice S3, implemented against the accepted specification r14, on top of S2 ([implementation-s2.md](implementation-s2.md)). Branch `ir2-s3` (from `dev`). Author: Claude Sonnet 5.5 (implementation); review and the BAD ACTOR round are the lead's. S3 is a code-changing slice (spec 10.2): the Wasm output changes, the behaviour does not.

## 0. Read this first: where S3 differs from the spec

1. **Placement and slots are computed on the code generator's emission profile, not on the IR alone.** The code generator runs twice over a function. Pass 1 (`Body` in `Mode::Profile`) emits nothing and records the events `local.get`, `local.set`, `local.tee`, constant, `drop`, any other instruction (a barrier), and markers for blocks, `if` arms and edges, with one virtual local per IR value and one per code generator temporary. `oxiscript-wasm/src/place.rs` (`plan`) decides from that stream what each local is (`Remat`, `Alias`, `Stack`, `Tee`, `Drop`, `Slot`); liveness and slot assignment run on the events of the *placed* stream; pass 2 (`Mode::Emit`) emits through the placement and the slot map. Reason as in S2 (0.1): the shape of the code an operation emits is the code generator's, and the profile *is* that description instead of a second one written by hand that has to be kept in step. This is lead decision 1 of S2 carried out: nothing is derived from a v1 first emission any more and `peephole.rs` is not run (section 4). The `Place` enum in `oxiscript-ir` stays the vocabulary; `oxiscript-ir` has the analyses (`liveness`, `slots`, `slotcheck`), the Wasm crate has the model.
2. **The placement rules are the peephole's, run to their fixpoint.** Rules A (constants), D (copies), B and C (`set x; get x`), the dead-write rule and the unread `tee` are the old ones, but on events, with markers transparent, and without the four-round cap. A decision is carried out per local; a rule that decided only some writes of a local (a block parameter of a merge) is carried out per *write site* for `Tee` (`Plan::tee_sites`) and freezes the local (it stays a plain slot, `Plan::frozen`) for the others. On the full corpus no local was frozen.
3. **Code generator temporaries stay function-wide locals** (`t32[n]`, `t64[n]`, `tf32`, `tf64`, as in v1), not per-instruction pseudo-values with one-instruction ranges as the spec's S3 row says. Reason: with per-instruction names the placement rules see other write and read counts than v1's rules did and v2 became *shorter* than v1 in 492 functions of the corpus by rematerialising and aliasing temporaries; with wasmi's register-machine fuel (a constant used in a place its instruction set has no immediate operand for costs a copy) that is not always cheaper: seed 714 of the generator ran 306 units under v1 and 312 under v2. The temporaries are outside the liveness program (they live inside single instructions, thousands of times over in a long function); each gets the hull of its references as its one interval, which is what v1's `localalloc` gave it. Consequence: PG-2's "nothing else differs" holds in every function without v1's round limit (section 2).
4. **`peephole.rs` and `localalloc.rs` are not in the default path.** They are used by `CompileOptions::pipeline = Pipeline::V1` only (`func.rs::gen_v1`), the reference of the differential harness (spec 10.1; removed at the end of 8.IR2). `Pipeline::V2` is the default. The S2 first emission, `peephole_decide`, `Decisions`, the self-check and `PlacementStats::{mismatched,inconsistent,ir_rewrites_on_v1_path}` are gone.
5. **Fuel: instruction sequences equal v1's up to renaming, except where v1's own round limit stopped it** (lead decision 2 of S2). In those functions v2's sequence is shorter (never longer), checked functionally (section 2.4).
6. **`slotcheck` checks the events actually emitted**, not the intermediate form the allocator saw (section 3.2). It runs always in debug builds, in the harness and with `OXI_SLOTCHECK` set to anything but `0`; it does not run in release builds by default (compile-time cost).
7. **V-CFG-3 reports as OXS-E0600.** The verifier now has the rule (`V-CFG-3`, one report per function); the compiler maps it to the code the code generator always gave an irreducible function (`E_IRREDUCIBLE`), so nothing a user sees changes. `layout::analyze` keeps its own check (defence in depth, it needs the dominators anyway). `bad_actor_8g_cfg.rs` filters V-CFG-3 out of its "generated IR verifies" assertion (the generator draws irreducible graphs on purpose and the test expects OXS-E0600 for them); no other assertion changed.

## 1. What S3 contains

| Spec item (section 11, row S3) | Where | State |
|---|---|---|
| V-CFG-3 (reducibility) with its mutation test | `oxiscript-ir/src/verify.rs`; `tests/ir2_s3_cfg.rs` (a two-entry loop is rejected with exactly V-CFG-3, the same function without the cross edges is valid; natural loops pass) | done |
| `liveness` (two passes, no fixpoint) | `oxiscript-ir/src/liveness.rs`: postorder pass without back edges, then each loop's live-in set added to its blocks, outermost first; falls back to iteration on a non-reducible CFG (cannot happen after V-CFG-3); `liveness_iterative` is the textbook version the tests compare against | done |
| `live_ranges` with holes | same file; positions: a definition at `p` is live from `p+1`, a use at `p` keeps it to `p+1`, a never-read definition owns `[p+1, p+2)`; `Ev::Edge` makes a successor's live-in live at the edge (the code of a successor can sit inside an `if` arm of its predecessor) | done |
| `assign_slots` | `oxiscript-ir/src/slots.rs`: colouring in order of first position per class (`i32 i64 f32 f64`), lowest free slot; copy hints (a block parameter prefers the slot of the value an edge hands it, so the edge copy reads and writes one slot); candidates compared per class and the one needing the fewest slots used (hull interval colouring, hole-aware colouring, with and without hints) | done |
| `slotcheck` | `oxiscript-ir/src/slotcheck.rs`: symbolic, worklist, per slot `Unknown`/value/`Conflict`; rules S-1 (slot of its class), S-2 (every read finds its value), S-3 (the parameters written on the edge after all arguments were read); `if` arms keep their writes to the arm | done |
| remove `peephole.rs` and `localalloc.rs` from the default path | section 0.4 | done |
| codegen temporaries become pseudo-values | **not as specified**: section 0.3 | deviation |
| alpha-equivalence oracle | `oxiscript-wasm/src/alpha.rs` (`alpha::collect`): each v2 body against the body the v1 pipeline gives the same function: instruction sequence with local indices masked and per-local types equal, plus reaching definitions of every `local.get` equal (so the *data flow* is the same, not only the operators) | done |
| the gate | section 2 | met except the points named there |

## 2. The gate, shown

Commands: section 6. All numbers below are from the final tree.

### 2.1 Instruction sequences (alpha-equivalence, spec 10.1)

`ir2_diff` full matrix: 97 programs x opt 0/1 x device/web/server x plain/metered x reuse on/off = 2328 compilations; `alpha` compares every function body (94944) with v1's:

| Relation | Functions |
|---|---|
| equal (same instructions up to local numbering, same reaching definitions) | **93780** |
| v2 shorter, v1's four-round limit bound (accepted exception, lead decision 2) | 1164 |
| v2 shorter, no round limit | **0** |
| v2 longer | **0** |
| different | **0** |

Instructions in total: v1 14 017 272, v2 13 934 352. Declared locals: v1 1 385 598, v2 1 020 606 (-26%); functions with more declared locals than v1: **0**. `OXI_S3_STRICT=1` made any function that could not be emitted from its placement an error: none.

### 2.2 PG-2, fuel per call

`oxiscript-wasm/tests/s3_gate.rs` (release build, 5000 generated modules x opt 0/1 = 10 000 modules, 60 000 calls, 28 746 of them trapping identically): per call, `fuel_v1 - fuel_v2` is compared with the locals-entry term difference, each counter its own way: wasmi `ceil(declared/8)`; the native meter's `locals_entry_cost(declared + 2 * has_bulk)` on the metered module. The number of times each function was entered is *measured* (one more compile with 8 extra locals in that function raises wasmi's fuel by exactly one unit per entry), not assumed.

* **18 056 calls** with exactly the entry-term difference on both counters (every function of the module has equal instructions); never negative; results and traps identical.
* **13 198 calls** in modules with a function the round limit made shorter: the difference is at least the entry term (never below it), every such function listed by name (all three are generated functions with v1's round limit bound).
* wasmi fuel over all compared calls: v1 27 314 143, v2 27 090 291.

On the corpus (`oxiscript-lower/tests/perf_8perf.rs::v1_and_v2_pipelines_agree_on_the_corpus`, debug runtime, opt 0 and 1, plain and metered, 576 program runs): identical results, trap kinds, log lines and leak counts in all; **486 calls** compared, fuel v1 264 891 481, v2 262 938 544, **0 calls dearer**, 143 cheaper. The *exact* form on the corpus: 239 program runs whose functions are all alpha-equal, run on a v2 module padded with the locals v2 saved: **194 calls with exactly v1's fuel**.

### 2.3 PG-3, frames

Per function, `frame::frame_values` of the finished module (meter included for the metered runs): corpus 117 516 function frames, none larger, 1504 smaller; generated modules and the `f1_frames` shapes 282 780 frames, none larger, 9960 smaller (sum 2 472 266 v1, 2 456 454 v2). `f1_frames.rs` (8 tests) passes unchanged, with `OXI_S3_STRICT` and `slotcheck` on.

### 2.4 The round-limit functions (lead decision 2)

1164 of 94 944 function bodies (1.2%; they were 5.7% in S2's count at opt 1 only) are shorter than v1's because v1's byte peephole stopped after four rounds with `set t; get t` or `get x; drop` pairs undone. v2's rules run to their fixpoint, so these have fewer instructions; checked functionally: results, traps, log lines and leak counts identical on the corpus and the generated programs on wasmi, and on the nine OxiPerf workloads on native w2c2 (2.6; generated modules were not run on native, a gap for the lead), fuel never higher (0 dearer calls in 486 corpus calls and 60 000 generated calls), every function named in the `s3_gate` output.

### 2.5 Compile time (PG-8)

Debug build (so with `slotcheck` and the `layout::order` assertion on every function), pinned to one core, base worktree of the S2 head and the final tree alternating, five runs each, medians: **corpus driver** 33.1 s base, 37.6 s new, ratio **1.13**; **`f1_frames`** (the 12 000-statement, 3000-case and 300-await shapes) 29.3 s base, 32.2 s new, ratio **1.10** (measured on the final tree; an earlier run on the tree before the last hint changes gave 1.12 and 1.10). Without `slotcheck` the ratios are lower still; the margin on the corpus is thin (1.13 against 1.15) and the measurement noise of a shared machine is of that size. Limit 1.15. Two things made the first versions slower and are worth knowing for S4: a per-slot occupant scan in the copy-hint code was quadratic in the values of one slot (1.66 on `f1_frames`), and a function-wide temporary given its exact ranges had thousands of intervals; temporaries now get their hull as one interval and the hint code keeps a lazily cleaned waiting list per slot. The candidate colourings stop at the first that reaches the bound (the most values live together), which is almost always the first.

### 2.6 Native (w2c2) and wasmi, each against itself

`oxiscript-native/tests/s3_pipelines.rs`: nine OxiPerf workloads (AWFY mandelbrot, sieve, bounce, list, permute, queens, towers; sort; map_set) at opt 0 and 1, v1 and v2, on wasmi and on native w2c2 with `fuel: on`: identical transcripts, fuel never higher on either engine, and the v2 native build against its own wasmi reference with `compare` (the D-48 suite's check). Result (release, w2c2 built from the pinned source, `OXI_REQUIRE_W2C2=1`): 18 workload runs, identical transcripts, fuel never higher on either engine (7 runs cheaper under v2 on wasmi, 7 on native), the v2 native build agrees with its wasmi reference in all 18.

### 2.7 slotcheck

Runs in every debug-built test of every package, in the harness (all 94 944 function bodies of the full matrix, 2328 compilations), in `s3_gate` and `f1_frames` (release, `OXI_SLOTCHECK=1`): no failure. Unit tests (`slotcheck.rs`) show it rejecting a read after the slot was overwritten, a value defined on one path only, a parameter that shares the slot of a value live in the target, and a loop-carried value clobbered around the back edge. The spec's "5000 generated modules" is 10 000 here (the generator of `common/gen.rs`); the IR-level `ir2_gen` generator of 10.3 does not exist yet.

### 2.8 v1 pipeline unchanged

`OXI_IR2_DIFF_PIPELINE=v1`: the manifest of the final tree compiled with `Pipeline::V1` equals the manifest the S2 head writes, **2328 of 2328 compilations identical** (so the reference the harness compares with is the old compiler byte for byte).

### 2.9 The re-recorded cost table of `fuel_cost_t7` (PG-2)

`oxiscript-native/tests/fuel_cost_t7.rs::RECORDED` (D-48 units of the native meter, per workload and opt level) was re-recorded; the check is that no number went up and that each decrease has a cause. Compared with the table before S3, 9 of 22 entries changed, all by decreases:

| Entry | Before | After | Cause |
|---|---|---|---|
| awfy_deltablue 0 | 66697 / 523045 | 66689 / 522937 | fewer declared locals (locals-entry term); same instruction counts in the changed functions |
| awfy_deltablue 1 | 42482 / 361566 | 42466 / 361548 | same |
| awfy_mandelbrot 0 | 802 / 3121183 | 802 / 3121182 | locals-entry term (`f1` 28 -> 24 locals, same instructions) |
| awfy_mandelbrot 1 | 802 / 2800393 | 802 / 2142493 | **not only the entry term**: `run.1` (the hot loop) is 449 -> 397 instructions and 26 -> 20 locals; v1's four-round limit was bound there, so v1 kept `set t; get t` pairs in the loop. This is the accepted round-limit exception (2.4), checked functionally |
| awfy_list 1 | 930 / 2030817 | 930 / 2022389 | locals-entry term in `f1`, `f7`; `isShorterThan.8` 49 -> 47 instructions (round limit bound) |
| awfy_bounce 1 | 1073 / 3631196 | 1073 / 3631193 | locals-entry term (`f1`, `f3`) |
| sort 1 | 873 / 488072 | 873 / 487474 | locals-entry term (`f1`); `mergeSort.4` and `f4` two instructions shorter (round limit bound) |
| map_set 0 | 1567 / 744237 | 1567 / 743876 | locals-entry term only (opt 0 places nothing; only the declared locals differ) |
| map_set 1 | 1567 / 526572 | 1567 / 526570 | locals-entry term plus `run.1`, `Map_set.8`, `Set_add.9`, `Map_findBucket.21` 2 to 4 instructions shorter (round limit bound) |

The per-function causes were read off the two pipelines' modules (declared locals and operator counts per function, and the `alpha` report with the round-limit flag). The init units (first number) are unchanged except deltablue's (-8 and -16). No value rose. The mandelbrot opt 1 figure (-23%) is the one large change and it is entirely the round-limit residue of one function; a diff of the two bodies of `run.1` (857 -> 805 instructions incl. the metering) shows removed only `local.set` (33), `local.get` (27) and the meter's charge constants (they follow the shorter blocks), added only `drop` (6), `local.tee` (2) and charge constants: local traffic and meter constants, no arithmetic. The alpha reaching-definitions check is made for `Equal` bodies only, so it did not run on this function; the evidence for it is this diff and the identical transcripts. **Decision for the lead:** accept this entry under decision 2 (round-limit function), not under the locals-entry term. The other 13 entries (richards, towers, permute, queens, sieve, the opt 0 rows of list, bounce and sort) did not change.

## 3. How it works

### 3.1 Placement (`place.rs`)

The input is the event stream of the profile pass; locals that are function parameters are fixed. One round: rule A (`const; set x` with `x` written once) and rule D (`get a; set b`, `b` written once, `a` a parameter nobody writes or a local written once) first, together; if neither fired, rule B/C (`set x; get x`: one reader, `Stack`; more, a `tee`; the `tee` replaces the `set`, the markers between stay behind it), the dead write (`Drop`; takes the plain push that fed it back) and the unread `tee`. Rounds repeat until nothing changes (a cap of 256 is a guard, never reached). Each decision must cover all writes of its local; otherwise that local is frozen and the model runs again.

`Body` carries a placement out: a read of an alias reads its target, of a constant emits it again, of a `Stack`/`Tee` value is consumed from the pending stack; a write of a constant, alias or dead value takes back the push that fed it (found by decoding from the last emitting call); a read below a push that a later copy takes back is `loose` and must be taken back (`consistent()` checks). If the emitting pass does not follow the model (`Body::consistent`, event streams compared), the function is emitted with no placement at all (`PlacementStats::fell_back`); on the full matrix this never happens (`OXI_S3_STRICT`).

### 3.2 Liveness, slots, slotcheck

`slotgen.rs::gen_v2` per function: profile, plan (opt >= 1; at opt 0 every value is a slot, as in v1), build the liveness program from the placed events (a block's events in stream order between its `BlockBegin` and `BlockEnd` markers, one position per event; block parameters defined at their `BlockBegin`; parameter writes of an edge are collected and become the `SEv::Edge` that `slotcheck` replays as a parallel move), `liveness`, `live_ranges`, `assign_slots`, the Wasm local of each virtual local (parameters keep theirs, slots grouped by class `i32 i64 f32 f64`), pass 2, `slotcheck` over the events that pass 2 recorded. `reuse_locals = false` gives every program value its own slot (the shape of v1 without `localalloc`, the S2 reference).

## 4. What was removed from the S2 path

`place::place_wasm`/`acts`, the first emission and the second emission with the byte-equality self-check, `Body::peephole_decide`/`peephole_temporaries`/`same_locals`, `Dec`/`Decisions` in `peephole.rs` (the file keeps the v1 byte peephole for `Pipeline::V1`), `PlacementStats::{mismatched, inconsistent, ir_rewrites_on_v1_path}` (replaced by `{placed, not_placed, fell_back, frozen_locals, rounds}`), the recorder files `mm-*`/`why-*`/dumps (`peep-*` stays for the v1 pipeline). `tests/s2_placement.rs` was rewritten for the new statistics and the alpha oracle; no assertion about behaviour was weakened.

## 5. The 12 functions of S2 that fell back (lead decision 3)

Both groups are explained, and neither exists in S3:

* **6 in `f1_frames.rs` (`f0`, `f1`)**, v1's rule order, round limit not bound: for `x = op; (dead) y = x` v1 rewrote the copy into `local.tee x; drop` (rule B's "unread tee" branch applied to the result of rule D's rewrite in a later round), whereas the placed emission, which has no `tee` to keep, emitted `local.set x`. S2's byte comparison saw `tee; drop` against `set` and fell back. v2 takes the same decision as one rule and emits `set x` (a `drop` plus a `tee` cost the same as nothing extra in wasmi and one more instruction in the meter): these functions are alpha-equal under S3 only where the leftover is not there, otherwise they are part of the 1164 shorter ones, with fuel never higher.
* **6 `skip: not adjacent` in the generated async poll functions (`main.1__poll`, `work.4__poll`)**: a value that was teed (`set 97`) is read *under* a later push (`get 94; get 97`), so its read is not adjacent to its definition; S2's `Body` demanded adjacency of a stack value's read. S3's `Body::get` records such a read as `loose` and requires that a later copy or dead write takes the instruction back (`consistent()` verifies it); the case is a unit test (`a_read_below_a_push_that_a_later_copy_takes_back_is_consistent`). With `OXI_S3_STRICT` the async corpus (`async_a3*`, `async_f2*`) compiles with no fallback.

## 6. Tests and commands

All per package, `CARGO_BUILD_JOBS=2`, `ulimit -c 0`, `TMPDIR` and `CARGO_TARGET_DIR` on the pool, `nice -n 19`. The gate was run in debug unless marked.

| What | Command | Result |
|---|---|---|
| IR unit and integration tests (liveness, slots, slotcheck, V-CFG-3, layout) | `cargo test -p oxiscript-ir` | ir ok |
| the harness, full matrix, alpha oracle, strict placement | `OXI_S3_STRICT=1 OXI_IR2_ALPHA_OUT=.. OXI_IR2_DIFF_OUT=.. cargo test -p oxiscript-lower --test ir2_diff -- --nocapture` | 2328 compilations, 0 round-trip failures; alpha numbers in 2.1 |
| v1 pipeline against the S2 manifest | `OXI_IR2_DIFF_PIPELINE=v1 OXI_IR2_DIFF_BASE=<S2 manifest> cargo test -p oxiscript-lower --test ir2_diff` | 0 differences |
| PG-2, PG-3 on generated programs (release) | `cargo test --release -p oxiscript-wasm --test s3_gate --test s2_placement --test f1_frames -- --nocapture` | 2.2, 2.3 |
| corpus differential v1/v2, PG-2 exact, PG-3 | `cargo test -p oxiscript-lower --test perf_8perf v1_and_v2 -- --nocapture` | 2.2, 2.3 |
| native, w2c2 | `cargo test --release -p oxiscript-native` | `oxiscript-native` complete: 133 passed, 0 failed, 4 ignored (the ignored ones are measurements); `fuel_cost_t7` passes with the re-recorded table (2.9) |
| package suites | `cargo test -p oxiscript-ir -p oxiscript-lower -p oxiscript-wasm -p oxiscript-runtime -p oxiscript-cli`, `scripts/oxiscript-gate.sh quick` | `scripts/oxiscript-gate.sh quick`: every step ok (all crate suites, the bench-unmetered and perf suites, the web-target run of wasm and lower) except `clippy`, which failed on four pedantic items; fixed without behaviour change, clippy then clean, and `ir`, `wasm`, `runtime` (483 tests), `lower` (`ir2_diff`, `perf_8perf` with `OXI_S3_STRICT=1`) and `cli` (280 tests) re-run green on the final tree |
| clippy, docs | `cargo clippy -p oxiscript-ir -p oxiscript-wasm -p oxiscript-lower -p oxiscript-native --all-targets -- -D warnings`, `node scripts/check-docs.mjs` | clean with `-D warnings` (clippy 1.100, all gate packages plus `oxiscript-native`); `check-docs: ok` |

Test changes that are not additions: `bad_actor_8g_cfg.rs` (section 0.7), `s2_placement.rs` (rewritten, 4.), `golden/structs.wat` re-blessed (reason: fewer locals and `tee`s in the generated bodies, spec 4.5), `ir2_diff.rs` and `perf_8perf.rs` extended, `oxiscript-lower/Cargo.toml` gets `wasm-encoder` and `wasmparser` as dev-dependencies (the test that re-encodes a module to give v1's locals back; the versions `oxiscript-wasm` uses).

## 7. Risky spots for the BAD ACTOR round

* `Body::retract`/`loose`/`consumed`/`skip` (`body.rs`): a bug is caught by `consistent()` and the event comparison (the function is then emitted without placement), and by `slotcheck` for the slot map; it cannot silently change a result unless it removes an instruction the placement model also believes is gone. The alpha oracle (reaching definitions) and the behavioural differentials are the net.
* `place::plan` assumes that the events of the profile pass are what the emitting pass produces; the comparison of the two streams is the guard (`fell_back`).
* `slots.rs` hints and the "waiting" lists: only choose among valid slots; validity is `slotcheck`'s to prove.
* The profile pass runs the whole code generator once more: `Cx` mutations in `inst` must be idempotent (as for S2, `closure_index`, `sig_type`, `helper`).
* `slotcheck` is off in release builds by default.

## 8. What S4 must know

* `Place`/`Plan`: `oxiscript-wasm/src/place.rs` is Wasm-specific and works on events; an effect table (S4) enters as the legality condition of `Stack` and `Tee` (nothing that traps or has effects may move across a barrier event); today a barrier is any `E::Other`.
* Temporaries are function-wide, outside the liveness program, hull intervals (0.3). A per-instruction pseudo-value version needs a fuel review first.
* `liveness`/`live_ranges` take a `LiveProg` and are reusable by the async split (`LiveProg::from_func`).
* Lowering and the CLI do not set `pipeline`; `oxiscript_lower::Options::pipeline` exists for the harness.
* The base checkout of the S2 head and the extra cargo target directories this slice used live in the scratch area, outside the repository; the lead removes them after the merge.

## Lead decisions (2026-12-16)

1. **Codegen temporaries as function-wide locals with one hull interval are accepted for S3.** They never raised fuel; the per-instruction pseudo-value form (as the S3 row describes) shortened code further but raised wasmi fuel once (seed 714), so it needs a fuel review first. It moves to a later slice (S4 or 8.Perf) with that review as its gate.
2. **The awfy_mandelbrot opt 1 fuel drop (-23 %, round-limit leftovers in the hot loop) is accepted under lead decision 2 of S2**: identical transcripts, the body diff removes only local.set/get and meter constants, no arithmetic; fuel never higher.
3. **slotcheck off by default in release builds** is accepted (SG-7 requires it in tests and fuzzing; it is on in debug, the harness and with OXI_SLOTCHECK=1).
4. **Native coverage of generated programs:** S4 adds a native (w2c2) run of a sample of the generated modules (at least a few hundred calls) to its gate.
5. **Compile time:** PG-8 is 1.13x on the corpus (limit 1.15x). S4 must report PG-8 again and must not add more than the remaining margin without a measured reason.
