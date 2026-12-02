# 8.Fuzz: coverage-guided fuzzing

## Purpose

The fuzz-like tests of the repository (`bad_actor_*_fuzz`, `structured_roundtrip`, ...) are property tests with
fixed or date-derived seeds: they generate inputs from a grammar and never look at which code an input reached.
This stage adds real coverage-guided fuzzing: cargo-fuzz (libFuzzer) with AddressSanitizer. The fuzzer keeps the
inputs that reach new code and mutates them, so it finds inputs nobody wrote a generator for. A crash, a panic
(debug assertions and overflow checks are on in cargo-fuzz builds, so an arithmetic overflow is a finding), a
timeout (more than 1 s for one input) or an out-of-memory (more than 2 GiB) is a finding.

The project is `fuzz/`. It has its own empty `[workspace]`, so it is not a member of the root workspace: normal
builds, tests and clippy never see it, and the nightly toolchain is needed only for fuzzing.

## Targets

| Target | What it runs | Property |
|---|---|---|
| `oxs_parse` | `oxiscript-syntax` lexer, parser, formatter | never panics; `format(format(x)) == format(x)` for sources without comments and imports (both are tracked known-red 8.P areas, like the gate oracle with `BA_NOCOMMENTS=1 BA_NOIMPORT=1`); AST equality `parse(format(x))` against `parse(x)` is NOT checked (the AST carries spans, no span-free comparison exists yet; later work) |
| `oxs_check` | `oxiscript-check` `check_source` with the built-in host interfaces | never panics, also on trees with syntax errors |
| `oxs_manifest` | `oxiscript-cli/src/manifest.rs` (`parse_manifest`, `[limits]`) | `Ok` or `Err`, never a panic |
| `ui_wire` | `oxiterm-renderer` `render::wire::decode` (display-list wire format) | never panics; a decoded list re-encodes and decodes again |
| `riv_validate` | `oxiterm_proto::riv::validate` | never panics |
| `thtml_parse` | `THTMLParser::parse` and `parse_with_mode` (markup, `<style>`, `<script>`) | never panics or hangs |

`oxi.toml` parsing lives in its own file `manifest.rs` (the CLI is a bin-only crate); the fuzz target includes that
file by path. It must stay free of `crate::` references other than itself.

Per-input limits (passed by the workflow and by the commands below): `-max_len` 4-64 KiB per target,
`-timeout=1`, `-rss_limit_mb=2048`.

Seeds: `fuzz/seed.sh <dir>` copies tracked `*.oxs`, `oxi.toml`, `*.thtml` and `*.riv` files (plain `cp`) into one
directory per target, plus two empty display lists for `ui_wire`. Dictionaries: `fuzz/dict/oxiscript.dict`
(from `oxiscript-syntax/src/keywords.rs`), `thtml.dict`, `riv.dict`.

## Run locally

Needs a nightly toolchain and cargo-fuzz (`rustup toolchain install nightly --profile minimal`,
`cargo install cargo-fuzz --locked`). Put the build output outside the repository (an ASan build is large) and
switch core dumps off first: a crashing fuzzer can dump gigabytes.

```
ulimit -c 0
export CARGO_BUILD_JOBS=2 CARGO_TARGET_DIR=<scratch>/cargo-fuzz/target
fuzz/seed.sh <scratch>/cargo-fuzz/seeds
mkdir -p <scratch>/cargo-fuzz/corpus/oxs_parse
cd fuzz
cargo +nightly fuzz run oxs_parse <scratch>/cargo-fuzz/corpus/oxs_parse <scratch>/cargo-fuzz/seeds/oxs_parse -- \
  -max_total_time=60 -max_len=16384 -timeout=1 -rss_limit_mb=2048 -dict=$PWD/dict/oxiscript.dict
```

The first directory is the writable corpus, the second one is read only. The root `rust-toolchain.toml` pins
stable, so always write `cargo +nightly fuzz`.

## CI

`.github/workflows/fuzz-coverage.yml`: every night at 04:30 UTC, and from the Actions tab (`max_total_time`
input, default 1200 s). One job per target; the corpus is cached per target (`fuzz-cov-<target>-<run id>`,
restored from the newest key of the target, so each night continues from the last one). On a finding the job
fails and uploads the artifact `fuzz-crash-<target>` (crash input, log). The workflow is separate from
`oxiscript-fuzz.yml`, which runs the seeded property campaigns.

## Reproduce a CI crash

1. Download the artifact `fuzz-crash-<target>`; it holds `fuzz/artifacts/<target>/crash-<hash>` (or `timeout-`,
   `oom-`) and the log with the stack.
2. Put the file at `fuzz/artifacts/<target>/` and run
   `cd fuzz && cargo +nightly fuzz run <target> artifacts/<target>/crash-<hash>` (with `ulimit -c 0`).
   Debug stack: `cargo +nightly fuzz fmt <target> artifacts/<target>/crash-<hash>`.
3. Minimise: `cargo +nightly fuzz tmin <target> artifacts/<target>/crash-<hash>`.
4. Add the minimised input as a regular regression test in the owning crate (it must fail before the fix; for a
   stack overflow run the input in a thread with a bounded stack so the test fails instead of aborting the
   test binary), fix it or record it in `findings.md`.

Findings are in [findings.md](findings.md).
