# awfy_cd: Are We Fast Yet CD

Port of the benchmark of the same name from [Are We Fast Yet](https://github.com/smarr/are-we-fast-yet) (Stefan Marr et al.) to OxiScript (`main.oxs`, our port: no upstream OxiScript port exists). The JavaScript row is the upstream JavaScript file at the pinned commit (see `upstream/PIN`), driven by `main.js` with AWFY's own verification. The upstream file is vendored verbatim. There is no Rust or C twin (AWFY has none and this suite has not added one), so the rows have no `rust-native` baseline.

Size: `n = 10` in the `server` profile, `2` for `--quick` (aircraft (collision detection frames)). Sizes were chosen from wasmi fuel (deterministic) so one iteration costs roughly 0.2 to 0.3 billion fuel, not from timings; the first GitHub run should correct them.

## What the port does and where it deviates from upstream

OxiPerf awfy_cd: port of the Are We Fast Yet CD, the collision detector (upstream cd.js, pinned in upstream/PIN).
run(n) = AWFY's cd(n): 200 frames of n aircraft; the checksum is the number of collisions found, which upstream
verifies for n = 2, 10, 100, 200, 250, 500 and 1000 (the JS adapter checks it with upstream's verifyResult).
Deviations (see the suite README):
 * the red-black tree is generic (`K extends Comparable<K>`, monomorphised, as the language allows interfaces
   as bounds only); node colours are a bool (`red`) instead of the strings 'red'/'black'; every `x.parent.y`
   chain goes through a null-checked accessor because the checker has no non-null assertion;
 * som's Vector is ported (generic, no identity operations); its forEach lambdas are written as loops, the tree's
   forEach keeps a closure argument;
 * a Motion/Aircraft with an odd aircraft count would have an undefined callsign upstream; here it is skipped
   (the verified sizes are all even);
 * Math.sqrt is std/math sqrt; Math.cos/Math.sin are std/math cos/sin (deterministic, may differ from V8 in the
   last bit, the collision count is what is compared); `x | 0` is `as i32` (the values are in range).

See also `docs/stages/8.Bench/awfy-findings.md` for the language gaps behind these deviations.
