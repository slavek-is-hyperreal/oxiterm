# 8.IR2 spec: response to review round 8

Review: `neon/review-r8.md` (Gemini Neon, 4 findings: 2 P1, 1 P2, 1 P3), against spec r8. Result: **4 accepted, 0 rejected**. Section numbers refer to spec r9.

| Id | Sev | Verdict | Change |
|---|---|---|---|
| R8-01 | P1 | Accepted (my L-2 design was incomplete: `member()`'s own `drop_o` also releases the base) | Following the lead's direction, the spec no longer designs this fix. The index-expression use-after-free is a bug in **today's** compiler; the 8.4 wave BAD ACTOR round fixes it in `oxiscript-lower` with regression tests before 8.IR2 starts (BA-W items, `docs/stages/8.4/bad-actor-wave.md` on `wave-merge`). The v2 lowering keeps the fixed behaviour; the S4 report must show no violation from this pattern (section 11, "Lowering changes"). |
| R8-02 | P1 | Accepted (my L-3 design assumed call summaries in `call.rs`, which does not have them, and missed transitive `lw.eq`/`lw.hash` callees and arrays live across the loops) | Same treatment as R8-01: fixed in the current compiler by the wave's BAD ACTOR round, not designed here. **The fuel baseline of every 8.IR2 gate is the compiler after those fixes**, so their RC pairs are not an 8.IR2 fuel exception; Q-IR2-8 now covers only L-1. |
| R8-03 | P2 | Accepted | `getfield.take` and `setfield.swap` both join `dangerous`, so `frees ⊆ dangerous` holds; `EffectInfo` stores `dangerous` and the `is_unique` operand type instead of one `barriers` set; the S4 gate names the three predicates (`dangerous`, `invalidates_borrow`, `try_pair`) and requires call summaries equal to `CallGraphDrops`. |
| R8-04 | P3 | Accepted | The S6 gate mentions the pre-fixed patterns; the inaccurate L-2 sentence about holding the base is gone with L-2 itself. L-1 is unchanged. |
