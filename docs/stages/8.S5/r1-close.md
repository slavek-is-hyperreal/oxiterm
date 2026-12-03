# 8.S5 Shakedown and 8.3c Compute-capable GpuContext: round R1 closed (2026-12-03)

Round R1 of the interleaved order (roadmap queue item "2. and 3. interleaved"): small ports tell what to fix, fix it, check, repeat. Merged on main at d0780ce (gate on the merged result green), measured with OxiPerf at the same commit.

| R1 item | Result |
|---|---|
| 3-4 small libraries | 6 ports in `std-preview/` (levenshtein, base64, hex, color-convert, semver, iso8601-duration), about 14 000 results compared with the originals ([r1-report.md](r1-report.md)) |
| one compute-heavy library | StackBlur (stackblur-canvas 3.0.1, MIT), identical to the original on 110 + 74 images |
| AWFY findings F-1..F-4 | fixed (lowering for F-1, F-2; checker for F-3, F-4), plus S5-R1-22 (lowering) and a checker hole for closures over narrowed struct fields |
| BAD ACTOR on the checker/lowering changes | [bad-actor-r1b.md](bad-actor-r1b.md): the changes held; two older high findings of the same class fixed (BA-1 `u?.kind`, BA-2 `switch` on `T \| null`); BA-3..BA-5 (low) go to R2 |
| friction log | 25 entries ([friction-r1.md](friction-r1.md)); the biggest: regular expressions with groups, dates, array literals limited by Wasm locals |
| 8.3c foundation | compute tier negotiation, texture registry, first compute shader (3x3 blur, byte-exact with the CPU), BAD ACTOR with 12 fixes ([../8.3c/bad-actor.md](../8.3c/bad-actor.md)); passes on lavapipe and on the real R7 260X |
| OxiPerf at the end of the round | GitHub run 47074116988 at d0780ce: every workload within 1% of the 2026-12-03 night baseline ([results-2026-12-03-gh](../8.Perf/results-2026-12-03-gh/README.md)); geometric mean of compiled OxiScript over Node 2.73x (baseline 2.74x). R1 changed correctness, not speed, and the compiler fixes cost nothing measurable |
| first GPU number | 3x3 blur on the R7 260X: kernel 20x four CPU threads at 4096x4096, about 2x including the transfers ([../8.3c/bad-actor.md](../8.3c/bad-actor.md)) |

## Into round R2

1. 3-4 more libraries (regular expressions with groups and a date type first, the two high frictions).
2. Fixes from R1: BA-4 (accept `x === T` when `x` is known null, result `false`), BA-5 (`switch` over all values of an `enum | null` or `bool | null` plus `case null` counts as exhaustive), BA-3 (mark the `let x: T;` placeholder in the IR and tighten the verifier again), and the frictions ranked first in r1-report.md.
3. StackBlur as a hand-written GPU kernel, measured against the OxiScript port on the R1 fixtures (8.3c slice 2), data kept on the GPU between steps where the API allows it.
4. Open in 8.3c: the browser size spike; the owner's decision on C-09 (who may destroy the shared GPU context, a device-wide memory quota).
5. Each round again ends with an OxiPerf run and a short report.
