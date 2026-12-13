# 8.IR2 spec: response to review round 9

Review: `neon/review-r9.md` (0 P1, 1 P2, 1 P3), against spec r9. Result: **2 accepted, 0 rejected**.

| Id | Sev | Verdict | Evidence | Change |
|---|---|---|---|---|
| R9-01 | P2 | Accepted | `opt.rs` `elem_bytes` returns `None` for any type outside bool/integers/floats/`ptr`, and the array-literal rewrite is skipped when it does. | The S1 `is_scalar()` audit (3.2) now also lists `elem_bytes`, which must return 4 for `Ty::Cap`, with a test that a `Log[]` literal at opt 1 compiles to the same Wasm as v1. |
| R9-02 | P3 | Accepted | O-3 said "barriers", which 3.6 now splits into three predicates. | O-3 names `invalidates_borrow` (`dangerous` plus `is_unique` on the same type or any `fn`). |

Spec status: r10, review converged (pending final check).
