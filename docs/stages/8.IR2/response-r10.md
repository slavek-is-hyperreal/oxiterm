# 8.IR2 spec: response to review round 10 (final check)

Review: `neon/review-r10.md` (1 P1, 1 P2), against spec r10. Result: **2 accepted, 0 rejected**.

| Id | Sev | Verdict | Change |
|---|---|---|---|
| R10-01 | P1 | Accepted: V-TYPE-2 allowed a refined type on any instruction result, while F-1 justifies only `refine` results and J1b only block parameters, so a `const` or `null` could carry an unjustified fact and pass by erasure. | Simplest sound rule: `Ty::Refined` only on `refine` results and block parameters; every other result has an unrefined type. Stated in V-TYPE-2, in the `Ty::Refined` comment (3.2) and in 6.1 "Placement". |
| R10-02 | P2 | Accepted: S4's report needs O-4b on every load, and O-4b needs V-ATTR-3, both scheduled in S6. | V-ATTR-3 and O-4b move into S4 (report-only, with the rest of the extended checks); S6 makes them mandatory with the rest of the Ownership verifier. |

Spec status: r11, review converged.
