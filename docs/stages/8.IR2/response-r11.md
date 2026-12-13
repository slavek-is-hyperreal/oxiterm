# 8.IR2 spec: response to review round 11

Review: `neon/review-r11.md` (2 P1, both in `split_async` mode `slots`), against spec r11. Result: **2 accepted**, answered by the lead's decision to simplify (round 11): the `slots` mode has produced new P1 defects in several rounds (R1-09, R2-07, R3-07, R4-08, R11-01, R11-02), so it leaves 8.IR2.

| Id | Sev | Verdict | Change |
|---|---|---|---|
| R11-01 | P1 | Accepted (static counts `c >= 2` across an `await` and inside scopes are not handled soundly by the one-move-plus-surrender design) | `slots` deferred (new 5.6) with a gate that includes R11-01 as a regression test. |
| R11-02 | P1 | Accepted (dominance and counts of reloaded and outer values through `hpre` loops) | Same; R11-02 is in the 5.6 gate. |

What S6 does now (5.3): it moves today's transform into the IR **with today's frame layout and today's park/resume behaviour** (homing with a count per home, surrender/re-acquire at parks, the `defers` array, `hpre`/`edge`, generated cancel, F2 trampoline), driven by `await`/`cancelled`/`async.new` and taking the cancel code from explicit cancel paths. The Ownership verifier is mandatory on the pre-split form and on every function except the split-generated poll/cancel bodies, whose homing invariant is asserted in debug builds and checked by the async differential with leak counts, as today; RC optimisation runs on the pre-split bodies (PG-4 restated).

Removed with `slots`: `getfield.take`, `setfield.swap` (3.5, V-OP-TAKE/SWAP, O-5, grammar, effect lists), PG-5 and PG-6 (marked deferred), the `slots` example in 14.1 and the `setfield.swap` example in 14.3, the `slots` rows in 10.5 and 12.2, and every mention in 2, 3.6, 3.7, 5.4, 9.3, 11 and 13. PG-7 is now "await code size does not grow".

Spec status: r12.
