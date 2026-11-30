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
* No generated bindings (`oxi-bindgen`), no callbacks into OxiScript, no per-build crate notice printed by the tool (the table below is the notice text), no handles (a regex is compiled per call; a cached `Regex` needs handles).

| crate | version | `unsafe` | dropped guarantees (grammar.md 2.7) |
|---|---|---|---|
| miniz_oxide | 0.9 | none (`#![forbid(unsafe_code)]`) | effects/laws analysis; failure is a trap (panic = abort) |
| regex (with regex-automata, regex-syntax, aho-corasick, memchr) | 1.13 | not forbidden; regex-automata and memchr use it | memory safety is the crate's; ReDoS bounded by linear matching plus fuel (R3-218) |
| serde_json (with itoa, zmij) | 1 | not forbidden | memory safety is the crate's; JSON has no NaN, so no float-bit concern |

## Fuel

A regex compile with Unicode classes (`\w`) costs tens of millions of guest instructions on wasmi: the default 10M budget of `oxi run` is enough for `^a+$` but not for `(\w+)@(\w+)`; raise `--fuel`. A cheaper path (compiled-regex handle, ASCII-only mode) is on the slice 2 list.

## Where the pieces are

* `oxiscript/rustlib/*.oxs`: the shims.
* `oxiscript-check/src/std_lib.rs`: resolution, `rust:oxb_*` intrinsic names, `array_new_u8`.
* `oxiscript-lower/src/{call,ctx}.rs`: `rt_import` (the `oxi:rt` import).
* `oxiscript-ir`: the verifier and `verify_imports` accept `oxi:rt` imports.
* `oxiscript-wasm`: `rust-bridge` feature, `RtSel`, `build.rs` builds the blob.
* Tests: `oxiscript-lower/tests/rust_bridge.rs` (end to end), `oxiscript-check/tests/rust_modules.rs`, `oxiscript-rtbridge/tests`.

The `rust-bridge` feature is on in `oxiscript-cli` and the lower tests, off in the browser playground (a `rust:` import there is a clear `OXS-E0604`, "this build cannot link Rust crates").
