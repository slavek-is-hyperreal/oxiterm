# 8.N slice 1: `import ... from "rust:<crate>"` end to end (design)

Scope: `rust:miniz`, `rust:regex`, `rust:json` run in `oxi run` on wasmi.
Source of the rule: `docs/oxiscript/grammar.md` 2.7, decision D-14. Everything here reuses an existing mechanism; no new syntax.

## Pieces

1. **Guest** (`oxiscript/oxiscript-rtbridge`, done): runtime (`oxiscript-rc`) plus the Rust crates in one `cdylib`.
   Bindings are `extern "C"` exports `oxb_<crate>_<fn>`. Strings and bytes arrive as `(ptr, len)`. The result is one `i32` (protocol in `lib.rs`): `>= 0` is a scalar or the length of pending bytes, `i32::MIN` is "none", any other negative is an error message of length `-(r+1)`. `oxb_take(ptr, len)` copies the pending bytes out.
2. **Shim** (`oxiscript/rustlib/<crate>.oxs`): a bundled OxiScript module, exactly like `std/*`. `import { isMatch } from "rust:regex"` resolves to it (the checker looks `rust:` specs up in the bundled table and marks the module bundled, so `@intrinsic` is allowed there and nowhere else). The shim declares the raw exports with the existing `@intrinsic("rust:oxb_regex_is_match")` attribute (the `rust:` prefix names an export of the linked blob instead of a compiler op) and wraps them into `Result<bool, string>`, `string | null`, `u8[]`. Decoding the protocol (allocate `u8[r]`, call `oxb_take`, `fromUtf8`) is plain checked OxiScript.
3. **Lowering**: an intrinsic named `rust:<field>` becomes an IR `Import { module: "oxi:rt", field, sig }` (sig from the shim's declared parameter and return types; `string` and `u8[]` flatten to `(ptr, len)` by the existing rule) plus `Op::Call`. `oxi:rt` is what the linker already resolves against the runtime's exports, so there is no new import kind.
4. **Link** (`oxiscript-wasm`): when the program imports an `oxb_*` field, the linker merges with the **bridge blob** (runtime plus crates, embedded like `oxiscript_rc.wasm`, built by `build.rs`) instead of the plain runtime. The merge is unchanged: one memory, one table, one allocator (the blob's Rust global allocator calls `oxi_alloc_bytes`). The `oxb_*` exports resolve the program's imports and are not exported by the final module. A program without `rust:` imports links the plain runtime and is byte-identical to before.
5. **Panics** are the runtime's trap kind 10; fuel meters all blob code.

## Limits of slice 1 (go to the slice 2 list)

* One blob with all three crates (about 1 MB); a program that uses any `rust:` import pays for it. Per-crate blobs and stripping unused exports: slice 2.
* No generated bindings (`oxi-bindgen`), no callbacks into OxiScript, the per-crate notice is a `cargo:warning` of `oxiscript-wasm/build.rs` (names and versions come from `Cargo.lock`; cargo replays it whenever the package is built, not in a bare `oxi` run; the table below is its text), no handles (a regex is compiled per call; a cached `Regex` needs handles), no isolated build runner (build scripts of the crates run on the building machine).

## Trust model (owner decision 2026-11-30) and the notice per crate

* **At run time** a linked crate stays inside the Wasm sandbox. `wasm32-unknown-unknown` has no syscalls: the crate reaches the outside world only through the `host:` capabilities the program was granted in `main`. `unsafe` code in it can corrupt only this module's own linear memory, never the host. Fuel meters its CPU like all other guest code.
* **At build time** it is different: a crate's `build.rs` and any proc-macro it (or a dependency) uses run as native code **with full access to the building machine**. Linking a crate therefore means trusting its source at build time. Slice 1 builds on the developer's machine (the bridge blob is built by `oxiscript-wasm/build.rs`, `--locked`, from the committed `Cargo.lock`, `--offline`; if the locked crates are not in the cargo home the build script runs `cargo fetch --locked --target wasm32-unknown-unknown` once and retries, and under `CARGO_NET_OFFLINE` it fails with that command in the message); an isolated build runner is on the slice 2 list.

Measured on the resolved dependency graph for `wasm32-unknown-unknown` (`cargo metadata`, all bridge features; `unsafe` counted as tokens in the sources of the dependency, tests excluded):

| `rust:` module | crate and dependencies | build script | proc-macro | `unsafe` | what it drops (grammar.md 2.7) |
|---|---|---|---|---|---|
| `rust:miniz` | `miniz_oxide` 0.9.1 (forbids `unsafe`), `adler2` 2.0.1 (forbids it); `simd-adler32` is not linked (`with-alloc` only needs `adler2`) | none | none | none outside crates that forbid it | analyses of effects/laws; memory safety of the program is the crate's; a panic is a trap |
| `rust:regex` | `regex` 1.13.2 (2), `regex-automata` 0.4.19 (57), `regex-syntax` 0.8.12 (forbids it), `aho-corasick` 1.1.5 (227), `memchr` 2.8.3 (340) | none | none | yes: `regex-automata`, `aho-corasick`, `memchr` (and 2 in `regex`) | same; ReDoS bounded by linear matching plus fuel (R3-218) |
| `rust:json` | `serde_json` 1.0.154 (16), `serde_core` 1.0.229 (2), `itoa` 1.0.19 (16), `zmij` 1.0.23 (70), `memchr` | **yes**: `serde_json`, `serde_core`, `zmij` (compiler-feature probes) | none | yes, in all of them: `serde_json`, `serde_core` (2), `itoa`, `zmij`, `memchr` (340) | same; JSON has no NaN, so no float-bit concern |

Common to every blob: `oxiscript-rc` (this repo; its `build.rs` only emits linker flags, and it has `unsafe`, it is the runtime) and `dlmalloc` 0.2.14 (`unsafe`, no build script), `cfg-if` (none). No dependency of the three crates is a proc-macro.

## Fuel

A regex compile with Unicode classes (`\w`) costs tens of millions of guest instructions on wasmi: the default 10M budget of `oxi run` is enough for `^a+$` but not for `(\w+)@(\w+)`; raise `--fuel`. A cheaper path (compiled-regex handle, ASCII-only mode) is on the slice 2 list.

## Where the pieces are

* `oxiscript/rustlib/*.oxs`: the shims.
* `oxiscript-check/src/std_lib.rs`: resolution, `rust:oxb_*` intrinsic names, `array_new_u8`.
* `oxiscript-lower/src/{call,ctx}.rs`: `rt_import` (the `oxi:rt` import).
* `oxiscript-ir`: `rt::BRIDGE_IMPORTS` is the allow-list of `oxi:rt` imports (the `oxb_*` exports with exact signatures); the verifier, `compile_inner` and the linker refuse anything else.
* `oxiscript-wasm`: `rust-bridge` feature, `RtSel`, `build.rs` builds the blob.
* Tests: `oxiscript-lower/tests/rust_bridge.rs` (end to end), `oxiscript-check/tests/rust_modules.rs`, `oxiscript-rtbridge/tests`.

The `rust-bridge` feature is on in `oxiscript-cli` and the lower tests, off in the browser playground (a `rust:` import there is a clear `OXS-E0604`, "this build cannot link Rust crates").
