# OxiPerf report: opt1-havlak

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
| Load average at start / end | 1.01 / 1.10 |
| Git commit | null (dirty: false) |
| Plan | fixed: 2 invocations x 2 iterations per cell; 1 warm-up calls, at least 10.0 ms per timed iteration; per-cell counts in manifest.json |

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
| awfy_havlak (awfy, base, 1) | oxiscript-wasmi | 233297 | 232961 to 233681 | 233629 | - | - | 11916695625 | too_few_iterations |
| awfy_havlak (awfy, base, 1) | oxiscript-wasmi-nofuel | 163890 | 163569 to 164133 | 164107 | - | - | - | too_few_iterations |
| awfy_havlak (awfy, base, 1) | oxiscript-w2c2 | 14226 | 14196 to 14614 | 14557 | - | - | - | too_few_iterations |
| awfy_havlak (awfy, base, 1) | oxiscript-w2c2-unchecked | 8338 | 8296 to 8914 | 8831 | - | - | - | too_few_iterations |

Geometric mean of the ratio to `rust-native` **per origin group** (`awfy` is the only candidate for a headline, `own` is a separate labelled number; both only mean something next to the table above; min and max are the extremes):

| origin | engine | benchmarks | geomean | min | max |
|---|---|---:|---:|---:|---:|

## Cost of fuel metering (D-50)

`oxiscript-wasmi` over `oxiscript-wasmi-nofuel` (the same engine built without fuel metering; measurement only, never a runtime mode). Both rows use the same plain call path (no wall-clock slicing: `call_wall_micros` is 0), so the ratio is the cost of metering alone. Median ratio of the pooled iteration medians, no interval: use it to see the size, not to rank. D-50 keeps fuel always on if the overhead is below about 3%.

| workload | wasmi ms | wasmi without fuel ms | metered / unmetered |
|---|---:|---:|---:|
| awfy_havlak | 233297 | 163890 | 1.424x |

Geometric mean over 1 workloads: 1.424x.

## Startup and compile latency

`cold process` = spawn to exit of a child that only runs the workload once (process start, engine start, load, first call). `load` = module load, validation/translation or compile, and instantiation of the first instance (Wasm engines). `first call` = the cold first execution. `compile` = source to artifact (OxiScript: in-process check, lowering, codegen and validation, median of 6 after a first call; C: gcc best of 3 with link; JS and the Rust baseline have no ahead-of-time step here).

| workload | engine | cold process ms | load ms | first call ms | compile ms (first / median) |
|---|---|---:|---:|---:|---|
| awfy_havlak | oxiscript-wasmi | 234530 | 49.1 | 234455 | 255 / 199 |
| awfy_havlak | oxiscript-wasmi-nofuel | 164761 | 44.3 | 164697 | 255 / 199 |
| awfy_havlak | oxiscript-w2c2 | 14406 | 0.397 | 14381 | 59486 |
| awfy_havlak | oxiscript-w2c2-unchecked | 8556 | 0.529 | 8530 | 33871 |

## Memory and size

`peak RSS` = `VmHWM` of the child process (median of invocations; includes the engine itself, so compare Wasm engines with each other and read the others as ceilings). `pages` = Wasm linear memory in 64 KiB pages after one call. `artifact` = `.wasm` file, C executable (unstripped) or JS source.

| workload | engine | peak RSS MiB | Wasm pages | artifact |
|---|---|---:|---:|---|
| awfy_havlak | oxiscript-wasmi | 97.4 | 1453 | wasm 91.7 KiB |
| awfy_havlak | oxiscript-wasmi-nofuel | 97.7 | 1434 | wasm 91.7 KiB |
| awfy_havlak | oxiscript-w2c2 | 91.7 | 1434 | executable 4489.8 KiB |
| awfy_havlak | oxiscript-w2c2-unchecked | 91.6 | 1434 | executable 4344.6 KiB |

## Not measured yet (TODO, nothing here is faked)

- `oxiscript-w2c2*` rows (slice 1 of 8.2b): wall time only, no fuel (no engine metering; budget checks are slice 2, R3-166); `oxiscript-w2c2` is built with `W2C2_RUNTIME_CHECKS=1` (memory/table/call checks, trap parity with wasmi), `-unchecked` without them (not safe for untrusted code); both `cc -O2 -ffp-contract=off`; Wasmtime AOT, wasm-opt, Raspberry Pi and micro targets are still open.
- wasmi executed-op count (diagnostic mode of R11).
- Warm-up changepoint classification (Barrett et al.): only a first-third versus last-third drift check is done.
- R15 release sample sizes (10 invocations), controlled DVFS, isolated core, live-object count after cycle collection, PSS.
- Rust, Go, AssemblyScript, Python and Lua twins beyond the Rust baseline; browser and boards; the `peak` track.
- Per-language verification by a second reviewer (section 4.3 of the methodology); the twins here are written by one author.

See `docs/bench/oxiperf.md` for what each column means and for the claims policy (no website claims from a harness run).
