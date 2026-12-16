# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 11)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r11, 2026-12-13) and `docs/stages/8.IR2/response-r10.md`.
Scope: final check — verify `R10-01` and `R10-02` are fixed as `response-r10.md` claims, then one last full pass for `P1`/`P2` issues only (unsoundness, a gate that cannot pass, a real inconsistency).

---

## Round 10 Fix Audit

Both Round 10 findings were verified against `spec.md` r11:

* **R10-01 (`V-TYPE-2` restricting `Ty::Refined` to `refine` results and block parameters):** **Verified fixed.** `spec.md:121-122` (`Ty::Refined`), `spec.md:488` (Section 6.1 `Placement`), and `spec.md:613` (`V-TYPE-2`) now restrict `Ty::Refined(T, facts)` exclusively to the result of a `refine` instruction or a block parameter of the split form, requiring every other instruction result (`const`, `null`, `add`, loads, calls) to have an unrefined type so no fact can bypass `F-1` or `J1b`.
* **R10-02 (S4/S6 schedule for `O-4b` and `V-ATTR-3`):** **Verified fixed.** `spec.md:813` (S4) now moves `V-ATTR-3` (`#final` recomputed) and `O-4b` into S4 (report-only alongside the extended `O-1`/`O-2` checks), and `spec.md:815` (S6) makes `O-4b` and `V-ATTR-3` mandatory with the rest of the Ownership verifier.

On the final full pass, two `P1` blockers were found in Section 5.3 (`split_async` mode `slots`): both produce split IR that fails `O-1` and/or `V-SSA-1` on ordinary async programs (including `pause()` in worked example 14.1 and every loop containing an `await`), making S6's mandatory verifier gate (`PG-4`, `SG-3`, `SG-6`) impossible to pass as specified.

---

## Findings

### R11-01 — `P1` — `split_async` mode `slots` fails `O-1` at `check_k` for every managed value with static count `c >= 2` across an `await` (including every `scope`/`tryScope`)
* **Location:** Section 5.3 items 1 & 1b (`spec.md:409-412`), Section 8.4 (`O-1`, `spec.md:650`), Section 11 (`S6` gate, `spec.md:815`), Section 14.1 (`pause()`, `spec.md:897-902`).
* **Evidence:**
  * `spec.md:409-410` (`5.3 1`):
    > if `c >= 2` (for example every `scope`/`tryScope` object, which the lowering keeps at count 2 across the body: one for the parameter `s`, one for the scope exit [R `async_expr.rs` "one reference for the parameter `s`, one for the scope exit"]), the remaining `c - 1` counts are surrendered with `release` before parking and re-acquired with `retain` after the reload, exactly as today. ... `resume_k` reloads: scalars and caps with `getfield`; managed roots with **`getfield.take`** (owned, field nulled), then re-acquires `c - 1` counts where `c >= 2`.
  * `spec.md:412` (`5.3 1b`):
    > **SSA reconstruction.** The values reloaded in `resume_k` and the values defined on the way from the entry reach the same re-check block from two sides, so the split gives that block (and any join between it and the uses) block parameters for them, with the entry path and the resume path passing their own values. This is ordinary SSA construction over the new edges; the output is strict SSA again (V-SSA-1).
  * `docs/oxiscript/ir.md:131, 144, 147` and `oxiscript/oxiscript-ir/src/opt.rs:896, 932, 943`:
    * An owned block parameter always enters with static owned count **1** (`s.insert(r, 1)` at `opt.rs:932`) and passing a branch argument to it consumes **1** count (`apply_consume` at `opt.rs:896`).
    * At a join, all incoming static count maps must be equal (`if *old == s` at `opt.rs:943`; `O-1`, `spec.md:650`: "at every join all incoming counts agree").
* **Why it matters:** Trace `pause()` from worked example 14.1 (`await scope(async (s: Scope) => { const t = s.spawn(nop()); await t; })`), where `%sc: ref OxScope` has static count `2` entering `check1`:
  1. Under `5.3 1b`, `check1` takes owned block parameter `%a_sc: ref OxScope`.
  2. On edge `entry0 -> check1(%sc, ...)`, `apply_consume(%sc)` decrements `%sc` from `2` to `1` and sets `%a_sc = 1`, producing incoming count map `{ %sc: 1, %a_sc: 1, ... }`.
  3. On edge `resume1 -> check1(%r_sc, ...)`, `resume1` reloads `%r_sc` via `getfield.take` (`1`), emits `retain %r_sc` (`2` per `5.3 1`), and passes `%r_sc` to `%a_sc`, producing incoming count map `{ %r_sc: 1, %a_sc: 1, ... }`.
  4. At `check1`, `{ %sc: 1, %a_sc: 1 } != { %r_sc: 1, %a_sc: 1 }`, which **`O-1` immediately rejects**. Furthermore, after `check1`, `%a_sc` has static count `1` (not `2`), so the two `release %a_sc` instructions at scope exit fail `O-1` ("release at count 0") while the orphaned counts on `%sc` and `%r_sc` cannot even be named after the join.
  5. Because every `scope`/`tryScope` containing an `await` has `c = 2`, S6's mandatory Ownership verifier gate (`PG-4`: 0 skips, `spec.md:815`) cannot pass until `5.3` specifies an `O-1`-valid transfer of `c >= 2` values across the `check_k` join (and accounts for any fast-path fuel effect in S6's fuel gate).

---

### R11-02 — `P1` — `split_async` mode `slots` with `hpre` loops violates `V-SSA-1` (dominance of reloaded values) and `O-1` (outer managed values live across the loop)
* **Location:** Section 5.3 items 1, 1b & 4 (`spec.md:410, 412, 417`), Section 8.1 (`V-SSA-1`, `spec.md:616`), Section 8.4 (`O-1`, `spec.md:650`), Section 11 (`S6` gate, `spec.md:815`).
* **Evidence:**
  * `spec.md:410` (`5.3 1`):
    > `resume_k` reloads: scalars and caps with `getfield`; managed roots with **`getfield.take`** (owned, field nulled)...
  * `spec.md:412` (`5.3 1b`):
    > The values reloaded in `resume_k` and the values defined on the way from the entry reach the same re-check block from two sides, so the split gives that block (and any join between it and the uses) block parameters for them, with the entry path and the resume path passing their own values.
  * `spec.md:417` (`5.3 4`):
    > **Loops.** Resumes into a loop body keep using today's `hpre` construction (A3 2.5): the split output must stay reducible (V-CFG-3). `hpre` passes placeholder arguments for the loop header's parameters on a resume edge, and `edge` blocks release the owned placeholders [R `async_split.rs`]; placeholders exist for scalars (`const 0`), nullable references (`null`), non-null references (`uninit`) and caps (`cap.none`).
  * `oxiscript/oxiscript-lower/src/async_split.rs:444-550` and `docs/stages/8.4/implementation-a3.md:24`: for a loop containing `await k`, every normal entry and back edge enters `hpre` with `rk = 0`, `resume_k` enters `hpre` with `rk = k` and placeholders for the loop header's parameters, and `hpre` switches to `edge_{H,k}`, which branches to `check_k`.
  * `oxiscript/oxiscript-ir/src/verify.rs:974` and `oxiscript/oxiscript-lower/src/async_split.rs:739-741`: `Op::Uninit` is valid only for `Ty::Ref(_)` and `Ty::Fn(_)`; `Ty::Str` requires `str.const ""` and `Ty::Array(_)` requires `array.empty` (an owned heap allocation, count 1).
* **Why it matters:** In v1, homing replaced every use with a fresh load from `%f0` (which dominates the entire poll function), and poll functions were skipped by `check_func`. In v2 mode `slots` (no homing, mandatory `V-SSA-1` + `O-1` + `V-CFG-3`), keeping `async_split`'s `hpre` construction breaks **every** loop containing an `await` in two ways:
  1. **`V-SSA-1` dominance failure for every loop-local value reloaded in `resume_k` (including the awaited `Pending` itself):** `5.3 1` reloads `X_k` in `resume_k` (before `hpre`), while `edge_{H,k}` (after `hpre`) is the block that branches to `check_k`. Because `hpre` is also entered from the pre-loop block and the loop's back edge (`rk = 0`), **`resume_k` does not dominate `edge_{H,k}`**, so `edge_{H,k}` cannot pass `resume_k`'s reloaded values as block arguments to `check_k` (violating `V-SSA-1`). Reloads of `X_k` must happen in the final `edge` block directly targeting `check_k` (after the `hpre` chain), not in `resume_k`.
  2. **`O-1` count-mismatch and `V-SSA-1` failure for outer managed values live across the loop:** Consider `async function f(xs: i32[]) { for (const i of range(0, xs.length)) { await pause(); sum += xs[i]; } }` (or the existing `async_a3.rs` loop tests). On `entry0 -> hpre`, `%xs` (defined in `entry0`, not a parameter of the loop header) has static owned count `1`; on `resume_k -> hpre`, `entry0` never ran so `%xs` is neither defined (`V-SSA-1` failure at uses in/after the loop) nor owned (count `0`, violating `O-1`'s equal-count-map requirement at join `hpre`, `opt.rs:943`). Because `5.3 4` passes parameters/placeholders through `hpre` only for "the loop header's parameters", `hpre` fails both `V-SSA-1` and `O-1`. Fixing this requires specifying how all outer values live into `hpre` are threaded across `hpre` (including `str.const ""` and `array.empty` placeholders for `str`/`[T]`, `c >= 2` outer values per R11-01 such as a `scope` enclosing a loop with `await`, and the interaction with back edges routed through `hpre` in `async_split.rs:444-470`).

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R11-01 | P1 | 5.3 (1, 1b), 8.4 (`O-1`), 11 (`S6`), 14.1 | `split_async` mode `slots` fails `O-1` at `check_k` whenever a managed value has static count `c >= 2` across an `await` (e.g., every `scope`/`tryScope`), because owned block parameters consume and produce count `1` only |
| R11-02 | P1 | 5.3 (1, 1b, 4), 8.1 (`V-SSA-1`), 8.4 (`O-1`), 11 (`S6`) | `split_async` mode `slots` with `hpre` loops violates `V-SSA-1` (reloads in `resume_k` do not dominate `edge_{H,k} -> check_k`) and `O-1`/`V-SSA-1` (outer live managed values disagree in count and dominance at `hpre`, and `5.3 4` omits `str`/`[T]` placeholders) |

**Counts:** P1 = 2, P2 = 0, P3 = 0 (Total: 2 findings).
