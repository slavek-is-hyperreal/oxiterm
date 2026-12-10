# Stage 8.N part 3a — Own Rust Code (`rust:./crates/<name>` and inline `rust function`)

Stage 8.N part 3a lets OxiScript projects include their own Rust libraries alongside `oxi.toml` or embed short Rust functions directly in `.oxs` files, under the same conscious opt-in, Wasm sandbox, and offline determinism rules as the bundled bridge (`regex`, `json`, `miniz`).

## Scope Delivered

1. **Local Rust crates (`import { f } from "rust:./crates/<name>"`)**
   * A regular Rust library crate placed inside the project root (`Cargo.toml`, `Cargo.lock`, `src/lib.rs`) is inspected cleanly, compiled to `wasm32-unknown-unknown` with Cargo (`--locked --offline`), and statically linked with `oxiscript-rc` + `oxiscript-rtbridge` (`std-bridge`).
   * **Path confinement (`OXS-E0413`):** Import paths must start with `rust:./`. Absolute paths, `..`, backslashes, colons, empty segments, and symlinks leaving the project or crate root are refused. Missing `Cargo.lock` or `[lib].crate-type` without `"rlib"` is refused.
   * **Export matching (`OXS-E0413`):** Raw `#[no_mangle]` / `#[export_name]` functions in `src/lib.rs` are refused; plain `pub fn` items whose signatures cross the OxiScript boundary (numbers `i8..i64`, `u8..u64`, `f32`, `f64`, `bool`, `&str`/`String`, `&[u8]`/`Vec<u8>`, `Result<(), String>`, `Result<T, String>`) get typed OxiScript shims. Any `pub fn` with unsupported types records its signature mismatch and raises `OXS-E0413` if imported.
   * **Template:** `oxi new <name> --template rust-crate` scaffolds a complete project (`oxi.toml`, `main.oxs`, `crates/greeter/{Cargo.toml,Cargo.lock,src/lib.rs}`) with passing `oxi check`, `oxi fmt --check`, `oxi run`, and `cargo test --locked --offline`.

2. **Inline `rust function` blocks**
   * Top-level declarations `[export] rust function name(params)[: Ret] { ... }` in `.oxs` files are lexed cleanly with nested Rust comment and raw/byte string support (`oxiscript-syntax`), signature-checked against the boundary types (`oxiscript-check`), and extracted into an isolated generated crate `oxiscript-inline-rust` with `#![forbid(unsafe_code)]` at crate root.
   * Dependencies are strictly limited to `core`/`std` plus crates already opted into by the program (all 15 bundled `oxi-bindgen` modules — including `miniz_oxide 0.8`, `regex`, `serde_json`/`serde`, `jiff`, `image`, `glam`, `unicode-segmentation`, `semver`, `base64`, `hex`, `sha2`, `crc32fast`, `url` — and opted-in local crates).
   * **`rustc` diagnostic mapping (`OXS-E0414`):** `cargo check --message-format=json` and `cargo build` errors map byte-accurately from `oxiscript-inline-rust/src/lib.rs` back to exact `.oxs` files, lines, and columns — and from local crate `.rs` files back to project-relative `.rs` paths.
   * **Browser / course refusal (`OXS-E0413`):** `oxiscript-playground` sets `CheckOptions::inline_rust_unavailable_reason` so inline `rust function` declarations fail clearly at check/compile time (`"inline rust blocks are not available in the playground or course (there is no rustc in the browser)"`), even if `@rust("inline")` or `configure_rust` is present.

3. **Conscious Opt-In, Trust Model Notice, and Determinism**
   * Projects opt in via `[rust] crates = ["./crates/<name>"]` and `[rust] inline = true` (or `"inline"` in `crates`); standalone single files may use `@rust("inline")` on `main`. Without opt-in, `cargo` is never invoked (`OXS-E0412`).
   * `oxi check`, `oxi run`, and `oxi build` emit the trust-model notice naming `"inline"` (`#![forbid(unsafe_code)]`, no build script, no proc-macro) and per-crate measured audits for local crates (dependencies, build scripts, proc-macros, `unsafe` scan).
   * Builds pass `--locked --offline`, `CARGO_NET_OFFLINE=true`, `CARGO_INCREMENTAL=0`, and `--remap-path-prefix` over the workspace, project root, and `$CARGO_HOME`; `oxiscript-wasm` drops runtime/Rust custom sections during `link::merge`, producing byte-identical `.wasm` outputs with zero host path leakage.

## Integration with `oxi-bindgen` (Slice 3b)

1. **Shared runtime & pending buffer (`oxiscript-rtbridge` + `oxi-bindgen`):**
   `oxiscript-rtbridge` (`std-bridge`) links `oxi-bindgen` and delegates its `#[global_allocator]` (`OxiAlloc`) and `oxb_take` pending-byte buffer directly to `oxi_bindgen::rt` via `oxiscript_rtbridge::glue`. Programs that mix local crates, inline `rust function`s, and any of the 15 `oxi-bindgen` bundled crates therefore share one linear memory heap and one pending buffer.
2. **Unified `CustomRuntime` & `trunc_sat` Core Wasm lowering (`oxiscript-wasm`):**
   `link::inspect_runtime_bytes` validates both embedded runtimes (`Plain`, `Debug`, `BridgeCore`, `BridgeCoreDebug`, `Bridge`, `BridgeDebug` cached in `OnceLock`) and uncached `RtSel::Custom(&[u8])` blobs with `SATURATING_FLOAT_TO_INT`, lowering any `trunc_sat` ops from prebuilt `libstd` into Core Wasm polyfills (`lower_trunc_sat`) before strict ABI 1.0 validation.
3. **Local-crate inspector boundary (`oxiscript-cli/src/rust_bridge.rs`):**
   User local crates (`rust:./crates/<name>`) continue to use 3a's plain-crate `SynCrateInspector` (`RustCrateInspector::inspect_local_crate`), so local `crates/<name>/Cargo.toml` files need no `oxi-bindgen` or `oxiscript-rc` dependency; the generated `oxiscript-user-bridge` wrapper links `oxiscript-rc` + `oxiscript-rtbridge` (`oxi-bindgen` runtime) automatically against the embedded `oxiscript/oxiscript-cli/rust-bridge.lock` under `--locked --offline`. Supporting `#[oxi::module]` directly inside local crates via `oxi-bindgen::schema::generate_module_from_src` remains cleanly decoupled behind `RustCrateInspector`.
4. **IR Verifier Option (`oxiscript-ir`):**
   `VerifyOptions::allow_user_bridge` (`default: false`) permits `oxi:rt` imports matching `oxb_u_<id>` and `oxb_take_{i32,i64,f32,f64}` only when the trusted toolchain passes a compiled `CustomRuntime`.

## Bridge Lockfile Design (`oxiscript-cli/rust-bridge.lock`, BA-8N3-11)

* **Problem:** Manually pruning the workspace `Cargo.lock` by crate name dropped transitive optional/build/proc-macro edges needed by bundled crates (`image`, `semver`, `jiff`, `json`), causing `cargo --locked --offline` to fail (`BA-8N3-11`).
* **Design choice:** Cargo with `--locked` accepts inactive optional dependencies in a `Cargo.lock` ONLY when those optional `[dependencies]` remain declared in the package manifest (`vendor/oxiscript-rtbridge/Cargo.toml`), while rejecting a lockfile that omits declared dependencies or leaves orphan unused registry packages. Therefore:
  1. `oxiscript/oxiscript-cli/src/rust_bridge_tpl.rs` emits `vendor/oxiscript-rtbridge/Cargo.toml` with all 15 bundled optional `[dependencies]` intact (`optional = true`), while generated `bridge/Cargo.toml` activates only the program's opted-in `oxi_rtbridge_*` features.
  2. `oxiscript/oxiscript-cli/rust-bridge.lock` stores a complete Cargo-resolved offline lockfile covering all 15 bundled modules (16 specs including `miniz`/`miniz_oxide` and `json`/`serde_json`) plus the union of `oxiscript-inline-rust` dependencies. `build_combined_cargo_lock` keeps these Cargo-resolved registry entries immutable and filters only `oxiscript-inline-rust`'s direct `dependencies` list to the opted-in bundled + local crates, so every subset builds cleanly with `--locked --offline`.
* **Local crates with external dependencies:**
  * Compatible dependencies cached in Cargo's offline registry and committed in the local crate's `Cargo.lock` (without conflicting versions or extra feature edges on crates already in `rust-bridge.lock`) are merged cleanly into the bridge `Cargo.lock` (`registry_pkgs.entry(...).or_insert(...)`) and build offline with `--locked --offline`.
  * When a local crate requires a dependency or feature edge incompatible with `rust-bridge.lock` (for example enabling `semver/serde` where `rust-bridge.lock` locks `semver` without `serde`) or misses offline cache entries during the bridge build, `cargo --locked --offline` fails closed without contacting the network and `format_cargo_stderr_diagnostic` maps the failure to a clear `OXS-E0414` diagnostic explaining `--locked --offline`, how to update/fetch the local `Cargo.lock` offline (`cargo generate-lockfile`, `cargo fetch --locked --target wasm32-unknown-unknown`), and compatibility with `rust-bridge.lock` (suppressing Cargo's generic advice to drop `--locked`).
  * Missing `Cargo.lock` or uncached crates during local crate inspection continue to fail closed offline in `inspect_cargo_metadata` (`OXS-E0413`).
* **Stale-lock detection and refresh:**
  * Unit test `rust_bridge::tests::rust_bridge_lock_matches_workspace_lock_for_all_bundled_crates` checks that `oxiscript/oxiscript-cli/rust-bridge.lock` stays aligned with the repository workspace `Cargo.lock` for all shared registry packages, contains entries for every spec in `BUNDLED_CRATES`, and fails loudly if `Cargo.lock` is updated without refreshing the bridge lock.
  * Refresh command (offline, deterministic): `cargo run -p oxiscript-cli --example sync_rust_bridge_lock`.

## Tests & Verification

* `oxiscript-cli/tests/rust_local_and_inline.rs`: E2E `oxi check`/`build`/`run` for local crates and inline `rust function` blocks, differential parity against native Rust evaluation, byte-determinism and zero host-path leakage, combined 3a+3b test (`local_and_inline_combine_with_3b_bindgen_crates_in_one_program`), local-crate external dependency handling (compatible cached `either` builds offline; `semver/serde` mismatch emits actionable `OXS-E0414` offline; uncached crate emits `OXS-E0413` offline), refusal without opt-in (`OXS-E0412`), path/symlink escape & missing lockfile & unsupported export declaration refusals (`OXS-E0413`), `rustc` compile error line mapping for both `.rs` and `.oxs` plus `unsafe` rejection in `#![forbid(unsafe_code)]` (`OXS-E0414`), and `oxi new --template rust-crate` (`oxi check`, `oxi fmt --check`, `oxi run`, `cargo test --locked --offline`).
* `oxiscript-cli/tests/bad_actor_8n_slice3.rs`: `ba_8n3_11_every_bundled_crate_builds_with_an_inline_block` (un-ignored) tests all 15 bundled modules / 16 specs individually with inline `rust function` blocks plus a multi-crate combination (`check` + `build` + `run`) under `--locked --offline`.
* `oxiscript-cli` unit test `rust_bridge::tests::rust_bridge_lock_matches_workspace_lock_for_all_bundled_crates`: detects stale `oxiscript/oxiscript-cli/rust-bridge.lock` against workspace `Cargo.lock`.
* `oxiscript-wasm/src/link.rs`: `custom_runtime_lowers_trunc_sat_and_passes_strict_abi_validation` verifies all 8 `trunc_sat` instructions are lowered to Core Wasm polyfills on `RtSel::Custom(&[u8])` and pass strict ABI 1.0 validation.
* `oxiscript-playground/tests/bad_actor_8n.rs`: verifies inline `rust function` refusal in browser playground mode (`OXS-E0413`).
* `oxiscript-abi`, `oxiscript-ir`, `oxiscript-check`, `oxiscript-syntax`, `oxiscript-wasm`, `oxiscript-lower`, `oxiscript-cli` suites + `oxiscript-abi` registry check for `OXS-E0414`.
