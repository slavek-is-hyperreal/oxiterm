# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 4)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r4, 2026-12-13) and `docs/stages/8.IR2/response-r3.md`.
Scope: verification of all 12 Round 3 fixes, leftover audit for features moved to 8.Direct (`Distinct`, `restrict`/F-8, `Variant`, `Target`, loop versioning J4, J2), soundness and compatibility audit of the `cap.none` redesign, and new defects introduced or exposed in r4.
Severity discipline: `P1` strictly for unsoundness or a gate that cannot pass; `P2` for inconsistencies or real gaps; `P3` for minor issues.

---

## Round 3 Fix & Scope-Reduction Audit

All 12 Round 3 findings were re-checked against `spec.md` r4 and the repository:

* **Verified fixed:** R3-03 (`F-8` removed, whole-region access gate in `6.8`, `14.2` updated), R3-05 (`Terminator::effects(&self) -> EffectInfo`, `Await` has `Effects::all()` with all type sets `None`), R3-08 (`J3` rule (a) carry-over added), R3-09 (all seven Round 2 leftovers fixed), R3-10 (`10.1` compares each engine against itself, never units across engines), R3-11 (`V-OP-SELECT` added, `DefKind::Host` vs `DefKind::Handle` distinguished — see **R4-03** for remaining `is_scalar()` sites), R3-12 (all four minor inaccuracies fixed).
* **Partially fixed or new defects introduced/exposed:**
  * **R3-01:** `V-ATTR-3` (`spec.md:612`) is fixed, and `O-4b` (`spec.md:643`) now checks the root at the call, **but** `O-4b`'s `c >= 2` fails on multi-consume calls and `O-1`/`O-2` + moving `opt::check_func` still leave `retain` and non-consuming uses of released owned values (and non-cursor loads) unchecked (see **R4-02**).
  * **R3-02:** `Distinct`, `Variant`, `Target`, and `J2` moved out, **but** leftover normative text remains in `F-2` (`reference eq/ne`, `switch case edge on tag x`), `3.5` (`by a construction`), `SG-1`, and Section 0 (see **R4-06**).
  * **R3-04:** Redesigned to `cap.none` (`0`), **but** `oxiscript-runtime/src/handle.rs:61-74` does **not** guarantee `0` is never issued or always rejected (see **R4-01**), five existing `is_scalar()` sites in `oxiscript-lower` and `oxiscript-ir/src/opt.rs` break valid v1 programs and S1's PG-1 gate (see **R4-03**), and Section 8.2 omits a rule for `cap.none` (see **R4-07**).
  * **R3-06:** One-point live interval at `Slot` def added, **but** defining `Place::Drop` for dead block parameters as `"whose incoming argument is dropped on the edge"` breaks S2's zero-peephole-rewrite gate and S3's alpha-equivalence & PG-2 fuel gates (see **R4-04**).
  * **R3-07:** `f__cancel` `-1`/`-2` handling (`5.3` item 1d) and `A-10` (`spec.md:656`) are fixed, **but** `A-10` is omitted from `SG-6` (`spec.md:58`) and `S6` (`spec.md:803`) (see **R4-06**).

---

## Findings

### R4-01 — `P1` — `cap.none` (`0`) security premise is false in `oxiscript-runtime/src/handle.rs`: `HandleTable::encode` can issue `0` and `decode(0)` accepts it (forging a live capability)
* **Location:** Sections 1.2 (`SG-5`, line 57), 3.2 (lines 117–118, 128), 3.5 (line 169).
* **Evidence:**
  * `spec.md:57` (`SG-5`): `the host stays the security boundary (it validates every handle on every call, and handle 0 is never valid [R abi.md 5, oxiscript-runtime/src/handle.rs]); ... cap.none (the invalid handle 0, which the host rejects)`
  * `spec.md:117-118`: `The value 0 is cap.none, the invalid handle (the host never issues 0 and rejects it)`
  * `spec.md:128`: `handles are generational, 0 is never valid, a call with a wrong handle is denied or traps [R abi.md 5, handle.rs]`
  * `oxiscript/oxiscript-runtime/src/handle.rs:48, 60-74`:
    ```rust
    mask: ((m >> 32) as u32) & 0x7FFF_FFFF,
    ...
    fn encode(&self, index: usize, generation: u32) -> u32 {
        (((generation & GEN_MASK) << 16) | (index as u32 + 1)) ^ self.mask
    }
    fn decode(&self, h: u32) -> Option<(usize, u32)> {
        if h >> 31 != 0 { return None; }
        let h = h ^ self.mask;
        let idx = h & 0xFFFF;
        if idx == 0 { return None; }
        Some((idx as usize - 1, (h >> 16) & GEN_MASK))
    }
    ```
  * `oxiscript/oxiscript-runtime/src/host.rs:233`: capability validation calls `d.handles.get(h as u32)` with no `h == 0` guard.
  * `docs/oxiscript/abi.md:173-402` (section 5): never states that handle `0` is invalid or reserved.
* **Why it matters:** The comment in `handle.rs:4` (`bits 0..16 = slot index + 1 (so 0 is never valid)`) became false when `^ self.mask` was applied without reserving `0`. Because `mix(seed)` (`handle.rs:31-36`) is a bijection on `u64` and `self.mask` is a 31-bit value, whenever `self.mask == ((generation & 0x7FFF) << 16) | (index + 1)` (which holds for `2^33` seeds out of `2^64` on the very first granted capability `index = 0`, and on `1/65536` of tables once a reused slot hits that generation), `HandleTable::insert` returns **`0`** and `decode(0)` **accepts `0` as a live capability handle** (`0 ^ self.mask` decodes to `(index, generation)`). A guest that materializes `cap.none` (`0`) then passes capability validation instead of being denied, breaking `SG-5`'s unforgeability guarantee and colliding with `cap.none` sentinel comparisons. S1 must require fixing `HandleTable` in `oxiscript-runtime/src/handle.rs` (reject `h == 0` in `decode` and prevent `encode` from ever returning `0`, e.g. by ensuring `(self.mask & 0xFFFF) == 0` or remapping `0`) and documenting the `0`-is-never-valid invariant in `abi.md` section 5.

---

### R4-02 — `P1` — Ownership verifier (`O-4b`, `O-1`, `O-2`, S4) still allows Use-After-Free on multi-consume calls and on released owned values / non-cursor loads
* **Location:** Sections 3.7 (line 234), 8.4 (`O-1`, `O-2`, `O-4b`, lines 639–640, 643), 11 (S4, line 801).
* **Evidence:**
  * **A. `O-4b` fails when a call consumes the root more than once:**
    * `spec.md:643` (`O-4b`): `checks at the call itself, in the owned-count dataflow of O-1: the root is a borrowed function parameter, or its count at that point is c >= 1, and c >= 2 if the call consumes the root`
    * **Counterexample:** Suppose `@f(own %a: ref OxPend_6, own %b: ref OxPend_6, %c: fn() -> i32)` releases `%a` and `%b` before calling `%c`:
      ```text
      %p: ref OxPend_6 = call @fetch(%v6)               ; c(%p) == 1
      retain %p                                         ; c(%p) == 2
      %poll: fn() -> i32 = getfield OxPend_6.poll %p
      call @f(%p, %p, %poll)                            ; consumes %p TWICE (c(%p) == 2 -> 0) -> UAF on %poll!
      ```
      `c(%p) == 2` satisfies `c >= 2`, yet the call consumes both counts of `%p`, leaving 0 counts held by the caller. The exact condition is **`c >= k + 1`** where `k` is the number of consuming arguments of the call that alias the root (`O-6`).
  * **B. `O-1` and S4 ("moving `check_func`") omit aliveness checks on `retain` and non-consuming uses of owned values, and `opt::check_func` ignores non-cursor borrows:**
    * `spec.md:234`: `Ownership = Core plus the static owned-count model (today's check_func, moved into verify.rs and sharing the effect table)`
    * `spec.md:639` (`O-1`): `consuming uses need c >= 1; release needs c >= 1; at every join all incoming counts agree; at ret and cancelled all counts are 0; trap paths exempt` (never requires `c >= 1` for non-consuming uses or `retain` of owned-origin values, unlike `docs/oxiscript/ir.md:145`).
    * `spec.md:801` (S4): `check_func moved into verify (Ownership level)`.
    * `oxiscript/oxiscript-ir/src/opt.rs:707-718, 759-786, 811-825`: `check_func` only checks `is_alive` when `self.is_block_param_borrowed[r]` is true (`opt.rs:709, 762`), and only populates `borrows` at all when `self.has_cursors` is true (`opt.rs:811`).
    * **Counterexample 1 (UAF on released owned value):**
      ```text
      %p: ref Box = alloc Box
      setfield.init Box.x %p, %k
      release %p                      ; c(%p) == 0 -> %p is FREED
      %y: i32 = getfield Box.x %p     ; non-consuming use of non-borrowed %p -> UAF!
      ret %y
      ```
    * **Counterexample 2 (Bypassing `O-4b` via `retain` at count 0):**
      ```text
      %p: ref OxPend_6 = call @fetch(%v6)               ; c(%p) == 1
      %poll: fn() -> i32 = getfield OxPend_6.poll %p
      release %p                                        ; c(%p) == 0 -> %p and %poll FREED
      retain %p                                         ; c(%p) == 1 (allowed by opt.rs:709 and O-1!)
      %r: i32 = call_closure %poll()                    ; passes O-4b (c(%p) == 1) -> UAF + double-free!
      release %p
      ```
* **Why it matters:** Both holes let Use-After-Free IR pass `verify_with(Ownership)`. `O-4b` must require `c >= consumed_by_call(root) + 1`, `O-1` must explicitly require `is_alive` (`c >= 1`, borrowed function parameter, active `O-2`/`O-4b` borrow, or immortal root) on **every** managed operand including `retain` and non-consuming uses (matching `ir.md:145`), and S4 must specify extending `check_func` beyond cursors to enforce `is_alive` and `O-2` on all functions.

---

### R4-03 — `P1` — Making `Ty::Cap` non-scalar (`!is_scalar()`) breaks 5 existing `is_scalar()` sites in `oxiscript-lower` and `oxiscript-ir/src/opt.rs`, rejecting valid v1 programs and failing S1's PG-1 gate
* **Location:** Sections 3.2 (line 128), 8.2 (`V-OP-HOST`, `V-OP-SELECT`, lines 623–624), 11 (S1, line 798).
* **Evidence:**
  * `spec.md:128, 798`: commits S1 to `"Accepting every v1 program"` (`SG-5`), lowering `Log | null` via `Nb_*`, supporting `Log[]`, and achieving `"byte-identical Wasm on the corpus (PG-1)"`.
  * `spec.md:623-624`: specifies that `Ty::Cap` is **not** `is_scalar()`, updating only `verify.rs` import checks and `Op::Select`.
  * Five existing `is_scalar()` checks in the lowering and optimiser silently break for `Ty::Cap`:
    1. `oxiscript/oxiscript-lower/src/expr.rs:190` (`narrow`): `if tr.is_scalar() && self.lw.box_type(&tr) == *nb` — narrowing `Log | null` (`ref Nb_*?`) to `Log` (`cap I`) skips unboxing and returns the boxed `ref Nb_*?`, failing verification.
    2. `oxiscript/oxiscript-lower/src/derive.rs:584` (`emit_unopt`): `if inner_ir.is_scalar()` — derived `Eq` on `struct S implements Eq { l: Log | null }` emits `unopt` directly to `cap I` instead of unboxing `Nb_*`, failing `C-2`.
    3. `oxiscript/oxiscript-lower/src/driver.rs:483, 498` (`abi_exportable`): `let ok_param = |t: &It| t.is_scalar() || ...` and `Some(r) => r.is_scalar()` — rejects `@host export function f(log: Log)` even though `oxiscript-check/src/decl.rs:1689` explicitly permits `DefKind::Host`.
    4. `oxiscript/oxiscript-lower/src/driver.rs:608` (`init_ctor_fields`): `t if t.is_scalar() => Some(self.dummy(t))` — a class field `l: Log;` without an inline initialiser gets `None` instead of `cap.none`, failing constructor lowering on conditional assignment paths.
    5. `oxiscript/oxiscript-ir/src/opt.rs:1696` (`array_literals`): `if e.is_scalar()` — stops rewriting `[log1, log2]` (`[cap I]`) into `array.new` + `array.set` as v1 does for `[i32]`, breaking S1's PG-1 byte-identical Wasm gate on any program with a capability array literal.
* **Why it matters:** A literal S1 implementation breaks valid v1 OxiScript programs (`Log | null`, derived `Eq`, `@host export` with `Log`, class `Log` fields) and fails S1's PG-1 gate on `Log[]` literals. S1 must explicitly list all five sites (introducing a helper such as `is_flat_value()` = `is_scalar() || matches!(self, Ty::Cap(_))` where flat non-managed representation is intended).

---

### R4-04 — `P1` — `Place::Drop` for dead block parameters (`4.3`) emits `local.get; drop` on edges, failing S2's peephole gate and S3's alpha-equivalence & PG-2 fuel gates
* **Location:** Sections 4.3 (`Place::Drop`, lines 304–306, 313), 4.5 (line 337), 10.1 (line 752), 11 (S2, S3, lines 799–800).
* **Evidence:**
  * `spec.md:304-306`: `Drop: Never read: an instruction result whose value is dropped, or a dead block parameter whose incoming argument is dropped on the edge (v1's peephole turns such a local.set into drop, R3-06).`
  * `oxiscript/oxiscript-wasm/src/func.rs:391-402` (`moves`): pushes every branch argument (`local.get`), then writes each target block parameter (`local.set`).
  * `oxiscript/oxiscript-wasm/src/peephole.rs:163, 216, 237`: for any dead block parameter (such as `join2(%j5: i32): ret` in Example 14.2, `spec.md:1107`), v1 emits **zero instructions** on the edge — either rule D (`peephole.rs:163`) removes `local.get; local.set` directly, or round 1 turns `local.set` into `drop` (line 237) and round 2 (`peephole.rs:216`: `if matches!(it.k, K::Get(_) | K::Const) && items[i + 1].k == K::Drop`) deletes both `local.get` and `drop`.
* **Why it matters:** If `moves` pushes the incoming argument and emits `drop` for a `Place::Drop` block parameter as `spec.md:304-306` describes:
  1. In **S2** (where `peephole.rs` still runs), `peephole.rs:216` deletes `local.get %arg; drop` — triggering a peephole rewrite on an IR-value local and **failing S2's gate** (`zero peephole rewrites on IR-value locals`, `spec.md:313, 799`).
  2. In **S3** (where `peephole.rs` is removed), `local.get %arg; drop` remains in the Wasm body — **failing S3's alpha-equivalence gate** (`spec.md:337, 752`) against v1 and charging 2 extra D-48 units (`local.get` + `drop`) per edge, **failing PG-2** (`spec.md:40, 800`).
  For a `Place::Drop` block parameter, `moves` must **skip** the argument completely (emit neither `local.get` nor `drop`); only a `Place::Drop` *instruction result* emits `drop` (because the instruction itself executed and pushed onto the stack).

---

### R4-05 — `P1` — `A-2`, `5.2`, and `O-2` omit `Op::Uninit` from immortal roots, rejecting valid v1 async functions with `let x: T;` across an `await` (failing S6 on `async_f2.rs`)
* **Location:** Sections 5.2 (line 388), 5.3 item 5 (line 408), 8.4 (`O-2`, line 640), 8.5 (`A-2`, line 653), 11 (S6, line 803).
* **Evidence:**
  * `spec.md:653` (`A-2`): `no borrowed value (O-2 class, borrow block parameters included) is live across an await; only owned values, scalars, caps and immortal roots (str.const, null, which are rematerialised after the resume) may be`
  * `spec.md:388` (`5.2`): `except immortal roots (str.const, null), which have no count and are rematerialised after the resume (A-2).`
  * `spec.md:640` (`O-2`): `str.const and null are immortal roots without counts and are always protected`
  * Contradicts `spec.md:408` (`5.3 item 5`): `Constants, immortal strings and uninit are rematerialised (F2 §3), never stored.`
  * Real codebase: `oxiscript/oxiscript-lower/src/stmt.rs:221` lowers uninitialised `let x: T;` (for non-null `Ref`/`Fn`) to `Op::Uninit`; `oxiscript/oxiscript-ir/src/opt.rs:445-449` classifies `Op::Uninit` as `immortal = true` (static count `c = 0`); `oxiscript/oxiscript-lower/src/async_split.rs:253, 328` rematerialises `Op::Uninit` across `await`; `docs/stages/8.4/implementation-f2.md:44-46` and `oxiscript-lower/tests/async_f2.rs` test this exact case.
* **Why it matters:** Because `Op::Uninit` has `c == 0` and is absent from `A-2`'s allowed immortal roots `(str.const, null)`, the pre-split verifier rejects every `async` function with `let x: T;` live across an `await`, failing S6's differential gate on `async_f2.rs`. `A-2`, `5.2`, and `O-2` must include `uninit` alongside `str.const` and `null` (while `O-3` continues to forbid `uninit` in `borrow` block parameters, `ir.md:150`).

---

### R4-06 — `P2` — Leftover rules from Round 3 feature removals (`Distinct`, `Variant`, `J2`, `F-3`/`F-8`) and missing `A-10` references
* **Location:** Sections 0 (line 17), 1.2 (`SG-1`, `SG-6`, lines 53, 58), 3.5 (line 166), 8.6 (`F-2`, line 670), 11 (`S6`, line 803).
* **Evidence:**
  1. **`F-2` (`spec.md:670`) still includes removed `Distinct` and `Variant` justifications:** `that edge is the then or els edge of a br_if whose condition is a cmp/is_null/reference eq/ne with operands {x, operand} (or a switch case edge on tag x)`. Contradicts `6.0` (`spec.md:445`), `6.2` (`J1`, `spec.md:486`), and `6.8` (`spec.md:526-527`), which moved `Distinct` (`reference eq/ne`) and `Variant` (`switch` on `tag`) to 8.Direct.
  2. **Section 3.5 (`spec.md:166`) still cites removed `J2`:** `refine x {facts}: Introduces facts justified by its position, by a construction, or by premises...` — `J2` (construction) was removed in r4 (`response-r3.md:12`, `6.2`).
  3. **`SG-1` (`spec.md:53`) omits `F-3` and `F-8` removals:** `verifier rules F-1..F-9 (section 8; F-5 was removed with Unique in round 2, the numbers are not reused)` — Section 8.6 now also omits `F-3` (removed with `J2`) and `F-8` (removed with `restrict`).
  4. **Section 0 (`spec.md:17`) still claims `alias facts`:** `Bounds facts, alias facts, code motion and the async split need the same answer.` — no alias facts remain in 8.IR2 (`6.0`).
  5. **`SG-6` (`spec.md:58`) and `S6` (`spec.md:803`) omit `A-10`:** both cite `A-1..A-9`, missing rule `A-10` added in `8.5` (`spec.md:656`, R3-07).
* **Why it matters:** Normative verifier text (`F-2`, `3.5`) contradicts `6.0`/`6.2`/`6.8`, and the S6 slice row (`spec.md:803`) omits `A-10` from the implementer's checklist.

---

### R4-07 — `P2` — Missing Section 8.2 rule for `cap.none`, unscheduled verifier rules (`V-CFG-2`, `V-CFG-3`, `V-ATTR-2`) in Table 11, and `Place::Tee` omitted from `SlotMap`/`slotcheck`
* **Location:** Sections 4.4 (line 317), 4.6 (line 346), 8.1 (`V-CFG-2`, `V-CFG-3`, `V-ATTR-2`, lines 608–609, 611), 8.2 (lines 614–625), 8.7 (`S-1`, `S-2`, lines 680–681), 11 (Table 11, lines 798–804).
* **Evidence:**
  1. **No `V-OP-CAPNONE` in Section 8.2 (`spec.md:614-625`):** `cap.none` is a new instruction (`3.5` line 169, `9.1` line 705) and S1 lists `V-OP-*`, yet Section 8.2 specifies no rule for `cap.none` (0 operands, 1 result of type `Ty::Cap(I)` valid per `V-TYPE-1`, empty effects).
  2. **Three `(new)` Section 8.1 verifier rules appear in no slice of Table 11 (`spec.md:798-804`):** `V-CFG-2` ("no edge enters the entry block", line 608), `V-CFG-3` (reducibility, line 609 — a stated precondition of S3's `liveness`, lines 136, 268, 283), and `V-ATTR-2` (`#effects(...)` superset check, line 611) are never assigned to S1, S3, S4, or any other slice, nor covered in `10.4` mutation tests.
  3. **`Place::Tee` omitted from `4.4` and `8.7` (`S-1`, `S-2`):** `spec.md:317` assigns slots only to `"Values placed Slot"`, and `S-1`/`S-2` (`spec.md:680-681`) check only `"every Slot value"`. Yet a `Place::Tee` value (`spec.md:299, 326`) writes `local.tee $slot` on its first use and reads `local.get $slot` on every subsequent use, so `Tee` values also require a slot in `SlotMap` and verification by `slotcheck` (`S-1`/`S-2`).
* **Why it matters:** Implementers working from Section 8 and Table 11 will lack a normative rule for `cap.none`, may omit `V-CFG-2`/`V-CFG-3`/`V-ATTR-2` from S1/S3/S4, and could leave `Place::Tee` slots unchecked by `slotcheck`.

---

### R4-08 — `P2` — Two `split_async` (`5.3`) edge-case gaps: `p*` double-free risk in `f__cancel` state 0, and `X_k` missing owned roots when both `resume` and `cancel` trap
* **Location:** Sections 5.3 items 1 and 1c (lines 398, 403), 8.5 (`A-5`, line 657).
* **Evidence:**
  1. **`f__cancel` state 0 (`spec.md:403`):** states `"f__cancel for state 0 releases the p* fields that are still set"` without specifying `getfield.take`. Managed `p*` fields are owned by `AF_f` (typed `T?`) and `AF_f` itself is freed later when the `Pending` closures drop; `getfield` + `release` fails `O-1` (cannot `release` a borrowed load) and leaves `p*` non-null (double-free on frame destruction). State 0 cancel must empty each managed `p*` field with `getfield.take` before `release`ing it.
  2. **`X_k` when both `resume` and `cancel` immediately trap (`spec.md:398, 657`):** `A-5` permits both `resume` and `cancel` paths to end in `trap`, and `O-1` exempts trap paths from releasing owned values. If an owned value `%x` (`c >= 1` at `await`) is unused on both trap-only targets, `%x` is in neither `live_in[resume]` nor `live_in[cancel]`, so `%x ∉ X_k`. `split_async` then emits `park` returning `0` with `c(%x) >= 1` — failing the mandatory `O-1` check on `f__poll` (and leaking `%x` if the parked task is dropped). `split_async` must either release any owned root not in `X_k` before `ret 0` in `park` (or include all roots with `c >= 1` at `await` in `X_k`).
* **Why it matters:** Both edge cases cause `split_async` to emit Ownership-invalid or double-freeing IR (the second is easily hit by `ir2_gen` / `ir2_gen_async` fuzzing).

---

### R4-09 — `P3` — Minor cross-reference and specification-precision gaps
* **Location:** Sections 4.4 (line 322), 6.2 (`J3`, line 487), 11 (`S1`, line 798).
* **Evidence:**
  1. **Wrong section citation (`spec.md:322`):** Table 4.4 cites `split_async (section 5.4)` — `split_async` and its frame-slot allocator are in section **5.3** (`spec.md:391, 405`).
  2. **S1 `erase_caps` thunk deduplication (`spec.md:798`):** `oxiscript/oxiscript-lower/src/async_types.rs:358, 393` keys `root_thunks` and `spawn_thunks` (and their `Env_*` types) by `pend_ty`/`scope_ty`. In a program that awaits/spawns both `Pending<i32>` and `Pending<Log>`, v1 shares one pair of thunks and `Env_*`, whereas S1's `erase_caps` merges only `OxPend_*`/`OxTask_*`/`OxScope_*` (mitigated by S1's normaliser fallback if hit).
  3. **Unenumerated constant transitivity (`spec.md:487`):** `J3` ends with `"transitivity through constants only"` without enumerating the exact relation combinations (e.g., `x < c1 ∧ c1 <= c2 ⇒ x < c2`, `x > c1 ⇒ x >= c1 + 1` when `c1 < MAX`) accepted by `F-4`.
* **Why it matters:** Minor reference and specification-precision gaps for implementers.

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R4-01 | P1 | 1.2 (SG-5), 3.2, 3.5 | `cap.none` (`0`) security premise is false in `handle.rs`: `encode` (`^ self.mask`) can issue `0` and `decode(0)` accepts it (capability forgery); `abi.md` 5 does not reserve `0` |
| R4-02 | P1 | 3.7, 8.4 (O-1/O-2/O-4b), 11 (S4) | `O-4b` `c >= 2` allows UAF on multi-consume calls (`call @f(%p, %p, %poll)`); `O-1` + moving `opt::check_func` leave `retain` and non-consuming uses of released owned values (and non-cursor loads) unchecked |
| R4-03 | P1 | 3.2, 8.2, 11 (S1) | `!is_scalar()` for `Ty::Cap` breaks 5 existing `is_scalar()` sites in `oxiscript-lower` (`expr.rs:190`, `derive.rs:584`, `driver.rs:483, 498, 608`) and `opt.rs:1696`, rejecting valid v1 programs and failing S1's PG-1 gate |
| R4-04 | P1 | 4.3, 4.5, 10.1, 11 (S2, S3) | `Place::Drop` for dead block parameters emits `local.get; drop` on edges instead of omitting the copy, breaking S2's peephole gate (`peephole.rs:216`) and S3's alpha-equivalence & PG-2 fuel gates |
| R4-05 | P1 | 5.2, 5.3, 8.4 (O-2), 8.5 (A-2), 11 (S6) | `A-2`, `5.2`, and `O-2` omit `Op::Uninit` from immortal roots, contradicting `5.3 item 5` and rejecting `let x: T;` across `await` (failing S6 on `async_f2.rs`) |
| R4-06 | P2 | 0, 1.2 (SG-1/SG-6), 3.5, 8.6 (F-2), 11 (S6) | Round 3 leftovers: `F-2` keeps `reference eq/ne` and `switch` on `tag`; `3.5` keeps `by a construction`; `SG-1` omits `F-3`/`F-8`; Section 0 keeps `alias facts`; `SG-6`/`S6` omit `A-10` |
| R4-07 | P2 | 4.4, 4.6, 8.1, 8.2, 8.7 (S-1/S-2), 11 | Missing `V-OP-CAPNONE` in 8.2; `V-CFG-2`/`V-CFG-3`/`V-ATTR-2` unscheduled in Table 11; `Place::Tee` omitted from `SlotMap` and `slotcheck` (`S-1`/`S-2`) |
| R4-08 | P2 | 5.3 (1, 1c), 8.5 (A-5) | `f__cancel` state 0 must use `getfield.take` + `release` on `p*` fields; `X_k` omits owned roots with `c >= 1` when both `resume` and `cancel` immediately trap |
| R4-09 | P3 | 4.4, 6.2 (J3), 11 (S1) | Minor gaps: `4.4` cites `5.4` instead of `5.3`; `S1` `erase_caps` omits `root_thunks`/`spawn_thunks` keying; `J3` constant transitivity unenumerated |

**Counts:** P1 = 5, P2 = 3, P3 = 1 (Total: 9 findings).
