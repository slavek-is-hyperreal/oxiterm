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
   * Dependencies are strictly limited to `core`/`std` plus crates already opted into by the program (`miniz_oxide`, `regex`, `serde_json`, and opted-in local crates).
   * **`rustc` diagnostic mapping (`OXS-E0414`):** `cargo check --message-format=json` and `cargo build` errors map byte-accurately from `oxiscript-inline-rust/src/lib.rs` back to exact `.oxs` files, lines, and columns — and from local crate `.rs` files back to project-relative `.rs` paths.
   * **Browser / course refusal (`OXS-E0413`):** `oxiscript-playground` sets `CheckOptions::inline_rust_unavailable_reason` so inline `rust function` declarations fail clearly at check/compile time (`"inline rust blocks are not available in the playground or course (there is no rustc in the browser)"`), even if `@rust("inline")` or `configure_rust` is present.

3. **Conscious Opt-In, Trust Model Notice, and Determinism**
   * Projects opt in via `[rust] crates = ["./crates/<name>"]` and `[rust] inline = true` (or `"inline"` in `crates`); standalone single files may use `@rust("inline")` on `main`. Without opt-in, `cargo` is never invoked (`OXS-E0412`).
   * `oxi check`, `oxi run`, and `oxi build` emit the trust-model notice naming `"inline"` (`#![forbid(unsafe_code)]`, no build script, no proc-macro) and per-crate measured audits for local crates (dependencies, build scripts, proc-macros, `unsafe` scan).
   * Builds pass `--locked --offline`, `CARGO_NET_OFFLINE=true`, `CARGO_INCREMENTAL=0`, and `--remap-path-prefix` over the workspace, project root, and `$CARGO_HOME`; `oxiscript-wasm` drops runtime/Rust custom sections during `link::merge`, producing byte-identical `.wasm` outputs with zero host path leakage.

## Boundary for `oxi-bindgen` (Parallel Session Seam)

Another worktree is implementing `oxi-bindgen` and the remaining gate crates. To keep merging mechanical:

1. **Crate Inspection Trait (`oxiscript/oxiscript-cli/src/rust_bridge.rs`):**
   `RustCrateInspector::inspect_local_crate(spec, canon_root) -> Result<LocalCrateSpec, String>` is currently implemented by `SynCrateInspector`. Replacing `SynCrateInspector` with an `oxi-bindgen` inspector requires zero changes in `oxiscript-syntax`, `oxiscript-check`, `oxiscript-ir`, `oxiscript-lower`, or `oxiscript-wasm`.
2. **Prebuilt Custom Runtime (`oxiscript-wasm` & `oxiscript-lower`):**
   `oxiscript_wasm::CompileOptions::custom_runtime: Option<CustomRuntime>` carries the compiled `wasm32-unknown-unknown` `cdylib` (`oxiscript-rc` with `no-panic-handler` + `oxiscript-rtbridge` with `std-bridge` + compiled Rust crates) and its allow-listed `(export_symbol, ir_sig, owner_crate_id)` table (`oxb_u_*` plus `oxb_take_{i32,i64,f32,f64}`).
3. **IR Verifier Option (`oxiscript-ir`):**
   `VerifyOptions::allow_user_bridge` (`default: false`) permits `oxi:rt` imports matching `oxb_u_<id>` and `oxb_take_{i32,i64,f32,f64}` only when the trusted toolchain passes a compiled `CustomRuntime`.

## Tests & Verification

* `oxiscript-cli/tests/rust_local_and_inline.rs`: E2E `oxi check`/`build`/`run` for local crates and inline `rust function` blocks, differential parity against native Rust evaluation, byte-determinism and zero host-path leakage, refusal without opt-in (`OXS-E0412`), path/symlink escape & missing lockfile & unsupported export declaration refusals (`OXS-E0413`), `rustc` compile error line mapping for both `.rs` and `.oxs` plus `unsafe` rejection in `#![forbid(unsafe_code)]` (`OXS-E0414`), and `oxi new --template rust-crate` (`oxi check`, `oxi fmt --check`, `oxi run`, `cargo test --locked --offline`).
* `oxiscript-playground/tests/bad_actor_8n.rs`: verifies inline `rust function` refusal in browser playground mode (`OXS-E0413`).
* `oxiscript-abi`, `oxiscript-ir`, `oxiscript-check`, `oxiscript-syntax`, `oxiscript-wasm`, `oxiscript-lower`, `oxiscript-cli` suites + `oxiscript-abi` registry check for `OXS-E0414`.
