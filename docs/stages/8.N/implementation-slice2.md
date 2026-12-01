# 8.N slice 2: the conscious opt-in (design and cut)

Source: owner 2026-12-01 ("Conscious opt-in", "Own Rust code" in the 8.N roadmap section), BAD ACTOR finding R2-02 (`bad-actor-slice1-r2.md`).

## Done

**One rule, three layers.** Whether a program may link `rust:` crates is a property of how it is *invoked*, never of how the binary was built and never of what the untrusted source says.

1. **Checker** (`oxiscript-check`): `CheckOptions::rust: RustPolicy { crates, honour_main_attribute, deny_reason }`. Default: nothing allowed. A `rust:<bundled crate>` or `rust:./...` import that the policy does not name is `OXS-E0412` (text names the crate, the trust model and the three ways to opt in). The check runs at import resolution, so imports of every module are covered. `@rust("a", "b")` on `main` of the entry module counts only when `honour_main_attribute` is set; `deny_reason` (operator forbid) beats everything. Shape errors of `@rust` are `OXS-E0123`. `rust:` names that are not bundled stay `OXS-E0302` (unknown module). `rust_crates_allowed(src, policy)` gives the exact allowed set.
2. **Code generator** (`oxiscript-wasm`): `CompileOptions::rust_crates`. `select_runtime` refuses an `oxb_<crate>_*` import of a crate not listed (and `oxb_take` with an empty list) with `OXS-E0412`, so IR text, which has no checker, cannot skip the opt-in. `oxiscript-lower` `Options::rust` (the brief's `allow_rust_crates`, default off) feeds layers 1 and 2.
3. **Callers**:
   * `oxi`: in a project, only `oxi.toml` `[rust] crates` (the attribute is ignored: `oxi check .` treats every file as an entry, so a library file must not opt itself in); for a single file, `@rust` on `main` too. `check --json` has `rust: {opt_in, linked}`; `check`, `run`, `build` print the trust-model notice (`oxiscript-cli/src/rustnotice.rs`).
   * Playground: refuses unless the embedding Rust program calls `configure_rust` (not a `wasm_bindgen` export, not readable from the page). `@rust` never counts there.
   * OxiUI page scripts: `<script lang="oxs" rust="regex, json">` (`ScriptTag::rust`). `PageScriptController::rust_policy_for` builds the policy from the tag only (`honour_main_attribute` false), `PageScriptEnv::forbid_rust` or `OXITERM_FORBID_RUST_CRATES` forbids it server-wide, the server logs the trust-model notice for the page, and the compile cache key includes the policy (an opted-in page cannot hand its module to a page with the same source and no opt-in).
   * `oxiterm-core` feature `rust-bridge` (forwards to `oxiscript-wasm/rust-bridge`), on in `oxiterm-server`, off for `oxiterm-web`. Without it an opted-in page gets the deterministic `OXS-E0604` "cannot link Rust crates".

## Codes (append-only)

* `OXS-E0412` Rust crate not opted in (or forbidden here), emitted by the checker and the code generator.
* `OXS-E0413` Local Rust crate refused; today only "not available here" (local crates need slice 3).

## Moved to slice 3 (and why)

* **Local crates** (`rust:./crates/<name>`). A local crate must be linked with `oxiscript-rc` (one allocator, one panic handler), so building it means building a per-program blob from a generated wrapper crate that depends on the runtime *source*; an installed `oxi` has no runtime source. `link.rs` also caches the runtime as a `&'static` per selector, so a per-program blob needs new plumbing. Landing a loader that always ends in "not built" would only add attack surface. Slice 3 decides how the runtime source is shipped (vendored crate in the `oxi` package, or an `rlib` plus the Rust toolchain check), then adds path confinement (no `..`, no symlink out, `--locked`, offline like F5/R2-01), the notice from the crate's `Cargo.lock` (build scripts, proc-macros, `unsafe`), `OXS-E0414` (build failed, not registered yet because nothing emits it), and the differential test native Rust against linked.
* **`oxi-bindgen` v0**: depends on local crates.
* Gate items not met in this slice for that reason: local crate example, differential test, path-escape tests.

## Tests

`oxiscript-check/tests/{rust_opt_in,bad_actor_8n_s2}.rs`, `oxiscript-lower/tests/rust_opt_in.rs`, `oxiscript-cli/tests/rust_opt_in.rs`, `oxiscript-playground/tests/bad_actor_8n.rs`, `oxiterm-core/tests/rust_opt_in_page.rs` (with and without `--features rust-bridge`), plus the slice 1 suites adapted to pass an explicit policy.
