# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 8)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r8, 2026-12-13) and `docs/stages/8.IR2/response-r7.md`.
Scope: verification of all 4 Round 7 fixes (`L-1` via `Fx::held`, `L-2` and `L-3` in S6, `3.6` `frees`/call summaries/`barriers` split, `O-1/O-2/O-4/O-4b` consumers of `frees`), plus audit for any new errors or gaps introduced by the r8 edits.
Severity discipline: `P1` strictly for unsoundness or a gate that cannot pass; `P2` for a real inconsistency or gap; `P3` for minor wording/cross-reference issues.

---

## Round 7 Fix Audit

All 4 Round 7 findings were checked against `spec.md` r8 and the codebase (`oxiscript-lower/src/{place,call,fx,expr,derive}.rs`, `oxiscript-ir/src/{opt,type_graph}.rs`, `oxiscript-check/tests/bad_actor_laws.rs`):

* **R7-01 (`L-1` via `Fx::held` / `finish_place`, borrowed `pv` per hop, `fn` -> `TOP`):** **Verified fixed.** `spec.md:820` retains borrowed `pv` before `cow_with` and pushes `pv` onto `Fx::held`, so `finish_place` (`place.rs:109`) releases it after `place_write` finishes using the reloaded child `r` and its descendants. Checked all three callers of `place_write` (`assign` at `place.rs:540-585`, `update_expr` at `place.rs:587-614`, `mutating_call` at `call.rs:253-312` where `finish_args` uses `rposition`/`remove` on `ops` with strictly older `ValueId`s before `finish_place(base)`): every count and borrow is balanced and valid under `O-1`/`O-2`.
* **R7-02 (`L-2` and `L-3` scheduled in S6 with tests and `Q-IR2-8`):** **Partially fixed — both L-2 and L-3 fixes as written in `spec.md:821-822` still have `O-2`/`O-4` soundness or gate gaps.**
  * **L-2 (`spec.md:821`)**: offers "flush only after the `array.get`" as a first alternative, which still fails `O-2` on `o.xs[other.idx]` and `o.xs[a.length - 1]` (mutated `other`/`a`), and leaves L-2 out of S6's fuel exception even though the sound alternative (excluding `Member` from `is_simple`) adds a `retain`/`release` pair on `box.xs[a.length - 1]` / `box.xs[other.idx]` relative to the commit `2e688e1` v1 baseline (**R8-01**).
  * **L-3 (`spec.md:822`)**: specifies consulting `CallSummaries` inside `oxiscript-lower` ("as `call.rs` does", which is false: `call.rs` never reads summaries and `CallSummaries` does not exist during lowering), misses transitive derived `lw.eq.*`/`lw.hash.*` callees (`O-4`), and misses borrowed arrays live across `aeq_loop`/`ah_loop` (`O-2`, plus a real use-after-free on `Evil[][]`) (**R8-02**).
  * Minor stale text in S6 gate (`spec.md:813`: "empty after L-1") (**R8-04**).
* **R7-03 (`3.6` `frees`, call summaries, three `barriers` predicates):** **Mostly fixed, with two leftover inconsistencies.** `frees` (`spec.md:218`) now lists only releasing/move-out ops (adding `getfield.take` and dropping "every consuming position"); call summaries (`spec.md:219, 739`) propagate `frees` only, reproducing `CallGraphDrops::scan_func` (`opt.rs:194-228`); and `spec.md:220` states the three distinct v1 barrier predicates (`dangerous`, `invalidates_borrow`, `try_pair`'s `UNIQUE_TEST`). However, `spec.md:220` omits `getfield.take` from `(1) Model::dangerous` (contradicting `barriers` being a superset of `frees` at line 207), and `EffectInfo` (`spec.md:206-207`) plus the S4 gate (`spec.md:811`) were not updated to match the three-predicate split (**R8-03**).
* **R7-04 (`3.6` consumers of `frees`):** **Verified fixed.** `spec.md:218` now names `O-1, O-2, O-4, O-4b`.

---

## Findings

### R8-01 — `P1` — L-2's first alternative fix ("flush only after `array.get`") still fails `O-2` on `o.xs[other.idx]` / `o.xs[a.length]`, and the sound alternative adds a `retain`/`release` pair not covered by S6's fuel gate
* **Location:** Sections 10.2 (line 773), 11 (`S6` gate, line 813; `L-2`, lines 821, 824), 12.1 (`Q-IR2-8`, line 848).
* **Evidence:**
  * `spec.md:821`:
    > `Fix: index_expr must not let the index's lowering flush the base's pending release (flush only after the array.get, or treat an index that contains a member read as not simple, which holds the base as v1 already does for non-simple indices).`
  * `oxiscript/oxiscript-lower/src/expr.rs:63-72, 846-905, 1030-1052`:
    * `is_simple` (`expr.rs:69`) returns `true` for `ExprKind::Member`.
    * In `o.xs[other.idx]` (where `o: Box` is unmutated, `Box.xs` is non-`#final`, and `other: Box` is a mutated local) or `o.xs[a.length - 1]` (where `a: i32[]` is a mutated local), `borrow_obj(o.xs, true)` leaves `pending_release` **empty** and returns borrowed `%av: [i32] = getfield Box.xs %o` (`c == 0`).
    * Lowering `index` calls `member()`, which calls `read_local` (emitting `retain %other` / `retain %a`), reads the field/length, and calls **`self.drop_o(b)`** (`expr.rs:869, 894`), emitting **`release %other`** (`Box`, whose `frees` reaches `[i32]`) or **`release %a`** (`[i32]`) **before** `Op::ArrayGet { arr: av, idx: iv }` (`expr.rs:1046`).
    * Even if `index_expr` defers `flush_pending()` until after `array.get`, `self.drop_o(b)` still emits `release %other` / `release %a` before `array.get`, so **`O-2` (`spec.md:649`) still rejects the function** (and fails S6's mandatory Ownership gate).
  * Conversely, the second alternative — removing `ExprKind::Member` from `is_simple` (`expr.rs:69`) — forces `simple = false`, so `borrow_obj(obj, false)` calls `self.expr(obj)` (`expr.rs:770`), which emits `retain %av` in `member()` (`expr.rs:867`), holds `%av` across `index`, and emits `release %av` after `array.get` (`expr.rs:1050`). That fixes **both** the UAF and `O-2`.
  * **Fuel gate mismatch:** relative to v1 at commit `2e688e1` (`spec.md:7`), removing `ExprKind::Member` from `is_simple` adds one `retain`/`release` pair on every `box.xs[arr.length - 1]` / `box.xs[other.idx]` at **opt 0** (and at **opt 1** whenever `index` frees a type reaching `xs`, where `opt` cannot elide the pair). Yet `spec.md:773, 813, 824, 848` (`Q-IR2-8`) allow fuel increases in S6 **only** for `L-1 and L-3` (`fuel never higher per call except the L-1 and L-3 pairs, counted and reported`), while `ir2_diff` runs at both opt 0 and opt 1 (`spec.md:757`).
* **Why it matters:** An S6 implementer who picks the spec's first option ("flush only after `array.get`") will still fail mandatory `O-2` on `o.xs[other.idx]` and `o.xs[a.length]`. An implementer who picks the second option (removing `Member` from `is_simple`) fixes both bugs, but will hit a fuel increase on the v1-vs-v2 S6 gate unless L-2 is either already merged into the v1 baseline before S6 or explicitly added alongside L-1 and L-3 in S6's counted fuel exception (`Q-IR2-8`). Drop the insufficient "flush only after `array.get`" alternative, require excluding `ExprKind::Member` from `is_simple` (with regression tests for both `make().xs[arr.length - 1]` and `o.xs[other.idx]`/`o.xs[a.length - 1]`), and align the S6 fuel exception / baseline wording.

---

### R8-02 — `P1` — L-3's fix is unimplementable as written (no call summaries in lowering, false `call.rs` claim) and still fails `O-2` on derived array loops (`aeq_loop`/`ah_loop`, plus real UAF on `Evil[][]`) and `O-4` on transitive derived callees
* **Location:** Section 11 (`L-3`, line 822).
* **Evidence:**
  * `spec.md:822`:
    > `Fix: retain each such argument around the call when the callee's summary can free its type (the O-4 rule), as call.rs does for ordinary calls.`
  * **1. Unsound under `O-2` (and real UAF) on array loops (`oxiscript/oxiscript-lower/src/derive.rs:58, 69, 230-260, 369, 517-546`):**
    * For `struct W implements Eq { es: Evil[]; }` (a legal program tested in `oxiscript/oxiscript-check/tests/bad_actor_laws.rs:416`), `ensure_derived_eq` loads `%fa = getfield W.es %a` and `%fb = getfield W.es %b` borrowed (`c == 0`), then loops in `aeq_loop` (`derive.rs:234-258`) reading `array.get %fa, %i` and calling `Evil.equals`. Whenever `W.es` is non-`#final` (mutated anywhere in the module) and `Evil.equals` has `frees` reaching `[ref Evil]`, retaining only the call arguments `%ea`/`%eb` around `Op::Call` leaves borrowed `%fa`/`%fb` killed by `O-2` after iteration 1, so iteration 2's `array.get %fa, %i` **fails `O-2`**. The same applies to `ah_loop` in `ensure_derived_hash` (`derive.rs:522-544`).
    * For nested arrays `struct W implements Eq { ess: Evil[][]; }`, even if `W.ess` is `#final`, the inner `%ea = array.get %fa, %i` (`derive.rs:253`) is **never** covered by `O-4b` (which covers only `#final` struct fields) and is live across the inner `aeq_loop` calling `Evil.equals`. If `Evil.equals` overwrites a shared global `g_ess[0] = []`, `%ea` is freed while the inner loop still reads from it — a **real use-after-free** even with call arguments retained.
    * Note on `O-1` balance: when `emit_eq_val` retains borrowed `av`/`bv` across `aeq_loop`, it must release them on **both** `done_blk` and the early-exit path to `false_blk` (`derive.rs:268, 279, 294, 305, 320`), e.g. via a local `loop_false` trampoline block, otherwise `O-1` rejects `false_blk` for disagreeing counts at the join.
  * **2. Incomplete under `O-4` on transitive derived callees (`derive.rs:261-271, 287, 299, 548, 560, 565`):**
    * For `struct Box<T extends Eq<T>> implements Eq { v: T; } struct W implements Eq { b: Box<Evil>; }` (`bad_actor_laws.rs:419`), `lw.eq.W` calls **derived** `@lw.eq.Box` (`derive.rs:287`), not a user method directly. Because `@lw.eq.Box` calls `Evil.equals`, its transitive `frees` summary reaches `Box`, so **O-4 rejects `lw.eq.W`** unless transitive derived callees that can reach a user `equals`/`hash` method are also retained around.
  * **3. Unavailable mechanism in lowering and false claim about `call.rs`:**
    * `CallSummaries` does not exist during `oxiscript-lower` — it is computed over the finished IR `Module` in `oxiscript-ir` (`spec.md:223`).
    * `oxiscript/oxiscript-lower/src/call.rs:52-95` (`eval_args`) never consults callee summaries; it evaluates arguments with `self.expr(a)`, which retains field/element loads unconditionally during lowering and leaves unnecessary pairs for `opt` to elide.
* **Why it matters:** Implementing L-3 literally from `spec.md:822` is impossible (no summaries in `oxiscript-lower`) and, even if approximated as "retain around direct user `equals`/`hash` calls", still fails S6's mandatory `O-2`/`O-4` gate on `W { es: Evil[] }`, `W { ess: Evil[][] }`, and `W { b: Box<Evil> }`. Instead, `derive.rs` can test statically from `Lw::user_method` over `ck.records`/`ck.unions` whether a type transitively reaches any user-defined `equals`/`hash` method (emitting zero extra pairs for all pure derived `Eq`/`Hash` at both opt 0 and opt 1), and when it does, retain borrowed arguments around the `Op::Call` (both direct user and transitive derived callees) and retain borrowed arrays across `aeq_loop`/`ah_loop` (releasing on both `done_blk` and early exit to `false_blk`); `opt 1` then elides pairs whose user method turns out to be pure.

---

### R8-03 — `P2` — `3.6` omits `getfield.take` from `Model::dangerous` (contradicting `barriers` superset of `frees`), and `EffectInfo` / S4 gate lag behind the three-predicate `barriers` split
* **Location:** Sections 3.6 (lines 206–207, 218–221) and 11 (`S4` gate, line 811).
* **Evidence:**
  * `spec.md:207`: `barriers` is declared `a superset of frees`.
  * `spec.md:218`: `frees` includes `the move-outs array.pop, getfield.take, setfield.swap of a value reaching X`.
  * `spec.md:220`: lists `(1) Model::dangerous ... array.pop ...` and adds `In v2 the new setfield.swap joins (1) like array.push (it may close a cycle)` — **omitting `getfield.take`**.
  * `spec.md:206-207`: `EffectInfo` still defines a single `pub barriers: Option<TypeSet>` with doc comment `v1's Model::dangerous + invalidates_borrow exactly (optimiser: RC elision, cursors)`, and `spec.md:811` (`S4` gate) still reads `the clobbers set must reproduce Model::dangerous + invalidates_borrow exactly, including the cycle-closing array.push, array.pop, clone and is_unique cases`, whereas `spec.md:220-221` rightly distinguishes `(1) dangerous` (no `is_unique`), `(2) invalidates_borrow` (`dangerous` + `is_unique` on `X` or `fn`), and `(3) try_pair` (`dangerous` + `Effects::UNIQUE_TEST`).
* **Why it matters:** Omitting `getfield.take` from `(1) Model::dangerous` breaks the `frees ⊆ barriers` invariant and would let `try_pair` / `O-3` ignore a move-out in S6 poll/cancel functions that `frees` (and `O-2`) treat like `array.pop`. Updating `spec.md:220` to put both `getfield.take` and `setfield.swap` in `(1)`, and aligning `EffectInfo` (lines 206-207) and the S4 gate (line 811) with the three-predicate wording of lines 220-221, prevents an implementer from collapsing `dangerous` and `invalidates_borrow` back into one `TypeSet` field.

---

### R8-04 — `P3` — Stale wording in S6 gate ("empty after L-1") and L-2 ("holds the base")
* **Location:** Section 11 (`S6` gate, line 813; `L-2`, line 821).
* **Evidence:**
  * `spec.md:813`: `the S4 report of new-check violations is empty after L-1` — omits `L-2` and `L-3`, whereas `spec.md:811` and `818` list all three (`L-1, L-2 and L-3`).
  * `spec.md:821`: `which holds the base as v1 already does for non-simple indices` — when `simple == false`, `index_expr` (`expr.rs:1031-1035`) calls `borrow_obj(obj, false)` -> `self.expr(obj)` -> `member()`, which releases the base and retains/holds the **array** `arr` itself (making `arr` owned with `c == 1` across `index`).
* **Why it matters:** Minor accuracy/consistency cleanup so the S6 gate and L-2 description match the rest of section 11 and `expr.rs`.

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R8-01 | P1 | 10.2, 11 (S6 gate, L-2), 12.1 (Q-IR2-8) | L-2's first alternative ("flush only after `array.get`") still fails `O-2` on `o.xs[other.idx]` / `o.xs[a.length]` (via `member()`'s `drop_o`); the sound alternative (removing `Member` from `is_simple`) adds a `retain`/`release` pair not covered by S6's L-1/L-3 fuel exception relative to commit `2e688e1` |
| R8-02 | P1 | 11 (L-3) | L-3 asks lowering to consult `CallSummaries` ("as `call.rs` does", false — `call.rs` retains unconditionally and summaries do not exist in `oxiscript-lower`), misses transitive derived `lw.eq.*`/`lw.hash.*` callees (`O-4`), and misses borrowed arrays live across `aeq_loop`/`ah_loop` (`O-2`, plus UAF on `Evil[][]` and `O-1` release on `false_blk`) |
| R8-03 | P2 | 3.6, 11 (S4 gate) | `3.6` line 220 omits `getfield.take` from `(1) Model::dangerous` (breaking `frees ⊆ barriers` from lines 207/218); `EffectInfo` (`206-207`) and S4 gate (`811`) still describe one combined `barriers`/`clobbers` set instead of the three predicates of `220-221` |
| R8-04 | P3 | 11 (S6 gate, L-2) | `spec.md:813` says "empty after L-1" instead of "L-1, L-2 and L-3"; `spec.md:821` says non-simple `index_expr` "holds the base" when `expr.rs:1031-1035` retains/holds the array `arr` |

**Counts:** P1 = 2, P2 = 1, P3 = 1 (Total: 4 findings).
