# Stage 8.Perf.2e - small-function IR inliner

Date: 2026-12-18. Status: in review. **Decision: the inliner is implemented, tested and proven, but OFF by default; opt 1 is unchanged byte for byte** (rule of D-67, amended 2026-12-17: an optimisation that does not pay off stays out). `OXI_INLINE=N` switches it on for callees of up to `N` instructions (`OXI_INLINE=16` is the tuned configuration measured below).

## 1. Goal and design

Retain/release elision, cursors and the fact producers work inside one function. A call of a small function hides the callee's `retain`/`release` pairs and facts from its caller. The inliner (`oxiscript-ir/src/inline.rs`) runs first in `opt::optimize_with`, on the module exactly as the lowering made it, and splices the body of a small callee into its caller so that the later passes see across the former call boundary. Nothing is deleted: the callee stays in the module.

What is inlined (default configuration `InlineOptions::DEFAULT`): a direct `call` of a function with one reachable block that ends in `ret`, at most 16 instructions (measured after the callee's own callees were inlined), not recursive, not exported, not an `async.*` thunk or `lw.itoa`, without attributes, raw memory ops, `refine` and without `is_unique` on a borrowed parameter. Callers that are `uncharged`, split async bodies, contain `await`, and modules in pre-split form are left alone.

**Ownership.** `rs = call g(a1, ..)` becomes `[retain a_i for every borrowed managed parameter without its own count] body [release a_i]` with the parameters renamed to the arguments and the results renamed to the operands of `g`'s `ret`. The protective pair stands in for the callee's assumption that a borrowed parameter is alive during the call; the caller's elision removes it when nothing between can drop the value. The reference-count model (`ownership::Model`) stays the final word: a caller whose inlined form the model cannot explain is retried one site at a time, a site that still fails is not inlined.

**Fuel (why the site policy exists).** wasmi charges the whole static cost of a region when it is entered. A body spliced behind an early exit of its region therefore costs fuel on the paths that leave early (`awfy_queens` +93 %, `string_template` +40 %, `awfy_permute` +27 % with the policy `Any`). `layout::fuel_positions` replays the code generator's region structure and the default site policy `Head` inlines only calls that run whenever their region is entered. Callees of several blocks (`multi_block`, `OXI_INLINE_MULTI=1`) are implemented but experimental and OFF: splitting the caller's block changes the dominator subtree sizes that decide which arm of a `br_if` becomes the wasmi `if`, which cost fuel (`awfy_bounce` +42 %, `lib_semver` +8 %).

Switches: `OXI_INLINE=0|N`, `OXI_INLINE_SITES=any|loop|head`, `OXI_INLINE_MULTI=1`; `Options.inline` in `oxiscript-lower`.

## 2. Static result (opt 1, wasmi fuel, inliner on = `OXI_INLINE=16`)

Results, traces and leak counts are identical at opt 0, opt 1 without the inliner and opt 1 with it on all 26 OxiPerf ports (`perf2e_inline::inliner_on_the_oxiperf_workloads`); fuel with the inliner is never higher than without it.

| port | ret/rel off | ret/rel on | call sites | inlined | fuel off | fuel on | change | frames (grown functions) |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| `awfy_bounce` | 2/4 | 2/4 | 14 | 7 | 3,825,410 | 3,820,595 | -0.1 % | 1 of 206 (max +1, max frame 11) |
| `awfy_cd` | 320/342 | 331/338 | 268 | 43 | 17,755,810 | 17,478,482 | -1.6 % | 11 of 314 (max +4, max frame 21) |
| `awfy_deltablue` | 96/109 | 117/113 | 196 | 60 | 852,118 | 843,880 | -1.0 % | 9 of 276 (max +3, max frame 19) |
| `awfy_json` | 19/22 | 23/23 | 119 | 19 | 22,188,267 | 22,146,176 | -0.2 % | 10 of 251 (max +3, max frame 11) |
| `awfy_list` | 3/13 | 3/13 | 19 | 2 | 3,211,184 | 3,211,184 | +0.0 % | 0 of 207 (max +0, max frame 0) |
| `awfy_mandelbrot` | 0/0 | 0/0 | 2 | 2 | 14,519,675 | 14,519,675 | +0.0 % | 0 of 200 (max +0, max frame 0) |
| `awfy_nbody` | 4/8 | 4/8 | 16 | 7 | 29,188 | 29,173 | -0.1 % | 1 of 210 (max +4, max frame 19) |
| `awfy_permute` | 0/1 | 0/1 | 9 | 2 | 4,148,824 | 4,148,824 | +0.0 % | 0 of 204 (max +0, max frame 0) |
| `awfy_queens` | 0/1 | 0/1 | 10 | 2 | 4,400,299 | 4,400,299 | +0.0 % | 0 of 206 (max +0, max frame 0) |
| `awfy_richards` | 54/72 | 62/76 | 59 | 26 | 113,323,791 | 113,323,602 | -0.0 % | 5 of 231 (max +4, max frame 18) |
| `awfy_sieve` | 0/1 | 0/1 | 2 | 2 | 12,464,762 | 12,464,762 | +0.0 % | 0 of 200 (max +0, max frame 0) |
| `awfy_storage` | 2/5 | 2/5 | 9 | 5 | 50,761,340 | 50,630,258 | -0.3 % | 1 of 206 (max +1, max frame 13) |
| `awfy_towers` | 4/5 | 4/5 | 14 | 2 | 20,029,365 | 20,029,365 | +0.0 % | 0 of 208 (max +0, max frame 0) |
| `json_tokenize` | 0/2 | 0/2 | 11 | 2 | 967,178 | 967,178 | +0.0 % | 0 of 203 (max +0, max frame 0) |
| `lib_base64` | 9/26 | 9/26 | 24 | 5 | 35,808,513 | 35,734,779 | -0.2 % | 0 of 220 (max +0, max frame 0) |
| `lib_color` | 1/25 | 1/25 | 81 | 15 | 1,519,448 | 1,516,697 | -0.2 % | 2 of 238 (max +4, max frame 31) |
| `lib_duration` | 16/188 | 16/185 | 134 | 26 | 2,113,988 | 2,104,685 | -0.4 % | 1 of 251 (max +1, max frame 12) |
| `lib_hex` | 6/18 | 6/16 | 16 | 5 | 70,580,836 | 70,531,448 | -0.1 % | 0 of 214 (max +0, max frame 0) |
| `lib_levenshtein` | 4/23 | 4/22 | 36 | 17 | 7,993,685 | 7,972,871 | -0.3 % | 1 of 214 (max +1, max frame 19) |
| `lib_semver` | 97/341 | 100/332 | 214 | 42 | 7,459,010 | 7,455,928 | -0.0 % | 1 of 287 (max +1, max frame 10) |
| `map_set` | 0/4 | 0/4 | 43 | 19 | 981,052 | 976,454 | -0.5 % | 4 of 220 (max +3, max frame 16) |
| `matmul` | 0/3 | 0/3 | 2 | 2 | 341,839 | 341,839 | +0.0 % | 0 of 201 (max +0, max frame 0) |
| `sort` | 0/2 | 0/2 | 6 | 3 | 1,072,079 | 1,070,079 | -0.2 % | 0 of 202 (max +0, max frame 0) |
| `string_template` | 1/17 | 1/17 | 8 | 2 | 1,251,323 | 1,251,323 | +0.0 % | 0 of 203 (max +0, max frame 0) |
| `tree` | 4/5 | 4/5 | 10 | 3 | 1,165,476 | 1,118,884 | -4.0 % | 0 of 203 (max +0, max frame 0) |
| **total** | 642/1237 | 689/1227 | | | 398,764,460 | 398,088,440 | -0.17 % | |

The gain is small (fuel -0.17 % in total; `tree` -4.0 %, `awfy_cd` -1.6 %, `awfy_deltablue` -1.0 %, the rest within +-0.5 %) and the static retain/release count goes **up** (642/1237 -> 689/1227): the protective retain a borrowed-parameter callee needs is mostly not removed again. The `frames` column is the Wasm frame size (locals) of the functions that grew; the largest frame after inlining is 31 slots, so the host's frame ceiling is not in play.

## 3. Run time: inliner on against off

OxiPerf at the release `oxiperf` binary, the arms differ only by `OXI_INLINE=0` (off) and the tuned inliner (`on`: at the time of the measurement that was the default, the same configuration as `OXI_INLINE=16`). Engines `oxiscript-wasmi` (fuel on) and `oxiscript-w2c2` (checks on, fuel off), all 27 AWFY and library workloads that run on both, `--invocations 3 --iters 5 --warmup 1`, `taskset -c 2,3 --pin-core 2`, five rounds alternating (order swapped in even rounds), medians of the five per-round medians, under `host-measurement.lock` and `PERF_RUNNING`. One machine, **indicative**.

| workload | wasmi off ms | wasmi on ms | on/off | w2c2 off ms | w2c2 on ms | on/off |
|---|---:|---:|---:|---:|---:|---:|
| `awfy_bounce` | 167.04 | 162.13 | 0.971 | 13.08 | 13.26 | 1.014 |
| `awfy_cd` | 214.85 | 205.55 | 0.957 | 12.24 | 11.99 | 0.979 |
| `awfy_deltablue` | 295.53 | 288.52 | 0.976 | 14.68 | 14.44 | 0.984 |
| `awfy_havlak` | 13678.25 | 13169.27 | 0.963 | 719.90 | 729.98 | 1.014 |
| `awfy_json` | 345.31 | 348.72 | 1.010 | 23.38 | 23.78 | 1.017 |
| `awfy_list` | 14.41 | 14.83 | 1.029 | 1.18 | 1.17 | 0.989 |
| `awfy_mandelbrot` | 269.13 | 269.44 | 1.001 | 56.37 | 56.43 | 1.001 |
| `awfy_nbody` | 802.23 | 798.99 | 0.996 | 70.13 | 71.10 | 1.014 |
| `awfy_permute` | 173.51 | 177.81 | 1.025 | 11.90 | 11.83 | 0.994 |
| `awfy_queens` | 155.58 | 156.26 | 1.004 | 12.48 | 12.64 | 1.013 |
| `awfy_richards` | 137.40 | 141.01 | 1.026 | 8.58 | 9.02 | 1.052 |
| `awfy_sieve` | 245.15 | 246.03 | 1.004 | 16.82 | 17.00 | 1.011 |
| `awfy_storage` | 292.38 | 287.15 | 0.982 | 17.99 | 17.90 | 0.995 |
| `awfy_towers` | 134.06 | 133.79 | 0.998 | 10.32 | 10.41 | 1.009 |
| `json_tokenize` | 92.71 | 94.47 | 1.019 | 7.10 | 6.97 | 0.982 |
| `lib_color` | 153.94 | 152.24 | 0.989 | 8.89 | 8.91 | 1.002 |
| `lib_duration` | 180.70 | 180.92 | 1.001 | 10.58 | 10.47 | 0.990 |
| `lib_hex` | 433.56 | 441.18 | 1.018 | 27.83 | 27.80 | 0.999 |
| `lib_levenshtein` | 151.14 | 151.12 | 1.000 | 14.36 | 14.28 | 0.994 |
| `lib_semver` | 154.65 | 154.81 | 1.001 | 8.40 | 8.53 | 1.015 |
| `lib_stackblur` | 761.91 | 728.42 | 0.956 | 57.36 | 58.84 | 1.026 |
| `map_set` | 56.85 | 52.25 | 0.919 | 4.77 | 4.77 | 1.001 |
| `matmul` | 68.77 | 66.59 | 0.968 | 2.91 | 2.90 | 0.998 |
| `sort` | 117.86 | 118.50 | 1.005 | 10.14 | 10.14 | 1.000 |
| `string_template` | 119.85 | 123.22 | 1.028 | 10.24 | 10.38 | 1.014 |
| `tree` | 129.95 | 125.99 | 0.970 | 10.02 | 10.14 | 1.011 |
| `geomean` | 0.9939 | n | 27 | 1.0042 | n | 27 |

Geometric mean on/off: **wasmi 0.994, w2c2 1.004**. Round 2 overlapped a foreign unpinned `sha256sum` (about 09:00-09:10). Leaving round 2 out gives 0.991 and 1.003, but single rows shift by about 0.04 (wasmi `awfy_permute` 1.025 -> 0.981, `lib_base64` 1.029 -> 0.989, `lib_levenshtein` 1.000 -> 1.021). Round 2 was not repeated: every row is the median of five rounds, so no replacement of one round can bring either geomean to 0.98 or change the outcome of the rule.

**Decision by the rule.** Keep ON only if the geomean of wasmi or w2c2 is <= 0.98, or at least two workloads gain >= 5 %, with no workload slower than 1.02 beyond noise. Measured: geomean 0.994 / 1.004 (rule: <= 0.98: not met); wasmi `map_set` -8 % (all five rounds) is the only row >= 5 %; `awfy_richards` +5.2 % and `lib_stackblur` +2.6 % on w2c2, and on wasmi `string_template` +2.8 %, `awfy_list` +2.9 % (slower in all five rounds, 1.010-1.036, with identical fuel: a code-layout or dispatch effect, not noise), `awfy_permute` +2.5 %, `lib_base64` +2.9 % and `awfy_richards` +2.6 % are slower than 1.02. **The inliner does not pay off yet: default OFF.** Opt 1 therefore stays byte-identical to the base (`ir2_diff` full matrix, 2328 compilations, section 5). The wasmi `map_set` gain (-8 % wall for -0.6 % fuel) is not explained by fuel; it is a wasmi dispatch effect and does not reproduce on w2c2.

**What could make it pay:** eliding the protective pairs / cursors across the call boundary (the retain count rises today because every borrowed parameter of a callee gets a protective retain that the caller cannot always drop), and the fact producers seeing across calls. That is a next step (a future opt 2 candidate), not part of this slice.

## 4. `string_template` on w2c2 (S7 open question)

S7 saw +6.6 % wall with -4.4 % fuel for bounds facts on (production) against `OXI_FACTS=nonnull`. Reproduced under locks, 10 alternating rounds (`--invocations 5 --iters 10 --warmup 2`, inliner off in both arms): **w2c2 +2.4 % (production slower in 9 of 10 rounds, median ratio 1.024)**, while `wasmi-nofuel` is **-5.6 %** (production faster). So the effect is real but small and specific to the native back end.

Most likely cause (inferred from the generated code and the disassembly; no hardware counters, `perf_event_paranoid` forbids them here). The Wasm differs in one function (the row-building function): production drops the bounds check on `a[idx]` and the overflow test of `idx + 1`, 13 instructions fewer in the loop; the C that w2c2 writes is a strict subset of the other arm's (the diff of that function is only the two deleted checks and renumbered labels). The machine code is nevertheless different in a way the check removal does not explain: `f4` is 0xc2c bytes (762 instructions) with the facts off and 0x81e bytes (505) with them on, and the callees differ: with facts off gcc inlines the small copy helper into `f4` as five inline `memmove` sequences plus a clone specialised for a constant argument (`f41.constprop.5`), with facts on it keeps five out-of-line calls of `f41.constprop.0` (nine calls in total instead of four plus the inlined copies). That is most likely gcc's inlining and constant-propagation cloning budget (`-O3 -flto`) reacting to the changed size of `f4`, **not** a flaw in our code generation: our output has strictly fewer operations in both the Wasm and the C. No fix in our code is small and safe (it would be steering gcc's heuristics, for example with `always_inline` on the w2c2 helper, a back-end change outside this slice); recorded as an open observation for the OxiPerf native back end (8.Perf.3 / `8.Lab`).

## 5. Gate

All with the default (inliner off) unless noted; the remote runs are the one-off build container (`rb.sh`), the rest local.

| check | result |
|---|---|
| `ir2_diff` full matrix (2328 compilations) against the manifest written by the base `dev` commit `afdfb96f` | byte-identical, passes (default = inliner off) |
| `ir2_diff` with `OXI_INLINE=16` | all modules round-trip through the text form, nothing panics |
| `cargo test -p oxiscript-ir -p oxiscript-lower -p oxiscript-wasm -p oxiscript-runtime -p oxiscript-cli`, debug | passes (remote) |
| same, `--release` | 1592 tests passed, 0 failed |
| same, `--release` with `OXI_OWNERSHIP=1 OXI_SLOTCHECK=1` (strict) | 1592 passed, 0 failed |
| same, `--release`, strict **and `OXI_INLINE=16`** | 1592 passed, 0 failed (the inlined code that stays in the tree is proven) |
| `p2e_generated` (12 generated call-heavy modules, 60 native builds) | 1200 calls compared with wasmi (270 trapping), 445 sites inlined, native fuel 247,228 -> 202,950, **0 calls dearer** |
| `cargo test --release -p oxiscript-native` (w2c2, `OXI_REQUIRE_W2C2=1`) | 141 passed, 0 failed |
| same with `OXI_OWNERSHIP=1 OXI_SLOTCHECK=1` | 141 passed, 0 failed |
| same with strict **and `OXI_INLINE=16`** | all pass except `fuel_cost_t7::t7_units_equal_the_recorded_cost_table_v2_numbers` (`awfy_richards` opt 1: 172,794,187 vs the recorded 172,794,629 units): that test pins the recorded fuel numbers of the compiler without the inliner, so it moves when the inliner is on by design; it passes in the default configuration |
| `cargo clippy -D warnings` (ir, lower, wasm, native, cli, all targets) | clean (7 lints in `inline.rs` fixed, test files take the repo's usual `#![allow(clippy::pedantic, clippy::nursery)]`) |
| `scripts/oxiscript-gate.sh quick`, `node scripts/check-docs.mjs` | `gate quick` (local): every crate, targets-web and clippy green except one test: `oxiscript-cli` `servers_g3::an_idle_server_does_not_use_up_the_run_time_limit` failed once (`Connection refused` on the server's port while the machine was loaded by another session's builds); it passed 3 of 3 reruns alone and the same package passed in the remote debug, release and strict runs, so it is a timing flake of a localhost server test, unrelated to this slice (the inliner is off by default). `check-docs`: ok |

## 6. Compile time

Measured with the inliner on (clean builds under locks, release): corpus 1.017x, `f1_frames` 0.999x against the base; cumulative against v1 about 1.22 (limit 2x, D-67). With the default (inliner off) the pass does not run and the figures equal the base.

## 7. Deviations and test-helper changes

* Two tests that read lowering IR shapes now compile through `compile_full_noinline` (`oxiscript-lower/tests/common/mod.rs`): `bad_actor_s5_r2::array_const_only_for_all_constant_scalars` and `programs_hard::p51_...`. Their assertions are unchanged; the helper only guarantees the inliner is off for them, so they keep testing the lowering's own shapes. (With the inliner off by default they would pass unchanged; the helper is kept so `OXI_INLINE=16` in the environment cannot change what they check.)
* `InlineOptions::default()` is `OFF` (was the tuned set); `from_env()` returns OFF unless `OXI_INLINE=N`, N > 0.
* `multi_block` is an experiment (OFF everywhere); fuel with it on: see the tests of `perf2e_inline` (`OXI_INLINE_MULTI=1`).

## 8. Risky spots for the BAD ACTOR round

1. `needs` (which borrowed parameters need a protective retain) is decided by `Model::step` at the call site; a wrong answer is a use-after-free that only the strict Ownership level (`OXI_OWNERSHIP=1`) and the leak/trace differential see.
2. `apply_sites` renumbering of blocks for `multi_block` (experimental, OFF).
3. The `is_unique` ban: a protective retain would change the answer of `is_unique` on a borrowed parameter; a callee that tests it is never inlined.
4. `layout::fuel_positions` duplicates the region logic of `layout::order`; if the code generator's region structure changes, the policy `Head` silently loses its meaning (it would cost fuel, never correctness; the fuel comparison of `inliner_on_the_oxiperf_workloads` guards it).
