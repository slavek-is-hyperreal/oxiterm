# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 10)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r10, 2026-12-13) and `docs/stages/8.IR2/response-r9.md`.
Scope: final check — verify `R9-01` and `R9-02` are fixed as `response-r9.md` claims, then one last full pass for `P1`/`P2` issues only (unsoundness, a gate that cannot pass, a real inconsistency).

---

## Round 9 Fix Audit

Both Round 9 findings were verified against `spec.md` r10 and the codebase:

* **R9-01 (`opt.rs` `elem_bytes` for `Ty::Cap`):** **Verified fixed.** `spec.md:128` now explicitly includes `elem_bytes` in the S1 `is_scalar()` audit (`and its helper elem_bytes, which must return 4 for Ty::Cap (the rewrite is skipped silently when it returns None; R9-01), with a test that a Log[] literal at opt 1 compiles to the same Wasm as v1`). A full grep of `is_scalar` across `oxiscript/` confirms every remaining call site is accounted for in `spec.md:128`.
* **R9-02 (stale `barriers` wording in `O-3`):** **Verified fixed.** `spec.md:652` now names `the invalidates_borrow predicate of 3.6 (dangerous plus is_unique on the same type or any fn, as in v1)`, matching `EffectInfo` (`spec.md:208-209`), section 3.6 (`spec.md:222`), and the S4 gate (`spec.md:813`).

One soundness gap (`R10-01`, P1) and one slice-schedule contradiction (`R10-02`, P2) were found on the final full pass.

---

## Findings

### R10-01 — `P1` — `V-TYPE-2` allows `Ty::Refined` on any instruction result, while `F-1` justifies only `refine` instructions and block parameters
* **Location:** Section 3.2 (`Ty::Refined`, lines 121-124), Section 6.1 (`Placement`, line 488), Section 8.1 (`V-TYPE-2`, line 613), Section 8.6 (`F-1`, line 680).
* **Evidence:**
  * `spec.md:613` (`V-TYPE-2`):
    > `` `Ty::Refined(T, facts)` appears only as the type of an instruction result or a block parameter of the split form (never nested in another type, never in a declaration, global, import, function signature or function-parameter `ValueInfo`) ``
    (Repeated in `spec.md:121-122` and `spec.md:488`.)
  * `spec.md:680` (`F-1`):
    > `` every fact of a `refine` has one justification: a constant (J0), an edge (J1) or a derivation (J3, which includes carrying over an available fact of the operand); ... a refined block parameter (J1b) is justified by its incoming arguments (every edge checked, fact-set subtyping) ``
  * `spec.md:614` (`V-TYPE-3`): defines subtyping by erasure (`T!{F} <: T`).
  * `oxiscript/oxiscript-ir/src/verify.rs:962, 968`: `Op::Const` checks `!rt.is_scalar() || !const_matches(c, &rt)`, and `Op::Null` checks `matches!(ty(&res[0]), Ty::Opt(_))`.
* **Why it matters:** Nowhere in the spec is any instruction other than `refine` supposed to produce a `Ty::Refined` result (see 6.1, 6.2, 8.6, 14.2, 14.3). Because `V-TYPE-2` permits `Ty::Refined` on *any* instruction result while `F-1` only checks `refine` instructions and block parameters, any instruction verifier arm that inspects `base(res_ty)` / `is_scalar()` / `is_int()` (following `V-TYPE-3`) allows a buggy pass or crafted module to attach arbitrary unjustified facts to a non-`refine` result — e.g., `%i: i32!{inbounds(%a)} = const 999999` or `%p: ref Node?!{nonnull} = null` — bypassing `F-1` completely. Backends then omit the bounds/null/overflow checks (6.4), violating SG-1 (wrong results in Wasm, memory unsafety in 8.Direct). `V-TYPE-2` (and 3.2 / 6.1) must restrict `Ty::Refined` to **the result of a `refine` instruction or a block parameter of the split form** (rejecting `Ty::Refined` on every other instruction's result), with a mutation test in S5.

---

### R10-02 — `P2` — Slice schedule contradiction: S4 requires `O-4b` on every load, while S6 is where `O-4b` and its prerequisite `V-ATTR-3` (`#final`) are assigned
* **Location:** Section 5.4 (line 425), Section 11 (`S4`, line 813; `S6`, line 815).
* **Evidence:**
  * `spec.md:813` (S4 Content):
    > `` `check_func` moved into `verify` (Ownership level) and extended beyond cursors: aliveness (O-1) on every managed operand and the O-2/O-4b rules on every load, not only on cursor webs as today ... every function that violates only the new checks is listed in the S4 report (expected: only the shape that lowering change L-1 of S6 fixes; the index and derived-`equals` patterns are fixed in the current compiler beforehand; any other entry blocks S6) ``
  * `spec.md:654` (`O-4b`):
    > `` A value loaded by `getfield` from a `#final` field (V-ATTR-3) of a root, or of a value already covered by this rule, is *covered* ``
  * `spec.md:815` (S6 Content):
    > `` rules A-1..A-10, V-ASYNC-1 (and V-ASYNC-2 as preserved metadata), O-4b, V-ATTR-3 ``
  * `spec.md:425` (Section 5.4):
    > `` [checked by V-ATTR-3 when S6 runs; if some lowering path writes them otherwise, S6 changes that path to `setfield.init`] ``
* **Why it matters:** `O-4b` depends directly on `V-ATTR-3` (`#final` recomputation and tightened `check_init`, `spec.md:622`), yet S4 omits `V-ATTR-3` (and its mutation test) while claiming to run `O-2/O-4b` on every load, and S6 lists both `O-4b` and `V-ATTR-3` as new S6 items. An implementer following S4 cannot implement `O-4b` without `V-ATTR-3`, and skipping `O-4b` in S4 risks spurious S4-report violations on `#final` loads (which S4's gate says block S6). `V-ATTR-3` (with its mutation test) and `O-4b` should be assigned unambiguously to S4, with the duplicate removed from S6 (leaving S6 only to verify that async lowering satisfies `V-ATTR-3` on `OxPend_*` / closure envs).

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R10-01 | P1 | 3.2, 6.1, 8.1 (`V-TYPE-2`), 8.6 (`F-1`) | `V-TYPE-2` allows `Ty::Refined` on any instruction result while `F-1` justifies only `refine` and block parameters, allowing unjustified facts to be attached to non-`refine` results and bypassing `F-1` |
| R10-02 | P2 | 5.4, 11 (`S4`, `S6`) | S4 requires `O-4b` on every load for its report gate, but S6 is where `O-4b` and its prerequisite `V-ATTR-3` (`#final`) are assigned |

**Counts:** P1 = 1, P2 = 1, P3 = 0 (Total: 2 findings).
