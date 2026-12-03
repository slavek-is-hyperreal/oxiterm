# OxiPerf report: opt0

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
| Load average at start / end | 3.61 / 1.30 |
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
| awfy_mandelbrot (awfy, base, 500) | oxiscript-wasmi | 737 | 733 to 742 | 778 | 17.15x [17.06, 17.25] | slower | 1976420138 | speedup+steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-wasmi-nofuel | 676 | 671 to 681 | 712 | 15.72x [15.62, 15.85] | slower | - | slowdown+speedup+steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-wasmtime | 44.0 | 43.9 to 44.2 | 44.3 | 1.02x [1.02, 1.03] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-w2c2 | 43.0 | 43.0 to 43.0 | 43.1 | 1.00x [1.00, 1.00] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-w2c2-unchecked | 43.0 | 43.0 to 43.0 | 43.1 | 1.00x [1.00, 1.00] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | rust-native | 43.0 | 43.0 to 43.0 | 43.1 | baseline | - | - | steady |
| awfy_mandelbrot (awfy, base, 500) | c-gcc | 43.0 | 43.0 to 43.0 | 43.1 | 1.00x [1.00, 1.00] | parity / within noise | - | steady |
| awfy_mandelbrot (awfy, base, 500) | js-node | 42.9 | 42.9 to 42.9 | 43.1 | 1.00x [1.00, 1.00] | parity / within noise | - | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-wasmi | 450 | 447 to 454 | 472 | 130.97x [130.17, 131.95] | slower | 765441645 | slowdown+steady |
| awfy_sieve (awfy, base, 500) | oxiscript-wasmi-nofuel | 416 | 413 to 420 | 442 | 121.10x [120.18, 122.25] | slower | - | slowdown+speedup+steady |
| awfy_sieve (awfy, base, 500) | oxiscript-wasmtime | 18.9 | 18.5 to 19.0 | 19.5 | 5.51x [5.37, 5.54] | slower | - | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-w2c2 | 12.4 | 12.4 to 12.5 | 12.7 | 3.62x [3.61, 3.63] | slower | - | steady |
| awfy_sieve (awfy, base, 500) | oxiscript-w2c2-unchecked | 10.8 | 10.8 to 10.9 | 11.1 | 3.15x [3.15, 3.16] | slower | - | speedup+steady |
| awfy_sieve (awfy, base, 500) | rust-native | 3.44 | 3.43 to 3.44 | 3.51 | baseline | - | - | speedup+steady |
| awfy_sieve (awfy, base, 500) | c-gcc | 3.26 | 3.26 to 3.26 | 3.34 | 0.95x [0.95, 0.95] | parity / within noise | - | speedup+steady |
| awfy_sieve (awfy, base, 500) | js-node | 13.5 | 13.4 to 13.5 | 15.2 | 3.92x [3.91, 3.93] | slower | - | speedup+steady |
| awfy_bounce (awfy, base, 150) | oxiscript-wasmi | 160 | 159 to 160 | 166 | - | - | 234464417 | steady |
| awfy_bounce (awfy, base, 150) | oxiscript-wasmi-nofuel | 153 | 152 to 154 | 160 | - | - | - | slowdown+steady |
| awfy_bounce (awfy, base, 150) | oxiscript-wasmtime | 12.6 | 12.5 to 12.7 | 13.3 | - | - | - | speedup+steady |
| awfy_bounce (awfy, base, 150) | oxiscript-w2c2 | 10.2 | 10.2 to 10.2 | 10.5 | - | - | - | steady |
| awfy_bounce (awfy, base, 150) | oxiscript-w2c2-unchecked | 8.78 | 8.75 to 8.85 | 9.16 | - | - | - | steady |
| awfy_bounce (awfy, base, 150) | js-node | 3.35 | 3.34 to 3.36 | 3.45 | - | - | - | steady |
| awfy_list (awfy, base, 15) | oxiscript-wasmi | 182 | 181 to 182 | 186 | - | - | 247375861 | steady |
| awfy_list (awfy, base, 15) | oxiscript-wasmi-nofuel | 178 | 177 to 178 | 183 | - | - | - | steady |
| awfy_list (awfy, base, 15) | oxiscript-wasmtime | 18.4 | 18.3 to 18.5 | 19.0 | - | - | - | slowdown+steady |
| awfy_list (awfy, base, 15) | oxiscript-w2c2 | 12.4 | 12.4 to 12.5 | 13.8 | - | - | - | slowdown+steady |
| awfy_list (awfy, base, 15) | oxiscript-w2c2-unchecked | 10.7 | 10.7 to 10.7 | 10.9 | - | - | - | steady |
| awfy_list (awfy, base, 15) | js-node | 0.523 | 0.520 to 0.527 | 0.563 | - | - | - | speedup+steady |
| awfy_nbody (awfy, base, 250000) | oxiscript-wasmi | 941 | 937 to 947 | 973 | - | - | 1495778137 | steady |
| awfy_nbody (awfy, base, 250000) | oxiscript-wasmi-nofuel | 906 | 899 to 912 | 941 | - | - | - | slowdown+steady |
| awfy_nbody (awfy, base, 250000) | oxiscript-wasmtime | 75.1 | 74.9 to 75.2 | 76.7 | - | - | - | steady |
| awfy_nbody (awfy, base, 250000) | oxiscript-w2c2 | 69.2 | 69.0 to 69.4 | 74.9 | - | - | - | steady |
| awfy_nbody (awfy, base, 250000) | oxiscript-w2c2-unchecked | 45.9 | 45.9 to 46.0 | 46.9 | - | - | - | steady |
| awfy_nbody (awfy, base, 250000) | js-node | 25.3 | 25.3 to 25.4 | 26.6 | - | - | - | steady |
| awfy_permute (awfy, base, 150) | oxiscript-wasmi | 411 | 410 to 412 | 419 | - | - | 565576542 | steady |
| awfy_permute (awfy, base, 150) | oxiscript-wasmi-nofuel | 392 | 390 to 392 | 398 | - | - | - | steady |
| awfy_permute (awfy, base, 150) | oxiscript-wasmtime | 34.5 | 34.4 to 34.6 | 36.0 | - | - | - | steady |
| awfy_permute (awfy, base, 150) | oxiscript-w2c2 | 27.5 | 27.5 to 27.6 | 29.2 | - | - | - | steady |
| awfy_permute (awfy, base, 150) | oxiscript-w2c2-unchecked | 20.6 | 20.5 to 20.6 | 21.6 | - | - | - | steady |
| awfy_permute (awfy, base, 150) | js-node | 7.80 | 7.78 to 7.83 | 8.19 | - | - | - | steady |
| awfy_queens (awfy, base, 150) | oxiscript-wasmi | 252 | 252 to 253 | 260 | - | - | 407691621 | steady |
| awfy_queens (awfy, base, 150) | oxiscript-wasmi-nofuel | 241 | 240 to 242 | 249 | - | - | - | slowdown+speedup+steady |
| awfy_queens (awfy, base, 150) | oxiscript-wasmtime | 16.4 | 16.2 to 16.9 | 17.9 | - | - | - | slowdown+speedup+steady |
| awfy_queens (awfy, base, 150) | oxiscript-w2c2 | 15.0 | 15.0 to 15.0 | 15.2 | - | - | - | steady |
| awfy_queens (awfy, base, 150) | oxiscript-w2c2-unchecked | 10.7 | 10.7 to 10.7 | 10.9 | - | - | - | steady |
| awfy_queens (awfy, base, 150) | js-node | 5.32 | 5.31 to 5.33 | 5.74 | - | - | - | speedup+steady |
| awfy_storage (awfy, base, 13) | oxiscript-wasmi | 192 | 191 to 192 | 195 | - | - | 270073910 | steady |
| awfy_storage (awfy, base, 13) | oxiscript-wasmi-nofuel | 183 | 183 to 184 | 186 | - | - | - | steady |
| awfy_storage (awfy, base, 13) | oxiscript-wasmtime | 16.0 | 15.6 to 16.0 | 16.5 | - | - | - | steady |
| awfy_storage (awfy, base, 13) | oxiscript-w2c2 | 14.9 | 14.9 to 14.9 | 15.1 | - | - | - | steady |
| awfy_storage (awfy, base, 13) | oxiscript-w2c2-unchecked | 11.2 | 11.1 to 11.2 | 11.6 | - | - | - | steady |
| awfy_storage (awfy, base, 13) | js-node | 1.05 | 1.03 to 1.08 | 1.77 | - | - | - | speedup |
| awfy_towers (awfy, base, 20) | oxiscript-wasmi | 174 | 173 to 174 | 178 | - | - | 232016682 | slowdown+steady |
| awfy_towers (awfy, base, 20) | oxiscript-wasmi-nofuel | 167 | 166 to 168 | 172 | - | - | - | steady |
| awfy_towers (awfy, base, 20) | oxiscript-wasmtime | 17.3 | 16.8 to 17.4 | 17.6 | - | - | - | speedup+steady |
| awfy_towers (awfy, base, 20) | oxiscript-w2c2 | 11.9 | 11.9 to 12.0 | 12.3 | - | - | - | steady |
| awfy_towers (awfy, base, 20) | oxiscript-w2c2-unchecked | 9.42 | 9.41 to 9.44 | 9.72 | - | - | - | steady |
| awfy_towers (awfy, base, 20) | js-node | 1.78 | 1.78 to 1.79 | 1.84 | - | - | - | speedup+steady |
| awfy_richards (awfy, base, 1) | oxiscript-wasmi | 168 | 168 to 169 | 173 | - | - | 205374045 | steady |
| awfy_richards (awfy, base, 1) | oxiscript-wasmi-nofuel | 159 | 159 to 160 | 162 | - | - | - | slowdown+steady |
| awfy_richards (awfy, base, 1) | oxiscript-wasmtime | 15.4 | 15.2 to 15.7 | 15.9 | - | - | - | speedup+steady |
| awfy_richards (awfy, base, 1) | oxiscript-w2c2 | 11.0 | 10.9 to 11.0 | 11.5 | - | - | - | steady |
| awfy_richards (awfy, base, 1) | oxiscript-w2c2-unchecked | 9.12 | 9.11 to 9.15 | 9.37 | - | - | - | steady |
| awfy_richards (awfy, base, 1) | js-node | 1.31 | 1.30 to 1.32 | 1.44 | - | - | - | speedup+steady |
| awfy_deltablue (awfy, base, 2000) | oxiscript-wasmi | 300 | 299 to 300 | 304 | - | - | 331311530 | steady |
| awfy_deltablue (awfy, base, 2000) | oxiscript-wasmi-nofuel | 282 | 282 to 283 | 287 | - | - | - | steady |
| awfy_deltablue (awfy, base, 2000) | oxiscript-wasmtime | 21.2 | 20.9 to 21.4 | 21.7 | - | - | - | steady |
| awfy_deltablue (awfy, base, 2000) | oxiscript-w2c2 | 15.8 | 15.7 to 15.8 | 16.2 | - | - | - | steady |
| awfy_deltablue (awfy, base, 2000) | oxiscript-w2c2-unchecked | 11.7 | 11.7 to 11.7 | 12.0 | - | - | - | steady |
| awfy_deltablue (awfy, base, 2000) | js-node | 5.10 | 4.83 to 5.36 | 9.12 | - | - | - | slowdown+speedup+steady |
| awfy_json (awfy, base, 10) | oxiscript-wasmi | 381 | 380 to 382 | 388 | - | - | 446429453 | steady |
| awfy_json (awfy, base, 10) | oxiscript-wasmi-nofuel | 363 | 362 to 364 | 371 | - | - | - | steady |
| awfy_json (awfy, base, 10) | oxiscript-wasmtime | 28.7 | 28.5 to 29.0 | 29.7 | - | - | - | steady |
| awfy_json (awfy, base, 10) | oxiscript-w2c2 | 25.2 | 25.2 to 25.3 | 25.9 | - | - | - | steady |
| awfy_json (awfy, base, 10) | oxiscript-w2c2-unchecked | 19.4 | 19.4 to 19.4 | 19.6 | - | - | - | speedup+steady |
| awfy_json (awfy, base, 10) | js-node | 6.41 | 6.35 to 6.56 | 7.54 | - | - | - | speedup+steady |
| awfy_cd (awfy, base, 10) | oxiscript-wasmi | 276 | 275 to 277 | 279 | - | - | 243985541 | steady |
| awfy_cd (awfy, base, 10) | oxiscript-wasmi-nofuel | 265 | 264 to 265 | 270 | - | - | - | steady |
| awfy_cd (awfy, base, 10) | oxiscript-wasmtime | 19.5 | 19.1 to 19.6 | 20.0 | - | - | - | steady |
| awfy_cd (awfy, base, 10) | oxiscript-w2c2 | 14.4 | 14.3 to 14.4 | 14.6 | - | - | - | steady |
| awfy_cd (awfy, base, 10) | oxiscript-w2c2-unchecked | 11.4 | 11.4 to 11.5 | 11.7 | - | - | - | steady |
| awfy_cd (awfy, base, 10) | js-node | 3.26 | 3.19 to 3.57 | 4.62 | - | - | - | speedup |
| sort (own, base, 60000) | oxiscript-wasmi | 155 | 154 to 155 | 158 | 31.71x [31.53, 31.81] | slower | 239202692 | slowdown+speedup+steady |
| sort (own, base, 60000) | oxiscript-wasmi-nofuel | 147 | 146 to 147 | 152 | 30.05x [29.92, 30.17] | slower | - | slowdown+steady |
| sort (own, base, 60000) | oxiscript-wasmtime | 8.23 | 8.21 to 8.36 | 8.51 | 1.69x [1.68, 1.71] | slower | - | steady |
| sort (own, base, 60000) | oxiscript-w2c2 | 8.20 | 8.18 to 8.21 | 8.30 | 1.68x [1.68, 1.68] | slower | - | steady |
| sort (own, base, 60000) | oxiscript-w2c2-unchecked | 7.10 | 7.09 to 7.11 | 7.21 | 1.45x [1.45, 1.46] | slower | - | steady |
| sort (own, base, 60000) | rust-native | 4.88 | 4.88 to 4.89 | 4.98 | baseline | - | - | steady |
| sort (own, base, 60000) | c-gcc | 4.97 | 4.97 to 4.98 | 5.04 | 1.02x [1.02, 1.02] | parity / within noise | - | steady |
| sort (own, base, 60000) | js-node | 9.08 | 9.06 to 9.09 | 9.28 | 1.86x [1.86, 1.86] | slower | - | slowdown+steady |
| map_set (own, stdlib, 20000) | oxiscript-wasmi | 66.2 | 66.0 to 66.3 | 67.7 | 30.82x [30.72, 30.88] | slower | 110837859 | steady |
| map_set (own, stdlib, 20000) | oxiscript-wasmi-nofuel | 62.9 | 62.7 to 63.1 | 64.5 | 29.27x [29.19, 29.38] | slower | - | speedup+steady |
| map_set (own, stdlib, 20000) | oxiscript-wasmtime | 6.08 | 6.05 to 6.15 | 6.62 | 2.83x [2.81, 2.86] | slower | - | slowdown+speedup+steady |
| map_set (own, stdlib, 20000) | oxiscript-w2c2 | 4.97 | 4.97 to 4.99 | 5.07 | 2.32x [2.31, 2.32] | slower | - | steady |
| map_set (own, stdlib, 20000) | oxiscript-w2c2-unchecked | 3.82 | 3.81 to 3.83 | 3.93 | 1.78x [1.77, 1.78] | slower | - | steady |
| map_set (own, stdlib, 20000) | rust-native | 2.15 | 2.15 to 2.15 | 2.17 | baseline | - | - | steady |
| map_set (own, stdlib, 20000) | js-node | 5.23 | 5.21 to 5.26 | 6.53 | 2.43x [2.42, 2.45] | slower | - | speedup |
| string_template (own, base, 12000) | oxiscript-wasmi | 136 | 135 to 137 | 143 | 64.30x [63.83, 64.63] | slower | 251420006 | slowdown+speedup+steady |
| string_template (own, base, 12000) | oxiscript-wasmi-nofuel | 125 | 123 to 126 | 132 | 58.80x [58.24, 59.31] | slower | - | slowdown+steady |
| string_template (own, base, 12000) | oxiscript-wasmtime | 9.80 | 9.71 to 9.95 | 10.4 | 4.62x [4.58, 4.69] | slower | - | slowdown+speedup+steady |
| string_template (own, base, 12000) | oxiscript-w2c2 | 9.64 | 9.63 to 9.67 | 9.83 | 4.55x [4.54, 4.56] | slower | - | steady |
| string_template (own, base, 12000) | oxiscript-w2c2-unchecked | 6.86 | 6.84 to 6.91 | 7.14 | 3.24x [3.23, 3.26] | slower | - | steady |
| string_template (own, base, 12000) | rust-native | 2.12 | 2.12 to 2.12 | 2.15 | baseline | - | - | steady |
| string_template (own, base, 12000) | c-gcc | 1.91 | 1.91 to 1.92 | 1.95 | 0.90x [0.90, 0.90] | parity / within noise | - | steady |
| string_template (own, base, 12000) | js-node | 3.76 | 3.74 to 3.79 | 4.64 | 1.77x [1.77, 1.79] | slower | - | slowdown+steady |
| json_tokenize (own, base, 6000) | oxiscript-wasmi | 77.1 | 76.8 to 77.7 | 80.2 | 81.18x [80.82, 81.77] | slower | 135670314 | steady |
| json_tokenize (own, base, 6000) | oxiscript-wasmi-nofuel | 71.3 | 71.0 to 71.6 | 73.9 | 75.08x [74.76, 75.37] | slower | - | steady |
| json_tokenize (own, base, 6000) | oxiscript-wasmtime | 4.62 | 4.60 to 4.64 | 5.01 | 4.86x [4.84, 4.88] | slower | - | slowdown+speedup+steady |
| json_tokenize (own, base, 6000) | oxiscript-w2c2 | 5.08 | 5.07 to 5.10 | 5.48 | 5.35x [5.33, 5.37] | slower | - | steady |
| json_tokenize (own, base, 6000) | oxiscript-w2c2-unchecked | 3.17 | 3.16 to 3.19 | 3.27 | 3.34x [3.32, 3.36] | slower | - | speedup+steady |
| json_tokenize (own, base, 6000) | rust-native | 0.950 | 0.949 to 0.951 | 0.964 | baseline | - | - | speedup+steady |
| json_tokenize (own, base, 6000) | c-gcc | 0.943 | 0.940 to 0.945 | 0.958 | 0.99x [0.99, 0.99] | parity / within noise | - | steady |
| json_tokenize (own, base, 6000) | js-node | 3.29 | 3.28 to 3.31 | 8.10 | 3.47x [3.45, 3.48] | slower | - | speedup+steady |
| tree (own, base, 13) | oxiscript-wasmi | 119 | 119 to 119 | 121 | 21.55x [21.47, 21.63] | slower | 159592780 | steady |
| tree (own, base, 13) | oxiscript-wasmi-nofuel | 114 | 113 to 114 | 117 | 20.57x [20.46, 20.67] | slower | - | steady |
| tree (own, base, 13) | oxiscript-wasmtime | 9.57 | 9.54 to 9.82 | 10.1 | 1.73x [1.73, 1.78] | slower | - | speedup+steady |
| tree (own, base, 13) | oxiscript-w2c2 | 7.56 | 7.55 to 7.57 | 7.73 | 1.37x [1.37, 1.37] | slower | - | steady |
| tree (own, base, 13) | oxiscript-w2c2-unchecked | 6.69 | 6.68 to 6.70 | 6.76 | 1.21x [1.21, 1.21] | slower | - | steady |
| tree (own, base, 13) | rust-native | 5.52 | 5.51 to 5.53 | 5.60 | baseline | - | - | slowdown+steady |
| tree (own, base, 13) | c-gcc | 3.63 | 3.63 to 3.63 | 3.68 | 0.66x [0.66, 0.66] | faster | - | steady |
| tree (own, base, 13) | js-node | 1.66 | 1.61 to 1.88 | 2.79 | 0.30x [0.29, 0.34] | faster | - | speedup |
| matmul (own, base, 100) | oxiscript-wasmi | 70.9 | 70.1 to 72.0 | 79.5 | 73.88x [73.11, 75.03] | slower | 170760047 | slowdown+speedup+steady |
| matmul (own, base, 100) | oxiscript-wasmi-nofuel | 65.3 | 64.4 to 66.3 | 74.5 | 68.06x [67.08, 69.11] | slower | - | slowdown+speedup+steady |
| matmul (own, base, 100) | oxiscript-wasmtime | 4.20 | 4.19 to 4.21 | 4.47 | 4.38x [4.36, 4.39] | slower | - | speedup+steady |
| matmul (own, base, 100) | oxiscript-w2c2 | 2.01 | 2.00 to 2.01 | 2.03 | 2.09x [2.09, 2.09] | slower | - | steady |
| matmul (own, base, 100) | oxiscript-w2c2-unchecked | 1.58 | 1.58 to 1.58 | 1.60 | 1.64x [1.64, 1.65] | slower | - | steady |
| matmul (own, base, 100) | rust-native | 0.960 | 0.958 to 0.961 | 0.998 | baseline | - | - | speedup+steady |
| matmul (own, base, 100) | c-gcc | 0.765 | 0.764 to 0.766 | 0.771 | 0.80x [0.80, 0.80] | faster | - | steady |
| matmul (own, base, 100) | js-node | 1.52 | 1.52 to 1.52 | 1.64 | 1.58x [1.58, 1.59] | slower | - | slowdown+speedup+steady |

Geometric mean of the ratio to `rust-native` **per origin group** (`awfy` is the only candidate for a headline, `own` is a separate labelled number; both only mean something next to the table above; min and max are the extremes):

| origin | engine | benchmarks | geomean | min | max |
|---|---|---:|---:|---:|---:|
| awfy | c-gcc | 2 | 0.974x | 0.948x | 1.00x |
| awfy | js-node | 2 | 1.98x | 0.999x | 3.92x |
| awfy | oxiscript-w2c2 | 2 | 1.90x | 1.00x | 3.62x |
| awfy | oxiscript-w2c2-unchecked | 2 | 1.78x | 1.00x | 3.15x |
| awfy | oxiscript-wasmi | 2 | 47.4x | 17.1x | 131x |
| awfy | oxiscript-wasmi-nofuel | 2 | 43.6x | 15.7x | 121x |
| awfy | oxiscript-wasmtime | 2 | 2.38x | 1.02x | 5.51x |
| own | c-gcc | 5 | 0.863x | 0.657x | 1.02x |
| own | js-node | 6 | 1.54x | 0.301x | 3.47x |
| own | oxiscript-w2c2 | 6 | 2.54x | 1.37x | 5.35x |
| own | oxiscript-w2c2-unchecked | 6 | 1.95x | 1.21x | 3.34x |
| own | oxiscript-wasmi | 6 | 44.8x | 21.6x | 81.2x |
| own | oxiscript-wasmi-nofuel | 6 | 41.9x | 20.6x | 75.1x |
| own | oxiscript-wasmtime | 6 | 3.06x | 1.69x | 4.86x |

## Cost of fuel metering (D-50)

`oxiscript-wasmi` over `oxiscript-wasmi-nofuel` (the same engine built without fuel metering; measurement only, never a runtime mode). Both rows use the same plain call path (no wall-clock slicing: `call_wall_micros` is 0), so the ratio is the cost of metering alone. Median ratio of the pooled iteration medians, no interval: use it to see the size, not to rank. D-50 keeps fuel always on if the overhead is below about 3%.

| workload | wasmi ms | wasmi without fuel ms | metered / unmetered |
|---|---:|---:|---:|
| awfy_mandelbrot | 737 | 676 | 1.091x |
| awfy_sieve | 450 | 416 | 1.082x |
| awfy_bounce | 160 | 153 | 1.045x |
| awfy_list | 182 | 178 | 1.023x |
| awfy_nbody | 941 | 906 | 1.039x |
| awfy_permute | 411 | 392 | 1.050x |
| awfy_queens | 252 | 241 | 1.047x |
| awfy_storage | 192 | 183 | 1.046x |
| awfy_towers | 174 | 167 | 1.038x |
| awfy_richards | 168 | 159 | 1.056x |
| awfy_deltablue | 300 | 282 | 1.061x |
| awfy_json | 381 | 363 | 1.048x |
| awfy_cd | 276 | 265 | 1.044x |
| sort | 155 | 147 | 1.055x |
| map_set | 66.2 | 62.9 | 1.053x |
| string_template | 136 | 125 | 1.093x |
| json_tokenize | 77.1 | 71.3 | 1.081x |
| tree | 119 | 114 | 1.048x |
| matmul | 70.9 | 65.3 | 1.085x |

Geometric mean over 19 workloads: 1.057x.

## Startup and compile latency

`cold process` = spawn to exit of a child that only runs the workload once (process start, engine start, load, first call). `load` = module load, validation/translation or compile, and instantiation of the first instance (Wasm engines). `first call` = the cold first execution. `compile` = source to artifact (OxiScript: in-process check, lowering, codegen and validation, median of 6 after a first call; C: gcc best of 3 with link; JS and the Rust baseline have no ahead-of-time step here).

| workload | engine | cold process ms | load ms | first call ms | compile ms (first / median) |
|---|---|---:|---:|---:|---|
| awfy_mandelbrot | oxiscript-wasmi | 744 | 3.83 | 737 | 5.87 / 2.82 |
| awfy_mandelbrot | oxiscript-wasmi-nofuel | 684 | 3.51 | 673 | 5.87 / 2.82 |
| awfy_mandelbrot | oxiscript-wasmtime | 141 | 83.5 | 44.8 | 5.87 / 2.82 |
| awfy_mandelbrot | oxiscript-w2c2 | 60.7 | 0.019 | 43.2 | 3720 |
| awfy_mandelbrot | oxiscript-w2c2-unchecked | 60.7 | 0.018 | 43.2 | 2571 |
| awfy_mandelbrot | rust-native | 60.7 | 0.000 | 43.2 | - |
| awfy_mandelbrot | c-gcc | 60.6 | - | 43.2 | 81.4 |
| awfy_mandelbrot | js-node | 80.8 | - | 47.5 | - |
| awfy_sieve | oxiscript-wasmi | 482 | 3.76 | 458 | 2.88 / 2.59 |
| awfy_sieve | oxiscript-wasmi-nofuel | 422 | 3.48 | 412 | 2.88 / 2.59 |
| awfy_sieve | oxiscript-wasmtime | 121 | 83.5 | 20.6 | 2.88 / 2.59 |
| awfy_sieve | oxiscript-w2c2 | 20.5 | 0.018 | 12.7 | 3755 |
| awfy_sieve | oxiscript-w2c2-unchecked | 20.5 | 0.017 | 11.1 | 2606 |
| awfy_sieve | rust-native | 20.5 | 0.000 | 3.57 | - |
| awfy_sieve | c-gcc | 20.5 | - | 3.47 | 78.1 |
| awfy_sieve | js-node | 60.6 | - | 16.2 | - |
| awfy_bounce | oxiscript-wasmi | 181 | 3.82 | 160 | 3.59 / 3.19 |
| awfy_bounce | oxiscript-wasmi-nofuel | 161 | 3.51 | 154 | 3.59 / 3.19 |
| awfy_bounce | oxiscript-wasmtime | 121 | 84.8 | 14.2 | 3.59 / 3.19 |
| awfy_bounce | oxiscript-w2c2 | 20.5 | 0.018 | 10.3 | 3709 |
| awfy_bounce | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 8.67 | 2593 |
| awfy_bounce | js-node | 60.7 | - | 12.0 | - |
| awfy_list | oxiscript-wasmi | 201 | 3.77 | 181 | 3.36 / 2.97 |
| awfy_list | oxiscript-wasmi-nofuel | 201 | 3.47 | 178 | 3.36 / 2.97 |
| awfy_list | oxiscript-wasmtime | 121 | 84.4 | 20.1 | 3.36 / 2.97 |
| awfy_list | oxiscript-w2c2 | 20.5 | 0.018 | 12.6 | 3670 |
| awfy_list | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 10.9 | 2572 |
| awfy_list | js-node | 40.6 | - | 1.42 | - |
| awfy_nbody | oxiscript-wasmi | 945 | 3.92 | 931 | 12.5 / 9.33 |
| awfy_nbody | oxiscript-wasmi-nofuel | 924 | 3.59 | 913 | 12.5 / 9.33 |
| awfy_nbody | oxiscript-wasmtime | 181 | 86.1 | 77.2 | 12.5 / 9.33 |
| awfy_nbody | oxiscript-w2c2 | 80.8 | 0.019 | 69.4 | 3633 |
| awfy_nbody | oxiscript-w2c2-unchecked | 60.7 | 0.018 | 46.4 | 2515 |
| awfy_nbody | js-node | 80.8 | - | 31.6 | - |
| awfy_permute | oxiscript-wasmi | 422 | 3.79 | 411 | 3.12 / 2.84 |
| awfy_permute | oxiscript-wasmi-nofuel | 402 | 3.48 | 392 | 3.12 / 2.84 |
| awfy_permute | oxiscript-wasmtime | 141 | 83.9 | 36.1 | 3.12 / 2.84 |
| awfy_permute | oxiscript-w2c2 | 40.6 | 0.018 | 27.9 | 3472 |
| awfy_permute | oxiscript-w2c2-unchecked | 40.6 | 0.018 | 20.8 | 2468 |
| awfy_permute | js-node | 40.7 | - | 9.65 | - |
| awfy_queens | oxiscript-wasmi | 262 | 3.84 | 254 | 4.65 / 3.57 |
| awfy_queens | oxiscript-wasmi-nofuel | 261 | 3.50 | 238 | 4.65 / 3.57 |
| awfy_queens | oxiscript-wasmtime | 121 | 85.0 | 18.2 | 4.65 / 3.57 |
| awfy_queens | oxiscript-w2c2 | 20.5 | 0.019 | 15.2 | 3928 |
| awfy_queens | oxiscript-w2c2-unchecked | 20.5 | 0.017 | 10.9 | 2556 |
| awfy_queens | js-node | 40.7 | - | 9.91 | - |
| awfy_storage | oxiscript-wasmi | 201 | 3.80 | 193 | 3.14 / 2.86 |
| awfy_storage | oxiscript-wasmi-nofuel | 201 | 3.48 | 185 | 3.14 / 2.86 |
| awfy_storage | oxiscript-wasmtime | 121 | 84.2 | 18.1 | 3.14 / 2.86 |
| awfy_storage | oxiscript-w2c2 | 20.5 | 0.019 | 17.0 | 3717 |
| awfy_storage | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 13.1 | 2588 |
| awfy_storage | js-node | 40.6 | - | 5.55 | - |
| awfy_towers | oxiscript-wasmi | 181 | 3.81 | 174 | 3.63 / 3.25 |
| awfy_towers | oxiscript-wasmi-nofuel | 181 | 3.51 | 166 | 3.63 / 3.25 |
| awfy_towers | oxiscript-wasmtime | 121 | 84.9 | 18.9 | 3.63 / 3.25 |
| awfy_towers | oxiscript-w2c2 | 20.5 | 0.018 | 12.1 | 3440 |
| awfy_towers | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 9.56 | 2430 |
| awfy_towers | js-node | 40.6 | - | 4.48 | - |
| awfy_richards | oxiscript-wasmi | 181 | 4.08 | 168 | 6.21 / 5.89 |
| awfy_richards | oxiscript-wasmi-nofuel | 181 | 3.72 | 159 | 6.21 / 5.89 |
| awfy_richards | oxiscript-wasmtime | 121 | 91.4 | 16.9 | 6.21 / 5.89 |
| awfy_richards | oxiscript-w2c2 | 20.5 | 0.018 | 11.2 | 3643 |
| awfy_richards | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 9.30 | 2515 |
| awfy_richards | js-node | 40.6 | - | 7.32 | - |
| awfy_deltablue | oxiscript-wasmi | 322 | 5.00 | 301 | 12.9 / 11.9 |
| awfy_deltablue | oxiscript-wasmi-nofuel | 302 | 4.55 | 283 | 12.9 / 11.9 |
| awfy_deltablue | oxiscript-wasmtime | 141 | 106 | 23.1 | 12.9 / 11.9 |
| awfy_deltablue | oxiscript-w2c2 | 20.5 | 0.088 | 16.7 | 2894 |
| awfy_deltablue | oxiscript-w2c2-unchecked | 20.5 | 0.082 | 12.6 | 1956 |
| awfy_deltablue | js-node | 80.8 | - | 31.5 | - |
| awfy_json | oxiscript-wasmi | 402 | 4.36 | 382 | 7.79 / 7.41 |
| awfy_json | oxiscript-wasmi-nofuel | 382 | 4.00 | 364 | 7.79 / 7.41 |
| awfy_json | oxiscript-wasmtime | 141 | 93.8 | 31.0 | 7.79 / 7.41 |
| awfy_json | oxiscript-w2c2 | 40.6 | 0.087 | 26.7 | 3321 |
| awfy_json | oxiscript-w2c2-unchecked | 40.6 | 0.085 | 20.4 | 2315 |
| awfy_json | js-node | 60.7 | - | 18.3 | - |
| awfy_cd | oxiscript-wasmi | 302 | 6.38 | 278 | 28.6 / 26.2 |
| awfy_cd | oxiscript-wasmi-nofuel | 282 | 5.82 | 265 | 28.6 / 26.2 |
| awfy_cd | oxiscript-wasmtime | 161 | 128 | 20.9 | 28.6 / 26.2 |
| awfy_cd | oxiscript-w2c2 | 20.5 | 0.071 | 15.2 | 3257 |
| awfy_cd | oxiscript-w2c2-unchecked | 20.5 | 0.065 | 12.2 | 2385 |
| awfy_cd | js-node | 60.8 | - | 19.5 | - |
| sort | oxiscript-wasmi | 161 | 3.82 | 153 | 3.36 / 2.96 |
| sort | oxiscript-wasmi-nofuel | 161 | 3.50 | 144 | 3.36 / 2.96 |
| sort | oxiscript-wasmtime | 101 | 84.5 | 9.54 | 3.36 / 2.96 |
| sort | oxiscript-w2c2 | 20.5 | 0.020 | 8.71 | 3799 |
| sort | oxiscript-w2c2-unchecked | 20.5 | 0.019 | 7.60 | 2653 |
| sort | rust-native | 20.5 | 0.000 | 5.03 | - |
| sort | c-gcc | 20.5 | - | 5.14 | 91.9 |
| sort | js-node | 60.7 | - | 17.0 | - |
| map_set | oxiscript-wasmi | 80.7 | 4.26 | 66.9 | 9.28 / 7.63 |
| map_set | oxiscript-wasmi-nofuel | 80.8 | 3.86 | 63.3 | 9.28 / 7.63 |
| map_set | oxiscript-wasmtime | 121 | 92.7 | 8.27 | 9.28 / 7.63 |
| map_set | oxiscript-w2c2 | 20.5 | 0.019 | 5.86 | 3837 |
| map_set | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 4.59 | 2573 |
| map_set | rust-native | 20.5 | 0.000 | 2.37 | - |
| map_set | js-node | 40.6 | - | 9.38 | - |
| string_template | oxiscript-wasmi | 141 | 3.82 | 135 | 3.13 / 2.84 |
| string_template | oxiscript-wasmi-nofuel | 141 | 3.47 | 122 | 3.13 / 2.84 |
| string_template | oxiscript-wasmtime | 101 | 84.8 | 12.0 | 3.13 / 2.84 |
| string_template | oxiscript-w2c2 | 20.5 | 0.019 | 9.83 | 3391 |
| string_template | oxiscript-w2c2-unchecked | 20.5 | 0.019 | 7.03 | 2379 |
| string_template | rust-native | 20.5 | 0.000 | 2.17 | - |
| string_template | c-gcc | 20.5 | - | 1.99 | 79.0 |
| string_template | js-node | 40.5 | - | 8.35 | - |
| json_tokenize | oxiscript-wasmi | 101 | 3.85 | 78.3 | 3.60 / 3.24 |
| json_tokenize | oxiscript-wasmi-nofuel | 80.8 | 3.51 | 71.7 | 3.60 / 3.24 |
| json_tokenize | oxiscript-wasmtime | 101 | 84.9 | 6.51 | 3.60 / 3.24 |
| json_tokenize | oxiscript-w2c2 | 20.5 | 0.018 | 5.74 | 3389 |
| json_tokenize | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 3.82 | 2341 |
| json_tokenize | rust-native | 20.5 | 0.000 | 1.22 | - |
| json_tokenize | c-gcc | 20.5 | - | 1.23 | 108 |
| json_tokenize | js-node | 60.6 | - | 10.7 | - |
| tree | oxiscript-wasmi | 141 | 3.76 | 120 | 3.03 / 2.76 |
| tree | oxiscript-wasmi-nofuel | 121 | 3.44 | 114 | 3.03 / 2.76 |
| tree | oxiscript-wasmtime | 101 | 83.6 | 11.7 | 3.03 / 2.76 |
| tree | oxiscript-w2c2 | 20.5 | 0.020 | 8.93 | 3328 |
| tree | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 7.98 | 2312 |
| tree | rust-native | 20.5 | 0.000 | 5.70 | - |
| tree | c-gcc | 20.5 | - | 4.03 | 141 |
| tree | js-node | 40.6 | - | 7.39 | - |
| matmul | oxiscript-wasmi | 80.7 | 3.82 | 71.5 | 2.96 / 2.66 |
| matmul | oxiscript-wasmi-nofuel | 80.8 | 3.49 | 67.3 | 2.96 / 2.66 |
| matmul | oxiscript-wasmtime | 101 | 84.4 | 5.79 | 2.96 / 2.66 |
| matmul | oxiscript-w2c2 | 20.5 | 0.019 | 2.40 | 3469 |
| matmul | oxiscript-w2c2-unchecked | 20.5 | 0.018 | 1.94 | 2406 |
| matmul | rust-native | 20.5 | 0.000 | 1.02 | - |
| matmul | c-gcc | 20.5 | - | 0.850 | 99.4 |
| matmul | js-node | 40.6 | - | 8.07 | - |

## Memory and size

`peak RSS` = `VmHWM` of the child process (median of invocations; includes the engine itself, so compare Wasm engines with each other and read the others as ceilings). `pages` = Wasm linear memory in 64 KiB pages after one call. `artifact` = `.wasm` file, C executable (unstripped) or JS source.

| workload | engine | peak RSS MiB | Wasm pages | artifact |
|---|---|---:|---:|---|
| awfy_mandelbrot | oxiscript-wasmi | 6.82 | 2 | wasm 73.5 KiB |
| awfy_mandelbrot | oxiscript-wasmi-nofuel | 6.82 | 2 | wasm 73.5 KiB |
| awfy_mandelbrot | oxiscript-wasmtime | 19.4 | 2 | wasm 73.5 KiB |
| awfy_mandelbrot | oxiscript-w2c2 | 2.58 | 2 | executable 4763.9 KiB |
| awfy_mandelbrot | oxiscript-w2c2-unchecked | 2.56 | 2 | executable 4714.5 KiB |
| awfy_mandelbrot | rust-native | 4.08 | - |  - |
| awfy_mandelbrot | c-gcc | 19.6 | - | executable 16.0 KiB |
| awfy_mandelbrot | js-node | 50.7 | - | source 450 B |
| awfy_sieve | oxiscript-wasmi | 7.03 | 3 | wasm 73.2 KiB |
| awfy_sieve | oxiscript-wasmi-nofuel | 7.02 | 3 | wasm 73.2 KiB |
| awfy_sieve | oxiscript-wasmtime | 19.5 | 3 | wasm 73.2 KiB |
| awfy_sieve | oxiscript-w2c2 | 2.66 | 3 | executable 4763.9 KiB |
| awfy_sieve | oxiscript-w2c2-unchecked | 2.63 | 3 | executable 4714.5 KiB |
| awfy_sieve | rust-native | 4.05 | - |  - |
| awfy_sieve | c-gcc | 19.6 | - | executable 16.1 KiB |
| awfy_sieve | js-node | 62.1 | - | source 504 B |
| awfy_bounce | oxiscript-wasmi | 7.04 | 3 | wasm 74.2 KiB |
| awfy_bounce | oxiscript-wasmi-nofuel | 7.02 | 3 | wasm 74.2 KiB |
| awfy_bounce | oxiscript-wasmtime | 19.5 | 3 | wasm 74.2 KiB |
| awfy_bounce | oxiscript-w2c2 | 2.67 | 3 | executable 4764.1 KiB |
| awfy_bounce | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4714.7 KiB |
| awfy_bounce | js-node | 52.4 | - | source 535 B |
| awfy_list | oxiscript-wasmi | 7.06 | 3 | wasm 73.4 KiB |
| awfy_list | oxiscript-wasmi-nofuel | 7.08 | 3 | wasm 73.4 KiB |
| awfy_list | oxiscript-wasmtime | 19.5 | 3 | wasm 73.4 KiB |
| awfy_list | oxiscript-w2c2 | 2.67 | 3 | executable 4764.1 KiB |
| awfy_list | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4714.7 KiB |
| awfy_list | js-node | 50.7 | - | source 533 B |
| awfy_nbody | oxiscript-wasmi | 7.04 | 3 | wasm 77.0 KiB |
| awfy_nbody | oxiscript-wasmi-nofuel | 7.00 | 3 | wasm 77.0 KiB |
| awfy_nbody | oxiscript-wasmtime | 19.5 | 3 | wasm 77.0 KiB |
| awfy_nbody | oxiscript-w2c2 | 2.66 | 3 | executable 4768.4 KiB |
| awfy_nbody | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4718.8 KiB |
| awfy_nbody | js-node | 51.5 | - | source 497 B |
| awfy_permute | oxiscript-wasmi | 7.02 | 3 | wasm 73.4 KiB |
| awfy_permute | oxiscript-wasmi-nofuel | 6.98 | 3 | wasm 73.4 KiB |
| awfy_permute | oxiscript-wasmtime | 19.5 | 3 | wasm 73.4 KiB |
| awfy_permute | oxiscript-w2c2 | 2.67 | 3 | executable 4760.0 KiB |
| awfy_permute | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4714.6 KiB |
| awfy_permute | js-node | 48.7 | - | source 536 B |
| awfy_queens | oxiscript-wasmi | 7.02 | 3 | wasm 74.3 KiB |
| awfy_queens | oxiscript-wasmi-nofuel | 7.05 | 3 | wasm 74.3 KiB |
| awfy_queens | oxiscript-wasmtime | 19.5 | 3 | wasm 74.3 KiB |
| awfy_queens | oxiscript-w2c2 | 2.66 | 3 | executable 4764.1 KiB |
| awfy_queens | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4714.7 KiB |
| awfy_queens | js-node | 51.3 | - | source 541 B |
| awfy_storage | oxiscript-wasmi | 11.3 | 70 | wasm 73.6 KiB |
| awfy_storage | oxiscript-wasmi-nofuel | 11.3 | 70 | wasm 73.6 KiB |
| awfy_storage | oxiscript-wasmtime | 23.6 | 70 | wasm 73.6 KiB |
| awfy_storage | oxiscript-w2c2 | 6.86 | 70 | executable 4764.1 KiB |
| awfy_storage | oxiscript-w2c2-unchecked | 6.82 | 70 | executable 4714.7 KiB |
| awfy_storage | js-node | 65.1 | - | source 536 B |
| awfy_towers | oxiscript-wasmi | 7.13 | 3 | wasm 74.1 KiB |
| awfy_towers | oxiscript-wasmi-nofuel | 7.00 | 3 | wasm 74.1 KiB |
| awfy_towers | oxiscript-wasmtime | 19.5 | 3 | wasm 74.1 KiB |
| awfy_towers | oxiscript-w2c2 | 2.67 | 3 | executable 4764.2 KiB |
| awfy_towers | oxiscript-w2c2-unchecked | 2.63 | 3 | executable 4718.7 KiB |
| awfy_towers | js-node | 49.6 | - | source 535 B |
| awfy_richards | oxiscript-wasmi | 7.05 | 3 | wasm 78.9 KiB |
| awfy_richards | oxiscript-wasmi-nofuel | 7.04 | 3 | wasm 78.9 KiB |
| awfy_richards | oxiscript-wasmtime | 19.7 | 3 | wasm 78.9 KiB |
| awfy_richards | oxiscript-w2c2 | 2.69 | 3 | executable 4772.9 KiB |
| awfy_richards | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4727.4 KiB |
| awfy_richards | js-node | 51.3 | - | source 543 B |
| awfy_deltablue | oxiscript-wasmi | 9.01 | 31 | wasm 91.6 KiB |
| awfy_deltablue | oxiscript-wasmi-nofuel | 9.01 | 31 | wasm 91.6 KiB |
| awfy_deltablue | oxiscript-wasmtime | 21.6 | 31 | wasm 91.6 KiB |
| awfy_deltablue | oxiscript-w2c2 | 4.46 | 31 | executable 4802.1 KiB |
| awfy_deltablue | oxiscript-w2c2-unchecked | 4.40 | 31 | executable 4744.6 KiB |
| awfy_deltablue | js-node | 76.2 | - | source 500 B |
| awfy_json | oxiscript-wasmi | 9.79 | 41 | wasm 106.2 KiB |
| awfy_json | oxiscript-wasmi-nofuel | 9.73 | 41 | wasm 106.2 KiB |
| awfy_json | oxiscript-wasmtime | 22.2 | 41 | wasm 106.2 KiB |
| awfy_json | oxiscript-w2c2 | 5.11 | 41 | executable 4805.4 KiB |
| awfy_json | oxiscript-w2c2-unchecked | 5.04 | 41 | executable 4755.9 KiB |
| awfy_json | js-node | 68.3 | - | source 655 B |
| awfy_cd | oxiscript-wasmi | 8.53 | 21 | wasm 126.2 KiB |
| awfy_cd | oxiscript-wasmi-nofuel | 8.52 | 21 | wasm 126.2 KiB |
| awfy_cd | oxiscript-wasmtime | 21.8 | 21 | wasm 126.2 KiB |
| awfy_cd | oxiscript-w2c2 | 3.86 | 21 | executable 4837.0 KiB |
| awfy_cd | oxiscript-w2c2-unchecked | 3.81 | 21 | executable 4775.2 KiB |
| awfy_cd | js-node | 57.3 | - | source 540 B |
| sort | oxiscript-wasmi | 7.89 | 15 | wasm 74.3 KiB |
| sort | oxiscript-wasmi-nofuel | 7.90 | 15 | wasm 74.3 KiB |
| sort | oxiscript-wasmtime | 20.1 | 15 | wasm 74.3 KiB |
| sort | oxiscript-w2c2 | 3.44 | 15 | executable 4764.0 KiB |
| sort | oxiscript-w2c2-unchecked | 3.38 | 15 | executable 4714.5 KiB |
| sort | rust-native | 4.20 | - |  - |
| sort | c-gcc | 19.6 | - | executable 16.1 KiB |
| sort | js-node | 60.4 | - | source 842 B |
| map_set | oxiscript-wasmi | 8.60 | 25 | wasm 82.0 KiB |
| map_set | oxiscript-wasmi-nofuel | 8.48 | 25 | wasm 82.0 KiB |
| map_set | oxiscript-wasmtime | 20.9 | 25 | wasm 82.0 KiB |
| map_set | oxiscript-w2c2 | 4.05 | 25 | executable 4776.6 KiB |
| map_set | oxiscript-w2c2-unchecked | 4.01 | 25 | executable 4723.1 KiB |
| map_set | rust-native | 4.44 | - |  - |
| map_set | js-node | 66.2 | - | source 677 B |
| string_template | oxiscript-wasmi | 7.00 | 3 | wasm 74.5 KiB |
| string_template | oxiscript-wasmi-nofuel | 7.04 | 3 | wasm 74.5 KiB |
| string_template | oxiscript-wasmtime | 19.5 | 3 | wasm 74.5 KiB |
| string_template | oxiscript-w2c2 | 2.67 | 3 | executable 4764.0 KiB |
| string_template | oxiscript-w2c2-unchecked | 2.62 | 3 | executable 4714.6 KiB |
| string_template | rust-native | 4.12 | - |  - |
| string_template | c-gcc | 19.6 | - | executable 16.2 KiB |
| string_template | js-node | 66.4 | - | source 480 B |
| json_tokenize | oxiscript-wasmi | 8.36 | 23 | wasm 75.2 KiB |
| json_tokenize | oxiscript-wasmi-nofuel | 8.34 | 23 | wasm 75.2 KiB |
| json_tokenize | oxiscript-wasmtime | 20.5 | 23 | wasm 75.2 KiB |
| json_tokenize | oxiscript-w2c2 | 3.92 | 23 | executable 4764.0 KiB |
| json_tokenize | oxiscript-w2c2-unchecked | 3.88 | 23 | executable 4714.6 KiB |
| json_tokenize | rust-native | 4.42 | - |  - |
| json_tokenize | c-gcc | 19.6 | - | executable 16.1 KiB |
| json_tokenize | js-node | 71.3 | - | source 1641 B |
| tree | oxiscript-wasmi | 9.60 | 43 | wasm 73.2 KiB |
| tree | oxiscript-wasmi-nofuel | 9.60 | 43 | wasm 73.2 KiB |
| tree | oxiscript-wasmtime | 22.0 | 43 | wasm 73.2 KiB |
| tree | oxiscript-w2c2 | 5.18 | 43 | executable 4764.0 KiB |
| tree | oxiscript-w2c2-unchecked | 5.14 | 43 | executable 4714.6 KiB |
| tree | rust-native | 4.30 | - |  - |
| tree | c-gcc | 19.6 | - | executable 20.1 KiB |
| tree | js-node | 81.6 | - | source 490 B |
| matmul | oxiscript-wasmi | 7.75 | 13 | wasm 73.9 KiB |
| matmul | oxiscript-wasmi-nofuel | 7.74 | 13 | wasm 73.9 KiB |
| matmul | oxiscript-wasmtime | 20.0 | 13 | wasm 73.9 KiB |
| matmul | oxiscript-w2c2 | 3.29 | 13 | executable 4763.9 KiB |
| matmul | oxiscript-w2c2-unchecked | 3.25 | 13 | executable 4714.5 KiB |
| matmul | rust-native | 4.19 | - |  - |
| matmul | c-gcc | 19.6 | - | executable 16.1 KiB |
| matmul | js-node | 67.9 | - | source 604 B |

## Not measured yet (TODO, nothing here is faked)

- `oxiscript-w2c2*` rows (slice 1 of 8.2b): wall time only, no fuel (no engine metering; budget checks are slice 2, R3-166); `oxiscript-w2c2` is built with `W2C2_RUNTIME_CHECKS=1` (memory/table/call checks, trap parity with wasmi), `-unchecked` without them (not safe for untrusted code); both `cc -O2 -ffp-contract=off`; Wasmtime AOT, wasm-opt, Raspberry Pi and micro targets are still open.
- wasmi executed-op count (diagnostic mode of R11).
- Warm-up changepoint classification (Barrett et al.): only a first-third versus last-third drift check is done.
- R15 release sample sizes (10 invocations), controlled DVFS, isolated core, live-object count after cycle collection, PSS.
- Rust, Go, AssemblyScript, Python and Lua twins beyond the Rust baseline; browser and boards; the `peak` track.
- Per-language verification by a second reviewer (section 4.3 of the methodology); the twins here are written by one author.

See `docs/bench/oxiperf.md` for what each column means and for the claims policy (no website claims from a harness run).
