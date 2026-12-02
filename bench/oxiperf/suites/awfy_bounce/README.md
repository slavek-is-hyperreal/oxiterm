# awfy_bounce: Are We Fast Yet Bounce

Port of the benchmark of the same name from [Are We Fast Yet](https://github.com/smarr/are-we-fast-yet) (Stefan Marr et al.) to OxiScript (`main.oxs`, our port: no upstream OxiScript port exists). The JavaScript row is the upstream JavaScript file at the pinned commit (see `upstream/PIN`), driven by `main.js` with AWFY's own verification. The upstream file is vendored verbatim. There is no Rust or C twin (AWFY has none and this suite has not added one), so the rows have no `rust-native` baseline.

Size: `n = 150` in the `server` profile, `3` for `--quick` (benchmark() runs (100 balls, 50 steps; upstream verifies 1331 bounces each)). Sizes were chosen from wasmi fuel (deterministic) so one iteration costs roughly 0.2 to 0.3 billion fuel, not from timings; the first GitHub run should correct them.

## What the port does and where it deviates from upstream

OxiPerf awfy_bounce: port of the Are We Fast Yet Bounce (upstream bounce.js, pinned in upstream/PIN).
run(n) = n times benchmark(), each verified upstream-side to give 1331 bounces; the checksum is the sum.
Deviation: none in the algorithm; Math.abs is a local function, JS arrays of balls are an array filled with push.

See also `docs/stages/8.Bench/awfy-findings.md` for the language gaps behind these deviations.
