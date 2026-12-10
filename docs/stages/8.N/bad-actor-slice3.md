# BAD ACTOR 8.N slice 3: `oxi-bindgen`, local crates and inline `rust function` blocks

Reviewer: Claude Opus (BAD ACTOR). Target: `dev` at 51bae38 (slice 3a local crates and inline blocks merged with the slice 3b `oxi-bindgen` runtime; the merge conflicts were resolved by Gemini). Earlier rounds: [slice 1](bad-actor-slice1.md), [slice 1 round 2](bad-actor-slice1-r2.md), [slice 2](bad-actor-slice2.md); their findings were re-run (below) and did not regress.

Scope: the bindgen runtime at the boundary (handles, wire format, callbacks, the `Oxi<'a>` token, allocation glue), the custom runtime (`RtSel::Custom`, validation features, `trunc_sat` lowering, the merge), build-time host safety of local crates and inline blocks (path confinement, cargo configuration, cache directory, lockfile, notice), `#![forbid(unsafe_code)]`, determinism across executors, fuel, and the trust-model text.

## Verdict

One memory-safety bug at the boundary (BA-8N3-01: a safe OxiScript program could make a Rust method use freed memory; in Wasm it reached an indirect call through a stale pointer) and two build-host problems (BA-8N3-02, BA-8N3-04: on `oxi check` a project could run a program of its choice on the building machine although the notice said the inline crate runs nothing; on a shared machine another local user could do the same through the cache in `/tmp`). All three are fixed with regression tests, as are two smaller ones (BA-8N3-03 race between parallel builds, BA-8N3-05 compile-time reads of host files from an inline block). The Wasm sandbox itself held: the custom runtime may import only `oxi:rt.oxi_set_trap`, only ABI functions are re-exported, the final module is validated with the target's feature set, and the shadow stack traps on overflow.

Slice 3 is on `dev` only; no release tag contains the commits that introduced the fixed problems (checked with `git tag --contains`).

## Commands

```
. rust-env.sh; ulimit -c 0
export TMPDIR=$SCRATCH CARGO_TARGET_DIR=$SCRATCH/target-ba-8n3 CARGO_BUILD_JOBS=4
cargo test -p oxi-bindgen                                         # bad_actor_8n_slice3 (5) + bindgen
cargo test -p oxiscript-lower --test bad_actor_8n_slice3          # 2 (linked blob, release and debug runtime)
cargo test -p oxiscript-cli --test bad_actor_8n_slice3            # 12 passed (incl. BA-8N3-11)
cargo build --release -p oxiscript-native-host
OXI_W2C2_SRC=$SCRATCH/w2c2-src OXI_REQUIRE_W2C2=1 \
  OXI_NATIVE_HOST_LIB=$CARGO_TARGET_DIR/release/liboxiscript_native_host.a \
  cargo test -p oxiscript-native --test bad_actor_8n_slice3_native  # 1 (skips without w2c2)
```

## Findings

| Id | Priority | Finding | Test | Status |
|---|---|---|---|---|
| BA-8N3-01 | P1 | Handle table: a value moved while Rust held a reference to it (use after free from safe OxiScript) | `oxi-bindgen` `bad_actor_8n_slice3::ba_8n3_01_*`; `oxiscript-lower` `bad_actor_8n_slice3::ba_8n3_01_handle_table_growth_inside_callback` | fixed |
| BA-8N3-02 | P1 | Rust build cache at a fixed shared path in the temporary directory | `oxiscript-cli` `ba_8n3_02_foreign_or_open_cache_root_is_refused`, `ba_8n3_04_*` (mode check) | fixed |
| BA-8N3-03 | P2 | Parallel builds overwrite each other's bridge module in the shared target directory | `ba_8n3_03_concurrent_builds_link_their_own_bridge` | fixed |
| BA-8N3-04 | P1 | Cargo honoured the project's (or `/tmp`'s) `.cargo/config.toml`: `rustc-wrapper` ran on `oxi check` | `ba_8n3_04_project_cargo_config_is_not_honoured` | fixed |
| BA-8N3-05 | P2 | Inline blocks could read host files and environment variables at compile time (`include_str!`, `env!`, `#[path]`) | `ba_8n3_05_inline_host_reads_are_refused`, `ba_8n3_05_forwarded_tokens_are_caught_by_dep_info` | fixed |
| BA-8N3-06 | P3 | The `unsafe` audit of local crates is a keyword text scan | none (recommendation) | open |
| BA-8N3-07 | P3 | Raw symbol attributes are refused only on top-level functions of `src/lib.rs` | none (recommendation) | open |
| BA-8N3-08 | P3 | Page scripts with `rust="inline"` get a code-generator error instead of the clear refusal | none (recommendation) | open |
| BA-8N3-09 | P2 | Notice lines for `rust:url` and `rust:glam` claimed no build script / no proc-macro | `ba_8n3_09_url_notice_names_build_scripts_and_proc_macros` | fixed (text); generation from the graph open |
| BA-8N3-10 | P3 | The private cache path leaked into the stderr fallback diagnostic | covered by the BA-8N3-11 probe output | fixed |
| BA-8N3-11 | P2 | The generated Cargo.lock is inconsistent for `image`, `jiff`, `semver`, `json` with an inline block or local crate | `ba_8n3_11_every_bundled_crate_builds_with_an_inline_block`, `rust_bridge::tests::rust_bridge_lock_matches_workspace_lock_for_all_bundled_crates` | fixed (slice 3a follow-up) |
| BA-8N3-12 | P3 | `miniz` + `miniz_oxide` (or `json` + `serde_json`) wrote the same dependency key twice | `ba_8n3_12_aliases_of_one_crate_with_inline_blocks` | fixed |
| BA-8N3-13 | P3 | `oxi-bindgen` test flaked: two tests share the static `Counter` table | `bindgen.rs` (serialised) | fixed |

### BA-8N3-01 (P1, fixed): the handle table moved values that Rust was borrowing

`HandleTable<T>` kept each object inline in `Vec<Slot<T>>` (`val: Option<T>`). `with` / `with_mut` hand the Rust method a pointer into that vector and keep it for the whole call. A method that calls back into OxiScript (`CompiledRegex.visitMatches`, `IntBag.forEach`, any `#[oxi::export(class)]` method with an `OxiFn`, also in local crates that use `oxi-bindgen`) lets the callback construct objects of the same class; when that grows the vector, it reallocates, and the method continues on the freed copy. The comment claimed the value was "pinned in `Option<T>`".

Reproduction: natively, `HandleTable::with(h, |v| { insert 4096 values; with(h, ...) })` sees two different addresses and the test process dies with SIGSEGV. In Wasm, the program in `oxiscript-lower/tests/bad_actor_8n_slice3.rs` (`regex_table_growth_in_visit`: compile 200 regexes inside the first `visitMatches` callback) traps with `IndirectCallToNull`: the regex iterator read a function pointer from freed memory. With a prepared heap the stale pointer can name another function of the module's table, so this is control-flow corruption inside the module, reached from safe OxiScript. The host stays safe (the module's memory and table only).

Fix: the slot holds `Option<Box<T>>`; the boxed value does not move when the vector grows. Deferred drop, generation checks and the borrow state are unchanged.

### BA-8N3-02 (P1, fixed): the build cache was a fixed shared directory

`check_or_build` used `std::env::temp_dir().join("oxi-rust-cache")`, normally `/tmp/oxi-rust-cache`, with the workspace at `ws_<fnv64 of the inputs>` (predictable) and one shared `target` directory. On a machine with several users, another user could create that directory first and (a) put symlinks at the generated file names, so `write_if_changed` (`create_dir_all` + `fs::write`, both follow symlinks) overwrites files of the victim, (b) change the generated sources between writing and building, or (c) replace build-script executables cached in `target/`, which cargo then runs natively as the victim.

Fix: `rust_cache_root()` uses `<TMPDIR>/oxi-rust-cache-<uid>`, created with mode 0700; an existing one must be a real directory (not a symlink) owned by the current user with no group or other permission bits, or the build is refused with `OXS-E0414` before anything is written. The user id comes from `/proc/self` or the owner of a file created with `O_EXCL` (no libc dependency).

### BA-8N3-03 (P2, fixed): parallel builds raced on the bridge module

All builds share `target/`, where the bridge cdylib lands at the fixed path `wasm32-unknown-unknown/release/oxiscript_user_bridge.wasm`. Cargo locks the target directory only while it runs, so build A could read the module that build B wrote a moment later; with the same inline function names (same `oxb_u_*` symbols) the program links B's code silently. Parallel test runs and two editors running `oxi check` hit this.

Fix: an exclusive lock on `<cache>/build.lock` (`File::lock`) from writing the workspace until the module has been read.

### BA-8N3-04 (P1, fixed): the project's cargo configuration ran on `oxi check`

Cargo reads `.cargo/config.toml` from its working directory and every parent. `oxi` started cargo (`cargo metadata` for local crates, `cargo check` / `cargo build` for the bridge) in the user's working directory, usually the project. A project, or a single downloaded file next to a `.cargo/` directory, with only `[rust] inline = true` (notice: "#![forbid(unsafe_code)], no build script, no proc-macro") could set `build.rustc-wrapper` or `build.rustc` and run a program of its choice on `oxi check`; `[source]` replacement could also swap the bundled crates for other code. `env_remove("RUSTC_WRAPPER")` does not cover the configuration file. A run from `/tmp` would also read `/tmp/.cargo/config.toml`, which any local user can create.

Reproduction: the test above with the fix removed fails at "the project's .cargo/config.toml rustc-wrapper ran on `oxi check`".

Fix: every cargo the toolchain starts runs in `$HOME` (or `/` without one): its parents are system directories, and its own `.cargo` is the user's configuration, which applies as in any cargo run.

### BA-8N3-05 (P2, fixed): compile-time reads of the building machine from an inline block

`include_str!("/home/u/.ssh/id_rsa")`, `include_bytes!`, `include!`, `env!("TOKEN")`, `option_env!` and `#[path = "/abs/file.rs"] mod m;` compile under `#![forbid(unsafe_code)]` and bake any file or variable the builder can read into the module (and from there into a published `.wasm` or the program's output). The inline notice promises that the block does nothing on the building machine.

Fix, in two layers. (1) Before cargo runs, the body of every inline block is tokenised (`proc-macro2`) and these macro names (also as raw identifiers and when passed to a `macro_rules!` helper as an identifier), `env` outside a path, and a `path = ...` attribute are refused with `OXS-E0414` at the exact `.oxs` line. `std::env::var(...)` (a path; empty at run time on `wasm32-unknown-unknown`) stays allowed. (2) A token filter cannot see everything: a `macro_rules!` helper that forwards `tt`s builds `#[path = "/etc/hostname"] mod x;` or `core::include_bytes!(...)` out of pieces (found by the advisor review of this round; reproduced: rustc read the file and its error quoted a token of it). So after every `cargo check` / `cargo build`, rustc's dep-info of the inline crate (the `.d` file next to the artifact cargo reports) is read: any source file other than the inline crate's own `src/lib.rs`, and any `# env-dep:` line, refuses the build before linking; missing dep-info also refuses. And when a compile fails with a primary span in a file outside the program and its crates, the rustc message is replaced by a fixed text, so a failed read cannot quote the file. Local crates are not filtered: they may run build scripts anyway, and their notice says so.

### BA-8N3-06 (P3, open): the `unsafe` audit of local crates is a keyword scan

`source_uses_unsafe` looks for the word `unsafe` in the crate's `src/**/*.rs` and in each dependency's `src/`. It misses the attributes the `unsafe_code` lint treats as unsafe (`#[no_mangle]`, `#[export_name]`, `#[link_section]`), `unsafe` generated by macros, and dependencies whose sources live elsewhere (`[lib] path`), and it reports `unsafe` that appears only in comments or strings. The line states what it measured ("no `unsafe` keyword found"), so it is not wrong, but [8.Capsule](../../roadmap/oxiscript.md#s-8-capsule) will decide "capsule by default" on this answer. Recommendation: decide it by compiling the crate with `-F unsafe_code` (a probe build) or with a `syn` walk over tokens and attributes, per crate of the graph, and print the method in the notice.

### BA-8N3-07 (P3, open): raw symbol attributes outside the top level of `src/lib.rs`

The local-crate inspector refuses `#[no_mangle]` / `#[export_name]` only on top-level functions of `src/lib.rs`. A submodule, an `impl` or a `static` can still export a raw symbol into the bridge module. The sandbox holds (the merge refuses runtime imports other than `oxi_set_trap`, re-exports only ABI functions, and a duplicate of a runtime symbol is a link error), but a local crate can shadow an `oxb_*` export of a bundled crate or of an inline block. Recommendation: after the build, compare the custom runtime's export list with the expected set (ABI functions, `oxb_*` of the opted-in crates, `oxb_u_*` of this build, `__heap_base` and the runtime globals) and refuse anything else.

### BA-8N3-08 (P3, open): page scripts and inline blocks

OxiUI page scripts (`oxiterm-core` `compile_cached`) do not set `inline_rust_unavailable_reason`. A `<script lang="oxs" rust="inline">` with a `rust function` passes the checker and fails in the code generator ("uses custom Rust bridge ... without a compiled custom Rust runtime"): closed, but unclear. Recommendation: set the same reason as the playground ("the server builds no Rust").

### BA-8N3-09 (P2, fixed text): notice lines for `rust:url` and `rust:glam`

The notice said `rust:url` has "no build script, no proc-macro"; `url` 2.5 uses `idna` 1.x and icu4x, whose graph (checked in the generated Cargo.lock and `cargo metadata`) has build scripts in `icu_normalizer_data`, `icu_properties_data`, `proc-macro2`, `quote` and the proc-macros `displaydoc`, `yoke-derive`, `zerofrom-derive`, `zerovec-derive`. `rust:glam` claimed no build script; `libm` has one. Both lines are corrected. The other hand-written lines were not all verifiable by hand (features differ between the blob and the generated graph). Recommendation: generate the bundled lines the way local crates get theirs, from `cargo metadata` of the graph that is actually built (`custom-build` and `proc-macro` targets), and test them against the lockfile in CI.

### BA-8N3-10 (P3, fixed): cache path in diagnostics

When cargo failed without a JSON message (for example a manifest error), its stderr went into the diagnostic as is, with the absolute cache and project paths. They are now replaced with `<rust-build>` and `.`.

### BA-8N3-11 (P2, fixed in slice 3a follow-up): the generated lockfile did not fit every bundled crate

Previously, with an inline block or a local crate, the bridge was built from a Cargo.lock that `build_combined_cargo_lock` assembled from the workspace lock with hand-written pruning. For `image` and `semver` cargo reported "cannot update the lock file ... because --locked was passed", and for `jiff` and `json` it looked for `serde_derive =1.0.229` (pruned from the lock). So a program combining an inline block or a local crate with one of these four crates could not be built.

Fix: manual pruning was removed. `vendor/oxiscript-rtbridge/Cargo.toml` keeps all 15 optional `[dependencies]` intact (while `bridge/Cargo.toml` enables only the program's opted-in features), and `oxiscript-cli` embeds a complete Cargo-resolved offline lockfile (`oxiscript/oxiscript-cli/rust-bridge.lock`, refreshed via `cargo run -p oxiscript-cli --example sync_rust_bridge_lock` and checked against the workspace `Cargo.lock` by `rust_bridge_lock_matches_workspace_lock_for_all_bundled_crates`). `#[ignore]` was removed from `ba_8n3_11_every_bundled_crate_builds_with_an_inline_block`, which now verifies all 15 modules (16 specs) individually with inline blocks plus a multi-crate combination (`check`, `build`, `run`) under `--locked --offline`. Local crates whose external dependencies or feature sets diverge from `rust-bridge.lock` or lack offline cache entries fail cleanly under `--locked --offline` without touching the network (`OXS-E0414` / `OXS-E0413`, see `docs/stages/8.N/implementation-slice3a.md`).

### BA-8N3-12 (P3, fixed): duplicate dependency keys

`crates = ["miniz", "miniz_oxide"]` (or `["json", "serde_json"]`) with `inline = true` wrote `miniz_oxide = ...` twice into the inline crate's manifest, and every build failed. The lines are now deduplicated.

### BA-8N3-13 (P3, fixed): flaky `oxi-bindgen` test

`handle_table_deinit_borrow_and_deferred_drop` asserts the live count of the static `Counter` table while `native_raw_calls_roundtrip_pending` creates a `Counter` in parallel. The two tests now hold a shared mutex.

## Attacks that held

| Attack | Where | Result |
|---|---|---|
| Forged handles (0, negative, wrong generation, index past the end), double `deinit`, a stale handle after its slot is reused | `oxi-bindgen` `ba_8n3_forged_handles_are_refused`, `ba_8n3_01_deferred_drop_with_growth_and_slot_reuse` | held: `0` from drop, a panic (trap 10) from use |
| Wire lengths near `u32::MAX` | `ba_8n3_wire_reader_huge_lengths_fail_cleanly` | held: checked add, clean panic |
| A `&str` argument whose only OxiScript reference is dropped inside the callback (`visitMatches`, text reassigned, heap churned) | `oxiscript-lower` `ba_8n3_str_argument_outlives_callback_reassignment`, release and debug runtime | held: the caller keeps its reference for the call |
| `#[no_mangle]`, `#[export_name = "oxi_alloc_bytes"]`, `#![allow(unsafe_code)]`, `#[link_section]`, `#[cfg_attr(all(), allow(unsafe_code))]` inside an inline body | `oxiscript-cli` `ba_8n3_forbid_unsafe_covers_symbol_attributes_in_inline_blocks` | held: `unsafe_code` / E0453, mapped to the `.oxs` line |
| Closing the generated function early from the body (brace balance in strings, raw strings, char literals, nested comments, lifetimes) | code reading of `lex_rust_block` | held: the lexer's rules match rustc's for every token kind that can hide `}`; the body must be ASCII without control characters |
| Shadow stack overflow (bounded: 200 frames of 1 KiB in 128 KiB) | `ba_8n3_shadow_stack_overflow_traps` | held: the stack is placed first, overflow wraps below 0 and traps (`OXS-E0422`) |
| Endless loop in an inline block; `HashMap` iteration order | `ba_8n3_inline_rust_is_metered_and_hashmaps_are_deterministic` | held: fuel stops it under wasmi; fixed hash keys on `wasm32-unknown-unknown` |
| Determinism wasmi against w2c2 for glam (NaN, zero vectors, extremes), jiff (DST edges, leap year), sha2, crc32fast, url, image blur/resize (float kernels, NaN sigma), semver, unicode-segmentation, regex | `oxiscript-native` `ba_8n3_rust_crates_identical_under_wasmi_and_w2c2` (w2c2 required) | held: identical transcripts. Native builds have fuel off by default (D-50, 2026-12-09); time and memory limits stay |
| Custom runtime importing a host function, a second memory, threads/atomics, SIMD, passive element segments, a start section | code reading of `inspect_runtime_bytes` / `parse_module` / `merge` | held: only `oxi:rt.oxi_set_trap` may be imported; SIMD and threads fail validation; reference types and `trunc_sat` are accepted only for lowering, and the merged module is validated with the target's feature set; only ABI functions are re-exported |
| Program importing an `oxb_u_*` of another build or with another signature; a crate the build did not opt into | code reading of `select_runtime`, `check_rt_import_with` | held: the export must be declared by this custom runtime, with the same IR signature, owned by an opted-in crate |
| Local crate paths: `./`, `./.`, `..`, `//`, symlinks to the project root, to `/` and into `/usr/lib`, nested symlink chains | `ba_8n3_local_crate_paths_stay_confined` | held: E0412 / E0413 before cargo |
| Control characters from rustc messages in the terminal and JSON output | code reading, BA-8N3-11 probe output | held: escaped (`\x0a`) in text, JSON-escaped |
| Playground / course with `@rust("inline")` | `oxiscript-playground` `bad_actor_8n` (slice 3a test, re-run) | held: clear `OXS-E0413` refusal |
| Earlier rounds (F1 allocator, F4 allow-list, R2-01, N2-01..05, 3a/3b suites) | regression run below | held |

## Notes

* With a custom runtime, `debug_runtime` is ignored: the build links the release bridge it compiled. Worth a sentence in the docs or a debug build of the user bridge.
* Downloaded single files with `@rust("inline")` still opt themselves in (by design, slice 2). After BA-8N3-04 and BA-8N3-05 an inline block cannot run anything on the building machine except through crates the user opted into. rustc may still open a file a smuggled macro names (the read happens during compilation), but the build is refused and its content reaches neither the module nor the diagnostics.
