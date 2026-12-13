# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 5)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r5, 2026-12-13) and `docs/stages/8.IR2/response-r4.md`.
Scope: verification of all 9 Round 4 fixes, audit of the lead's handle-0 decision (full 31-bit mask + generation bump on zero encoding) and its test plan, and search for new unsoundness or gate-blocking defects introduced or exposed by r5.
Severity discipline: `P1` strictly for unsoundness or a gate that cannot pass; `P2` for a real inconsistency or gap; `P3` for minor wording/cross-reference issues.

---

## Round 4 Fix Audit

All 9 Round 4 findings were re-checked against `spec.md` r5 and the repository:

* **Verified fixed:**
  * **R4-03** (`Ty::is_flat()` introduced and all 12 `is_scalar()` sites across `oxiscript-lower`, `opt.rs`, and `verify.rs` accounted for in `3.2` line 128 — verified by grepping `is_scalar` across `oxiscript/`; minor wording leftover in `V-OP-TAKE` and `14.1` noted in **R5-04**).
  * **R4-04** (`Place::Drop` for dead block parameters now emits neither `local.get` nor `drop` on edges, `4.3` lines 304–308; minor trap-path caveat in the parenthetical noted in **R5-04**).
  * **R4-05** (`uninit` added to immortal roots in `5.2` line 390, `O-1` line 642, `O-2` line 643, and `A-2` line 656, while `O-3` still forbids it on `borrow` parameters).
  * **R4-06** (all five Round 3 leftovers cleaned up: `F-2` line 673, `3.5` line 166, `SG-1` line 53, Section 0 line 17, `SG-6` line 58, and `S6` line 806).
  * **R4-08** (`f__cancel` state 0 now uses `getfield.take` + `release` on managed `p*` fields, `5.3` item 1c line 405; owned roots not in `X_k` are released in the park block before returning, `5.3` item 1 line 401).
  * **R4-09** (`4.4` line 324 now cites `section 5.3`; `S1` `erase_caps` line 801 covers `root_thunks`/`spawn_thunks` and their `Env_*`; `J3` line 489 enumerates exact constant-transitivity combinations).
* **Incomplete, contradictory with lead decision, or exposing a new defect:**
  * **R4-01:** `3.2` still recommends clearing the low 16 bits of `mask` instead of the lead's decision (keep full 31-bit mask + bump generation), names `encode` instead of `insert`, specifies a test that almost never hits a collision, and leaves `9.3` saying `runtime` is `unchanged` (see **R5-03**).
  * **R4-02:** `O-4b`'s `c >= k + 1` and `O-1`'s aliveness requirement on every managed use are fixed, **but** strengthening `O-1` to check non-call uses exposes that `O-4b` is scoped only to calls while `O-2`/`3.7` invalidate `#final`-chain loads on `clobbers = ALL` calls — rejecting `async.spawn_poll` and breaking S6's PG-4 gate (see **R5-01**).
  * **R4-07:** `V-OP-CAPNONE`, `V-CFG-2`/`V-CFG-3`/`V-ATTR-2`, and `Place::Tee` in `4.4`/`8.7` are added, **but** `4.6` (`slotcheck`) still omits `Place::Tee` and `V-OP-CAPNONE` omits "when verified with interfaces" (see **R5-04**).

---

## Findings

### R5-01 — `P1` — `O-4b` covers only call operands while `O-2`/`3.7` kill `#final`-chain loads on `clobbers = ALL` ops, rejecting `async.spawn_poll` under R4-02's `O-1` and breaking S6's PG-4 gate
* **Location:** Sections 1.1 (`PG-4`, line 42), 3.7 (lines 235, 246), 8.4 (`O-1`, `O-2`, `O-4b`, lines 642–643, 646), 11 (`S4`, `S6`, lines 804, 806).
* **Evidence:**
  * `spec.md:642` (`O-1`, strengthened in R4-02): `every use of a managed value, including retain and non-consuming uses, requires it to be alive: c >= 1, or a borrowed function parameter, or protected under O-2/O-4b, or an immortal root`
  * `spec.md:643` (`O-2`): `borrowed values (getfield, array.get, global.get, borrow block parameters) are used only while protected: no intervening operation whose clobbers set (3.6) can reach the borrowed object's type or that writes the field it was read from...`
  * `spec.md:246` (`3.7`): `#final field attribute ... O-2 uses it: a value loaded from a #final field of a protected object stays protected until an operation can DROP the *object's* type (no field overwrite is possible)`
  * `spec.md:646` (`O-4b`): `a value loaded from a #final field (V-ATTR-3) of a root, or of a value already protected by this rule, is protected across a call, transitively along chains of #final fields ... The verifier records each such chain's root (opt/unopt aliases count as the same root, O-6) and checks at the call itself, in the owned-count dataflow of O-1: the root is a borrowed function parameter, or its count at that point is c >= k + 1`
  * Real code in `oxiscript/oxiscript-lower/src/async_types.rs:418-480` (`spawn_thunks`, which generates `async.spawn_poll`, one of the 10 functions listed in `spec.md:904`):
    ```rust
    let p = getf(&mut fb, &env, "p", e, It::Ref(pend_ty.clone()));            // line 418: #final Env.p (root = borrowed param `e`)
    let pc = getf(&mut fb, &pend_ty, "poll", p, fn_ty(vec![], vec![It::I32])); // line 419
    let d = fb.emit1(Op::CallClosure { callee: pc, args: vec![] }, It::I32);   // line 420: clobbers = ALL (reaches Env & OxPend)
    ...
    let tk = getf(&mut fb, &pend_ty, "take", p, ...);                         // line 428: NON-CALL use of `p` AFTER CallClosure!
    ...
    let tc = getf(&mut fb, &env, "tc", e, It::Ref(task_ty.clone()));          // line 436
    let sc = getf(&mut fb, &env, "sc", e, It::Ref(scope_ty.clone()));         // line 437
    ...
    store_field(&mut fb, &scope_ty, "err", sc, ev, &ety, false);              // line 463: non-init setfield
    ...
    store_field(&mut fb, &task_ty, "val", tc, rv, t, false);                  // line 470: NON-CALL use of `tc` after setfield
    ...
    fb.emit0(Op::Call { callee: wake.clone(), args: vec![wid, wgen] });       // line 476: oxi:rt import -> clobbers = ALL (opt.rs:609)
    if scope_err.is_some() {
        let sid = getf(&mut fb, &scope_ty, "wid", sc, It::U32);               // line 478: NON-CALL use of `sc` AFTER oxi_sched_wake!
    ```
* **Why it matters:** Under v1 (`opt.rs:762`), line 428 and line 478 went unchecked only because `check_func` ignored non-cursor borrows (the R4-02 bug). Once R4-02 requires `O-1` aliveness on **every** non-consuming use (`getfield`, `setfield`), `async.spawn_poll` fails verification at line 428 (`getfield OxPend.take p` after `CallClosure`, which has `clobbers = ALL`) and line 478 (`getfield Scope.wid sc` after `Call(@rt.oxi_sched_wake)`, also `clobbers = ALL` per `3.6` line 217 / `opt.rs:609`):
  1. `O-2` invalidates `p` and `sc` at those calls (`clobbers = ALL` reaches `OxPend`/`OxScope`);
  2. `3.7` line 246's statement ("stays protected until an operation can DROP the *object's* type") **also** invalidates them, because `clobbers = ALL` can drop `Env`'s type too;
  3. `O-4b` is written only as an exception to `O-4` for calls ("protected **across a call** ... checks **at the call itself**"), not for non-call uses (`getfield`, `setfield`, `retain`, etc.) after arbitrary clobbering operations.
  Every program using `s.spawn(...)` (including Example `14.1` and `async_a3*.rs`/`async_f2*.rs`) contains `async.spawn_poll`, so S6's mandatory Ownership / PG-4 (`funcs_skipped == 0`) gate cannot pass under the spec as written.
  **Required fix:** Generalise `O-4b` into a general liveness/protection rule for `#final`-chain loads rooted at an owned value or borrowed function parameter `r`: a value on such a chain (including `opt`/`unopt`/`refine` aliases per `O-6`) is alive at **any** use (not only calls), across arbitrary clobbering operations, whenever `r` is a borrowed function parameter or has `c(r) >= 1` (and at a call, `c(r) >= k + 1`), provided no `await` intervenes (`A-2` still forbids all borrowed values across `await`). Align `3.7` line 246 and `O-2` line 643 with this rule.

---

### R5-02 — `P1` — `V-TYPE-2` omits `int_fits` range checking on constant (`INT`) operands in integer facts, allowing `J0` + `F-9` to omit overflow traps on `T::MAX + 1`
* **Location:** Sections 6.1 (line 472), 6.2 (`J0`, `J3`, lines 487, 489), 8.1 (`V-TYPE-2`, line 605), 8.6 (`F-9`, line 677), 9.1 (line 702).
* **Evidence:**
  * `spec.md:472, 702`: `Lt(Operand), Le(Operand), Ge(Operand), Gt(Operand), Ne(Operand), // integers; operands are SSA values or constants` and `Operand = Val | INT ;`
  * `oxiscript/oxiscript-ir/src/types.rs:369` & `verify.rs:1573`: IR integer constants are stored as `i128` (`Const::Int(i128)`), and v1 `verify.rs` explicitly enforces `int_fits(t, *v)` on `Op::Const` and `Switch` keys.
  * `spec.md:605` (`V-TYPE-2`): specifies operand checking **only** for `ValueId` operands (`every ValueId in a fact is in range (id pre-pass), dominates the value that carries the fact, and has a fitting type (InBounds operand [T] or str; comparison operands of the same integer type)`), with **no** `int_fits(base_ty, c)` check on constant `Operand`s.
  * `spec.md:487` (`J0`): `a const satisfies an integer fact whose operand is a constant (evaluated)`
  * `spec.md:677` (`F-9`): `an add x, c ... may have its overflow test omitted by a backend only if no_overflow(f, inst) holds ...: c is a constant with 0 <= c <= 1 and x carries lt(n) with n of the same type, available at the add (F-6).`
  * **Counterexample:**
    ```text
    %k: i32 = const 2147483647
    %k1: i32!{lt(2147483648)} = refine %k {lt(2147483648)}   ; J0: 2147483647 < 2147483648 holds in i128!
    %one: i32 = const 1
    %y: i32 = add %k1, %one                                  ; F-9 sees c = 1 and lt(2147483648) -> omits overflow trap!
    ```
    (Equivalently for `u8`: `%k: u8 = const 255; %k1: u8!{lt(256)} = refine %k {lt(256)}; add %k1, 1`.)
* **Why it matters:** `F-9`'s soundness ("`x < n` implies `x <= T::MAX - 1`, so `x + 1` cannot overflow `T`") holds **only** when `n <= T::MAX`, which for constant operands requires `int_fits(base(T), c)`. Without this check in `V-TYPE-2`, an out-of-range integer constant in a fact passes `V-TYPE-2` and `J0` and causes `F-9` to remove the overflow trap on `T::MAX + 1` — turning `TrapKind::Overflow` into silent wrap-around on Wasm and C signed-integer-overflow UB on 8.Direct. (Also clarify in `V-TYPE-2` that `ValueId` comparison operands match the same **base** integer type `base(ty(v)) == base(T)`, so comparing against a refined integer value is allowed.)

---

### R5-03 — `P2` — Handle-0 fix (`R4-01`) contradicts the lead decision, names the wrong method (`encode` vs `insert`), has a non-triggering test plan, and conflicts with Section 9.3 (`runtime: unchanged`)
* **Location:** Sections 1.2 (`SG-5`, line 57), 3.2 (line 128), 9.3 (line 736), 11 (`S1`, line 801).
* **Evidence:**
  * **Contradicts lead decision:** Lead decision is to **keep the full 31-bit mask and bump the slot generation when encoding would give 0** (preserving slot-number opacity). Yet `spec.md:128` (`3.2`) still recommends clearing the low 16 bits of `mask` (`simplest: clear the low 16 bits of mask, so the index field index + 1 >= 1 survives the XOR; this makes the slot index visible in the low bits, which the mask was meant to hide; if that opacity matters, the alternative is to keep the full mask and, when an (index, generation) would encode to 0, bump that slot's generation once more before issuing it`), and `SG-5` (`spec.md:57`) and `S1` (`spec.md:801`) omit the chosen mechanism entirely.
  * **Wrong method named (`encode` vs `insert`):** `spec.md:128` writes `encode never yields 0 (... bump that slot's generation once more before issuing it)`. In `oxiscript/oxiscript-runtime/src/handle.rs:60-62, 77-97, 130-135`, `encode(&self, index, generation) -> u32` is an immutable pure helper also called by `iter(&self)`. The generation bump **must** happen in `insert(&mut self, value: T)` — mutating `e.generation = (e.generation + 1) & GEN_MASK` whenever `self.encode(index, e.generation) == 0` — so that `get`, `get_mut`, `remove`, and `iter` all observe the bumped generation; `decode` must reject `h == 0` before XORing with `self.mask`.
  * **Non-triggering test plan:** `spec.md:128` specifies only `a test inserts and frees entries under many seeds and asserts no handle is 0 and get(0) is None`. With the full 31-bit `mask`, hitting `encode(index, gen) == 0` has probability `1 / 2^31` per `(seed, index, gen)` (and still only `1 / 65536` per seed even if a test cycles all 32,768 generations of slot 0). A typical unit-test seed loop will almost never execute the generation-bump branch, and nothing checks that low-16-bit opacity is preserved. The S1 test plan must require:
    1. a **deterministic collision test** (e.g. inverting SplitMix64 `mix`, or constructing a colliding `mask` in a `#[cfg(test)]` test in `handle.rs`) covering **both** fresh `insert` and slot reuse after `remove` when `encode(index, gen) == 0`, asserting `h != 0`, `get(h) == Some(..)`, `get(0) == None`, `iter()` yields `h`, and `remove(h) == Some(..)`;
    2. an **opacity assertion** confirming the full 31-bit mask stays active (low 16 bits of issued handles are masked, not `index + 1`).
  * **Migration table contradiction:** `spec.md:736` (Section `9.3`) still reads:
    `| meter.rs, runtime, oxi-native | unchanged (meter mode region only in S8, flag-gated) | S8 |`
    contradicting `SG-5` (57), `3.2` (128), and `S1` (801), which require changing `oxiscript-runtime/src/handle.rs` (and `docs/oxiscript/abi.md` 5) in S1.
* **Why it matters:** An S1 implementer following `3.2` will implement the rejected low-16-bit-clear approach (breaking opacity), or follow `9.3` and miss the runtime edit, or ship a seed loop that never exercises the zero-collision bump path.

---

### R5-04 — `P3` — Minor post-r4 leftovers and wording inconsistencies (`slotcheck`/`Tee`, `cap` called "scalar", `V-OP-CAPNONE`/`V-TYPE-1`, `Place::Drop` trap caveat, `S6` `V-ASYNC-*`)
* **Location:** Sections 4.3 (lines 306–307), 4.6 (line 348), 8.1 (`V-TYPE-1`, line 604), 8.2 (`V-OP-TAKE`, `V-OP-CAPNONE`, lines 620, 627), 11 (`S6`, line 806), 14.1 (line 1085).
* **Evidence:**
  1. **`4.6` (`spec.md:348`) omits `Place::Tee`:** says `every use of a Slot value reads a slot holding exactly that value`, whereas R4-07 updated `4.4` (`spec.md:319`) and `8.7` (`S-1`, `S-2`, `spec.md:683-684`) to include `Tee` values' post-first reads.
  2. **`cap` still called "scalar" in two places:** `V-OP-TAKE` (`spec.md:620`: `caps are scalars and are read with getfield`) and `14.1` (`spec.md:1085`: `p0 is a scalar cap, nothing to release`) contradict `3.2` (`spec.md:128`: `Ty::Cap is not a scalar ... Ty::is_flat()`), `V-OP-HOST` (`spec.md:625`), and `V-OP-SELECT` (`spec.md:626`).
  3. **`V-OP-CAPNONE` (`spec.md:627`) and `V-TYPE-1` (`spec.md:604`):** `V-OP-CAPNONE` requires `for a granted interface I` without `V-TYPE-1`'s qualifier `when verified with interfaces` (plain `verify_with` has no interface list); `V-TYPE-1` lists `a struct or closure-env field` but omits union variant fields (e.g. `Result<Log, string>`, covered by `C-1`'s `getfield`).
  4. **`Place::Drop` (`spec.md:306-307`) trap-path caveat:** states `A dead block parameter is never an owned managed value with a count (O-1 would require its release, which is a use)` — false on trap-only blocks (`O-1` exempts trap paths, `spec.md:642`), though skipping the edge copy remains sound and matches v1's peephole.
  5. **`S6` (`spec.md:806`):** lists `rules A-1..A-10, O-4b, V-ATTR-3` without mentioning `V-ASYNC-1`/`V-ASYNC-2` (`SG-6` line 58 and `5.3` line 395 cite `V-ASYNC-1`).
* **Why it matters:** Minor internal inconsistencies that are quick to clean up alongside R5-01..R5-03.

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R5-01 | P1 | 1.1 (PG-4), 3.7, 8.4 (O-1/O-2/O-4b), 11 (S4, S6) | `O-4b` is scoped only to calls while `O-2`/`3.7` kill `#final`-chain loads on `clobbers = ALL` ops, rejecting `async.spawn_poll` (`async_types.rs:418-480`) under R4-02's strengthened `O-1` and failing S6's PG-4 gate (`funcs_skipped == 0`) |
| R5-02 | P1 | 6.1, 6.2 (J0), 8.1 (V-TYPE-2), 8.6 (F-9), 9.1 | `V-TYPE-2` omits `int_fits(base_ty, c)` on constant (`INT`) operands in integer facts, allowing `J0` + `F-9` to omit overflow traps on `T::MAX + 1` (silent wrap on Wasm, signed-overflow UB on 8.Direct) |
| R5-03 | P2 | 1.2 (SG-5), 3.2, 9.3, 11 (S1) | Handle-0 fix contradicts lead decision (still recommends clearing low 16 bits instead of full 31-bit mask + generation bump), names `encode` instead of `insert`, has a non-triggering `1/2^31` test plan without opacity check, and conflicts with `9.3` (`runtime: unchanged`) |
| R5-04 | P3 | 4.3, 4.6, 8.1, 8.2, 11 (S6), 14.1 | Minor post-r4 leftovers: `4.6` omits `Tee`; `V-OP-TAKE`/`14.1` call `cap` a scalar; `V-OP-CAPNONE` omits "when verified with interfaces" and `V-TYPE-1` omits union variant fields; `Place::Drop` trap-path caveat; `S6` omits `V-ASYNC-1`/`V-ASYNC-2` |

**Counts:** P1 = 2, P2 = 1, P3 = 1 (Total: 4 findings).
