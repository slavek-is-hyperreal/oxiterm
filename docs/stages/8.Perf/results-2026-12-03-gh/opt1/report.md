# OxiPerf report: opt1

**Suite: 8.Bench part 2 (cross-language suite), v0 subset: unfrozen dev report, gated on owner approval Q-OP-1.**

**Not publishable.** dev tier: fewer invocations than R15 (10), no controlled DVFS, no isolated core; harness output, not a frozen report Tier `ci`; harness version 0.0.5.

**OxiScript runtime mode measured: `linked`** (`linked` = the real runtime `oxiscript-rc`: reference counting, freed memory is reused; reports up to 2026-12-01 said `stub` here by mistake: once 8.M-link merged, the default lowering already linked the real runtime).

Checksums: **all executors agree on every workload**.

## Machine

| | |
|---|---|
| CPU | AMD EPYC 7763 64-Core Processor |
| Logical CPUs / RAM | 4 / 15983 MiB |
| OS | Linux version 7.0.0-1020-azure |
| Governor / turbo disabled | null / null |
| Pinned core | null |
| Uncontrolled DVFS | true |
| Load average at start / end | 1.17 / 1.15 |
| Git commit | aa03c3b9d2a7574be7cfb3a560a79b4e5f0e66aa" (dirty: false) |
| Plan | fixed: 30 invocations x 10 iterations per cell; 2 warm-up calls, at least 10.0 ms per timed iteration; per-cell counts in manifest.json |

## Workloads

| id | origin | what | track | n | n means |
|---|---|---|---|---:|---|
| awfy_mandelbrot | awfy | AWFY Mandelbrot | base | 500 | image size (upstream verifies 500 -> 191) |
| awfy_sieve | awfy | AWFY Sieve | base | 500 | sieves of 5000 (669 primes each) |
| awfy_bounce | awfy | AWFY Bounce | base | 150 | benchmark() runs (100 balls, 50 steps; upstream verifies 1331 bounces each) |
| awfy_list | awfy | AWFY List | base | 15 | benchmark() runs (upstream verifies a list of length 10) |
| awfy_nbody | awfy | AWFY NBody | base | 250000 | advance steps (upstream verifies the energy for 1 and 250000 only; checksum 1 = verified) |
| awfy_permute | awfy | AWFY Permute | base | 150 | benchmark() runs (upstream verifies 8660 calls each) |
| awfy_queens | awfy | AWFY Queens | base | 150 | benchmark() runs (ten 8-queens solves each, verified true) |
| awfy_storage | awfy | AWFY Storage | base | 13 | benchmark() runs (tree of 5461 arrays; upstream verifies the count) |
| awfy_towers | awfy | AWFY Towers | base | 20 | benchmark() runs (13 disks, upstream verifies 8191 moves) |
| awfy_richards | awfy | AWFY Richards | base | 1 | benchmark() runs (OS scheduler simulation, verified upstream-side) |
| awfy_deltablue | awfy | AWFY DeltaBlue | base | 2000 | chain/projection test size (upstream innerBenchmarkLoop) |
| awfy_havlak | awfy | AWFY Havlak | base | 1 | inner iterations (loop recognition) |
| awfy_json | awfy | AWFY Json | base | 10 | benchmark() runs (parse a fixed document, verified) |
| awfy_cd | awfy | AWFY CD | base | 10 | aircraft (collision detection frames) |
| sort | own | merge sort | base | 60000 | i32 keys |
| map_set | own | Map/Set churn | stdlib | 20000 | inserts, lookups, removals each |
| string_template | own | string template | base | 12000 | rows |
| json_tokenize | own | JSON tokenizer | base | 6000 | records (about 80 bytes each) |
| tree | own | tree alloc/walk | base | 13 | tree depth (8 trees) |
| matmul | own | matmul f64 | base | 100 | matrix dimension |

`origin awfy` = Are We Fast Yet: the JavaScript twin is the **upstream file, vendored verbatim at a pinned commit** (`upstream/PIN`; Richards and DeltaBlue are fetched at run time from the same pinned commit instead, their licence is not verified); the Rust, C and OxiScript twins are our ports of the same algorithm because no upstream port exists (so they are not independent of the OxiScript author). `origin own` = our own workload, every twin written here, **reported separately and never a headline**. `base` = identical algorithm in every language (sources in `bench/oxiperf/suites/<id>/`); `stdlib` = each language's built-in hash map/set (the C row is absent: C has none). Every executor returns a u32 checksum and all must agree.
## Tools

| Tool | Version | Flags |
|---|---|---|
| gcc | gcc (Ubuntu 15.2.0-16ubuntu1) 15.2.0 | -O2 -ffp-contract=off -DNDEBUG |
| node | v24.22.3 |  |
| oxiscript | 0.0.5 |  |
| rustc | rustc 1.100.0 (0ef1bc386 2026-11-09) | cargo release profile: opt-level=3, codegen-units=16, no LTO, panic=unwind |
| w2c2 | available | cc -O2 -ffp-contract=off -fno-strict-aliasing, -DW2C2_RUNTIME_CHECKS=1 for oxiscript-w2c2 (not for -unchecked); w2c2 -f 150 |
| wasmi | 2.0.3 |  |
| wasmtime | 51.0.0 | Engine::default() (Cranelift, opt_level speed), module compiled once per process |

## Wall time (warm, steady state)

Median over all measured iterations of all invocations, 95% hierarchical bootstrap interval of the median (10000 resamples), p95, and the ratio to `rust-native` with its interval. `verdict` follows R18: a difference counts only if the interval excludes 1.0 and the point estimate is at least 10% away. `n` is the problem size. Fuel is wasmi's deterministic metering and is **not** comparable across engines.

| workload (origin, track, n) | engine | median ms | 95% CI ms | p95 ms | vs rust-native | verdict | fuel | warm-up drift |
|---|---|---:|---|---:|---|---|---:|---|
| awfy_mandelbrot (awfy, base, 500) | oxiscript-wasmi | 659 | 651 to 664 | 699 | 15.34x [15.14, 15.44] | slower | 1788286380 | slowdown+speedup+steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-wasmi-nofuel | 591 | 588 to 595 | 632 | 13.75x [13.67, 13.84] | slower | - | slowdown+speedup+steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-wasmtime | 44.1 | 43.9 to 44.2 | 44.4 | 1.03x [1.02, 1.03] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-w2c2 | 43.0 | 43.0 to 43.0 | 43.1 | 1.00x [1.00, 1.00] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-w2c2-unchecked | 43.0 | 43.0 to 43.0 | 43.1 | 1.00x [1.00, 1.00] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | rust-native | 43.0 | 43.0 to 43.0 | 43.2 | baseline | - | - | steady |
| awfy_mandelbrot (awfy, base, 500) | c-gcc | 43.0 | 43.0 to 43.0 | 43.1 | 1.00x [1.00, 1.00] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | js-node | 42.9 | 42.9 to 42.9 | 43.1 | 1.00x [1.00, 1.00] | parity / within noise | - | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-wasmi | 314 | 312 to 316 | 330 | 91.34x [90.70, 92.11] | slower | 621834136 | slowdown+speedup+steady |
| awfy_sieve (awfy, base, 500) | oxiscript-wasmi-nofuel | 277 | 274 to 279 | 296 | 80.53x [79.71, 81.13] | slower | - | slowdown+speedup+steady |
| awfy_sieve (awfy, base, 500) | oxiscript-wasmtime | 19.0 | 18.5 to 19.0 | 19.3 | 5.53x [5.38, 5.54] | slower | - | speedup+steady |
| awfy_sieve (awfy, base, 500) | oxiscript-w2c2 | 12.4 | 12.4 to 12.4 | 12.6 | 3.60x [3.60, 3.61] | slower | - | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-w2c2-unchecked | 10.9 | 10.8 to 10.9 | 11.1 | 3.16x [3.15, 3.17] | slower | - | steady |
| awfy_sieve (awfy, base, 500) | rust-native | 3.43 | 3.43 to 3.44 | 3.49 | baseline | - | - | steady |
| awfy_sieve (awfy, base, 500) | c-gcc | 3.27 | 3.26 to 3.27 | 3.40 | 0.95x [0.95, 0.95] | parity / within noise | - | steady |
| awfy_sieve (awfy, base, 500) | js-node | 13.4 | 13.4 to 13.5 | 15.2 | 3.91x [3.90, 3.92] | slower | - | speedup+steady |
| awfy_bounce (awfy, base, 150) | oxiscript-wasmi | 144 | 143 to 145 | 150 | - | - | 205772402 | steady |
| awfy_bounce (awfy, base, 150) | oxiscript-wasmi-nofuel | 139 | 138 to 139 | 142 | - | - | - | steady |
| awfy_bounce (awfy, base, 150) | oxiscript-wasmtime | 12.6 | 12.5 to 12.7 | 13.4 | - | - | - | slowdown+speedup+steady |
| awfy_bounce (awfy, base, 150) | oxiscript-w2c2 | 10.00 | 9.95 to 10.1 | 10.5 | - | - | - | steady |
| awfy_bounce (awfy, base, 150) | oxiscript-w2c2-unchecked | 8.19 | 8.02 to 8.23 | 8.58 | - | - | - | steady |
| awfy_bounce (awfy, base, 150) | js-node | 3.35 | 3.34 to 3.36 | 3.45 | - | - | - | steady |
| awfy_list (awfy, base, 15) | oxiscript-wasmi | 182 | 181 to 182 | 187 | - | - | 243881041 | speedup+steady |
| awfy_list (awfy, base, 15) | oxiscript-wasmi-nofuel | 179 | 178 to 180 | 184 | - | - | - | steady |
| awfy_list (awfy, base, 15) | oxiscript-wasmtime | 18.3 | 18.1 to 18.4 | 19.3 | - | - | - | slowdown+speedup+steady |
| awfy_list (awfy, base, 15) | oxiscript-w2c2 | 12.5 | 12.4 to 12.5 | 12.8 | - | - | - | steady |
| awfy_list (awfy, base, 15) | oxiscript-w2c2-unchecked | 10.6 | 10.6 to 10.6 | 10.8 | - | - | - | speedup+steady |
| awfy_list (awfy, base, 15) | js-node | 0.526 | 0.521 to 0.528 | 0.562 | - | - | - | speedup+steady |
| awfy_nbody (awfy, base, 250000) | oxiscript-wasmi | 529 | 526 to 533 | 562 | - | - | 994776001 | slowdown+steady |
| awfy_nbody (awfy, base, 250000) | oxiscript-wasmi-nofuel | 515 | 509 to 517 | 563 | - | - | - | slowdown+speedup+steady |
| awfy_nbody (awfy, base, 250000) | oxiscript-wasmtime | 38.8 | 38.7 to 39.2 | 40.7 | - | - | - | slowdown+steady |
| awfy_nbody (awfy, base, 250000) | oxiscript-w2c2 | 42.4 | 42.3 to 42.5 | 47.6 | - | - | - | steady |
| awfy_nbody (awfy, base, 250000) | oxiscript-w2c2-unchecked | 28.6 | 28.6 to 28.6 | 31.1 | - | - | - | steady |
| awfy_nbody (awfy, base, 250000) | js-node | 25.3 | 25.3 to 25.4 | 26.2 | - | - | - | steady |
| awfy_permute (awfy, base, 150) | oxiscript-wasmi | 141 | 141 to 142 | 147 | - | - | 207996326 | steady |
| awfy_permute (awfy, base, 150) | oxiscript-wasmi-nofuel | 133 | 133 to 134 | 140 | - | - | - | steady |
| awfy_permute (awfy, base, 150) | oxiscript-wasmtime | 9.76 | 9.65 to 9.85 | 13.6 | - | - | - | slowdown+speedup+steady |
| awfy_permute (awfy, base, 150) | oxiscript-w2c2 | 8.37 | 8.35 to 8.46 | 10.2 | - | - | - | steady |
| awfy_permute (awfy, base, 150) | oxiscript-w2c2-unchecked | 7.11 | 7.09 to 7.13 | 7.76 | - | - | - | steady |
| awfy_permute (awfy, base, 150) | js-node | 7.80 | 7.77 to 7.81 | 8.17 | - | - | - | steady |
| awfy_queens (awfy, base, 150) | oxiscript-wasmi | 129 | 129 to 130 | 134 | - | - | 220778558 | steady |
| awfy_queens (awfy, base, 150) | oxiscript-wasmi-nofuel | 120 | 119 to 121 | 126 | - | - | - | speedup+steady |
| awfy_queens (awfy, base, 150) | oxiscript-wasmtime | 7.60 | 7.58 to 7.62 | 8.04 | - | - | - | speedup+steady |
| awfy_queens (awfy, base, 150) | oxiscript-w2c2 | 8.38 | 8.37 to 8.39 | 8.68 | - | - | - | steady |
| awfy_queens (awfy, base, 150) | oxiscript-w2c2-unchecked | 5.36 | 5.35 to 5.37 | 5.62 | - | - | - | steady |
| awfy_queens (awfy, base, 150) | js-node | 5.33 | 5.32 to 5.34 | 6.00 | - | - | - | steady |
| awfy_storage (awfy, base, 13) | oxiscript-wasmi | 187 | 187 to 188 | 190 | - | - | 264113914 | steady |
| awfy_storage (awfy, base, 13) | oxiscript-wasmi-nofuel | 178 | 178 to 179 | 182 | - | - | - | steady |
| awfy_storage (awfy, base, 13) | oxiscript-wasmtime | 15.5 | 15.4 to 16.0 | 16.3 | - | - | - | steady |
| awfy_storage (awfy, base, 13) | oxiscript-w2c2 | 14.7 | 14.7 to 14.8 | 15.5 | - | - | - | steady |
| awfy_storage (awfy, base, 13) | oxiscript-w2c2-unchecked | 10.9 | 10.9 to 10.9 | 11.2 | - | - | - | steady |
| awfy_storage (awfy, base, 13) | js-node | 1.03 | 1.01 to 1.05 | 1.77 | - | - | - | speedup |
| awfy_towers (awfy, base, 20) | oxiscript-wasmi | 167 | 166 to 167 | 178 | - | - | 223663506 | steady |
| awfy_towers (awfy, base, 20) | oxiscript-wasmi-nofuel | 160 | 158 to 162 | 164 | - | - | - | steady |
| awfy_towers (awfy, base, 20) | oxiscript-wasmtime | 17.4 | 17.1 to 17.4 | 17.8 | - | - | - | slowdown+steady |
| awfy_towers (awfy, base, 20) | oxiscript-w2c2 | 12.0 | 11.9 to 12.0 | 12.3 | - | - | - | steady |
| awfy_towers (awfy, base, 20) | oxiscript-w2c2-unchecked | 9.31 | 9.28 to 9.34 | 9.74 | - | - | - | slowdown+steady |
| awfy_towers (awfy, base, 20) | js-node | 1.79 | 1.78 to 1.79 | 1.84 | - | - | - | speedup+steady |
| awfy_richards (awfy, base, 1) | oxiscript-wasmi | 159 | 159 to 160 | 164 | - | - | 196796845 | steady |
| awfy_richards (awfy, base, 1) | oxiscript-wasmi-nofuel | 152 | 152 to 153 | 156 | - | - | - | steady |
| awfy_richards (awfy, base, 1) | oxiscript-wasmtime | 14.8 | 14.8 to 15.2 | 15.7 | - | - | - | slowdown+steady |
| awfy_richards (awfy, base, 1) | oxiscript-w2c2 | 10.8 | 10.8 to 10.9 | 11.5 | - | - | - | speedup+steady |
| awfy_richards (awfy, base, 1) | oxiscript-w2c2-unchecked | 8.76 | 8.74 to 8.78 | 9.24 | - | - | - | steady |
| awfy_richards (awfy, base, 1) | js-node | 1.31 | 1.30 to 1.31 | 1.55 | - | - | - | speedup+steady |
| awfy_deltablue (awfy, base, 2000) | oxiscript-wasmi | 281 | 280 to 281 | 286 | - | - | 311225137 | steady |
| awfy_deltablue (awfy, base, 2000) | oxiscript-wasmi-nofuel | 266 | 265 to 267 | 271 | - | - | - | steady |
| awfy_deltablue (awfy, base, 2000) | oxiscript-wasmtime | 20.6 | 20.4 to 20.8 | 21.2 | - | - | - | steady |
| awfy_deltablue (awfy, base, 2000) | oxiscript-w2c2 | 16.1 | 16.1 to 16.1 | 16.6 | - | - | - | steady |
| awfy_deltablue (awfy, base, 2000) | oxiscript-w2c2-unchecked | 12.4 | 12.3 to 12.4 | 12.6 | - | - | - | steady |
| awfy_deltablue (awfy, base, 2000) | js-node | 5.00 | 4.69 to 5.40 | 9.01 | - | - | - | slowdown+speedup+steady |
| awfy_json (awfy, base, 10) | oxiscript-wasmi | 280 | 280 to 281 | 288 | - | - | 313812592 | steady |
| awfy_json (awfy, base, 10) | oxiscript-wasmi-nofuel | 267 | 266 to 268 | 273 | - | - | - | steady |
| awfy_json (awfy, base, 10) | oxiscript-wasmtime | 19.4 | 18.9 to 19.4 | 19.8 | - | - | - | steady |
| awfy_json (awfy, base, 10) | oxiscript-w2c2 | 19.3 | 19.3 to 19.4 | 19.8 | - | - | - | steady |
| awfy_json (awfy, base, 10) | oxiscript-w2c2-unchecked | 14.4 | 14.4 to 14.5 | 14.7 | - | - | - | slowdown+steady |
| awfy_json (awfy, base, 10) | js-node | 6.38 | 6.34 to 6.46 | 7.47 | - | - | - | speedup+steady |
| awfy_cd (awfy, base, 10) | oxiscript-wasmi | 255 | 255 to 256 | 259 | - | - | 227725376 | steady |
| awfy_cd (awfy, base, 10) | oxiscript-wasmi-nofuel | 242 | 241 to 242 | 245 | - | - | - | steady |
| awfy_cd (awfy, base, 10) | oxiscript-wasmtime | 18.9 | 18.7 to 19.3 | 19.7 | - | - | - | speedup+steady |
| awfy_cd (awfy, base, 10) | oxiscript-w2c2 | 14.2 | 14.2 to 14.2 | 14.6 | - | - | - | steady |
| awfy_cd (awfy, base, 10) | oxiscript-w2c2-unchecked | 11.1 | 11.1 to 11.1 | 11.7 | - | - | - | speedup+steady |
| awfy_cd (awfy, base, 10) | js-node | 3.32 | 3.18 to 3.71 | 4.59 | - | - | - | speedup |
| sort (own, base, 60000) | oxiscript-wasmi | 124 | 124 to 125 | 129 | 25.46x [25.36, 25.65] | slower | 206201743 | slowdown+speedup+steady |
| sort (own, base, 60000) | oxiscript-wasmi-nofuel | 116 | 115 to 116 | 120 | 23.65x [23.46, 23.78] | slower | - | slowdown+speedup+steady |
| sort (own, base, 60000) | oxiscript-wasmtime | 8.24 | 8.22 to 8.30 | 8.50 | 1.69x [1.68, 1.70] | slower | - | steady |
| sort (own, base, 60000) | oxiscript-w2c2 | 8.04 | 8.03 to 8.04 | 8.09 | 1.65x [1.64, 1.65] | slower | - | steady |
| sort (own, base, 60000) | oxiscript-w2c2-unchecked | 7.12 | 7.11 to 7.13 | 7.19 | 1.46x [1.45, 1.46] | slower | - | steady |
| sort (own, base, 60000) | rust-native | 4.88 | 4.88 to 4.89 | 5.01 | baseline | - | - | steady |
| sort (own, base, 60000) | c-gcc | 4.99 | 4.98 to 4.99 | 5.04 | 1.02x [1.02, 1.02] | parity / within noise | - | steady |
| sort (own, base, 60000) | js-node | 9.08 | 9.07 to 9.09 | 9.31 | 1.86x [1.86, 1.86] | slower | - | slowdown+steady |
| map_set (own, stdlib, 20000) | oxiscript-wasmi | 41.4 | 41.3 to 41.4 | 42.2 | 19.26x [19.20, 19.31] | slower | 75398762 | steady |
| map_set (own, stdlib, 20000) | oxiscript-wasmi-nofuel | 39.0 | 38.9 to 39.1 | 40.0 | 18.16x [18.09, 18.22] | slower | - | steady |
| map_set (own, stdlib, 20000) | oxiscript-wasmtime | 4.89 | 4.87 to 4.92 | 5.28 | 2.28x [2.27, 2.29] | slower | - | slowdown+steady |
| map_set (own, stdlib, 20000) | oxiscript-w2c2 | 3.96 | 3.95 to 3.97 | 4.03 | 1.85x [1.84, 1.85] | slower | - | steady |
| map_set (own, stdlib, 20000) | oxiscript-w2c2-unchecked | 2.95 | 2.94 to 2.95 | 3.01 | 1.37x [1.37, 1.38] | slower | - | steady |
| map_set (own, stdlib, 20000) | rust-native | 2.15 | 2.15 to 2.15 | 2.17 | baseline | - | - | steady |
| map_set (own, stdlib, 20000) | js-node | 5.23 | 5.20 to 5.28 | 6.54 | 2.43x [2.42, 2.46] | slower | - | speedup |
| string_template (own, base, 12000) | oxiscript-wasmi | 84.5 | 83.7 to 85.0 | 89.4 | 39.87x [39.52, 40.15] | slower | 163996195 | slowdown+steady |
| string_template (own, base, 12000) | oxiscript-wasmi-nofuel | 77.4 | 77.1 to 77.8 | 80.9 | 36.52x [36.37, 36.68] | slower | - | slowdown+steady |
| string_template (own, base, 12000) | oxiscript-wasmtime | 7.52 | 7.49 to 7.66 | 8.04 | 3.55x [3.53, 3.62] | slower | - | speedup+steady |
| string_template (own, base, 12000) | oxiscript-w2c2 | 7.37 | 7.36 to 7.39 | 7.61 | 3.48x [3.47, 3.49] | slower | - | steady |
| string_template (own, base, 12000) | oxiscript-w2c2-unchecked | 5.34 | 5.32 to 5.38 | 6.12 | 2.52x [2.51, 2.54] | slower | - | steady |
| string_template (own, base, 12000) | rust-native | 2.12 | 2.12 to 2.12 | 2.14 | baseline | - | - | steady |
| string_template (own, base, 12000) | c-gcc | 1.91 | 1.90 to 1.91 | 1.93 | 0.90x [0.90, 0.90] | parity / within noise | - | slowdown+steady |
| string_template (own, base, 12000) | js-node | 3.77 | 3.75 to 3.95 | 4.66 | 1.78x [1.77, 1.86] | slower | - | slowdown+speedup+steady |
| json_tokenize (own, base, 6000) | oxiscript-wasmi | 64.8 | 64.6 to 65.1 | 67.4 | 68.21x [67.97, 68.47] | slower | 116624874 | steady |
| json_tokenize (own, base, 6000) | oxiscript-wasmi-nofuel | 60.1 | 59.8 to 60.4 | 62.7 | 63.27x [62.95, 63.62] | slower | - | steady |
| json_tokenize (own, base, 6000) | oxiscript-wasmtime | 4.66 | 4.62 to 4.71 | 5.03 | 4.91x [4.86, 4.96] | slower | - | speedup+steady |
| json_tokenize (own, base, 6000) | oxiscript-w2c2 | 5.08 | 5.07 to 5.10 | 5.25 | 5.35x [5.34, 5.37] | slower | - | steady |
| json_tokenize (own, base, 6000) | oxiscript-w2c2-unchecked | 3.18 | 3.16 to 3.21 | 3.90 | 3.35x [3.33, 3.38] | slower | - | steady |
| json_tokenize (own, base, 6000) | rust-native | 0.950 | 0.949 to 0.951 | 0.968 | baseline | - | - | steady |
| json_tokenize (own, base, 6000) | c-gcc | 0.941 | 0.938 to 0.943 | 0.955 | 0.99x [0.99, 0.99] | parity / within noise | - | steady |
| json_tokenize (own, base, 6000) | js-node | 3.30 | 3.28 to 3.31 | 8.01 | 3.47x [3.45, 3.48] | slower | - | speedup+steady |
| tree (own, base, 13) | oxiscript-wasmi | 111 | 111 to 111 | 113 | 20.17x [20.12, 20.22] | slower | 146486074 | steady |
| tree (own, base, 13) | oxiscript-wasmi-nofuel | 107 | 106 to 107 | 109 | 19.32x [19.26, 19.39] | slower | - | speedup+steady |
| tree (own, base, 13) | oxiscript-wasmtime | 8.29 | 8.24 to 8.34 | 8.71 | 1.50x [1.49, 1.51] | slower | - | steady |
| tree (own, base, 13) | oxiscript-w2c2 | 7.47 | 7.46 to 7.48 | 7.58 | 1.35x [1.35, 1.36] | slower | - | steady |
| tree (own, base, 13) | oxiscript-w2c2-unchecked | 6.67 | 6.66 to 6.69 | 6.80 | 1.21x [1.21, 1.21] | slower | - | steady |
| tree (own, base, 13) | rust-native | 5.52 | 5.51 to 5.53 | 5.61 | baseline | - | - | steady |
| tree (own, base, 13) | c-gcc | 3.63 | 3.63 to 3.64 | 3.69 | 0.66x [0.66, 0.66] | faster | - | steady |
| tree (own, base, 13) | js-node | 1.68 | 1.60 to 1.90 | 2.78 | 0.30x [0.29, 0.34] | faster | - | speedup+steady |
| matmul (own, base, 100) | oxiscript-wasmi | 68.7 | 68.2 to 69.3 | 74.5 | 71.66x [71.12, 72.29] | slower | 156187016 | slowdown+speedup+steady |
| matmul (own, base, 100) | oxiscript-wasmi-nofuel | 69.6 | 68.4 to 71.4 | 78.3 | 72.60x [71.37, 74.42] | slower | - | slowdown+speedup+steady |
| matmul (own, base, 100) | oxiscript-wasmtime | 4.20 | 4.19 to 4.22 | 4.57 | 4.38x [4.37, 4.40] | slower | - | speedup+steady |
| matmul (own, base, 100) | oxiscript-w2c2 | 1.99 | 1.99 to 1.99 | 2.03 | 2.08x [2.07, 2.08] | slower | - | speedup+steady |
| matmul (own, base, 100) | oxiscript-w2c2-unchecked | 1.57 | 1.57 to 1.57 | 1.60 | 1.64x [1.64, 1.64] | slower | - | steady |
| matmul (own, base, 100) | rust-native | 0.959 | 0.957 to 0.960 | 0.996 | baseline | - | - | slowdown+steady |
| matmul (own, base, 100) | c-gcc | 0.767 | 0.766 to 0.768 | 0.781 | 0.80x [0.80, 0.80] | faster | - | speedup+steady |
| matmul (own, base, 100) | js-node | 1.52 | 1.52 to 1.53 | 1.63 | 1.59x [1.58, 1.59] | slower | - | slowdown+speedup+steady |

Geometric mean of the ratio to `rust-native` **per origin group** (`awfy` is the only candidate for a headline, `own` is a separate labelled number; both only mean something next to the table above; min and max are the extremes):

| origin | engine | benchmarks | geomean | min | max |
|---|---|---:|---:|---:|---:|
| awfy | c-gcc | 2 | 0.975x | 0.951x | 1.00x |
| awfy | js-node | 2 | 1.98x | 0.998x | 3.91x |
| awfy | oxiscript-w2c2 | 2 | 1.90x | 1.000x | 3.60x |
| awfy | oxiscript-w2c2-unchecked | 2 | 1.78x | 1.000x | 3.16x |
| awfy | oxiscript-wasmi | 2 | 37.4x | 15.3x | 91.3x |
| awfy | oxiscript-wasmi-nofuel | 2 | 33.3x | 13.7x | 80.5x |
| awfy | oxiscript-wasmtime | 2 | 2.38x | 1.03x | 5.53x |
| own | c-gcc | 5 | 0.864x | 0.658x | 1.02x |
| own | js-node | 6 | 1.54x | 0.305x | 3.47x |
| own | oxiscript-w2c2 | 6 | 2.33x | 1.35x | 5.35x |
| own | oxiscript-w2c2-unchecked | 6 | 1.80x | 1.21x | 3.35x |
| own | oxiscript-wasmi | 6 | 35.3x | 19.3x | 71.7x |
| own | oxiscript-wasmi-nofuel | 6 | 33.4x | 18.2x | 72.6x |
| own | oxiscript-wasmtime | 6 | 2.76x | 1.50x | 4.91x |

## Cost of fuel metering (D-50)

`oxiscript-wasmi` over `oxiscript-wasmi-nofuel` (the same engine built without fuel metering; measurement only, never a runtime mode). Both rows use the same plain call path (no wall-clock slicing: `call_wall_micros` is 0), so the ratio is the cost of metering alone. Median ratio of the pooled iteration medians, no interval: use it to see the size, not to rank. D-50 keeps fuel always on if the overhead is below about 3%.

| workload | wasmi ms | wasmi without fuel ms | metered / unmetered |
|---|---:|---:|---:|
| awfy_mandelbrot | 659 | 591 | 1.116x |
| awfy_sieve | 314 | 277 | 1.134x |
| awfy_bounce | 144 | 139 | 1.038x |
| awfy_list | 182 | 179 | 1.016x |
| awfy_nbody | 529 | 515 | 1.028x |
| awfy_permute | 141 | 133 | 1.063x |
| awfy_queens | 129 | 120 | 1.073x |
| awfy_storage | 187 | 178 | 1.049x |
| awfy_towers | 167 | 160 | 1.043x |
| awfy_richards | 159 | 152 | 1.048x |
| awfy_deltablue | 281 | 266 | 1.054x |
| awfy_json | 280 | 267 | 1.051x |
| awfy_cd | 255 | 242 | 1.056x |
| sort | 124 | 116 | 1.076x |
| map_set | 41.4 | 39.0 | 1.061x |
| string_template | 84.5 | 77.4 | 1.092x |
| json_tokenize | 64.8 | 60.1 | 1.078x |
| tree | 111 | 107 | 1.044x |
| matmul | 68.7 | 69.6 | 0.987x |

Geometric mean over 19 workloads: 1.058x.

## Startup and compile latency

`cold process` = spawn to exit of a child that only runs the workload once (process start, engine start, load, first call). `load` = module load, validation/translation or compile, and instantiation of the first instance (Wasm engines). `first call` = the cold first execution. `compile` = source to artifact (OxiScript: in-process check, lowering, codegen and validation, median of 6 after a first call; C: gcc best of 3 with link; JS and the Rust baseline have no ahead-of-time step here).

| workload | engine | cold process ms | load ms | first call ms | compile ms (first / median) |
|---|---|---:|---:|---:|---|
| awfy_mandelbrot | oxiscript-wasmi | 643 | 3.82 | 632 | 5.88 / 2.89 |
| awfy_mandelbrot | oxiscript-wasmi-nofuel | 603 | 3.52 | 584 | 5.88 / 2.89 |
| awfy_mandelbrot | oxiscript-wasmtime | 141 | 83.6 | 44.7 | 5.88 / 2.89 |
| awfy_mandelbrot | oxiscript-w2c2 | 60.7 | 0.019 | 43.2 | 3745 |
| awfy_mandelbrot | oxiscript-w2c2-unchecked | 60.7 | 0.018 | 43.2 | 2596 |
| awfy_mandelbrot | rust-native | 60.7 | 0.000 | 43.2 | - |
| awfy_mandelbrot | c-gcc | 60.6 | - | 43.2 | 79.6 |
| awfy_mandelbrot | js-node | 80.8 | - | 47.7 | - |
| awfy_sieve | oxiscript-wasmi | 322 | 3.78 | 314 | 2.95 / 2.64 |
| awfy_sieve | oxiscript-wasmi-nofuel | 282 | 3.47 | 272 | 2.95 / 2.64 |
| awfy_sieve | oxiscript-wasmtime | 121 | 83.4 | 20.7 | 2.95 / 2.64 |
| awfy_sieve | oxiscript-w2c2 | 20.5 | 0.019 | 12.6 | 3798 |
| awfy_sieve | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 11.1 | 2647 |
| awfy_sieve | rust-native | 20.5 | 0.000 | 3.60 | - |
| awfy_sieve | c-gcc | 20.5 | - | 3.44 | 79.0 |
| awfy_sieve | js-node | 60.6 | - | 16.2 | - |
| awfy_bounce | oxiscript-wasmi | 161 | 3.83 | 145 | 3.74 / 3.41 |
| awfy_bounce | oxiscript-wasmi-nofuel | 161 | 3.49 | 139 | 3.74 / 3.41 |
| awfy_bounce | oxiscript-wasmtime | 121 | 84.5 | 14.3 | 3.74 / 3.41 |
| awfy_bounce | oxiscript-w2c2 | 20.5 | 0.020 | 10.2 | 3707 |
| awfy_bounce | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 8.17 | 2577 |
| awfy_bounce | js-node | 60.7 | - | 12.0 | - |
| awfy_list | oxiscript-wasmi | 201 | 3.80 | 182 | 3.48 / 3.14 |
| awfy_list | oxiscript-wasmi-nofuel | 201 | 3.48 | 178 | 3.48 / 3.14 |
| awfy_list | oxiscript-wasmtime | 121 | 84.3 | 19.7 | 3.48 / 3.14 |
| awfy_list | oxiscript-w2c2 | 20.5 | 0.018 | 12.7 | 3752 |
| awfy_list | oxiscript-w2c2-unchecked | 20.5 | 0.017 | 10.8 | 2598 |
| awfy_list | js-node | 40.6 | - | 1.48 | - |
| awfy_nbody | oxiscript-wasmi | 542 | 3.91 | 523 | 12.8 / 9.64 |
| awfy_nbody | oxiscript-wasmi-nofuel | 522 | 3.58 | 500 | 12.8 / 9.64 |
| awfy_nbody | oxiscript-wasmtime | 141 | 86.0 | 40.8 | 12.8 / 9.64 |
| awfy_nbody | oxiscript-w2c2 | 60.7 | 0.018 | 42.7 | 3627 |
| awfy_nbody | oxiscript-w2c2-unchecked | 40.6 | 0.018 | 28.8 | 2505 |
| awfy_nbody | js-node | 80.8 | - | 32.0 | - |
| awfy_permute | oxiscript-wasmi | 161 | 3.77 | 140 | 3.23 / 2.92 |
| awfy_permute | oxiscript-wasmi-nofuel | 141 | 3.46 | 133 | 3.23 / 2.92 |
| awfy_permute | oxiscript-wasmtime | 101 | 84.2 | 11.4 | 3.23 / 2.92 |
| awfy_permute | oxiscript-w2c2 | 20.5 | 0.018 | 8.51 | 3564 |
| awfy_permute | oxiscript-w2c2-unchecked | 20.5 | 0.017 | 7.24 | 2463 |
| awfy_permute | js-node | 40.7 | - | 9.55 | - |
| awfy_queens | oxiscript-wasmi | 141 | 3.83 | 129 | 3.72 / 3.33 |
| awfy_queens | oxiscript-wasmi-nofuel | 141 | 3.47 | 119 | 3.72 / 3.33 |
| awfy_queens | oxiscript-wasmtime | 101 | 85.4 | 10.1 | 3.72 / 3.33 |
| awfy_queens | oxiscript-w2c2 | 20.5 | 0.018 | 8.54 | 3699 |
| awfy_queens | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 5.49 | 2598 |
| awfy_queens | js-node | 40.8 | - | 8.91 | - |
| awfy_storage | oxiscript-wasmi | 201 | 3.81 | 188 | 3.30 / 3.00 |
| awfy_storage | oxiscript-wasmi-nofuel | 201 | 3.49 | 180 | 3.30 / 3.00 |
| awfy_storage | oxiscript-wasmtime | 121 | 84.3 | 17.6 | 3.30 / 3.00 |
| awfy_storage | oxiscript-w2c2 | 20.5 | 0.019 | 16.8 | 3688 |
| awfy_storage | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 12.9 | 2565 |
| awfy_storage | js-node | 40.7 | - | 5.59 | - |
| awfy_towers | oxiscript-wasmi | 181 | 3.83 | 167 | 3.75 / 3.40 |
| awfy_towers | oxiscript-wasmi-nofuel | 181 | 3.51 | 162 | 3.75 / 3.40 |
| awfy_towers | oxiscript-wasmtime | 121 | 85.0 | 18.7 | 3.75 / 3.40 |
| awfy_towers | oxiscript-w2c2 | 20.5 | 0.018 | 12.2 | 3431 |
| awfy_towers | oxiscript-w2c2-unchecked | 20.5 | 0.017 | 9.48 | 2412 |
| awfy_towers | js-node | 40.6 | - | 4.22 | - |
| awfy_richards | oxiscript-wasmi | 181 | 4.05 | 159 | 7.04 / 6.71 |
| awfy_richards | oxiscript-wasmi-nofuel | 161 | 3.71 | 152 | 7.04 / 6.71 |
| awfy_richards | oxiscript-wasmtime | 121 | 91.2 | 16.6 | 7.04 / 6.71 |
| awfy_richards | oxiscript-w2c2 | 20.5 | 0.018 | 11.0 | 3737 |
| awfy_richards | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 8.93 | 2537 |
| awfy_richards | js-node | 40.6 | - | 7.30 | - |
| awfy_deltablue | oxiscript-wasmi | 302 | 4.92 | 280 | 15.3 / 14.5 |
| awfy_deltablue | oxiscript-wasmi-nofuel | 282 | 4.48 | 265 | 15.3 / 14.5 |
| awfy_deltablue | oxiscript-wasmtime | 141 | 106 | 22.4 | 15.3 / 14.5 |
| awfy_deltablue | oxiscript-w2c2 | 20.5 | 0.088 | 17.1 | 3074 |
| awfy_deltablue | oxiscript-w2c2-unchecked | 20.5 | 0.080 | 13.3 | 2093 |
| awfy_deltablue | js-node | 80.8 | - | 30.5 | - |
| awfy_json | oxiscript-wasmi | 302 | 4.32 | 283 | 8.90 / 8.40 |
| awfy_json | oxiscript-wasmi-nofuel | 281 | 3.95 | 269 | 8.90 / 8.40 |
| awfy_json | oxiscript-wasmtime | 121 | 93.6 | 21.3 | 8.90 / 8.40 |
| awfy_json | oxiscript-w2c2 | 40.6 | 0.087 | 20.7 | 3376 |
| awfy_json | oxiscript-w2c2-unchecked | 20.5 | 0.081 | 15.8 | 2336 |
| awfy_json | js-node | 60.7 | - | 17.9 | - |
| awfy_cd | oxiscript-wasmi | 281 | 6.17 | 255 | 35.3 / 32.5 |
| awfy_cd | oxiscript-wasmi-nofuel | 261 | 5.63 | 242 | 35.3 / 32.5 |
| awfy_cd | oxiscript-wasmtime | 161 | 128 | 20.8 | 35.3 / 32.5 |
| awfy_cd | oxiscript-w2c2 | 20.5 | 0.069 | 15.1 | 3337 |
| awfy_cd | oxiscript-w2c2-unchecked | 20.5 | 0.066 | 11.9 | 2268 |
| awfy_cd | js-node | 60.9 | - | 19.8 | - |
| sort | oxiscript-wasmi | 131 | 3.84 | 114 | 3.50 / 3.17 |
| sort | oxiscript-wasmi-nofuel | 121 | 3.49 | 110 | 3.50 / 3.17 |
| sort | oxiscript-wasmtime | 101 | 84.5 | 9.67 | 3.50 / 3.17 |
| sort | oxiscript-w2c2 | 20.5 | 0.020 | 8.50 | 3841 |
| sort | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 7.61 | 2626 |
| sort | rust-native | 20.5 | 0.000 | 5.03 | - |
| sort | c-gcc | 20.5 | - | 5.17 | 92.0 |
| sort | js-node | 60.7 | - | 16.9 | - |
| map_set | oxiscript-wasmi | 60.7 | 4.19 | 41.9 | 8.87 / 8.57 |
| map_set | oxiscript-wasmi-nofuel | 60.7 | 3.81 | 39.1 | 8.87 / 8.57 |
| map_set | oxiscript-wasmtime | 121 | 92.6 | 6.78 | 8.87 / 8.57 |
| map_set | oxiscript-w2c2 | 20.6 | 0.019 | 4.80 | 3798 |
| map_set | oxiscript-w2c2-unchecked | 20.5 | 0.019 | 3.73 | 2570 |
| map_set | rust-native | 20.5 | 0.000 | 2.39 | - |
| map_set | js-node | 50.7 | - | 9.37 | - |
| string_template | oxiscript-wasmi | 101 | 3.82 | 85.3 | 3.38 / 3.03 |
| string_template | oxiscript-wasmi-nofuel | 101 | 3.47 | 78.7 | 3.38 / 3.03 |
| string_template | oxiscript-wasmtime | 101 | 85.0 | 9.66 | 3.38 / 3.03 |
| string_template | oxiscript-w2c2 | 20.5 | 0.019 | 7.55 | 3368 |
| string_template | oxiscript-w2c2-unchecked | 20.5 | 0.019 | 5.56 | 2325 |
| string_template | rust-native | 20.5 | 0.000 | 2.16 | - |
| string_template | c-gcc | 20.5 | - | 2.05 | 80.8 |
| string_template | js-node | 40.6 | - | 8.29 | - |
| json_tokenize | oxiscript-wasmi | 80.7 | 3.86 | 65.0 | 3.84 / 3.55 |
| json_tokenize | oxiscript-wasmi-nofuel | 80.8 | 3.49 | 60.0 | 3.84 / 3.55 |
| json_tokenize | oxiscript-wasmtime | 101 | 85.1 | 6.41 | 3.84 / 3.55 |
| json_tokenize | oxiscript-w2c2 | 20.5 | 0.018 | 5.75 | 3350 |
| json_tokenize | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 3.80 | 2308 |
| json_tokenize | rust-native | 20.5 | 0.000 | 1.21 | - |
| json_tokenize | c-gcc | 20.5 | - | 1.24 | 109 |
| json_tokenize | js-node | 60.6 | - | 10.7 | - |
| tree | oxiscript-wasmi | 121 | 3.77 | 112 | 3.13 / 2.85 |
| tree | oxiscript-wasmi-nofuel | 121 | 3.46 | 108 | 3.13 / 2.85 |
| tree | oxiscript-wasmtime | 101 | 83.7 | 11.1 | 3.13 / 2.85 |
| tree | oxiscript-w2c2 | 20.5 | 0.019 | 8.87 | 3317 |
| tree | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 7.97 | 2291 |
| tree | rust-native | 20.5 | 0.000 | 5.67 | - |
| tree | c-gcc | 20.5 | - | 4.02 | 140 |
| tree | js-node | 40.6 | - | 7.20 | - |
| matmul | oxiscript-wasmi | 80.7 | 3.84 | 67.9 | 3.13 / 2.81 |
| matmul | oxiscript-wasmi-nofuel | 80.8 | 3.48 | 66.3 | 3.13 / 2.81 |
| matmul | oxiscript-wasmtime | 101 | 84.6 | 6.01 | 3.13 / 2.81 |
| matmul | oxiscript-w2c2 | 20.5 | 0.019 | 2.38 | 3451 |
| matmul | oxiscript-w2c2-unchecked | 20.5 | 0.020 | 2.00 | 2351 |
| matmul | rust-native | 20.5 | 0.000 | 1.02 | - |
| matmul | c-gcc | 20.5 | - | 0.853 | 99.4 |
| matmul | js-node | 40.6 | - | 8.11 | - |

## Memory and size

`peak RSS` = `VmHWM` of the child process (median of invocations; includes the engine itself, so compare Wasm engines with each other and read the others as ceilings). `pages` = Wasm linear memory in 64 KiB pages after one call. `artifact` = `.wasm` file, C executable (unstripped) or JS source.

| workload | engine | peak RSS MiB | Wasm pages | artifact |
|---|---|---:|---:|---|
| awfy_mandelbrot | oxiscript-wasmi | 6.81 | 2 | wasm 73.4 KiB |
| awfy_mandelbrot | oxiscript-wasmi-nofuel | 6.81 | 2 | wasm 73.4 KiB |
| awfy_mandelbrot | oxiscript-wasmtime | 19.4 | 2 | wasm 73.4 KiB |
| awfy_mandelbrot | oxiscript-w2c2 | 2.59 | 2 | executable 4763.9 KiB |
| awfy_mandelbrot | oxiscript-w2c2-unchecked | 2.56 | 2 | executable 4714.5 KiB |
| awfy_mandelbrot | rust-native | 4.06 | - |  - |
| awfy_mandelbrot | c-gcc | 21.1 | - | executable 16.0 KiB |
| awfy_mandelbrot | js-node | 50.8 | - | source 450 B |
| awfy_sieve | oxiscript-wasmi | 7.07 | 3 | wasm 73.1 KiB |
| awfy_sieve | oxiscript-wasmi-nofuel | 7.03 | 3 | wasm 73.1 KiB |
| awfy_sieve | oxiscript-wasmtime | 19.4 | 3 | wasm 73.1 KiB |
| awfy_sieve | oxiscript-w2c2 | 2.68 | 3 | executable 4763.9 KiB |
| awfy_sieve | oxiscript-w2c2-unchecked | 2.63 | 3 | executable 4714.5 KiB |
| awfy_sieve | rust-native | 4.06 | - |  - |
| awfy_sieve | c-gcc | 21.1 | - | executable 16.1 KiB |
| awfy_sieve | js-node | 63.3 | - | source 504 B |
| awfy_bounce | oxiscript-wasmi | 7.05 | 3 | wasm 73.9 KiB |
| awfy_bounce | oxiscript-wasmi-nofuel | 7.04 | 3 | wasm 73.9 KiB |
| awfy_bounce | oxiscript-wasmtime | 19.4 | 3 | wasm 73.9 KiB |
| awfy_bounce | oxiscript-w2c2 | 2.68 | 3 | executable 4764.1 KiB |
| awfy_bounce | oxiscript-w2c2-unchecked | 2.63 | 3 | executable 4714.7 KiB |
| awfy_bounce | js-node | 53.6 | - | source 535 B |
| awfy_list | oxiscript-wasmi | 7.07 | 3 | wasm 73.3 KiB |
| awfy_list | oxiscript-wasmi-nofuel | 6.99 | 3 | wasm 73.3 KiB |
| awfy_list | oxiscript-wasmtime | 19.5 | 3 | wasm 73.3 KiB |
| awfy_list | oxiscript-w2c2 | 2.67 | 3 | executable 4764.1 KiB |
| awfy_list | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4714.7 KiB |
| awfy_list | js-node | 51.8 | - | source 533 B |
| awfy_nbody | oxiscript-wasmi | 7.05 | 3 | wasm 76.2 KiB |
| awfy_nbody | oxiscript-wasmi-nofuel | 7.07 | 3 | wasm 76.2 KiB |
| awfy_nbody | oxiscript-wasmtime | 19.5 | 3 | wasm 76.2 KiB |
| awfy_nbody | oxiscript-w2c2 | 2.68 | 3 | executable 4768.4 KiB |
| awfy_nbody | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4718.8 KiB |
| awfy_nbody | js-node | 52.5 | - | source 497 B |
| awfy_permute | oxiscript-wasmi | 7.05 | 3 | wasm 73.3 KiB |
| awfy_permute | oxiscript-wasmi-nofuel | 7.00 | 3 | wasm 73.3 KiB |
| awfy_permute | oxiscript-wasmtime | 19.4 | 3 | wasm 73.3 KiB |
| awfy_permute | oxiscript-w2c2 | 2.67 | 3 | executable 4760.0 KiB |
| awfy_permute | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4714.6 KiB |
| awfy_permute | js-node | 49.9 | - | source 536 B |
| awfy_queens | oxiscript-wasmi | 7.08 | 3 | wasm 74.0 KiB |
| awfy_queens | oxiscript-wasmi-nofuel | 7.01 | 3 | wasm 74.0 KiB |
| awfy_queens | oxiscript-wasmtime | 19.5 | 3 | wasm 74.0 KiB |
| awfy_queens | oxiscript-w2c2 | 2.68 | 3 | executable 4764.1 KiB |
| awfy_queens | oxiscript-w2c2-unchecked | 2.63 | 3 | executable 4714.7 KiB |
| awfy_queens | js-node | 52.6 | - | source 541 B |
| awfy_storage | oxiscript-wasmi | 11.3 | 70 | wasm 73.4 KiB |
| awfy_storage | oxiscript-wasmi-nofuel | 11.3 | 70 | wasm 73.4 KiB |
| awfy_storage | oxiscript-wasmtime | 23.6 | 70 | wasm 73.4 KiB |
| awfy_storage | oxiscript-w2c2 | 6.86 | 70 | executable 4764.1 KiB |
| awfy_storage | oxiscript-w2c2-unchecked | 6.83 | 70 | executable 4714.7 KiB |
| awfy_storage | js-node | 66.2 | - | source 536 B |
| awfy_towers | oxiscript-wasmi | 7.09 | 3 | wasm 73.8 KiB |
| awfy_towers | oxiscript-wasmi-nofuel | 7.04 | 3 | wasm 73.8 KiB |
| awfy_towers | oxiscript-wasmtime | 19.5 | 3 | wasm 73.8 KiB |
| awfy_towers | oxiscript-w2c2 | 2.67 | 3 | executable 4764.2 KiB |
| awfy_towers | oxiscript-w2c2-unchecked | 2.63 | 3 | executable 4718.7 KiB |
| awfy_towers | js-node | 50.8 | - | source 535 B |
| awfy_richards | oxiscript-wasmi | 7.05 | 3 | wasm 77.7 KiB |
| awfy_richards | oxiscript-wasmi-nofuel | 7.11 | 3 | wasm 77.7 KiB |
| awfy_richards | oxiscript-wasmtime | 19.6 | 3 | wasm 77.7 KiB |
| awfy_richards | oxiscript-w2c2 | 2.69 | 3 | executable 4772.9 KiB |
| awfy_richards | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4727.4 KiB |
| awfy_richards | js-node | 52.3 | - | source 543 B |
| awfy_deltablue | oxiscript-wasmi | 8.91 | 31 | wasm 88.6 KiB |
| awfy_deltablue | oxiscript-wasmi-nofuel | 8.99 | 31 | wasm 88.6 KiB |
| awfy_deltablue | oxiscript-wasmtime | 21.6 | 31 | wasm 88.6 KiB |
| awfy_deltablue | oxiscript-w2c2 | 4.46 | 31 | executable 4802.1 KiB |
| awfy_deltablue | oxiscript-w2c2-unchecked | 4.40 | 31 | executable 4744.6 KiB |
| awfy_deltablue | js-node | 78.0 | - | source 500 B |
| awfy_json | oxiscript-wasmi | 9.81 | 42 | wasm 104.4 KiB |
| awfy_json | oxiscript-wasmi-nofuel | 9.79 | 42 | wasm 104.4 KiB |
| awfy_json | oxiscript-wasmtime | 22.2 | 42 | wasm 104.4 KiB |
| awfy_json | oxiscript-w2c2 | 5.18 | 42 | executable 4805.4 KiB |
| awfy_json | oxiscript-w2c2-unchecked | 5.12 | 42 | executable 4751.9 KiB |
| awfy_json | js-node | 70.1 | - | source 655 B |
| awfy_cd | oxiscript-wasmi | 8.56 | 21 | wasm 118.4 KiB |
| awfy_cd | oxiscript-wasmi-nofuel | 8.50 | 21 | wasm 118.4 KiB |
| awfy_cd | oxiscript-wasmtime | 21.7 | 21 | wasm 118.4 KiB |
| awfy_cd | oxiscript-w2c2 | 3.86 | 21 | executable 4837.0 KiB |
| awfy_cd | oxiscript-w2c2-unchecked | 3.80 | 21 | executable 4775.2 KiB |
| awfy_cd | js-node | 59.2 | - | source 540 B |
| sort | oxiscript-wasmi | 7.84 | 15 | wasm 74.0 KiB |
| sort | oxiscript-wasmi-nofuel | 7.89 | 15 | wasm 74.0 KiB |
| sort | oxiscript-wasmtime | 20.2 | 15 | wasm 74.0 KiB |
| sort | oxiscript-w2c2 | 3.42 | 15 | executable 4764.0 KiB |
| sort | oxiscript-w2c2-unchecked | 3.38 | 15 | executable 4714.5 KiB |
| sort | rust-native | 4.17 | - |  - |
| sort | c-gcc | 21.1 | - | executable 16.1 KiB |
| sort | js-node | 61.5 | - | source 842 B |
| map_set | oxiscript-wasmi | 8.52 | 25 | wasm 80.2 KiB |
| map_set | oxiscript-wasmi-nofuel | 8.52 | 25 | wasm 80.2 KiB |
| map_set | oxiscript-wasmtime | 20.9 | 25 | wasm 80.2 KiB |
| map_set | oxiscript-w2c2 | 4.06 | 25 | executable 4776.6 KiB |
| map_set | oxiscript-w2c2-unchecked | 4.00 | 25 | executable 4723.1 KiB |
| map_set | rust-native | 4.44 | - |  - |
| map_set | js-node | 67.3 | - | source 677 B |
| string_template | oxiscript-wasmi | 7.04 | 3 | wasm 74.3 KiB |
| string_template | oxiscript-wasmi-nofuel | 7.00 | 3 | wasm 74.3 KiB |
| string_template | oxiscript-wasmtime | 19.5 | 3 | wasm 74.3 KiB |
| string_template | oxiscript-w2c2 | 2.68 | 3 | executable 4764.0 KiB |
| string_template | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4714.6 KiB |
| string_template | rust-native | 4.11 | - |  - |
| string_template | c-gcc | 21.1 | - | executable 16.2 KiB |
| string_template | js-node | 66.6 | - | source 480 B |
| json_tokenize | oxiscript-wasmi | 8.38 | 23 | wasm 74.7 KiB |
| json_tokenize | oxiscript-wasmi-nofuel | 8.34 | 23 | wasm 74.7 KiB |
| json_tokenize | oxiscript-wasmtime | 20.4 | 23 | wasm 74.7 KiB |
| json_tokenize | oxiscript-w2c2 | 3.92 | 23 | executable 4764.0 KiB |
| json_tokenize | oxiscript-w2c2-unchecked | 3.87 | 23 | executable 4714.6 KiB |
| json_tokenize | rust-native | 4.44 | - |  - |
| json_tokenize | c-gcc | 21.1 | - | executable 16.1 KiB |
| json_tokenize | js-node | 73.3 | - | source 1641 B |
| tree | oxiscript-wasmi | 9.60 | 43 | wasm 73.1 KiB |
| tree | oxiscript-wasmi-nofuel | 9.54 | 43 | wasm 73.1 KiB |
| tree | oxiscript-wasmtime | 22.0 | 43 | wasm 73.1 KiB |
| tree | oxiscript-w2c2 | 5.17 | 43 | executable 4764.0 KiB |
| tree | oxiscript-w2c2-unchecked | 5.12 | 43 | executable 4714.6 KiB |
| tree | rust-native | 4.30 | - |  - |
| tree | c-gcc | 21.1 | - | executable 20.1 KiB |
| tree | js-node | 81.7 | - | source 490 B |
| matmul | oxiscript-wasmi | 7.73 | 13 | wasm 73.7 KiB |
| matmul | oxiscript-wasmi-nofuel | 7.77 | 13 | wasm 73.7 KiB |
| matmul | oxiscript-wasmtime | 20.1 | 13 | wasm 73.7 KiB |
| matmul | oxiscript-w2c2 | 3.30 | 13 | executable 4763.9 KiB |
| matmul | oxiscript-w2c2-unchecked | 3.25 | 13 | executable 4714.5 KiB |
| matmul | rust-native | 4.16 | - |  - |
| matmul | c-gcc | 21.1 | - | executable 16.1 KiB |
| matmul | js-node | 68.1 | - | source 604 B |

## Not measured yet (TODO, nothing here is faked)

- `oxiscript-w2c2*` rows (slice 1 of 8.2b): wall time only, no fuel (no engine metering; budget checks are slice 2, R3-166); `oxiscript-w2c2` is built with `W2C2_RUNTIME_CHECKS=1` (memory/table/call checks, trap parity with wasmi), `-unchecked` without them (not safe for untrusted code); both `cc -O2 -ffp-contract=off`; Wasmtime AOT, wasm-opt, Raspberry Pi and micro targets are still open.
- wasmi executed-op count (diagnostic mode of R11).
- Warm-up changepoint classification (Barrett et al.): only a first-third versus last-third drift check is done.
- R15 release sample sizes (10 invocations), controlled DVFS, isolated core, live-object count after cycle collection, PSS.
- Rust, Go, AssemblyScript, Python and Lua twins beyond the Rust baseline; browser and boards; the `peak` track.
- Per-language verification by a second reviewer (section 4.3 of the methodology); the twins here are written by one author.

See `docs/bench/oxiperf.md` for what each column means and for the claims policy (no website claims from a harness run).
