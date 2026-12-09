# Changelog

## Unreleased

### OxiScript (not released yet)
- **BAD ACTOR round 2 follow-ups (`BA-2b2r2-10`, `-11`, `-13`):** the meter's call-site guard now combines `(depth >= 511) | (b < 0)` in one register branch so loop-free recursive descent cannot overrun past one linear segment per call (`COST_TABLE_VERSION` unchanged at `2`); `build_exe`/`emit_c` refuse `fuel: true` with `checks: false` unless `BuildOptions::allow_unchecked_untrusted` (`false` by default) is set (`NativeExe::is_checked()`); `bench` of a `fuel: off` executable without `--timeout-ms` gets the 60 s default wall clock like `run` (`docs/stages/8.2b/bad-actor-slice2-r2.md`).
- **BAD ACTOR round 2 of 8.2b part 2 (`fuel: on|off`) and the board-simulator merge:** `oxi-native emit-c` honours `--fuel-mode` like `build` (verified metered C for `on`, stripped C for `off`), removes its own earlier output (stale w2c2 split files were globbed into the ESP-IDF build) and refuses symlinks and world-writable output directories; the native driver unblocks SIGALRM/SIGSEGV/SIGBUS (an inherited blocked SIGALRM disabled the wall clock of `fuel: off` and unlimited runs), caps an inherited unlimited stack size at 64 MiB (a `fuel: off` runaway recursion grew to gigabytes) and `bench` refuses a mismatched `--fuel-mode` (OxiPerf now passes it); `run_native` no longer reads `OXI_NATIVE_RUNNER`/`OXI_NATIVE_TIMEOUT_SCALE` itself (explicit `Script::runner`/`timeout_scale`, opt-in `Script::with_board_env()`, scale 0 refused) and kills a child 10 s past its timeout. Open: the 512-frame depth bound is not a byte bound (wasmi and native can differ on very large frames), and a proposal to cut the per-call cost of `fuel: on` (1.45x at opt 0, 1.86x at opt 1 on GitHub). Report: `docs/stages/8.2b/bad-actor-slice2-r2.md`.
- **Native fuel `on|off` mode (`8.2b` part 2, D-50):** native `w2c2` compilation (`BuildOptions::fuel`, `oxi-native --fuel-mode on|off`) now defaults to `off` (uninstrumented native execution at full speed; genuine `oxi_budget`/`oxi_depth`/`oxi_unlimited` instrumentation on input `.wasm` is verified and stripped via `meter::strip` when `fuel: off`). In `fuel: off`, wall-clock timeouts (default `60 s`, exit `124`), linear-memory limits (`--max-pages`, `@limits(memory: ...)`), and the OS C-stack overflow guard (exit `125`, unlike `wasmi`'s deterministic 512-frame `OXS-E0421`) stay active; `@limits` `fuel`/`pump_fuel` requests emit `warning[OXS-W0431]: fuel not enforced in this native build` (registered in `codes.txt`) while still enforcing `memory` requests. `fuel: on` (`--fuel-mode on`, `BuildOptions::hosting()`, mandatory for hosting/untrusted native code) preserves all D-48 / BAD ACTOR checks (`meter::verify`, `OXS-E0420`, 512-frame `OXS-E0421`, `@limits` fuel enforcement). Cache keys, `fuel_mode` cache entries, and the compiled `oxi_fuel_enabled` flag isolate modes so a `fuel: off` binary cannot satisfy a `fuel: on` or `--fuel` run. `wasmi`, playground, and OxiUI page scripts always count fuel. `oxiscript-perf` adds `oxiscript-w2c2-fuel` (`fuel: on`) alongside `oxiscript-w2c2` (`fuel: off`) and `oxiscript-w2c2-unchecked`, records fuel modes in `manifest.json`, and renders the native metering cost table. Updated `docs/oxiscript/abi.md` 3.1/3.7 and `docs/stages/8.2b/implementation-slice2.md`.
- **BAD ACTOR of 8.2b part 2 (D-48):** cost table v2 (`COST_TABLE_VERSION = 2`: `local.set`/`local.tee`/`drop`/`nop` cost 1, `memory.copy`/`fill`/`init` pay `len >> 6` and a successful `memory.grow` `pages << 10` at run time, function entry pays `ceil(locals / 8)`), so units rise for every program; native builds refuse modules whose `oxi_budget`/`oxi_depth` are missing or not exactly the meter's output (`oxiscript_wasm::meter::verify`); native deinit uses the per-call budget; `oxi-native --fuel`/`--max-fuel` range-checked; `--unlimited-fuel` without `--timeout-ms` gets 60 s. Open: native has no host housekeeping between calls yet (BA-2b2-09). Report: `docs/stages/8.2b/bad-actor-slice2.md`.
- **Deterministic fuel in native code & `@limits` enforcement (`8.2b` part 2, D-48):** added a single compiler-owned versioned Wasm cost table (`oxiscript-wasm/src/cost.rs`, `COST_TABLE_VERSION = 1`) and a basic-block Wasm instrumentation pass (`oxiscript-wasm/src/meter.rs`) emitting an optional `(mut i64)` global export `oxi_budget`. Every basic-block entry (including loop back-edges and call boundaries) checks and decrements `oxi_budget`, storing `-1` and executing `unreachable` (`oxi_trap_kind = 0`) on exhaustion so every engine (`wasmi`, native `w2c2`, `wasmtime`) charges the exact same unit count and traps with `OXS-E0420 out_of_fuel`. `oxiscript-runtime` uses `oxi_budget` as the authoritative fuel counter when present (keeping `wasmi` fuel for wall-clock slicing and uninstrumented/backstop safety, with deterministic `collect_step` housekeeping intact); `oxiscript-native` and `oxiscript-native-host` now honour manifest `@limits` / `[limits]` via `oxih_resolve_limits` -> `oxiscript_runtime::decide`, deduct host-call fuel in lockstep with `host.rs`, stop infinite loops natively with `OXS-E0420 out_of_fuel`, and report consumed units with `--report-fuel`. Updated `docs/oxiscript/abi.md` 3.7 and added `docs/stages/8.2b/implementation-slice2.md`.
- **Own Rust code: local crates and inline `rust function` blocks (stage 8.N, part 3a):** projects can now import a local Cargo library via `import { f } from "rust:./crates/<name>"` or write inline `[export] rust function hash(s: string): u64 { ... }` blocks directly in `.oxs` files (`oxi new <name> --template rust-crate` scaffolds a complete example with cargo unit tests). Local crates are restricted to project-relative paths inside the project root with no `..` or escaping symlinks (`OXS-E0413`), require a committed `Cargo.lock`, and build offline/locked to `wasm32-unknown-unknown` with deterministic path remapping. Inline `rust function` bodies compile inside an isolated `#![forbid(unsafe_code)]` crate with only `core`/`std` and opted-in crates, map `rustc` errors byte-accurately back to `.oxs` lines (`OXS-E0414`, and `.rs` lines for local crates), and are refused cleanly in browser playground/course mode (`OXS-E0413`, no `rustc`). Both obey the conscious opt-in (`[rust] crates = ["./crates/<name>"]`, `[rust] inline = true` in `oxi.toml`, or `@rust("inline")` on single-file `main`; `OXS-E0412`) and emit the trust-model notice. Boundary types cover numbers (`i8..i64`, `u8..u64`, `f32`, `f64`), `bool`, `string`, `u8[]`, `void`, and `Result<T, string>`. Separated cleanly behind `oxiscript_cli::rust_bridge::RustCrateInspector` and `oxiscript_wasm::CustomRuntime` so the parallel `oxi-bindgen` backend slots in without touching compiler passes (`docs/stages/8.N/implementation-slice3a.md`).
- **Own Rust code: local crates and inline `rust function` blocks (stage 8.N, part 3a):** projects can now import a local Cargo library via `import { f } from "rust:./crates/<name>"` or write inline `[export] rust function hash(s: string): u64 { ... }` blocks directly in `.oxs` files (`oxi new <name> --template rust-crate` scaffolds a complete example with cargo unit tests). Local crates are restricted to project-relative paths inside the project root with no `..` or escaping symlinks (`OXS-E0413`), require a committed `Cargo.lock` (compatible offline-cached deps build cleanly under `--locked --offline`; lock/feature mismatches against the embedded bridge lock report actionable `OXS-E0414` without touching the network), and build offline/locked to `wasm32-unknown-unknown` with deterministic path remapping against an embedded Cargo-resolved `rust-bridge.lock` covering all 15 bundled modules and inline crates (`cargo run -p oxiscript-cli --example sync_rust_bridge_lock`, resolving BA-8N3-11). Inline `rust function` bodies compile inside an isolated `#![forbid(unsafe_code)]` crate with only `core`/`std` and opted-in crates, map `rustc` errors byte-accurately back to `.oxs` lines (`OXS-E0414`, and `.rs` lines for local crates), and are refused cleanly in browser playground/course mode (`OXS-E0413`, no `rustc`). Both obey the conscious opt-in (`[rust] crates = ["./crates/<name>"]`, `[rust] inline = true` in `oxi.toml`, or `@rust("inline")` on single-file `main`; `OXS-E0412`) and emit the trust-model notice. Boundary types cover numbers (`i8..i64`, `u8..u64`, `f32`, `f64`), `bool`, `string`, `u8[]`, `void`, and `Result<T, string>`. Separated cleanly behind `oxiscript_cli::rust_bridge::RustCrateInspector` and `oxiscript_wasm::CustomRuntime` so the parallel `oxi-bindgen` backend slots in without touching compiler passes (`docs/stages/8.N/implementation-slice3a.md`).
- **`oxi-bindgen` and 10+ linked Rust gate crates (`8.N`, slice 3b):** Added `oxi-bindgen-schema`, `oxi-bindgen-macros` (`#[oxi::module]`, `#[oxi::export]`, `#[oxi::constructor]`), and `oxi-bindgen` (`OxiAlloc`, `HandleTable<T>` with generational handles and deferred `deinit`, `Oxi<'a>`/`OxiFn` callback borrow safety, `OxiWire` struct/enum/Vec codecs, monomorphized `types(...)` and `index_generic` callbacks). Migrated `rust:miniz` (`miniz_oxide 0.8` + `rust:miniz_oxide` alias), `rust:regex` (adding `CompiledRegex` class + `visitMatches`), and `rust:json` onto `oxi-bindgen` with auto-generated `oxiscript/rustlib/*.oxs` and `oxiscript-ir/src/rt_bridge_gen.rs` (`16` shims, `125` `oxb_*` exports). Added 10 new crates (`rust:jiff`, `rust:serde_json` + `serde` derive + `JsonValue`, `rust:image` for PNG/JPEG/GIF/BMP decode/encode/resize/blur, `rust:glam`, `rust:unicode_segmentation`, `rust:semver`, `rust:base64`, `rust:hex`, `rust:sha2`, `rust:crc32fast`, `rust:url`, plus `rust:oxi_algo`). `oxiscript-wasm` splits `BridgeCore` (`miniz`/`regex`/`json`, `no_std`, `1,073,866` B, <= 8 pages) and `Bridge` (full 15 modules, `2,628,336` B) and lowers `trunc_sat` ops from prebuilt `libstd` (including `CustomRuntime` blobs from slice 3a) into Core Wasm polyfills (`oxiscript-rc` keeps strict `wasm_saturating_float_to_int(false)`). Scalar boundary overhead measured at `4` extra `wasmi` fuel units per call. Spec & local-crate contract: `docs/stages/8.N/implementation-slice3-bindgen.md`.

## OxiScript 0.0.70 — 2026-12-09 (owner release; 4,448 counted lines since 0.0.6)

### OxiScript
- **Cursors / borrowed block parameters (`8.Perf.2d`):** OxiIR block parameters of managed type can now be marked `borrow` (text syntax `%j: borrow ref T`, initial RC count `0`, non-consuming branch edges). `oxiscript_ir::opt::check_func` statically verifies that every incoming edge passes a live, protected value, that operations touching reachable types (`TypeGraph`/`CallGraphDrops`, stores, `closure.new`, `release`, `is_unique`) never invalidate a cursor before a later use or back-edge, and that a cursor never escapes. `infer_cursors` conservatively infers `borrow` cursors across connected block-parameter webs at `opt 1`, eliminating per-step `retain`/`release` overhead in read-only traversals (`awfy_list::isShorterThan` and `awfy_havlak::BBDict.at` drop to `0`/`0` RC ops; `awfy_list` fuel drops from `20.1M` to `3.62M`, and `awfy_deltablue` and `awfy_richards` also lose loop RC traffic). Documented in `docs/oxiscript/ir.md` section 4–5 and `docs/stages/8.Perf/perf2d.md`. BAD ACTOR round (`docs/stages/8.Perf/bad-actor-perf2d.md`, BA-P2d-01..03): a cursor is never passed uncounted to a call that can drop it (a use-after-free in the callee at opt 1, inferred in `awfy_richards`, whose gain mostly goes away), the model rejects any uncounted load passed to such a call, and inference is no longer cubic in the number of rejected loops.
- **Type-graph reachability for RC elision (`8.Perf.2c`):** the optimiser builds a graph of which managed types can reach which (`oxiscript-ir` `TypeGraph`; closures and unknown types reach everything) and a per-function summary of the types a call can drop (`CallGraphDrops`; host imports, closure calls and unknown callees drop everything). A retain/release pair is now kept only across a store, `release`, `array.pop` or call that can drop the pair's type, and types that cannot lie on a cycle are marked acyclic (green) at `opt 1`, so the cycle collector skips them; a push that can close a cycle still counts as dangerous. `opt 0` is unchanged. A/B on GitHub: geometric mean 0.972. BAD ACTOR round (`docs/stages/8.Perf/bad-actor-perf2c.md`, BA-P2c-01..03, no memory-safety finding): compile time no longer quadratic in the number of functions, the type graph is bounded, `opt 0` colours stay as before. `docs/stages/8.Perf/perf2c.md`.
- **RC elision in class code (`8.Perf.2b`):** rule R5 is removed, so retain/release pairs of classes, structs with managed fields and closures are elided by the same rules as strings and arrays (A/B on GitHub: geometric mean 0.874, Eee PC 0.882). The out-of-memory collection no longer depends on how many cycle candidates the program buffered (its first trial examines at most 32), and a slab allocation finds an aligned free chunk instead of failing while memory is free. BAD ACTOR round (`docs/stages/8.Perf/bad-actor-perf2b.md`, BA-P2b-01..04): deferred destruction left by one call is drained by the host's housekeeping between calls instead of being paid by the next call (`opt 1` ran out of fuel where `opt 0` did not). See Known limitations for the memory limit. `docs/stages/8.Perf/perf2b.md`, `docs/oxiscript/ir.md`.
- **`host:proc@1` and `host:net@1` for programs run by `oxi run` (stage 8.IO, slice 2):** `--allow-proc=/abs/program[,..]` lets a program run exactly those executables (picked by index, arguments as a list with no shell, empty environment except `--proc-env`, own process group killed on timeout and after exit, captured output under a cap, launch-time check that the file is still the granted one); `--allow-net=HOST:PORT` (outgoing, names resolved once at start and pinned, peer re-checked) and `--allow-listen=IP:PORT` give a program TCP `connect`/`listen`/`accept`/`recv`+`chunk`/`write`/`close` with byte, count and time limits. Grants come only from the command line; the playground, OxiUI page scripts and `oxi test` never get them. New example `examples/oxs-counter-server.oxs`: the counter App Server written in OxiScript. No new reason codes. `docs/oxiscript/abi.md` 5.10, `docs/stages/8.IO/slice2.md`. BAD ACTOR round (`docs/stages/8.IO/bad-actor-slice2.md`, BA-IO2-01..12): a server's listener and accepted connections are bounded by fuel instead of budgets a client could use up, descriptors `oxi` inherited never reach a child (one audited `unsafe` block in `oxiscript-hostio`), a write cut part way closes the connection, a program changed in place is refused, the counter server has a whole-request deadline and compares the token over its full length.
- **`host:clock@1` and `host:fs@1` for programs run by `oxi run` (stage 8.IO, slice 1):** `clock.now()` (wall-clock milliseconds, `i64`) and `clock.monotonic()` (nanoseconds, `u64`); `fs` gives directory handles for the directories the operator grants with `oxi run --allow-fs=DIR[:ro]` (repeatable; `NAME=DIR` names a grant; `--fs-max-file-mib`), with ranged `read` / `read_str`, atomic `write_file`, `append`, `kind`, `size`, `exists`, sorted `list`, `mkdir` and `remove`, always under a relative path. Paths with `..`, an absolute path, NUL or a symlink on the way are refused (every component is opened with `O_NOFOLLOW` below the granted directory descriptor, no check-then-use gap), devices and FIFOs are never opened, procfs is refused (as a grant and wherever a path meets it), `append` refuses a file with more than one name (a hard link), writes into a read-only grant are refused (a read-only grant inside a read-write one is writable through it: `oxi run` prints a `warning:` at start), and calls are limited per turn and charged fuel (every new file or directory counts 4 KiB against the 256 MiB run quota). The capabilities live in the new crate `oxiscript-hostio`, linked only by `oxi`: the playground, the browser bundles, OxiUI page scripts and `oxi test` laws can never receive them (tests scan for it). Grants come only from the command line, never from `oxi.toml`. Not done in this slice: processes, network, `host:datastream`, the millisecond budget of D-50 (`docs/stages/8.IO/slice1.md`). The `blink` template's placeholder interface `host:clock` is now `host:delay` (the name is taken by the real clock). `docs/oxiscript/abi.md` 5.9.
- **Native build flags (`8.Perf.2a`, `oxiscript-native` / `oxiscript-perf`):** the w2c2 -> C -> native pipeline now defaults to `-O3` and link-time optimization (`-flto` in both `cc_flags` and `link_flags`, keeping `-ffp-contract=off`, `-fno-strict-aliasing`, and target `float_flags()` across LTO codegen) so split-file `oxiscript-rc` runtime fast paths (`oxi_retain`, `oxi_release`, allocator) can inline into user code without dropping parallel `w2c2 -f 150` compilation. Added `BuildOptions::lto`, `BuildOptions::release()`, `BuildOptions::legacy_o2()`, `oxi-native` `--lto`/`--no-lto`/`--split`, and `OXI_NATIVE_CC_OPT`/`OXI_NATIVE_LTO`/`OXI_NATIVE_SPLIT` environment overrides (also used by `oxiscript-perf`, removing its hardcoded `-O2`) for before/after comparisons.
- **Dependencies:** `serde_json` 1.0.154 -> 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650; reported by the scheduled audit). New crate `oxiscript-hostio` (MIT OR Apache-2.0) uses `rustix`, which was already in the dependency tree (Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT).
- **Tooling:** the differential fuzzer of the lowering predicts `i32` overflow traps (its model computed in 64 bits; a nightly seed after 0.0.6 failed on a correct trap). `oxiperf-ab.yml` compares two compilers or two sets of native flags on one runner.
- **BAD ACTOR release round** (`docs/stages/release-0.0.70/bad-actor-release.md`): an `opt 0` / `opt 1` differential over programs that keep `host:fs`, `host:net` and `host:proc` handles in class objects with cycles, closures, `Map`, `std/json` and `std/regex` (`oxiscript-cli/tests/bad_actor_release070.rs`); this changelog completed; the `std/json` differential test uses a correctly rounded serde_json reference (a nightly seed failed on the reference's float parsing, not on `std/json`).

### Sites
- **OxiScript tour:** a chapter on overflow and wrap-around (`+% -% *%`, `+| -| *|`) with the C standard `rand()` as the example (English, Polish, Latin).

### Known limitations
- Near its memory limit a program may trap `out_of_memory` at `opt 1` (the default) where the same program compiled with `OXI_OPT=0` survives, or the other way round: in-call recovery at the limit is best effort (owner decision on BA-P2b-03, `docs/oxiscript/ir.md` section on optimisation levels); a program whose live memory stays clear of the limit behaves the same at both levels. Robust recovery is an 8.M follow-up.
- Native builds still ignore `@limits` requests and have no fuel (D-50: native fuel will be an opt-in for hosting and untrusted runs) and cannot import `host:clock`, `host:fs`, `host:net` or `host:proc` (refused with `OXS-E0400`).
- A blocked `host:net` or `host:proc` call is not interrupted by the wall-clock limit: with `--fuel unlimited` a call can overrun `--time-limit` by up to 30 s (net) or `--proc-timeout` (proc). Blocked time is not a separate budget yet (D-50, 8.Lim2). A child process survives when `oxi` itself is killed (`docs/stages/8.IO/bad-actor-slice2.md`).
- `host:fs`, `host:net` and `host:proc` were tested on Linux only.

## OxiScript 0.0.6 — 2026-12-06 (owner release; 17,988 counted lines since 0.0.5)

### OxiScript
- **Laws see the `equals`/`hash` that `===` runs (BAD ACTOR release round, REL-01):** `===`/`!==` on a type with a hand-written `equals`, and the derived `equals()`/`hash()` of a D-57 type whose fields (array elements, union variants, generic arguments) have hand-written ones, call those methods; the law purity check (`OXS-E0125`) and the initialisation-order check (`OXS-E0123`) did not count these calls, so a law could run an `equals` that writes module state. `===` on a type parameter inside a generic function now counts as a call through an interface bound (unknown callee), like `x.equals(y)` already did, so a law cannot call such a generic function. Report: `docs/stages/release-0.0.6/bad-actor-release.md`.
- **`oxi test` input generation is bounded (BAD ACTOR release round, REL-02):** a law parameter whose type doubles per level (`struct S2 { a: S1; b: S1; }` ...) made the generator build 2^n values before discarding them as too large for the 4096-byte argument payload, so a 1 KB file hung `oxi test` or exhausted memory. Generation now works within 4096 value nodes per argument list; a law whose smallest input is larger is skipped at once with `OXS-L0003`. The laws lowering also walked such types once per path (supported-type check, parameter type name); the check is now memoised per type and the name capped at about 1 KiB.
- **Type checking cannot be made exponential (security review NEON-10):** type substitution, matching, subtyping and printing walk the interned type DAG with memoisation and a work budget, so chains of function, generic, struct and union aliases (`type F2 = (a: F1, b: F1) => F1` ...) check in linear time instead of hanging `oxi check`, the playground and OxiUI page scripts; a type past the budget is `OXS-E0113` in the checker and the new `OXS-E0705` in lowering.
- **Native path on 32-bit x86 computed floats on the x87 FPU (fixed):** `gcc` for i686 defaults to x87 arithmetic with 80-bit intermediates, so a w2c2 executable gave different results from wasmi (AWFY Mandelbrot 255 instead of 191, also `awfy_nbody` and `lib_color`), breaking IEEE-754 determinism (D-48). The native toolchain now passes `-msse2 -mfpmath=sse` on 32-bit x86 (on a CPU without SSE2 `-ffloat-store -fexcess-precision=standard`: several times slower and only partly IEEE, the x87 exponent range remains); 64-bit hosts are unchanged. Also on 32-bit x86, wasmi now uses its portable loop dispatch: the default tail-call dispatch is not lowered to tail calls there and every module died with "stack overflow". Both found by the first OxiPerf run on the Eee PC; new test `float_steps_are_ieee_double_not_x87`.
- **`std/json` key-limit and hash-collision circuit breaker (JSON-5):** `ParseOptions` gains `maxObjectKeys` (default `4096`, `0` = unlimited) and `maxTotalKeys` (default `65536`, `0` = unlimited), with negative values rejected as `InvalidOptions` and limit breaches returning `JsonErrorCode.KeyLimitExceeded` with exact error position (no trap) in both `parse` and `validate` (and `defaultOptions()` used for default arguments). In addition, once an object exceeds 64 keys, a local probe-step guard aborts with `JsonErrorCode.TooManyKeyCollisions` (`"too many key collisions"`) if cumulative collision probes exceed `64 * keys`, cutting adversarial FNV-1a key-flooding from $O(n^2)$ fuel to bounded linear fuel until `std/collections.Map` adds worst-case collision resistance.
- **BAD ACTOR round for 8.Std2 wave 1 (`std/csv`, `std/encoding`, `std/random`):** four `std/csv` fixes. In `CsvNewline.Lf` mode the LF of a CR LF ends the record (it was swallowed with the CR, also in comment lines). Delimiter/quote pairs that overlap across a field boundary, and quotes that begin with their own suffix, are `InvalidOptions`. `unparse` quotes cells the reader would otherwise misread (a record starting with the comment prefix, a leading U+FEFF in the first cell, a cell ending in a prefix of a multi-byte delimiter); `FormatOptions` gains `comment`, which `toFormatOptions` carries. The `InvalidUtf8` column no longer counts a stripped BOM. Without a `quoteChar`, a trailing `[""]` row is an `Err` instead of being dropped. `std/encoding` and `std/random` had no findings (published xoshiro256**/SplitMix64 vectors, exhaustive base64 tails, every UTF-16 unit). Report: `docs/stages/8.Std2/bad-actor-wave1.md`.
- **Standard library `std/csv` (stage 8.Std2):** pure OxiScript RFC 4180 CSV parser and $O(n)$ byte-buffer serializer with configurable `delimiter` (comma default, tab, semicolon, multi-byte UTF-8), `quoteChar`, `CsvNewline` (`Auto` for CRLF/LF/CR, `CrLf`, `Lf`, `Cr`), `SkipEmptyLines` (`None`, `Simple`, `Greedy`), `trimFields`, `strictColumns`, `stripBom`, `comment`, `detectDelimiter`, `parse`/`parseTable` (`CsvTable` with `Map<string, string>` rows), `parseBytes`/`parseTableBytes` with UTF-8 validation, `unparse`/`unparseTable`, and `CsvError` carrying 1-based `line`, 1-based byte `column`, and 0-based byte `offset`. Documented in `docs/oxiscript/std.md`.
- **Standard library `std/encoding` (8.Std2):** pure OxiScript RFC 4648 Base64 (`base64Encode`/`base64Decode` and URL-safe `base64UrlEncode`/`base64UrlDecode`, both with `padded: bool = true`, rejecting invalid characters, lengths, padding, and non-canonical trailing bits), RFC 4648 hex (`hexEncode` lower/upper, strict `hexDecode`), and UTF-16 interop for JS ports (`utf16Length`, `utf16Units: u16[]`, strict `fromUtf16`, `U+FFFD`-replacing `fromUtf16Lossy`, `utf8ToUtf16Offset`, `utf16ToUtf8Offset`). Documented in `docs/oxiscript/std.md`.
- **Standard library `std/random` (v0, stage 8.Std2):** pure OxiScript deterministic seeded PRNG (`xoshiro256**` core + `SplitMix64` seed expansion and stream splitting), with no `host:` capability and no hidden entropy (host entropy arrives later in `8.IO`). Provides reference `class Rng` (`new Rng(seed)`, `seedRng`, `fromState` returning `Result` and rejecting all-zero state, `nextU64`, `nextU32`, `nextBool`, `chance`, unbiased 53-bit/24-bit dyadic `nextF64`/`nextF32` in `[0, 1)`, `rangeF64`, unbiased Lemire `below*`/`range*` over full signed/unsigned 32- and 64-bit spans using pure-OxiScript 128-bit multiplication, `nextBytes`, Fisher-Yates `shuffle`/`shuffled`, `pick`, `sample`, `fork`/`split`, `clone`) and value `struct RngState` (`HashEq`). Documented in `docs/oxiscript/std.md`.
- **Standard library `std/regex` (v0, stage 8.Std2):** pure OxiScript linear-time regular expression engine modeled on the Rust `regex` crate family (Thompson NFA + Pike VM, zero backtracking, ReDoS-free) matching UTF-8 Unicode scalar values with byte-offset `Match`/`Captures` spans. Supports literals, escapes, `[...]` classes with ranges/negation, ASCII Perl classes (`\d`/`\w`/`\s`/`\D`/`\W`/`\S`), `.`, anchors (`^`/`$` with `(?m)` multiline, `\A`, `\z`, `\b`, `\B`), numbered/non-capturing/named groups, alternation, greedy and lazy quantifiers (`*`, `+`, `?`, `{n,m}`), flags (`i`, `m`, `s`, `U`), `Regex.compile`/`compileWith`, `isMatch`/`isMatchAt`, `find`/`findAt`/`findIter`/`findAll`, `captures`/`capturesAt`/`capturesIter`, `$1`/`$name`/`${name}`/`$$` replacement and callback `replaceWith`/`replaceAllWith`, `split`/`splitN`, `escape`, explicit compile-time rejection of backreferences, look-around, and `\p{...}` (`RegexError`), and bounded pattern/NFA compilation limits (`MAX_PATTERN_BYTES`, `MAX_NFA_STATES`, `MAX_CAPTURE_GROUPS`, `MAX_NESTING_DEPTH`, `MAX_REPEAT_COUNT`, `MAX_CLASS_RANGES`). Documented in `docs/oxiscript/std.md`.
- **8.S5 round R3 small items:**
  - `std/string`: exported `indexOfFrom(s, needle, fromByte)` (with linear-time KMP for long needles, negative `fromByte` clamped to `0`, and no mid-codepoint trap) and `startsWithAt(s, byteIdx, pat)` (safe bounds, no mid-codepoint trap).
  - `std/array`: added `insertAt(xs, i, v): Result<void, string>` and `removeAt(xs, i): Result<T, string>` for in-place index-validated insertion and removal.
  - `std/math`: added `roundHalfUp(x)` (JavaScript `Math.round` ties-toward-$+\infty$, `-0.5` -> `-0.0`), `clampToByte(x)` (WebIDL `[Clamp]` octet conversion), and `toUint32Wrapping(x)` (ECMAScript `ToUint32`); documented `round` half-even rounding and `f64.toString` scientific-notation threshold (`1e-4` / `1e16`) in `docs/oxiscript/std.md`.
  - Diagnostics & traps: `oxi run` `bounds` trap explanation now names `"shift amount out of range"` (`S5-R1-03`); missing methods/names that exist as functions in `std/array`, `std/string`, `std/result`, or `std/math` (`xs.join`, `xs.sort`, `s.padStart`, `parseInt`, etc.) carry an import advice fix (`S5-R1-04`); using `any` as a variable/identifier name says ``"`any` is a reserved word: rename the variable"`` (`S5-R1-05`).
  - CLI: `oxi run -v` / `--verbose` prints `oxi run: fuel used: <N>` on stderr (`S5-R1-19`).
- **Standard library `std/js` (8.S5 R3):** ECMAScript interoperability helpers for porting JS code (`isJsSpace`, `trimJs`, `trimJsStart`, `trimJsEnd`, `toJsString` with `1e-6`/`1e21` scientific thresholds and `-0 -> "0"`, `jsNumber` implementing `StringToNumber` with JS whitespace/`0x`/`0o`/`0b`/`Infinity`/empty->`0`/invalid->`NaN`, `parseIntPrefix`, `parseFloatPrefix`, `jsRound` for `Math.round`, `jsMod` preserving `-0.0`). UTF-16 conversions belong in `std/encoding` and are not duplicated. Documented in `docs/oxiscript/std.md`.
- **Standard library `std/json` (v0):** pure OxiScript strict RFC 8259 JSON parser, validator, and serializer (`parse`, `parseBytes`, `validate`, `stringify`, `stringifyStrict`, `escapeString`, `quoteString`, `equals`, `clone`, constructors and typed accessors), with `JsonValue` distinguishing exact `i64` integers (`"int"`) from IEEE-754 `f64` floats (`"float"`), insertion-ordered `Map<string, JsonValue>` objects, configurable `ParseOptions` (`maxDepth` default `128`, `DuplicateKeys` policy `LastWins`/`FirstWins`/`Error`), `JsonError` positions (`offset`, `line`, `col`), UTF-16 surrogate-pair decoding, iterative container/work stacks (no call-stack overflow on deep nesting), and Clinger + `std/string.parseFloat` (Eisel-Lemire + `BigUint`) number rounding. Verified against `serde_json` and Rust `str::parse::<f64>()` with linear fuel-per-byte tests on synthetic `twitter`/`canada`/`citm`-like payloads (`oxiscript-lower/tests/std_json.rs`) and documented in `docs/oxiscript/std.md`.
- **Laws level 1 (`oxi test`, stage 8.S4a):** `oxi test [paths]` runs `law` declarations as property-based tests in `oxiscript-runtime` (wasmi), with deterministic seeded generation (`--seed`, `--cases`, `--fuel` per case), boundary coverage (`MIN`/`MAX`/`0`/`-1` for integers, `NaN`/`±0`/`±inf`/denormals for `f32`/`f64`, empty and multibyte UTF-8 strings, `bool`, `enum`, `T | null`, `struct`, discriminated `union`, and arrays), greedy shrinking for numbers/arrays/strings/structs/unions, `OXS-L0001` counterexample diagnostics with reproduction command, `--json` output matching `SCHEMA.md`, and exit codes `0`/`1`/`2`. Added property laws to `std/date`, `std/math`, `std/string`, `std/array`, and `std/result`.
- **Structural equality opt-in via `implements` (D-57):** `struct` and discriminated `union` (`type U implements Eq = ...`) declarations may implement `Eq` / `Hash` / `HashEq<T>` (moved into the prelude as well as `std/collections`) to get compiler-derived field-by-field `equals` and `hash` and enable structural `===`/`!==`. On structs, unions without `implements Eq`, and arrays, `===`/`!==` remain `OXS-E0110`, now carrying a `Fix` to add `implements Eq` (or pointing arrays to `equals(a, b)` in `std/array`). Float fields (`f32`/`f64`) are allowed in derived `Eq` with IEEE semantics (`NaN !== NaN`, `-0.0 === 0.0`), while derived `Hash` refuses float fields (including via generic instantiation) with new code `OXS-E0129`. Generic and recursive types work with explicit bounds (`struct Box<T extends Eq> implements Eq`). Classes keep reference identity for `===`/`!==`. Added `clone()` on arrays (`xs.clone()` and `clone(xs)`) and `equals(a, b)` in `std/array`.
- **Native path on 32-bit x86 computed floats on the x87 FPU (fixed):** `gcc` for i686 defaults to x87 arithmetic with 80-bit intermediates, so a w2c2 executable gave different results from wasmi (AWFY Mandelbrot 255 instead of 191, also `awfy_nbody` and `lib_color`), breaking IEEE-754 determinism (D-48). The native toolchain now passes `-msse2 -mfpmath=sse` on 32-bit x86 (on a CPU without SSE2 `-ffloat-store -fexcess-precision=standard`: several times slower and only partly IEEE, the x87 exponent range remains); 64-bit hosts are unchanged. Also on 32-bit x86, wasmi now uses its portable loop dispatch: the default tail-call dispatch is not lowered to tail calls there and every module died with "stack overflow". Both found by the first OxiPerf run on the Eee PC; new test `float_steps_are_ieee_double_not_x87`.
- **8.S5 round R2, language fixes from R1:** (1) any integer type indexes an array (`a[i]` with `u8`, `u32`, `i64`, `u64` ...; a negative, past-the-end or outside-`i32` value traps `bounds`, nothing wraps); (2) `x === y` / `x !== y` with `x` a local declared `T | null` and narrowed to `null`, `y` a plain `T`, is accepted and constant (BA-4); (3) a `switch` over `enum | null` or `bool | null` naming every value and `case null` is exhaustive without `default` (BA-5; a missing value is still `OXS-E0101`); (4) the IR verifier accepts `null` only for nullable types again: the placeholder of `let x: T;` is the new op `uninit` (BA-3); (5) array literals of 32 or more number or `bool` constants lower to the new op `array.const` over a `blob` data declaration instead of one Wasm local per element, so tables of any size compile (S5-R1-06; the colour test driver went from 1.5 MB to 196 KB of Wasm and from 0.33 s to 0.17 s). The `std-preview` ports lost their `as i32` index casts. Details: `docs/stages/8.S5/friction-r1.md`.
- **Standard library `std/date` (v0):** pure OxiScript UTC proleptic Gregorian calendar types `Date`, `DateTime` (millisecond precision), and `Duration` as value `struct`s implementing `HashEq`, with validated constructors (`Result`), Howard Hinnant `daysFromCivil`/`civilFromDays` and `i64` epoch milliseconds, ISO 8601 parsing and formatting (including `±HH:MM` UTC conversion and `PnYnMnWnDTnHnMnS` durations), calendar queries (`isLeapYear`, `daysInMonth`, `daysInYear`, `dayOfWeek`, `dayOfYear`), end-of-month-clamped month/year arithmetic, and overflow-safe comparisons/differences. Documented in `docs/oxiscript/std.md`.
- **BAD ACTOR round for 8.S5 R1 part b:** `u?.kind` on a nullable union (also inside `===`) and a `switch` over a `T | null` scrutinee with value labels (`string`, numbers, enums, `bool`, `switch (u?.kind)`) passed `oxi check` and then failed with `OXS-E0702`; both now compile and run. The StackBlur preview port leaves the image unchanged for a radius below 1, as the original's public entry points do. Report: `docs/stages/8.S5/bad-actor-r1b.md`.
- **8.S5 round R1, second slice: the four AWFY compiler findings fixed.** `===` / `!==` between `T | null` and `T` (or two nullable values) now lowers instead of failing with `OXS-E0702`; `let x: T;` without an initialiser, assigned on every path of an `if`/`switch`, now lowers instead of `OXS-E0700`; null narrowing is no longer lost inside a closure or after a loop that writes a field of the narrowed object (`q.v = 1`, `work.d[i] = n`), while a rebinding of the variable, or a write to a narrowed struct field, in a loop or closure still ends the narrowing (a closure created before such a write no longer inherits the fact; by code inspection the same hole existed for `mutating` calls). Also fixed: a field write through an `S | null` struct variable narrowed to `S` failed in the lowering. The IR verifier accepts `null` typed as a non-null `ref` or `fn` type (placeholder of an uninitialised declaration). New port `std-preview/stackblur` (StackBlur 3.0.1, MIT). Details: `docs/stages/8.Bench/awfy-findings.md`, `docs/stages/8.S5/friction-r1.md`.
- **`std-preview/` (stage 8.S5, round R1):** unstable ports of fastest-levenshtein, base64-js, hex-lite, color-convert (conversions), semver (core) and iso8601-duration, each tested against its original under node (about 14 000 compared results, `cargo test -p oxiscript-cli --test std_preview`). Not part of `std/*`, no compatibility promise. Friction log and health metrics: `docs/stages/8.S5/`.

### OxiUI 0.7.3
- **Security fixes from the 2026-12-04 review** (list with regression tests: `docs/security/fixed-2026-12-04.md`). Behaviour changes for operators and users: `/ws` refuses a WebSocket upgrade whose `Origin` does not match `Host` (list other origins in `OXITERM_ALLOWED_ORIGINS`; a reverse proxy must pass the original `Host`); a reattach token resumes a web session only for the identity that opened it (otherwise a new session); session ids are random; `?page=` and navigation accept `.thtml` page names only, never hidden names, up to 4 MiB; control characters in cell text are written as spaces on terminals; page videos read local files only through `ffmpeg` with capped frames and at most 8 players; App Server requests refuse link-local and metadata addresses (also after DNS), follow no redirects and read at most 1 MiB; `oxiterm-server` stops on a configuration error; the start-up log no longer prints the password; metrics bind `127.0.0.1` by default; at most 4 SSH session channels per connection; the Spotify example binds an account only after the link code is typed into the session that started the login. If you used the password from the old `deploy/oxiterm.service`, change it.
- **Lottie and Rive animations stay inside the scrolling viewport:** they are clipped to the viewport and fixed bars and never drawn over the scroll status bar (server, web and local mode); the `0x21` media coordinate message carries an optional clip rectangle `"c"` in its JSON tail, which older clients ignore.
- **`oxiterm-gpu` readback (8.3c):** `GpuTextureRegistry::read_rgba8` now keeps one staging buffer between calls (at most `limits.max_bytes`, freed when the last texture is removed or the registry is dropped, cached only after the error scopes passed the read), and readbacks of 8 MiB or more (registry and `GpuSink` frames) unpad rows on up to 8 scoped threads (bands of at least 1 MiB); a thread the OS refuses is not an error, the calling thread copies its bands. Same results, same `readback_count`; 4096x4096 on a R7 260X went from 61 ms to about 18 ms. The first-touch page faults of the new output `Vec`, not the PCIe link, were the cost.
- **Compute-capable shared GPU context (8.3c, slice 1):** `oxiterm-gpu` can negotiate a compute tier (`GpuContext::new_negotiated`), registers textures (`GpuTextureRegistry`) that a compute kernel writes as `Rgba8Unorm` storage textures and the sink draws on the same device without CPU readback (`GpuSink::render_with_textures`). Breaking for Rust users of the crate: `device()` and `queue()` are no longer public (use `with_error_scopes`, which hands out a restricted `ScopedGpu`; the window code uses `surface_capabilities`, `configure_surface`, `present`), and errors that no scope catches are counted by a context-owned handler (`uncaptured_error_count()`) instead of panicking (`oxiterm-gui` shows the latest one and reports the count as `gpu_uncaptured_errors`). New `GpuError::Unsupported` and `LimitExceeded`. BAD ACTOR fixes: an ordinary validation error no longer marks the shared context lost, `ScopedGpu` is `!Send`/`!Sync`, texture ids are bound to their registry, the registry lock is not held while waiting for the GPU.

## OxiScript 0.0.5 — 2026-12-02 (owner release)

Owner release before the 5555-line step (`owner-release=owner release: drawing, resource requests and the Rust opt-in`, carry resets to 0; [docs/oxiscript/VERSIONING.md](docs/oxiscript/VERSIONING.md)). Nothing is guaranteed before 1.0.0. Git tag: `oxiscript-v0.0.5`.

### Course and site (course v2, stage 8.W2d)
- **Course v2:** two courses instead of one. Adults: a placement survey (twelve questions, suggests a first lesson), levels A0 (warm-up) and A1 (decisions, loops, plans), A0.1-A1.5. Kids: levels K1 and K2, K1.1-K2.5. Every step gives a reason for each option and a likely slip after a failed Check; the Polish text is checked to be gender-neutral. The old course (Zero, Apprentice, Craftsman) stays until the new ones are complete.
- **Course: drawing lessons (8.W2d).** Both courses get an optional drawing track on `host:canvas@1`: kids KD.1-KD.4 (a turtle: lines, loops, variables, functions; start after K1.1) and adults AD.1-AD.4 (a checkerboard, a bouncing ball, Pong, the Mandelbrot set; after A1). A new lesson mode, `image`, runs the learner's program and the lesson's solution on the deterministic canvas and compares the two pictures by the share of differing ink; a wrong picture names the likely misconception, and kids see words, not percentages. Predict questions may offer pictures drawn by the page. Three short inserts (AD.1b numbers with a fraction and `as`, AD.1c `struct`, AD.2b `class`) teach on the spot what the adult drawings need. The lessons follow the unified feedback rules (a reason for every option, a likely slip after a failed Check) and the CI checks of both sides.
### OxiScript: drawing (stage 8.Draw, D-43)
- **`host:canvas@1`:** immediate-mode 2D drawing (`clear`, `pixel`, `line`, `rect`, `circle`, `text`, `rgb`, a frame callback `on_frame`, size from the host). One integer-only rasteriser (new crate `oxiscript-canvas`) with the bundled bitmap font gives the same pixels on every host that draws pixels; draws are bounded (canvas size, calls and pixels per frame, text length, NaN and huge coordinates) and never trap; the cost is charged as fuel. See `docs/oxiscript/abi.md` 5.8.
- **Playground:** programs that import `host:canvas` show a canvas under Run and animate at 30 frames per second (Stop, a per-frame time limit and a frame cap apply). New examples: turtle, bouncing ball, self-playing Pong. `oxi run --frames N --canvas-out FILE.png` runs and saves the picture (prints the pixel hash).
- **OxiUI:** a `<canvas width=".." height="..">` element in THTML pages, bound to the page script (`caps="canvas"`, one per page). Terminals and cell clients get half blocks through a documented integer box-filter downsample; archaic levels A1-A5 follow the image rules. Browser pixel-exact drawing waits for the stream protocol (U.Stream).
### OxiScript
- **Resource requests and unlimited fuel (8.Lim, D-44):** a program may state what it needs: `[limits]` in `oxi.toml` (`fuel`, `pump_fuel`, `memory` in MiB; `fuel = "unlimited"` allowed as a request) or `@limits(fuel: 50000000, memory: 64)` on `main` of a single file (one place per program, both is `OXS-E0431`). `oxi check` validates it (`OXS-E0430`) and reports it in the JSON `limits` field; `oxi build` writes it into the manifest (`limits` line, absent when there is no request, so such manifests are unchanged). The loader compares the request with a host policy (maximums, `allow_unlimited`, mode refuse / grant / grant-less) before anything is instantiated: refused with `OXS-E0432` (requested and allowed values), clamped silently, or clamped with `OXS-W0430`; a request is never granted above the maximum, and without a request nothing changes. New: `oxi run --fuel unlimited`, `--allow-unlimited`, `--limits-mode`, `--max-memory`, `--time-limit`; `Limits::unlimited_fuel` and `HostOptions::limits_policy` for embedding hosts. Unlimited fuel is never the default and prints a start-up notice; the wall-clock limit (60 s per call unless set) and the memory limit always stay, because the engine keeps counting instructions only to tick the timer. Native builds (8.2b) ignore requests until slice 2 (`HostOptions::ignore_limit_requests`). `--max-memory` sets the operator maximum in both directions. A finite budget of 2^50 or more is treated as unlimited (clock, wall cap, notice). `@limits` values are decimal digits only. The playground and OxiUI page scripts keep their caps: a request above them shows a message (`limits_refused`) instead of running into out-of-fuel; unlimited is never granted there.
- **`${f64}` / `${f32}` text pinned down.** Interpolating a float (and `toString()` on one) prints the shortest decimal that parses back to the same bits of its own type: Rust's `{:?}` without a trailing `.0` (`0.1`, `3`, `1e15` -> `1000000000000000`, `1e16` -> `1e16`, `1e-5`, `5e-324`; `NaN`, `Infinity`, `-Infinity`, `-0`). `${f}` and `f.toString()` are always the same text on every target. This already worked since 8.M-link; the Stub runtime (unit-test only) is the only place it traps. New end-to-end tests (lowering, playground, native differential) and an exact rule in `grammar.md` 1.2, `abi.md` 3.1 and `std.md`. The course and the site no longer say that an `f64` cannot go into backticks; failing `f64` checks now show the learner's value.
### 8.N slice 2: conscious opt-in for linked Rust crates
- `import ... from "rust:<crate>"` is refused (`OXS-E0412`) unless the user named the crate: `oxi.toml` `[rust] crates`, `@rust("...")` on `main` of a single file, or `rust="..."` on a page's `<script lang="oxs">`. The playground and any other embedder refuse by default; the code generator re-checks the opt-in on the IR (`CompileOptions::rust_crates`). Fixes BAD ACTOR R2-02 (the outcome no longer depends on Cargo feature unification).
- `oxiterm-core` gets an explicit `rust-bridge` feature (on in `oxiterm-server`, off in the browser bundle); `OXITERM_FORBID_RUST_CRATES` and `PageScriptEnv::forbid_rust` forbid linked crates for every page.
- `oxi check/run/build` print the trust-model notice for linked crates; `check --json` has an additive `rust` object. New codes `OXS-E0412`, `OXS-E0413`.
- Local crates (`rust:./crates/<name>`) and `oxi-bindgen` move to slice 3.
- BAD ACTOR round on slice 2 (`docs/stages/8.N/bad-actor-slice2.md`, no bypass found, five low findings fixed): local (browser) mode receives the operator's `forbid_rust`; a reload refused by a new forbid stops the old instance; `rust="..."` entries must be crate names; `@rust` off `main` is `OXS-E0123` and the refusal says when an `@rust` does not count; the nested-cargo test of R2-01 runs under a watchdog and only in the release gate step.
### Tooling: fuzzing (stage 8.Fuzz)
- **Coverage-guided fuzzing** with cargo-fuzz (libFuzzer): six targets (OxiScript parser and formatter, checker, `oxi.toml`, the OxiUI wire decoder, the `.riv` validator, the THTML parser), seed corpora and dictionaries, a nightly workflow with a cached corpus. The first runs found nothing; any crash found later becomes a regression test. Stage notes: `docs/stages/8.Fuzz/`.
- **One seed convention for randomized tests:** `OXI_FUZZ_SEED` (unset = fixed seeds for the merge gate, nightly = the run id); a failing run prints the seed and the reproduction command. Found by the new seeds: the formatter mangled `f?<T>(x)` and `v?[i]`, fixed.

### OxiScript: language changes before the tag (D-51)
- **Changed: invisible and direction-changing characters in source are an error.** Bidi controls (U+202A-U+202E, U+2066-U+2069, U+200E/U+200F, U+061C), zero-width characters (U+200B-U+200D, U+2060), a byte order mark inside the file and the other characters `OXS-W0003` used to cover are now error `OXS-E0018` (message names the code point; the span gives line and column) in string and template literals, in comments and anywhere else in the source. Fix: a literal gets the backslash-u escape, a comment loses the character. A leading byte order mark is still accepted; ordinary non-ASCII text (Polish letters, emoji) is fine, but a ZWJ emoji sequence needs `\u{200d}`. `OXS-W0003` stays registered and is no longer emitted.
- **`defer` is reserved** (`OXS-E0900`, with a pointer to the future async and cleanup design) so programs cannot take it as a name before the feature exists. `deferred` and `defer_x` stay valid.
- **BAD ACTOR round on `OXS-E0018` and `defer`** (`docs/stages/8.Sec/bad-actor-e0018.md`): the comment fix of `oxi check --fix` no longer closes a block comment early (`/* a *<ZWSP>/ hidden(); /* */` became code) or turns `//` into `///`: next to `*` or `/` it writes a space instead of deleting. The invisible set is now the whole Unicode `Default_Ignorable_Code_Point` property (adds the Hangul fillers U+3164/U+115F/U+1160/U+FFA0, U+034F, the Khmer and Mongolian invisibles, U+1BCA0-U+1BCA3, U+1D173-U+1D17A, the rest of the tag block). Variation selectors (U+FE00-U+FE0F, U+E0100-U+E01EF) are allowed once, directly after a visible character (the heart in `"❤️"`, keycaps, CJK variants); a run of them (data hidden after an emoji) or one after a space, an escape or another invisible character is `OXS-E0018`, and `oxi fmt` keeps such selectors escaped. A run of invisible characters is one diagnostic with one fix; past the error limit the lexer builds no more diagnostics. `defer { ... }` reports `OXS-E0900` once.

### Known limitations
- A `<canvas>` shows as half blocks in terminals and in the browser cell mode; pixel-exact drawing in the browser waits for the stream protocol (U.Stream).
- Native builds (8.2b) ignore `@limits` requests and have no fuel yet.
- Local Rust crates (`rust:./crates/<name>`) and `oxi-bindgen` come in 8.N slice 3.
- Laws are parsed and type-checked, but there is no test runner for them yet.

## OxiScript 0.0.4 — 2026-11-30 (fix release)

Owner release before the 5555-line step (`owner-release=fix release`, carry resets to 0; [docs/oxiscript/VERSIONING.md](docs/oxiscript/VERSIONING.md)). Nothing is guaranteed before 1.0.0. Git tag: `oxiscript-v0.0.4`.

### Fix: heap corruption in the runtime (present in 0.0.3)
- The size-class allocator counted the blocks of a slab from 4096 bytes while its memory chunk ends at 4092: the last 8-byte block overwrote the size word of the next chunk. Any program with many tiny allocations (for example thousands of one-element arrays) could corrupt its heap and trap later in an unrelated place. It stayed inside the Wasm sandbox (the host was never at risk), but program results were affected. Found by the BAD ACTOR round of stage 8.N, fixed with regression tests. **Upgrade from 0.0.3.**

### New since 0.0.3
- **Implicit lossless numeric widening (8.Widen, D-37):** `const x: f64 = n` with `n: i32` now works at assignments, arguments and returns, for the exact pairs that never lose a value; a new warning `OXS-W0006` flags integer arithmetic that is widened afterwards (`a / b` into `f64` divides as integers).
- **Optimised compilation on by default (8.Perf slice 1, D-42):** about a third of reference-count operations removed (59% in the OxiPerf workloads), exact-size array literals, cheaper integer-to-text; same results, traps and logs as before (opt 0 still available with `OXI_OPT=0`).
- **Native builds (8.2b slice 1):** OxiScript → Wasm → C (w2c2, MIT) → native executable on the host (`oxiscript-native`), checked against the interpreter; OxiPerf measures it (preliminary: 11-19x faster than the interpreter).
- **Page scripts and OxiUI integration (8.S1):** `<script lang="oxs">` in OxiUI pages through `host:ui@1` (released with OxiUI 0.7.0).
- `grammar.md` is the language reference for this version.

### Known limitations
- Sorting 30k `i32` needs about 17.8M fuel (default 10M per call); 8.Perf slice 2.
- Native builds have no fuel yet (time limit only) and different stack-depth limits (8.2b slice 2).

## OxiScript 0.0.3 — 2026-11-27

Regular release on the 5555-line step (7110 changed lines since 0.0.2, `carry=1555`, [docs/oxiscript/VERSIONING.md](docs/oxiscript/VERSIONING.md)). Nothing is guaranteed before 1.0.0. Git tag: `oxiscript-v0.0.3`.

### Checker and syntax (stage 8.Fix)
- Closed the open checker/parser backlog: `static`/`mutating` constructors rejected (`OXS-E0123`), excluded union case labels warned (`OXS-W0005`), nullable operands diagnosed on every operator, compound assignment and `++`/`--` (`OXS-E0105`), `throw`/`try`/`catch` get a "no exceptions" message, `.length` / `s[i]` on strings carry their fix directly from the checker, budget-exhaustion errors name the offending expression.
- `decreases`, `ghost` and `pure` are reserved words.
- Formatter keeps comments next to operators and inside arrays, objects and argument lists; no `;` is inserted before a line that starts with a template literal.

### Security hardening (stage 8.Sec)
- One sanitiser for terminal escapes and bidi controls in every place the `oxi` CLI prints user-controlled text (file names, source lines, JSON `file_display`); bidi/invisible characters in comments are warned (`OXS-W0003`).
- `#![forbid(unsafe_code)]` in the compiler and runtime crates.
- Runtime: per-call wall-clock limit (`Limits::call_wall_micros`), fuel and memory fault-injection sweeps, a reload can never widen a module's capabilities, a total-locals cap in the module loader.
- Reproducible compiler output (byte-identical across builds).

### Specification (stage 8.Spec)
- `grammar.md`, `contracts.md`, `abi.md`, `llms.txt` and the authoring skill agree with the implementation (diagnostic codes, switch arm syntax, payload caps, effect flags); `sync_docs.py` checks every reason code the skill cites.

### Standard library
- `Map`/`Set`: re-entrant mutation from user `hash()`/`equals()` traps deterministically; `forEach` has a defined result when its callback mutates the collection (visits the entries present at the start, skips removed ones).
- `parseFloat` costs 15-30x less fuel per digit on long inputs; `repeat` is O(log n).

### Tooling
- OxiPerf (crate renamed `oxiscript-perf`): checksums are validated strictly, a run with a missing or wrong checksum fails.
- Version script: strict tag and `carry` parsing.
- Sites are deployed from release tags by a GitHub workflow that needs the owner's approval.

### Hardened by
- BAD ACTOR round 2026-11-27-1 (Opus: 0 high, 3 medium, 10 low) and round 2026-11-27-2 (Sonnet + Opus advisor: 1 medium, 4 low, 1 info), all fixed with regression tests ([docs/stages/rounds/](docs/stages/rounds/)).

### Known limitations
- `f64` to text still needs the real runtime linked (stage 8.M-link).
- Sorting 30k `i32` needs about 21M fuel (default 10M per call); stage 8.Perf.

## OxiScript 0.0.2 — 2026-11-26

Owner release before the 5555-line step (`owner-release=standard library v0`, [docs/oxiscript/VERSIONING.md](docs/oxiscript/VERSIONING.md)). Nothing is guaranteed before 1.0.0. Git tag: `oxiscript-v0.0.2`.

### Standard library v0 (new)
- `std/math`: Wasm intrinsics (`sqrt`, `floor`, `ceil`, `trunc`, `abs`, `min`, `max`, ...) and 14 transcendental functions (`sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `exp`, `log`, `log2`, `log10`, `pow`, `cbrt`, `hypot`) in pure OxiScript, ported from FDLIBM/musl: deterministic, no FMA, no host libm, no heap allocation; measured within 2 ULP of the host libm. `round` and `toFixed` round halfway cases to even.
- `std/string`: correctly rounded `parseFloat` (Clinger, Eisel-Lemire, exact fallback; checked against Rust on 201k inputs), integer parsing, radix formatting, exact `toFixed`.
- `std/array`: stable merge sort (`sortBy` and typed sorts), search, `reverse`, `join`, `fill`, `flatMap`.
- `std/collections`: `Map` and `Set` with insertion order, `Hash`/`Eq` interfaces with laws; float keys use SameValueZero (NaN equals NaN, +0 equals -0). Built-in hashes are not seeded: do not use untrusted keys where hash flooding matters.
- `std/result`: predicates, extractors and combinators for `Result`.
- Numbers, `bool` and `string` gained `hash()` and `equals()`. `std` and `std/...` import specifiers are reserved.
- Reference: `docs/oxiscript/std.md`. Hardened by BAD ACTOR (findings BS01-BS08 fixed) and a separate review.

### Also in this release
- Compilation targets `device`, `web`, `server` (`oxi build --target`, manifest `target`, `OXS-E0411`); the runtime refuses modules that need features the host lacks.
- Playground: a program without `main` now says that nothing ran and lists its exported functions.
- Versioning: `oxiscript/std/**/*.oxs` counts toward the 5555-line step; owner override `--owner-release`.

### Known limitations
- `f64` to text still needs the real runtime linked (stage 8.M-link, in progress); `toFixed` works without it.
- Sorting 30k `i32` needs about 21M fuel (default 10M per call); stage 8.Perf.

## OxiScript 0.0.1 — 2026-11-26

First OxiScript release. **Nothing is guaranteed before 1.0.0**: syntax, semantics, ABI, OxiIR, the `oxi` CLI and its JSON schema may change in any release ([docs/oxiscript/VERSIONING.md](docs/oxiscript/VERSIONING.md)). One version for all `oxiscript-*` crates, the `oxi` CLI, the VS Code extension and the playground. Git tag: `oxiscript-v0.0.1`.

### Language
- TypeScript-like syntax with a stricter, typed core: sized integers (`i8`..`u64`) and floats (`f32`, `f64`) with explicit `as` conversion, `===` only, mandatory `;`, `Result<T, E>` with the `?` operator instead of exceptions, `struct` (value) and `class` (reference), `interface`, generics, discriminated unions with exhaustive `switch`, `T | null` for absence, UTF-8 strings with template literals.
- Capabilities enter only through `main` (`host:log`, `host:state`, ...), checked against `oxi.toml` `needs`. `export` is module visibility; host entry points are marked `@host`.
- Small built-in library: arrays, strings, numbers, `Result`, `range`. `law` declarations are parsed and checked.
- Reference: `docs/oxiscript/grammar.md`, `abi.md`, `ir.md`, `contracts.md`; model-oriented spec `docs/oxiscript/llms.txt`.

### Compiler pipeline
- `oxiscript-syntax` (parser, canonical formatter), `oxiscript-check` (type checker, reason codes `OXS-E/W` with machine-applicable fixes, append-only registry), `oxiscript-ir` (OxiIR), `oxiscript-lower` (end-to-end lowering), `oxiscript-wasm` (Wasm code generator), `oxiscript-rc` and `oxiscript-runtime` (reference-counting memory model, sandboxed wasmi runtime with fuel and host capability binding), `oxiscript-abi` (host interface IDL), `oxiscript-playground` (browser build).
- Differential and fuzz testing: about 19.6k differential programs in the lowering stage, no miscompilation found.

### `oxi` CLI
- `oxi check [--json] [--fix] [--fix-only semicolons]`, `oxi fmt [--check]`, `oxi explain <code>`, `oxi new <name> --template blink|touch-button|sensor-dashboard|oxiui-page`, `oxi run`, `oxi build`. `oxi --version` prints the version and the no-guarantee notice. JSON schema 1 (`oxiscript/oxiscript-cli/SCHEMA.md`).

### Tooling and sites
- VS Code extension (`editors/vscode-oxiscript`): highlighting, diagnostics, quick fixes, format on save, snippets and the semicolon assistant.
- Agent support: `AGENTS.md`, the `oxiscript-authoring` skill, `llms.txt`.
- Web playground on the OxiScript site with Check, Format and **Run** (compiled and run in a Web Worker with an instruction limit and a time limit). Three static sites (slavekm.pl, OxiUI, OxiScript) in EN and PL; Latin is an unpublished draft.

### Hardening
- Every stage (parser/formatter 8.P, runtime 8.R, memory 8.M, type checker 8.T with 22 findings, Wasm generator 8.G, lowering 8.L, DevKit 8.D with 17 findings, websites 8.W with 12 findings, Run) passed an adversarial BAD ACTOR review and fuzzing before merge. Findings and fixes are in `docs/stages/`.

### Known limitations
- `f64` cannot be converted to text yet (needs the real 8.M runtime linked; the current Stub runtime traps on float formatting).
- No standard library beyond the built-ins above; Rust crates as libraries (stage 8.N) not yet.
- No language server (LSP) yet; no `<script lang="oxs">` in OxiUI pages yet (8.S1).
- Closure cycles leak until the cycle collector is linked; Wasm local reuse limits very large functions (about 6000 statements).
- In the playground only `host:log` and `host:state` exist; nothing persists between runs.
- Two parser/formatter oracles (comment re-attachment, an E0006 no-op fix) still need a multi-seed check.

## [0.7.2] — OxiTerm / OxiUI — 2026-12-03

Owner release (the sites need the real Rive showcase now). Git tag: `v0.7.2`; every crate `oxiterm-*` is 0.7.2. A `v*` tag also deploys oxiscript.slavekm.pl and slavekm.pl.

- **Real Rive playback (U.Rive):** the GUI web client and local mode play real `.riv` files with the official runtime (`@rive-app/canvas` 2.50.0, MIT, vendored same-origin with its wasm, loaded lazily only when a `.riv` node is on screen, no CDN, no network from the runtime). New `<img>` attributes `artboard`, `state-machine`, `animation`, `fit` and `rive-inputs="Input=key"`: state-machine inputs follow page-state keys, so the App Server, `event-htmx` replies and OxiScript drive the animation; pointer events reach the state machine. Cell mode and SSH keep the procedural toggle. Security: `.riv` files are served only from the app directory (4 MiB cap) after a Rust header validator (`oxiterm_proto::riv`, fuzzed with mutated real samples), a bound key is never `_`-reserved or a password key, only booleans and numbers are sent, reduced motion / `OXITERM_STRICT_MOTION=1` show a static frame. Real samples in `examples/assets/rive/` (rive-runtime, MIT); demo page `examples/demos/rive.thtml`.
- **The showcase plays real Rive:** the effects card of the OxiUI home page shows the walking knight (`death_knight.riv`, rive-runtime samples, MIT) with a [walk]/[stop] button bound to its state machine (`rive-inputs="isMoving=fx_walk"`), instead of the procedural toggle stub drawn in cells.
- **OxiDE runner (stage 7.2b):** `oxide run page.thtml` shows an OxiUI page straight on a Linux framebuffer console with mouse, touchpad and keyboard (evdev, `--keymap pl`), takes over the console (`KD_GRAPHICS`, `EVIOCGRAB`) and restores it on every exit path, `oxide restore-console` after a crash, scripted runs for tests; device writes need both `--really-write-device` and `OXIDE_ALLOW_DEVICE=1`. BAD ACTOR round with 16 fixes (`docs/stages/7.2b/bad-actor-oxide-runner.md`). Measured on a 2008 netbook (i686, 900 MHz): 20 MB peak memory, about 32 ms per page render, no CPU when idle. Live console test with the owner still pending. Docs: `docs/oxide-runner.md`.
- **`oxiterm-fb` builds on musl and 32-bit targets** (ioctl request casts).
- **Unused dependencies removed:** `async-trait` (oxiterm-a11y, oxiterm-server), `anyhow` (oxiterm-proto), `ratatui` (workspace).

## [0.7.1] — OxiTerm / OxiUI — 2026-12-01

Owner release (asked to publish the sites with the new course now, before the 5555-line step of stage U.Ver). Git tag: `v0.7.1`; every crate `oxiterm-*` is 0.7.1. A `v*` tag also deploys oxiscript.slavekm.pl and slavekm.pl.

### New
- **Native window (5.3, 5.4):** `oxiterm-gui --connect ws(s)://...` paints the display-list stream through the GPU sink on a real window (winit + wgpu), with pointer, wheel, keyboard and Tab, hover, IME text, resize and HiDPI scales; pixel-identical to the headless render on lavapipe and on an AMD R7 260X. Licence gate in CI (`cargo deny`).
- **Scroll boxes (U.Scroll):** `overflow-y: hidden | scroll | auto` with a scrollbar, wheel, touch and keys, `scroll-anchor: end`; the AI chat demo shows the whole conversation.
- **AI chat demo (U.ChatDemo):** bring-your-own Gemini key, kept in the browser; `host:http@1` with an allow-list and `host:storage@1` for page scripts.
- **Archaic terminals (U.Archaic):** levels A0-A5 from truecolor down to a teletype (plain text, numbered choices), decided by the server.
- **Sites:** course v2 groundwork (two courses, children and adults, with prediction, tracing, Parsons and a hint ladder; first lessons K1.1 and A0.1), readable reference pages (standard library, Differences from TypeScript), roadmap updates.

### Fixed
- Rounded windows: the background no longer spills past the rounded frame (browser, GPU and CPU painters agree); the % buttons of the showcase fit their panel; a dragged window stays inside its parent (`drag-bounds="none"` to opt out).
- Security (BAD ACTOR rounds, Opus): a teletype session could print a password field's value; a page whose script died could forward page state to the App Server; the display-list decoder could be made to allocate gigabytes from a small message (also in the browser client); the native client's TLS stack moved to rustls 0.23; tokens are bound to their origin. SVG text renders with the bundled font only.

## [0.7.0] — OxiTerm / OxiUI — 2026-11-30

First OxiTerm/OxiUI release since 0.6.0 (owner decision: the next OxiUI version is 0.7.0; later versions follow the OxiScript 5555-line rule, stage U.Ver). Git tag: `v0.7.0`. Every crate `oxiterm-*` is now 0.7.0.

### New since the work below (2026-11-27..30)
- **Page scripts (8.S1 + U.S1):** `<script lang="oxs">` in THTML pages, capability `host:ui@1` (actions, `on_change`, timers), explicit `state-keys` that limit reads and writes, a write-order rule, hot reload with fallback, same results in server-driven and browser-local mode; generic "Script error" banner in production (details only in dev mode). Hardened by a BAD ACTOR round (11 findings fixed: guest use-after-free through stale timer events, `</script>` inside literals, timer spin, interval backlog, state ownership on navigation, symlinked script directories, control characters in banners).
- **Phones (7.4):** one-finger scrolling, the soft keyboard in cell and GUI mode (text commits as one message: long pastes and dictation arrive whole), the keyboard closes on a tap beside the field, mobile pages fit 36 columns, a full scrollable mobile front page; tested on the owner's phone.
- **Hover and idle (U.Hover, U.Idle):** `:hover` in both backends, sub-cell drag and pointer caret; the engine sleeps when nothing happens; a drag ends on a release anywhere. BAD ACTOR fixes F-01..F-10.
- **Sites:** plain-language roadmap pages in English and Polish (generated from `docs/roadmap/public/`), phone card layout, automatic deploy on release tags with owner approval (wrangler pinned through a lockfile).
- **Security:** `curve25519-dalek` 5.1.0 (RUSTSEC-2026-0620, via russh).

### Work since 2026-11-23

- **Phase 4:** `oxiterm-core` extracted as a pure crate (session state, event-loop step API, animations, frame limiter) driven by host traits; builds for wasm32 and Android.
- **Phase 5.2:** headless GPU sink `oxiterm-gpu` (wgpu, SDF fills and borders, glyph atlas matching the CPU renderer, golden and CPU-comparison tests).
- **Phase 6:** proportional text in both modes.
- **Phase 7:** WASM local mode (7.1) and the OxiDE software framebuffer sink (7.2).
- **Phase 7.6:** media and diagram parity across modes (SVG, PNG, Lottie, Rive, diagrams in GUI and local mode; honest missing-media placeholder in the no-native-media renderer).
- Dependency security upgrade (below) and the showcase versions of the sites.

### 🔒 Dependency security upgrade (2026-11-23)
- **russh 0.45 → 0.65** (`russh-keys` merged into `russh::keys`; `ssh-key` 0.7 backend): fixes RUSTSEC-2026-0496, -0493, -0494, -0492, -0154 and russh-cryptovec -0153 (pre-auth allocation / decompression / unbounded-size DoS issues). Also drops `rsa 0.9` (RUSTSEC-2023-0071, now `rsa 0.10`) and `crypto-bigint 0.5` (RUSTSEC-2026-0387, now 0.7).
- **prometheus 0.13 → 0.14** (protobuf 2.x → 3.7.2, RUSTSEC-2024-0437).
- **resvg 0.47 → 0.50** (drops the unmaintained `rustybuzz`/`ttf-parser` chain), **scraper 0.20 → 0.29** (drops unmaintained `fxhash`); `cargo update` of all compatible dependencies.
- SSH server migrated to the new russh handler API (`auth_publickey_offered` pre-check + `auth_publickey` on the verified key, `ChannelOpenHandle`, `run_stream` returns a session future that is now awaited). Authorized keys are compared by key material, so a changed comment no longer matters. The existing PKCS#8 ED25519 `host_key` file still loads unchanged (covered by a new unit test).
- Remaining `cargo audit` notes (unmaintained only, no vulnerabilities): `chrono` (via russh-util) and `paste` (via image/rav1e AVIF encoder).

## [0.6.0] — 2026-09-17

### 🪟 Desktop Environment Primitives & Window Management
- **Stacking Contexts & `z-index`**: Full CSS stacking order implementation in `oxiterm-renderer` and `oxiterm-proto`. Elements with higher `z-index` render on top of lower ones, enabling multi-window desktop layering.
- **Reverse-Order Hit Testing**: `HitTester::find_node` traverses layers in descending paint order, ensuring top-most elements (floating windows, dialogs, popups) reliably receive mouse clicks and interactions first.
- **Positioning (`position: absolute / fixed`)**: Inset offsets `top`, `bottom`, `left`, `right` integrated with Taffy 0.5+ and character cell grid coordinates.
- **Pointer Drag & Drop (`draggable` / `drag-handle`)**: Zero-drift pointer capture state machine in `EventLoop` supporting window movement, coordinate synchronization to `StateManager` (`drag-state-x`, `drag-state-y`), and drop completion actions (`event-drag-end`).
- **OxiDESK Window Features**: Interactive window collapse (shading into titlebar), floating dock mode, and taskbar restore with unified drag coordinate preservation.

### ⚡ Physics-Based Animations & CSS Transitions
- **Non-Linear Timing Solvers**: Integrated numerical Newton-Raphson `CubicBezierSolver` (`ease`, `ease-in`, `ease-out`, `ease-in-out`, `cubic-bezier(...)`) and second-order differential equation `SpringSolver` (`spring(mass, stiffness, damping)`).
- **Declarative Style-State Bindings**: Added `bind-width`, `bind-height`, `bind-top`, `bind-left`, `bind-opacity`, and `bind-z-index` to THTML/TCSS, enabling reactive state actions (`event-htmx`) to trigger smooth physical animations.
- **Target Baseline Restoration**: Implemented `AnimationController::restore_baselines` to eliminate target corruption from intermediate in-flight ticks, ensuring glitch-free interpolation.
- **Adaptive 60 FPS EventLoop**: Dynamic 16ms ticking during active transitions with instantaneous 0.0% CPU drop on idle.

### 🎨 Renderer & DOM Enhancements
- **Button Element Support**: Native intrinsic sizing and text rendering for `<button>` tag elements.
- **Opacity Blending**: Cell-level RGB color blending for translucent elements (`opacity: 0.0` to `1.0`).

### 🛠️ Authoring Tooling & Layout Linter
- **`lint_layout.py` Updates**: Added validation for positioning, `z-index`, opacity, and parenthesized transition arguments (`spring(...)`). Added dynamic dimension awareness for `bind-width` and `bind-height` to prevent false vertical budget (`W005`) errors. All 36 example files pass `--strict` with 0 errors.

### 📖 Architecture Blueprints & Roadmaps
- **`docs/retro-desktop-environment.md`**: Blueprint for turning OxiTerm into a standalone lightweight Desktop Environment (OxiDESK / OxiDE) for vintage Linux hardware (Pentium II/III/4, 64–512 MB RAM).
- **`docs/embedded-iot-platform.md`**: Blueprint for OxiTerm Embedded on IoT SBCs, machine HMIs, and direct `/dev/fb0` Linux framebuffer blitting (`oxiterm-fb`).
- **`docs/IDEAS.md`**: Central roadmap catalog including Reactive Hover States (`:hover`) and Any-Event mouse tracking (`1003h`).

### 🎵 Spotify App Server Modernization & Stability
- **Animated Progress Bar**: Modernized desktop and mobile templates (`examples/spotify/panel.thtml`, `panel_mobile.thtml`) with continuous linear CSS width transitions (`transition: width 1s linear;`) driven by `bind-width="progress_cols"` and `bind-width="progress_cols_mob"` with exact track duration/position labels.
- **Floating Draggable Volume Mixer**: Added an interactive draggable mixer modal (`position: absolute; z-index: 20; draggable="true" drag-handle="true"`) with spring-physics volume animation (`transition: width 250ms spring(120, 12, 1);`, `bind-width="vol_cols"`).
- **Safe Navigation Glyphs**: Replaced ambiguous Unicode arrows (`◄◄`, `►►`) with ASCII equivalents (`&lt;&lt;`, `&gt;&gt;`), achieving 100% linter compliance (`lint_layout.py --strict`) without hit-box displacement.
- **Thread-Safety & Concurrency**: Safeguarded background polling loops against `RuntimeError: dictionary changed size during iteration` by passing thread-safe `dict(active_oxiterm_sessions)` snapshots to worker threads.
- **Graceful Token Expiry Handling**: Updated `get_user_by_session_token` to return `None` when refresh token fails on expired sessions, cleanly breaking polling cycles without 401 error loops.

## [0.5.0] — 2026-07-24

### 🎵 Spotify Control Center Showcase Application (Plan 2.5 / 2.6)
- **Spotify Control Center**: Complete multi-user showcase application (`spotify-app-server/`) featuring Spotify OAuth 2.0 PKCE authentication, live background track playback polling, state patch updates via `POST /sessions/{id}/patch`, and multi-device UI (`spotify_panel.thtml` for Web/SSH and `spotify_panel_mobile.thtml` for Mobile).
- **Renamed Demo Directory**: Renamed `demo/` → `spotify-app-server/` with full git history preservation (`git mv`) to distinguish feature examples (`examples/`) from full application backends.
- **Documentation & Verification Suite**: Comprehensive documentation audit across `docs/` (`app-server-guide.md`, `thtml-reference.md`, `getting-started.md`, `spotify-demo.md`, `ARCHITECTURE.md`), eliminating inaccurate feature claims (D-Bus transport / Rive runtime) and updating script paths (`$BASH_SOURCE`).

### 🛡️ Security Hardening & App Server Protocol (Plans 2.5, 2.5b, 2.5c)
- **Fail-Closed App Authorization**: Both boundary endpoints (`POST /patch` on OxiTerm and `POST /events` on Python/FastAPI) enforce fail-closed authentication. Missing or empty `OXITERM_APP_TOKEN` acts as a circuit breaker, causing `/patch` to return `404 Not Found` (disabled).
- **Mutual Bearer Authentication**: `AppDispatcher` attaches `Authorization: Bearer <token>` to all event dispatches. Application servers verify requests with constant-time string comparison (`secrets.compare_digest`).
- **OAuth State Hardening**: `state` parameter in OAuth flow is time-limited (TTL 600 s) and strictly single-use (`pop()`).
- **Strict Session Isolation**: Eliminated cross-session fallback queries (`ORDER BY last_seen`) and session-token leaks in state patches or server logs.
- **XSS & Template Sanitization**: HTML escape applied to error query parameters on `/callback`.
- **Docker Test Pipeline**: Separated production `Dockerfile` from `Dockerfile.test`. Tests run exclusively inside Docker using an isolated `tmp_path` SQLite database.
- **Versioned Git Hooks**: Integrated `gitleaks` pre-commit hook under `.githooks/pre-commit`.
- **Shared Rust Test Guard**: Extracted `EnvGuard` into `crate::test_env` to serialize environment variable mutations across `web.rs` and `dispatcher.rs` unit tests without race conditions.

## [0.4.0] — 2026-07-19

### 🖥 Web Client & Responsive Design
- **Custom WASM Canvas Renderer**: The browser client is a purpose-built `WebTerminal` (Rust → WASM, `oxiterm-web`) that paints the cell grid onto an HTML `<canvas>` — it does **not** use xterm.js. A single responsive `index.html` is served at `/` for all devices.
- **Mobile-Responsive Layouts**: Client-side viewport classification (`< 800px` = mobile) with a `0x11` viewport-sync protocol, server-side hot swap (`SwitchViewport`), and automatic `_mobile.thtml` template resolution (mobile grid `48x30`).
- **DPR-Aware Rendering**: Device-pixel-perfect canvas sizing; pixel↔cell hit-mapping (clicks, wheel, media overlays) uses the true rendered cell size so hit targets stay aligned on any zoom/DPI.
- **Mouse-Wheel Scrolling (web)**: The wheel scrolls a few lines per notch via the existing wheel-mouse path, throttled to avoid flooding.

### 🔌 Sessions, Identity & App Server (Plan 2 / 2.1 / 2.2)
- **Session Reattachment & Takeover**: Browser sessions persist server-side and can be reattached via a `?session=<token>` token; opening a new tab takes over the session (old connection notified via `0xFF`). Session tokens are moved to `sessionStorage` and stripped from the URL.
- **Auto-Reconnection**: Exponential backoff capped at 8s; reattaching with a different `?page=` navigates the session.
- **Identity in App-Server Payloads**: `event-htmx` dispatch payloads now also carry optional `username` and `auth_method` fields alongside `action` / `state` / `session_id`.
- **Activation Integrity**: The input throttle no longer swallows mouse/keyboard activation (Plan 2.2) — a Press always runs hit-test → activation.

### 🧱 Layout, Rendering & Input Fixes
- **Word Wrapping**: `<text>` now supports `wrap: word`, resolved through Taffy measure functions so height follows the final wrapped width (previously auto-width text never wrapped).
- **`<for>` Loop Templates**: Added the `<for each="listKey">` element — its child template is cloned once per item of a `List` state value, with `{item}` substituted in text.
- **Clickable Hit Boxes**: A clickable `<text>` node's layout width now equals its rendered glyph span (min-width floor), so every visible column activates it.
- **Scrolling**: Vertical centering tracks the true content extent (bottom of the document is now reachable); a consistent position-model status indicator (`line X/Y` + bar + %); auto-scroll-to-focused fires only when focus changes, so it no longer fights manual scrolling.
- **Text Input**: Fixed a regression where character input was gated behind the Enter key — typing now updates the focused input's `bind-value` state on every keystroke again.
- **Ambiguous-Width Glyph Handling**: Hardened the whole "clickable label drifts off its hit box" class across all render paths — unambiguous focus-ring/label glyphs, an SSH-emitter cursor re-anchor after ambiguous glyphs, and the web cell-size fix above. A load-time warning and a test guard flag ambiguous-width glyphs used inside clickable labels.

### 🧩 Engine, Media & Accessibility (mid-cycle, since 0.3.0)
- **Input Primitives**: `<input>` with `bind-value`, real-time `TextInput`, and the `AppDispatcher` that POSTs `event-htmx` actions + state to an external App Server and applies returned JSON state patches.
- **Reactive StateManager Growth**: Dynamic tab highlighting and multi-action `event-htmx` chains (`a;b` / `a,b`); state patching applied back into the live session.
- **Scroll & WASM Pipeline**: Server-side scroll rendering and the WASM web rendering path (the "v0.4 pipeline"), including a 6-byte binary cell-diff protocol shared with the web client.
- **Accessibility Layer**: `LinearFrameSink` (`--a11y`) renders the document as a linear text tree for screen readers. The AT-SPI/D-Bus API surface (`DBusBridge`, `register_at_spi`, `update_focus`) is a **skeleton without transport implementation** — no D-Bus connections are established at runtime.
- **Media Buffering**: Frame buffering for video/animation media alongside the SVG/asset caches.
- **Parser & Server Robustness**: CSS-comment stripping, HTML-entity decoding, SSH hot-reload, resilient file watching, and a fix for a navigation focus leak on hidden (`bind-show`) nodes.
- **Web Fixes**: Resolved coordinate translation / connection-init hang and a blank-screen bug (canvas clear-dimension init + handshake packet ordering).
- **Plan 2 App Primitives**: Audit repairs, identity plumbing, and app-server primitives (see identity fields above); expanded contract/unit test coverage.

## [0.3.0] — 2026-05-22

### 🎨 Vector Graphics & Interactive Animations
- **High-Fidelity SVG Rendering**: Integrated `resvg` and `tiny-skia` for rendering SVG vectors.
- **Lottie & Rive Procedural Rendering**:
  - Implemented procedural vector loading spinner animation for `.json` Lottie loops.
  - Implemented procedural Rive toggle switch reacting dynamically to hover and click coordinates.
- **Playback Registry & Event Loop Ticking**:
  - Designed `PlaybackRegistry` to track active animation states, timelines, and hover/click variables.
  - Updated the event loop to scale timeout from `5ms` to `66ms` (15 FPS) during active animations.
- **Interactive Mouse Mapping**: Automated cell-relative mapping for click and hover events within layout bounds.
- **Fast Sixel Encoder**: Pre-allocated 256-color palette quantization in Sixel codec to optimize rendering performance.
- **Caching Layer**: Implemented thread-safe `SvgCache` and resolution-indexed `AssetCache`.

### 🌐 Web Console & Raster Graphics
- **Web Console (Canvas)**: Added the browser console with Canvas-based rendering over WebSocket, letting apps run in a browser with no install.
- **Sixel & Kitty Graphics**: Added raster image rendering via the Kitty Graphics Protocol and a Sixel codec, with automatic terminal-capability negotiation and fallback.
- **QA Hardening**: Resolved QA Audit v3 issues across the server and parser (resource base-directory resolution, edge-case fixes).

### 🚀 Examples & Integration
- **Vector Demo Showcase**: Added `mascot.svg`, `loader.json`, and `toggle.riv` to `examples/`.
- **Linked Dashboard**: Updated default `hello.thtml` page to link to the new Vector & Animation Demo page.

## [0.2.0] — 2026-05-09

### 🚀 Major Architecture Upgrade
- **StateManager v2**: Introduced a fully reactive, subscription-based state management system. 
  - Supports typed values: `Int`, `Str`, `Bool`, and `List`.
  - Precise re-rendering: Only nodes affected by a state change are updated.
  - Native HTMX-style actions: `inc`, `dec`, `toggle`, `set`, `append`, `clear`.
- **TCSS Inline Styles**: Integrated the TCSS engine directly into THTML.
  - Use `style` attribute on any node (e.g., `<box style="fg: red; padding: 1;">`).
  - Support for named colors and TUI-friendly aliases (`fg`, `bg`).
  - Integrated into the `THTMLParser` pipeline.

### 🛡 Security & Stability
- **SSH Hardening**: Fixed a critical vulnerability where unauthorized users could log in if no password was configured.
- **HTMX Sanitization**: Added strict validation for `event-htmx` and `bind-state` to prevent path traversal and ANSI injection.
- **Memory Safety**: Resolved complex borrow checker issues in the rendering loop for better performance and reliability.
- **Improved Testing**: Added 22 comprehensive unit tests covering the state manager, parser, and renderer.

### 🛠 CLI & Developer Tools
- **Hot Reload Improvements**: More robust file watching for THTML development.
- **Optimized Release**: Binned binaries are now significantly smaller and faster.

## [0.1.0] — 2026-05-08

Initial foundation — the "TUI as a website" engine (Sprints 0-6) and first CLI release.

### 🏗 Core Engine & SSR Pipeline
- **Workspace Layout**: Split into `oxiterm-proto`, `oxiterm-renderer`, `oxiterm-server`, `oxiterm-a11y`, `oxiterm-web`, and `oxiterm-cli` crates.
- **THTML Parser**: `nom`-based parser building a DOM arena from THTML markup, with tag/attribute sanitisation.
- **TCSS Styling**: Terminal-CSS engine (colors, flexbox properties, padding/margin, borders) with a `<style>` block cascade.
- **Layout Engine**: Flexbox layout via **Taffy**, mapping the DOM onto a terminal cell grid.
- **Rendering & Diffing**: `CellBuffer` frame rendering and a `DoubleBuffer` diff engine that emits a minimal ANSI escape stream (cursor moves, colors) per frame.

### 🔌 Transport, Input & Resilience
- **SSH Server (russh)**: Asynchronous SSH daemon negotiating PTY dimensions and terminal capabilities (Kitty Graphics, SGR mouse) via DA1.
- **Input Decoding**: `InputStateMachine` parsing Kitty/SGR keyboard and mouse byte streams, driven by a non-blocking Resilient Reactor Thread (RRT).
- **Backpressure & Rate Limiting**: `BoundedFrameChannel` congestion control (safe frame dropping for slow clients) and a connection rate limiter.
- **Metrics**: Prometheus metrics endpoint.

### ♿ Accessibility & 🛠 CLI
- **Accessibility Groundwork**: AT-SPI / a11y layer foundations for screen-reader output.
- **CLI Release**: `oxiterm-cli` with `serve` (host a `.thtml` app over SSH + Web), `demo`, and `check` (template validation) commands.
- **Production Hardening**: Security-audit fixes across the transport layer and stabilised builds.

---
*This changelog was reconstructed from the full commit history; pre-0.2.0 entries summarise the foundational sprints.*

