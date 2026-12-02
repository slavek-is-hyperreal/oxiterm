# awfy_storage: Are We Fast Yet Storage

Port of the benchmark of the same name from [Are We Fast Yet](https://github.com/smarr/are-we-fast-yet) (Stefan Marr et al.) to OxiScript (`main.oxs`, our port: no upstream OxiScript port exists). The JavaScript row is the upstream JavaScript file at the pinned commit (see `upstream/PIN`), driven by `main.js` with AWFY's own verification. The upstream file is vendored verbatim. There is no Rust or C twin (AWFY has none and this suite has not added one), so the rows have no `rust-native` baseline.

Size: `n = 13` in the `server` profile, `3` for `--quick` (benchmark() runs (tree of 5461 arrays; upstream verifies the count)). Sizes were chosen from wasmi fuel (deterministic) so one iteration costs roughly 0.2 to 0.3 billion fuel, not from timings; the first GitHub run should correct them.

## What the port does and where it deviates from upstream

OxiPerf awfy_storage: port of the Are We Fast Yet Storage (upstream storage.js, pinned in upstream/PIN).
run(n) = n times benchmark(), each verified upstream-side to count 5461 nodes; checksum = sum.
Deviation: upstream builds nested JS arrays (an inner array holds 4 arrays, a leaf is an array of
(random % 10) + 1 empty slots). OxiScript has no array type that holds arrays of itself, so each array is a
Node class that owns one `Node | null` array: the same allocations plus one small wrapper per array.

See also `docs/stages/8.Bench/awfy-findings.md` for the language gaps behind these deviations.
