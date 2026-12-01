# BAD ACTOR 8.N slice 1: the bridge to Rust crates

Reviewer: Claude Opus (BAD ACTOR). Target: `worktree-agent-add85c6e519864355` at f139cb7 (25dda43, e7c5e65, f139cb7: `oxiscript-rtbridge`, the `rust:` shims, `oxi:rt` imports, the bridge blob linked by the 8.M-link merge). I wrote tests and this report only; no product code was changed.

Convention: a test that FAILS today is a finding (`r_bridge_*`). A test that passes documents an attack that held (`probe_bridge_*`).

Harness:
- `oxiscript-lower/tests/bad_actor_8n.rs`: programs compiled with the `rust-bridge` feature and run on `oxiscript-runtime` (wasmi).
- `oxiscript-rc/tests/bad_actor_8n.rs`: the real wasm32 runtime alone, driven with `oxi_alloc_bytes`/`oxi_free_bytes` (F1 reduced to three steps).
- `oxiscript-check/tests/bad_actor_8n.rs`: resolution and gating of `rust:` specs and `@intrinsic`.
- `oxiscript-playground/tests/bad_actor_8n.rs`: a `rust:` import without the `rust-bridge` feature.

Environment and commands:

```
export TMPDIR=/vectorlegis_ssd_pool/oxiterm/scratch/ba-rustbridge CARGO_BUILD_JOBS=2
cargo test --release -p oxiscript-lower --test bad_actor_8n
cargo test --release -p oxiscript-rc --test bad_actor_8n
cargo test -p oxiscript-check --test bad_actor_8n
# alone, so that Cargo does not unify `rust-bridge` on through oxiscript-cli:
cargo test --release -p oxiscript-playground --test bad_actor_8n
```

Status at f139cb7: lower 18 pass / 5 fail, rc 0 / 2, check 6 / 0, playground 1 / 0.

## Verdict

**Merge after fixes.** F1 must be fixed first. It is a bug in the runtime's `SmallPool` (8.M-link, already on `main` at 6dae608), not in the bridge:
- A plain OxiScript program with no `rust:` import reaches it: 3000 one-element arrays.
- Rust code reaches it all the time: `isMatch("\\w{100}", s)` is enough.
- Independently of this merge, no release tag should be made from `main` until F1 is fixed.
- The fix is one line and was verified in scratch (see F1).

F2 to F6 can follow in slice 2.

## Findings

### F1 CRITICAL: the last block of a class-8 slab overlaps the next dlmalloc chunk header (runtime, on `main`)

**Where:** `oxiscript-rc/src/wasm.rs`, `SmallPool::alloc_small_slow` and `new_slab`.

**Mechanism.**
- A slab is requested as `dl_malloc(SLAB_REQ)` with `SLAB_REQ = 4092`. Its dlmalloc chunk is exactly 4096 bytes and starts at `slab - 8`, so the usable bytes end at `slab + 4092`.
- `alloc_small_slow` cuts `n = (4096 - 24) / sz` blocks.
- For class 8 that is 509 blocks. The last one is `[slab + 4088, slab + 4096)`. Its upper 4 bytes are the `head` word (size and in-use bits) of the next dlmalloc chunk.
- 4072 = 8 × 509, and 509 is prime, so class 8 is the only class where the last block reaches past `slab + 4092`.
- When that block is handed out, `WasmHeap::alloc` zero-fills it and clears the neighbour's size. Any 8-byte write by its owner does the same.

**Consequence.** dlmalloc metadata is corrupted inside the module. The visible results depend on the heap history, which makes this dangerous:
- A later `free` of the neighbour panics in dlmalloc's `validate_size` (trap kind 10, "panic").
- dlmalloc follows a corrupted link and the engine traps with `MemoryOutOfBounds` and no guest trap kind. The debug runtime faults reading free-poison: `0xdddddde9`.
- Until one of those happens, memory is handed out against corrupted metadata. No overlap of live blocks was seen in a 215,874-step replay before the trap, but nothing guarantees it.

**How it was found and attributed.**
- `isMatch("\\w{100}", ..)` traps with kind 10 instead of returning the crate's "Compiled regex exceeds size limit" `Err`. Natively, also on i686 with a 32 KiB stack, it is an `Err`.
- An unstripped blob under wasmtime gives this stack: `oxb_regex_is_match` → `RegexBuilder::build` → drop of the NFA `Compiler` → `__rust_dealloc` → `oxi_free_bytes` → `SmallPool::free_edge` → `dl_free` → panic. The debug profile faults in `unlink_large_chunk` on `0xdddddde9`.
- The Rust side is clean:
  - An 8-byte canary after every Rust block is never broken.
  - Recording every `alloc`/`dealloc` of the compile gives 215,874 operations, with no size mismatch, no double free and no free of a non-live block.
  - Replaying that trace on the **plain** `oxiscript_rc.wasm`, with no Rust involved, panics at the same operation (208,838).
- Padding every Rust block by 4 bytes, which keeps it out of class 8, makes every symptom disappear in program context. That covers `\w{100}`, `[\p{L}\p{N}]{200}`, `\pL{300}`, and 700 to 2000 nested groups.
- Reduction: one 8-byte block opens a fresh slab, a 1000-byte block lands right after it, then 508 more 8-byte blocks are allocated. The 1000-byte block's `head` is now `0x0`, and freeing it traps.
- Pure OxiScript, no `rust:` import: 3000 one-element `u8[]` kept alive next to growing 40-element arrays panics (kind 10).

**Why the 8.M-link fuzz missed it.** `byte_fuzz` draws sizes uniformly over 1..264 and frees about 45% of the time, so a class-8 slab almost never fills to its 509th block. It also checks only live-block disjointness and contents, never the neighbour's dlmalloc header.

**Suggested fix:**
- Cut `n = (SLAB_REQ - SLAB_HDR) / sz`, which bounds every block by the chunk's usable end. That gives 508 blocks for class 8 and leaves every other class unchanged.
- Add a fuzz mode that fills slabs completely and frees the neighbours.

**Fix verified in scratch (not committed):**
- I applied exactly that one-line change to a copy of `oxiscript-rc`.
- Both rc reduction tests pass, and so do the existing `bad_actor_link2_wasm` tests (9).
- The plain runtime and the bridge blob were rebuilt against the patched copy and swapped into `OUT_DIR`. With them, all three F1 tests in `oxiscript-lower` pass. The only lower test that then failed besides F2 and F4 was the builder-path probe, because the scratch blobs were not path-remapped.
- No second bug is hiding behind F1.
- `main` (6dae608) has the same code: `wasm.rs` line 215, `let n = (SLAB_SIZE - SLAB_HDR) / sz`. This branch does not touch `oxiscript-rc/src`.

**Tests (fail):**
- `oxiscript-rc`: `r_bridge_class8_slab_tail_overwrites_next_chunk_header`, `r_bridge_class8_slab_tail_write_changes_neighbour_metadata` (the reduction).
- `oxiscript-lower`: `r_bridge_plain_runtime_small_arrays_corrupt_the_heap` (no `rust:`), `r_bridge_regex_size_limit_corrupts_the_runtime_heap` (`\w{100}`, `\w{1000}`, `[\p{L}\p{N}]{200}`, `\pL{300}`), `r_bridge_regex_deep_nesting_traps_out_of_bounds` (700+ nested groups give `MemoryOutOfBounds` instead of the nest-limit `Err`).

### F2 MEDIUM: `rust:` programs cannot be built with the debug runtime

`select_runtime` rejects `debug_runtime` with `OXS-E0604` ("cannot be combined with the debug runtime"). The debug runtime is what catches use-after-free and stale objects between program and runtime: stale-object trap 65, `0xDD` poisoning, quarantine. Slice 1 mixes a second allocator user into the same heap with no such coverage. F1 shows the value: the debug blob turned an anonymous panic into "read of `0xdddddde9` in `unlink_large_chunk`". `OXI_RUNTIME=linked-debug` (and `stub`) runs of `rust_bridge.rs` fail at compile time.

**Suggested fix:** build a debug bridge blob (`oxiscript_rtbridge_debug.wasm`, as `build_rc` does for the runtime) under `debug-runtime` + `rust-bridge`.

**Test (fails):** `r_bridge_rust_programs_cannot_run_on_the_debug_runtime`. Control that holds: `probe_bridge_stub_runtime_gives_a_config_error` (Stub gives E0604, no compiler panic).

### F3 LOW: the bridge blob has a 64 KiB shadow stack, not the 128 KiB `rtbridge/build.rs` asks for

The bridge's link line (`cargo build -v`, crate `oxiscript_rtbridge`) carries `-zstack-size=131072` and then `-zstack-size=65536`. The second comes from `oxiscript-rc/build.rs`, and the last one wins. Measured on the standalone blob: `__stack_pointer` (global 0) starts at 65536, and the first data segment starts at 65536. The stack comes first, so an overflow is an out-of-bounds trap, never a write into data. Passing `-C link-arg=-zstack-size=1048576` through `CARGO_ENCODED_RUSTFLAGS` does not move it either.

No symptom in this round is caused by it. JSON at serde_json's limit of 127 levels works (`probe_bridge_json_valid_nesting_up_to_the_limit`), and the nesting traps are F1. The comment in `rtbridge/build.rs` ("bigger than the bare runtime's 64 KiB because regex/serde_json recurse") is false today. An overflow would be a trap without a guest kind.

**Fix:** emit the stack size for the runtime only when it is the primary package, or set it from `oxiscript-wasm/build.rs` per blob. Check with: `python3 -I` over the global section, `global 0 init`. **No test** (the layout is internal to the embedded blob).

### F4 LOW: the IR verifier and the linker accept any `oxi:rt` import

`verify.rs` and `host::verify_imports` let every `oxi:rt` import through. The linker resolves the field against every function the runtime exports: `oxi_free_bytes`, `oxi_release`, `oxi_alloc_bytes` and so on. Only `oxb_*` is needed.

No source path produces such an import:
- `@intrinsic` is bundled-only, and `is_known_intrinsic` requires `rust:oxb_[a-z0-9_]+`.
- There is no IR text input in the CLI.

So this is defence in depth: a future lowering bug becomes an arbitrary call into the allocator instead of a verifier error.

**Fix:** allow `oxi:rt` imports only with an `oxb_` field, in the verifier and in `link.rs`.

**Test (fails):** `r_bridge_ir_verifier_accepts_any_oxi_rt_import`.

### F5 LOW: `--offline` works only because unrelated workspace members fetched the crates

`oxiscript-wasm/build.rs` runs the bridge build with `--locked --offline` and says "the outer cargo already fetched the workspace's dependencies". It does not:
- Cargo downloads only what the units being built need.
- `cargo tree -p oxiscript-cli -i regex@1.13.2` and `-i miniz_oxide@0.9.1` find nothing. They are in the registry because `oxiterm-renderer` (regex) and `flate2`/`png` (miniz_oxide) use the same versions.
- A per-package build on a cold `CARGO_HOME` (`cargo build -p oxiscript-cli`, or `cargo install`) is therefore expected to fail. This was not reproduced. AGENTS.md requires per-package builds in worktrees.
- If those members move to other versions, the workspace build breaks too.
- It fails closed, so there is no supply-chain risk.

**Fix:** keep `--locked` (the lockfile pins versions and checksums) and fetch the bridge's packages first: `cargo fetch --locked --manifest-path oxiscript-rtbridge/Cargo.toml`, offline only under `CARGO_NET_OFFLINE`. Otherwise document `cargo fetch` as a build step. **No test.**

### F6 LOW: the trust-model notice and table are partly inaccurate

Checked against `cargo tree -p oxiscript-rtbridge --features miniz,regex,json --target wasm32-unknown-unknown` and each locked crate's `Cargo.toml`/`build.rs`.

**What is accurate:**
- Build scripts: exactly `serde_json`, `serde_core`, `zmij`.
- Proc-macros: none.

**What is wrong or missing:**
- **`simd-adler32` is not linked.** `miniz_oxide` with `with-alloc` only depends on `adler2`. The table row for `rust:miniz` and the notice "rust:miniz only in simd-adler32" are wrong: `rust:miniz` has no `unsafe` outside crates that forbid it.
- **The `rust:json` notice line is incomplete.** It names `serde_json`, `itoa`, `zmij`, but `serde_core` (2) and `memchr` (340) also contain `unsafe`. The table says "in all of them", which is correct.
- **When and what the notice prints.** It is a `cargo:warning` and appears only when `oxiscript-wasm/build.rs` reruns, without versions. D-14 says every build, with the version. The slice-1 limits already list this.

**No test.**

## Fixes

| Finding | Commit | Test |
|---|---|---|
| F1 | 54e657c (main, merged in d6c5054) | `r_bridge_class8_*`, `r_bridge_plain_runtime_small_arrays_corrupt_the_heap`, `r_bridge_regex_*` pass |
| F2 debug bridge blob (`oxiscript_rtbridge_debug.wasm`, `RtSel::BridgeDebug`) | 166fbae, 8284c94 | `r_bridge_rust_programs_cannot_run_on_the_debug_runtime` |
| F3 rc feature `no-default-stack`; blob stack 131072 (measured `__stack_pointer` init) | c65c6d7 | none (layout internal) |
| F4 allow-list `oxiscript-ir/src/rt.rs`, enforced in the verifier, `compile_inner` and the linker (names and Wasm types) | 166fbae | `r_bridge_ir_verifier_accepts_any_oxi_rt_import` |
| F5 retry after `cargo fetch --locked --target wasm32-unknown-unknown` when `--offline` fails; under `CARGO_NET_OFFLINE` the error names the command | 8284c94 | none (cold CARGO_HOME not reproduced) |
| F6 notice generated from `Cargo.lock` (versions, simd-adler32 removed, serde_core/memchr named); doc table fixed | 8284c94, c8bd718 | none |

## Notes (not findings)

- **Fuel.** A Unicode class costs a lot to compile: `\w{10}` takes 83M fuel and `[\p{L}\p{N}]{20}` takes 157M, against a default budget of 10M. The slice doc says so. Slice 2's compiled-regex handle is what makes `\w` usable under default limits.
- **Fuel follows the heap's history.** The same call later in the same instance used 47,346,797 and then 47,239,119 fuel. Fresh instances agree exactly (`probe_bridge_same_inputs_same_outputs_and_fuel_across_instances`). This is deterministic, but a per-call fuel assertion must use fresh instances.
- **Effects.** The effect summary sees the shim's placeholder bodies (`return 0;`): a bridge call is "pure", and `oxb_take` writing into its argument is not `mutates_heap`. D-14 lists effects and laws as dropped guarantees. A `law` over `isMatch` is accepted (`probe_bridge_law_over_a_rust_call_is_accepted`).
- **Leak checks.** `live_objects` counts OxiScript objects only; Rust blocks are only in `oxi_live_bytes`, which `Runtime` does not expose. The leak probe therefore checks page growth, not bytes.

## What held

**Protocol and memory:**
- Every result shape (bytes, scalar, NONE, error text) 1000+ times on one instance gives no page growth and 0 live objects (`probe_bridge_no_heap_growth_over_many_calls`).
- Error texts are cut at 1024 bytes on a char boundary (`probe_bridge_long_error_message_is_cut_on_a_char_boundary`).
- `oxb_take` misuse (taking twice, never taking, wrong lengths) cannot be expressed by user code (see the sandbox items).

**Hostile data, miniz:**
- `maxOut` bounds a 1000:1 bomb: negative and `i32::MIN` act as 0, and an output of exactly `maxOut` bytes decodes. Levels outside 0..10 are clamped (`probe_bridge_decompression_bomb_is_bounded_by_max_out`, `probe_bridge_inflate_output_of_exactly_max_out_decodes`).
- Empty input gives an `Err` quickly on both paths (`probe_bridge_inflate_empty_input_terminates`).
- A bomb larger than the heap traps OOM or panic with identical kind and fuel on two instances, and the instance is poisoned (`probe_bridge_bomb_over_memory_traps_deterministically`).

**Hostile data, regex:**
- Five catastrophic-backtracking shapes are linear: fuel 8.3M / 9.3M / 19.9M for 1k / 10k / 100k haystacks (`probe_bridge_regex_redos_is_linear`).
- Repetition bombs rejected while parsing are an `Err` (`probe_bridge_regex_parse_time_bombs_are_errors`).
- A replacement larger than the heap traps and poisons (`probe_bridge_huge_regex_output_traps_and_poisons`).

**Hostile data, JSON:**
- Nesting of 129 to 100,000 levels, arrays and objects, gives an `Err`; 127 levels work on the default engine limits (`probe_bridge_json_hostile_depth_is_an_err`, `probe_bridge_json_valid_nesting_up_to_the_limit`).
- RFC 6901 edge cases behave correctly: `~0`, `~1`, `/` for the empty key, leading zeros, `-`, out-of-range indices, non-ASCII keys, `""` for the whole document with sorted keys (`probe_bridge_json_pointer_edge_cases`).
- `1e999`, `NaN`, a lone surrogate, trailing text and empty input are `Err`s. A duplicate key keeps the last value. Big integers become `1.2345678901234568e+29` (`probe_bridge_json_hostile_values`).

**Sandbox:**
- `@intrinsic("rust:oxb_*")`, `@intrinsic("array_new_u8")` and `@intrinsic("str_from_utf8")` in user code give E0123, also in a module that the loader supplies and in an entry module named `rust:regex`.
- The shim internals (`rawTake`, `newBytes`, `takeBytes`, `noneCode`, the raw bindings) cannot be imported by name or reached through `import * as`.
- Odd specs (`rust:`, `rust:REGEX`, `rust:regex/x`, `rust:regex/../json`, `rust:oxb_take`, `rust:selftest`, ...) give E0302. `oxi:rt` cannot be imported.
- A loader entry `std/string` cannot replace the shim's `fromUtf8`.
- Project IDL modules must be `host:<name>`, so an IDL cannot declare `oxi:rt`.
- The final module exports no `oxb_*`, no `oxb_selftest_*` and no `__oxi_set_trap`, and imports only `host:` (`probe_bridge_oxb_exports_absent_from_final_module`).
- An unused `rust:` import stays on the plain runtime (`probe_bridge_unused_rust_import_stays_on_plain_runtime`).
- The compiled program contains no `$HOME`, `.cargo/registry` or `/home/` path (`probe_bridge_blob_carries_no_builder_paths`).

**Determinism:** compile output is byte-identical across runs, and three fresh instances give identical results and fuel (`probe_bridge_same_inputs_same_outputs_and_fuel_across_instances`).

**Panics:** every panic seen was trap kind 10, never undefined behaviour in the host, and every later call on the instance returned `Poisoned`. One gap belongs to F1, not the bridge: engine `MemoryOutOfBounds` traps carry no guest kind.

**Build and supply chain:**
- `--locked` with a changed lockfile fails closed (by construction; not run).
- The bridge build never touches the network (`--offline`).
- Build scripts and proc-macros are as the notice says (F6 has the exceptions).

**Playground:** without `rust-bridge`, `compile` and `run_json` return `OXS-E0604` "this build of the compiler cannot link Rust crates" and do not panic (`probe_bridge_playground_rust_import_is_e0604`).
