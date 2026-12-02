# awfy_havlak: Are We Fast Yet Havlak

Port of the benchmark of the same name from [Are We Fast Yet](https://github.com/smarr/are-we-fast-yet) (Stefan Marr et al.) to OxiScript (`main.oxs`, our port: no upstream OxiScript port exists). The JavaScript row is the upstream JavaScript file at the pinned commit (see `upstream/PIN`), driven by `main.js` with AWFY's own verification. The upstream file is vendored verbatim. There is no Rust or C twin (AWFY has none and this suite has not added one), so the rows have no `rust-native` baseline.

Size: `n = 1` in the `server` profile, `1` for `--quick` (inner iterations (loop recognition)). Sizes were chosen from wasmi fuel (deterministic), not from timings. This is the smallest size upstream verifies and it costs about 11.9 billion fuel per iteration (about 5 s on wasmi): the whole benchmark is expensive, plan the run accordingly.

## What the port does and where it deviates from upstream

OxiPerf awfy_havlak: port of the Are We Fast Yet Havlak (upstream havlak.js, pinned in upstream/PIN).
run(n) = AWFY's innerBenchmarkLoop(n): LoopTesterApp.main(n, 50, 10, 10, 5), then upstream's own check of the
number of loops and nodes (verifiable for n = 1, 15, 150, 1500, 15000). Checksum 1 = verified, 0 = not.
Deviations (see the suite README):
 * no `===` on a type parameter: the identity collections are ported per element type (BBSet, LoopSet, IntSet,
   BBDict), som's Vector is generic and has no identity operations;
 * som's Vector/Set/IdentityDictionary are ported (AWFY's own collections), including Vector.atPut growth and
   the Dictionary resize/split; forEach/hasSome lambdas are written as loops;
 * the basic-block classification strings ('BB_SELF', ...) are integer constants;
 * upstream's `new Array(n)` holes are `null` slots; a hole in the block map (none occurs) is skipped.

See also `docs/stages/8.Bench/awfy-findings.md` for the language gaps behind these deviations.
