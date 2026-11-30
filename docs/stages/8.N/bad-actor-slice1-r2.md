# BAD ACTOR 8.N slice 1, round 2: the bridge to Rust crates after the F1 to F6 fixes

Reviewer: Claude Opus (BAD ACTOR). Target: `worktree-agent-add85c6e519864355` at 69f1fce (fix commits 166fbae, c65c6d7, 8284c94, c8bd718; F1 from `main`). Round 1 is in `bad-actor-slice1.md`. I wrote tests and this report only; no product code was changed.

Convention: a test that FAILS today is a finding (`r_bridge2_*`). A test that passes documents an attack that held (`probe_bridge2_*`).

## Commands

```
ulimit -c 0
export TMPDIR=/vectorlegis_ssd_pool/oxiterm/scratch/ba-r2 CARGO_BUILD_JOBS=2
cargo test --release -p oxiscript-lower --test bad_actor_8n_r2        # 10 probes
cargo test --release -p oxiscript-rc --test bad_actor_8n_r2           # 2 probes (every slab class)
cargo test --release -p oxiscript-wasm --test bad_actor_8n_r2         # R2-01 (nested cargo build, about 15 s)
OXI_TARGET=web cargo test --release -p oxiscript-lower --test bad_actor_8n_r2   # the gate's second target

# the blob with test hooks, then the differential suite:
RUSTFLAGS="-C target-feature=-nontrapping-fptoint,-reference-types,-simd128,-tail-call,+bulk-memory,+sign-ext,+multivalue -C panic=abort" \
  CARGO_PROFILE_RELEASE_PANIC=abort CARGO_PROFILE_RELEASE_LTO=true CARGO_PROFILE_RELEASE_OPT_LEVEL=s \
  cargo build --offline --locked --release -p oxiscript-rtbridge --lib --target wasm32-unknown-unknown \
  --features miniz,regex,json,selftest --target-dir $TMPDIR/bt
OXB_WASM=$TMPDIR/bt/wasm32-unknown-unknown/release/oxiscript_rtbridge.wasm \
  cargo test --offline --release -p oxiscript-rtbridge --features miniz,regex,json --test bad_actor_8n_r2 --test wasm --test native
```

## Status of the round-1 suites

| Suite | Result |
|---|---|
| `oxiscript-lower --test bad_actor_8n` (release, linked) | 23 / 23 pass |
| `oxiscript-lower --test bad_actor_8n_r2`, device and `OXI_TARGET=web` | 10 / 10 pass on both |
| same with `OXI_RUNTIME=linked-debug` | 22 / 23 pass. The failure is a test artefact; see "Checks of the fixes" below |
| `oxiscript-lower --test rust_bridge`, linked and linked-debug | 5 / 5 pass on both |
| `oxiscript-rc --test bad_actor_8n` (release) | 2 / 2 pass (F1 fixed) |
| `oxiscript-check --test bad_actor_8n --test rust_modules` | 6 / 6 and 4 / 4 pass |
| `oxiscript-playground --test bad_actor_8n` (alone, release) | 1 / 1 pass |
| `oxiscript-rtbridge --test wasm --test native` (selftest blob) | 2 / 2 and 4 / 4 pass |

## Verdict

**Not mergeable as-is. Mergeable once R2-01 is fixed.**

- Merging now would put the failing `r_bridge2_cargo_net_offline_build_passes_offline_twice` on `main`. It would also bring a build breakage that `main` does not have today, because `main` has no `rust-bridge`.
- The fix is two lines in `oxiscript-wasm/build.rs`.
- No memory-safety or sandbox finding in this round. F1 to F4 are fixed and verified.
- F2 is fixed: the debug blob gives the same results as the release blob.
- F3 is fixed: the blobs measure 128 KiB for the bridge and 64 KiB for the plain runtime.
- F6 is accurate today.
- R2-01 breaks every `rust-bridge` build that runs with `CARGO_NET_OFFLINE=true`. `oxiscript-cli` turns `rust-bridge` on, so `oxi` itself does not build in an offline CI, Nix or distro build. The build fails closed, so this is not a security issue.
- R2-02 is an owner decision and does **not** block the merge. Today the production server accepts `rust:` imports in page scripts, but only because of how it is built. `oxiterm-core` uses `Options::default()`, whose runtime is `Linked`, so the feature alone decides.

## Findings

### R2-01 MEDIUM: `CARGO_NET_OFFLINE=true` builds of the bridge always fail (`--offline` passed twice)

**Where:** `oxiscript-wasm/build.rs`, `build_wasm_lib`.

**What happens:**
- For the bridge (non-empty feature list) the function always adds `--offline`. It adds `--offline` again when `CARGO_NET_OFFLINE` is set.
- Cargo rejects the repeated flag: `error: the argument '--offline' cannot be used multiple times`.
- `bridge_fetch` returns early under `CARGO_NET_OFFLINE`, the retry fails the same way, and the build script panics.
- The panic message points the wrong way: "are the locked crates fetched, `cargo fetch --locked ...`?". The crates are present, so following it does not help.

The bug is older than F5: f139cb7 already passed `--offline` twice. F5 (8284c94) documents the `CARGO_NET_OFFLINE` path as "fails with the command in the message", but that path never reaches cargo's fetch logic at all.

**Who is hit:** every build with `rust-bridge` under that variable. That includes `oxiscript-cli` (feature always on) and every workspace build, because the feature unifies.

**Repro:** `CARGO_NET_OFFLINE=true cargo build --release -p oxiscript-wasm --features rust-bridge`, with every crate already in the cargo home.

**Test (fails):** `oxiscript-wasm/tests/bad_actor_8n_r2.rs::r_bridge2_cargo_net_offline_build_passes_offline_twice`. It runs a nested build in `$CARGO_TARGET_TMPDIR/ba-8n-r2-offline` (under `target/`) and needs no network.

**Suggested fix:**
- Push `--offline` once, under (`features non-empty` OR `CARGO_NET_OFFLINE` set).
- Say "offline build failed" in the message only when the cause is a missing crate.

### R2-02 LOW (policy): whether the OxiTerm server accepts `rust:` imports depends on the cargo invocation

**Where:** `oxiterm-core/src/script.rs::compile_cached` compiles page scripts with `Options::default()`. `rust:` specs always resolve in the checker. The linker refuses them with `OXS-E0604` only when `oxiscript-wasm` was built without `rust-bridge`.

**What happens:**
- `rust-bridge` is a Cargo feature, and the workspace uses resolver 2.
- `cargo build --release` at the repo root is the deploy command in the operator notes. It builds `oxiscript-cli` too, and that turns `rust-bridge` on for the whole graph, including the copy linked into `oxiterm-cli serve`.
- `cargo tree --workspace -e features -i oxiscript-wasm` shows `oxiscript-wasm feature "rust-bridge"` reaching `oxiterm-core` and `oxiterm-cli`.
- `cargo tree -p oxiterm-cli -e features -i oxiscript-wasm` shows it off.

**Consequence:**
- The same page compiles in one build and gives `OXS-E0604` in another.
- In the deployed server, a page script can link the 1 MB blob (8 initial pages, about 1 MB of code per cached compile and per instance) and run regex, JSON and miniz.

The code still runs inside the sandbox and is fuel-metered by the page runtime's limits. So this is attack surface and resource use, not an escape.

**No test.** The outcome depends on how the test binary itself is built, so a test would be flaky by construction.

**Suggested fix:** an explicit `Options::allow_rust_crates` (default `false`). Set it in `oxiscript-cli`, and leave it off in `oxiterm-core` and the playground. If it stays a feature, document that the deployed server includes the bridge.

## Checks of the fixes

### F1 (runtime slab tail)

- The round-1 rc tests pass.
- New: `oxiscript-rc/tests/bad_actor_8n_r2.rs` (release and debug runtime). For every `SmallPool` class from 8 to 256 it opens a fresh slab directly below a live 1000-byte dlmalloc chunk and fills the slab completely. It then checks three things:
  - every block ends at or below `slab + 4092`;
  - writing every byte of every block leaves the neighbour's `head` word unchanged;
  - freeing the neighbour and all the blocks works, and so does reusing the slab.
- The layout assumption held for at least 24 of the 32 classes in both profiles. This is the "fill slabs completely" fuzz mode round 1 asked for.

### F2 (debug bridge blob)

`rust:` programs compile and run with `debug_runtime: true`. The results agree with the release blob:
- the whole round-1 lower suite and `rust_bridge.rs` under `OXI_RUNTIME=linked-debug`;
- the nesting limits;
- global initialisers at opt levels 0 to 3;
- the drain probe;
- fuel exhaustion.

One round-1 probe fails under `linked-debug`: `probe_bridge_no_heap_growth_over_many_calls` (19 to 21 pages).
- This is not a leak. The probe takes its baseline after `churn(20)`, and the debug runtime's 64-block quarantine needs a full round to fill.
- From the first `churn(200)` on, the debug heap stays at exactly 21 pages for 25 rounds (5,000 round trips of every result shape): `probe_bridge2_debug_blob_heap_is_flat_after_warm_up`.
- Each crate on its own also plateaus after the first round: `probe_bridge2_heap_plateaus_per_crate_on_both_blobs`.
- Suggested test fix: warm up with `churn(200)` before reading `pages0`.

### F3 (128 KiB bridge stack)

Measured on the embedded blobs (global 0 init and first data segment):

| Blob | Stack (global 0 init) | First data segment | Initial memory |
|---|---|---|---|
| `oxiscript_rtbridge.wasm` | 131072 | 131072 | 8 pages |
| `oxiscript_rtbridge_debug.wasm` | 131072 | 131072 | 11 pages |
| `oxiscript_rc.wasm`, `oxiscript_rc_debug.wasm` | 65536 | 65536 | 2 pages |

- The `selftest` blob built with plain `cargo build -p oxiscript-rtbridge` also has 131072.
- The stack still comes first, so an overflow wraps below 0 and is an out-of-bounds trap. It is never a write into data.
- Nesting at the limits behaves the same on both blobs. Regex nesting 64 is `Ok` and 65 is `Err`. JSON arrays and objects at 127 levels are `Ok` and 128 is `Err` (`probe_bridge2_nesting_limits_equal_on_both_blobs`).

### F4 (the `oxi:rt` allow-list)

Hand-written IR is the only way to name a runtime function. The following are all refused by `oxiscript_ir::verify` and by `oxiscript_wasm::compile` with `OXS-E0602` (`probe_bridge2_ir_rt_import_tricks_are_refused`):
- `oxi_alloc_bytes` and `oxi_free_bytes`;
- the runtime's own import name `oxi_set_trap`;
- `OXB_TAKE`, and `оxb_take` with a Cyrillic о;
- the test hook `oxb_selftest_alloc`;
- `oxb_take` declared as `(str)` or as `(i32, i32)`, which have the same Wasm shape as `([u8])`;
- `oxb_regex_is_match` over `[u8]` instead of `str`.

The allow-listed control compiles.

How the enforcement points relate:
- `compile_with_stats` always runs the verifier before `compile_inner`.
- `link::merge` is `pub(crate)`.
- So the second and third checks cannot be reached on their own. They agree with the verifier, and the linker additionally compares the Wasm types.

Related: `@export_name("__oxi_set_trap")` would make the linker wire every runtime trap path into user code. It is reserved (`OXS-E0702`) on both blobs (`probe_bridge2_set_trap_export_name_is_reserved`).

### F5 (fetching the bridge crates)

- The fetch-and-retry path was not reproduced on a cold `CARGO_HOME`, because that needs network.
- The `CARGO_NET_OFFLINE` path is broken: R2-01.
- Info (no finding):
  - `bridge_fetch` runs after *any* failure of the bridge build, a compile error included, so a broken bridge build contacts the network on every rebuild.
  - `cargo fetch --manifest-path oxiscript-rtbridge/Cargo.toml` fetches the whole workspace's wasm32 graph, not only "the bridge's packages" as the comment says.

### F6 (notice)

The notice text matches `cargo tree -p oxiscript-rtbridge --features miniz,regex,json --target wasm32-unknown-unknown -e normal,build` and `Cargo.lock` exactly:
- `miniz_oxide` 0.9.1 and `adler2` 2.0.1;
- `regex` 1.13.2 with `regex-automata` 0.4.19, `regex-syntax` 0.8.12, `aho-corasick` 1.1.5 and `memchr` 2.8.3;
- `serde_json` 1.0.154 with `serde_core` 1.0.229, `itoa` 1.0.19 and `zmij` 1.0.23;
- `dlmalloc` 0.2.14.

Info, a latent gap: the crate *names* in the notice are hard-coded, and only the versions come from the lock.
- A lockfile update that adds a dependency would not show up in the notice.
- For a transitive crate with two locked versions, `locked_version` falls back to the first one in the file. It only resolves the bridge's version for the bridge's direct dependencies.

## Held (round 2)

| Attack | Test | Result |
|---|---|---|
| The deferred-release queue is drained inside Rust's allocator while Rust borrows the argument: 3k to 100k dead strings queued, the argument reachable only through a temporary class instance, release and debug blob | `lower::probe_bridge2_drain_during_rust_allocation_keeps_arguments_alive` | held |
| Placeholder shim bodies never run: `rust:` calls in module-level initialisers, `opt_level` 0 to 3, both blobs | `lower::probe_bridge2_rust_calls_in_global_initialisers_every_opt_level` | held. Laws are only type-checked; no runner evaluates them |
| Fuel runs out inside Rust (mid-compile, mid-allocation): the instance is poisoned, `restart` gives correct results | `lower::probe_bridge2_fuel_exhaustion_inside_rust_poisons_and_restart_recovers` | held |
| Memory ceiling below the blob's 8 pages gives `OXS-E0409`; a ceiling too small for a regex compile gives an `out_of_memory` guest trap | `lower::probe_bridge2_small_memory_limits_are_clean_errors` | held |
| A string cut inside a code point would make Rust's `from_utf8` panic; `slice` traps `bad_utf8` first | `lower::probe_bridge2_mid_codepoint_slice_traps_before_the_bridge` | held |
| Differential, native Rust against the blob: 19 regex cases (empty, invalid, Unicode, case folding, named groups, `{4294967296}`, the size limit), 20 JSON documents × 6 pointers (−0, 1e-400, u64 edges, surrogates, BOM, control characters, duplicate keys), 5 miniz inputs × 8 levels × 7 `maxOut` values | `rtbridge::probe_bridge2_blob_matches_native_on_hostile_inputs` | held: byte-identical, same error texts |
| Allocator glue: every alignment from 1 to 4096 × 8 sizes plus realloc, exact pass count (the existing test asserts only `> 0`) | `rtbridge::probe_bridge2_selftest_alloc_passes_every_check` | held |
| `(ptr, len)` outside linear memory, including wrap at 2³², end − 1 and end: an engine trap inside the module, never a host fault | `rtbridge::probe_bridge2_out_of_memory_ranges_trap_in_the_sandbox` | held (reachable only from hand-written IR) |
| Every slab class from 8 to 256 stays inside its dlmalloc chunk | `rc::probe_bridge2_every_small_class_stays_inside_its_slab_{release,debug}` | held |

## Known-attack corpus (`docs/research/oxiscript-known-attacks.md`), the rows that apply at an FFI / linked-library boundary

| Row | Test | Result |
|---|---|---|
| 2.3 integer overflow in sizes | `probe_bridge_bomb_over_memory_traps_deterministically`, `probe_bridge2_small_memory_limits_are_clean_errors`, `probe_bridge2_selftest_alloc_passes_every_check` (glue `checked_add`; `ret_bytes` refuses lengths above `i32::MAX`) | held |
| 2.4 cached `(ptr, len)` across a call-out | by construction: Rust never calls back into OxiScript. The only call-out is the runtime allocator's drain: `probe_bridge2_drain_during_rust_allocation_keeps_arguments_alive` | held |
| 2.5 use-after-free through RC | `probe_bridge2_drain_during_rust_allocation_keeps_arguments_alive`, the round-1 suite on the debug blob (poisoning, quarantine) | held |
| 2.9 regex engine / ReDoS | `probe_bridge_regex_redos_is_linear`, `probe_bridge_regex_parse_time_bombs_are_errors`, `probe_bridge2_blob_matches_native_on_hostile_inputs` | held |
| 2.11 UTF-8 | `probe_bridge2_mid_codepoint_slice_traps_before_the_bridge`; lone surrogate in `probe_bridge_json_hostile_values` and the differential | held |
| 2.12 stack overflow | `probe_bridge2_nesting_limits_equal_on_both_blobs`, the F3 measurements | held |
| 2.13 buffer resized during a call | by construction: Wasm `memory.grow` never moves linear memory inside the guest. The drain probe grows memory during the call | held |
| 3.2 out-of-bounds addressing | `probe_bridge2_out_of_memory_ranges_trap_in_the_sandbox` | held |
| 3.8 fuel gaps | Rust code is ordinary metered guest code (fuel probes, `probe_bridge_same_inputs_same_outputs_and_fuel_across_instances`). Bulk-memory cost per byte was not measured separately | held / not run |
| 3.9 fuel exhaustion in the middle of an update | `probe_bridge2_fuel_exhaustion_inside_rust_poisons_and_restart_recovers` | held |
| 3.10 memory growth limits | `probe_bridge2_small_memory_limits_are_clean_errors`, `probe_bridge_bomb_over_memory_traps_deterministically` | held |
| 3.12 `(ptr, len)` decoding | `probe_bridge2_out_of_memory_ranges_trap_in_the_sandbox` (the bridge decodes inside the guest, so the bounds are the engine's) | held |
| 3.13 validation of the merged module | by construction: `compile_inner` validates the merged module with the target's strict feature set (every lower test) | held |
| 4.4 deep nesting | `probe_bridge_json_hostile_depth_is_an_err`, `probe_bridge2_nesting_limits_equal_on_both_blobs` | held |
| 4.13 capability confusion / import name guessing | `probe_bridge2_ir_rt_import_tricks_are_refused`, `probe_bridge2_set_trap_export_name_is_reserved`, round 1 sandbox probes | held |
| 5.1 / 5.2 typosquatting, confusion | closed list of `rust:` specs; odd specs give `OXS-E0302` (round 1, `oxiscript-check`) | held |
| 5.3 build scripts | `serde_json`, `serde_core` and `zmij` run natively at build time. This is an accepted risk, and the notice says so accurately (F6) | held (documented) |
| 5.5 lockfile integrity | `--locked` everywhere. `CARGO_NET_OFFLINE` builds are broken (R2-01, fails closed) | broken (availability) |

## Notes (not findings)

- **Native AOT.** `oxiscript-native` has no fuel in slice 1 (documented, R3-166). A bridge-linked module would run the Rust crates unmetered there, bounded only by the wall-clock timeout. This was not run: there is no bridge plus native path in the tests.
- **Stack size in a manual build.** If `oxiscript-rc` and `oxiscript-rtbridge` were ever built for wasm32 in *one* cargo invocation, feature unification would turn `no-default-stack` on for the plain runtime too, and Rust's default 1 MiB stack would apply. `oxiscript-wasm/build.rs` uses separate invocations and target directories, so the embedded blobs are correct (measured above).
- **`takeText` fallback.** The shims turn invalid UTF-8 from Rust into an `Ok("invalid UTF-8 from a linked crate")` instead of an `Err`. This is unreachable today (Rust `String`s are valid, and error texts are cut on a char boundary), but it would hide a broken binding.
- **Debug blob size.** The debug blob is 1.6 MB (`max_module_bytes` default 4 MiB), so it fits.

## Fixes (lead, 2026-12-01)

| Finding | Fix | Test |
|---|---|---|
| R2-01 | `oxiscript-wasm/build.rs`: `--offline` added once (bridge builds always pass it; the outer `CARGO_NET_OFFLINE` only adds it when no bridge features are built). Verified: `CARGO_NET_OFFLINE=true cargo build --release -p oxiscript-cli` builds. | `r_bridge2_cargo_net_offline_build_passes_offline_twice` passes |
| R2-02 | Accepted as policy, not fixed in slice 1: page scripts compiled by `oxiterm-core` accept `rust:` only when the build unified `rust-bridge` on (still sandboxed and fuel-metered). Planned for 8.N slice 2: `Options::allow_rust_crates`, default off for OxiUI page scripts, on for `oxi`. | — |
| F2 note | `probe_bridge_no_heap_growth_over_many_calls` warms up with `churn(200)` so the debug runtime's quarantine is full before the baseline (R2 analysis: not a leak). | passes with `OXI_RUNTIME=linked-debug` |

Release runs after the fixes: `oxiscript-lower` bad_actor_8n 23/23, bad_actor_8n_r2 10/10, rust_bridge 5/5; `oxiscript-rc` bad_actor_8n_r2 2/2; `oxiscript-wasm` bad_actor_8n_r2 1/1.
