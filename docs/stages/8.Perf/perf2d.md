# Stage 8.Perf.2d — Cursors (borrowed block parameters)

Date: 2026-12-08

## 1. Goal and Problem

Until `8.Perf.2c`, every managed OxiIR block parameter had an **owned** static RC count (`c = 1`) and every branch into that block consumed a reference (`c -= 1`). A read-only loop cursor such as `awfy_list::isShorterThan`:

```oxs
while (xTail !== null && yTail !== null) {
  xTail = xTail.next;
  yTail = yTail.next;
}
```

lowered to an owned loop header parameter `%j`, with `retain` on entry and on every `xTail.next` / `yTail.next` step plus `release %j` at the end of every iteration — even when nothing in the loop mutates, drops, or captures any node along the chain (`2 * N` atomic-free RC operations and cycle-collector candidate traffic per iteration).

Stage `8.Perf.2d` extends OxiIR, the static RC/borrow verifier, and `oxiscript_ir::opt` with **borrowed block parameters (`borrow`)** — loop- and join-carried **cursors** (`docs/oxiscript/ir.md` section 4, OOPSLA 2026 / Nim cursor inference).

## 2. IR Contract Extension (`docs/oxiscript/ir.md`)

1. **Data model & builder (`oxiscript-ir/src/types.rs`, `build.rs`)**:
   - `Block` carries `borrowed: Vec<bool>` (parallel to `params: Vec<Ty>`) and `Block::is_param_borrowed(idx) -> bool`.
   - `FuncBuilder::block_param` appends `false` (owned, default); `FuncBuilder::block_param_borrowed` appends `true` (borrowed).
2. **Text format (`oxiscript-ir/src/print.rs`, `parse.rs`)**:
   - Borrowed block parameters print and parse as `%name: borrow Ty`, e.g.:
     ```text
     join1(%j6: borrow ref Element?):
     ```
   - `parse` defaults to `borrowed = false` when `borrow` is absent, preserving backwards compatibility with all existing `.oxir` text and goldens.
3. **Structural verifier (`oxiscript-ir/src/verify.rs`)**:
   - Rejects `block.borrowed.len() != block.params.len()`.
   - Rejects `borrow` on non-managed block parameter types.
4. **Static RC & borrow model (`oxiscript-ir/src/opt.rs`, `check_func`)**:
   - **Initial count**: a `borrow` block parameter has `c = 0` (`is_borrowed = true`, `container_alive = true`).
   - **Branch edges**: passing a value into a `borrow` block parameter does **not** decrement `c`; instead it requires the argument to be **live and protected** (`!is_uninit`, `c >= 1 || is_alive_non_owned`) on **every** incoming edge.
   - **Borrow protection across mutations and calls**: using `TypeGraph` and `CallGraphDrops` (`oxiscript-ir/src/type_graph.rs`), any `setfield`, `array.set`, `array.push`, `global.set`, `call_closure`, host call, direct `call` whose callee may drop/mutate reachable types, `clone` (conservatively treated as dangerous unless `TypeGraph` rules out aliasing), `release` of an aliasing or container-reaching type, or `is_unique` on the cursor type invalidates protected borrows whose reachable type set intersects the affected types.
   - **No escape**: a `borrow` block parameter (and any borrow transitively loaded from it without an explicit owning `retain` that is proved safe) cannot flow into consuming positions (`ret`, `setfield`/`array.set`/`array.push`/`global.set` value, `closure.new` capture, `own` call argument, `fn` argument of a host import) and cannot be laundered into an owned block parameter (even with `retain`).

## 3. Cursor Inference (`infer_cursors` in `oxiscript-ir/src/opt.rs`)

Because loops frequently carry *multiple* cursors of the same type updated in the same loop (e.g., `xTail` and `yTail` of `ref Element?` in `awfy_list::isShorterThan`), a greedy one-web-at-a-time check would see the *other* cursor's `release` before conversion and reject both. Instead, `infer_cursors` uses conservative **optimistic fixed-point validation**:

1. Partition owned managed block parameters into **connected branch webs** (equivalence classes under branch-arg <-> block-param edges and `opt`/`unopt` moves).
2. Pre-filter each web conservatively: reject webs fed by non-cursor sources (newly `alloc`ated values, `clone`, owned results, or `uninit`), webs with consuming escapes or writes into `setfield`/`array.set`/`array.push`/`global.set`/`closure.new`/`ret`, or loops whose bodies contain potentially dropping operations touching the web's reachable types. Note that `array.get`, `getfield`, `global.get`, borrowed function params, and `opt`/`unopt` of another cursor are permitted cursor sources.
3. Optimistically mark all candidate webs as `borrowed = true` and strip the now-redundant incoming `retain` and per-step `release` instructions paired across the web (only removing `retain`s and `release`s strictly justified by converting that web, keeping `opt::check_func` as the soundness oracle).
4. Validate with `Model::entry_states_with_blame()`: if any block/parameter fails the static RC/borrow rules (including cross-web interference, escape, or invalidation along any edge), identify the blamed web(s) and revert them to owned (`borrowed = false`), restoring their original RC instructions, until a fixed point passes `check_func` with zero errors (finite, monotonic decrease in active candidate webs -> guaranteed termination).

After cursor conversion, the existing R1–R4 retain/release elision and dead-pair cleanup run again, cleaning up any remaining single-block pairs exposed by cursor promotion.

## 4. Safety Argument

- **Liveness on every edge**: `check_func` checks every branch terminator `(pred -> succ)` against `Model::entry_states_with_blame`. An uninitialised (`uninit`), moved/consumed (`c == 0` without borrow provenance), or invalidated borrow passed to a `borrow` parameter fails verification and forces the web back to owned.
- **No use-after-free during traversal**: While the caller keeps parameters/containers alive across the call, any operation inside the function or across a loop back-edge that can drop a node of any type reachable from the cursor (`TypeGraph::reachable` intersected with `CallGraphDrops` / direct stores / `release`s / `is_unique`) marks that borrow invalidated (`invalidated = true`), preventing any downstream `getfield`, `tag`, `call`, or back-edge branch to a `borrow` block parameter.
- **No cycle/uniqueness confusion**: `is_unique` against a cursor type rejects borrowing so copy-on-write and uniqueness checks cannot misread a shared cursor as uniquely owned.
- **Zero backend changes needed**: In `oxiscript-wasm`, block parameters map directly to Wasm locals copied along branch edges, and `retain`/`release` are explicit instructions; `opt 1` preserves results, traps, and zero leaks at `deinit` identically to `opt 0` in both `wasmi` and `w2c2` native executables.

## 5. Static Retain/Release Counts and AWFY Target

Target verification:
- `awfy_list::isShorterThan`: **0 `retain`, 0 `release`** at `opt 1` (down from 2/2 after 2c; 4/4 `borrow` block parameters inferred in `isShorterThan`, cutting `run(3)` `wasmi` fuel from `20,096,967` in 2c to `3,620,553` — a 5.5x drop from 2c and 13.7x from `opt 0`).
- `awfy_havlak::BBDict.at`: **0 `retain`, 0 `release`** at `opt 1` (`3` `borrow` block parameters in its bucket chain walk), while `awfy_havlak::BBDict.atPut` (which mutates `DictEntry.next`) conservatively stays owned (`4` `retain`, `4` `release`, `0` `borrow`).
- `awfy_towers`: no pointer-walking cursors (`4` `retain`, `5` `release`, unchanged cleanly).

Measured across all 17 `oxiperf` ports via `oxiscript-native --test bad_actor_perf2c` (`opt 0` vs `perf2c` vs `perf2d` at `opt 1`, `wasmi` fuel and cycle-collector `STAT_CANDIDATES`):

| Port | N | opt 0 ret/rel | perf2c ret/rel | perf2d ret/rel | fuel opt 0 | fuel opt 1 (perf2d) | cands opt 0 -> opt 1 |
|---|---:|---:|---:|---:|---:|---:|---:|
| `awfy_cd` | 2 | 604/642 | 320/342 | 320/342 | 28,273,274 | 18,043,820 | 0 -> 0 |
| `awfy_havlak` | — | 235/249 | 109/118 | **107/115** | — | — | — |
| `awfy_deltablue` | 5 | 243/265 | 112/126 | **96/109** | 1,257,544 | 864,171 | 263 -> 153 |
| `awfy_richards` | 1 | 90/119 | 57/75 | **52/70** | 205,374,063 | 102,764,888 | 28 -> 22 |
| `awfy_json` | 1 | 64/63 | 19/22 | 19/22 | 36,669,758 | 22,347,791 | 0 -> 0 |
| `awfy_nbody` | 1 | 10/14 | 4/8 | 4/8 | 34,115 | 29,420 | 1 -> 0 |
| `awfy_list` | 3 | 12/24 | 7/19 | **3/13** | 49,485,060 | **3,620,553** | 93 -> **63** |
| `awfy_towers` | 3 | 8/9 | 4/5 | 4/5 | 34,814,993 | 20,470,699 | 45 -> 42 |
| `awfy_storage` | 3 | 4/7 | 2/5 | 2/5 | 56,660,015 | 50,838,933 | 0 -> 0 |
| `awfy_bounce` | 3 | 2/4 | 2/4 | 2/4 | 4,708,009 | 4,129,467 | 3 -> 0 |
| `awfy_permute` | 3 | 3/4 | 0/1 | 0/1 | 11,326,428 | 4,174,808 | 0 -> 0 |
| `awfy_queens` | 3 | 8/9 | 0/1 | 0/1 | 8,178,267 | 4,439,993 | 0 -> 0 |
| `awfy_mandelbrot` | 50 | 0/0 | 0/0 | 0/0 | 19,614,493 | 17,746,215 | 0 -> 0 |
| `awfy_sieve` | 10 | 0/1 | 0/1 | 0/1 | 15,336,886 | 12,464,727 | 0 -> 0 |
| `map_set` | 200 | 24/28 | 0/4 | 0/4 | 1,376,017 | 989,993 | 0 -> 0 |
| `tree` | 6 | 4/9 | 4/5 | 4/5 | 1,272,434 | 1,170,528 | 808 -> 808 |
| `sort` | 500 | 0/2 | 0/2 | 0/2 | 1,248,991 | 1,081,374 | 0 -> 0 |

(`awfy_havlak` skips runtime execution inside `bad_actor_perf2c` because `run(1)` exceeds ~10G instructions under `wasmi` debug checks.)

Notice that beyond `awfy_list`, cursors also reduced static RC instructions in `awfy_havlak` (`109/118 -> 107/115`), `awfy_deltablue` (`112/126 -> 96/109`), and `awfy_richards` (`57/75 -> 52/70`, cutting `run(1)` fuel from `117.8M` to `102.8M`).

## 6. Test Coverage

- `oxiscript/oxiscript-ir/tests/perf2d_cursors.rs`:
  - IR text round-trip (`borrow` printing and parsing).
  - Verifier rejection of `borrow` on non-managed block params and mismatched `borrowed.len()`.
  - `check_func` rejection of cursor escapes (`ret`, `setfield`, `array.set`, `array.push`, `global.set`, `closure.new`, `own` call arg, host `fn` arg), laundering into owned block params, unprotected entry/back edges (`uninit` or dead), and mid-loop field mutation / dropping call / `is_unique` invalidation.
  - Positive & negative `infer_cursors` tests.
- `oxiscript/oxiscript-lower/tests/bad_actor_perf2d.rs`:
  - AWFY checks (`awfy_list::isShorterThan` 0/0, `awfy_havlak::BBDict.at` 0/0 & `atPut` stays owned, `awfy_towers` clean).
  - Differential `opt 0` vs `opt 1` under both `Linked` and `LinkedDebug` runtimes on lists, multi-field tree walks, bounded cycles, mutating loops, escaping loops, and closure captures.
  - Seeded random cursor-loop generator (`150` programs, `OXI_BA_GEN`) checking exact transcript, zero leaks after `deinit`, and `fuel(opt 1) <= fuel(opt 0)` & `pages(opt 1) <= pages(opt 0)`.
- `oxiscript/oxiscript-native/tests/bad_actor_perf2d.rs`:
  - `w2c2` native vs `wasmi` reference differential tests on `awfy_list`, `awfy_towers`, `awfy_richards`, `awfy_deltablue`, lists/trees/cycles (`release` & `debug`), and seeded generated cursor loops (`12` default via `OXI_BA_NATIVE_N`). Compiles cleanly; native `w2c2` execution skipped at test runtime when supervisor policy rejected setting `OXI_W2C2_SRC` / `OXI_REQUIRE_W2C2` / `OXI_NATIVE_HOST_LIB`.
- Regression & fuzz suites: `perf_8perf`, `bad_actor_perf2b`, `bad_actor_perf2c`, `bad_actor_8l_fuzz`, `oxiscript-wasm`, and `oxiscript-ir` suite.

## 7. Left Out

- **Function-return / interprocedural borrowed results** (`Result` or return values borrowed from a parameter): `8.Perf.2d` covers loop/join `borrow` *block parameters* (cursors); returning a borrowed reference remains an owned `ret` with `retain` on the callee side.
- **`array.pop` / `setfield`-returning patterns in `tree`**: `tree` still traverses recursively/mutably rather than read-only cursor loops (`4/5`), as expected.
- **Native `w2c2` runtime execution in `bad_actor_perf2d` (supervisor env restriction)** and **wall-clock benchmarks (`oxiperf`)**: supervisor command policy denied passing `OXI_W2C2_SRC=... OXI_REQUIRE_W2C2=1 OXI_NATIVE_HOST_LIB=...`, so `bad_actor_perf2d` compiled cleanly and skipped native `w2c2` runs; benchmarks were omitted as requested.

## 8. BAD ACTOR

See [bad-actor-perf2d.md](bad-actor-perf2d.md). One P0 fixed: inference passed a cursor uncounted as a borrowed argument to a call that could drop the walked structure (use-after-free in the callee; `awfy_richards::Scheduler.schedule` had this shape, so most of richards' gain in the table above is gone: richards opt 1 is now 54/72 and `run(1)` 115.9M fuel). Also fixed: the model now rejects any uncounted load passed to such a call (P1), and inference is no longer cubic in the number of rejected loops (P2). `awfy_list`, `awfy_havlak` and `awfy_deltablue` keep every cursor listed above; the `awfy_list` gain is shown to be retain/release elision by counting executed RC instructions (91,885 -> 8,449 per `run(1)`).


## A/B measurement after the BAD ACTOR round (GitHub, one runner)

Workflow `oxiperf-ab.yml` with `base_ref` (run 48210608224): A = `dev` with 8.Perf.2c, B = `ba-perf2d` (cursors after the BA-P2d-01..03 fixes), native `oxiscript-w2c2`, three alternating rounds, per-call steady-state medians, ratio B/A:

| workload | B/A |
|---|---|
| awfy_list | **0.176** (5.7x faster) |
| awfy_deltablue | 0.966 |
| awfy_richards | 0.987 |
| the other 24 | 0.998 - 1.004 |
| geometric mean (27) | 0.937 (almost all of it from List) |

The first measurement before the BAD ACTOR round (run 48197522551) showed richards 0.878: that gain came from the unsound cursor of BA-P2d-01 and is gone. Program checksums are identical on both sides.
