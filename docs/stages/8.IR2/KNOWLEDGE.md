# 8.IR2 OxiIR v2: where everything about OxiScript is

Map for the authors and reviewers of the OxiIR v2 specification. Paths are relative to the repository root. Read the starred items in full; the rest when the topic comes up.

## Goals and decisions
* **`docs/roadmap/oxiscript.md`**: principles P-1..P-n (section 1), every decision D-1..D-65 (section 2), every stage with scope and gate. Must read: P-7 (own typed SSA IR, Core Wasm first backend), D-1 (RC), D-10 (Wasm the only distribution format), D-16 (bug shapes over OxiIR), D-19, D-48 (one budget unit on every target), D-49, D-50, D-54, D-55, D-60, D-62, D-63, D-64, **D-65 (this stage)**, stages 8.Perf, 8.2b, 8.3a/b/d, 8.4, 8.Capsule, 8.S4c, 8.5, **8.Direct**, **8.IR2**, 8.Self.
* `docs/roadmap/public/oxiscript.md`: plain-language goals.
* `docs/research/oxiscript-language.md`, `oxiscript-optimization-survey.md`, `oxiscript-memory-performance.md` (+ `-verification.md`), `oxiscript-simd-gpu-design.md` (+ verification), `oxiscript-executor-model-spec.md`, `concurrency-exchange-blocks.md`, `oxiscript-async-spec.md`, `oxiscript-text-json-perf.md`, `gpu-offload-cost-model.md`, `oxiscript-known-attacks.md`, `oxiscript-laws.md`, `security-ai-tools.md`, `oxiscript-sync-callbacks.md`.

## The language
* **`docs/oxiscript/grammar.md`** (section 6 = differences from TypeScript), `differences-from-ts.md`, `llms.txt`, `AGENTS.md` (root).
* `docs/oxiscript/std.md`, sources in `oxiscript/std/`.
* **`docs/oxiscript/abi.md`**, `contracts.md`, `VERSIONING.md`; IDL in `oxiscript/oxiscript-abi/idl/`; reason codes `oxiscript/oxiscript-abi/registry/codes.txt`.

## The IR today (v1)
* **`docs/oxiscript/ir.md`**: spec and text form `oxiir 1`.
* **`oxiscript/oxiscript-ir/src/`**: `types.rs` (ops, types, terminators incl. the `Terminator::Await` slot), `verify.rs`, `opt.rs`, `parse.rs`/`print.rs` (text form), `build.rs`, `rt.rs`, `async_rt.rs`, `host.rs`, `type_graph.rs`.
* Lowering typed AST to OxiIR: `oxiscript/oxiscript-lower/src/` (notably `async_fn.rs`, `async_expr.rs` for the async state machines). Stage docs `docs/stages/8.L/`.
* Codegen OxiIR to Wasm: `oxiscript/oxiscript-wasm/src/` (`cost.rs` = fuel cost table v2, `meter.rs` = fuel instrumentation, **`localalloc.rs`** = F1 local reuse on Wasm bytes, `frame.rs` = frame cap). Stage docs `docs/stages/8.G/`, **`docs/stages/8.2b/frames-f1.md`**, `stack-t9.md`, `cost-t7.md`.
* RC optimisation: `oxiscript/oxiscript-rc/`, `docs/stages/8.Perf/` (perf2a..perf2d: RC elision, allocation fast path, hoisting).
* Runtime (wasmi host, limits, scheduler, isolates): `oxiscript/oxiscript-runtime/src/`; stage docs `docs/stages/8.Sec/`, `8.Lim/`.
* Native path (Wasm to C via w2c2 to gcc, fuel on/off): `oxiscript/oxiscript-native*`, `docs/stages/8.2b/implementation-slice*.md`.
* Fuel units and calibration: **`docs/stages/8.2b/fuel-calibration.md`** (section 5b: cost table v3 with region-entry charging).

## Async, isolates, capsules
* **`docs/stages/8.4a/async-spec.md`** (AS-n rules, owner summary `owner-summary-pl.md`).
* `docs/stages/8.4/implementation-a1..a4.md`, **`implementation-f2.md`** (await trampoline, block defer), `isolate-failure-f3.md`, `isolates-part1.md`, `parallel-executor.md`.
* `docs/stages/8.Capsule/slice1.md`, `oxiscript/oxiscript-capsule/`.

## Performance evidence
* `docs/stages/8.Perf/` results, `local-nights/` (night measurements on one machine), `oxiscript/oxiscript-perf/` (OxiPerf: AWFY corpus, Node rows).

## Safety evidence (what went wrong before)
* Every `docs/stages/*/bad-actor*.md` (findings and fixes); `docs/stages/8.Fuzz/findings.md`; `docs/stages/8.Sec/`.
