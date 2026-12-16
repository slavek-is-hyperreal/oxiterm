# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 7)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r7, 2026-12-13) and `docs/stages/8.IR2/response-r6.md`.
Scope: verification of all 3 Round 6 fixes (`frees`/`barriers` split, S4 byte-identity preservation, `cow_with` and L-1 soundness/scoping/counting/testing in S6, `Q-IR2-8`), plus full-lowering audit of `oxiscript-lower/src/` against mandatory `O-1`/`O-2`/`O-4` verification in S6.
Severity discipline: `P1` strictly for unsoundness or a gate that cannot pass; `P2` for a real inconsistency or gap; `P3` for minor wording/cross-reference issues.

---

## Round 6 Fix Audit

All 3 Round 6 findings were checked against `spec.md` r7 and the repository:

* **R6-01 (`is_unique` separated from `frees` into `barriers`):** **Verified fixed for `cow_with` / `O-2`.** `spec.md:204-207, 217-220, 648-649` separates `frees` (excluding `is_unique` and `clone`, used by `O-1`/`O-2`/`O-4`) from `barriers` (used by `O-3` and `opt`), so `cow_with`'s `is_unique cur` -> `clone cur` sequence (`oxiscript/oxiscript-lower/src/place.rs:484-493`) now passes `O-2`. See **R7-03** for two `barriers`/call-summary mismatches with `opt.rs` that still affect S4's byte-identity gate.
* **R6-02 (`clone` separated from `frees`, S4 report-only new checks, L-1 in S6, `Q-IR2-8`):** **Partially fixed.**
  * Non-recursive nested struct writes (`bad_actor_8l.rs:158-190`, `bad_actor_8l_robust.rs:111-121`) now pass `O-1`/`O-2`, because neither `is_unique` nor `clone` is in `frees` and the field's type cannot reach the parent's type.
  * Making the strengthened non-cursor `O-1`/`O-2` checks report-only in S4 (`spec.md:810`, keeping v1's skip predicate for `opt`) preserves S4's byte-identity gate against newly-rejected functions (subject to **R7-03**).
  * **However**, lowering change L-1 as specified (`spec.md:817`) still **fails `O-1`/`O-2` on its own S6 gate test `b.n.c.v = 1`** because `release pv` placed "after the last use of `pv`" kills the reloaded child `r` (**R7-01**).
  * In addition, auditing the remaining `GetField`/`ArrayGet`/`GlobalGet` sites in `oxiscript-lower/src/` uncovered **two more pre-existing lowering bugs** (`expr.rs` `index_expr`/`pending_release` and `derive.rs` `ensure_derived_eq`/`ensure_derived_hash`) that are both real use-after-free bugs in v1 and hard `O-1`/`O-2`/`O-4` failures when S6 makes Ownership verification mandatory (**R7-02**).
* **R6-03 (`A-2`, `A-4`, `O-4b` wording):** **Verified fixed** in `spec.md:651, 661, 663`.

---

## Findings

### R7-01 — `P1` — Lowering change L-1 places `release pv` "after the last use of `pv`", which always kills the reloaded child `r` under `O-2` and fails the S6 gate on its own test `b.n.c.v = 1`
* **Location:** Section 11 (`S6` gate, line 812; `L-1`, line 817).
* **Evidence:**
  * `spec.md:817`: `the lowering emits retain pv before the copy-on-write sequence and release pv after the last use of pv in the write statement, so pv is owned while the field is replaced.`
  * `spec.md:648` (`O-2`): `borrowed values (getfield, array.get, global.get, borrow block parameters) that are not covered by O-4b are used only while protected: no intervening operation whose frees set (3.6) can reach the borrowed object's type or that writes the field it was read from`
  * `oxiscript/oxiscript-lower/src/place.rs:375-397, 497-500` (`place_unique` for `Place::Field` + `cow_with`):
    ```rust
    // place.rs:386 (inside cow_ok): LAST use of `pv` in the write statement
    move |fx| Some(fx.fb.emit1(Op::GetField { field: fr2.clone(), obj: pv }, ft2.clone())),
    // returns `r` (or `unopt r`): BORROWED (c == 0, non-#final) to enclosing `place_write` (place.rs:308-318)
    // or outer `place_unique` (place.rs:376).
    ```
  * Trace of the S6 gate's own example `b.n.c.v = 1` (`struct N { c: N | null; v: i32 }`, `spec.md:812, 817`) with `release pv` emitted after `pv`'s last use:
    ```text
    cow_ok:
      %r: ref N? = getfield N.c %pv   ; last use of %pv; %r is borrowed (c == 0, non-#final)
      %ru: ref N = unopt %r           ; alias of %r (c == 0)
      release %pv                     ; %pv has type `ref N`; frees(release %pv) contains `N` -> O-2 KILLS %r / %ru!
    ; back in place_write (place.rs:309):
      setfield N.v %ru, %k1           ; O-1/O-2 FAILURE: use of dead %ru!
    ```
  * This is **unconditional** for every case of L-1: `pv` has type `P`, and `r` is loaded from field `P.f` of type `F`. Because `P` has a field of type `F`, `P` always reaches `F` in the type graph (`can_reach_ty(P, F) == true`), so `frees(release pv)` **always** contains `F`, killing `r` before any subsequent use of `r` in `place_write` or an outer `place_unique`.
* **Why it matters:** As specified, L-1 cannot pass the S6 mandatory Ownership gate on `b.n.c.v = 1` or on any deeper recursive chain (`b.n.c.c.v = 1`).
  **Required fix:**
  1. Do **not** release `pv` after `pv`'s last use inside `cow_ok`; instead push `pv` onto `Fx::held` right after `retain pv` so `finish_place` (`place.rs:109`) emits `release pv` **after `place_write` finishes using `r` and all descendants borrowed from it** (all three callers of `place_write` — `assign` at `place.rs:540-583`, `update_expr` at `place.rs:588-612`, and `mutating_call` at `call.rs:255-310` — already bracket `place_write` with `let base = self.held.len(); ... self.finish_place(base);`, and no `?`-exit or early return occurs inside `place_write`).
  2. Clarify L-1's scope and fuel count:
     * Only retain/hold `pv` when `pv` is actually **borrowed** (not when `parent` is `Place::Var(Slot::Ssa)` such as `let n: N = ...; n.c.v = 1;`, where `place_unique` at `place.rs:365` already returns an owned block parameter `q` with `c == 1`);
     * For a chain of `d` borrowed recursive hops (`b.n.c.c.v = 1`), L-1 emits one retain/release pair **per borrowed hop** whose field type can reach its parent's type (and note that because `fn` reaches `TOP` in `TypeGraph`, `can_reach_ty(field_ty, parent_ty)` also triggers on non-recursive nested structs whose inner struct holds a closure or a class referencing the outer struct).

---

### R7-02 — `P1` — S6 makes Ownership verification mandatory assuming L-1 is the only non-async lowering violation, missing two pre-existing `oxiscript-lower` bugs (`expr.rs` `index_expr`/`pending_release` and `derive.rs` `ensure_derived_eq`/`hash`) that fail `O-1`/`O-2`/`O-4` and cause real UAF
* **Location:** Sections 3.7 (line 239), 10.2 (line 772), 11 (`S4`, `S6`, `L-1`, lines 810, 812, 817), 12.1 (`Q-IR2-8`, line 841).
* **Evidence:**
  1. **`oxiscript/oxiscript-lower/src/expr.rs:63-72, 756-783, 870, 895, 903, 1026-1053` (`index_expr` + `borrow_obj` + `is_simple` + `pending_release`):**
     * `is_simple` (`expr.rs:63-72`) returns `true` for `ExprKind::Member` and `ExprKind::Binary`.
     * In `index_expr` (`expr.rs:1030-1046`), `let simple = self.is_simple(index); let arr = self.borrow_obj(obj, simple); ... let idx = self.expr(index); ... Op::ArrayGet { arr: av, idx: iv }`.
     * For any expression such as `make().xs[arr.length - 1]` or `b.xs[c.idx]` (where `b` is a mutated local, global, cell, or owned call result, and `Box.xs` is non-`#final`), `borrow_obj(obj, true)` pushes the owned base `bv` onto `self.pending_release` (`expr.rs:759`) and returns a borrowed `av = getfield Box.xs bv` (`c == 0`).
     * Next, `self.expr(index)` lowers `arr.length` or `c.idx`, and `member()` calls `self.flush_pending()` (`expr.rs:870, 895, 903`), which executes `std::mem::take(&mut self.pending_release)` (`expr.rs:774`) and emits **`release bv` BEFORE `array.get av, iv`** (`expr.rs:1046`).
     * On `make().xs[arr.length - 1]` (where `make()` holds the sole reference to `Box` and `Box.xs`), this is a **real use-after-free** (freeing `bv` and `av` before `ArrayGet`). Even without `pending_release` clobbering (e.g., `o.xs[a.length]` where `o` is unmutated and `a: i32[]` is a mutated local, or `o.xs[other.idx]` with mutated `other: Box`, or `o.xs[s1 === s2]` calling `lw.eq.*`), `self.expr(index)` emits a `release` or `call` whose `frees` reaches `av`'s type, killing borrowed `av` under `O-2` before `ArrayGet`.
  2. **`oxiscript/oxiscript-lower/src/derive.rs:57-80, 135-158, 253-323, 369-380, 432-443, 538-575` (`ensure_derived_eq` / `ensure_derived_hash`):**
     * Derived `lw.eq.*` and `lw.hash.*` load fields (`GetField`, lines 58, 69, 136, 147, 369, 432) and array elements (`ArrayGet`, lines 253, 254, 538) **borrowed** (`c == 0`) and pass them unretained to `Op::Call` of user-defined `equals` (`derive.rs:284-289, 310-312`) or `hash` (`derive.rs:557-562, 569-571`) methods, while also keeping borrowed array fields `av`/`bv` live across the loop (`derive.rs:244-258, 529-543`).
     * The type checker permits `struct W implements Eq { es: Evil[]; }` and `struct W implements HashEq { e: Evil; }` with impure user `equals`/`hash` (tested in `oxiscript/oxiscript-check/tests/bad_actor_laws.rs:387-424`).
     * Whenever a user `equals`/`hash` method has `frees` reaching the field, element, or enclosing array type (e.g., mutating a global, calling a closure, or even allocating and dropping a local temporary of that type), `lw.eq.*` / `lw.hash.*` has both a **real use-after-free** (if `equals`/`hash` overwrites the array slot holding `this`) and an **`O-4`/`O-2` failure** (`borrowed %ea passed to a call that can drop it`). v1 silently skipped optimising `lw.eq.*`/`lw.hash.*`; S6 turns that skip into a hard compiler internal error.
* **Why it matters:** S6 (`spec.md:812`) makes Ownership verification mandatory on every function (no skip), states L-1 is the only expected violation in the S4 report (`spec.md:810, 817`), and states L-1 is the **only** allowed fuel increase in S6 (`spec.md:772, 812, 841`). Both lowering bugs must be fixed (e.g., as L-2 and L-3 in S6, scoped to the affected cases: retaining/isolating `pending_release` and restricting `is_simple` in `expr.rs`; retaining borrowed elements/non-`#final` fields around user `equals`/`hash` calls in `derive.rs`), tested as regression tests, and included in S6's counted fuel exception (or Q-IR2-8) if any corpus/fuzz program hits them.

---

### R7-03 — `P2` — `3.6`'s `barriers` conflates three distinct v1 predicates (`CallGraphDrops`, `invalidates_borrow`, and `try_pair`'s unconditional `IsUnique` check), threatening S4 byte identity; `frees` self-contradicts on "every consuming position" and omits `getfield.take`
* **Location:** Sections 3.6 (lines 204–222), 9.3 (line 738), 11 (`S4`, line 810).
* **Evidence:**
  1. **Call summaries in v1 propagate `frees`, not `barriers`:** `spec.md:219, 222, 738, 810` says `barriers` reproduces `Model::dangerous + invalidates_borrow` (including `clone`, `array.push`, `is_unique`) and "`CallGraphDrops` becomes the `clobbers` part of the call summaries" (`738`). In v1 (`oxiscript/oxiscript-ir/src/opt.rs:194-229`), `CallGraphDrops::scan_func` collects **only** `frees` (`Release`, `SetField { init: false }`, `ArraySet`, `GlobalSet`, `ArrayPop`, imports, `CallClosure`, `Intrinsic`, `Load`, `Store`) — it does **not** include `Op::Clone`, `Op::ArrayPush`, or `Op::IsUnique`. If S4 computes a `Call`'s `barriers` by propagating callees' `barriers` instead of callees' `frees`, any caller of a defined helper containing `array.push`, `clone`, or `is_unique` changes its `barriers` set and breaks S4's byte-identity gate (`PG-1`).
  2. **`try_pair` vs `invalidates_borrow` on `IsUnique`:** `spec.md:219` states `barriers` (with `is_unique` restricted to `xty` or `fn`) is used by both RC elision R2/R3 (`try_pair`) and cursor inference (`O-3`). In v1, `try_pair` (`opt.rs:1644`) rejects **every** `Op::IsUnique { .. }` regardless of type (`Effects::UNIQUE_TEST`), whereas `invalidates_borrow` (`opt.rs:652-658`) rejects `Op::IsUnique` only when `strip_opt(ty(obj)) == strip_opt(xty) || matches!(strip_opt(xty), Ty::Fn(_))`. If S4 replaces `opt.rs:1644` with a `barriers` query instead of `Effects::UNIQUE_TEST`, R2/R3 will start eliding pairs across `is_unique` of unrelated types, breaking S4 byte identity.
  3. **`frees` self-contradiction and missing `getfield.take`:** `spec.md:218` lists `release and every consuming position` in `frees`, then in the next sentence excludes `array.push` (`not array.push (it releases nothing)`), even though `array.push` is a consuming position (`opt.rs:568`), as are `setfield.init` (`opt.rs:563`) and `closure.new` (`opt.rs:569`), none of which releases anything. Line 218 also includes `setfield.swap` and `array.pop` ("hands out the old value" / "ends the array's reference to the element") while omitting `getfield.take`, which has the same move-out semantics (nulling the field and returning an owned result).
* **Why it matters:** S4's gate requires byte-identical Wasm across the corpus (`PG-1`). Clarifying that (a) call summaries propagate `frees` (reproducing `CallGraphDrops::scan_func` for S4 byte identity), (b) `try_pair` checks `Effects::UNIQUE_TEST` plus `barriers`, and (c) `frees` lists only the actual releasing/move-out ops (dropping "every consuming position" and adding `getfield.take` alongside `array.pop`/`setfield.swap`) removes the ambiguity before S4 is implemented.

---

### R7-04 — `P3` — `3.6` still cites `F-6 kills` as a consumer of `frees`
* **Location:** Section 3.6 (line 218).
* **Evidence:** `spec.md:218` reads `(used by the verifier's aliveness rules O-1, O-2, F-6 kills)`. After `Unique` was deferred in round 2, `F-6` (`spec.md:501, 503, 680`) only checks `resizes` (for array `InBounds` and length snapshots) and never reads `frees`; meanwhile `O-4` (`spec.md:650`) does use `frees`.
* **Why it matters:** Minor cross-reference leftover.

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R7-01 | P1 | 11 (S6 gate, L-1) | L-1 places `release pv` "after the last use of `pv`" (`r = getfield P.f pv` in `cow_ok`), which always kills borrowed `r` under `O-2` (`P` reaches `F`), failing S6's own `b.n.c.v = 1` gate; must defer `release pv` via `Fx::held` / `finish_place` after `place_write` and scope to borrowed `pv` per hop |
| R7-02 | P1 | 3.7, 10.2, 11 (S4/S6/L-1), 12.1 (Q-IR2-8) | Mandatory Ownership in S6 assumes L-1 is the only non-async lowering violation, missing two pre-existing `oxiscript-lower` UAF & `O-1`/`O-2`/`O-4` bugs (`expr.rs` `index_expr`/`is_simple`/`pending_release` and `derive.rs` `ensure_derived_eq`/`hash` calling user methods on unretained loads) |
| R7-03 | P2 | 3.6, 9.3, 11 (S4) | `barriers` conflates `CallGraphDrops` (`frees`-only across calls), `invalidates_borrow`, and `try_pair`'s unconditional `IsUnique` check (`Effects::UNIQUE_TEST`), risking S4 byte-identity breakage; `frees` self-contradicts on "every consuming position" and omits `getfield.take` |
| R7-04 | P3 | 3.6 | `spec.md:218` still cites `F-6 kills` as a consumer of `frees` (leftover from `Unique`; `F-6` uses `resizes`, while `O-4` uses `frees`) |

**Counts:** P1 = 2, P2 = 1, P3 = 1 (Total: 4 findings).
