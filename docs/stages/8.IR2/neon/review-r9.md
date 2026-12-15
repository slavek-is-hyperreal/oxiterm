# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 9)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r9, 2026-12-13) and `docs/stages/8.IR2/response-r8.md`.
Scope: verification of all 4 Round 8 fixes (`R8-01`..`R8-04`), check for regressions or inconsistencies introduced by the r9 edits, and spot-check of remaining code/spec boundaries (`opt.rs`, `place.rs`, `async_fn.rs`, `async_types.rs`, `async_expr.rs`, `handle.rs`, `meter.rs`, `verify.rs`).
Severity discipline: `P1` strictly for unsoundness or a gate that cannot pass; `P2` for a real inconsistency or gap; `P3` for minor wording/cross-reference issues.

---

## Round 8 Fix Audit

All 4 Round 8 findings were verified against `spec.md` r9 and the codebase:

* **R8-01 (`L-2` index-expression lowering bug and S6 fuel baseline):** **Verified fixed.** Per the deliberate lead decision, `L-2` is removed from the spec; the index-expression UAF is recorded as a pre-existing bug in today's compiler fixed beforehand by the 8.4 wave BAD ACTOR round (`spec.md:813, 815, 820, 823`), with the post-fix compiler as the fuel baseline of every 8.IR2 gate (`spec.md:775, 815, 823, 849`). No stale references to `L-2` remain.
* **R8-02 (`L-3` derived `equals`/`hash` lowering bug and S6 fuel baseline):** **Verified fixed.** `L-3` is removed with the same pre-fix and post-fix baseline treatment (`spec.md:775, 813, 815, 820, 823, 849`). `Q-IR2-8` (`spec.md:825, 849`) now covers only `L-1`, and the false claim about `call.rs` reading `CallSummaries` is gone. No stale references to `L-3` remain.
* **R8-03 (`getfield.take` in `dangerous`, `EffectInfo` split, S4 gate three predicates + `CallGraphDrops`):** **Verified fixed** (one minor stale wording leftover in `O-3`, noted below as **R9-02**). `spec.md:222` puts both `getfield.take` and `setfield.swap` in `(1) Model::dangerous`, restoring `frees ⊆ dangerous`; `EffectInfo` (`spec.md:206-209`) now stores `dangerous: Option<TypeSet>` and `unique_test_type: Option<Ty>` instead of one combined `barriers` field; the S4 gate (`spec.md:813`) explicitly names all three predicates (`dangerous`, `invalidates_borrow`, `try_pair`) matching `oxiscript/oxiscript-ir/src/opt.rs:597-660, 1644-1675` and requires call summaries equal to `CallGraphDrops` (`opt.rs:184-234`).
* **R8-04 (stale wording in S6 gate and L-2):** **Verified fixed.** `spec.md:815` now states `empty after L-1 (and contains nothing from the index or derived-equals patterns, fixed beforehand)`, and the inaccurate "holds the base" sentence was removed with `L-2`.

**No P1 issues remain.** The r9 edits introduced no new soundness bugs or unpassable gates. One small pre-existing S1 checklist gap (`R9-01`, P2) and one minor stale cross-reference in `O-3` (`R9-02`, P3) are noted below.

---

## Findings

### R9-01 — `P2` — S1's `is_scalar()` audit for `opt.rs` misses `elem_bytes`, so `[log1, log2]` is still silently skipped by `array_literals`
* **Location:** Section 3.2 (`is_scalar()` audit, line 128) and Section 11 (`S1`, line 810).
* **Evidence:**
  * `spec.md:128`:
    > `S1 changes every current is_scalar() site to the intended predicate: ... oxiscript-ir opt.rs array-literal rewrite (is_flat, so [log1, log2] is rewritten as [i32] literals are today, keeping PG-1); ... The S1 brief carries this list; a grep for is_scalar() in the review must find no unlisted site.`
  * `oxiscript/oxiscript-ir/src/opt.rs:1695-1708`:
    ```rust
    if let Ty::Array(e) = f.ty(a) {
        if e.is_scalar() {
            ...
            if pushes >= 1 && literal_block_is_growth_class(e, pushes) {
    ```
  * `oxiscript/oxiscript-ir/src/opt.rs:1749-1764`:
    ```rust
    fn elem_bytes(t: &Ty) -> Option<u64> {
        Some(match t {
            Ty::Bool | Ty::I8 | Ty::U8 => 1,
            Ty::I16 | Ty::U16 => 2,
            Ty::I32 | Ty::U32 | Ty::F32 | Ty::Ptr => 4,
            Ty::I64 | Ty::U64 | Ty::F64 => 8,
            _ => return None,
        })
    }
    fn literal_block_is_growth_class(e: &Ty, k: usize) -> bool {
        let Some(esz) = elem_bytes(e) else { return false };
    ```
* **Why it matters:** `elem_bytes` does not call `is_scalar()`, so a grep for `is_scalar()` misses it. Changing `opt.rs:1696` from `is_scalar()` to `is_flat()` alone leaves `elem_bytes(&Ty::Cap(_))` returning `None` and `literal_block_is_growth_class` returning `false`, silently preventing `[log1, log2]` from being rewritten to `array.new` at opt 1 and breaking the stated PG-1 byte-identity guarantee for capability array literals. S1's `opt.rs` bullet should also add `Ty::Cap(_) => 4` to `elem_bytes` (alongside `Ty::Ptr => 4`, and `Op::CapNone` in the `opt.rs:1701` scan loop if a literal can contain a placeholder).

---

### R9-02 — `P3` — Stale wording in verifier rule `O-3` still names a single `barriers` set
* **Location:** Section 8.4 (`O-3`, line 652).
* **Evidence:**
  * `spec.md:208-209`: `EffectInfo` replaced the single `barriers` field with `dangerous: Option<TypeSet>` and `unique_test_type: Option<Ty>`.
  * `spec.md:222`: explicitly assigns predicate `(2) invalidates_borrow (cursors, O-3) = dangerous plus is_unique on a value of type X or on any fn` (distinct from `(3) try_pair`, which treats *every* `is_unique` as a barrier).
  * `spec.md:652`:
    > `O-3 | borrow block parameter rules 1-3 of ir.md 4 (cursors), unchanged, using the effect table's barriers set (which includes clone and is_unique, as in v1)`
* **Why it matters:** Minor wording leftover from R8-03. Naming `invalidates_borrow` (`dangerous` plus `is_unique` on the same type or any `fn`) in `O-3` keeps section 8.4 aligned with `EffectInfo` (`spec.md:208-209`), section 3.6 (`spec.md:222`), and the S4 gate (`spec.md:813`).

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R9-01 | P2 | 3.2 (`is_scalar()` audit), 11 (`S1`) | `opt.rs:1749-1757` (`elem_bytes`) does not use `is_scalar()` and returns `None` for `Ty::Cap(_)`; changing only `opt.rs:1696` to `is_flat()` silently skips rewriting `[log1, log2]`, breaking S1's PG-1 claim on capability array literals |
| R9-02 | P3 | 8.4 (`O-3`) | Stale wording still refers to `the effect table's barriers set` instead of the `invalidates_borrow` predicate defined in `3.6` (`spec.md:208-209, 222`) and the S4 gate (`spec.md:813`) |

**Counts:** P1 = 0, P2 = 1, P3 = 1 (Total: 2 findings).
