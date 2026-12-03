# Full Are We Fast Yet on a GitHub runner (2026-12-03)

One job of `.github/workflows/oxiperf.yml` (branch `perf/awfy-full`, run 46998151898, 2026-12-02 23:50 to 2026-12-03 02:56 UTC), AMD EPYC 7763, 4 logical CPUs, shared VM, uncontrolled DVFS. All 14 AWFY benchmarks plus our 6 workloads, 8 engines, first `OXI_OPT=0`, then `OXI_OPT=1` (default), on the same machine. 30 invocations x 10 iterations per cell (2 warm-up calls), except **Havlak: 5 invocations x 3 iterations** (1 warm-up), because one Havlak iteration costs about 17 s on wasmi. Full reports: `opt0/`, `opt1/`, `opt0-havlak/`, `opt1-havlak/` (report, summary, manifest; the raw samples stay in the run's artifact). Checksums: all executors agree on every workload.

Caveats, read before quoting a number:

* **Not publishable** (dev tier, shared VM). Compare rows of this run with each other, never with other runs. The Havlak rows rest on 15 samples per cell, the rest on 300.
* The `rust-native` and `c-gcc` rows exist only for the workloads that have a Rust or C version (Mandelbrot, Sieve and our own six), so the Node row is the common baseline here.
* Richards and DeltaBlue were run from upstream files fetched at run time (licence not verified; not committed).

## OxiScript against Node (median wall time, `OXI_OPT=1`)

`w2c2` = OxiScript compiled ahead of time to native code through C (the fastest OxiScript path); `wasmi` = the interpreter with fuel metering (the default sandboxed runner); `wasmtime` = a JIT for the same Wasm. A ratio above 1 means OxiScript is slower than Node.

| workload | OxiScript w2c2 ms | wasmi ms | Node ms | w2c2 / Node | wasmtime / Node | OXI_OPT 0 / 1 (w2c2) |
|---|---:|---:|---:|---:|---:|---:|
| awfy_bounce | 10.0 | 144.0 | 3.35 | 2.99x | 3.76x | 1.02x |
| awfy_cd | 14.2 | 255.0 | 3.32 | 4.28x | 5.69x | 1.01x |
| awfy_deltablue | 16.1 | 281.0 | 5.0 | 3.22x | 4.12x | 0.98x |
| awfy_havlak | 725.0 | 11201.0 | 91.2 | 7.95x | 8.54x | 1.03x |
| awfy_json | 19.3 | 280.0 | 6.38 | 3.03x | 3.04x | 1.31x |
| awfy_list | 12.5 | 182.0 | 0.526 | 23.76x | 34.79x | 0.99x |
| awfy_mandelbrot | 43.0 | 659.0 | 42.9 | 1.00x | 1.03x | 1.00x |
| awfy_nbody | 42.4 | 529.0 | 25.3 | 1.68x | 1.53x | 1.63x |
| awfy_permute | 8.37 | 141.0 | 7.8 | 1.07x | 1.25x | 3.29x |
| awfy_queens | 8.38 | 129.0 | 5.33 | 1.57x | 1.43x | 1.79x |
| awfy_richards | 10.8 | 159.0 | 1.31 | 8.24x | 11.30x | 1.02x |
| awfy_sieve | 12.4 | 314.0 | 13.4 | 0.93x | 1.42x | 1.00x |
| awfy_storage | 14.7 | 187.0 | 1.03 | 14.27x | 15.05x | 1.01x |
| awfy_towers | 12.0 | 167.0 | 1.79 | 6.70x | 9.72x | 0.99x |
| json_tokenize | 5.08 | 64.8 | 3.3 | 1.54x | 1.41x | 1.00x |
| map_set | 3.96 | 41.4 | 5.23 | 0.76x | 0.93x | 1.26x |
| matmul | 1.99 | 68.7 | 1.52 | 1.31x | 2.76x | 1.01x |
| sort | 8.04 | 124.0 | 9.08 | 0.89x | 0.91x | 1.02x |
| string_template | 7.37 | 84.5 | 3.77 | 1.95x | 1.99x | 1.31x |
| tree | 7.47 | 111.0 | 1.68 | 4.45x | 4.93x | 1.01x |
| **geometric mean (20)** | | | | **2.74x** | **3.25x** | **1.17x** |

## What it says

* **Number crunching is at Node's level.** Mandelbrot 1.00x, Sieve 0.93x, Permute 1.07x, Map/Set 0.76x and Sort 0.89x (both faster than Node).
* **Object-heavy code is far behind:** List 23.8x, Storage 14.3x, Richards 8.2x, Havlak 8.0x, Towers 6.7x. This matches the smoke run of 2026-12-02 and the optimisation survey (`docs/research/oxiscript-optimization-survey.md`): the time goes into reference-count traffic, which rule R5 does not remove in class code. That is what the 8.Perf.2a-2l sub-stages attack, one at a time, each measured against this run.
* **The existing optimisations (`OXI_OPT=1`)** help where they apply: Permute 3.3x, Queens 1.8x, NBody 1.6x, JSON and string templates 1.3x; elsewhere they change nothing.
* **Fuel metering costs 5.8% on average** (geometric mean of wasmi with fuel over wasmi without fuel over 19 workloads, from 0.99x to 1.13x; table in `opt1/report.md`, section "Cost of fuel metering"). Input for [D-50](../../../roadmap/oxiscript.md#d-50).
