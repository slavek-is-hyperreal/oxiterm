# Fast JSON Parsing and Serialization for OxiScript (`std/json`)

Status: research report, 2026-12-04. Read-only analysis against this repository worktree, local `~/.cargo/registry` crate sources, and published literature/benchmarks. Nothing outside `docs/research/` was modified.

Evidence tags used throughout:
* **[code]** — directly observed in this repository or `~/.cargo/registry` crate sources.
* **[measured]** — published benchmark measurement with explicit source, hardware, and dataset.
* **[source]** — verified claim from an opened web search result, paper abstract/metadata, or upstream README.
* **[unverified]** — exact figure or detail not directly observable in the sources retrieved during this session (marked explicitly rather than extrapolated).
* **[estimate]** — engineering projection for OxiScript targets, to be verified in OxiPerf.

---

## 1. Survey of Fast JSON Parsers and Numerical Algorithms

### 1.1 Parser Survey

#### `simdjson` (C++, Apache-2.0)
* **References:** Langdale & Lemire, *"Parsing Gigabytes of JSON per Second"*, VLDB Journal 2019 ([arXiv:1902.08318](https://arxiv.org/abs/1902.08318)); Keiser & Lemire, *"On-Demand JSON: A Better Way to Parse Documents?"*, Software: Practice and Experience 2024 ([arXiv:2312.17149](https://arxiv.org/abs/2312.17149)); [github.com/simdjson/simdjson](https://github.com/simdjson/simdjson) **[source]**.
* **Architecture — Stage 1 / Stage 2 split:**
  1. **Stage 1 (structural indexing + UTF-8 validation):** Processes 64-byte SIMD blocks (AVX2 / ARM NEON / SSE4.2) without branches. Builds bitmasks for backslashes, quotes, whitespace, and structural characters (`{ } [ ] : ,`), uses prefix-XOR (via `pclmulqdq` carry-less multiplication on x86 or NEON `vmull_p64`) to identify bytes inside string literals, extracts structural indices (`ctx` bitmask -> `tzcnt` / trailing-zero extraction loop), and validates UTF-8 in parallel (Keiser & Lemire, *"Validating UTF-8 in Less Than One Instruction Per Byte"*, [arXiv:2010.03090](https://arxiv.org/abs/2010.03090)) **[source]**.
  2. **Stage 2 (DOM / tape construction):** Walks the structural index array to build a compact flat "tape" (64-bit typed tokens + string buffer), parsing numbers and unescaping strings only at structural boundaries **[source]**.
  3. **On-Demand API (2024):** Keeps Stage 1's structural index, replaces Stage 2's eager tape/DOM materialization with a forward cursor/iterator that parses numbers, unescapes strings, and skips unrequested subtrees lazily on access **[source]**.
* **Published throughput:**
  * **VLDB 2019 DOM parser:** ~2.2 GB/s on `twitter.json` on Intel Skylake 3.4 GHz, using roughly a quarter of RapidJSON's instructions ([arXiv:1902.08318](https://arxiv.org/abs/1902.08318)) **[measured]**.
  * **yyjson_benchmark comparison:** 1.52 GB/s parse / 0.61 GB/s stringify on `twitter.json` (AWS EC2 AMD EPYC 7R32, gcc 9.3); 2.19 GB/s parse / 0.80 GB/s stringify on `twitter.json` (Apple iPhone 12 Pro / A14, clang 12) ([yyjson_benchmark](https://ibireme.github.io/yyjson_benchmark/)) **[measured]**.
  * **On-Demand (2024):** Geometric mean 3.3–3.6 GiB/s across full-traversal benchmarks (vs ~1.9–2.1 GiB/s eager DOM), and 8.0–8.7+ GiB/s (~7 GB/s on partial Twitter field extraction) when skipping unaccessed fields ([arXiv:2312.17149](https://arxiv.org/abs/2312.17149); hardware model not printed in retrieved snippet — **[unverified hardware label]**) **[measured]**.

#### `yyjson` (C, MIT)
* **Reference:** [github.com/ibireme/yyjson](https://github.com/ibireme/yyjson) and [github.com/ibireme/yyjson_benchmark](https://github.com/ibireme/yyjson_benchmark) **[source]**.
* **What makes it fast (no explicit SIMD intrinsics):** Pure ANSI C / C89-compatible single-pass scalar parser that relies on:
  * **Contiguous arena / flat array of fixed-size `yyjson_val` nodes** (16 bytes per value, linked via array offsets/next pointers instead of per-node `malloc`).
  * **Tight compiler-friendly byte loops** (auto-vectorized where the C compiler sees fit, without `pclmulqdq` or hand-written intrinsics), branchless character classification tables, and fast integer/float parsing (custom fast path) and printing **[source]**.
  * **In-situ mode:** Mutates the input buffer in place to store unescaped strings, avoiding string copies completely **[source]**.
* **Published throughput (`twitter.json`, 616.7 KB):**
  * **AWS EC2 AMD EPYC 7R32 (gcc 9.3):** `yyjson` 1.72 GB/s parse / 1.42 GB/s stringify; `yyjson (insitu)` 1.80 GB/s parse / 1.51 GB/s stringify ([yyjson_benchmark](https://ibireme.github.io/yyjson_benchmark/)) **[measured]**.
  * **Apple A14 (iPhone 12 Pro, clang 12):** `yyjson` 2.39 GB/s parse / 2.01 GB/s stringify; `yyjson (insitu)` 3.51 GB/s parse / 2.41 GB/s stringify ([yyjson_benchmark](https://ibireme.github.io/yyjson_benchmark/)) **[measured]**.
  * Exact `citm_catalog.json` and `canada.json` GB/s numbers from `yyjson_benchmark`: **[unverified exact figure]** (sources report `yyjson` leads or rivals `simdjson` on `canada.json` due to direct float parsing during the single pass).

#### `sonic-cpp` (C++, Apache-2.0) and `sonic-rs` (Rust, Apache-2.0)
* **References:** [github.com/bytedance/sonic-cpp](https://github.com/bytedance/sonic-cpp), [github.com/cloudwego/sonic-rs](https://github.com/cloudwego/sonic-rs) **[source]**.
* **What makes them fast:**
  * Hybrid SIMD acceleration (AVX2/SSE/NEON) for whitespace skipping, quote/escape scanning inside long strings, and fast float parsing (`STOA`), combined with **direct struct deserialization** (`serde` in `sonic-rs`) and **lazy/pointer fast-forward** extraction rather than forcing a full intermediate `simdjson`-style tape allocation **[source]**.
  * `sonic-rs` reports >1.5 GB/s on `twitter.json` (up to multi-GB/s depending on CPU and checked vs unchecked UTF-8 / lazy pointer queries; exact CPU/number table from `sonic-rs` README not fully printed in retrieved snippets — **[unverified exact figure]**) **[source]**.

#### `simd-json` (Rust, MIT OR Apache-2.0)
* **Reference:** [github.com/simd-lite/simd-json](https://github.com/simd-lite/simd-json) (adapted from `simdjson`; note: `simd-json` crates on crates.io use `MIT OR Apache-2.0`, mirroring `simdjson` Apache-2.0 heritage — exact `Cargo.toml` license string **[unverified]** in local registry as `simd-json` is not cached locally).
* **Architecture:** Ports `simdjson`'s 3-phase SIMD structural indexing + tape model to Rust (`OwnedValue` / `BorrowedValue` / `serde` integration). Requires an aligned/mutable padded input buffer and benefits heavily from custom allocators (`mimalloc`/`jemalloc`) **[source]**.
* **Published throughput (`serde-rs/json-benchmark`):**
  * `citm_catalog.json`: ~720–1,220 MB/s; `twitter.json`: ~760–1,050+ MB/s (hardware CPU/compiler flags varied across cited runs — **[unverified exact CPU label]**) **[measured]**.

#### `serde_json` (Rust, MIT OR Apache-2.0)
* **Reference:** `serde_json 1.0.154` inspected in `~/.cargo/registry` (`Cargo.toml:36`, `src/de.rs`, `src/read.rs`, `src/lexical/mod.rs`) **[code]**; [github.com/serde-rs/json](https://github.com/serde-rs/json).
* **Architecture:** Single-pass scalar recursive-descent `Deserializer<R>` over `Read<'de>` (`StrRead`, `SliceRead`, `IoRead`):
  * **Zero-copy borrowing:** `parse_str` returns `Reference::Borrowed(&'de str)` directly into the input when no `\` escape occurs, falling back to a reusable `scratch: Vec<u8>` buffer (`Reference::Copied`) only when escapes exist (`src/read.rs:67`) **[code]**.
  * **Numbers:** Distinguishes `u64`, `i64`, and `f64` (`ParserNumber` enum in `src/de.rs:109-115`), using a condensed `lexical` float parser (`src/lexical/mod.rs`) for round-trip `f64`, and `ryu` + `itoa` for formatting **[code]**.
  * **DoS protection:** Built-in `remaining_depth: u8` initialized to **128** (`src/de.rs:63`) **[code]**.
* **Published throughput (`serde-rs/json-benchmark`):**
  * `Value` DOM: ~270–300 MB/s on `twitter.json`, ~280–320 MB/s on `canada.json`, ~400–420 MB/s on `citm_catalog.json`; typed `struct` deserialization: ~550–810+ MB/s on `twitter.json`, ~580 MB/s on `canada.json` (exact benchmark CPU not printed in retrieved snippet — **[unverified exact CPU label]**) **[measured]**.

#### `RapidJSON` (C++, MIT)
* **Reference:** [github.com/Tencent/rapidjson](https://github.com/Tencent/rapidjson); [github.com/miloyip/nativejson-benchmark](https://github.com/miloyip/nativejson-benchmark) **[source]**.
* **Architecture:** Recursive-descent scalar parser with optional **SSE2/SSE4.2/NEON SIMD** whitespace/string-scan skipping, **in-situ parsing** (overwrites input buffer to unescape strings), custom chunked memory pool allocator (`MemoryPoolAllocator`), custom `strtod` fast path (`kParseFullPrecisionFlag` vs fast approximation), and `Grisu2` float formatting **[source]**.
* **Published throughput:** Typically 0.5–1.0 GB/s on desktop x86 depending on dataset and flags (~4× more instructions per byte than `simdjson` on `twitter.json` per [arXiv:1902.08318](https://arxiv.org/abs/1902.08318)) **[source]**. Exact per-dataset GB/s numbers on Skylake: **[unverified exact figure]**.

#### `jiter` (Rust, MIT)
* **Reference:** [github.com/pydantic/jiter](https://github.com/pydantic/jiter) **[source]**.
* **Architecture:** Minimalist iterative/cursor JSON parser in Rust built for `pydantic-core`, emphasizing partial parsing, low-overhead value iteration (`Jiter`), aggressive string/key caching (`cache_mode`), and fast scalar number/string scanning **[source]**.
* **Throughput:** Benchmarks in `pydantic/jiter` are reported in `ns`/iteration relative to `serde_json` rather than GB/s on `nativejson-benchmark` (`twitter.json` / `canada.json` GB/s: **[unverified]**) **[source]**.

### 1.2 Number Parsing & Printing

* **Number parsing — Eisel-Lemire (`fast_float`):**
  * Lemire, *"Number Parsing at a Gigabyte per Second"*, Software: Practice and Experience 51(8), 2021 ([arXiv:2101.11408](https://arxiv.org/abs/2101.11408)); [github.com/fastfloat/fast_float](https://github.com/fastfloat/fast_float) (triple-licensed **Apache-2.0 / MIT / BSL-1.0**) **[source]**.
  * Technique: Parses up to 19 decimal digits into a `u64`, uses a precomputed 128-bit power-of-5 table and 128-bit multiplication to compute the exact binary64 significand and rounding bits for >99% of inputs without heap allocation or big-integer loops, falling back to an exact multi-precision algorithm only on halfway ties **[source]**. Achieves 4×–10× over `strtod` (>1 GB/s on Intel Skylake / AMD Rome) **[source]**.
  * **Status in OxiScript:** **Already implemented!** `oxiscript/std/string.oxs:468-600+` (`parseFloat`) implements Clinger (1990) + Eisel-Lemire 128-bit (44-entry coarse power-of-5 table via `switch`, avoiding array-literal local limits) + exact `BigUint` fallback capped at 768 digits + sticky bit **[code]**. What `std/json` still needs is **strict RFC 8259 lexical validation** (rejecting `+`, leading zeros like `01`, `.5`, `1.`, `NaN`, `Infinity`) and **8-digit SWAR integer parsing** for integer paths **[code]**.
* **Number printing — Ryu, Dragonbox, Schubfach:**
  * **Ryū** (Ulf Adams, PLDI 2018; C upstream Apache-2.0/BSL-1.0; Rust `ryu 1.0.23` `Apache-2.0 OR BSL-1.0` inspected in `~/.cargo/registry/src/.../ryu-1.0.23/Cargo.toml:37` **[code]**): ~21 ns (`f32`) and ~31 ns (`f64`) on uniform random bit patterns (`ryu/src/lib.rs:64-66`, **[measured]** by upstream; hardware not specified in `lib.rs`).
  * **Schubfach** (Raffaello Giulietti, *"The Schubfach way to render doubles"*; original reference **MIT**; integrated into OpenJDK under **GPLv2 + Classpath Exception**) **[source]**.
  * **Dragonbox** (Junekey Jeon, [github.com/jk-jeon/dragonbox](https://github.com/jk-jeon/dragonbox); **Apache-2.0 with LLVM Exception OR BSL-1.0**): combines Schubfach's pigeonhole exponent estimation with Grisu-style bounds to minimize `128×64` multiplications; beats or matches Ryu and Schubfach in `dtoa-benchmark` **[source]**.
  * **Status in OxiScript:** `oxiscript-rc/src/rt.rs:2137` currently formats floats via Rust `core::fmt::Debug` (Grisu + exact fallback, ~25 KB Wasm per `oxiscript-text-json-perf.md` **[code]**). Upgrading to Dragonbox or Schubfach (permissive MIT/Apache-2.0) is low-priority until `float_text` proves hot in OxiPerf, and must remain bit-identical to `abi.md` §3.1 rules (`[1e-4, 1e16)` positional, no `.0`, no `+` in exponent).

### 1.3 Summary Comparison Table

| Parser | Core Technique | Published Throughput (Source, Hardware, Dataset) | Licence |
|---|---|---|---|
| **simdjson (DOM)** | 2-stage SIMD (64B bitmasks, `pclmulqdq` quote mask, UTF-8 SIMD, flat tape) | **2.2 GB/s** on `twitter.json`, Intel Skylake 3.4 GHz ([arXiv:1902.08318](https://arxiv.org/abs/1902.08318)); **1.52 GB/s** on AMD EPYC 7R32 / **2.19 GB/s** on Apple A14 ([yyjson_benchmark](https://ibireme.github.io/yyjson_benchmark/)) **[measured]** | Apache-2.0 |
| **simdjson (On-Demand)** | Stage 1 SIMD index + lazy cursor (no eager tape/DOM) | **3.3–3.6 GiB/s** geomean full scan; **8.0–8.7+ GiB/s** selective ([arXiv:2312.17149](https://arxiv.org/abs/2312.17149); hardware **[unverified]**) **[measured]** | Apache-2.0 |
| **yyjson** | Single-pass ANSI C scalar, contiguous 16B node arena, branchless LUTs, optional in-situ | `twitter.json`: **1.72 GB/s** (std) / **1.80 GB/s** (in-situ) on AMD EPYC 7R32; **2.39 GB/s** / **3.51 GB/s** on Apple A14 ([yyjson_benchmark](https://ibireme.github.io/yyjson_benchmark/)) **[measured]** | MIT |
| **sonic-cpp** | AVX2/SSE whitespace & string scan, `STOA` floats, direct/lazy access | ~1.5–2× RapidJSON ([github.com/bytedance/sonic-cpp](https://github.com/bytedance/sonic-cpp); exact GB/s **[unverified]**) **[source]** | Apache-2.0 |
| **sonic-rs** | SIMD string/whitespace scan + direct `serde` struct / lazy pointer | >1.5 GB/s on `twitter.json` ([github.com/cloudwego/sonic-rs](https://github.com/cloudwego/sonic-rs); exact hardware/table **[unverified]**) **[source]** | Apache-2.0 |
| **simd-json (Rust)** | 3-phase SIMD tape + `OwnedValue`/`BorrowedValue` | **760–1,050+ MB/s** (`twitter.json`), **720–1,220 MB/s** (`citm_catalog.json`) (`serde-rs/json-benchmark`; hardware **[unverified]**) **[measured]** | MIT / Apache-2.0 (inherits simdjson Apache-2.0) |
| **serde_json** | Single-pass recursive descent, zero-copy `&str` when unescaped, `lexical` + `ryu`/`itoa`, depth cap 128 | Value: **270–300 MB/s** (`twitter.json`), **280–320 MB/s** (`canada.json`), **400–420 MB/s** (`citm_catalog.json`); Struct: **550–810+ MB/s** (`twitter.json`) (`serde-rs/json-benchmark`; hardware **[unverified]**) **[measured]** | MIT OR Apache-2.0 |
| **RapidJSON** | Scalar + optional SSE2/SSE4.2/NEON scan, in-situ, pool allocator, Grisu2 | ~0.5–1.0 GB/s typical (~4× instructions of `simdjson` per [arXiv:1902.08318](https://arxiv.org/abs/1902.08318); exact Skylake GB/s **[unverified]**) **[source]** | MIT |
| **jiter** | Minimalist iterative Rust cursor, key/string cache, partial parse | Reported in `ns` vs `serde_json` ([github.com/pydantic/jiter](https://github.com/pydantic/jiter); GB/s **[unverified]**) **[source]** | MIT |
| **cuJSON (GPU)** | Branch-minimal GPU UTF-8 validation, structural indexing, parallel scan + `pair_pos` | **~35 GiB/s** kernel-only, **8.5–15.5 GB/s** incl. PCIe transfer, **~4 GB/s** end-to-end query on NVIDIA A100 (ASPLOS '26; [github.com/ucr-systems/cuJSON](https://github.com/ucr-systems/cuJSON) / author summary) **[measured]** | **[unverified]** |
| **GpJSON (GPU)** | GPU structural index + *in situ* JSONPath query engine on NDJSON | **≥2.9×** over parallel CPU parsers, **6–8×** over RAPIDS cuDF on NVIDIA A100 (PVLDB 2025) **[measured]** | **[unverified]** |

---

## 2. Applicability to OxiScript's Three Execution Targets

### 2.1 Target (a): Core Wasm in `wasmi 2.0.3` (Interpreter)

**Verified runtime constraints (`oxiscript-runtime` & `wasmi 2.0.3`):**
* **Per-instruction dispatch & fuel dominate:** On `bench/oxiperf/results/2026-11-26-i5-3450/report.md:83-85`, `json_tokenize` (6,000 records × ~80 B ≈ 480 KB) took **138 ms** (119.7M fuel ≈ **250 fuel/byte**) in `oxiscript-wasmi` vs **1.42 ms** in `rust-native` (**97× slower**) **[measured, code]**.
* **SIMD128 status in `wasmi 2.0.3`:**
  1. `oxiscript-runtime/Cargo.toml:28` compiles `wasmi` with the `"simd"` Cargo feature *solely* so `Host::with_options` can explicitly disable `.wasm_simd(false)` and `.wasm_relaxed_simd(false)` (`oxiscript-runtime/src/runtime.rs:182-186`) **[code]**.
  2. Thus **Core Wasm (`device` target) cannot emit `v128` at all** (`OXS-E0408`/`E0411`) **[code]**.
  3. Even when `8.3a` enables `wasm_simd(true)` on `web`/`server`, inspection of `wasmi_core-2.0.3/src/simd.rs:243-281` confirms **`wasmi` has NO `core::arch` hardware SIMD intrinsics**: every `v128` instruction executes a fixed Rust `[T; N]` loop (`lanewise_binary`, etc.) **[code]**. Its only speedup inside `wasmi` comes from doing 1 interpreter dispatch + 1 fuel charge (`wasmi-2.0.3/src/engine/costs.rs:534-537`) per 8–16 bytes instead of 8–16 dispatches **[code]**.

**Technique verdict for `wasmi`:**

| Technique | Worth it in `wasmi`? | Why |
|---|---|---|
| **Two-stage `simdjson` structural index + tape** | **No** | Without hardware SIMD, building a structural index and a tape adds an entire extra pass + memory writes/allocations + interpreter dispatches. |
| **Single-pass scalar + LUT (`yyjson`/`serde_json` style)** | **Yes (core)** | Minimizes total Wasm instructions executed per byte. Replacing chained `if (b === ...)` branches with a 256-byte character-class LUT (`switch` or `array.const` passive data segment once landed) cuts per-byte dispatch count. |
| **Unaligned 8-byte load intrinsic (`i64.load` SWAR)** | **Yes (high ROI)** | Directly cuts interpreter dispatches up to ~8× inside `skipWs`, string-end scanning (`"`/`\`/control `< 0x20` via `haszero`), and 8-digit integer parsing — using plain Core Wasm `i64.load` (zero new Wasm proposals!). Already ranked #6–#9 in `oxiscript-text-json-perf.md` **[code]**. |
| **Zero-copy string spans (cursor) & bulk `memory.copy` unescaping** | **Yes (critical)** | In `jsonpatch.oxs:1036-1090`, `parseStr()` builds `out = out + ...` via pairwise `oxi_str_concat` calls and `s.slice` copies. In `wasmi`, each `oxi_str_new`/`str_concat` allocates on the `oxiscript-rc` slab heap (~100+ fuel overhead). A cursor/span avoids allocation completely on unescaped strings; for escaped strings, a reusable scratch `u8[]` + bulk `appendStr` + one `strFromUtf8Raw` avoids quadratic concatenation. |
| **Bounds-check & array-header hoisting (`8.Perf`)** | **Yes** | `json_tokenize` re-loads `array.len` and `array.data` 3× per digit (`oxiscript-text-json-perf.md:11`) **[code]**. Hoisting `str.len` and operating on `string` via `byteAt` / `str.load64` eliminates double-indirection. |
| **`v128` (after `8.3a`)** | **Marginal in `wasmi`** | Saves interpreter dispatches (16 bytes/op vs 8 bytes/op for SWAR `i64`), but `v128` has no carry-less multiply (`pclmulqdq`) in Core Wasm SIMD128, and `device` forbids `v128`. SWAR `u64` works on *all* targets including `device`. |

---

### 2.2 Target (b): Native via `w2c2 -> C`

**Verified toolchain behavior (`oxiscript-native/src/tool.rs`):**
* `w2c2` translates Core Wasm to C, compiled via `cc -O2 -ffp-contract=off -fno-strict-aliasing` (`tool.rs:224-228`), with `-DW2C2_RUNTIME_CHECKS=1` by default for trap parity with `wasmi` (and `Checks=false` for the unchecked ceiling) **[code]**.
* `w2c2` supports Wasm `simd128` via `<simde/wasm/simd128.h>` (MIT), which GCC/Clang lower to SSE/AVX/NEON on desktop/SBC targets, **except** on ESP32-S3 Xtensa LX7 (`micro`) where SIMDe falls back to slow scalar C loops (`docs/research/oxiscript-simd-gpu-design.md:77-86`) **[source]**.
* On `json_tokenize`, `oxiscript-text-json-perf.md:11` notes that `w2c2`'s own linear-memory bounds checks (`W2C2_RUNTIME_CHECKS=1`) account for roughly half the gap vs native Rust (**7.7× checked vs 3.9× unchecked**) **[code]**.

**Technique verdict for `w2c2 -> C`:**

| Technique | Worth it on `w2c2 -> C`? | Why |
|---|---|---|
| **SWAR `i64.load` + single-pass branchless scalar (`yyjson` style)** | **Yes (primary)** | `i64.load` compiles to a single 64-bit load (guarded by one bounds check instead of 8 byte checks!). Fewer Wasm memory loads directly halving `W2C2_RUNTIME_CHECKS` overhead. `gcc -O2` cleanly optimizes flat loops and switch/LUT tables. |
| **Flat/arena AST or `JsonCursor` instead of per-object `Map<string, JsonValue>`** | **Yes (huge)** | Every `Map<string, JsonValue>` in `std/collections.oxs:87-96` allocates **6 separate heap objects** (`Map` + 4 backing `Array` headers + 4 data blocks + growth copies!). For small/medium JSON objects, a flat `[key0, val0, ...]` pair array or contiguous tape/arena is dramatically faster in `w2c2` and `wasmi` alike. |
| **Wasm `simd128` (`8.3a`, `web`/`server` only)** | **Yes for scanning (`" \n\r\t \`)** | Via SIMDe, `i8x16.eq` + `i8x16.bitmask` scans 16 bytes/step for quotes/backslashes/control chars/whitespace (10–16 bytes per `W2C2_RUNTIME_CHECKS` check!). **Not** worth implementing full `simdjson` Stage-1 quote-masking without `pclmulqdq` (Core Wasm `simd128` lacks `pclmulqdq`; emulating 64-bit carry-less multiply in `v128` takes ~12–15 vector ops, eroding the gain). |
| **In-situ buffer mutation (`yyjson` / `RapidJSON`)** | **No** | OxiScript `string` is immutable and potentially shared by RC (`abi.md` §2.3) **[code]**. Mutating a `string` breaks language semantics unless restricted to an explicitly owned `u8[]` input API. |

---

### 2.3 Target (c): Planned GPU Path (`8.3f`)

**Roadmap context (`docs/roadmap/oxiscript.md:599-604`):**
* Stage `8.3f` envisions OxiScript `kernel function`s compiled to WGSL (`host:gpu@1`) providing a data-parallel JSON tokenizer/validator (structural index + parallel parse of many documents or one large document), exposed behind the same `std/json` API via `@place(standard|gpu|auto)` **[code]**.
* Gate: exact output and error-position parity with `standard` CPU parser, adversarial safety (zero out-of-bounds reads/writes), and crossover calibration (discrete PCIe vs unified memory) **[code]**.

**Literature findings (`cuJSON` ASPLOS '26, `GpJSON` PVLDB 2025):**
* **How GPU JSON parsing actually achieves 8.5–35 GiB/s:**
  1. **Parallel structural indexing:** Every thread/warp processes a contiguous chunk (e.g., 32–64 bytes packed into `u32`/`u64` bitmasks) to flag structural chars, quotes, and escapes.
  2. **Parallel prefix-XOR / Finite-State scan for in-string state:** Breaking the cross-chunk dependency (whether a quote opens or closes a string, or is escaped by an odd run of `\`) via a parallel prefix-XOR / parallel FSM scan (Mytkowicz et al., ASPLOS 2014; `cuJSON` backslash-parity + quote-parity prefix scan) **[source]**.
  3. **Parallel prefix sum (Blelloch scan) & compaction:** Computes global offsets to scatter structural character positions into a dense `structural[]` index array **[source]**.
  4. **Parallel nesting depth & bracket pairing (`pair_pos`):** `+1` for `{`/`[`, `-1` for `}`/`]`, parallel prefix sum yields depth per token (immediately validating negative depth / unclosed brackets and enforcing `maxDepth` in parallel!), followed by stack-free/monotonic pairing or parallel tree linking **[source]**.
  5. **Batch / NDJSON parallelism (`GpJSON`):** Splitting newline-delimited JSON streams across thread blocks eliminates cross-document dependency entirely for log/telemetry ingestion **[source]**.

**What carries over to OxiScript WGSL (`8.3f`) — and critical catches:**
1. **WGSL has NO 64-bit integers in core WebGPU (`u32` only)** and **no warp-level `pclmulqdq`**. All bitmasking and parallel prefix-XOR in `8.3f` `kernel function`s must be formulated on `u32` (32-byte chunks or 4-byte-packed `u32` words) using workgroup shared memory (`var<workgroup>`) Blelloch scans — **never** `u64` bit-hacks.
2. **Transfer-bound on discrete GPUs:** `cuJSON` drops from **~35 GiB/s** (kernel-only) to **8.5–15.5 GB/s** (transfer-included) on PCIe A100 **[measured]**. For a single < 1 MB JSON payload on CPU `w2c2` or browser JS (`V8`), PCIe upload + WGSL compute dispatch + readback of a full DOM back to Wasm linear memory will be **slower** than CPU parsing.
   * **Where `8.3f` genuinely wins:** (i) **Already-resident or batched NDJSON / multi-MB telemetry** where queries/filters run in WGSL *without* reading back a full AST (`GpJSON` *in situ* model), or (ii) **unified-memory SoCs** (Apple Silicon, integrated GPUs, RPi) on multi-megabyte documents once `8.3e` `Resident<T>` buffers avoid copy-back!
   * **Rule for `@place(auto)`:** Only offload to GPU when `inputBytes >= calibratedThreshold` (and when the caller wants a `JsonIndex`/query or batch parse, rather than materializing millions of RC `JsonValue` objects on the CPU heap, which would bottleneck on CPU RC allocation anyway!).
3. **UTF-8 validation & exact error parity:** `string` in OxiScript is already valid UTF-8 by construction (`abi.md` §2.3) **[code]**; only `parseBytes(u8[])` needs UTF-8 validation. For identical error positions (`8.3f` gate), the GPU structural kernel must detect the **minimum** byte index of any lexical error (unescaped control char `< 0x20`, invalid escape, bracket mismatch, depth > `maxDepth`) via a parallel `min` reduction, or hand off the offending structural token to the scalar validator.

---

## 3. API Design for `std/json` in OxiScript

### 3.1 Existing Baseline in the Repo

Two JSON modules exist today:
1. **`oxiscript/rustlib/json.oxs`** (`rust:json` linked `serde_json` bridge): string-in / string-out only (`validate`, `pretty`, `get(text, pointer)`), capped at `HOST_PAYLOAD_MAX`, non-pure, requires `@rust("json")` **[code]**.
2. **`std-preview/jsonpatch/jsonpatch.oxs`** (hand-written pure OxiScript parser for `fast-json-patch`): defines `JsonValue` with `Map<string, JsonValue>`, `f64` numbers only, no depth limit, allows unescaped control chars `< 0x20`, does not handle UTF-16 surrogate pairs (`\uD83D\uDE00`), accepts non-standard numbers (`+1`, `01`, `NaN`), and allocates repeatedly (`out = out + ...`) in `parseStr` (`jsonpatch.oxs:9-15, 971-1174`) **[code]**.

### 3.2 Architecture Trade-Offs: DOM vs On-Demand Cursor vs Typed Struct Decoding

1. **DOM (`JsonValue` discriminated union):**
   * *Pros:* TypeScript-familiar, idiomatic `switch (v.kind)`, drop-in replacement for `jsonpatch.oxs` (`S5-R2-04`) and general dynamic JSON manipulation (`stringify`, patching, transformations) **[code]**.
   * *Cons:* Allocates 1 RC union object per value + `Map` (6 allocations per object in `std/collections` today!) or key-value array + heap `string` per unescaped string/key. Expensive in `wasmi` for large docs when only a few fields are read.
2. **On-Demand / Lazy Cursor (`JsonCursor` / `JsonDoc`):**
   * *Pros:* Mirrors `simdjson` On-Demand / `jiter`. Keeps `src: string` alive via RC and advances a byte offset `pos: i32` + lightweight state, validating syntax lazily as fields/elements are stepped or skipped. **Zero heap allocations** for skipped subtrees and **zero copies** for unescaped strings if queried as `JsonSlice`!
   * *Cons:* Sequential/forward-only ergonomics (cannot freely index random keys multiple times without rescanning or indexing); requires care so user mistakes (skipping unread children) stay memory-safe and deterministic.
3. **Typed Decoding into a `struct` (Serde-style, compiler-derived):**
   * *Pros:* Fastest end-to-end when the schema is known (zero intermediate `JsonValue` or `Map` allocations; fields written directly into the target `struct`!).
   * *Cons:* OxiScript has no reflection, macros, or `derives` mechanism yet (note `S5-R2-06` proposes `derives Eq` for D-56 in `8.S5 R3`, not general serde traits yet) **[code]**. Adding compiler-derived `JsonDecode`/`JsonEncode` requires checker/lowering work beyond a pure `std/json` library.

### 3.3 Key Design Decisions

* **UTF-8 slices without copying & RC:**
  * Under ABI 1.0 (`abi.md` §2.3, `oxiscript-rc/src/rt.rs:2090-2103`), `string` is a single flat `[rc, meta][len, 0][utf8...][0]` heap object; `s.slice(lo, hi)` **always allocates and copies** **[code]**.
  * **Does RC allow borrowing into the input?** **No** for the `string` type itself without breaking ABI 1.0, **YES** for a library view struct `struct JsonSpan { src: string; start: i32; len: i32; }`! Because `string` is immutable and RC-managed (acyclic `green`), holding `src: string` inside `JsonSpan` increments `rc` in O(1) without copying bytes. Helper methods `equalsStr(s: string)`, `asI64()`, `asF64()`, and `toString()` (which slices/copies only if escaped or explicitly materialized) give true zero-copy key matching!
  * *Retention caveat:* Retaining a tiny `JsonSpan` pins the entire input `src` string in linear memory until the `JsonSpan` is dropped; API docs should advise calling `.toString()` when storing strings long-term from huge inputs.
* **Numbers (`i64` vs `f64`, exact round trip):**
  * Storing all numbers as `f64` (like JS and `jsonpatch.oxs`) silently corrupts 64-bit integers $> 2^{53}$ (e.g., Twitter Snowflake IDs in `twitter.json`, timestamps in ns, database IDs).
  * **Recommendation:** Store `{ kind: "int"; value: i64 } | { kind: "float"; value: f64 }` (or a `JsonNumber` struct/variant) in `JsonValue`:
    * If a JSON number token has **no** `.` and **no** `e`/`E` and fits in signed `i64` (`[-2^63, 2^63 - 1]`), parse as `int` (`i64`) — fast SWAR/integer path, exact round-trip!
    * Otherwise (has `.` or `e`/`E`, or overflows `i64`), parse via `std/string.parseFloat` as `float` (`f64`) — exact IEEE-754 round-trip! (Wait: what about `u64` between `2^63` and `2^64-1`? Either promote to `f64` in v0, or support `JsonNum` with `u64` / raw fallback later; for JS-port compatibility, `asNumber(v): f64 | null` converts both `int` and `float` to `f64`, while `asInt(v): i64 | null` returns exact `i64`!)
    * `stringify` must reject/map non-finite `f64` (`NaN`, `±Infinity` -> `"null"` or `Err`, matching JS `JSON.stringify` or configurable strictness; never emit invalid JSON `NaN`).
* **Duplicate keys:**
  * RFC 8259 §4 recommends unique names but leaves duplicate handling undefined, which is a classic security footgun (parser differential attacks between validator and consumer).
  * **Recommendation:** Expose `DuplicateKeyPolicy` enum (`LastWins` [default, matching `JSON.parse` and `serde_json::Value`], `FirstWins`, `Error`). `LastWins` maps 1:1 to `Map.set(k, v)`.
* **Hostile input, depth limits, and DoS prevention:**
  * **Recursion / depth limit:** `maxDepth: i32 = 128` by default (matching `serde_json` `src/de.rs:63` **[code]**), configurable via `ParseOptions`. Never trap on deep nesting (`[[[[...`) — return `Err({ kind: "depth_exceeded", ... })` cleanly! (Even better: use an explicit iterative work-stack for `stringify`/deep-drop or limit depth so Wasm call-stack never overflows.)
  * **Huge numbers / exponents:** Enforce RFC 8259 number grammar (`-? (0 | [1-9][0-9]*) (\.[0-9]+)? ([eE][+-]?[0-9]+)?`) in the scanner before calling `parseFloat` (which already caps `BigUint` at 768 digits + sticky bit, `std/string.oxs:479` **[code]**). Reject `1e99999999` overflow to `Infinity` or document RFC 8259 behavior (check `isFinite(f)` -> error vs `Infinity`? JSON has no `Infinity`, so returning `Err("number overflow")` or matching `JSON.parse` `Infinity` must be an explicit owner choice; `Err` is safer for typed round-trip!).
  * **UTF-16 surrogate escapes:** Reject lone surrogates (`\uD800`..`\uDFFF` unpaired) by default (or optional `allowLoneSurrogates`? No — OxiScript `string` is strictly valid UTF-8, so lone surrogates **cannot** exist in an OxiScript `string`! Return `Err("invalid surrogate escape")` cleanly, unlike `jsonpatch.oxs` which fails awkwardly). Decode valid high+low surrogate pairs (`\uD83D\uDE00`) into `U+10000..U+10FFFF`.
  * **Unescaped control characters:** Reject `0x00..=0x1F` inside strings per RFC 8259 §7.
  * **Invalid UTF-8:** `parse(text: string)` gets valid UTF-8 for free by OxiScript's `string` invariant (`abi.md` §2.3); add `parseBytes(bytes: u8[])` validating UTF-8 cleanly via `Result` (returning `Err` with byte offset, never trapping `T_BAD_UTF8`).
* **Error positions:**
  * Track `offset: i32` (0-based UTF-8 byte offset) on the hot path at **zero cost** (it's already the parser's cursor `p`!).
  * Compute `line: i32` and `col: i32` (1-based) **only on the cold error path** by scanning `src[0..offset]` for `\n` (`serde_json` pattern in `src/read.rs:44-56` **[code]**). Return `struct JsonError { code: JsonErrorCode; message: string; offset: i32; line: i32; col: i32; }`.

### 3.4 Recommended Phased `std/json` API

**v0 (unblocks `S5-R2-04`, `S5-R2-07`, CPU part of `8.3f`):**
```ts
export enum DuplicateKeys { LastWins, FirstWins, Error }

export struct ParseOptions {
  maxDepth: i32 = 128;
  duplicateKeys: DuplicateKeys = DuplicateKeys.LastWins;
}

export enum JsonErrorCode {
  UnexpectedEof,
  UnexpectedToken,
  TrailingData,
  InvalidNumber,
  NumberOverflow,
  InvalidEscape,
  InvalidSurrogate,
  UnescapedControlChar,
  InvalidUtf8,
  DepthExceeded,
  DuplicateKey,
}

export struct JsonError {
  code: JsonErrorCode;
  message: string;
  offset: i32;
  line: i32;
  col: i32;
}

export type JsonValue =
  | { kind: "null" }
  | { kind: "bool"; value: bool }
  | { kind: "int"; value: i64 }
  | { kind: "float"; value: f64 }
  | { kind: "string"; value: string }
  | { kind: "array"; items: JsonValue[] }
  | { kind: "object"; entries: Map<string, JsonValue> };

export function parse(text: string, opts: ParseOptions = {}): Result<JsonValue, JsonError>;
export function parseBytes(bytes: u8[], opts: ParseOptions = {}): Result<JsonValue, JsonError>;
export function validate(text: string, opts: ParseOptions = {}): JsonError | null;
export function stringify(v: JsonValue, indent: i32 = 0): string;
export function escapeString(s: string): string;
// Convenience accessors (getInt, getFloat, getNumberAsF64, getString, getBool, getArray, getObject)
```
*Note on object storage in v0:* Use `Map<string, JsonValue>` in `JsonValue` for ergonomic compatibility with `jsonpatch.oxs` and TypeScript ports, **plus** add a low-allocation **`JsonCursor`** (streaming/on-demand pull parser) in v0 or v1 for high-throughput selective parsing without constructing `Map`s!

**v1 (`8.Perf` slice 2/3 speedups — zero API break):**
* Replace byte-by-byte scanning with SWAR `str.load64` (`i64.load`), 256-entry `array.const` LUT, 8-digit integer fast path, and `StringBuilder` / `appendStr` for `stringify` + escaped strings.
* Ship `JsonCursor` / `JsonSpan` (`{ src: string; start: i32; len: i32 }`) for zero-copy, zero-`Map` field extraction.

**v2 (`8.3a` SIMD128, `8.3f` GPU, & typed `struct` decoding):**
* **Typed decoding (`derives Json` / compiler-generated decoder):** Once OxiScript adds compiler-derived traits (`D-56` `derives Eq` precedent), add `decode<T extends JsonDecode>(text: string): Result<T, JsonError>` and `encode<T extends JsonEncode>(v: T): string`, bypassing `JsonValue` and `Map` entirely (matching `serde_json` typed struct speedups: ~2× over `Value`).
* **SIMD128 string/whitespace scanning** under `8.3a` (`web`/`server`) and **`@place(standard|gpu|auto)`** batch/NDJSON structural indexer under `8.3f`.

---

## 4. Benchmark Plan for OxiPerf (`std/json`)

Extend `oxiscript/oxiscript-perf` (`workloads.rs` / `driver.rs`) using OxiPerf's existing Kalibera-Jones adaptive plan, round-robin child processes, and mandatory `u32` checksum verification (`oxiscript-perf/src/report.rs:143-168`) **[code]**:

1. **Datasets (from `miloyip/nativejson-benchmark` + targeted workloads):**
   * `twitter.json` (~632 KB): deeply nested objects, long UTF-8/CJK/escaped strings, 64-bit integer IDs.
   * `citm_catalog.json` (~1.7 MB): indented JSON, repeated object keys, nested arrays, integers.
   * `canada.json` (~2.2 MB): GeoJSON dense arrays of high-precision floating-point coordinates (stresses `parseFloat` / Eisel-Lemire + `i64` vs `f64` dispatch).
   * `small_messages` (e.g. 10,000 × ~200 B JSON-RPC / JSON-Patch messages): measures parser setup, allocation/slab overhead, and latency rather than bulk scan throughput (critical for OxiUI and `device` workloads!).
   * `ndjson_batch` (later for `8.3f`, e.g., 16 MB–64 MB newline-delimited logs): isolates GPU kernel vs PCIe/unified-memory transfer crossover.
   * *Note on OxiPerf `n` tuning:* Because `wasmi` runs ~100× slower than native (`2026-11-26-i5-3450/report.md` **[measured]**), parsing a full 2.2 MB `canada.json` once in `wasmi` (~500M+ fuel estimate) works with `Limits::fuel_per_call = u64::MAX / 4` (`child.rs:120` **[code]**), using `n = 1` on large files and `n = 1000` on `small_messages` (or a scaled quick subset for `--quick`).
2. **Baselines & Engines:**
   * **OxiScript engines:** `oxiscript-wasmi`, `oxiscript-wasmi-nofuel`, `oxiscript-w2c2`, `oxiscript-w2c2-unchecked`, `oxiscript-wasmtime`.
   * **Cross-language baselines:**
     * `js-node`: `JSON.parse` (Node v20 V8 C++ parser — note: `JSON.parse` converts all numbers to `f64`, so checksum fold must account for `i64` vs `f64` or hash `f64`/BigInt consistently!).
     * `rust-native`: `serde_json` (`serde_json::Value` AND typed `struct` baseline) + `simd-json` (`BorrowedValue` / `OwnedValue`).
     * `c-gcc`: `yyjson` (MIT, easily vendored as 2 files `yyjson.h`/`yyjson.c`!).
3. **Metrics to record per `(workload, engine)`:**
   * **Throughput (`MB/s`):** `total_input_bytes / (median_ns * 1e-3)`, reported alongside `median_ms` and 95% bootstrap CI.
   * **Fuel per input byte (`fuel / byte`):** from `Wasmi::metrics()` (`child.rs:138-140` **[code]**) — isolates algorithmic instruction reduction independent of host CPU noise.
   * **Allocations & memory:** `oxi_live_objects` / `oxi_live_bytes` allocation counts during parse (via delta/counter hook proposed in `oxiscript-text-json-perf.md:160`), `wasm_pages`, and `peak_rss_kib`.
   * **Both DOM (`parse`) and Cursor (`JsonCursor` query / sum) tracks**, plus a **`stringify` round-trip** track, verified by identical `u32` FNV-1a checksum over traversed values.

---

## 5. Open Questions for the Owner

1. **Number representation in `JsonValue`:** Should `JsonValue` distinguish `{ kind: "int"; value: i64 }` and `{ kind: "float"; value: f64 }` (preserving 64-bit Snowflake IDs exactly), or use `f64` only to match JavaScript `JSON.parse`?
2. **Number overflow on JSON parse:** Should `1e500` in JSON return `Err(NumberOverflow)` (strict round-trip safety) or `Ok({ kind: "float", value: INF })` (matching JS `JSON.parse`)?
3. **v0 scope (`DOM` vs `Cursor`):** Should `std/json` v0 ship both `JsonValue` DOM and `JsonCursor` together, or land `JsonValue` DOM first to unblock `jsonpatch` / `S5-R2-04` and add `JsonCursor` in `8.Perf` alongside `str.load64`?
4. **Object representation in `JsonValue`:** `Map<string, JsonValue>` currently allocates 6 heap objects per JSON object (`std/collections.oxs`). For read-only parsed objects, should `JsonValue` keep `Map<string, JsonValue>` (ergonomic & mutable) or provide a compact entry-array / lazy map wrapper?
5. **Typed `struct` decoding (`serde`-style):** Should compiler-derived `derives Json` be scheduled after `D-56` (`derives Eq` in `8.S5 R3`), or wait until `8.Perf` benchmarks quantify the `JsonValue` `Map` overhead?
