# 8.Perf results on a GitHub runner (2026-12-01)

One job of `.github/workflows/oxiperf.yml` (branch `perf/2026-12-01`, commit 1b05d49): 30 invocations x 10 iterations per cell, first with the 8.Perf optimisations off (`OXI_OPT=0`), then on (`OXI_OPT=1`, the default), **on the same machine** (AMD EPYC 9V74, 4 logical CPUs, shared VM, uncontrolled DVFS). Full reports, summaries and manifests: `opt0/`, `opt1/`.

Caveats, read before quoting a number:

* **Not publishable** (dev tier, shared VM). Compare rows of this run with each other, never with other runs.
* The reports in `opt0/` and `opt1/` say runtime mode `stub`: **that label is wrong**. OxiPerf compiles with `oxiscript_lower::Options::default()`, which links the real runtime (`oxiscript-rc`, reference counting, memory freed and reused). Evidence in the data: `OXI_OPT=1` (retain/release elision) speeds up Map/Set by 24 to 55%, which a runtime without reference counting could not show. The label is fixed in the harness.
* Only Mandelbrot and Sieve are Are We Fast Yet; the rest are our own workloads and never a headline. Full AWFY plus Node is the next OxiPerf task.

## OXI_OPT=0 against OXI_OPT=1 (median wall time)

Speed-up = time at opt 0 / time at opt 1 - 1. Ratios to `rust-native` from the opt 1 run.

| workload | engine | OXI_OPT=0 ms | OXI_OPT=1 ms | speed-up | vs rust-native (opt 1) |
|---|---|---:|---:|---:|---:|
| awfy_mandelbrot | oxiscript-wasmi | 480.1 | 378.2 | +27% | 10.23x |
| awfy_mandelbrot | oxiscript-wasmtime | 37.7 | 37.6 | +0% | 1.02x |
| awfy_mandelbrot | oxiscript-w2c2 | 36.8 | 36.7 | +0% | 0.99x |
| awfy_mandelbrot | oxiscript-w2c2-unchecked | 36.8 | 36.7 | +0% | 0.99x |
| awfy_sieve | oxiscript-wasmi | 348.8 | 267.1 | +31% | 98.96x |
| awfy_sieve | oxiscript-wasmtime | 14.3 | 14.3 | +0% | 5.30x |
| awfy_sieve | oxiscript-w2c2 | 9.7 | 9.7 | -0% | 3.58x |
| awfy_sieve | oxiscript-w2c2-unchecked | 7.8 | 7.8 | -0% | 2.89x |
| sort | oxiscript-wasmi | 127.0 | 100.3 | +27% | 21.89x |
| sort | oxiscript-wasmtime | 7.1 | 7.1 | -0% | 1.54x |
| sort | oxiscript-w2c2 | 6.7 | 6.6 | +1% | 1.45x |
| sort | oxiscript-w2c2-unchecked | 5.9 | 5.9 | -0% | 1.29x |
| map_set | oxiscript-wasmi | 55.9 | 36.1 | +55% | 19.76x |
| map_set | oxiscript-wasmtime | 5.0 | 4.0 | +25% | 2.19x |
| map_set | oxiscript-w2c2 | 3.9 | 3.1 | +24% | 1.72x |
| map_set | oxiscript-w2c2-unchecked | 3.1 | 2.4 | +27% | 1.33x |
| string_template | oxiscript-wasmi | 100.2 | 70.5 | +42% | 41.16x |
| string_template | oxiscript-wasmtime | 7.7 | 6.0 | +27% | 3.52x |
| string_template | oxiscript-w2c2 | 7.5 | 5.5 | +36% | 3.22x |
| string_template | oxiscript-w2c2-unchecked | 5.4 | 4.2 | +28% | 2.46x |
| json_tokenize | oxiscript-wasmi | 62.1 | 53.7 | +16% | 94.31x |
| json_tokenize | oxiscript-wasmtime | 3.8 | 3.8 | -1% | 6.70x |
| json_tokenize | oxiscript-w2c2 | 4.0 | 4.0 | -1% | 7.03x |
| json_tokenize | oxiscript-w2c2-unchecked | 2.5 | 2.4 | +2% | 4.29x |
| tree | oxiscript-wasmi | 97.7 | 91.3 | +7% | 20.17x |
| tree | oxiscript-wasmtime | 8.2 | 7.0 | +17% | 1.54x |
| tree | oxiscript-w2c2 | 5.3 | 5.3 | +0% | 1.18x |
| tree | oxiscript-w2c2-unchecked | 4.6 | 4.6 | +1% | 1.02x |
| matmul | oxiscript-wasmi | 54.7 | 58.2 | -6% | 75.31x |
| matmul | oxiscript-wasmtime | 3.6 | 3.6 | -0% | 4.60x |
| matmul | oxiscript-w2c2 | 1.7 | 1.7 | +1% | 2.17x |
| matmul | oxiscript-w2c2-unchecked | 1.3 | 1.3 | +0% | 1.72x |

## Reading

* Interpreter (`wasmi`): +7% to +55% from 8.Perf; one regression, `matmul` -6% (open, recorded in the 8.Perf follow-ups).
* Compiled paths (`wasmtime`, `w2c2`): gains only where 8.Perf targeted the code (Map/Set +24 to +27%, string templates +27 to +36%, `tree` +17% on Wasmtime); numeric loops unchanged, as expected.
* Native path against Rust: Mandelbrot at parity (0.99x), most rows 1.2x to 3.6x; `json_tokenize` 4.3x to 7x is the weakest row and the subject of `docs/research/oxiscript-text-json-perf.md` (D-47, 8.Perf part 2).
* Geometric mean vs `rust-native`, opt 1: w2c2 1.89x (AWFY) and 2.29x (own); Wasmtime 2.32x and 2.88x; wasmi 31.8x and 37.0x.
