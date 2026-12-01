# OxiPerf report: opt0

**Suite: 8.Bench part 2 (cross-language suite), v0 subset: unfrozen dev report, gated on owner approval Q-OP-1.**

**Not publishable.** dev tier: fewer invocations than R15 (10), no controlled DVFS, no isolated core; harness output, not a frozen report Tier `ci`; harness version 0.0.4.

**OxiScript runtime mode measured: `stub`** (test-stub runtime with a bump allocator that never reuses memory; the real runtime and f64-to-text arrive with 8.M-link, re-run after that merge). Allocation-heavy rows (`tree`, `string_template`, `json_tokenize`, `map_set`) are flattered by bump allocation, and every iteration uses a fresh instance.

Checksums: **all executors agree on every workload**.

## Machine

| | |
|---|---|
| CPU | AMD EPYC 9V74 80-Core Processor |
| Logical CPUs / RAM | 4 / 15983 MiB |
| OS | Linux version 7.0.0-1020-azure |
| Governor / turbo disabled | null / null |
| Pinned core | null |
| Uncontrolled DVFS | true |
| Load average at start / end | 2.57 / 1.15 |
| Git commit | 1b05d4949b2027f884d422a69be6fc292e5833fe" (dirty: false) |
| Plan | fixed: 30 invocations x 10 iterations per cell; 2 warm-up calls, at least 10.0 ms per timed iteration; per-cell counts in manifest.json |

## Workloads

| id | origin | what | track | n | n means |
|---|---|---|---|---:|---|
| awfy_mandelbrot | awfy | AWFY Mandelbrot | base | 500 | image size (upstream verifies 500 -> 191) |
| awfy_sieve | awfy | AWFY Sieve | base | 500 | sieves of 5000 (669 primes each) |
| sort | own | merge sort | base | 60000 | i32 keys |
| map_set | own | Map/Set churn | stdlib | 20000 | inserts, lookups, removals each |
| string_template | own | string template | base | 12000 | rows |
| json_tokenize | own | JSON tokenizer | base | 6000 | records (about 80 bytes each) |
| tree | own | tree alloc/walk | base | 13 | tree depth (8 trees) |
| matmul | own | matmul f64 | base | 100 | matrix dimension |

`origin awfy` = Are We Fast Yet: the JavaScript twin is the **upstream file, vendored verbatim at a pinned commit** (`upstream/PIN`); the Rust, C and OxiScript twins are our ports of the same algorithm because no upstream port exists (so they are not independent of the OxiScript author). `origin own` = our own workload, every twin written here, **reported separately and never a headline**. `base` = identical algorithm in every language (sources in `bench/oxiperf/suites/<id>/`); `stdlib` = each language's built-in hash map/set (the C row is absent: C has none). Every executor returns a u32 checksum and all must agree.
## Tools

| Tool | Version | Flags |
|---|---|---|
| gcc | gcc (Ubuntu 15.2.0-16ubuntu1) 15.2.0 | -O2 -ffp-contract=off -DNDEBUG |
| node | v24.22.3 |  |
| oxiscript | 0.0.4 |  |
| rustc | rustc 1.100.0 (0ef1bc386 2026-11-09) | cargo release profile: opt-level=3, codegen-units=16, no LTO, panic=unwind |
| w2c2 | available | cc -O2 -ffp-contract=off -fno-strict-aliasing, -DW2C2_RUNTIME_CHECKS=1 for oxiscript-w2c2 (not for -unchecked); w2c2 -f 150 |
| wasmi | 2.0.3 |  |
| wasmtime | 51.0.0 | Engine::default() (Cranelift, opt_level speed), module compiled once per process |

## Wall time (warm, steady state)

Median over all measured iterations of all invocations, 95% hierarchical bootstrap interval of the median (10000 resamples), p95, and the ratio to `rust-native` with its interval. `verdict` follows R18: a difference counts only if the interval excludes 1.0 and the point estimate is at least 10% away. `n` is the problem size. Fuel is wasmi's deterministic metering and is **not** comparable across engines.

| workload (origin, track, n) | engine | median ms | 95% CI ms | p95 ms | vs rust-native | verdict | fuel | warm-up drift |
|---|---|---:|---|---:|---|---|---:|---|
| awfy_mandelbrot (awfy, base, 500) | oxiscript-wasmi | 480 | 479 to 482 | 500 | 12.99x [12.94, 13.04] | slower | 1976420138 | slowdown+steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-wasmtime | 37.7 | 37.6 to 37.7 | 37.9 | 1.02x [1.02, 1.02] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-w2c2 | 36.8 | 36.8 to 36.8 | 36.9 | 0.99x [0.99, 0.99] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-w2c2-unchecked | 36.8 | 36.7 to 36.8 | 36.9 | 0.99x [0.99, 0.99] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | rust-native | 37.0 | 37.0 to 37.0 | 37.1 | baseline | - | - | steady |
| awfy_mandelbrot (awfy, base, 500) | c-gcc | 36.7 | 36.7 to 36.7 | 36.8 | 0.99x [0.99, 0.99] | parity / within noise | - | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-wasmi | 349 | 346 to 351 | 368 | 129.29x [128.33, 130.01] | slower | 765441645 | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-wasmtime | 14.3 | 14.2 to 14.7 | 14.9 | 5.31x [5.27, 5.46] | slower | - | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-w2c2 | 9.66 | 9.64 to 9.68 | 9.78 | 3.58x [3.57, 3.59] | slower | - | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-w2c2-unchecked | 7.79 | 7.79 to 7.80 | 8.05 | 2.89x [2.89, 2.89] | slower | - | steady |
| awfy_sieve (awfy, base, 500) | rust-native | 2.70 | 2.70 to 2.70 | 2.72 | baseline | - | - | steady |
| awfy_sieve (awfy, base, 500) | c-gcc | 2.72 | 2.72 to 2.72 | 2.77 | 1.01x [1.01, 1.01] | parity / within noise | - | steady |
| sort (own, base, 60000) | oxiscript-wasmi | 127 | 126 to 128 | 129 | 27.71x [27.55, 27.84] | slower | 239202692 | slowdown+steady |
| sort (own, base, 60000) | oxiscript-wasmtime | 7.05 | 7.05 to 7.06 | 7.25 | 1.54x [1.54, 1.54] | slower | - | steady |
| sort (own, base, 60000) | oxiscript-w2c2 | 6.74 | 6.74 to 6.74 | 6.78 | 1.47x [1.47, 1.47] | slower | - | steady |
| sort (own, base, 60000) | oxiscript-w2c2-unchecked | 5.90 | 5.89 to 5.90 | 5.93 | 1.29x [1.29, 1.29] | slower | - | steady |
| sort (own, base, 60000) | rust-native | 4.58 | 4.58 to 4.59 | 4.62 | baseline | - | - | steady |
| sort (own, base, 60000) | c-gcc | 4.29 | 4.29 to 4.30 | 4.32 | 0.94x [0.94, 0.94] | parity / within noise | - | steady |
| map_set (own, stdlib, 20000) | oxiscript-wasmi | 55.9 | 55.8 to 56.1 | 57.2 | 30.66x [30.56, 30.77] | slower | 110837859 | speedup+steady |
| map_set (own, stdlib, 20000) | oxiscript-wasmtime | 4.99 | 4.97 to 5.02 | 5.29 | 2.74x [2.72, 2.75] | slower | - | speedup+steady |
| map_set (own, stdlib, 20000) | oxiscript-w2c2 | 3.91 | 3.90 to 3.92 | 4.13 | 2.14x [2.14, 2.15] | slower | - | slowdown+steady |
| map_set (own, stdlib, 20000) | oxiscript-w2c2-unchecked | 3.08 | 3.07 to 3.09 | 3.12 | 1.69x [1.68, 1.69] | slower | - | steady |
| map_set (own, stdlib, 20000) | rust-native | 1.82 | 1.82 to 1.83 | 1.84 | baseline | - | - | steady |
| string_template (own, base, 12000) | oxiscript-wasmi | 100 | 99.8 to 101 | 104 | 58.52x [58.23, 58.90] | slower | 251420006 | speedup+steady |
| string_template (own, base, 12000) | oxiscript-wasmtime | 7.65 | 7.60 to 7.73 | 8.18 | 4.47x [4.44, 4.51] | slower | - | steady |
| string_template (own, base, 12000) | oxiscript-w2c2 | 7.51 | 7.49 to 7.56 | 7.89 | 4.38x [4.37, 4.42] | slower | - | steady |
| string_template (own, base, 12000) | oxiscript-w2c2-unchecked | 5.38 | 5.33 to 5.41 | 5.73 | 3.14x [3.11, 3.16] | slower | - | speedup+steady |
| string_template (own, base, 12000) | rust-native | 1.71 | 1.71 to 1.72 | 1.78 | baseline | - | - | speedup+steady |
| string_template (own, base, 12000) | c-gcc | 1.47 | 1.46 to 1.47 | 1.52 | 0.86x [0.85, 0.86] | faster | - | steady |
| json_tokenize (own, base, 6000) | oxiscript-wasmi | 62.1 | 61.8 to 62.3 | 64.0 | 109.07x [108.58, 109.65] | slower | 135670314 | steady |
| json_tokenize (own, base, 6000) | oxiscript-wasmtime | 3.77 | 3.74 to 3.81 | 4.10 | 6.63x [6.57, 6.69] | slower | - | slowdown+speedup+steady |
| json_tokenize (own, base, 6000) | oxiscript-w2c2 | 3.96 | 3.95 to 3.97 | 4.15 | 6.96x [6.94, 6.99] | slower | - | steady |
| json_tokenize (own, base, 6000) | oxiscript-w2c2-unchecked | 2.48 | 2.45 to 2.55 | 2.67 | 4.37x [4.31, 4.49] | slower | - | steady |
| json_tokenize (own, base, 6000) | rust-native | 0.569 | 0.568 to 0.570 | 0.578 | baseline | - | - | steady |
| json_tokenize (own, base, 6000) | c-gcc | 0.598 | 0.597 to 0.599 | 0.607 | 1.05x [1.05, 1.05] | parity / within noise | - | steady |
| tree (own, base, 13) | oxiscript-wasmi | 97.7 | 97.5 to 98.0 | 100 | 21.61x [21.55, 21.68] | slower | 159592780 | steady |
| tree (own, base, 13) | oxiscript-wasmtime | 8.16 | 8.12 to 8.21 | 8.39 | 1.81x [1.80, 1.82] | slower | - | steady |
| tree (own, base, 13) | oxiscript-w2c2 | 5.34 | 5.33 to 5.34 | 5.43 | 1.18x [1.18, 1.18] | slower | - | steady |
| tree (own, base, 13) | oxiscript-w2c2-unchecked | 4.63 | 4.63 to 4.64 | 4.76 | 1.03x [1.02, 1.03] | parity / within noise | - | speedup+steady |
| tree (own, base, 13) | rust-native | 4.52 | 4.52 to 4.53 | 4.60 | baseline | - | - | slowdown+steady |
| tree (own, base, 13) | c-gcc | 2.75 | 2.73 to 2.76 | 2.91 | 0.61x [0.60, 0.61] | faster | - | steady |
| matmul (own, base, 100) | oxiscript-wasmi | 54.7 | 53.6 to 55.9 | 60.3 | 70.93x [69.49, 72.41] | slower | 170760047 | slowdown+speedup+steady |
| matmul (own, base, 100) | oxiscript-wasmtime | 3.56 | 3.55 to 3.56 | 3.70 | 4.61x [4.60, 4.62] | slower | - | steady |
| matmul (own, base, 100) | oxiscript-w2c2 | 1.70 | 1.70 to 1.70 | 1.71 | 2.20x [2.20, 2.20] | slower | - | steady |
| matmul (own, base, 100) | oxiscript-w2c2-unchecked | 1.33 | 1.33 to 1.33 | 1.34 | 1.72x [1.72, 1.73] | slower | - | steady |
| matmul (own, base, 100) | rust-native | 0.772 | 0.771 to 0.772 | 0.778 | baseline | - | - | speedup+steady |
| matmul (own, base, 100) | c-gcc | 0.569 | 0.569 to 0.570 | 0.575 | 0.74x [0.74, 0.74] | faster | - | steady |

Geometric mean of the ratio to `rust-native` **per origin group** (`awfy` is the only candidate for a headline, `own` is a separate labelled number; both only mean something next to the table above; min and max are the extremes):

| origin | engine | benchmarks | geomean | min | max |
|---|---|---:|---:|---:|---:|
| awfy | c-gcc | 2 | 1.000x | 0.992x | 1.01x |
| awfy | oxiscript-w2c2 | 2 | 1.89x | 0.994x | 3.58x |
| awfy | oxiscript-w2c2-unchecked | 2 | 1.69x | 0.994x | 2.89x |
| awfy | oxiscript-wasmi | 2 | 41.0x | 13.0x | 129x |
| awfy | oxiscript-wasmtime | 2 | 2.33x | 1.02x | 5.31x |
| own | c-gcc | 5 | 0.823x | 0.608x | 1.05x |
| own | oxiscript-w2c2 | 6 | 2.51x | 1.18x | 6.96x |
| own | oxiscript-w2c2-unchecked | 6 | 1.94x | 1.03x | 4.37x |
| own | oxiscript-wasmi | 6 | 45.0x | 21.6x | 109x |
| own | oxiscript-wasmtime | 6 | 3.18x | 1.54x | 6.63x |

## Startup and compile latency

`cold process` = spawn to exit of a child that only runs the workload once (process start, engine start, load, first call). `load` = module load, validation/translation or compile, and instantiation of the first instance (Wasm engines). `first call` = the cold first execution. `compile` = source to artifact (OxiScript: in-process check, lowering, codegen and validation, median of 6 after a first call; C: gcc best of 3 with link; JS and the Rust baseline have no ahead-of-time step here).

| workload | engine | cold process ms | load ms | first call ms | compile ms (first / median) |
|---|---|---:|---:|---:|---|
| awfy_mandelbrot | oxiscript-wasmi | 481 | 3.00 | 476 | 4.63 / 1.99 |
| awfy_mandelbrot | oxiscript-wasmtime | 107 | 66.4 | 38.2 | 4.63 / 1.99 |
| awfy_mandelbrot | oxiscript-w2c2 | 38.3 | 0.017 | 37.0 | 3104 |
| awfy_mandelbrot | oxiscript-w2c2-unchecked | 38.3 | 0.017 | 37.0 | 2097 |
| awfy_mandelbrot | rust-native | 38.8 | 0.000 | 37.2 | - |
| awfy_mandelbrot | c-gcc | 37.8 | - | 36.9 | 67.1 |
| awfy_sieve | oxiscript-wasmi | 349 | 2.96 | 345 | 2.19 / 1.87 |
| awfy_sieve | oxiscript-wasmtime | 84.6 | 66.3 | 16.0 | 2.19 / 1.87 |
| awfy_sieve | oxiscript-w2c2 | 11.0 | 0.017 | 9.79 | 3103 |
| awfy_sieve | oxiscript-w2c2-unchecked | 9.20 | 0.016 | 7.95 | 2203 |
| awfy_sieve | rust-native | 4.24 | 0.000 | 2.74 | - |
| awfy_sieve | c-gcc | 3.59 | - | 2.77 | 66.2 |
| sort | oxiscript-wasmi | 130 | 3.02 | 125 | 2.49 / 2.14 |
| sort | oxiscript-wasmtime | 77.4 | 67.1 | 8.11 | 2.49 / 2.14 |
| sort | oxiscript-w2c2 | 8.47 | 0.019 | 7.20 | 3175 |
| sort | oxiscript-w2c2-unchecked | 7.58 | 0.017 | 6.32 | 2197 |
| sort | rust-native | 6.23 | 0.000 | 4.73 | - |
| sort | c-gcc | 5.28 | - | 4.44 | 78.1 |
| map_set | oxiscript-wasmi | 61.2 | 3.35 | 55.9 | 6.87 / 5.83 |
| map_set | oxiscript-wasmtime | 82.4 | 73.8 | 6.35 | 6.87 / 5.83 |
| map_set | oxiscript-w2c2 | 5.92 | 0.017 | 4.63 | 3109 |
| map_set | oxiscript-w2c2-unchecked | 5.04 | 0.017 | 3.72 | 2140 |
| map_set | rust-native | 3.52 | 0.000 | 2.01 | - |
| string_template | oxiscript-wasmi | 105 | 3.02 | 99.9 | 2.43 / 2.08 |
| string_template | oxiscript-wasmtime | 79.7 | 67.3 | 10.3 | 2.43 / 2.08 |
| string_template | oxiscript-w2c2 | 8.85 | 0.017 | 7.64 | 2762 |
| string_template | oxiscript-w2c2-unchecked | 6.72 | 0.017 | 5.49 | 1935 |
| string_template | rust-native | 3.22 | 0.000 | 1.73 | - |
| string_template | c-gcc | 2.29 | - | 1.46 | 67.8 |
| json_tokenize | oxiscript-wasmi | 68.2 | 3.05 | 63.3 | 2.74 / 2.38 |
| json_tokenize | oxiscript-wasmtime | 74.6 | 67.5 | 4.99 | 2.74 / 2.38 |
| json_tokenize | oxiscript-w2c2 | 5.87 | 0.017 | 4.59 | 2841 |
| json_tokenize | oxiscript-w2c2-unchecked | 4.29 | 0.016 | 2.99 | 1917 |
| json_tokenize | rust-native | 2.23 | 0.000 | 0.755 | - |
| json_tokenize | c-gcc | 1.66 | - | 0.832 | 91.0 |
| tree | oxiscript-wasmi | 103 | 2.97 | 97.6 | 2.35 / 1.99 |
| tree | oxiscript-wasmtime | 78.4 | 66.5 | 9.47 | 2.35 / 1.99 |
| tree | oxiscript-w2c2 | 7.85 | 0.017 | 6.50 | 2714 |
| tree | oxiscript-w2c2-unchecked | 7.08 | 0.016 | 5.71 | 1863 |
| tree | rust-native | 6.20 | 0.000 | 4.67 | - |
| tree | c-gcc | 3.84 | - | 2.98 | 116 |
| matmul | oxiscript-wasmi | 62.9 | 3.01 | 58.1 | 2.29 / 1.96 |
| matmul | oxiscript-wasmtime | 73.8 | 67.1 | 4.48 | 2.29 / 1.96 |
| matmul | oxiscript-w2c2 | 3.27 | 0.017 | 2.05 | 2845 |
| matmul | oxiscript-w2c2-unchecked | 2.87 | 0.017 | 1.64 | 1960 |
| matmul | rust-native | 2.33 | 0.000 | 0.829 | - |
| matmul | c-gcc | 1.44 | - | 0.633 | 83.0 |

## Memory and size

`peak RSS` = `VmHWM` of the child process (median of invocations; includes the engine itself, so compare Wasm engines with each other and read the others as ceilings). `pages` = Wasm linear memory in 64 KiB pages after one call (stub runtime: bump allocation, no reuse). `artifact` = `.wasm` file, C executable (unstripped) or JS source.

| workload | engine | peak RSS MiB | Wasm pages | artifact |
|---|---|---:|---:|---|
| awfy_mandelbrot | oxiscript-wasmi | 6.84 | 2 | wasm 73.5 KiB |
| awfy_mandelbrot | oxiscript-wasmtime | 19.2 | 2 | wasm 73.5 KiB |
| awfy_mandelbrot | oxiscript-w2c2 | 2.57 | 2 | executable 4764.2 KiB |
| awfy_mandelbrot | oxiscript-w2c2-unchecked | 2.56 | 2 | executable 4714.8 KiB |
| awfy_mandelbrot | rust-native | 3.98 | - |  - |
| awfy_mandelbrot | c-gcc | 14.0 | - | executable 16.0 KiB |
| awfy_sieve | oxiscript-wasmi | 7.00 | 3 | wasm 73.2 KiB |
| awfy_sieve | oxiscript-wasmtime | 19.5 | 3 | wasm 73.2 KiB |
| awfy_sieve | oxiscript-w2c2 | 2.68 | 3 | executable 4764.2 KiB |
| awfy_sieve | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4714.8 KiB |
| awfy_sieve | rust-native | 4.00 | - |  - |
| awfy_sieve | c-gcc | 14.0 | - | executable 16.1 KiB |
| sort | oxiscript-wasmi | 7.85 | 15 | wasm 74.3 KiB |
| sort | oxiscript-wasmtime | 19.9 | 15 | wasm 74.3 KiB |
| sort | oxiscript-w2c2 | 3.43 | 15 | executable 4764.3 KiB |
| sort | oxiscript-w2c2-unchecked | 3.36 | 15 | executable 4714.8 KiB |
| sort | rust-native | 4.13 | - |  - |
| sort | c-gcc | 14.0 | - | executable 16.1 KiB |
| map_set | oxiscript-wasmi | 8.52 | 25 | wasm 82.0 KiB |
| map_set | oxiscript-wasmtime | 20.7 | 25 | wasm 82.0 KiB |
| map_set | oxiscript-w2c2 | 4.04 | 25 | executable 4776.9 KiB |
| map_set | oxiscript-w2c2-unchecked | 4.01 | 25 | executable 4723.4 KiB |
| map_set | rust-native | 4.39 | - |  - |
| string_template | oxiscript-wasmi | 7.01 | 3 | wasm 74.5 KiB |
| string_template | oxiscript-wasmtime | 19.2 | 3 | wasm 74.5 KiB |
| string_template | oxiscript-w2c2 | 2.67 | 3 | executable 4764.3 KiB |
| string_template | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4714.9 KiB |
| string_template | rust-native | 4.06 | - |  - |
| string_template | c-gcc | 14.0 | - | executable 16.2 KiB |
| json_tokenize | oxiscript-wasmi | 8.32 | 23 | wasm 75.2 KiB |
| json_tokenize | oxiscript-wasmtime | 20.3 | 23 | wasm 75.2 KiB |
| json_tokenize | oxiscript-w2c2 | 3.92 | 23 | executable 4764.3 KiB |
| json_tokenize | oxiscript-w2c2-unchecked | 3.88 | 23 | executable 4714.9 KiB |
| json_tokenize | rust-native | 4.38 | - |  - |
| json_tokenize | c-gcc | 14.0 | - | executable 16.1 KiB |
| tree | oxiscript-wasmi | 9.58 | 43 | wasm 73.2 KiB |
| tree | oxiscript-wasmtime | 21.7 | 43 | wasm 73.2 KiB |
| tree | oxiscript-w2c2 | 5.17 | 43 | executable 4764.3 KiB |
| tree | oxiscript-w2c2-unchecked | 5.13 | 43 | executable 4714.9 KiB |
| tree | rust-native | 4.24 | - |  - |
| tree | c-gcc | 14.0 | - | executable 20.1 KiB |
| matmul | oxiscript-wasmi | 7.66 | 13 | wasm 73.9 KiB |
| matmul | oxiscript-wasmtime | 19.9 | 13 | wasm 73.9 KiB |
| matmul | oxiscript-w2c2 | 3.30 | 13 | executable 4764.2 KiB |
| matmul | oxiscript-w2c2-unchecked | 3.26 | 13 | executable 4718.8 KiB |
| matmul | rust-native | 4.14 | - |  - |
| matmul | c-gcc | 14.0 | - | executable 16.1 KiB |

## Not measured yet (TODO, nothing here is faked)

- `oxiscript-w2c2*` rows (slice 1 of 8.2b): wall time only, no fuel (no engine metering; budget checks are slice 2, R3-166); `oxiscript-w2c2` is built with `W2C2_RUNTIME_CHECKS=1` (memory/table/call checks, trap parity with wasmi), `-unchecked` without them (not safe for untrusted code); both `cc -O2 -ffp-contract=off`; Wasmtime AOT, wasm-opt, Raspberry Pi and micro targets are still open.
- wasmi executed-op count (diagnostic mode of R11) and the `Linked` runtime mode: after 8.M-link merges, re-run and compare `runtime_mode`.
- Warm-up changepoint classification (Barrett et al.): only a first-third versus last-third drift check is done.
- R15 release sample sizes (10 invocations), controlled DVFS, isolated core, live-object count after cycle collection, PSS.
- Rust, Go, AssemblyScript, Python and Lua twins beyond the Rust baseline; browser and boards; the `peak` track.
- Per-language verification by a second reviewer (section 4.3 of the methodology); the twins here are written by one author.

See `docs/bench/oxiperf.md` for what each column means and for the claims policy (no website claims from a harness run).
