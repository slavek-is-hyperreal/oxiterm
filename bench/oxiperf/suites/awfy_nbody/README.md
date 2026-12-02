# awfy_nbody: Are We Fast Yet NBody

Port of the benchmark of the same name from [Are We Fast Yet](https://github.com/smarr/are-we-fast-yet) (Stefan Marr et al.) to OxiScript (`main.oxs`, our port: no upstream OxiScript port exists). The JavaScript row is the upstream JavaScript file at the pinned commit (see `upstream/PIN`), driven by `main.js` with AWFY's own verification. The upstream file is vendored verbatim. There is no Rust or C twin (AWFY has none and this suite has not added one), so the rows have no `rust-native` baseline.

Size: `n = 250_000` in the `server` profile, `1` for `--quick` (advance steps (upstream verifies the energy for 1 and 250000 only; checksum 1 = verified)). Sizes were chosen from wasmi fuel (deterministic), not from timings: 250000 steps is upstream's verified default and costs about 1.0 billion fuel per iteration (about 0.45 s on wasmi).

## What the port does and where it deviates from upstream

OxiPerf awfy_nbody: port of the Are We Fast Yet NBody (upstream nbody.js, pinned in upstream/PIN).
run(n) = n advance steps of the solar system (dt = 0.01), then the energy is compared with the
upstream verification values (n = 250000 and n = 1 only, as upstream). Checksum 1 = verified, else 0.
Deviation: upstream's forEach closures are plain loops here; Math.sqrt is std/math sqrt.

See also `docs/stages/8.Bench/awfy-findings.md` for the language gaps behind these deviations.
