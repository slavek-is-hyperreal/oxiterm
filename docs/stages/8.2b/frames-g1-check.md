# 8.2b G1: `oxi check` reports the frame cap

Decision (D-63: predictable for LLMs and programmers): check and build must agree on `OXS-E0434`.

## What
- `oxiscript-lower`: `compile_program` is now `check_program` + `compile_checked(&mut Checked, src, interfaces, opts)`. `Lowered.origins` maps every IR function to the user function it comes from (`FnOrigin`: name, declaration span, `generated`). Closures and deferred blocks record their parent in `Lw::sym_origin`; `X__poll` / `X__cancel` resolve to `X`; the generated `main` to the user `main`.
- A wasm refusal that names a function gets that function's span; generated code is named by what it is: "a closure in `f` needs a frame of N values ...". The message names the source function, not the internal symbol.
- `oxi check` (`check.rs`): after the front end, only if there is no error (including needs and limits), the file has an entry, and no local/inline Rust crate: `project::frame_refusals` compiles with the options of `oxi build` (same target, `[limits]`) and keeps only `OXS-E0434`. The LSP/VS Code extension runs `oxi check --json --stdin`, so it gets this for free.
- `--no-codegen-checks` turns it off.

## Known divergences
- Programs with local or inline Rust crates: frame check skipped (build compiles the crate first).
- Other build-only refusals (`OXS-E0701`, `OXS-E0702`, `OXS-E0431` from `[limits]`+attribute is already in check) are not reported by check.
- Library files checked as entries (no `main`, no `@host` export) are not compiled.

## Cost
Release build, `taskset -c 3`, mean of 10 runs, with codegen / with `--no-codegen-checks`:

| program | default | `--no-codegen-checks` |
|---|---|---|
| examples/oxs-counter-server.oxs | 127 ms | 66 ms |
| examples/canvas-ball.oxs | 19 ms | 8 ms |
| examples/oxs-counter.oxs | 24 ms | 7 ms |
| a library module without `main` (std/json.oxs) | 56 ms | 52 ms |

Codegen costs a fixed 10 to 60 ms (it merges the linked runtime each time), roughly 2x on small programs. The flag stays available for editors.
