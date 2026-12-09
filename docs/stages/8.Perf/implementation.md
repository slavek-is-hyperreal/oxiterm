# 8.Perf slice 1: retain/release elision, code generator peephole, cheaper literals and decimal text

Status: slice 1 implemented and **on by default** (`DEFAULT_OPT_LEVEL = 1`, owner decision D-42 after the BAD ACTOR round); `Options::opt_level = 0` or `OXI_OPT=0` is the unoptimised reference for the differential harness. The two fuel targets below (struct in array 1.91x, 30k sort 17.8M > 10M) are still missed and move to slice 2.

## What was found first (it changed the plan)

* Parameters are already **borrowed** by default in OxiIR (`Param.own`); only mutating `this` receivers are `own`. Corpus: 2 of 1427 parameters are `own`. Borrowed-parameter inference (Lean 4 style) therefore has nothing to infer; this is recorded, not built.
* The 8.M-link fixes already put a size-class slab allocator in the runtime. BL06 is 1.2-1.9x of the stub per operation, not 6.5-10.5x. An inlined allocation fast path would save about 100 fuel per allocation but needs the codegen to mirror slab internals, `live_objects`/`live_bytes` and the pending queue (and cannot run under LinkedDebug). **Not done in slice 1** (slice 2, see below).
* Fuel is about one unit per Wasm operator, so most of a loop's fuel was `local.get`/`local.set` traffic of the generated code, not RC.

## Design

`oxiscript-ir/src/opt.rs` (new), `oxiscript-wasm/src/peephole.rs` (new), small hooks in `oxiscript-lower` (`Options::opt_level`, `CompileOutput::opt_stats`) and `oxiscript-wasm` (`CompileOptions::opt`).

1. **Static RC model** (`opt::check_func`). Forward dataflow of the owned counts of `docs/oxiscript/ir.md` section 4, per alias root (`opt`/`unopt` results share the count of their operand: this is how the lowering really uses them; `null` and `str.const` are immortal). It reports release at count 0, consume at count 0, join mismatch, leak at `ret`. It explains **all 1088 corpus functions** (0 skipped). The optimiser only touches functions the model explains and tests assert that the model still holds after the pass: this is the RC-balance check of the optimised IR.
2. **Pair elision** (`retain x ... release x` in one block, rules R1-R5):
   R1 a consuming use leaves enough count without the retain (this is the *last-use move*: `retain x; setfield o.f = x; release x` becomes `setfield o.f = x`); R2 a borrowing use needs an owned count, or a borrowed parameter, or no dropping operation (call, managed store, release of a non-leaf value, `clone`) up to and including the use; R3 any `is_unique` in the window blocks it (the retain may be the only thing making a struct look shared); R4 inner pairs first; R5 (removed in 8.Perf.2b, see [perf2b.md](perf2b.md)) kept every pair of a value whose type can lie on a cycle (not a string, scalar array or scalar-only struct) (see risk 1); this cost 5.6 points of removal and the list-push gain, moves-only R5 gave 39.5%. Also removed: retain/release of `null` and `str.const`.
3. **Array literals**: `array.empty` followed only by constants and `k` scalar pushes becomes `array.new k` + `k` `array.set`: one exact-size allocation, no growth call.
4. **Codegen** (opt 1): local peephole on each function body (const remat of single-assignment locals, copy forwarding, `set x; get x` to the stack or `tee`, dead sets to `drop`, `get; drop` removed); the lowering's `lw.itoa` call becomes the runtime's `oxi_str_from_i64` (Linked only; the Stub traps there).
5. **Safety**: every corpus program runs optimised and unoptimised, in Linked and in LinkedDebug (`stale_object` trap 65, 0xDD poisoning), with identical logs, results, trap kinds and leak counts (`tests/perf_8perf.rs`; one allowed difference: the unoptimised program ran out of the default 10M fuel where the cheaper one got further). The whole `oxiscript-lower` suite also runs at `OXI_OPT=0` and, via `OXI_OPT`/`OXI_RUNTIME`, at every combination.

## Numbers (release, this machine, loaded by other agents)

Retain/release removed (static, instructions in the IR; corpus = 99 programs / 1088 functions):

| corpus | retain | release | removed |
|---|---|---|---|
| syntax corpus | 86 -> 47 | 134 -> 107 | 30.0% |
| site examples | 9 -> 4 | 40 -> 36 | 18.4% |
| oxiperf suites | 33 -> 5 | 62 -> 34 | 58.9% |
| std + work programs | 218 -> 92 | 356 -> 248 | 40.8% |
| doc blocks | 14 -> 14 | 60 -> 60 | 0% |
| TOTAL | 402 -> 184 | 748 -> 576 | **33.9%** |

Fuel per loop iteration (n = 1000), Stub (unoptimised bump stub, the BL06 baseline) vs Linked:

| operation | stub | linked opt0 | linked opt1 | opt0/stub | opt1/stub |
|---|---|---|---|---|---|
| empty loop | 49 | 49 | 40 | 1.00 | 0.82 |
| new class | 398 | 481 | 444 | 1.21 | 1.12 |
| template int | 1657 | 2344 | 976 | 1.41 | 0.59 |
| str concat | 331 | 461 | 449 | 1.39 | 1.36 |
| array push x4 | 917 | 1359 | 1284 | 1.48 | 1.40 |
| array lit | 579 | 1021 | 791 | 1.76 | 1.37 |
| struct in array | 829 | 1596 | 1585 | 1.93 | **1.91** |
| struct copy | 391 | 462 | 343 | 1.18 | 0.88 |
| closure | 730 | 928 | 915 | 1.27 | 1.25 |
| linked list push | 489 | 738 | 696 | 1.51 | 1.42 |

Gate "within 1.5x of the stub": met for 9 of 10 rows; **not met for `struct in array` (1.91x)**: its cost is the runtime's array growth and element release, untouched by slice 1.
Shared-reference workload (BL2-04): 1.61x of the unoptimised stub.

Sorting 30k i32 (`std/array` radix sort, input built with push): 22.86M -> 17.83M fuel (opt1); sort part alone 20.4M -> 15.8M. **The 10M default is NOT met** (still "out of fuel" under the default limit). The loop bodies are bounds-check and address arithmetic; RC elision cannot touch them (i32 arrays have no RC). What is needed is slice 2 (below).

Wall time on wasmi, 5 runs, min / median (microseconds), same process, loaded machine:

| workload | stub | linked opt0 | linked opt1 |
|---|---|---|---|
| work(20000) | 124301 / 132347 | 253577 / 298050 | 182288 / 214040 |
| array lit x20000 | 15127 / 15262 | 21917 / 22803 | 14003 / 14209 |
| struct copy x20000 | 5440 / 5665 | 8144 / 10530 | 3580 / 3756 |
| sort 30k | 11555 / 13247 | 11621 / 13917 | 9953 / 13964 |

Final gate runs (after R5 widening; opt 1 = `OXI_OPT=1`): `oxiscript-lower` at opt 1, at opt 1 + linked-debug and at opt 0 green apart from the pre-existing debug fuel test below; `oxiscript-wasm` at opt 1 green except `golden_dumps` (golden text of unoptimised output, expected); lower `bad_actor_8l_fuzz::fuzz_long_seeded` at opt 1 green (77 s). Not run: wasm `diff` long (only an unrelated ignored `dump_seed` helper matched). Earlier runs: `oxiscript-ir`, `-rc`, `-runtime`, `-wasm`, `-cli`, `-playground` tests green; `oxiscript-lower` green at default (opt 1), at `OXI_OPT=0`, and at opt 1 with `OXI_RUNTIME=linked-debug` except `collect_cycles_fuel_per_live_object_is_at_most_1000`, which fails identically at `OXI_OPT=0` under the debug runtime (pre-existing: debug runtime fuel 1518-1725/object). `in_call_oom_collect_scales_linearly` asserts a wall-clock ratio and failed once under load, passes alone (pre-existing flakiness). `cargo clippy --all-targets -- -D warnings` clean for all seven crates. `bad_actor_link2::fuel_ratio_with_shared_references...` now compiles its Stub baseline at opt 0 (the claim is against the unoptimised stub).

## Equivalence rule and BAD ACTOR fixes

**Optimisation equivalence rule.** Opt 1 gives the same results, trap kinds, log lines and leak counts as opt 0 for every program. The only allowed difference: opt 1 may complete where opt 0 traps out of fuel (`OXS-E0420`) or out of memory (`OXS-E0425`), never the other way round, and the first call of an instance never costs more fuel than at opt 0. The differential harness (`perf_8perf.rs::equivalent`) enforces exactly this.

* P-02 (fixed): R2 treats `array.pop` of managed elements, and any `release` of a value of the same type as the protected one, as a dropping operation (the popped element is the same object under a new root). Unit test `pass_keeps_pair_across_pop_and_release_of_the_same_type`.
* P-01 (fixed): the array-literal rewrite applies only when its exact block size (8-byte aligned) is one the growth path allocates for k pushes (capacities 4, 8, 16, ...), so opt 1 never needs a size class opt 0 does not. E.g. `[1,2,3]` of i32 (12 -> 16 bytes) is rewritten, `[n, 1]` is not.
* P-03: opt 1 may survive where opt 0 traps out of memory (covered by the rule above).
* Note: LinkedDebug catches stale *runtime* accesses (`stale_object`); inline loads emitted by the code generator (`str.len`, `array.len`, `getfield`) of freed memory just read the 0xDD poison and are not caught.

## Risks for a BAD ACTOR

1. **Cycle-collector candidates.** Removing a `release` removes a decrement-to-nonzero, i.e. a candidate mark. A first version (moves of any type) made the 2-cycle stress test `in_call_oom_collect_scales_linearly` trap out_of_memory at 300k cycles where opt 0 survives: with half the candidates the bounded OOM recovery path fails (probably a roots-buffer growth at a fragmented heap). R5 keeps every pair of a cycle-capable type (moves broke it; borrow pairs have the same mechanism). The underlying weakness of the OOM recovery is a runtime finding (8.M-link), not fixed here; fixed and R5 removed in 8.Perf.2b ([perf2b.md](perf2b.md)). Attack: other cycle shapes, rings, long lists, closures capturing themselves at the memory limit, opt 0 vs opt 1.
2. A wrong R2 is a use-after-free: attack borrowed values from `getfield`/`array.get`/`global.get` used after a store that aliases (via a second name for the same object), aliasing through `opt`/`unopt`, values consumed twice.
3. `is_unique` (R3) and callee-side `mutating` receivers: copy-on-write must still copy when a second reference exists.
4. The peephole's SSA assumptions (a local written once is dominated by its definition; copy forwarding): attack unusual CFG (irreducible is rejected earlier), temp locals reused by codegen, `tee`/`drop` on parameters.
5. Array literal rewrite changes capacity (exactly k) and the point of the data allocation only in OOM edge cases.
6. `lw.itoa` swapped for `oxi_str_from_i64` in Linked: identical text expected for every i64 (tested on corpus and in the differential, not exhaustively; i64::MIN worth a test).
7. Optimised program can finish where the unoptimised ran out of fuel: by design, but a harness that counts fuel exhaustion as a result sees a difference.

## Left for slice 2

* Reuse analysis / in-place update (Perceus reuse tokens): `struct` clone-on-write and list rebuilding.
* Escape analysis and scalar replacement (struct copy, `Pt` temporaries, closures that do not escape).
* Allocation folding (one allocation for several objects) and the inlined allocation fast path (constraints: Linked only and not LinkedDebug, must fall back when the pending queue is non-empty, must keep `live_objects`, `live_bytes` and the slab `used` count exact, must not pop the last free block of a slab; parity test on `oxi_live_objects`, `oxi_live_bytes`, pages).
* Cross-block pair elision (retain in one block, release in a join) via the same count model.
* Loop code: bounds-check elimination for repeated `a[i]` of the same pair, loop-invariant shift checks, stackification of single-use values across instructions (needed for the 30k sort target), inline `retain`/non-final `release` fast path.
* Template strings built by one exact-size allocation (needs a n-ary concat op or builder), array growth and element-release cost (`struct in array`), drop specialisation for known types.
* Make the OOM collector independent of candidate distribution (risk 1).
