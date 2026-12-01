# OxiPerf report: opt1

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
| Load average at start / end | 1.12 / 1.27 |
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
| awfy_mandelbrot (awfy, base, 500) | oxiscript-wasmi | 378 | 375 to 382 | 437 | 10.23x [10.15, 10.34] | slower | 1788286380 | slowdown+speedup+steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-wasmtime | 37.6 | 37.5 to 37.7 | 37.8 | 1.02x [1.02, 1.02] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-w2c2 | 36.7 | 36.7 to 36.8 | 36.9 | 0.99x [0.99, 0.99] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-w2c2-unchecked | 36.7 | 36.7 to 36.7 | 36.8 | 0.99x [0.99, 0.99] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | rust-native | 37.0 | 37.0 to 37.0 | 37.1 | baseline | - | - | steady |
| awfy_mandelbrot (awfy, base, 500) | c-gcc | 36.7 | 36.7 to 36.7 | 36.8 | 0.99x [0.99, 0.99] | parity / within noise | - | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-wasmi | 267 | 266 to 269 | 279 | 98.96x [98.50, 99.58] | slower | 621834136 | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-wasmtime | 14.3 | 14.2 to 14.7 | 15.0 | 5.30x [5.26, 5.45] | slower | - | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-w2c2 | 9.66 | 9.65 to 9.67 | 9.80 | 3.58x [3.58, 3.58] | slower | - | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-w2c2-unchecked | 7.80 | 7.79 to 7.82 | 8.08 | 2.89x [2.89, 2.90] | slower | - | steady |
| awfy_sieve (awfy, base, 500) | rust-native | 2.70 | 2.70 to 2.70 | 2.72 | baseline | - | - | steady |
| awfy_sieve (awfy, base, 500) | c-gcc | 2.72 | 2.72 to 2.72 | 2.76 | 1.01x [1.01, 1.01] | parity / within noise | - | steady |
| sort (own, base, 60000) | oxiscript-wasmi | 100 | 100 to 101 | 105 | 21.89x [21.84, 21.96] | slower | 206201743 | slowdown+steady |
| sort (own, base, 60000) | oxiscript-wasmtime | 7.06 | 7.05 to 7.07 | 7.27 | 1.54x [1.54, 1.54] | slower | - | steady |
| sort (own, base, 60000) | oxiscript-w2c2 | 6.65 | 6.65 to 6.65 | 6.73 | 1.45x [1.45, 1.45] | slower | - | steady |
| sort (own, base, 60000) | oxiscript-w2c2-unchecked | 5.90 | 5.89 to 5.90 | 5.96 | 1.29x [1.29, 1.29] | slower | - | steady |
| sort (own, base, 60000) | rust-native | 4.58 | 4.58 to 4.58 | 4.61 | baseline | - | - | steady |
| sort (own, base, 60000) | c-gcc | 4.29 | 4.29 to 4.29 | 4.32 | 0.94x [0.94, 0.94] | parity / within noise | - | steady |
| map_set (own, stdlib, 20000) | oxiscript-wasmi | 36.1 | 36.0 to 36.1 | 36.6 | 19.76x [19.72, 19.81] | slower | 75398762 | steady |
| map_set (own, stdlib, 20000) | oxiscript-wasmtime | 3.99 | 3.99 to 4.00 | 4.33 | 2.19x [2.18, 2.19] | slower | - | speedup+steady |
| map_set (own, stdlib, 20000) | oxiscript-w2c2 | 3.15 | 3.14 to 3.15 | 3.19 | 1.72x [1.72, 1.73] | slower | - | steady |
| map_set (own, stdlib, 20000) | oxiscript-w2c2-unchecked | 2.42 | 2.42 to 2.43 | 2.46 | 1.33x [1.33, 1.33] | slower | - | steady |
| map_set (own, stdlib, 20000) | rust-native | 1.82 | 1.82 to 1.83 | 1.84 | baseline | - | - | steady |
| string_template (own, base, 12000) | oxiscript-wasmi | 70.5 | 70.4 to 70.6 | 72.6 | 41.16x [41.07, 41.25] | slower | 163996195 | steady |
| string_template (own, base, 12000) | oxiscript-wasmtime | 6.03 | 6.01 to 6.08 | 7.00 | 3.52x [3.51, 3.55] | slower | - | speedup+steady |
| string_template (own, base, 12000) | oxiscript-w2c2 | 5.51 | 5.50 to 5.53 | 5.72 | 3.22x [3.21, 3.23] | slower | - | steady |
| string_template (own, base, 12000) | oxiscript-w2c2-unchecked | 4.21 | 4.18 to 4.27 | 4.81 | 2.46x [2.44, 2.50] | slower | - | steady |
| string_template (own, base, 12000) | rust-native | 1.71 | 1.71 to 1.71 | 1.77 | baseline | - | - | steady |
| string_template (own, base, 12000) | c-gcc | 1.47 | 1.46 to 1.47 | 1.49 | 0.86x [0.85, 0.86] | faster | - | steady |
| json_tokenize (own, base, 6000) | oxiscript-wasmi | 53.7 | 53.5 to 53.9 | 55.0 | 94.31x [93.85, 94.66] | slower | 116624874 | steady |
| json_tokenize (own, base, 6000) | oxiscript-wasmtime | 3.82 | 3.79 to 3.84 | 4.00 | 6.70x [6.65, 6.75] | slower | - | speedup+steady |
| json_tokenize (own, base, 6000) | oxiscript-w2c2 | 4.01 | 3.97 to 4.04 | 4.12 | 7.03x [6.97, 7.10] | slower | - | steady |
| json_tokenize (own, base, 6000) | oxiscript-w2c2-unchecked | 2.45 | 2.43 to 2.56 | 2.66 | 4.29x [4.27, 4.49] | slower | - | steady |
| json_tokenize (own, base, 6000) | rust-native | 0.570 | 0.568 to 0.571 | 0.577 | baseline | - | - | steady |
| json_tokenize (own, base, 6000) | c-gcc | 0.598 | 0.597 to 0.599 | 0.606 | 1.05x [1.05, 1.05] | parity / within noise | - | steady |
| tree (own, base, 13) | oxiscript-wasmi | 91.3 | 91.0 to 91.4 | 92.6 | 20.17x [20.09, 20.20] | slower | 146486074 | steady |
| tree (own, base, 13) | oxiscript-wasmtime | 6.99 | 6.96 to 7.07 | 7.27 | 1.54x [1.54, 1.56] | slower | - | steady |
| tree (own, base, 13) | oxiscript-w2c2 | 5.33 | 5.32 to 5.34 | 5.47 | 1.18x [1.17, 1.18] | slower | - | steady |
| tree (own, base, 13) | oxiscript-w2c2-unchecked | 4.61 | 4.60 to 4.62 | 4.72 | 1.02x [1.01, 1.02] | parity / within noise | - | steady |
| tree (own, base, 13) | rust-native | 4.53 | 4.52 to 4.54 | 4.59 | baseline | - | - | speedup+steady |
| tree (own, base, 13) | c-gcc | 2.74 | 2.73 to 2.75 | 2.80 | 0.61x [0.60, 0.61] | faster | - | steady |
| matmul (own, base, 100) | oxiscript-wasmi | 58.2 | 58.1 to 58.5 | 61.4 | 75.31x [75.19, 75.73] | slower | 156187016 | slowdown+speedup+steady |
| matmul (own, base, 100) | oxiscript-wasmtime | 3.56 | 3.55 to 3.56 | 3.74 | 4.60x [4.59, 4.61] | slower | - | speedup+steady |
| matmul (own, base, 100) | oxiscript-w2c2 | 1.67 | 1.67 to 1.68 | 1.69 | 2.17x [2.16, 2.17] | slower | - | steady |
| matmul (own, base, 100) | oxiscript-w2c2-unchecked | 1.33 | 1.33 to 1.33 | 1.34 | 1.72x [1.72, 1.72] | slower | - | steady |
| matmul (own, base, 100) | rust-native | 0.773 | 0.772 to 0.774 | 0.800 | baseline | - | - | slowdown+steady |
| matmul (own, base, 100) | c-gcc | 0.569 | 0.569 to 0.570 | 0.574 | 0.74x [0.74, 0.74] | faster | - | steady |

Geometric mean of the ratio to `rust-native` **per origin group** (`awfy` is the only candidate for a headline, `own` is a separate labelled number; both only mean something next to the table above; min and max are the extremes):

| origin | engine | benchmarks | geomean | min | max |
|---|---|---:|---:|---:|---:|
| awfy | c-gcc | 2 | 0.999x | 0.992x | 1.01x |
| awfy | oxiscript-w2c2 | 2 | 1.89x | 0.994x | 3.58x |
| awfy | oxiscript-w2c2-unchecked | 2 | 1.69x | 0.993x | 2.89x |
| awfy | oxiscript-wasmi | 2 | 31.8x | 10.2x | 99.0x |
| awfy | oxiscript-wasmtime | 2 | 2.32x | 1.02x | 5.30x |
| own | c-gcc | 5 | 0.822x | 0.605x | 1.05x |
| own | oxiscript-w2c2 | 6 | 2.29x | 1.18x | 7.03x |
| own | oxiscript-w2c2-unchecked | 6 | 1.78x | 1.02x | 4.29x |
| own | oxiscript-wasmi | 6 | 37.0x | 19.8x | 94.3x |
| own | oxiscript-wasmtime | 6 | 2.88x | 1.54x | 6.70x |

## Startup and compile latency

`cold process` = spawn to exit of a child that only runs the workload once (process start, engine start, load, first call). `load` = module load, validation/translation or compile, and instantiation of the first instance (Wasm engines). `first call` = the cold first execution. `compile` = source to artifact (OxiScript: in-process check, lowering, codegen and validation, median of 6 after a first call; C: gcc best of 3 with link; JS and the Rust baseline have no ahead-of-time step here).

| workload | engine | cold process ms | load ms | first call ms | compile ms (first / median) |
|---|---|---:|---:|---:|---|
| awfy_mandelbrot | oxiscript-wasmi | 375 | 2.99 | 370 | 4.78 / 2.13 |
| awfy_mandelbrot | oxiscript-wasmtime | 107 | 66.5 | 38.2 | 4.78 / 2.13 |
| awfy_mandelbrot | oxiscript-w2c2 | 38.3 | 0.018 | 37.0 | 2927 |
| awfy_mandelbrot | oxiscript-w2c2-unchecked | 38.2 | 0.017 | 36.9 | 2067 |
| awfy_mandelbrot | rust-native | 38.8 | 0.000 | 37.2 | - |
| awfy_mandelbrot | c-gcc | 37.9 | - | 36.9 | 66.3 |
| awfy_sieve | oxiscript-wasmi | 273 | 2.97 | 268 | 2.34 / 1.97 |
| awfy_sieve | oxiscript-wasmtime | 85.6 | 66.4 | 16.2 | 2.34 / 1.97 |
| awfy_sieve | oxiscript-w2c2 | 11.1 | 0.017 | 9.82 | 3032 |
| awfy_sieve | oxiscript-w2c2-unchecked | 9.20 | 0.017 | 7.96 | 2122 |
| awfy_sieve | rust-native | 4.25 | 0.000 | 2.74 | - |
| awfy_sieve | c-gcc | 3.61 | - | 2.77 | 66.4 |
| sort | oxiscript-wasmi | 108 | 3.01 | 103 | 2.69 / 2.31 |
| sort | oxiscript-wasmtime | 77.4 | 67.0 | 8.06 | 2.69 / 2.31 |
| sort | oxiscript-w2c2 | 8.39 | 0.018 | 7.09 | 3065 |
| sort | oxiscript-w2c2-unchecked | 7.61 | 0.017 | 6.32 | 2073 |
| sort | rust-native | 6.25 | 0.000 | 4.72 | - |
| sort | c-gcc | 5.29 | - | 4.45 | 77.8 |
| map_set | oxiscript-wasmi | 41.6 | 3.29 | 36.4 | 7.91 / 6.64 |
| map_set | oxiscript-wasmtime | 81.4 | 73.7 | 5.11 | 7.91 / 6.64 |
| map_set | oxiscript-w2c2 | 5.21 | 0.017 | 3.90 | 3011 |
| map_set | oxiscript-w2c2-unchecked | 4.39 | 0.017 | 3.07 | 2043 |
| map_set | rust-native | 3.54 | 0.000 | 2.01 | - |
| string_template | oxiscript-wasmi | 75.3 | 3.01 | 70.4 | 2.60 / 2.23 |
| string_template | oxiscript-wasmtime | 77.2 | 67.7 | 7.27 | 2.60 / 2.23 |
| string_template | oxiscript-w2c2 | 6.89 | 0.017 | 5.64 | 2695 |
| string_template | oxiscript-w2c2-unchecked | 5.57 | 0.017 | 4.34 | 1857 |
| string_template | rust-native | 3.24 | 0.000 | 1.73 | - |
| string_template | c-gcc | 2.31 | - | 1.46 | 66.0 |
| json_tokenize | oxiscript-wasmi | 59.4 | 3.03 | 54.4 | 3.02 / 2.62 |
| json_tokenize | oxiscript-wasmtime | 74.9 | 67.7 | 4.88 | 3.02 / 2.62 |
| json_tokenize | oxiscript-w2c2 | 5.91 | 0.017 | 4.62 | 2670 |
| json_tokenize | oxiscript-w2c2-unchecked | 4.35 | 0.017 | 3.05 | 1849 |
| json_tokenize | rust-native | 2.24 | 0.000 | 0.749 | - |
| json_tokenize | c-gcc | 1.68 | - | 0.833 | 89.3 |
| tree | oxiscript-wasmi | 95.7 | 2.96 | 90.6 | 2.48 / 2.08 |
| tree | oxiscript-wasmtime | 77.4 | 66.5 | 8.30 | 2.48 / 2.08 |
| tree | oxiscript-w2c2 | 7.83 | 0.017 | 6.45 | 2658 |
| tree | oxiscript-w2c2-unchecked | 7.15 | 0.017 | 5.73 | 1825 |
| tree | rust-native | 6.21 | 0.000 | 4.68 | - |
| tree | c-gcc | 3.85 | - | 2.99 | 114 |
| matmul | oxiscript-wasmi | 63.8 | 3.00 | 59.0 | 2.46 / 2.08 |
| matmul | oxiscript-wasmtime | 74.0 | 67.0 | 4.46 | 2.46 / 2.08 |
| matmul | oxiscript-w2c2 | 3.29 | 0.016 | 2.03 | 2711 |
| matmul | oxiscript-w2c2-unchecked | 2.87 | 0.017 | 1.64 | 1875 |
| matmul | rust-native | 2.33 | 0.000 | 0.830 | - |
| matmul | c-gcc | 1.47 | - | 0.634 | 81.8 |

## Memory and size

`peak RSS` = `VmHWM` of the child process (median of invocations; includes the engine itself, so compare Wasm engines with each other and read the others as ceilings). `pages` = Wasm linear memory in 64 KiB pages after one call (stub runtime: bump allocation, no reuse). `artifact` = `.wasm` file, C executable (unstripped) or JS source.

| workload | engine | peak RSS MiB | Wasm pages | artifact |
|---|---|---:|---:|---|
| awfy_mandelbrot | oxiscript-wasmi | 6.81 | 2 | wasm 73.4 KiB |
| awfy_mandelbrot | oxiscript-wasmtime | 19.2 | 2 | wasm 73.4 KiB |
| awfy_mandelbrot | oxiscript-w2c2 | 2.57 | 2 | executable 4764.2 KiB |
| awfy_mandelbrot | oxiscript-w2c2-unchecked | 2.55 | 2 | executable 4714.8 KiB |
| awfy_mandelbrot | rust-native | 4.03 | - |  - |
| awfy_mandelbrot | c-gcc | 13.8 | - | executable 16.0 KiB |
| awfy_sieve | oxiscript-wasmi | 7.00 | 3 | wasm 73.1 KiB |
| awfy_sieve | oxiscript-wasmtime | 19.3 | 3 | wasm 73.1 KiB |
| awfy_sieve | oxiscript-w2c2 | 2.67 | 3 | executable 4764.2 KiB |
| awfy_sieve | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4714.8 KiB |
| awfy_sieve | rust-native | 3.99 | - |  - |
| awfy_sieve | c-gcc | 13.8 | - | executable 16.1 KiB |
| sort | oxiscript-wasmi | 7.90 | 15 | wasm 74.0 KiB |
| sort | oxiscript-wasmtime | 20.1 | 15 | wasm 74.0 KiB |
| sort | oxiscript-w2c2 | 3.44 | 15 | executable 4764.3 KiB |
| sort | oxiscript-w2c2-unchecked | 3.38 | 15 | executable 4714.8 KiB |
| sort | rust-native | 4.15 | - |  - |
| sort | c-gcc | 13.8 | - | executable 16.1 KiB |
| map_set | oxiscript-wasmi | 8.42 | 25 | wasm 80.2 KiB |
| map_set | oxiscript-wasmtime | 20.7 | 25 | wasm 80.2 KiB |
| map_set | oxiscript-w2c2 | 4.07 | 25 | executable 4776.9 KiB |
| map_set | oxiscript-w2c2-unchecked | 3.99 | 25 | executable 4723.4 KiB |
| map_set | rust-native | 4.38 | - |  - |
| string_template | oxiscript-wasmi | 7.00 | 3 | wasm 74.3 KiB |
| string_template | oxiscript-wasmtime | 19.4 | 3 | wasm 74.3 KiB |
| string_template | oxiscript-w2c2 | 2.67 | 3 | executable 4764.3 KiB |
| string_template | oxiscript-w2c2-unchecked | 2.63 | 3 | executable 4714.9 KiB |
| string_template | rust-native | 4.05 | - |  - |
| string_template | c-gcc | 13.8 | - | executable 16.2 KiB |
| json_tokenize | oxiscript-wasmi | 8.36 | 23 | wasm 74.7 KiB |
| json_tokenize | oxiscript-wasmtime | 20.3 | 23 | wasm 74.7 KiB |
| json_tokenize | oxiscript-w2c2 | 3.92 | 23 | executable 4764.3 KiB |
| json_tokenize | oxiscript-w2c2-unchecked | 3.88 | 23 | executable 4714.9 KiB |
| json_tokenize | rust-native | 4.36 | - |  - |
| json_tokenize | c-gcc | 13.8 | - | executable 16.1 KiB |
| tree | oxiscript-wasmi | 9.58 | 43 | wasm 73.1 KiB |
| tree | oxiscript-wasmtime | 21.7 | 43 | wasm 73.1 KiB |
| tree | oxiscript-w2c2 | 5.17 | 43 | executable 4764.3 KiB |
| tree | oxiscript-w2c2-unchecked | 5.12 | 43 | executable 4714.9 KiB |
| tree | rust-native | 4.26 | - |  - |
| tree | c-gcc | 13.8 | - | executable 20.1 KiB |
| matmul | oxiscript-wasmi | 7.69 | 13 | wasm 73.7 KiB |
| matmul | oxiscript-wasmtime | 20.0 | 13 | wasm 73.7 KiB |
| matmul | oxiscript-w2c2 | 3.31 | 13 | executable 4764.2 KiB |
| matmul | oxiscript-w2c2-unchecked | 3.26 | 13 | executable 4718.8 KiB |
| matmul | rust-native | 4.10 | - |  - |
| matmul | c-gcc | 13.8 | - | executable 16.1 KiB |

## Not measured yet (TODO, nothing here is faked)

- `oxiscript-w2c2*` rows (slice 1 of 8.2b): wall time only, no fuel (no engine metering; budget checks are slice 2, R3-166); `oxiscript-w2c2` is built with `W2C2_RUNTIME_CHECKS=1` (memory/table/call checks, trap parity with wasmi), `-unchecked` without them (not safe for untrusted code); both `cc -O2 -ffp-contract=off`; Wasmtime AOT, wasm-opt, Raspberry Pi and micro targets are still open.
- wasmi executed-op count (diagnostic mode of R11) and the `Linked` runtime mode: after 8.M-link merges, re-run and compare `runtime_mode`.
- Warm-up changepoint classification (Barrett et al.): only a first-third versus last-third drift check is done.
- R15 release sample sizes (10 invocations), controlled DVFS, isolated core, live-object count after cycle collection, PSS.
- Rust, Go, AssemblyScript, Python and Lua twins beyond the Rust baseline; browser and boards; the `peak` track.
- Per-language verification by a second reviewer (section 4.3 of the methodology); the twins here are written by one author.

See `docs/bench/oxiperf.md` for what each column means and for the claims policy (no website claims from a harness run).
