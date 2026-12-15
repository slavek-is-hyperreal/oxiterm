No P1 or P2 issues remain in `docs/stages/8.IR2/spec.md` (r14).

# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 14, Final Check)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r14, 2026-12-13) and `docs/stages/8.IR2/response-r13.md`.
Scope: final check — verify `R13-01`..`R13-03` are resolved as `response-r13.md` claims, confirm earlier deliberate decisions hold and no rule, gate, example or slice still depends on removed parts, and perform a final full pass for `P1`/`P2` issues only.

---

## Round 13 Fix Audit

* **`R13-01` (`P1`, pre-split verification vs missing `@f__cancel`):** **Verified resolved.**
  * `spec.md:20, 58, 86, 96, 387, 391, 578, 630, 634, 757, 783` now consistently state that the pre-split module is **not** run through the Core verifier in 8.IR2 (because `@f__cancel` does not exist yet while `@f__drvcancel`/`@f__cancelc` already call it, matching `oxiscript/oxiscript-lower/src/async_fn.rs:347, 370` and `async_split.rs:586-652`).
  * `A-1`..`A-4` are `split_async`'s input check (reporting `OXS-E0700`, never panicking, matching `async_split.rs:162`); `A-1` (`spec.md:634`) checks that `cancel` does **not** exist yet, that `frame` is an existing struct matching the poll function's sole parameter, and that `params` are fields of `frame`. Core verification + `V-ASYNC-1` run on the split output (`spec.md:88, 387, 638`), matching `oxiscript/oxiscript-lower/tests/async_a3.rs:452`.
  * Mutation tests for `A-2`/`A-4` (`spec.md:757`) target `split_async`'s input check via the lowering's stop-before-split option (`spec.md:385`).
* **`R13-02` (`P1`, S6 identity gate and stale `RECORDED`/optimisation rows):** **Verified resolved.**
  * `Terminator::Await` (`spec.md:358, 370, 635, 679, 975-976`) keeps the `i32` `const` `site` operand that `park_marker` emits today (`oxiscript/oxiscript-lower/src/async_expr.rs:162`), leaving it dead in the `park` block just as `async_split.rs:352-354` does, so value ids and `h_v*` frame field names match identically.
  * `split_async` runs inside the lowering driver where `finish_async` runs today, before `build_main` (`oxiscript/oxiscript-lower/src/driver.rs:193-200`), creating `__cancel` and on-demand helpers (`cancel_children_fn`, `run_defers_fn`) in today's order (`spec.md:385, 708`).
  * The S6 gate (`spec.md:45, 389, 730, 742, 783`) is now a **port differential at the same commit** (in-lowering split behind a flag vs IR `split_async`, both with S1..S5 and L-1): identical `print_module` text, byte-identical linked Wasm at opt 0/1 across targets, identical transcripts, leak counts, and fuel on wasmi (and w2c2 where no pump is needed). L-1 has its own oracle against the pre-S6 commit (`spec.md:732, 743, 783`).
  * `async_a3_twice.oxir` (`spec.md:713`) is re-blessed only in S1 (`oxiir 2`, `cap` types; verified `async_a3.rs:451` prints lowered IR before `opt`), and untouched by S5 and S6. Stale rows in `9.3` (`RECORDED`, `spec.md:715`), `10.1` (`spec.md:730-734`), `10.2` (`spec.md:742-744`), and `Q-IR2-2` (`spec.md:812`) are all aligned.
* **`R13-03` (`P2`, residual contradictions in 5.7, 8.4, 9.1, 12.2):** **Verified resolved.**
  * `O-2` and `O-4b` (`spec.md:621, 624`) no longer carry dead `(P)` / `await` clauses.
  * Section `5.7` (`spec.md:417`) uses `awaited` with `HostOp` (`op_cancel` import, `cap`, `i32` op id) and cancellation via the generated `__cancel`, matching `5.2` and `A-3`.
  * Section `12.2` (`spec.md:826`) replaces the removed explicit-cancel-path risk with port drift; the BAD ACTOR row (`spec.md:785`) targets generated `__cancel` and port drift.
  * Section `9.1` (`spec.md:682-686`) puts `#form(presplit)` under `Module attrs` (verified against `oxiscript/oxiscript-ir/src/parse.rs:428` and `print.rs:13`) and specifies positional `#async_body(cancel, frame, 0|1, params...)`, verified parseable and round-trippable unchanged by `parse.rs:50-55, 490-524` and `print.rs:100-145` (including dotted names such as `main.1__cancel`).
  * `SG-4` (`spec.md:56`) also cleanly documents the 8.IR2 exception for the `split_async` port keeping `async_split.rs`'s owned-count bookkeeping until `5.6`.

---

## Removed-Parts Dependency Check & Final Full Pass

* **Removed/deferred parts (`slots`, `getfield.take`, `setfield.swap`, `PG-4`/`PG-5`/`PG-6`, explicit cancel paths, `cancelled`, `async.new`, pre-split verification, deferred facts `Unique`/`Distinct`/`restrict`/`Variant`/`Target`/`J4`):** Audited across the entire document. Every remaining mention is explicitly scoped to its deferred gate (`5.6` or `6.8`); no active rule, slice, oracle, or worked example depends on any removed feature.
* **Final full pass (`P1`/`P2` only):**
  * Checked `A-1`..`A-4` and `V-ASYNC-1..2` against `async_fn.rs`, `async_expr.rs`, `async_types.rs`, `async_split.rs`, and `driver.rs`: every lowered async shape (`await`, `select`, `scope`, `tryScope`, `host_await`, async arrows, zero-await `nop`) satisfies `A-1`..`A-4`, and every port-identity detail (imports, attributes, value numbering, block order, function order, data naming) is realizable.
  * Checked `O-1`..`O-7`, `O-4b`, and `V-ATTR-3` against the async runtime thunks (`async.spawn_poll`, `async.root_poll`, `async.cancel_task`, `async.run_defers`, `async.cancel_children`, `op_done`): all pass.
  * Checked `F-1`..`F-9`, `J0`/`J1`/`J1b`/`J3`, `V-TYPE-2`/`V-TYPE-3`, and the per-loop resize availability check (`6.3`) for soundness, overflow edge cases, and loop-carried `InBounds` staleness: all sound.
  * Checked capability rules (`C-1`..`C-4`, `HandleTable` runtime fix, `is_scalar()`/`elem_bytes` audit, `cap.none` placeholders including `async_split.rs`) and fuel/gate alignment across Sections `0`, `1`, `7`, `9.3`, `10`, `11`, `12`, and `14`: no `P1` or `P2` inconsistencies found.

---

## Findings

None (`0 P1`, `0 P2`, `0 P3`).

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| — | — | — | No P1 or P2 findings |

**Counts:** P1 = 0, P2 = 0, P3 = 0 (Total: 0 findings).
