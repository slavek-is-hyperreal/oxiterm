# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 13)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r13, 2026-12-13) and `docs/stages/8.IR2/response-r12.md`.
Scope: final check — verify `R12-01`..`R12-05` are resolved as `response-r12.md` claims, check that no rule, gate, example or slice still depends on the removed parts, and perform a last full pass for `P1`/`P2` issues only.

---

## Round 12 Fix Audit

* **`R12-01`..`R12-03` (`5.3` homing, cancel double-free, `own` parameters and `defers`):** **Verified resolved.** Section 5.2 reverts to today's lowering form with `Terminator::Await` and `#async_body`; Section 5.3 defines `split_async` as an output-identical port of `oxiscript-lower/src/async_split.rs` (code normative); explicit cancel paths, `cancelled`, `async.new`, `@f__body`, pre-split Ownership verification/optimisation, and `PG-4` are moved to Section 5.6.
* **`R12-04` (`SG-3`, `SG-6`, 3.7, `Q-IR2-3`/`Q-IR2-8` Ownership exemption):** **Verified resolved.** All five places now exempt split-generated `#async_poll` and `__cancel` bodies from `VerifyLevel::Ownership`.
* **`R12-05` (14.1, 4.4, 0, `A-8`/`A-10`):** **Verified resolved.** Worked example 14.1 uses v1's pre-split body with `await` and `#async_body`, Section 4.4 no longer lists `split_async` as a slot client, Section 0 items 2–4 match, and Section 8.5 is reduced to `A-1`..`A-4`.
* **New / residual `P1`/`P2` defects exposed in r13:** Three issues remain (`2 P1`, `1 P2`):
  * **R13-01 (`P1`)**: Pre-split verification (`Core` `V-STRUCT` + `A-1`) rejects every async module because `@f__cancel` does not exist before `split_async` runs.
  * **R13-02 (`P1`)**: S6's identity gate ("printed IR identical to v1 (`async_a3_twice.oxir` unchanged) and byte-identical Wasm") cannot pass as stated, and Sections 9.3, 10.1, 10.2, and `Q-IR2-2` still contradict it.
  * **R13-03 (`P2`)**: Residual contradictions from the removed pre-split/cancel-path design remain in Sections 5.7, 8.4 (`O-2`/`O-4b`), 9.1, and 12.2.

---

## Findings

### R13-01 — `P1` — Pre-split verification (`Core` `V-STRUCT` and `A-1`) rejects every async module because `@f__cancel` does not exist until `split_async` generates it
* **Location:** Section 2 (`spec.md:85`), Section 5.2 (`spec.md:359, 375`), Section 5.3 (`spec.md:384`), Section 8.1 (`V-STRUCT-1..n`, `spec.md:581`), Section 8.5 (`A-1`, `spec.md:629`).
* **Evidence:**
  * `spec.md:85` & `384`:
    > `-> OxiIR v2, pre-split form (verified: core + async structure rules A-1..A-4)`
    > **Inputs:** a module in pre-split form (5.2) that passes the Core verifier and rules A-1..A-4.
  * `spec.md:359` (`5.2`):
    > everything else in the body (frame accesses through `%f0`, the `defers` array on the frame, the starter `@f` and the `Pending` closures that `async_fn.rs` builds) stays exactly as today's lowering emits it.
  * `spec.md:629` (`A-1`):
    > `await` appears only in functions with `#async_body(...)`, whose **`cancel`**, `frame` and `params` name an **existing function**, struct type and fields
  * `oxiscript/oxiscript-lower/src/async_fn.rs:157-170, 347, 370`: `async_wrappers` emits `@f__drvcancel` and `@f__cancelc`, both of which emit `Op::Call { callee: "@f__cancel", args: vec![f] }`, **without creating `@f__cancel`**.
  * `oxiscript/oxiscript-lower/src/async_split.rs:586-652`: `@f__cancel` is only constructed inside `split_async::build_cancel`, which appends it to `out.funcs`.
  * `oxiscript/oxiscript-ir/src/verify.rs:1431-1434`: `Op::Call` rejects any callee absent from `m.funcs` and `m.imports` (`unknown callee @{callee}`).
* **Why it matters:** In pre-split form, `@f__cancel` does not exist yet in `Module::funcs`. Running the Core verifier + `A-1..A-4` before `split_async` therefore fails on **every** async program (even a zero-await `async function nop()`): `V-STRUCT` rejects `@f__drvcancel` and `@f__cancelc` with `unknown callee @f__cancel`, and `A-1` rejects `@f__poll` because `#async_body`'s `cancel` does not name an existing function. Either `Form::PreSplit` verification must recognise `#async_body`'s `cancel` symbols as forward-declared `(ref AF_f) -> void` callees (checking that they do not collide with existing symbols and match call sites), or lowering must emit stubs that `split_async` replaces in place (which would also affect function order, see R13-02).

---

### R13-02 — `P1` — S6's identity gate ("printed IR identical to v1 (`async_a3_twice.oxir` unchanged) and byte-identical Wasm") cannot pass
* **Location:** Section 1.1 (`PG-7`, `spec.md:45`), Section 1.2 (`SG-6`, `spec.md:58`), Section 5.3 (`spec.md:386`), Section 9.3 (`spec.md:703, 705`), Section 10.1 (`spec.md:719-722`), Section 10.2 (`spec.md:731`), Section 11 (`S6`, `spec.md:770`), Section 12.1 (`Q-IR2-2`, `spec.md:799`).
* **Evidence:**
  1. **Removing the `@__park` call removes the dead `const <site>` instruction, shifting value ids and `h_v*` frame field names:**
     * `oxiscript/oxiscript-lower/src/async_expr.rs:162-166`: `park_marker` emits `let kv = kint(&mut self.fb, It::I32, i128::from(k));` as operand 0 of `call @__park`.
     * `oxiscript/oxiscript-lower/src/async_split.rs:352-354`: `split_one` skips only `is_marker(&i.op)`, leaving `const k` behind as a dead instruction in every `park` block (`oxiscript/oxiscript-lower/tests/golden/async_a3_twice.oxir:117`: `%v10: i32 = const 1`, `:410`: `%v20: i32 = const 2`; also visible in `spec.md:919`: `%v23: i32 = const 1`).
     * Every subsequent value id shifts by `+1` per preceding `await`, which also changes frame field names built from `f.values[v].name` (`async_split.rs:291`, `async_a3_twice.oxir:8, 391, 395`: `AF_twice_3.h_v12`, `AF_twice_3.h_v13`).
     * In v2 (`spec.md:368, 674, 962`), `Terminator::Await { site: u32, ... }` stores `site` directly instead of emitting `kint(k)`, so the dead `const` disappears and printed IR cannot match `async_a3_twice.oxir`.
  2. **Moving `split_async` out of `oxiscript-lower` changes `Module::funcs` ordering (and S1 already changed `oxiir 1` / `i32` handles):**
     * `oxiscript/oxiscript-lower/src/driver.rs:193-200`: v1 runs `finish_async()` (appending `@*__cancel` and lazy helpers like `@async.run_defers`) **before** `build_main()` (appending `@async.root_poll.*`, `@async.root_cancel.*`, `@main`), so `@*__cancel` precedes `@main` (`async_a3_twice.oxir:1041-1138`).
     * In v2 (`spec.md:84-87, 382`), `lower` emits the whole pre-split module (already containing `@main` and root thunks) and `split_async` runs afterwards as an IR-to-IR pass. Appending `@*__cancel` in `split_async` places them **after** `@main`, changing both printed IR order and Wasm function indices (breaking byte-identical Wasm).
     * `async_a3_twice.oxir` is also an `oxiir 1` file with `i32` host handles (`:1, 5, 22, 1129`), whereas after S1 the printer always writes `oxiir 2` (`spec.md:690`) with `cap "host:log@1"` (`spec.md:127`).
  3. **S6 runs after S3 and S5 and includes L-1, so linked Wasm cannot be byte-identical to v1:**
     * `spec.md:386, 770` demand "byte-identical Wasm" against v1 for S6, yet S3 (slots) and S5 (`NonNull` elision — e.g. `is_null` guarding `unopt` in `@async.cancel_task` at `async_a3_twice.oxir:170-206`) already changed Wasm before S6 (`spec.md:782`).
     * S6 itself adds lowering change **L-1** (`spec.md:770, 777`), which inserts `retain`/`release` pairs on recursive CoW writes, so `spec.md:770` contradicts itself in the same cell ("byte-identical Wasm" vs "fuel identical except the L-1 pairs, counted and reported").
  4. **Sections 9.3, 10.1, 10.2, and `Q-IR2-2` contradict S6's identity gate:**
     * `spec.md:705` (Section 9.3): "`fuel_cost_t7.rs::RECORDED` | re-recorded in S3 ... and **S6 (async programs only, lower only)**" — impossible if S6 is an identity port on async programs (and opposite to L-1's possible fuel increase).
     * `spec.md:719-722` (10.1) puts S6 under `behaviour` and `async frame bytes <= A3/F2` rather than `byte equality`; `spec.md:731` (10.2) classifies S6 under **Optimisation**; `spec.md:799` (`Q-IR2-2`) still asks about "**the async optimisation**".
* **Why it matters:** S6's gate cannot pass as written. The spec must define the exact baseline S6 compares against (v2-S5 with v1's in-lower `async_split` vs v2-S6 with IR `split_async`, separately from L-1), account for `oxiir 2`/`cap` from S1, and specify how the dead `const k` and `@*__cancel` placement are handled (either preserved or explicitly accounted for in the golden re-bless/comparison oracle), while removing the stale "async optimisation" / "lower only" `RECORDED` entries.

---

### R13-03 — `P2` — Residual contradictions from removed pre-split/cancel-path rules in Sections 5.7, 8.4 (`O-2`/`O-4b`), 9.1, and 12.2
* **Location:** Section 5.7 (`spec.md:414`), Section 8.4 (`O-2`, `spec.md:618`; `O-4b`, `spec.md:621`), Section 9.1 (`spec.md:676`), Section 12.2 (`spec.md:813`).
* **Evidence:**
  1. **Section 8.4 (`O-2`, `spec.md:618`; `O-4b`, `spec.md:621`):** `O-4b` says `and no await lies between the load and the use (P; A-2 forbids it anyway)`. In r13, `A-2` (`spec.md:630`) is only "`await` sites are numbered `1..k` without gaps or duplicates within a function" — it forbids nothing about loads/uses across `await`, and Ownership verification no longer runs on pre-split async bodies (`spec.md:18, 85, 378, 388`). Both `O-2` and `O-4b` still carry `(P)` pre-split `await` clauses that are dead/inconsistent.
  2. **Section 5.7 (`spec.md:414`):** Says GPU readback is an `await` terminator "whose **`on`** lists the host operation's handle (**`OpCell` and operation id**, like any `name_async` member), **its cancel path calls the interface's `op_cancel`**". This contradicts Section 5.2 (`spec.md:368-374`), `A-3` (`spec.md:631`), and `oxiscript/oxiscript-lower/src/async_expr.rs:713, 944`: the field is `awaited` (not `on`), `HostOp` carries `(cap, op)` (capability handle and `i32` operation id, **not** `OpCell`), and `await` has no cancel path in 8.IR2.
  3. **Section 12.2 Risks (`spec.md:813`):** Still contains the row `"Explicit cancel paths make async IR larger | compile time and code size up | PG-7 and PG-8 measure it; the cancel paths become today's generated __cancel code, so the net size is expected to be the same [M]."`, contradicting Sections 5.2, 5.3, and 5.6 (explicit cancel paths were removed and deferred).
  4. **Section 9.1 (`spec.md:676`):** Places `"#form(presplit)"` inside `Func attrs` while the comment on the same line specifies it is a **module attribute** (`(* module attribute #form(presplit|split), default split *)`), and leaves `"#async_body(" ... ")"` unspecified even though `oxiscript/oxiscript-ir/src/parse.rs:490-524` only parses bare `Ident | Str | Int` attribute arguments, not the `cancel = @main.1__cancel, params = [p0]` syntax required for `SG-8` round-trip (`spec.md:375, 958`).
* **Why it matters:** Implementers of S1 (text form), S4/S6 (verifier rules), and GPU async (`5.7`) get contradictory specifications for `O-4b`/`A-2`, `HostOp` operands, `#form` placement, and `#async_body` syntax.

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R13-01 | P1 | 2, 5.2, 5.3, 8.1 (`V-STRUCT`), 8.5 (`A-1`) | Pre-split verification (`Core` + `A-1`) rejects every async module because `@f__cancel` is called by `@f__drvcancel`/`@f__cancelc` and named by `#async_body` before `split_async` generates it |
| R13-02 | P1 | 1.1 (`PG-7`), 1.2 (`SG-6`), 5.3, 9.3, 10.1–10.2, 11 (`S6`), 12.1 (`Q-IR2-2`) | S6's identity gate (`async_a3_twice.oxir` unchanged + byte-identical Wasm) cannot pass (dead `const k` removed by `await`, `@*__cancel` after `@main`, S1 `oxiir 2`/`cap`, S3/S5/L-1 Wasm changes, and stale `RECORDED`/optimisation rows) |
| R13-03 | P2 | 5.7, 8.4 (`O-2`, `O-4b`), 9.1, 12.2 | Residual contradictions from removed pre-split/cancel-path design: stale `A-2` ref and `(P)` clauses in `O-2`/`O-4b`, `on`/`OpCell`/cancel-path in 5.7, explicit-cancel-path risk row in 12.2, `#form(presplit)` under `Func attrs` and unspecified `#async_body` grammar in 9.1 |

**Counts:** P1 = 2, P2 = 1, P3 = 0 (Total: 3 findings).
