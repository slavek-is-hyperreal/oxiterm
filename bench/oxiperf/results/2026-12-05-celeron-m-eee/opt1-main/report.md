# OxiPerf report: opt1-main

**Suite: 8.Bench part 2 (cross-language suite), v0 subset: unfrozen dev report, gated on owner approval Q-OP-1.**

**Not publishable.** dev tier: fewer invocations than R15 (10), no controlled DVFS, no isolated core; harness output, not a frozen report Tier `ci`; harness version 0.0.5.

**OxiScript runtime mode measured: `linked`** (`linked` = the real runtime `oxiscript-rc`: reference counting, freed memory is reused; reports up to 2026-12-01 said `stub` here by mistake: once 8.M-link merged, the default lowering already linked the real runtime).

Checksums: **all executors agree on every workload**.

## Machine

| | |
|---|---|
| CPU | Intel(R) Celeron(R) M processor          900MHz |
| Logical CPUs / RAM | 1 / 989 MiB |
| OS | Linux version 5.10.224-antix.1-486-smp |
| Governor / turbo disabled | null / null |
| Pinned core | null |
| Uncontrolled DVFS | true |
| Load average at start / end | 0.490 / 1.01 |
| Git commit | null (dirty: false) |
| Plan | fixed: 5 invocations x 4 iterations per cell; 1 warm-up calls, at least 10.0 ms per timed iteration; per-cell counts in manifest.json |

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
| lib_levenshtein | lib | levenshtein port vs fastest-levenshtein | base | 100 | string pairs (100 to 999 bytes each) for distance(), one closest() per 8 pairs |
| lib_base64 | lib | base64 port vs base64-js | base | 20 | 12 KiB chunks, each encoded and decoded |
| lib_hex | lib | hex port vs hex-lite | base | 15 | 8 KiB chunks, each encoded and decoded |
| lib_color | lib | color port vs color-convert | base | 3000 | colours (10 conversions each) |
| lib_semver | lib | semver port vs semver | base | 400 | version strings (parse, compare, diff, inc, then sort) |
| lib_duration | lib | duration port vs iso8601-duration | base | 2000 | ISO 8601 duration strings (parse, end, toSeconds) |
| lib_stackblur | lib | stackblur port vs stackblur-canvas | base | 1 | blur passes of radius 12 over a 512x384 RGBA image |

`origin awfy` = Are We Fast Yet: the JavaScript twin is the **upstream file, vendored verbatim at a pinned commit** (`upstream/PIN`; Richards and DeltaBlue are fetched at run time from the same pinned commit instead, their licence is not verified); the Rust, C and OxiScript twins are our ports of the same algorithm because no upstream port exists (so they are not independent of the OxiScript author). `origin own` = our own workload, every twin written here, **reported separately and never a headline**. `origin lib` = a std-preview port (8.S5) against the **original JavaScript library** it was ported from: the OxiScript twin is the port as it ships, the `js-node` twin runs the original (vendored under `std-preview/<port>/upstream/`) on the same deterministic input; reported in its own section (ratio to `js-node`), has no `rust-native` row and no geomean group. `base` = identical algorithm in every language (sources in `bench/oxiperf/suites/<id>/`); `stdlib` = each language's built-in hash map/set (the C row is absent: C has none). Every executor returns a u32 checksum and all must agree.
## Tools

| Tool | Version | Flags |
|---|---|---|
| gcc | gcc (Debian 12.2.0-14+deb12u1) 12.2.0 | -O2 -ffp-contract=off -DNDEBUG |
| node | - |  |
| oxiscript | 0.0.5 |  |
| rustc | - | cargo release profile: opt-level=3, codegen-units=16, no LTO, panic=unwind |
| w2c2 | available | cc -O2 -ffp-contract=off -fno-strict-aliasing, -DW2C2_RUNTIME_CHECKS=1 for oxiscript-w2c2 (not for -unchecked); w2c2 -f 150 |
| wasmi | - |  |
| wasmtime | - | Engine::default() (Cranelift, opt_level speed), module compiled once per process |

## Wall time (warm, steady state)

Median over all measured iterations of all invocations, 95% hierarchical bootstrap interval of the median (10000 resamples), p95, and the ratio to `rust-native` with its interval. `verdict` follows R18: a difference counts only if the interval excludes 1.0 and the point estimate is at least 10% away. `n` is the problem size. Fuel is wasmi's deterministic metering and is **not** comparable across engines.

| workload (origin, track, n) | engine | median ms | 95% CI ms | p95 ms | vs rust-native | verdict | fuel | warm-up drift |
|---|---|---:|---|---:|---|---|---:|---|
| awfy_mandelbrot (awfy, base, 500) | oxiscript-wasmi | 13639 | 13614 to 13695 | 14044 | 53.77x [53.56, 54.00] | slower | 1788286380 | too_few_iterations |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-wasmi-nofuel | 12762 | 12730 to 12866 | 13226 | 50.31x [50.08, 50.72] | slower | - | too_few_iterations |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-w2c2 | 245 | 245 to 249 | 265 | 0.97x [0.96, 0.98] | parity / within noise | - | too_few_iterations |
| awfy_mandelbrot (awfy, base, 500) | oxiscript-w2c2-unchecked | 246 | 246 to 254 | 266 | 0.97x [0.97, 1.00] | parity / within noise | - | too_few_iterations |
| awfy_mandelbrot (awfy, base, 500) | rust-native | 254 | 253 to 255 | 274 | baseline | - | - | too_few_iterations |
| awfy_mandelbrot (awfy, base, 500) | c-gcc | 247 | 246 to 247 | 267 | 0.97x [0.97, 0.97] | parity / within noise | - | too_few_iterations |
| awfy_sieve (awfy, base, 500) | oxiscript-wasmi | 7422 | 7401 to 7457 | 7517 | 146.53x [146.06, 147.23] | slower | 621832136 | too_few_iterations |
| awfy_sieve (awfy, base, 500) | oxiscript-wasmi-nofuel | 7492 | 7479 to 7604 | 7892 | 147.92x [147.61, 150.13] | slower | - | too_few_iterations |
| awfy_sieve (awfy, base, 500) | oxiscript-w2c2 | 198 | 197 to 201 | 218 | 3.91x [3.89, 3.98] | slower | - | too_few_iterations |
| awfy_sieve (awfy, base, 500) | oxiscript-w2c2-unchecked | 120 | 120 to 121 | 140 | 2.37x [2.37, 2.38] | slower | - | too_few_iterations |
| awfy_sieve (awfy, base, 500) | rust-native | 50.6 | 50.6 to 50.7 | 51.9 | baseline | - | - | too_few_iterations |
| awfy_sieve (awfy, base, 500) | c-gcc | 30.8 | 30.7 to 31.0 | 31.0 | 0.61x [0.61, 0.61] | faster | - | too_few_iterations |
| awfy_bounce (awfy, base, 150) | oxiscript-wasmi | 3486 | 3472 to 3505 | 3532 | - | - | 205772100 | too_few_iterations |
| awfy_bounce (awfy, base, 150) | oxiscript-wasmi-nofuel | 3249 | 3226 to 3262 | 3299 | - | - | - | too_few_iterations |
| awfy_bounce (awfy, base, 150) | oxiscript-w2c2 | 198 | 197 to 200 | 219 | - | - | - | too_few_iterations |
| awfy_bounce (awfy, base, 150) | oxiscript-w2c2-unchecked | 108 | 108 to 108 | 129 | - | - | - | too_few_iterations |
| awfy_list (awfy, base, 15) | oxiscript-wasmi | 3765 | 3710 to 3788 | 3837 | - | - | 243881037 | too_few_iterations |
| awfy_list (awfy, base, 15) | oxiscript-wasmi-nofuel | 3453 | 3413 to 3495 | 3518 | - | - | - | too_few_iterations |
| awfy_list (awfy, base, 15) | oxiscript-w2c2 | 273 | 273 to 276 | 294 | - | - | - | too_few_iterations |
| awfy_list (awfy, base, 15) | oxiscript-w2c2-unchecked | 182 | 182 to 184 | 201 | - | - | - | too_few_iterations |
| awfy_nbody (awfy, base, 250000) | oxiscript-wasmi | 15272 | 15217 to 15307 | 15603 | - | - | 994776001 | too_few_iterations |
| awfy_nbody (awfy, base, 250000) | oxiscript-wasmi-nofuel | 14730 | 14705 to 14800 | 14910 | - | - | - | too_few_iterations |
| awfy_nbody (awfy, base, 250000) | oxiscript-w2c2 | 1182 | 1178 to 1193 | 1222 | - | - | - | too_few_iterations |
| awfy_nbody (awfy, base, 250000) | oxiscript-w2c2-unchecked | 613 | 593 to 630 | 634 | - | - | - | too_few_iterations |
| awfy_permute (awfy, base, 150) | oxiscript-wasmi | 3119 | 3105 to 3125 | 3148 | - | - | 207996326 | too_few_iterations |
| awfy_permute (awfy, base, 150) | oxiscript-wasmi-nofuel | 3044 | 3027 to 3064 | 3118 | - | - | - | too_few_iterations |
| awfy_permute (awfy, base, 150) | oxiscript-w2c2 | 201 | 198 to 205 | 223 | - | - | - | too_few_iterations |
| awfy_permute (awfy, base, 150) | oxiscript-w2c2-unchecked | 130 | 127 to 133 | 153 | - | - | - | too_few_iterations |
| awfy_queens (awfy, base, 150) | oxiscript-wasmi | 2846 | 2840 to 2854 | 2865 | - | - | 220778558 | too_few_iterations |
| awfy_queens (awfy, base, 150) | oxiscript-wasmi-nofuel | 2671 | 2657 to 2681 | 2690 | - | - | - | too_few_iterations |
| awfy_queens (awfy, base, 150) | oxiscript-w2c2 | 214 | 214 to 217 | 235 | - | - | - | too_few_iterations |
| awfy_queens (awfy, base, 150) | oxiscript-w2c2-unchecked | 119 | 118 to 119 | 144 | - | - | - | too_few_iterations |
| awfy_storage (awfy, base, 13) | oxiscript-wasmi | 4413 | 4401 to 4437 | 4587 | - | - | 264113154 | too_few_iterations |
| awfy_storage (awfy, base, 13) | oxiscript-wasmi-nofuel | 4143 | 4111 to 4157 | 4245 | - | - | - | too_few_iterations |
| awfy_storage (awfy, base, 13) | oxiscript-w2c2 | 273 | 273 to 285 | 296 | - | - | - | too_few_iterations |
| awfy_storage (awfy, base, 13) | oxiscript-w2c2-unchecked | 150 | 150 to 151 | 170 | - | - | - | too_few_iterations |
| awfy_towers (awfy, base, 20) | oxiscript-wasmi | 3503 | 3468 to 3528 | 3536 | - | - | 223663502 | too_few_iterations |
| awfy_towers (awfy, base, 20) | oxiscript-wasmi-nofuel | 3246 | 3235 to 3292 | 3650 | - | - | - | too_few_iterations |
| awfy_towers (awfy, base, 20) | oxiscript-w2c2 | 245 | 244 to 249 | 265 | - | - | - | too_few_iterations |
| awfy_towers (awfy, base, 20) | oxiscript-w2c2-unchecked | 153 | 152 to 156 | 173 | - | - | - | too_few_iterations |
| awfy_richards (awfy, base, 1) | oxiscript-wasmi | 3042 | 3030 to 3064 | 3075 | - | - | 196796845 | too_few_iterations |
| awfy_richards (awfy, base, 1) | oxiscript-wasmi-nofuel | 2788 | 2773 to 2808 | 2818 | - | - | - | too_few_iterations |
| awfy_richards (awfy, base, 1) | oxiscript-w2c2 | 226 | 225 to 227 | 246 | - | - | - | too_few_iterations |
| awfy_richards (awfy, base, 1) | oxiscript-w2c2-unchecked | 137 | 136 to 139 | 157 | - | - | - | too_few_iterations |
| awfy_deltablue (awfy, base, 2000) | oxiscript-wasmi | 5465 | 5452 to 5488 | 5636 | - | - | 311214339 | too_few_iterations |
| awfy_deltablue (awfy, base, 2000) | oxiscript-wasmi-nofuel | 5108 | 5091 to 5117 | 5215 | - | - | - | too_few_iterations |
| awfy_deltablue (awfy, base, 2000) | oxiscript-w2c2 | 344 | 342 to 362 | 363 | - | - | - | too_few_iterations |
| awfy_deltablue (awfy, base, 2000) | oxiscript-w2c2-unchecked | 199 | 197 to 203 | 219 | - | - | - | too_few_iterations |
| awfy_json (awfy, base, 10) | oxiscript-wasmi | 5150 | 5143 to 5160 | 5265 | - | - | 313996606 | too_few_iterations |
| awfy_json (awfy, base, 10) | oxiscript-wasmi-nofuel | 4874 | 4861 to 4885 | 5266 | - | - | - | too_few_iterations |
| awfy_json (awfy, base, 10) | oxiscript-w2c2 | 368 | 367 to 388 | 389 | - | - | - | too_few_iterations |
| awfy_json (awfy, base, 10) | oxiscript-w2c2-unchecked | 183 | 183 to 184 | 204 | - | - | - | too_few_iterations |
| awfy_cd (awfy, base, 10) | oxiscript-wasmi | 4454 | 4446 to 4464 | 4538 | - | - | 227725300 | too_few_iterations |
| awfy_cd (awfy, base, 10) | oxiscript-wasmi-nofuel | 4162 | 4150 to 4165 | 4238 | - | - | - | too_few_iterations |
| awfy_cd (awfy, base, 10) | oxiscript-w2c2 | 264 | 264 to 276 | 291 | - | - | - | too_few_iterations |
| awfy_cd (awfy, base, 10) | oxiscript-w2c2-unchecked | 172 | 171 to 182 | 192 | - | - | - | too_few_iterations |
| sort (own, base, 60000) | oxiscript-wasmi | 2596 | 2576 to 2612 | 2619 | 73.34x [72.72, 73.94] | slower | 206201739 | too_few_iterations |
| sort (own, base, 60000) | oxiscript-wasmi-nofuel | 2483 | 2473 to 2490 | 2508 | 70.15x [69.81, 70.58] | slower | - | too_few_iterations |
| sort (own, base, 60000) | oxiscript-w2c2 | 147 | 146 to 147 | 150 | 4.14x [4.13, 4.17] | slower | - | too_few_iterations |
| sort (own, base, 60000) | oxiscript-w2c2-unchecked | 52.3 | 52.2 to 53.0 | 73.2 | 1.48x [1.47, 1.50] | slower | - | too_few_iterations |
| sort (own, base, 60000) | rust-native | 35.4 | 35.2 to 35.5 | 35.6 | baseline | - | - | too_few_iterations |
| sort (own, base, 60000) | c-gcc | 24.6 | 24.4 to 24.8 | 26.9 | 0.70x [0.69, 0.70] | faster | - | too_few_iterations |
| map_set (own, stdlib, 20000) | oxiscript-wasmi | 1012 | 1010 to 1018 | 1193 | 27.07x [26.85, 27.21] | slower | 75394134 | too_few_iterations |
| map_set (own, stdlib, 20000) | oxiscript-wasmi-nofuel | 963 | 945 to 964 | 966 | 25.75x [25.20, 25.82] | slower | - | too_few_iterations |
| map_set (own, stdlib, 20000) | oxiscript-w2c2 | 77.6 | 77.1 to 79.8 | 81.3 | 2.07x [2.05, 2.13] | slower | - | too_few_iterations |
| map_set (own, stdlib, 20000) | oxiscript-w2c2-unchecked | 46.0 | 45.3 to 47.6 | 49.0 | 1.23x [1.21, 1.27] | slower | - | too_few_iterations |
| map_set (own, stdlib, 20000) | rust-native | 37.4 | 37.3 to 37.7 | 39.0 | baseline | - | - | too_few_iterations |
| string_template (own, base, 12000) | oxiscript-wasmi | 2139 | 2133 to 2163 | 2217 | 67.40x [67.01, 68.27] | slower | 166451779 | too_few_iterations |
| string_template (own, base, 12000) | oxiscript-wasmi-nofuel | 2018 | 2015 to 2021 | 2044 | 63.59x [63.22, 63.89] | slower | - | too_few_iterations |
| string_template (own, base, 12000) | oxiscript-w2c2 | 162 | 162 to 165 | 188 | 5.11x [5.08, 5.21] | slower | - | too_few_iterations |
| string_template (own, base, 12000) | oxiscript-w2c2-unchecked | 82.7 | 82.5 to 132 | 162 | 2.61x [2.59, 4.14] | slower | - | too_few_iterations |
| string_template (own, base, 12000) | rust-native | 31.7 | 31.6 to 31.9 | 52.1 | baseline | - | - | too_few_iterations |
| string_template (own, base, 12000) | c-gcc | 25.3 | 25.1 to 25.4 | 25.5 | 0.80x [0.79, 0.80] | faster | - | too_few_iterations |
| json_tokenize (own, base, 6000) | oxiscript-wasmi | 1600 | 1585 to 1604 | 1614 | 163.58x [161.95, 164.84] | slower | 116624865 | too_few_iterations |
| json_tokenize (own, base, 6000) | oxiscript-wasmi-nofuel | 1543 | 1529 to 1548 | 1612 | 157.77x [156.15, 159.08] | slower | - | too_few_iterations |
| json_tokenize (own, base, 6000) | oxiscript-w2c2 | 98.3 | 98.1 to 98.5 | 119 | 10.05x [10.00, 10.13] | slower | - | too_few_iterations |
| json_tokenize (own, base, 6000) | oxiscript-w2c2-unchecked | 45.9 | 45.7 to 46.1 | 47.0 | 4.69x [4.67, 4.73] | slower | - | too_few_iterations |
| json_tokenize (own, base, 6000) | rust-native | 9.78 | 9.71 to 9.81 | 9.92 | baseline | - | - | too_few_iterations |
| json_tokenize (own, base, 6000) | c-gcc | 8.84 | 8.80 to 8.91 | 8.98 | 0.90x [0.90, 0.91] | parity / within noise | - | too_few_iterations |
| tree (own, base, 13) | oxiscript-wasmi | 2410 | 2397 to 2421 | 2501 | 69.45x [62.17, 70.14] | slower | 146485800 | too_few_iterations |
| tree (own, base, 13) | oxiscript-wasmi-nofuel | 2274 | 2266 to 2287 | 2300 | 65.52x [58.74, 66.13] | slower | - | too_few_iterations |
| tree (own, base, 13) | oxiscript-w2c2 | 137 | 136 to 147 | 170 | 3.94x [3.53, 4.21] | slower | - | too_few_iterations |
| tree (own, base, 13) | oxiscript-w2c2-unchecked | 86.0 | 85.6 to 86.0 | 87.6 | 2.48x [2.22, 2.50] | slower | - | too_few_iterations |
| tree (own, base, 13) | rust-native | 34.7 | 34.4 to 38.7 | 51.9 | baseline | - | - | too_few_iterations |
| tree (own, base, 13) | c-gcc | 24.3 | 24.1 to 24.7 | 24.8 | 0.70x [0.63, 0.71] | faster | - | too_few_iterations |
| matmul (own, base, 100) | oxiscript-wasmi | 2075 | 2073 to 2080 | 2099 | 222.07x [127.41, 228.37] | slower | 156186996 | too_few_iterations |
| matmul (own, base, 100) | oxiscript-wasmi-nofuel | 2048 | 2043 to 2051 | 2053 | 219.20x [125.67, 225.29] | slower | - | too_few_iterations |
| matmul (own, base, 100) | oxiscript-w2c2 | 55.2 | 54.8 to 56.4 | 75.8 | 5.91x [3.45, 6.18] | slower | - | too_few_iterations |
| matmul (own, base, 100) | oxiscript-w2c2-unchecked | 30.4 | 30.3 to 30.6 | 30.7 | 3.26x [1.87, 3.35] | slower | - | too_few_iterations |
| matmul (own, base, 100) | rust-native | 9.34 | 9.10 to 16.3 | 24.7 | baseline | - | - | too_few_iterations |
| matmul (own, base, 100) | c-gcc | 6.17 | 6.07 to 6.23 | 7.03 | 0.66x [0.38, 0.68] | faster | - | too_few_iterations |
| lib_levenshtein (lib, base, 100) | oxiscript-wasmi | 4296 | 4193 to 4313 | 4438 | - | - | 362911816 | too_few_iterations |
| lib_levenshtein (lib, base, 100) | oxiscript-wasmi-nofuel | 4295 | 4278 to 4306 | 4370 | - | - | - | too_few_iterations |
| lib_levenshtein (lib, base, 100) | oxiscript-w2c2 | 188 | 188 to 189 | 208 | - | - | - | too_few_iterations |
| lib_levenshtein (lib, base, 100) | oxiscript-w2c2-unchecked | 76.1 | 76.0 to 76.3 | 96.4 | - | - | - | too_few_iterations |
| lib_base64 (lib, base, 20) | oxiscript-wasmi | 5435 | 5413 to 5478 | 5688 | - | - | 445475532 | too_few_iterations |
| lib_base64 (lib, base, 20) | oxiscript-wasmi-nofuel | 5135 | 5127 to 5160 | 5210 | - | - | - | too_few_iterations |
| lib_base64 (lib, base, 20) | oxiscript-w2c2 | 370 | 367 to 389 | 392 | - | - | - | too_few_iterations |
| lib_base64 (lib, base, 20) | oxiscript-w2c2-unchecked | 184 | 183 to 185 | 204 | - | - | - | too_few_iterations |
| lib_hex (lib, base, 15) | oxiscript-wasmi | 6406 | 6394 to 6437 | 6538 | - | - | 532320454 | too_few_iterations |
| lib_hex (lib, base, 15) | oxiscript-wasmi-nofuel | 6058 | 6048 to 6123 | 6465 | - | - | - | too_few_iterations |
| lib_hex (lib, base, 15) | oxiscript-w2c2 | 436 | 435 to 455 | 459 | - | - | - | too_few_iterations |
| lib_hex (lib, base, 15) | oxiscript-w2c2-unchecked | 208 | 208 to 213 | 229 | - | - | - | too_few_iterations |
| lib_color (lib, base, 3000) | oxiscript-wasmi | 1663 | 1655 to 1672 | 1676 | - | - | 115555530 | too_few_iterations |
| lib_color (lib, base, 3000) | oxiscript-wasmi-nofuel | 1569 | 1556 to 1576 | 1587 | - | - | - | too_few_iterations |
| lib_color (lib, base, 3000) | oxiscript-w2c2 | 116 | 116 to 117 | 136 | - | - | - | too_few_iterations |
| lib_color (lib, base, 3000) | oxiscript-w2c2-unchecked | 71.4 | 71.2 to 71.8 | 91.5 | - | - | - | too_few_iterations |
| lib_semver (lib, base, 400) | oxiscript-wasmi | 1851 | 1848 to 1861 | 1952 | - | - | 155090045 | too_few_iterations |
| lib_semver (lib, base, 400) | oxiscript-wasmi-nofuel | 1749 | 1743 to 1754 | 1762 | - | - | - | too_few_iterations |
| lib_semver (lib, base, 400) | oxiscript-w2c2 | 129 | 129 to 131 | 150 | - | - | - | too_few_iterations |
| lib_semver (lib, base, 400) | oxiscript-w2c2-unchecked | 63.2 | 62.8 to 63.4 | 64.4 | - | - | - | too_few_iterations |
| lib_duration (lib, base, 2000) | oxiscript-wasmi | 2118 | 2113 to 2121 | 2136 | - | - | 151178605 | too_few_iterations |
| lib_duration (lib, base, 2000) | oxiscript-wasmi-nofuel | 2008 | 2002 to 2012 | 2106 | - | - | - | too_few_iterations |
| lib_duration (lib, base, 2000) | oxiscript-w2c2 | 185 | 184 to 188 | 205 | - | - | - | too_few_iterations |
| lib_duration (lib, base, 2000) | oxiscript-w2c2-unchecked | 113 | 113 to 113 | 134 | - | - | - | too_few_iterations |

Geometric mean of the ratio to `rust-native` **per origin group** (`awfy` is the only candidate for a headline, `own` is a separate labelled number; both only mean something next to the table above; min and max are the extremes):

| origin | engine | benchmarks | geomean | min | max |
|---|---|---:|---:|---:|---:|
| awfy | c-gcc | 2 | 0.769x | 0.608x | 0.972x |
| awfy | oxiscript-w2c2 | 2 | 1.94x | 0.967x | 3.91x |
| awfy | oxiscript-w2c2-unchecked | 2 | 1.52x | 0.969x | 2.37x |
| awfy | oxiscript-wasmi | 2 | 88.8x | 53.8x | 147x |
| awfy | oxiscript-wasmi-nofuel | 2 | 86.3x | 50.3x | 148x |
| own | c-gcc | 5 | 0.747x | 0.661x | 0.904x |
| own | oxiscript-w2c2 | 6 | 4.66x | 2.07x | 10.0x |
| own | oxiscript-w2c2-unchecked | 6 | 2.37x | 1.23x | 4.69x |
| own | oxiscript-wasmi | 6 | 83.4x | 27.1x | 222x |
| own | oxiscript-wasmi-nofuel | 6 | 79.9x | 25.8x | 219x |

## Cost of fuel metering (D-50)

`oxiscript-wasmi` over `oxiscript-wasmi-nofuel` (the same engine built without fuel metering; measurement only, never a runtime mode). Both rows use the same plain call path (no wall-clock slicing: `call_wall_micros` is 0), so the ratio is the cost of metering alone. Median ratio of the pooled iteration medians, no interval: use it to see the size, not to rank. D-50 keeps fuel always on if the overhead is below about 3%.

| workload | wasmi ms | wasmi without fuel ms | metered / unmetered |
|---|---:|---:|---:|
| awfy_mandelbrot | 13639 | 12762 | 1.069x |
| awfy_sieve | 7422 | 7492 | 0.991x |
| awfy_bounce | 3486 | 3249 | 1.073x |
| awfy_list | 3765 | 3453 | 1.090x |
| awfy_nbody | 15272 | 14730 | 1.037x |
| awfy_permute | 3119 | 3044 | 1.024x |
| awfy_queens | 2846 | 2671 | 1.066x |
| awfy_storage | 4413 | 4143 | 1.065x |
| awfy_towers | 3503 | 3246 | 1.079x |
| awfy_richards | 3042 | 2788 | 1.091x |
| awfy_deltablue | 5465 | 5108 | 1.070x |
| awfy_json | 5150 | 4874 | 1.057x |
| awfy_cd | 4454 | 4162 | 1.070x |
| sort | 2596 | 2483 | 1.045x |
| map_set | 1012 | 963 | 1.051x |
| string_template | 2139 | 2018 | 1.060x |
| json_tokenize | 1600 | 1543 | 1.037x |
| tree | 2410 | 2274 | 1.060x |
| matmul | 2075 | 2048 | 1.013x |
| lib_levenshtein | 4296 | 4295 | 1.000x |
| lib_base64 | 5435 | 5135 | 1.059x |
| lib_hex | 6406 | 6058 | 1.057x |
| lib_color | 1663 | 1569 | 1.060x |
| lib_semver | 1851 | 1749 | 1.059x |
| lib_duration | 2118 | 2008 | 1.055x |

Geometric mean over 25 workloads: 1.053x.

## Startup and compile latency

`cold process` = spawn to exit of a child that only runs the workload once (process start, engine start, load, first call). `load` = module load, validation/translation or compile, and instantiation of the first instance (Wasm engines). `first call` = the cold first execution. `compile` = source to artifact (OxiScript: in-process check, lowering, codegen and validation, median of 6 after a first call; C: gcc best of 3 with link; JS and the Rust baseline have no ahead-of-time step here).

| workload | engine | cold process ms | load ms | first call ms | compile ms (first / median) |
|---|---|---:|---:|---:|---|
| awfy_mandelbrot | oxiscript-wasmi | 13747 | 35.8 | 13659 | 40.6 / 24.8 |
| awfy_mandelbrot | oxiscript-wasmi-nofuel | 12796 | 32.0 | 12744 | 40.6 / 24.8 |
| awfy_mandelbrot | oxiscript-w2c2 | 283 | 0.096 | 265 | 44769 |
| awfy_mandelbrot | oxiscript-w2c2-unchecked | 262 | 0.097 | 246 | 26169 |
| awfy_mandelbrot | rust-native | 262 | 0.003 | 254 | - |
| awfy_mandelbrot | c-gcc | 262 | - | 247 | 620 |
| awfy_sieve | oxiscript-wasmi | 7471 | 35.7 | 7419 | 22.3 / 22.2 |
| awfy_sieve | oxiscript-wasmi-nofuel | 7615 | 32.0 | 7568 | 22.3 / 22.2 |
| awfy_sieve | oxiscript-w2c2 | 222 | 0.097 | 198 | 44693 |
| awfy_sieve | oxiscript-w2c2-unchecked | 142 | 0.099 | 121 | 26312 |
| awfy_sieve | rust-native | 61.2 | 0.003 | 51.1 | - |
| awfy_sieve | c-gcc | 41.0 | - | 31.1 | 609 |
| awfy_bounce | oxiscript-wasmi | 3525 | 36.4 | 3470 | 29.9 / 29.7 |
| awfy_bounce | oxiscript-wasmi-nofuel | 3300 | 32.6 | 3247 | 29.9 / 29.7 |
| awfy_bounce | oxiscript-w2c2 | 222 | 0.108 | 198 | 45699 |
| awfy_bounce | oxiscript-w2c2-unchecked | 121 | 0.104 | 108 | 26762 |
| awfy_list | oxiscript-wasmi | 3859 | 36.1 | 3781 | 27.5 / 27.4 |
| awfy_list | oxiscript-wasmi-nofuel | 3545 | 32.4 | 3489 | 27.5 / 27.4 |
| awfy_list | oxiscript-w2c2 | 282 | 0.098 | 273 | 45606 |
| awfy_list | oxiscript-w2c2-unchecked | 202 | 0.098 | 183 | 26729 |
| awfy_nbody | oxiscript-wasmi | 15319 | 37.5 | 15270 | 113 / 107 |
| awfy_nbody | oxiscript-wasmi-nofuel | 14775 | 33.4 | 14729 | 113 / 107 |
| awfy_nbody | oxiscript-w2c2 | 1189 | 0.106 | 1181 | 46473 |
| awfy_nbody | oxiscript-w2c2-unchecked | 627 | 0.096 | 613 | 27382 |
| awfy_permute | oxiscript-wasmi | 3199 | 36.2 | 3137 | 24.8 / 24.7 |
| awfy_permute | oxiscript-wasmi-nofuel | 3142 | 32.7 | 3086 | 24.8 / 24.7 |
| awfy_permute | oxiscript-w2c2 | 222 | 0.102 | 207 | 45254 |
| awfy_permute | oxiscript-w2c2-unchecked | 141 | 0.103 | 133 | 26499 |
| awfy_queens | oxiscript-wasmi | 2922 | 36.4 | 2863 | 29.3 / 29.4 |
| awfy_queens | oxiscript-wasmi-nofuel | 2799 | 32.6 | 2735 | 29.3 / 29.4 |
| awfy_queens | oxiscript-w2c2 | 243 | 0.101 | 227 | 46092 |
| awfy_queens | oxiscript-w2c2-unchecked | 141 | 0.098 | 119 | 26810 |
| awfy_storage | oxiscript-wasmi | 4453 | 35.9 | 4401 | 25.6 / 25.7 |
| awfy_storage | oxiscript-wasmi-nofuel | 4204 | 32.2 | 4141 | 25.6 / 25.7 |
| awfy_storage | oxiscript-w2c2 | 283 | 0.107 | 273 | 45499 |
| awfy_storage | oxiscript-w2c2-unchecked | 162 | 0.193 | 150 | 26721 |
| awfy_towers | oxiscript-wasmi | 3561 | 36.5 | 3509 | 30.2 / 30.0 |
| awfy_towers | oxiscript-wasmi-nofuel | 3283 | 32.5 | 3237 | 30.2 / 30.0 |
| awfy_towers | oxiscript-w2c2 | 262 | 0.099 | 246 | 47244 |
| awfy_towers | oxiscript-w2c2-unchecked | 162 | 0.097 | 153 | 26933 |
| awfy_richards | oxiscript-wasmi | 3082 | 39.0 | 3029 | 66.2 / 66.3 |
| awfy_richards | oxiscript-wasmi-nofuel | 2837 | 34.8 | 2781 | 66.2 / 66.3 |
| awfy_richards | oxiscript-w2c2 | 264 | 0.108 | 246 | 48624 |
| awfy_richards | oxiscript-w2c2-unchecked | 141 | 0.104 | 137 | 27957 |
| awfy_deltablue | oxiscript-wasmi | 5639 | 48.3 | 5555 | 158 / 157 |
| awfy_deltablue | oxiscript-wasmi-nofuel | 5178 | 43.5 | 5117 | 158 / 157 |
| awfy_deltablue | oxiscript-w2c2 | 384 | 0.668 | 362 | 57073 |
| awfy_deltablue | oxiscript-w2c2-unchecked | 222 | 0.510 | 198 | 32676 |
| awfy_json | oxiscript-wasmi | 5285 | 41.3 | 5215 | 88.4 / 88.3 |
| awfy_json | oxiscript-wasmi-nofuel | 4929 | 37.4 | 4870 | 88.4 / 88.3 |
| awfy_json | oxiscript-w2c2 | 383 | 0.634 | 369 | 50890 |
| awfy_json | oxiscript-w2c2-unchecked | 202 | 0.510 | 184 | 29599 |
| awfy_cd | oxiscript-wasmi | 4591 | 62.1 | 4484 | 398 / 374 |
| awfy_cd | oxiscript-wasmi-nofuel | 4233 | 55.3 | 4156 | 398 / 374 |
| awfy_cd | oxiscript-w2c2 | 282 | 0.526 | 264 | 65543 |
| awfy_cd | oxiscript-w2c2-unchecked | 182 | 0.321 | 172 | 72064 |
| sort | oxiscript-wasmi | 2641 | 36.3 | 2595 | 28.1 / 28.3 |
| sort | oxiscript-wasmi-nofuel | 2540 | 32.5 | 2476 | 28.1 / 28.3 |
| sort | oxiscript-w2c2 | 162 | 0.111 | 147 | 46932 |
| sort | oxiscript-w2c2-unchecked | 61.2 | 0.109 | 52.6 | 26961 |
| sort | rust-native | 41.1 | 0.003 | 35.6 | - |
| sort | c-gcc | 41.1 | - | 25.5 | 771 |
| map_set | oxiscript-wasmi | 1067 | 41.0 | 1012 | 88.8 / 88.8 |
| map_set | oxiscript-wasmi-nofuel | 1008 | 36.3 | 961 | 88.8 / 88.8 |
| map_set | oxiscript-w2c2 | 101 | 0.100 | 78.0 | 50714 |
| map_set | oxiscript-w2c2-unchecked | 61.3 | 0.098 | 46.4 | 28939 |
| map_set | rust-native | 61.3 | 0.003 | 38.4 | - |
| string_template | oxiscript-wasmi | 2195 | 36.4 | 2140 | 26.0 / 26.1 |
| string_template | oxiscript-wasmi-nofuel | 2077 | 32.6 | 2023 | 26.0 / 26.1 |
| string_template | oxiscript-w2c2 | 182 | 0.097 | 163 | 46606 |
| string_template | oxiscript-w2c2-unchecked | 101 | 0.103 | 83.4 | 27198 |
| string_template | rust-native | 41.1 | 0.003 | 31.9 | - |
| string_template | c-gcc | 41.1 | - | 25.6 | 621 |
| json_tokenize | oxiscript-wasmi | 1649 | 36.8 | 1598 | 32.2 / 31.9 |
| json_tokenize | oxiscript-wasmi-nofuel | 1572 | 32.9 | 1527 | 32.2 / 31.9 |
| json_tokenize | oxiscript-w2c2 | 122 | 0.107 | 98.6 | 46878 |
| json_tokenize | oxiscript-w2c2-unchecked | 61.2 | 0.103 | 46.1 | 27279 |
| json_tokenize | rust-native | 21.0 | 0.003 | 10.1 | - |
| json_tokenize | c-gcc | 21.0 | - | 9.48 | 946 |
| tree | oxiscript-wasmi | 2458 | 35.8 | 2410 | 24.5 / 24.5 |
| tree | oxiscript-wasmi-nofuel | 2322 | 32.0 | 2270 | 24.5 / 24.5 |
| tree | oxiscript-w2c2 | 142 | 0.103 | 136 | 45837 |
| tree | oxiscript-w2c2-unchecked | 101 | 0.101 | 86.1 | 27361 |
| tree | rust-native | 61.3 | 0.003 | 36.5 | - |
| tree | c-gcc | 41.1 | - | 26.1 | 1248 |
| matmul | oxiscript-wasmi | 2137 | 36.1 | 2077 | 24.6 / 24.5 |
| matmul | oxiscript-wasmi-nofuel | 2097 | 32.4 | 2047 | 24.6 / 24.5 |
| matmul | oxiscript-w2c2 | 61.2 | 0.106 | 55.0 | 46048 |
| matmul | oxiscript-w2c2-unchecked | 41.1 | 0.101 | 30.6 | 27119 |
| matmul | rust-native | 21.0 | 0.003 | 9.46 | - |
| matmul | c-gcc | 21.0 | - | 6.97 | 729 |
| lib_levenshtein | oxiscript-wasmi | 4287 | 86.9 | 4175 | 280 / 249 |
| lib_levenshtein | oxiscript-wasmi-nofuel | 4371 | 81.1 | 4270 | 280 / 249 |
| lib_levenshtein | oxiscript-w2c2 | 202 | 4.57 | 188 | 50449 |
| lib_levenshtein | oxiscript-w2c2-unchecked | 101 | 4.06 | 76.1 | 29591 |
| lib_base64 | oxiscript-wasmi | 5540 | 87.3 | 5437 | 241 / 246 |
| lib_base64 | oxiscript-wasmi-nofuel | 5260 | 81.5 | 5150 | 241 / 246 |
| lib_base64 | oxiscript-w2c2 | 408 | 4.66 | 387 | 50572 |
| lib_base64 | oxiscript-w2c2-unchecked | 202 | 4.01 | 184 | 30058 |
| lib_hex | oxiscript-wasmi | 6449 | 39.4 | 6398 | 247 / 247 |
| lib_hex | oxiscript-wasmi-nofuel | 6115 | 35.2 | 6066 | 247 / 247 |
| lib_hex | oxiscript-w2c2 | 443 | 0.108 | 438 | 48362 |
| lib_hex | oxiscript-w2c2-unchecked | 222 | 0.107 | 214 | 28464 |
| lib_color | oxiscript-wasmi | 1711 | 44.7 | 1657 | 240 / 236 |
| lib_color | oxiscript-wasmi-nofuel | 1616 | 39.8 | 1554 | 240 / 236 |
| lib_color | oxiscript-w2c2 | 121 | 0.124 | 116 | 52627 |
| lib_color | oxiscript-w2c2-unchecked | 81.2 | 0.122 | 71.4 | 30816 |
| lib_semver | oxiscript-wasmi | 1932 | 60.1 | 1849 | 457 / 437 |
| lib_semver | oxiscript-wasmi-nofuel | 1815 | 53.2 | 1747 | 457 / 437 |
| lib_semver | oxiscript-w2c2 | 142 | 0.131 | 129 | 67371 |
| lib_semver | oxiscript-w2c2-unchecked | 81.3 | 0.106 | 63.2 | 38940 |
| lib_duration | oxiscript-wasmi | 2194 | 52.1 | 2117 | 280 / 280 |
| lib_duration | oxiscript-wasmi-nofuel | 2075 | 46.4 | 2003 | 280 / 280 |
| lib_duration | oxiscript-w2c2 | 202 | 0.100 | 185 | 57951 |
| lib_duration | oxiscript-w2c2-unchecked | 121 | 0.097 | 114 | 35439 |

## Memory and size

`peak RSS` = `VmHWM` of the child process (median of invocations; includes the engine itself, so compare Wasm engines with each other and read the others as ceilings). `pages` = Wasm linear memory in 64 KiB pages after one call. `artifact` = `.wasm` file, C executable (unstripped) or JS source.

| workload | engine | peak RSS MiB | Wasm pages | artifact |
|---|---|---:|---:|---|
| awfy_mandelbrot | oxiscript-wasmi | 5.52 | 2 | wasm 73.2 KiB |
| awfy_mandelbrot | oxiscript-wasmi-nofuel | 5.54 | 2 | wasm 73.2 KiB |
| awfy_mandelbrot | oxiscript-w2c2 | 2.14 | 2 | executable 4407.9 KiB |
| awfy_mandelbrot | oxiscript-w2c2-unchecked | 2.12 | 2 | executable 4294.8 KiB |
| awfy_mandelbrot | rust-native | 2.25 | - |  - |
| awfy_mandelbrot | c-gcc | 19.0 | - | executable 14.9 KiB |
| awfy_sieve | oxiscript-wasmi | 5.72 | 3 | wasm 72.9 KiB |
| awfy_sieve | oxiscript-wasmi-nofuel | 5.74 | 3 | wasm 72.9 KiB |
| awfy_sieve | oxiscript-w2c2 | 2.47 | 3 | executable 4407.9 KiB |
| awfy_sieve | oxiscript-w2c2-unchecked | 2.16 | 3 | executable 4298.8 KiB |
| awfy_sieve | rust-native | 2.21 | - |  - |
| awfy_sieve | c-gcc | 19.0 | - | executable 15.0 KiB |
| awfy_bounce | oxiscript-wasmi | 5.75 | 3 | wasm 73.8 KiB |
| awfy_bounce | oxiscript-wasmi-nofuel | 5.68 | 3 | wasm 73.8 KiB |
| awfy_bounce | oxiscript-w2c2 | 2.51 | 3 | executable 4412.1 KiB |
| awfy_bounce | oxiscript-w2c2-unchecked | 2.17 | 3 | executable 4302.9 KiB |
| awfy_list | oxiscript-wasmi | 5.77 | 3 | wasm 73.1 KiB |
| awfy_list | oxiscript-wasmi-nofuel | 5.70 | 3 | wasm 73.1 KiB |
| awfy_list | oxiscript-w2c2 | 2.48 | 3 | executable 4408.0 KiB |
| awfy_list | oxiscript-w2c2-unchecked | 2.19 | 3 | executable 4302.9 KiB |
| awfy_nbody | oxiscript-wasmi | 5.74 | 3 | wasm 76.0 KiB |
| awfy_nbody | oxiscript-wasmi-nofuel | 5.76 | 3 | wasm 76.0 KiB |
| awfy_nbody | oxiscript-w2c2 | 2.48 | 3 | executable 4417.6 KiB |
| awfy_nbody | oxiscript-w2c2-unchecked | 2.36 | 3 | executable 4304.3 KiB |
| awfy_permute | oxiscript-wasmi | 5.76 | 3 | wasm 73.1 KiB |
| awfy_permute | oxiscript-wasmi-nofuel | 5.72 | 3 | wasm 73.1 KiB |
| awfy_permute | oxiscript-w2c2 | 2.49 | 3 | executable 4408.0 KiB |
| awfy_permute | oxiscript-w2c2-unchecked | 2.18 | 3 | executable 4302.9 KiB |
| awfy_queens | oxiscript-wasmi | 5.82 | 3 | wasm 73.9 KiB |
| awfy_queens | oxiscript-wasmi-nofuel | 5.66 | 3 | wasm 73.9 KiB |
| awfy_queens | oxiscript-w2c2 | 2.50 | 3 | executable 4412.1 KiB |
| awfy_queens | oxiscript-w2c2-unchecked | 2.13 | 3 | executable 4302.9 KiB |
| awfy_storage | oxiscript-wasmi | 9.66 | 70 | wasm 73.3 KiB |
| awfy_storage | oxiscript-wasmi-nofuel | 9.81 | 70 | wasm 73.3 KiB |
| awfy_storage | oxiscript-w2c2 | 6.48 | 70 | executable 4408.1 KiB |
| awfy_storage | oxiscript-w2c2-unchecked | 6.41 | 70 | executable 4302.9 KiB |
| awfy_towers | oxiscript-wasmi | 5.75 | 3 | wasm 73.7 KiB |
| awfy_towers | oxiscript-wasmi-nofuel | 5.72 | 3 | wasm 73.7 KiB |
| awfy_towers | oxiscript-w2c2 | 2.52 | 3 | executable 4408.0 KiB |
| awfy_towers | oxiscript-w2c2-unchecked | 2.14 | 3 | executable 4303.0 KiB |
| awfy_richards | oxiscript-wasmi | 5.69 | 3 | wasm 77.6 KiB |
| awfy_richards | oxiscript-wasmi-nofuel | 5.66 | 3 | wasm 77.6 KiB |
| awfy_richards | oxiscript-w2c2 | 2.55 | 3 | executable 4428.6 KiB |
| awfy_richards | oxiscript-w2c2-unchecked | 2.39 | 3 | executable 4311.4 KiB |
| awfy_deltablue | oxiscript-wasmi | 7.55 | 31 | wasm 88.4 KiB |
| awfy_deltablue | oxiscript-wasmi-nofuel | 7.47 | 31 | wasm 88.4 KiB |
| awfy_deltablue | oxiscript-w2c2 | 3.99 | 31 | executable 4473.5 KiB |
| awfy_deltablue | oxiscript-w2c2-unchecked | 3.87 | 31 | executable 4336.3 KiB |
| awfy_json | oxiscript-wasmi | 8.19 | 42 | wasm 104.2 KiB |
| awfy_json | oxiscript-wasmi-nofuel | 8.07 | 42 | wasm 104.2 KiB |
| awfy_json | oxiscript-w2c2 | 4.71 | 42 | executable 4485.0 KiB |
| awfy_json | oxiscript-w2c2-unchecked | 4.64 | 42 | executable 4367.9 KiB |
| awfy_cd | oxiscript-wasmi | 7.01 | 21 | wasm 118.3 KiB |
| awfy_cd | oxiscript-wasmi-nofuel | 6.89 | 21 | wasm 118.3 KiB |
| awfy_cd | oxiscript-w2c2 | 3.47 | 21 | executable 4531.4 KiB |
| awfy_cd | oxiscript-w2c2-unchecked | 3.30 | 21 | executable 4386.0 KiB |
| sort | oxiscript-wasmi | 6.39 | 15 | wasm 73.9 KiB |
| sort | oxiscript-wasmi-nofuel | 6.28 | 15 | wasm 73.9 KiB |
| sort | oxiscript-w2c2 | 3.07 | 15 | executable 4407.9 KiB |
| sort | oxiscript-w2c2-unchecked | 2.94 | 15 | executable 4302.8 KiB |
| sort | rust-native | 3.15 | - |  - |
| sort | c-gcc | 19.0 | - | executable 15.0 KiB |
| map_set | oxiscript-wasmi | 6.95 | 25 | wasm 80.1 KiB |
| map_set | oxiscript-wasmi-nofuel | 6.94 | 25 | wasm 80.1 KiB |
| map_set | oxiscript-w2c2 | 3.56 | 25 | executable 4436.4 KiB |
| map_set | oxiscript-w2c2-unchecked | 3.45 | 25 | executable 4311.2 KiB |
| map_set | rust-native | 3.39 | - |  - |
| string_template | oxiscript-wasmi | 5.73 | 3 | wasm 74.1 KiB |
| string_template | oxiscript-wasmi-nofuel | 5.62 | 3 | wasm 74.1 KiB |
| string_template | oxiscript-w2c2 | 2.46 | 3 | executable 4411.9 KiB |
| string_template | oxiscript-w2c2-unchecked | 2.21 | 3 | executable 4302.9 KiB |
| string_template | rust-native | 2.25 | - |  - |
| string_template | c-gcc | 19.0 | - | executable 15.1 KiB |
| json_tokenize | oxiscript-wasmi | 6.87 | 23 | wasm 74.5 KiB |
| json_tokenize | oxiscript-wasmi-nofuel | 6.89 | 23 | wasm 74.5 KiB |
| json_tokenize | oxiscript-w2c2 | 3.52 | 23 | executable 4411.9 KiB |
| json_tokenize | oxiscript-w2c2-unchecked | 3.39 | 23 | executable 4302.9 KiB |
| json_tokenize | rust-native | 3.15 | - |  - |
| json_tokenize | c-gcc | 19.0 | - | executable 15.2 KiB |
| tree | oxiscript-wasmi | 8.02 | 43 | wasm 72.9 KiB |
| tree | oxiscript-wasmi-nofuel | 8.02 | 43 | wasm 72.9 KiB |
| tree | oxiscript-w2c2 | 4.70 | 43 | executable 4407.9 KiB |
| tree | oxiscript-w2c2-unchecked | 4.52 | 43 | executable 4302.9 KiB |
| tree | rust-native | 2.91 | - |  - |
| tree | c-gcc | 19.0 | - | executable 19.1 KiB |
| matmul | oxiscript-wasmi | 6.16 | 13 | wasm 73.5 KiB |
| matmul | oxiscript-wasmi-nofuel | 6.24 | 13 | wasm 73.5 KiB |
| matmul | oxiscript-w2c2 | 2.77 | 13 | executable 4411.9 KiB |
| matmul | oxiscript-w2c2-unchecked | 2.71 | 13 | executable 4302.8 KiB |
| matmul | rust-native | 2.98 | - |  - |
| matmul | c-gcc | 19.0 | - | executable 15.0 KiB |
| lib_levenshtein | oxiscript-wasmi | 6.36 | 14 | wasm 83.0 KiB |
| lib_levenshtein | oxiscript-wasmi-nofuel | 6.29 | 14 | wasm 83.0 KiB |
| lib_levenshtein | oxiscript-w2c2 | 3.01 | 14 | executable 4424.2 KiB |
| lib_levenshtein | oxiscript-w2c2-unchecked | 2.89 | 14 | executable 4311.1 KiB |
| lib_base64 | oxiscript-wasmi | 6.35 | 14 | wasm 81.9 KiB |
| lib_base64 | oxiscript-wasmi-nofuel | 6.29 | 14 | wasm 81.9 KiB |
| lib_base64 | oxiscript-w2c2 | 3.04 | 14 | executable 4432.4 KiB |
| lib_base64 | oxiscript-w2c2-unchecked | 2.89 | 14 | executable 4315.2 KiB |
| lib_hex | oxiscript-wasmi | 6.14 | 12 | wasm 78.8 KiB |
| lib_hex | oxiscript-wasmi-nofuel | 6.15 | 12 | wasm 78.8 KiB |
| lib_hex | oxiscript-w2c2 | 2.82 | 12 | executable 4420.2 KiB |
| lib_hex | oxiscript-w2c2-unchecked | 2.77 | 12 | executable 4307.1 KiB |
| lib_color | oxiscript-wasmi | 5.86 | 3 | wasm 88.4 KiB |
| lib_color | oxiscript-wasmi-nofuel | 5.79 | 3 | wasm 88.4 KiB |
| lib_color | oxiscript-w2c2 | 2.79 | 3 | executable 4452.2 KiB |
| lib_color | oxiscript-w2c2-unchecked | 2.64 | 3 | executable 4334.8 KiB |
| lib_semver | oxiscript-wasmi | 6.46 | 10 | wasm 112.2 KiB |
| lib_semver | oxiscript-wasmi-nofuel | 6.25 | 10 | wasm 112.2 KiB |
| lib_semver | oxiscript-w2c2 | 2.84 | 10 | executable 4510.0 KiB |
| lib_semver | oxiscript-w2c2-unchecked | 2.71 | 10 | executable 4364.7 KiB |
| lib_duration | oxiscript-wasmi | 5.80 | 4 | wasm 100.4 KiB |
| lib_duration | oxiscript-wasmi-nofuel | 5.91 | 4 | wasm 100.4 KiB |
| lib_duration | oxiscript-w2c2 | 2.54 | 4 | executable 4473.5 KiB |
| lib_duration | oxiscript-w2c2-unchecked | 2.43 | 4 | executable 4348.1 KiB |

## Not measured yet (TODO, nothing here is faked)

- `oxiscript-w2c2*` rows (slice 1 of 8.2b): wall time only, no fuel (no engine metering; budget checks are slice 2, R3-166); `oxiscript-w2c2` is built with `W2C2_RUNTIME_CHECKS=1` (memory/table/call checks, trap parity with wasmi), `-unchecked` without them (not safe for untrusted code); both `cc -O2 -ffp-contract=off`; Wasmtime AOT, wasm-opt, Raspberry Pi and micro targets are still open.
- wasmi executed-op count (diagnostic mode of R11).
- Warm-up changepoint classification (Barrett et al.): only a first-third versus last-third drift check is done.
- R15 release sample sizes (10 invocations), controlled DVFS, isolated core, live-object count after cycle collection, PSS.
- Rust, Go, AssemblyScript, Python and Lua twins beyond the Rust baseline; browser and boards; the `peak` track.
- Per-language verification by a second reviewer (section 4.3 of the methodology); the twins here are written by one author.

See `docs/bench/oxiperf.md` for what each column means and for the claims policy (no website claims from a harness run).
