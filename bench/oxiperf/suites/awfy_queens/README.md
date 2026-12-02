# awfy_queens: Are We Fast Yet Queens

Port of the benchmark of the same name from [Are We Fast Yet](https://github.com/smarr/are-we-fast-yet) (Stefan Marr et al.) to OxiScript (`main.oxs`, our port: no upstream OxiScript port exists). The JavaScript row is the upstream JavaScript file at the pinned commit (see `upstream/PIN`), driven by `main.js` with AWFY's own verification. The upstream file is vendored verbatim. There is no Rust or C twin (AWFY has none and this suite has not added one), so the rows have no `rust-native` baseline.

Size: `n = 150` in the `server` profile, `3` for `--quick` (benchmark() runs (ten 8-queens solves each, verified true)). Sizes were chosen from wasmi fuel (deterministic) so one iteration costs roughly 0.2 to 0.3 billion fuel, not from timings; the first GitHub run should correct them.

## What the port does and where it deviates from upstream

OxiPerf awfy_queens: port of the Are We Fast Yet Queens (upstream queens.js, pinned in upstream/PIN).
run(n) = n times benchmark() (ten 8-queens solves, verified upstream-side to be true); checksum = number of true results.
Deviation: none in the algorithm; `new Array(n).fill(v)` is a loop of pushes, the benchmark object is created per run.

See also `docs/stages/8.Bench/awfy-findings.md` for the language gaps behind these deviations.
