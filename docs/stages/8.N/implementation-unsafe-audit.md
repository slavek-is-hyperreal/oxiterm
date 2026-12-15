# 8.N closing items: the `unsafe` audit, the 8.Capsule policy hook and the export whitelist

Task T6, closing [BA-8N3-06, BA-8N3-07 and BA-8N3-09](bad-actor-slice3.md). Code: `oxiscript/oxiscript-cli/src/rust_audit.rs` (the walk), `rust_bridge.rs` (policy, whitelist), `rustnotice.rs` (report), `examples/sync_rust_bridge_lock.rs` (the generated table `rust-bridge-audit.json`).

## The audit (BA-8N3-06)

**Method: a token walk.** Every `.rs` file of every package that links into the module (not `build.rs`, `tests/`, `benches/`, `examples/`) is lexed with `proc_macro2`. It flags the keyword `unsafe` anywhere in the token tree, which covers submodules, impls, `macro_rules!` bodies and macro arguments, and code behind any `cfg` (cfg is not evaluated: conservative), and inside an attribute (also nested in `cfg_attr`) the names `no_mangle`, `export_name` and `link_section`. `r#unsafe`, comments, doc comments and strings are not the keyword. A file that does not lex, is a symlink or is unreadable makes the package `unknown`, and `unknown` counts as unsafe.

Why not a probe build with `-F unsafe_code`: cargo passes `--cap-lints allow` to registry dependencies, so the forbid cannot fail them; the toolchain's own path crates (`oxiscript-rc`, `oxiscript-rtbridge`, `oxi-bindgen`) use `unsafe`; a failed build stops at the first bad crate and gives no per-crate answer; and it costs a compile on every `oxi check`. The token walk is offline, deterministic, and fast.

**What it does not cover** (printed as part of the method): code a proc-macro generates (the proc-macro crate's own source is scanned, its output is not expanded) and code a build script generates into `OUT_DIR`.

**Which packages.** `cargo metadata --filter-platform wasm32-unknown-unknown`, the root package and everything reachable through normal dependencies; build-dependencies and dev-dependencies do not link, and the walk does not descend into a proc-macro. Registry packages are cached by name, version and lock checksum under the private build cache (`audit-v1`).

**Bundled crates.** They run no cargo at `oxi check` time, so their rows are generated: `cargo run -p oxiscript-cli --example sync_rust_bridge_lock` writes `rust-bridge.lock` and then `rust-bridge-audit.json` (per bundled crate the packages that link, the build scripts and proc-macros that run natively, and the verdict per package with its checksum). The notice lines for the bundled crates are built from that table (BA-8N3-09); the unit test `audit_table_matches_rust_bridge_lock` checks it against `rust-bridge.lock`, and `known_facts_of_the_graph_are_in_the_generated_lines` pins `url` (icu4x build scripts and proc-macros), `glam` (libm) and `regex` (memchr).

## The 8.Capsule hook

A local crate whose graph contains `unsafe` (or `unknown`) in a package that is not *vetted* is "capsule by default". A package is vetted when it is a registry package with the same name, version and checksum as one in the bundled table. Until capsules exist, linking such a crate needs an explicit choice:

* `[rust] allow_unsafe_link = ["./crates/x"]` in `oxi.toml` (each entry must be a local crate and also in `crates`; a mistake is a manifest error), or
* the operator flag `oxi --allow-unsafe-link ./crates/x` (global; the only way for a single file, because `@rust(...)` in a source never grants it).

Without it: `OXS-E0436` on `check`, `run`, `build` and `test`. With it: `OXS-W0433`. The bundled crates are default-allowed (vetted), so existing programs keep building; their `unsafe` is named in the notice and in `rust.audit`. Inline blocks are `#![forbid(unsafe_code)]` already.

## The export whitelist (BA-8N3-07)

After the build, the export section of the compiled runtime is compared with the expected set: the runtime's ABI exports, the scheduler and float helpers the code generator imports, `oxb_*` of the opted-in bundled crates and `oxb_take_*`, exactly the `oxb_u_*` of this build, and the linker's `memory`, `__heap_base`, `__data_end`, `__indirect_function_table`. Anything else is `OXS-E0437`. In addition, `#[no_mangle]` / `#[export_name]` are refused anywhere in a local crate's own sources (submodule, impl, static, macro body, `#[unsafe(no_mangle)]`), at the line, before cargo runs.

## Tests

`oxiscript-cli`: unit tests in `rust_audit.rs` (the walk), `rustnotice.rs` (table), `rust_bridge.rs` (whitelist); integration tests in `tests/rust_unsafe_audit.rs` (unsafe in a submodule, a macro, behind `cfg`, in a dependency; `#[no_mangle]` in an impl; comments and strings; flag and manifest; the whitelist on a real build).

Naming (owner decision D-63): an isolate and a capsule are one sandbox; "capsule (isolate) by default" is the policy this hook names. The runtime export whitelist also lists `oxi_ensure_panic_hook` (found by the all-crates build test).
