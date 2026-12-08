# 8.Perf.2b A/B measurement (RC elision in class code)

Same method as [perf2a-ab.md](perf2a-ab.md): one machine, A and B alternating, native code (`oxiscript-w2c2`, `cc -O3 -flto`), per-call steady-state medians, ratio = B / A (lower is faster).

* **GitHub** (one `ubuntu-latest` runner, workflow `oxiperf-ab.yml` with `base_ref`, 3 alternating rounds): A = the commit `perf2b` branched from, B = `ba-perf2b` (8.Perf.2b plus the BAD ACTOR fixes). Run 47735244464.
* **Eee PC 1000HD** (Celeron M 900 MHz, 32-bit, antiX; `scripts/oxiperf-remote.sh`, profile `eee`, 5 x 4, A1 B1 A2 B2): A = the same base, B = `perf2b` before the BAD ACTOR fixes. A2/A1 drift below 2 % on every workload.

| workload | GitHub B/A | Eee B/A |
|---|---|---|
| lib_stackblur | 0.355 | 0.426 |
| awfy_list | 0.398 | 0.435 |
| awfy_richards | 0.606 | 0.628 |
| lib_base64 | 0.755 | 0.784 |
| awfy_deltablue | 0.781 | 0.764 |
| awfy_towers | 0.805 | 0.834 |
| awfy_cd | 0.812 | 0.786 |
| awfy_havlak | 0.880 | 0.848 |
| the other 19 | 0.94 - 1.02 | 0.92 - 1.01 |
| geometric mean (27) | **0.874** | **0.882** |

Program checksums are identical on both sides. The speed-up comes from RC elision alone (fuel per call falls by the same ratio; the out-of-memory runtime changes never run in these workloads): see [bad-actor-perf2b.md](bad-actor-perf2b.md), "Speedup explanation".
