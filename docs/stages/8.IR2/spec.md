# 8.IR2 OxiIR v2: specification

Status: r11, review converged, after review rounds 1-10 (2026-12-13; reviews `neon/review-r1..r10.md`, answers `response-r1..r10.md`). Stage [8.IR2](../../roadmap/oxiscript.md#s-8-ir2), owner decision D-65 (both are in the roadmap on `main`, commit bf7a30c; this branch was cut before that roadmap commit, so the anchor resolves after the merge). Author: lead research agent (Claude Opus 5.5). Implementation: Gemini slices with a Claude review and one Opus BAD ACTOR round (D-31, D-33, D-65).

This document says what OxiIR v2 is, why each part exists, how it is checked, and in which order it is built. It is written for three readers: the owner (sections 0, 1, 12), the implementers (sections 3 to 11 with the Rust sketches) and the reviewer (every claim about our code names the file it comes from; every claim about the literature names the source in section 15; worked examples are in section 14).

Conventions. **[R]** a fact read in this repository (file named). **[L]** a fact from a source in section 15 (number given, e.g. [L7]). **[P]** a proposal of this spec. **[M]** a number that does not exist yet and must be measured; nothing marked [M] is a claim. "v1" is OxiIR as specified in `docs/oxiscript/ir.md` and implemented in `oxiscript/oxiscript-ir/src/` at commit 2e688e1; "v2" is this document.

---

## 0. In short

OxiIR v1 is a typed SSA IR with block parameters, explicit `retain`/`release`, no undefined behaviour and a verifier that never panics [R `ir.md`]. It is a good base and v2 keeps all of it. The async wave showed three things v1 cannot say (D-65): where values die (local reuse runs on finished Wasm bytes, F1), where a program suspends (async is already split into frames and poll functions before the IR exists, A3/F2), and what the compiler knows that a direct native backend needs (arrays that cannot overlap, proven bounds, exact types).

v2 adds, in this order of importance:

1. **One effect model for every operation** (section 3.6). It answers "can this operation drop, write, allocate, trap, call the host or suspend?" in one table. Today the same question is answered three times, slightly differently: in the RC elision rules, in cursor inference and in the "unprotected borrow" rule of `ir.md` section 4. Bounds facts, code motion and the async split need the same answer. One table, used by the verifier and by every pass, removes a whole class of disagreement bugs (BA-P2d-01 was one).
2. **Ownership as a verified property** (section 3.7). The static owned-count model of `ir.md` section 4 (`opt::check_func`) becomes part of the verifier in an "ownership" mode, so a pass that breaks it is rejected, not run. Two operations close the holes that make async poll functions unexplainable today: `getfield.take` (move a reference out of a field) and `setfield.swap`.
3. **Liveness and slot assignment in the IR** (section 4), shared by the Wasm backend (Wasm locals), the async split (frame fields) and any later backend. It replaces `oxiscript-wasm/src/localalloc.rs` and reproduces the peephole decisions in the IR so the Wasm bytes can be compared one to one.
4. **Suspension as IR** (section 5). An `await` terminator exists only in a "pre-split" form of the IR; one IR-to-IR pass (`split_async`), run once before every backend, lowers it to exactly the frames, poll and cancel functions of today. AS-40's reason (the transform exists once, never per backend) is kept; its conclusion (no IR construct) is dropped.
5. **Facts** (section 6): refinement values (`refine`) that carry "in bounds", "not null" and integer comparisons as SSA values, in the split form only, all justified by guards the program itself executes. A fact is never trusted: the verifier re-derives it or rejects the module. A wrong fact is a verifier error, never a wrong result and never a memory error. After three review rounds `Unique` and trap anticipation were moved to 8.Perf, `Distinct`/`restrict`, `Variant`, `Target` and loop versioning to 8.Direct, each with a gate (6.8).
6. **Capability types** (section 3.2): host handles become `cap host:log@1` values instead of plain `i32`, so the verifier proves that a host call uses a handle that came from `main` for that interface.
7. **Text form `oxiir 2`** (section 9). The parser reads `oxiir 1` unchanged.

Fuel (section 7): metering stays where it is, a post-link pass over Wasm, because it must also meter the runtime support and the linked Rust crates that never pass through OxiIR, and because the D-48 unit is defined over Wasm operators. v2 records what 8.Direct will need to charge the same units without Wasm (the IR origin of every emitted byte range); the segment map itself is built in 8.Direct (7.3). **Cost table v3** (region-entry charging) is evaluated in section 7.4: the recommendation is **not to adopt it in this wave** (D-63 point 3 already says "no cost table v3"; D-65 proposes it; the conflict is the owner's to settle, question Q-IR2-1), but to build it as an OxiPerf-only meter mode so the decision can be taken on measured overhead and agreement.

The migration gate (identical results and fuel on the whole corpus against v1, D-65) is met by construction for the slices that only change the representation (they must emit the same Wasm bytes); the one slice that changes code generation (IR slot assignment) uses the F1 criterion: fuel never higher, the difference bounded by the locals removed (section 10.2). Section 11 cuts the work into seven slices with a gate each, plus one optional measurement slice.

---

## 1. Design goals as measurable requirements

Every requirement has an identifier, a measure, the test that checks it and the decision or stage it comes from. "Corpus" means every `.oxs` program the repository already runs in differential tests: the `oxiscript-lower` test programs, the `perf_8perf.rs::equivalent` set, the OxiPerf workloads (`bench/oxiperf`, AWFY set, own programs, ported libraries, calibration kernels), the std modules with their tests, and the async tests (`async_a3*.rs`, `async_f2*.rs`).

### 1.1 Performance

| Id | Requirement | Measure | Checked by | From |
|---|---|---|---|---|
| PG-1 | Representation slices change nothing that runs | final linked Wasm byte-identical to v1 for every corpus program at opt 0 and opt 1, every target | `ir2_diff` harness (10.1), slices S1, S2, S4 | D-65 gate |
| PG-2 | Slot assignment never costs fuel | per program and per call: `fuel_v1 - fuel_v2` equals the sum, over the functions entered, of the locals-entry term difference, computed exactly as each counter computes it (native meter: `locals_entry_cost(declared + 2*has_bulk)` [R `meter.rs` `has_bulk`]; wasmi: its own `ceil(locals/8)`); never negative; nothing else may differ (10.2) | `ir2_diff`, slice S3 (same form as `f1_frames.rs::assert_equivalent`) | D-65, F1, D-55 |
| PG-3 | Frames not larger than F1 | per function: Wasm frame values (`frame::frame_values`) `<=` F1's | `ir2_diff`, S3 | D-65 gate |
| PG-4 | Async code is optimised like sync code | `OptStats::funcs_skipped` on the async corpus goes from "every `#async_poll` and `__cancel` function" [R A3 item 7] (10 of 44 functions in the program of 14.1, which also keeps 53 of 54 retains) to 0; retain/release removed in poll functions reported | `opt` stats on `async_*` tests, S6 | D-65, 8.Perf |
| PG-5 | A homed value is not one count too high | a struct homed across an `await` and mutated after it is updated in place by the run-time copy-on-write test when no one else holds it (today it is always cloned, because the frame field holds an extra count [R A3 item 2/4]); count of `clone` executed in the async corpus [M] | dynamic counter in debug runtime, S6 | 8.Perf |
| PG-6 | Async frames shrink | bytes per frame (sum of field sizes) `<=` A3/F2 frames for every async function; mean reduction reported [M] | `ir2_diff` frame report, S6 | D-65 |
| PG-7 | Await code size shrinks or stays | Wasm bytes per `await` site (2.4 KB today [R A3 item 5]) `<=` today [M] | size report, S6 | D-61 note on size |
| PG-8 | Compile time stays linear | v2 pipeline (lower + verify + passes + codegen) `<= 1.15x` v1 wall time on the corpus and on the generated large-function suite (12 000 statements, 3000 cases, 300 awaits); every new analysis states its bound: linear or `O(n log n)` in instructions, or `O(n x L)` where `L` is the live set, itself bounded by the frame cap `MAX_FRAME_VALUES` = 2048 (`OXS-E0434`); the existing caps that fixed BA-P2c-01 stay (`SCC_REFRESH_MAX` = 64, `MAX_GRAPH_NODES` = 8192, `MAX_SUMMARY_WORDS` = 2^21 [R `opt.rs`, `type_graph.rs`]); no fixpoint without a stated bound | OxiPerf compile rows on one machine, interpreter included (D-65 gate), **in the gate of every slice S1-S7** [M] | P-10, BA-P2c-01, BA-P2d-03 |
| PG-9 | 8.Direct gets the facts | for the AWFY loops and `matmul`: count of `array.get`/`array.set`/`str.byte` whose bounds check is removed by a verified fact [M] (loop versioning and `restrict` belong to 8.Direct, 6.8); the 8.Direct gate (measured win over w2c2) stays with 8.Direct | fact report, S7 | 8.Direct, D-65 |

### 1.2 Safety

| Id | Requirement | Measure | Checked by | From |
|---|---|---|---|---|
| SG-1 | No undefined behaviour, also with facts | every operation has a defined result or traps (as v1); a fact never removes a check unless the verifier re-derives it or a dominating run-time guard establishes it; there is no "trusted fact" in untrusted code | verifier rules F-1..F-9 (section 8; F-3, F-5 and F-8 were removed with the features moved out in rounds 2-3, the numbers are not reused), mutation tests that corrupt facts must be rejected | P-9, 8.Direct security |
| SG-2 | The verifier is total and fast | never panics on any input; linear-ish time (30 000 blocks in milliseconds as today [R `ir.md` 5]) | coverage-guided fuzz target `oxir_verify` (new), generated large functions | `ir.md` 5, 8.Fuzz |
| SG-3 | Ownership is verified, not assumed | every function that a pass changed passes the ownership verifier after the pass (in debug builds and tests every function, always); poll and cancel functions included | `verify_with(Ownership)` in every pass test; the opt-0/opt-1 differential | BA-P2d-01/02, 8.Perf |
| SG-4 | One clobber model | the elision rules, cursor checks, unprotected-borrow rule, bounds facts, code motion and the async split query the same `Effects` table (section 3.6); no pass keeps a private list of "operations that can drop" | code review rule + a test that every `Op` variant has an `effects()` entry | BA-P2d-01 |
| SG-5 | Capability flow is static and checked | the host stays the security boundary: it validates every handle on every call, and its table holds only the capabilities this instance was given, each checked against the interface of the import called [R `oxiscript-runtime/src/host.rs` capability check]. In addition the IR proves that the first argument of every host import call is a `cap` value of that import's interface, and that every `cap` value is either derived from an entry-point parameter of that interface by copies or is `cap.none` (handle 0); no arithmetic and no other interface creates a `cap`. **Premise fixed in S1** (review R4-01): today `HandleTable::encode` XORs the handle with a 31-bit mask and can, for some seeds, produce 0, which `decode` accepts [R `handle.rs`]; S1 changes the runtime so that 0 is never issued (generation bump in `insert`, full mask kept) and always rejected, and `abi.md` 5 reserves it. Every program v1 accepts is accepted | verifier rules C-1..C-4; the handle-table test of S1 | P-6, D-63 (2), D-64 (2) |
| SG-6 | Suspension is checked | after `split_async` no `await` remains; before it, no borrowed value is live across an `await`; every value live across an `await` is homed exactly once; the cancel path releases what the poll path owns | verifier rules A-1..A-10 and V-ASYNC-1, ownership verifier on the split output | AS-14, AS-54, A3 item 7 |
| SG-7 | Slot assignment is validated per program | an independent checker (symbolic, Cranelift regalloc2 style [L10]) proves that every read of a slot sees the value the IR says, for every compiled function in tests and fuzzing | `slotcheck` (section 4.6) | F1, [L10] |
| SG-8 | The text form is stable | `parse(print(m)) == m` for v2; `parse(oxiir 1 text)` gives the same module as v1's parser, upgraded | round-trip tests over every golden and every generated module | `ir.md` |
| SG-9 | Migration is differential | v1 and v2 pipelines give identical results, trap kinds, log lines, leak counts and fuel (PG-1/PG-2 form) on the corpus and on at least 5000 generated programs | `ir2_diff`, generators of section 10.3 | D-65, D-7 |

---

## 2. Where v2 sits in the pipeline

v1 today [R `oxiscript-lower`, `oxiscript-wasm/src/lib.rs`, `body.rs`]:

```text
checked AST
  -> lower (oxiscript-lower; async: lower "as if await did not suspend" with @__park markers,
            then async_split.rs makes frames, poll, cancel)            [front end]
  -> OxiIR v1 (verified)
  -> opt::optimize (RC elision, cursors, array literals)               [only functions check_func explains]
  -> oxiscript-wasm: per function: structuring (cfg.rs, Beyond Relooper) -> one Wasm local per value
       -> peephole.rs (bytes) -> localalloc.rs (bytes, F1)
  -> link (runtime support, Rust crates) -> meter.rs (bytes, D-48, native fuel only) -> frame check (E0434)
```

v2:

```text
checked AST
  -> lower (unchanged except: async bodies are emitted with `await` terminators instead of @__park markers)
  -> OxiIR v2, pre-split form (verified: core + ownership + async rules)
  -> opt (RC elision, cursors, ... now also on async bodies; no facts: they exist only after the split, 6.0)
  -> split_async (IR -> IR; frame slots from liveness)                [section 5]
  -> OxiIR v2, split form (verified: no `await` remains)
  -> opt (post-split: the same RC passes, and the fact producers, section 6)
  -> backend-independent analyses: liveness, placement, slot assignment   [section 4]
  -> oxiscript-wasm: structuring -> emits with the slot map (no byte peephole, no localalloc)
  -> link -> meter.rs (unchanged) -> frame check
  -> (8.Direct, later) C emitter from the same split-form IR, slot map optional, facts used, segment map built there from the IR origins (7.3)
```

Rule: **every backend consumes the split form only.** The pre-split form exists for optimisation, for bug shapes (8.S4c) and for the verifier. This keeps AS-40's one-transform property [R `async-spec.md` AS-40].

---

## 3. The core

### 3.1 What stays exactly as in v1

All of `ir.md` sections 1-6 stays normative unless a subsection below changes it: monomorphised; block parameters instead of phis; explicit `retain`/`release`; every operation defined or trapping with a `TrapKind`; `#[non_exhaustive]` `Ty`/`Op`/`Terminator`; canonical value numbering; source locations; attributes preserved by passes; NaN bits unobservable; no fused multiply-add; evaluation order = textual order of instructions; deterministic compiler output.

Why block parameters and a CFG, not phis or a sea of nodes. Block parameters are the same SSA information as phis, written as function parameters of the block (Appel [L1]; the CPS/SSA correspondence of Kelsey [L2]); Cranelift's CLIF [L8] and MLIR [L5] use them, and they make "a branch passes values" and "a block is a small function" literally true, which our ownership rules rely on (an owned block parameter consumes its argument). A sea of nodes (Click and Paleczny [L3]; the Graal IR [L4] keeps a graph IR) lets pure nodes float, but V8 left it for a CFG IR (Turboshaft) in 2025 because most JavaScript operations sit on the effect or control chain anyway, the separate effect chain caused bugs, and the CFG halved compile time and cut cache misses about 3x [L6]. Our language is effect-heavy in the same way (every RC operation, store and call is ordered), so v2 stays a CFG. Where floating pure values pay off (GVN, rematerialisation, loop-invariant motion), Cranelift's aegraph shows the right compromise: a CFG "skeleton" of effectful instructions with pure values floating only inside the optimiser, elaborated back into the CFG [L9]; v2's effect model (3.6) is what makes such a pass possible later (8.Lab card), without changing the stored form.

### 3.2 Types

v2 adds two type forms. Everything else is v1.

```rust
#[non_exhaustive]
pub enum Ty {
    // ... all v1 variants unchanged ...
    /// A capability handle of one host interface, e.g. `cap host:log@1`. Lowered to i32 at the Wasm boundary.
    /// Not managed, never reference counted, no nullable form. The value 0 is `cap.none`, the invalid handle (the host
    /// never issues 0 and rejects it, after the runtime fix of S1, R4-01), used where v1 zero-fills or puts a placeholder.
    /// No arithmetic, no comparison except `eq`/`ne` with another `cap` of the same interface.
    Cap(String),
    /// Refinement: a value of type `T` that carries facts (section 6). Only the type of a `refine` result or of a block
    /// parameter (whose facts F-1 and J1b justify); every other value has an unrefined type (V-TYPE-2, R10-01).
    /// A subtype of `T` (usable wherever `T` is), erased by every backend. Printed `T!{facts}`.
    Refined(Box<Ty>, FactSet),
}
```

* **`cap I`** (SG-5). In v1 a host handle is an `i32` parameter of `main` [R `tests/programs/host.oxir`], so nothing in the IR stops a program from passing `%log + 1` or the `state` handle to a `log` import; the host checks the handle at run time (and stays the security boundary: handles are generational and opaque, the table holds only this instance's own capabilities, and a call with a wrong handle is denied or traps [R `abi.md` 5, `handle.rs`, `host.rs`]). The IR type adds static flow, earlier rejection of compiler bugs and visibility for bug shapes; it does not replace the host check. In v2 the lowering types the parameters of `main` (and of `@host` exports that receive handles, and of isolate and capsule entry points) as `cap host:x@N`, and every host import's first parameter is `cap` of its own module (`host::import_sig` already knows the interface [R `host.rs`]). The verifier then proves C-1..C-4 (section 8): a `cap` value comes only from a parameter, a block parameter, a call result, a field, global or array element of `cap` type, a closure capture, `select` of caps, or `cap.none`, and flows only by copies. **Accepting every v1 program** (review R3-04) is the design rule: wherever the v1 lowering zero-fills storage or puts a placeholder for a host value (`let l: Log;` without initialiser, an async frame's `res`, a `Task<Log>` result cell, a `TryScope<Log>` error cell, frame homes, loop-header placeholders [R `stmt.rs` placeholder, `async_fn.rs`, `async_types.rs`, `async_split.rs`]), v2 has the same value, typed `cap I`: zero-filled `cap` storage reads as `cap.none`, and a placeholder is `cap.none`. A `cap.none` that reaches a host call is denied by the host exactly as v1's 0 is. **Runtime fix in S1 (R4-01).** `cap.none` = 0 rests on "0 is never a valid handle", which `handle.rs` documents but does not guarantee: `encode` returns `(gen << 16 | (index + 1)) ^ mask` with a 31-bit `mask` derived from the seed, so for the seeds where `mask` equals the pre-XOR value of a live slot the issued handle is 0, and `decode(0)` accepts it [R `oxiscript-runtime/src/handle.rs` `encode`/`decode`]. S1 therefore includes, as a required runtime change (lead decision 2026-12-13: keep the opacity of the full 31-bit mask): `decode` rejects `h == 0` before the XOR; **`insert`** (not the pure `encode`, which `iter` also uses) checks `encode(index, generation)` for the slot it is about to issue and, if it is 0, bumps that slot's generation once more (`(g + 1) & GEN_MASK`, which then cannot encode to 0 because the mask is fixed) before storing the value, so `get`, `get_mut`, `remove` and `iter` all see the bumped generation; `abi.md` 5 states that handle 0 is reserved and never valid. Tests (deterministic, not a seed loop, which would hit the case with probability about 2^-31): a `#[cfg(test)]` constructor that sets the mask directly, used to force `mask == (gen << 16) | (index + 1)` both for a fresh `insert` of slot 0 and for a slot reused after `remove`; each asserts the issued handle is not 0, `get(h)` finds the value, `get(0)` is `None`, `iter()` yields `h`, `remove(h)` returns the value; plus an opacity test that the low 16 bits of issued handles are masked (not equal to `index + 1` for a mask with non-zero low bits). Scope, stated precisely: this is about the IR's static premise, **not a new sandbox escape**: in v1 a guest can already pass any `i32` as a handle, and the table only contains capabilities this instance was given, each checked against the interface being called, so a guessed or zero handle can at worst name a capability the program already holds. Only capability interfaces (`DefKind::Host`: `Log`, `Fs`, `Net`, ...) become `cap`; interface sub-handles (`DefKind::Handle`: `Slot`, `Dir`, `Conn`, operation ids) stay `i32` exactly as in v1 [R `oxiscript-lower/src/types.rs`, `host.rs`] (R3-11). **`is_scalar()` audit (R4-03).** `Ty::Cap` is not a scalar (it must not be a constant, a raw-memory value or an untyped import integer), so v2 adds `Ty::is_flat()` = scalar or `cap` (a flat, unmanaged, one-word value) and S1 changes every current `is_scalar()` site to the intended predicate: `oxiscript-lower` `expr.rs` narrowing of `Log | null` and `derive.rs` `emit_unopt` (unbox `Nb_*`: `is_flat`), `driver.rs` `abi_exportable` parameters and result (a `@host` export may take a `Log`: `is_flat`), `driver.rs` constructor dummies (`is_flat`, dummy `cap.none`); `oxiscript-ir` `opt.rs` array-literal rewrite (`is_flat`, so `[log1, log2]` is rewritten as `[i32]` literals are today, keeping PG-1) **and its helper `elem_bytes`, which must return 4 for `Ty::Cap`** (the rewrite is skipped silently when it returns `None`; R9-01), with a test that a `Log[]` literal at opt 1 compiles to the same Wasm as v1; `verify.rs` global constant initialisers, constants, `load`/`store` (stay `is_scalar`: no cap constants, no raw-memory caps), import parameter kinds (`is_flat`, V-OP-HOST), `select` (V-OP-SELECT). The S1 brief carries this list; a grep for `is_scalar()` in the review must find no unlisted site. Source programs may return capabilities from helpers and build arrays of them (`Log[]`): host types are ordinary first-class types in the checker [R `oxiscript-check/src/typeexpr.rs`], lowered to `i32` today [R `oxiscript-lower/src/types.rs` `DefKind::Host`]; v2 lowers them to `cap`. The Wasm and C backends erase it to `i32`; the ABI does not change. Capability flow becomes visible to bug shapes: "which functions can reach `host:fs`" is a reachability query over `cap host:fs@1` values (8.S4c). Isolate channel ends (`host:tx@1`, `host:rx@1`) are caps like any other; their move semantics (the parent's end answers Denied after `start_begin` [R `isolates-part1.md`]) stay a host rule in v2; an affine `cap` (consumed by an `own` import parameter, unusable afterwards) is open question Q-IR2-6.
* **`T!{facts}`** (section 6). A refined value is the same bits as `T`. Backends may use its facts; the verifier checks that every refined value is justified.
* **Nothing else.** No first-class aggregates, no tuples, no generic types: scalar replacement of small structs (8.Perf item 5) stays a pass over v2, not a type change. Vector types (`Ty::Vec`) and device buffers stay the planned slots of `contracts.md` 3.

### 3.3 Values and SSA

* Every value is defined once; its definition dominates every use (unreachable blocks excluded); canonical numbering is kept (the verifier still rejects anything else, and every pass that edits definitions calls `build::renumber`).
* **Strict SSA is a requirement, not a convenience:** the liveness algorithm of section 4 needs it (Brandner et al. [L13]), and the verifier already enforces dominance.
* **Reducible control flow.** v1 lets the verifier accept an irreducible CFG and lets the Wasm backend reject it with `OXS-E0600` [R `cfg.rs`, A3 item 5]. v2 makes reducibility a verifier rule (V-CFG-3) for the split form, because liveness (section 4.2), structuring and loop facts rely on it; the lowering already produces only reducible CFGs (A3 inserts `hpre` blocks to keep resumes reducible [R A3 2.5]). A producer that cannot keep reducibility is a compiler bug, reported with the old code `OXS-E0600` (meaning unchanged).

### 3.4 Control flow and terminators

v1 terminators stay: `br`, `br_if`, `switch` (mandatory `default`), `ret`, `trap`. v2 adds two, legal only in the pre-split form:

```rust
#[non_exhaustive]
pub enum Terminator {
    Br(Target), BrIf { cond: ValueId, then: Target, els: Target },
    Switch { value: ValueId, cases: Vec<(i64, Target)>, default: Target },
    Ret(Vec<ValueId>), Trap(TrapKind),
    /// Pre-split form only (section 5.2). Park the task; when woken continue at `resume`, when cancelled while
    /// parked here continue at `cancel`. `on` lists the handles waited on.
    Await { site: u32, on: Vec<ValueId>, resume: Target, cancel: Target },
    /// Pre-split form only: end of a cancellation path.
    Cancelled,
}
```

Both are defined in section 5.2. There is no `unreachable` terminator separate from `trap unreachable`, no `unwind` edge (no exceptions, D-24), no `invoke`.

### 3.5 Instructions: what changes

v2 keeps every v1 instruction with its v1 semantics (`ir.md` section 3 table). It adds:

| Instruction | Operands -> result | Semantics | Why |
|---|---|---|---|
| `getfield.take T.f o` | `ref T -> field type` (nullable managed field of a struct or closure env; never a union variant field) | Moves the field's reference out: result **owned** (count 1), field set to null. Only nullable fields (V-OP-TAKE): a non-null field would be left null for other holders of `o`. Cannot trap (no variant, so no tag test). | async homing without the extra count (PG-5); Swift's `load [take]` [L7]; Lean's `reset` idea [L11] for the reuse pass |
| `setfield.swap T.f o, v` | `-> old` (managed field of a struct or closure env; never a union variant field) | Stores `v` (consumed), returns the old value **owned** (no release). Cannot trap. | moves between piles (Towers) without retain/release pairs; homing updates |
| `refine x {facts}` | `T -> T!{facts}` | No run-time effect. Introduces facts justified by its position (a guard edge), by a constant, or by premises carried in the types of `x` and of the facts' operands (section 6.2); there is no separate premise list. | facts as values (e-SSA, ABCD [L18]) |
| `assert.fact x {facts}` | `T!{facts} -> ()` | Debug builds only (`#check_facts` module attribute): checks the facts at run time, traps `assert` on failure. Removed by every backend in release builds. | differential fuzzing of the fact machinery |
| `async.new @f(args)` | `-> ref OxPend_R` | Pre-split form only (5.2): starts the async function `@f` (`#async(R)`) with these arguments and returns its `Pending<R>`. `split_async` replaces it by today's starter code (frame allocation, argument stores, the three closures). | R1-08: callers of an async function need a typed result before the frame exists |
| `cap.none` | `-> cap I` | Handle 0 of interface `I`, the invalid handle (no run-time effect beyond the constant; erased to `i32.const 0`). The only way to write a `cap` without a source; used for placeholders and dummies where v1 used 0. A `cap.none` that reaches a host call is denied or traps exactly as v1's 0 (after S1's runtime fix, never accepted). | R3-04: every v1 program stays expressible |
| `cap.forge`, `cap` from integers | — | **do not exist**: no instruction turns an integer or another interface's cap into a `cap` (C-2). Listed so implementers do not add them. | SG-5 |

`Op::Intrinsic`, `Load`, `Store`, `ptr` stay trusted-only exactly as in v1.

### 3.6 Effects: one table for every question

This is the most important addition for safety, because most of our soundness bugs were disagreements about what an operation may do (BA-P2d-01: a call that could drop a cursor's referent was not counted as dropping [R `bad-actor-perf2d.md`]).

```rust
bitflags::bitflags! {
    /// What executing one operation may do. Conservative: a bit set means "may".
    pub struct Effects: u32 {
        const TRAP        = 1 << 0;  // may stop the instance (any TrapKind)
        const ALLOC       = 1 << 1;  // may allocate (and so may trap out_of_memory, may run the collector)
        const READ_HEAP   = 1 << 2;  // reads a field, element or string byte of a managed object
        const WRITE_HEAP  = 1 << 3;  // writes a field/element (setfield, array.set, push, pop, swap, take)
        const DROP        = 1 << 4;  // may release a reference that is not provably a leaf: can free arbitrary objects
        const RESIZE      = 1 << 5;  // may change an array's length or reallocate its data (push, pop)
        const READ_GLOBAL = 1 << 6;
        const WRITE_GLOBAL= 1 << 7;
        const CALL        = 1 << 8;  // runs other code (call, call_closure): effects of the callee summary apply
        const HOST        = 1 << 9;  // calls the host (an import): outside world, nondeterministic input
        const SUSPEND     = 1 << 10; // await (pre-split only)
        const RC          = 1 << 11; // changes a reference count (retain, release, consuming ops)
        const UNIQUE_TEST = 1 << 12; // is_unique: observes reference counts (copy-on-write)
    }
}

pub struct EffectInfo {
    pub effects: Effects,
    /// One type set per kind (type-graph nodes, closed world after monomorphisation, `TypeGraph` of 8.Perf.2c;
    /// `None` = every node). Kept separate so that "reads A, drops B" never becomes "drops A" (review R1-12).
    pub reads: Option<TypeSet>,
    pub writes: Option<TypeSet>,
    /// Types whose objects this op may actually free (verifier aliveness rules; excludes clone and is_unique).
    pub frees: Option<TypeSet>,
    /// Optimiser barriers, three v1 predicates kept apart (R7-03): `dangerous` (a superset of `frees`), plus the
    /// `is_unique` rule of `invalidates_borrow` (same type or any `fn`, cursors) and of `try_pair` (any `is_unique`).
    pub dangerous: Option<TypeSet>,
    pub unique_test_type: Option<Ty>, // the operand type of an `is_unique`, for the two `is_unique` rules
    pub resizes: Option<TypeSet>,
    /// For HOST: the capability interfaces used.
    pub caps: CapSet,
}

impl Op { pub fn effects(&self, m: &Module, f: &Func, summaries: &CallSummaries) -> EffectInfo; }
impl Terminator { pub fn effects(&self) -> EffectInfo; } // `await`: Effects::all(), every type set None (R3-05)
```

* **Two answers, kept apart (R6-01, R6-02).** v1 answers "can this op invalidate a borrow of type `X`" with `Model::dangerous` plus `invalidates_borrow` [R `opt.rs` around the `dangerous` match]: a direct call whose summary drops `X`; every `call_closure`, `intrinsic`, `clone`, `load`, `store`; a non-init `setfield`, `array.set`, `array.push` whose stored value can reach `X` (`array.push` releases nothing, but it can close a reference cycle, and eliding a pair then leaves the cycle without any `release` for the cycle collector to buffer, BA-P2c); `global.set` of a type reaching `X`; `array.pop` of an array whose elements can reach `X`; `release` of a value reaching `X`; and `is_unique` on a value of type `X` or on any `fn`. That set mixes two different questions, and v2 separates them:
  * **`frees`: what can actually free an object of type `X`** (used by the verifier's aliveness rules O-1, O-2, O-4, O-4b): `release` of a value reaching `X`; non-init `setfield`, `array.set`, `global.set` of a value reaching `X` (they release the old value); the move-outs `array.pop`, `getfield.take`, `setfield.swap` of a value reaching `X` (they free nothing themselves but end a container's reference, and the owned result may be released later; listed so the rule does not depend on what the caller does with the result); calls by summary; imports, `call_closure`, `intrinsic`, raw `load`/`store` on every type; `await` on every type. **Not**: `clone` (it allocates, copies and retains children, never releases [R `oxiscript-rc/src/rt.rs` `clone_obj`]; an allocation may run the bounded out-of-memory collection, which frees only unreachable garbage, never an object reachable from a live root), `is_unique` (it reads a header [R `oxiscript-rc/src/wasm.rs` `oxi_is_unique`]), `setfield.init`, `array.push`, `closure.new` (consuming positions that release nothing: a consuming position matters to the count of its operand, O-1, not to `frees`).
  * **Call summaries propagate `frees` only**, exactly as v1's `CallGraphDrops::scan_func` does [R `opt.rs`]: it collects `release`, non-init `setfield`, `array.set` (each by the reach of the stored or released value's type), `global.set` (by the global's type), `array.pop` (by the element type), calls to defined functions (as call-graph edges), and every other call, `call_closure`, `intrinsic`, `load`, `store` as `TOP`; never `clone`, `array.push` or `is_unique`. In v2 the summary adds only the new move-outs (`getfield.take`, `setfield.swap`), which v1 code does not contain, so S4's summaries equal v1's.
  * **`barriers`: the optimiser's three v1 predicates, reproduced as they are** (R7-03), so S4 is byte-identical: (1) **`Model::dangerous`** per instruction [R `opt.rs`]: a direct call whose summary (`frees`) reaches `X`, a call not found among the module's functions, every `call_closure`, `intrinsic`, `clone`, `load`, `store`; non-init `setfield`, `array.set`, `array.push` whose stored value can reach `X` (`array.push` releases nothing, but it can close a reference cycle, and eliding a pair then leaves the cycle without any `release` for the cycle collector to buffer, BA-P2c); `global.set`, `array.pop`, `release` reaching `X`; (2) **`invalidates_borrow`** (cursors, O-3) = `dangerous` plus `is_unique` on a value of type `X` or on any `fn`; (3) **RC-pair elision (`try_pair`)** = `dangerous` plus **every** `is_unique`, whatever its type (the `UNIQUE_TEST` bit). In v2 the new move-outs `getfield.take` and `setfield.swap` join (1) (like `array.pop`, and `setfield.swap` also like `array.push`, since it may close a cycle), so `frees ⊆ dangerous` holds (R8-03). Narrowing any of them (for example dropping `clone`) is an 8.Perf change with its own differential.
  `clobbers` in this document means `frees` in verifier rules and `barriers` in optimiser rules; the effect table stores `frees` and the inputs of the three barrier predicates.
* **Per instruction, from one match** (every `Op` variant must have an arm; a test enumerates the variants). Examples: `getfield` = READ_HEAP on its field's type; `setfield` of a managed field = WRITE_HEAP + RC + DROP on the old value's reachable types; `array.push` = WRITE_HEAP + RESIZE + ALLOC + TRAP, with `clobbers` = types the pushed value can reach (cycle closing, above); `retain` = RC; `release` = RC + DROP (DROP narrowed to "leaf" when the type is pointer-free); `is_unique` = UNIQUE_TEST; `call @f` = CALL + the callee's summary; `call @import` = HOST + CALL + caps, with `clobbers` and `resizes` on **every** type, exactly as v1's `dangerous` treats a callee that is not a defined function [R `opt.rs`: `func_ix` holds only the module's defined functions, and a call not found there is dangerous]; a host may call back into the guest (callbacks, `abi.md` 5.4), so nothing narrower is claimed. Narrowing it (for example for imports the ABI documents as never re-entering) is an 8.Perf item that needs that ABI citation.
* **Call summaries** are computed once per module bottom-up over the call graph (strongly connected components iterated to a fixpoint over a finite lattice of bit sets and type sets: bounded by `|types| x |bits|` per SCC, and with today's caps kept: an SCC above `SCC_REFRESH_MAX` = 64 members is summarised conservatively in one step, a type graph above `MAX_GRAPH_NODES` = 8192 nodes or `MAX_SUMMARY_WORDS` falls back to the conservative graph [R `opt.rs`, `type_graph.rs`; the fix of BA-P2c-01]), as `CallGraphDrops` does today for drops [R `opt.rs`]. `call_closure` is conservative exactly as in v1 (CLOBBER on every type), (exact-target facts are deferred to 8.Direct, 6.8). Note that a `fn` value reaches the type-graph node `TOP` [R `type_graph.rs`], so any function that releases a closure, or an object with a closure field, has CLOBBER on every type; more precision for closures is an 8.Perf follow-up, not assumed here.
* **Who uses it:** the ownership verifier ("unprotected borrow": a borrow derived from a load stays valid until the next op with DROP on a type that can reach it, or WRITE_HEAP on the field it came from); RC elision (R2 protection = no DROP touching `x`'s reachable types in the window); cursors (same); bounds facts (no RESIZE touching the array's type between the fact and its use, 6.3); code motion and hoisting (no TRAP reordering across HOST or WRITE_*: observable order); `split_async` (SUSPEND); the placement pass of section 4.3 (a value may stay on the Wasm operand stack only across ops without effects that it conflicts with); 8.S4c bug shapes (effect edges) and the `#effects(...)` attribute of `ir.md` 1, which v2 computes and checks instead of trusting (V-ATTR-2).
* **Wrong = conservative.** A bit may be set when the operation cannot do it (loss of optimisation), never cleared when it can (unsoundness). The effects test suite contains, for every variant, one IR program per claimed-absent bit that would be miscompiled if the bit were wrongly absent and is caught by the opt-0/opt-1 differential.

### 3.7 Memory, reference counting and ownership facts

The v1 contract (`ir.md` section 4: static owned counts, borrowed results of `getfield`/`array.get`/`global.get`, `borrow` block parameters, unprotected borrows, balance rule, trap paths exempt) is **kept word for word as the semantics**. What changes is who checks it and what the IR can express.

**Ownership mode of the verifier.** v1's `verify` does not check RC balance [R `ir.md` 5]; `opt::check_func` does, but only as the optimiser's precondition: a function it cannot explain is skipped, not rejected [R `opt.rs` header]. That made sense while the lowering emitted shapes the model could not express (async poll functions). In v2:

```rust
pub enum VerifyLevel { Core, Ownership }
pub struct VerifyOptions { pub allow_raw_memory: bool, pub level: VerifyLevel, pub form: Form /* PreSplit | Split */ }
```

* `Core` = all v1 checks plus the v2 type, capability, fact and async rules.
* `Ownership` = `Core` plus the static owned-count model (today's `check_func`, moved into `verify.rs` and sharing the effect table), extended to `getfield.take`, `setfield.swap`, `refine` (a refinement is an alias: it shares its operand's count, as `opt`/`unopt` do today) and `await` (section 5.3).
* **Producers must emit Ownership-valid IR.** The lowering, every pass and `split_async`. In tests and debug builds every function is verified at `Ownership` level after every pass; in release builds after the last pass for functions a pass changed (SG-3). A function the model cannot explain is now a **compiler bug** with an internal error, not a silent "skip". Transition: during slices S1-S5 the skip stays (as a counted, reported number, PG-4), and S6 makes it an error once poll and cancel functions are expressible (lead decision 2026-12-12 on Q-IR2-3, D-63 criterion, pending owner).

This is the OSSA lesson of Swift SIL: ownership attached to value-operand edges and checked by a verifier catches leaks, double consumes and uses after a consume, per function, on every compilation [L7]. Our count model is more permissive than OSSA (a value may carry a count above 1 after `retain`; OSSA has exactly one consume per owned value), and v2 keeps ours because the lowering and 8.Perf passes are built on it; it is checked with the same rigour.

**Ownership facts a pass may record** (all verified, never trusted):

| Fact | Meaning | Introduced by | Checked by |
|---|---|---|---|
| `borrow` block parameter (v1) | cursor without a count | `opt::infer_cursors` | Ownership verifier rules 1-3 of `ir.md` 4 (unchanged) |
| `own` function parameter (v1) | callee consumes one count | lowering, borrow inference | Ownership verifier (callers pass `c >= 1`) |
| (deferred) `unique` | count exactly 1 | not in 8.IR2: deferred to 8.Perf with a gate (6.8); copy-on-write keeps the run-time `is_unique` test | — |
| `#final` field attribute | the field is written only by `setfield.init`, at most once per object (never overwritten after construction) | computed from the module | verifier recomputes (V-ATTR-3); O-4b uses it: a value reached from a root through a chain of `#final` fields stays alive while the root does |
| `leaf` type attribute | objects of this type hold no managed fields (release never frees anything else) | computed from the type graph | verifier recomputes (V-TYPE-4, today `#acyclic` is checked the same way [R `ir.md` 5]) |

**In-place update (reuse).** Perceus reuse [L12] and Lean's `reset`/`reuse` [L11] turn "allocate a new cell while the old one dies" into an in-place update when the old cell is unique. v1 already has the copy-on-write test `is_unique` and `clone` [R `ir.md` 3], and that run-time test stays the mechanism in 8.IR2: it is correct by construction whenever counts are exact, which is what mode `slots` (5.3) restores across awaits (PG-5). A static `Unique` fact that would remove the test is deferred (6.8). FBIP's fully-in-place guarantee [L14] (no allocation, constant stack, checked statically) is a possible later `@expect(in_place)` built on such a fact; not part of 8.IR2.

---

## 4. Liveness and slot assignment in the IR

### 4.1 What F1 does today, and its limits [R]

`oxiscript-wasm/src/localalloc.rs` runs on the bytes of each finished function body, after the byte peephole (`peephole.rs`), and maps the surviving Wasm locals onto shared slots by a linear scan over live ranges, per value type [R `frames-f1.md`]. A live range is the hull `[first reference, last reference]` in code order, extended to the last back edge of every loop it reaches into. This works because of two facts about our own code generator: a definition is emitted before its uses (the structuring places a block after the blocks that dominate it), and control only moves backwards along a loop's back edge. Its limits:

1. **It is Wasm only.** The async split cannot use it (it homes every value live into any re-check block, one frame field each, for the whole life of the frame [R A3 2.3-2.4]); 8.Direct cannot use it.
2. **It is conservative.** A hull covers code where the value is dead (for example the other arm of an `if` between definition and use); loop extension keeps a value live in loop iterations after its last use.
3. **It rests on an emission-order invariant that nothing checks.** If a later change to the structuring emitted a use before its definition in code order, the hull would be wrong and two live values would share a slot: a silent miscompilation. Its own tests catch the shapes they know.
4. **It must run after the peephole,** because the peephole decides by "written once / read once" counts per local and would be switched off by shared slots [R `frames-f1.md` design 1]. So the two byte passes are coupled by an ordering rule.

### 4.2 Liveness

v2 computes liveness on the IR, per function, for the split form (and for the pre-split form when the async split asks, section 5.4).

* **Algorithm.** For strict SSA, live-in and live-out sets of all blocks are computed in **at most two passes over the CFG, without iterating to a fixpoint** (Brandner, Boissinot, Darte, Dupont de Dinechin, Rastello [L13]; the published version states it is correct also for irreducible CFGs and about 1.43x faster than the fastest alternative on SPECINT 2000 with bit sets). The shape this spec expects (to be checked against the report's full text by the S3 implementer, because only its abstract and summaries could be read for this spec): a first pass visits the blocks in postorder of the CFG without back edges (successors before predecessors), propagating liveness backwards and collecting partial live sets; a second pass propagates the live-in set of each loop header to the blocks of its loop along the loop-nesting forest. Our verifier already requires strict SSA, and v2 requires reducibility for other reasons (3.3). On-demand queries ("is `v` live at `p`?") use the liveness-checking technique of Boissinot et al. [L46] when a pass needs only a few answers (the async split asks per suspension point).
* **Block parameters and arguments** follow the standard treatment of phis: a block parameter is defined at the start of its block; a branch argument is a use at the end of the predecessor, on that edge only (it is live-out of the predecessor for that successor, not for the others).
* **Representation.** Per block a sparse or dense bit set over value ids (dense when the function has fewer than 4096 values, sparse otherwise; both deterministic). Memory is `O(blocks x live values)`, and the live set of a function is bounded by the frame cap (`MAX_FRAME_VALUES` = 2048); the generated 12 000-statement and 3000-case functions of `f1_frames.rs` are the size tests.
* **Live ranges for slot assignment** are expressed in a linear numbering of instructions in **layout order**, the block order the structuring will emit. v2 moves the computation of the layout order out of `oxiscript-wasm/src/cfg.rs` into an IR utility `layout::order(&Func) -> Vec<BlockId>` (same algorithm, Beyond Relooper's reverse postorder with dominator-tree placement [R `cfg.rs` header]) so that the IR analyses and the code generator agree by construction. Within the linear numbering a value's range has **holes** (Wimmer and Franz call them lifetime holes [L15]): the range is the union of the intervals in which it is live, not the hull.

```rust
pub struct Liveness {
    pub live_in: Vec<BitSet>,  // per block
    pub live_out: Vec<BitSet>, // per block
}
pub struct LiveRanges {
    pub order: Vec<BlockId>,            // layout order
    pub pos: Vec<u32>,                  // instruction position per (block, index); terminator included
    pub ranges: Vec<SmallVec<[(u32, u32); 2]>>, // per value: sorted disjoint half-open intervals
}
pub fn liveness(f: &Func) -> Liveness;                       // two passes, strict SSA + reducible required
pub fn live_ranges(f: &Func, l: &Liveness, order: &[BlockId]) -> LiveRanges;
```

### 4.3 Placement: the peephole moves into the IR

Before slots are assigned, every value of the function gets a **placement**:

```rust
pub enum Place {
    /// Rematerialised at every use (constants, `str.const`, `null`, `uninit` in a frame): today's peephole rule A
    /// and the async split's `remat`.
    Remat,
    /// Never stored: produced and consumed on the Wasm operand stack (peephole rule B), or a `local.tee` on its first
    /// use and a slot for the others (rule C, `Tee`).
    Stack,
    Tee,
    /// Reads are reads of another value (a copy with a single definition: rule D; `opt`/`unopt`/`refine` aliases).
    Alias(ValueId),
    /// Needs a storage slot.
    Slot,
    /// Never read. For an instruction result: the result is dropped (`drop` after the instruction). For a block
    /// parameter: the edge emits nothing for it, neither the argument's `local.get` nor a `drop` (what v1's peephole
    /// leaves after it removes `local.get; local.set` of a dead parameter, R4-04). On a normal path a dead block parameter is never an owned
    /// managed value with a count (O-1 would require its `release`); on a trap-only path it may be, and skipping the copy
    /// is still sound there (the instance is discarded) and is what v1's peephole does.
    Drop,
}
pub fn place_wasm(f: &Func, order: &[BlockId], fx: &EffectTable) -> Vec<Place>;
```

`place_wasm` reproduces, value by value, the decisions `peephole.rs` takes on bytes today (rules A-D and the "never-read set becomes drop" rule [R `peephole.rs` header]). It is Wasm-specific and lives in `oxiscript-wasm`, but it runs on the IR, before emission, and it may look at the effect table (a value stays on the operand stack across operations only if moving it there does not change which operation traps first or which host call sees it: the same legality condition as LLVM's WebAssembly register stackifier [L16], whose safety check rejects moves across memory writes, side effects and multi-def instructions). The async split uses its own placement (`Remat` for constants, `Slot` for everything else live across a suspension).

**Oracle for this step (slice S2):** `peephole.rs` keeps running after emission in S2, because it also removes `set; get` pairs on the code generator's own temporaries inside single instructions (`temp32` and similar [R `func.rs`]), which are not IR values. With slot assignment switched off (one local per `Slot` value, numbered as v1 numbers them), the v2 code generator must produce **byte-identical** function bodies to v1 with `CompileOptions::reuse_locals = false`, and the peephole's statistics must show **zero** rewrites on locals that belong to IR values (all of those decisions were already taken by `place_wasm`). Codegen temporaries become pseudo-values in S3; whatever the byte peephole still does on them after S3 is stated in S3's review.

### 4.4 Slot assignment

Values placed `Slot` or `Tee` (a `Tee` value is written by `local.tee` at its first use and read from the slot afterwards, R4-07) are assigned slots **per slot class**. The class function is a parameter, so one allocator serves every backend:

| Client | Slot class | What a slot is |
|---|---|---|
| Wasm backend | Wasm value type of `Ty` (`i32`, `i64`, `f32`, `f64`; `cap`, `ptr`, managed refs are `i32` on wasm32, `D-13`) | a Wasm local |
| `split_async` (section 5.3) | exact `Ty` of the value (two values share a frame field only if their types are equal, so the frame stays an ordinary typed struct the cycle collector can trace) | a frame field |
| C backend (8.Direct, optional) | C type | a C local (only to bound C compile time on huge functions; gcc and clang allocate registers themselves) |

* **Algorithm: SSA colouring in dominance order.** The interference graph of a strict SSA program is chordal, and colouring the values greedily in an order compatible with dominance (a preorder walk of the dominator tree, instructions in order, block parameters first) uses exactly as many colours per class as the maximum number of simultaneously live values of that class: a post-order walk of the dominance tree gives a perfect elimination order of the SSA interference graph, so colouring in the reverse order (a dominance preorder) is optimal; the paper bounds it as quadratic; here it is `O(n x L)` with `L <= MAX_FRAME_VALUES`, so linear with a bounded factor (PG-8) (Hack, Grund, Goos [L17]). We never spill (a Wasm function has as many locals as it declares; a frame has as many fields as needed), so colouring alone is the allocator: **the frame is exactly the maximum live set per class**, which is never more than F1's hull-based scan of the same values (F1's ranges contain the precise ranges). Determinism: ties broken by the lowest free slot index, slots numbered grouped by class in the fixed class order `i32, i64, f32, f64` (F1's order [R `localalloc.rs`]).
* **Interference** is "both live at one point", read from `LiveRanges`, where every `Slot` definition (instruction result or block parameter) has at least the one-point interval at its definition, so a value that is written but never read still interferes with everything live across its definition (R3-06; dead block parameters are `Drop`, so they never get a slot); an `Alias` value takes its target's slot and extends its liveness; a `Tee` value's first use is on the stack, its range starts at the tee.
* **Block parameters and parallel copies.** The Wasm backend passes branch arguments by pushing every argument and then setting the parameters in reverse order [R `func.rs` `moves`]: the operand stack makes the copy parallel, so no argument can be overwritten before it is read. Therefore a block parameter interferes with exactly the values live at the start of its block (other than itself), and a parameter may share the slot of its own argument when that argument dies at the edge (then the copy reads and writes the same slot; slice S3 keeps the copy for byte comparability and a later peephole may drop it). A backend that copies sequentially (C) must use a parallel-copy sequentialisation with a temporary for cycles; that is the backend's obligation, checked by `slotcheck` (4.6).
* **Parameters** keep their own slots (Wasm parameters are fixed); a value whose first reference would read the zero initialisation (none exist in verified IR, but the rule of F1 is kept as a defensive check) gets its own slot.

```rust
pub struct SlotMap { pub slot: Vec<Option<u32>>, pub classes: Vec<(SlotClass, u32 /*count*/)> }
pub fn assign_slots(f: &Func, place: &[Place], lr: &LiveRanges, class: impl Fn(&Ty) -> SlotClass) -> SlotMap;
```

### 4.5 What it replaces, and the gate

Slice S3 removes `localalloc.rs` and the byte peephole from `body.rs`: the code generator emits `local.get/set/tee` from `Place` and `SlotMap`. Gate (PG-2, PG-3): for every corpus program, at opt 0 and opt 1, every target and metered: results identical; the instruction sequence of every body equal to v1's **up to a renaming of local indices** (checked by normalising both bodies); declared locals `<=` v1 per function; therefore fuel `<=` v1 with a difference of at most `ceil(locals_removed / 8)` per call (the locals-entry charge [R `cost.rs`]); frames `<=` F1. Goldens of `oxiscript-wasm/tests/golden` re-blessed with that reason. The frame refusal `OXS-E0434` keeps its meaning; with the G1 wave (not yet on this branch; described to the author as "`oxi check` frame refusals, `Lowered.origins`") `oxi check` also reports frame refusals. The authority stays `frame::frame_values` on the final linked (and, where requested, metered) module, exactly as today: the meter adds locals (budget, depth caches, bulk scratch) and the code generator adds temporaries and operand-stack depth inside single instructions [R `meter.rs`, `func.rs`], which the IR slot map does not see (review R2-15). The IR slot map gives `oxi check` an early estimate only (a lower bound, reported as such), never the refusal itself. Expected effect: frames shrink where F1's hulls were loose (functions with long `if`/`else` chains and loops whose values die early) [M].

### 4.6 `slotcheck`: translation validation of slot assignment

Colouring is easy to get subtly wrong (a forgotten interference at a loop back edge, a parameter that clobbers a live argument). Cranelift's register allocator is checked per compilation by a symbolic checker: an abstract interpretation over the allocated code in which every physical location holds the symbolic name of the virtual value it contains (or "unknown"/"conflicted"); every read must find the right name; on control flow the states are joined to a fixpoint; it gives no false positives and runs under fuzzing [L10]. v2 ships the same for slots:

* input: the IR function, its `Place` and `SlotMap`, the layout order;
* state: per slot, the value id it holds (or `Unknown`/`Conflict`);
* transfer: a definition writes its slot; an `Alias` read reads its target's slot; branch arguments then block parameters as a parallel move; at joins, the meet of predecessor states;
* check: every use of a `Slot` value, and every use after the first of a `Tee` value, reads a slot holding exactly that value; reports the first failing (block, instruction, value).

It runs in debug builds and tests on every compiled function, in the `ir2_diff` harness and in fuzzing; per slot the lattice has height 2 (a value, then `Conflict`), so with a worklist each block's state can change at most `2 x S` times for `S` slots: the total work is `O(blocks x S x instructions per block)`, bounded since `S <= MAX_FRAME_VALUES`. It does not prove the allocator correct; it proves each output correct, which is what a differential and fuzzing campaign needs ("checking a result is usually easier than computing it" [L10]).

---

## 5. Suspension and resumption as IR

### 5.1 Today [R]

The lowering already works in two phases inside `oxiscript-lower`, but the first phase is not a verified IR form [R `async_split.rs` header, `implementation-a3.md` 2]:

1. The async body is lowered "as if `await` did not suspend": each suspension point is a loop `check -> (ready | park -> check)`; `check` polls the awaited thing (a `Pending` through its `poll` closure, a `Task` cell, an `OpCell` of a host operation) and the fail-fast flag of an enclosing `tryScope`; `park` registers the waker and ends in a call of the marker `@__park(site, operands...)`, an `oxi:rt` import that exists only while the pass has not run.
2. `async_split` adds the dispatch block (`switch state`, 0 = start, k = resume at site k, trapping default, -1 done, -2 cancelled), one `resume_k` per site, rewrites every park into "store `state = k`, return 0", inserts `hpre` blocks in front of loop headers so resumes keep the CFG reducible, generates `f__cancel` from the sites (cancel the awaited child or host operation, then the children of every open scope innermost first, then run the registered `defer` closures, set state -2), and **homes** every value live into any re-check block: a frame field `h_<value>` written right after the definition and read at every use, holding a reference of its own; the static owned counts of the unsplit function are surrendered at each park and re-acquired at each resume.
3. F2 added the await trampoline (the `poll` closure counts nesting in the global `@async.depth`; at 64 levels the callee is handed to a driver task) and block-scoped `defer` (an async function keeps the closure on the frame's `defers` stack; leaving the block pops and runs it) [R `implementation-f2.md` 1-2].

What this costs: poll and cancel functions fail the RC model and are not optimised [R A3 item 7]; a homed struct is always cloned before a write, because the field's own reference makes it look shared [R A3 item 2/4]; a homed value lives until the frame dies (AS-16 relaxed); each `await` costs about 2.4 KB of Wasm [R A3 item 5]; and nothing downstream of the lowering (optimiser, bug shapes, verifier) can see where a program suspends.

### 5.2 The pre-split form

An `async` function `f` with source signature `(params) -> R` is, in pre-split form, a **body function** `@f__body(params) -> R` with attribute `#async(R)`. Its body contains **`await` terminators** where today's `@__park` markers are, and **`cancelled` terminators** at the end of explicit cancellation paths. Nobody calls a body function with `call`: every place that starts the async function uses **`async.new @f__body(args) -> ref OxPend_R`** (3.5), which is what makes callers type-check before the frame type exists (review R1-08):

* a call `f(x)` in source becomes `%p: ref OxPend_R = async.new @f__body(%x)`;
* an async arrow is a closure whose (synchronous) function contains `async.new @arrow__body(captures..., args...)`;
* `async main` and `@host async` exports keep today's synchronous wrappers (`build_main` starts the root task, the `@host async` export starts a root task and drains, AS-5), which call `async.new` and then the scheduler imports exactly as today.

`split_async` generates **one starter function per body**, `@f(params) -> ref OxPend_R` (allocate `AF_f`, store the arguments, build the three closures of the `Pending`: today's starter [R `async_fn.rs`]), and rewrites every `async.new @f__body(args)` into `call @f(args)`, so every call site has exactly today's shape (review R2-11).

```rust
#[non_exhaustive]
pub enum Terminator {
    // ... v1 terminators ...
    /// Park the task. When woken, continue at `resume` (the re-check block, exactly today's loop back to `check`);
    /// when the task is cancelled while parked here, continue at `cancel`.
    Await { site: u32, on: Vec<ValueId>, resume: Target, cancel: Target },
    /// End of a cancellation path: every resource of the task is released, every child cancelled, every open defer run.
    Cancelled,
}
```

* `on` lists the handles the task waits on (the `Pending`, `Task` cell or `OpCell` and its operation id, every arm of a `select`). They are ordinary values; listing them makes "what does this suspension wait for" visible to the verifier (A-4: they must be live at the await) and to bug shapes.
* **The cancellation path is explicit IR.** Today `f__cancel` is generated by the split from a per-site table held inside the lowering (`AsyncBody`, `Site`, `Awaited` [R `async_split.rs`]), so the cancel code is invisible to every analysis. In v2 the lowering emits, for each `await`, the cancel target block with exactly what today's generated cancel does for that state: cancel the awaited child (`call_closure` of the `Pending`'s `cancel`, the scheduler cancel of a `Task`, the interface's `op_cancel` for a host operation), cancel the children of the open scopes innermost first, run the open `defer`s innermost first, release the owned values that are live, and end in `cancelled`. Because the set of open defers at each site is static (F2 §2: "the number to run at each exit is static"), the cancel path calls them in order, and the frame's `defers` stack is not needed. (Round 1 planned an intermediate "compat" flavour that kept today's `defers` stack and site table for a byte-identical slice; review R2-11 showed that the pre-split IR has no place for that lowering-private metadata. Simplification: there is one pre-split flavour, and the async slice is checked by behaviour, see 11.)
* **Semantics of `await` for the RC model** (section 5.3): parking runs other tasks, which may do anything a program can do: read and write any shared object and global, resize arrays, allocate, trap, change and observe reference counts, call the host, and drop any reference not owned by this task. So `await` has **all** effects (`Effects::all()`) with every type set (`reads`, `writes`, `clobbers`, `resizes`) set to every type (R3-05). Owned values stay valid; **a borrowed value does not survive an `await`** (A-2), except immortal roots (`str.const`, `null`, `uninit`), which have no count and are rematerialised after the resume (A-2). In a `#async` function **every managed parameter is `own`**: the caller's borrow ends when `async.new` returns the `Pending`, while the body keeps running on later polls, so the starter retains each managed argument and the frame owns it (today's frame already stores "owned params" [R `async_fn.rs` header]); verifier rule A-7. This is the "unprotected borrow" rule of `ir.md` 4 with `await` added to the list of operations that can run arbitrary code; it is what makes the source rule AS-14 checkable on the IR.
* `cancelled` is a function exit for the balance rule: all owned counts are 0 there.

### 5.3 The split: `split_async` (IR -> IR, one pass, before every backend)

Input: a verified pre-split module. Output: a verified split module with exactly the shape of today's lowering (frame struct `AF_f`, `@f`, `@f__poll` with `#async_poll`, `@f__cancel`, the three `Pending` closures, the F2 wrappers), and no `await`, `cancelled`, `async.new` or `#async` left (V-ASYNC-1). It runs once, in `oxiscript-ir` (or a small `oxiscript-async` crate), so the Wasm backend, `oxi-native` (it consumes Wasm) and 8.Direct never see suspension (AS-40's reason kept).

One mode (round 1 described a second, byte-identical "compat" mode; it was dropped, see 5.2):

* **Mode `slots` (slice S6)**:
  1. **Spill at the suspension, reload at the resume** (the CoroSplit discipline of LLVM: values live across a suspend point are spilled to frame slots and reloaded as needed [L19]). For each `await` site `k`, the set `X_k` = values live into `resume` or `cancel` (liveness of section 4.2, on the pre-split CFG), **grouped by alias class**: `opt`/`unopt`/`refine` results share their root's count (O-6), so one slot holds the root and the other members (`opt`/`unopt`; there are no `refine` values before the split, 6.0) are re-derived from it after the reload (today's homing also works per alias class [R `async_split.rs`]). Immortal roots and constants are rematerialised, never stored.
     * The park block stores every root of `X_k` into its frame slot. A managed root with static owned count `c` at the park (the counts of the `ir.md` 4 model, as today's `owned_counts_at_parks` computes them): the store **moves one count** into the field (no retain); if `c >= 2` (for example every `scope`/`tryScope` object, which the lowering keeps at count 2 across the body: one for the parameter `s`, one for the scope exit [R `async_expr.rs` "one reference for the parameter `s`, one for the scope exit"]), the remaining `c - 1` counts are surrendered with `release` before parking and re-acquired with `retain` after the reload, exactly as today. Owned roots with a count at the `await` that are not in `X_k` (dead on both the resume and the cancel path, for example when both end in `trap`) are released in the park block before it returns (R4-08), so the poll function's exits stay balanced. Then `state = k`, return 0.
     * `resume_k` reloads: scalars and caps with `getfield`; managed roots with **`getfield.take`** (owned, field nulled), then re-acquires `c - 1` counts where `c >= 2`. Parameters whose `p*` field is still set (scalars and caps, which are never taken) are re-read from that field and need no slot. The cancel entry for site `k` does the same reloads and branches to the lowering's cancel path, which expects the same counts.
     * Result: for the common `c = 1` case counts are exactly those of the unsplit program, so a unique struct stays unique across an `await` and copy-on-write updates it in place (PG-5).
  1b. **SSA reconstruction.** The values reloaded in `resume_k` and the values defined on the way from the entry reach the same re-check block from two sides, so the split gives that block (and any join between it and the uses) block parameters for them, with the entry path and the resume path passing their own values. This is ordinary SSA construction over the new edges; the output is strict SSA again (V-SSA-1).
  1c. **Parameters.** The starter stores the (owned, A-7) arguments into `p*` fields as today [R `async_fn.rs`]. The poll function's state-0 entry takes each managed parameter out with `getfield.take` (fields typed `T?`), after which it is an ordinary owned value; scalars and caps are read with `getfield`. `f__cancel` for state 0 empties each managed `p*` field with `getfield.take` and releases the taken value (R4-08), so the frame's own release later finds null.
  1d. **Cancel re-entry.** `f__cancel` reads `state` and dispatches as today: `-1` (done) and `-2` (cancelled) return at once **without writing `state`** (a completed frame keeps `-1`, which the F2 `pollc` trampoline tests [R `async_fn.rs`, `async_split.rs`], R3-07); for state `0` or a site `k` it writes `state = -2` **before** running any cancel closure or `defer`, so a re-entrant second cancel finds `-2` and returns. This order matters in mode `slots` because the cancel path empties slots with `take`.
  2. **Frame slots by greedy colouring over await sites.** Two roots interfere when some `await` site has both in its `X_k`. This interference graph is **not** chordal in general (a `switch` with one `await` per arm can produce any graph, e.g. a 4-cycle), so Hack-Grund-Goos optimality [L17] does not apply here; the split colours greedily in the order of first definition, per slot class (exact `Ty`, managed slot fields typed `T?` so `take` can null them; cap slots are plain `cap I` fields, zero-filled to `cap.none` until stored), with ties to the lowest slot. Guaranteed: never more slots than roots, so never more than today's one home per value; not guaranteed: minimal. This is the idea of Rust's overlapping generator locals: locals that are never live at the same suspension point may share storage [L20] (Rust needed a second fix for padding regressions in about 8% of async functions [L20]; our frame fields are laid out by `modlayout.rs`, so padding is reported by PG-6, not assumed away).
  3. **A suspension that does not happen costs nothing extra.** Awaiting a callee that completes synchronously (AS-43) never reaches the park block, so no spill and no reload run; today a homed value pays a store at its definition and a load at every use on every path [R A3 2.3]. Expected effect: lower fuel on hot paths through async code [M].
  4. **Loops.** Resumes into a loop body keep using today's `hpre` construction (A3 2.5): the split output must stay reducible (V-CFG-3). `hpre` passes placeholder arguments for the loop header's parameters on a resume edge, and `edge` blocks release the owned placeholders [R `async_split.rs`]; placeholders exist for scalars (`const 0`), nullable references (`null`), non-null references (`uninit`) and caps (`cap.none`). There are no refined values before the split (6.0), so none reaches an `hpre`. **`borrow` header parameters are excluded** (review R2-07): an `hpre` cannot pass a placeholder to a cursor (O-3 forbids `uninit` there) and its `edge` would release a count the cursor never had, so rule A-8 forbids `borrow` block parameters on the header of any loop that contains an `await`; cursor inference leaves such loops owned (a loop that suspends is not the RC hot spot cursors are for).
  5. **Constants, immortal strings and `uninit`** are rematerialised (F2 §3), never stored.
  6. **F2 trampoline and defers.** The `poll`/`take`/`cancel` closures and `@async.depth` are generated exactly as today (the decision lives in the `poll` closure, not at await sites [R F2 §1], so it is independent of the split mode). In mode `slots` the frame's `defers` stack is gone: since F2, `defer` is block-scoped and the set of open defers at every exit and at every `await` is static (F2 §2), also in loops (a defer in a loop body runs once per iteration at the end of the body), so every exit and every cancel path calls the open defers directly, innermost first [P; measure the saving, M]. If S6 finds a construct where the open set is not static, it keeps the stack for that function only and reports it.

Cost: one pass over the function plus liveness; liveness queries per site; greedy colouring `O(roots x sites)`.

### 5.4 What the IR now lets optimisations see

* **RC elision and cursors on async code** (PG-4): poll and cancel functions must pass the ownership verifier. 14.1 shows why they fail today: nine of the ten skipped functions call a closure loaded from a `Pending`'s `poll`/`cancel`/`take` field while, by the type-level summary, the call can drop anything (a `fn` value reaches the type-graph node `TOP` [R `type_graph.rs`]; rule O-4, BA-P2d-01), and one releases at count 0 at the park. Round 1 proposed a protective `retain`/`release` around each such call; review R2-09 measured the price (about 66 fuel per out-of-line RC call [R `bad-actor-perf2d.md`], so roughly 130-260 units per await), which would break the slice's "fuel never higher" gate. v2 instead states the reason these loads are safe as a verifier rule, O-4b: **a value loaded from a `#final` field of a container that this function holds with an owned count, or that is a borrowed function parameter, stays alive at any use, across any call or other clobbering operation** (O-4b), transitively along chains of `#final` fields (needed by the thunks `async.spawn_poll`/`async.root_poll`, which load `Env.p` and then `OxPend.poll`, and use the loaded values again after calls), provided the root still holds a count (or is a borrowed parameter) at each use, `c >= k + 1` at a call that consumes it `k` times: nobody else can drop our count (or the caller's, for a borrowed parameter), so the container stays alive; a `#final` field is never overwritten (V-ATTR-3), so each object keeps the next one alive. The `Pending` fields are written only by `setfield.init` in the starter, the closure-env captures only by `closure.new`, so `#final` holds for them [checked by V-ATTR-3 when S6 runs; if some lowering path writes them otherwise, S6 changes that path to `setfield.init`]. No protective pairs are emitted; if S6 finds a call that still needs one, its gate must show the fuel is not higher or the slice escalates to the lead. The park surrender disappears in mode `slots` for `c = 1`. PG-4 means "no function skipped". Elision runs on the pre-split form, where an `await` is one operation with known effects instead of a dispatch switch and a return.
* **Smaller, exact frames** (PG-6) and in-place updates across awaits (PG-5), above.
* **Frame merging** (AS-40's reserved use): when `await f(x)` awaits a known async callee whose `Pending` does not escape, its pre-split body can be inlined into the caller's pre-split body before the split: one frame, no closure calls, no separate allocation. This is the coroutine-elision idea of LLVM (`CoroElide`, and the `coro_elide_safe` ramp without allocation [L19]). Not part of 8.IR2 (an 8.Perf card); v2 is what makes it a local transformation. It interacts with the F2 64-level rule and must keep it.

### 5.5 What 8.S4c bug shapes can see

Bug shapes are graph patterns over OxiIR (D-16, 8.S4c [R roadmap]). In the pre-split form, a suspension is a node with effect edges, the cancel path is a set of ordinary blocks, and capability values are typed, so these shapes become direct path queries (each derived from a finding or a known risk):

| Shape | Pattern | Origin |
|---|---|---|
| Borrow across suspension | a load-derived borrow used after an `await` without `retain` | AS-14; rejected by the verifier (A-2), so it can never reach a backend |
| Host operation never released | a `*_begin` host call whose operation id reaches a `ret` or `cancelled` without an `op_cancel` on some path | F2 §4b(a): 32 awaited reads filled the host table because `op_cancel` was missing after the result [R] |
| Resource not released on cancellation | a capability-derived resource (open file, stream) acquired before an `await` and released on the resume path but not on the `cancel` path | AS-54 |
| Check-then-act across a suspension | a field or global read before an `await`, a decision on it, a write to the same location after the `await` (another task may have changed it) | classic atomicity violation; Kahn-network determinism (AS-58) does not cover shared state inside one isolate |
| Unbounded growth while parked | a collection pushed in a loop whose body awaits, with no bound | memory limit risk (D-52) |
| Spawn without join | a `spawn` whose `Task` reaches function exit without `await` or `cancel` | D-63 (4): an unconsumed `Task` is an error at source level; the shape re-checks it on the IR |

### 5.6 GPU readback is an ordinary host suspension point

A separate design note (`docs/research/gpu-async.md`, on another branch at the time of writing) makes a GPU readback an awaitable host operation: the program awaits the result after the GPU fence, a failure surfaces at the `await` as an `Err`, time spent waiting for the GPU does not count as run time, and cancellation after the fence drops the result. In v2 this needs nothing new: such an `await` is an `await` terminator whose `on` lists the host operation's handle (`OpCell` and operation id, like any `name_async` member), its cancel path calls the interface's `op_cancel`, and its effects are those of every host suspension (5.2). Bug shapes and the verifier see it exactly like a timer or a socket read; whether waiting counts as run time is a host rule (D-63 (6)), not an IR property.

---

## 6. Facts for 8.Perf and 8.Direct

### 6.0 Scope after three review rounds

Three review rounds found unsound corner cases in several fact kinds again and again. Following the lead's direction (8.IR2 keeps only what pays off soon and can be verified), **8.IR2 keeps exactly three kinds of facts, all justified by guards the program itself executes**: integer comparisons (`lt`, `le`, `ge`, `gt`, `ne`), `NonNull`, and `InBounds`. Everything else is moved out, each with a written gate (6.8):

* to **8.Perf**: the `Unique` fact (forged four ways, R1-03, R2-01, R2-02) and trap anticipation (R1-06, R2-08);
* to **8.Direct**: `Distinct` and `restrict` (R3-02: forgeable through construction; R3-03: C11 `restrict` needs a whole-region access argument, not pairwise distinctness), `Variant` and `Target` (R3-02: construction-based justification was not bound to the allocated variant or the closure's function), and loop versioning (J4).

Copy-on-write keeps the run-time `is_unique` test; variant field accesses keep their tag test (which v1 emits on every access [R `func.rs` `tag_check`]); closure calls stay `call_indirect`; bounds checks that the facts below cannot remove stay. Every removed check is one that cannot fail, so results, traps, log lines and the out-of-fuel point never change, and fuel only goes down.

**Facts exist only in the split form.** Fact producers run in the post-split optimisation (section 2), never before `split_async`, so no refined value crosses an `await`, a frame slot or an `hpre` block (R2-03).

### 6.1 Representation

A fact is attached to a **refined value** produced by `refine`, ABCD's extended-SSA idea (a new name at each branch for the tested value, so a fact learned on one edge belongs to a distinct SSA value) [L18]; v2 takes the representation, not ABCD's solver:

```text
%ok: bool = lt %i, %n
br_if %ok, body(), exit()
body:
  %i1: i32!{lt(%n)} = refine %i {lt(%n)}          ; justified by the edge: the only predecessor branches on lt %i, %n
```

Uses that want the fact use `%i1`; others may keep using `%i`. Backends erase `refine` (`Place::Alias`, 4.3).

**A fact is never trusted.** It is either re-derived by the verifier from the IR around it or it is not accepted. There are no trusted facts (no `#assume`, no `noalias` attribute), because the same IR feeds the Wasm backend (a wrong fact gives wrong results inside the sandbox) and 8.Direct (a removed check is C undefined behaviour, with no sandbox behind it). LLVM's undefined-value repair (poison and `freeze`) [L21] and Rust's aliasing models [L22] show what happens when optimisations assume more than the semantics guarantee; OxiScript has no undefined behaviour to exploit, and a fact is a checked certificate.

```rust
pub struct FactSet(SmallVec<[Fact; 2]>);
#[non_exhaustive]
pub enum Fact {
    Lt(Operand), Le(Operand), Ge(Operand), Gt(Operand), Ne(Operand), // integers; operands are SSA values or constants
    InBounds(ValueId),   // 0 <= x < len(a) for an array or str value a, at the point of the refine
    NonNull,             // a managed T? value that is not null (unopt cannot trap)
    // Unique: deferred to 8.Perf. Distinct, Variant, Target: deferred to 8.Direct (6.8). These variants do not exist.
}
```

* **A `refine` carries only the facts it introduces** (R2-01); facts of its operand are premises (J3), checked for availability, never inherited. To keep an earlier fact on the new value, the `refine` restates it (J3 carry-over, 6.2).
* **Placement.** `Ty::Refined` is only the type of a `refine` result or of a block parameter of the split form, the two places whose facts are justified (F-1, J1b); every other instruction result has an unrefined type (R10-01); never nested in another type, never in a declaration, a global, an import or a signature (V-TYPE-2). Caps carry no facts.
* **Fact operands are not run-time operands** (R2-06): `Ty::fact_operands()/fact_operands_mut()` and `Op::fact_operands()/fact_operands_mut()` reach them; `build::renumber` rewrites runtime operands, fact operands of ops, and fact operands inside every `f.values[*].ty` [R `build.rs` `renumber` copies `f.values` verbatim today; S5 extends it with a test]; liveness, RC rules, `place_wasm` and effect queries use runtime operands only. The id pre-pass checks fact operands are in range (an error, never a panic, SG-2); each must dominate the value that carries the fact and have a fitting type (`InBounds` operand `[T]` or `str`; comparison operands of the same integer type).

### 6.2 Justification

| Justification | Rule (checked by the verifier) | Facts it can give |
|---|---|---|
| **J0 Constant** | a `const` satisfies an integer fact whose operand is a constant (evaluated); so a constant may be passed where such a refined type is required (V-TYPE-3) | integer facts with constant operands |
| **J1 Edge guard** | the `refine` is in a block with exactly one predecessor edge, the true or false edge of a `br_if` on a `cmp` or `is_null` whose operands are the refined value and the fact's operand; the fact matches the comparison and the edge's polarity (F-2) | `Lt/Le/Ge/Gt/Ne`, `NonNull` |
| **J3 Derivation** | a fixed rule set, each rule one line in the verifier (F-4). Premises come from a bounded neighbourhood: the types of the values involved and their **defining instruction**, following at most 4 `refine` steps (constant work per fact). Rules: (a) **carry-over**: a fact carried by the operand's type and available at the `refine` (F-6) may be restated (R3-08); (b) `x < n` and `n <= len(a)`, where `n` is a length snapshot (`n` defined by `array.len a` / `str.len a`, or refined with `le(m)` for such a snapshot `m`), together with `x >= 0`, give `InBounds(a)`; (c) `x >= 0` from J0, an unsigned type, or a carried `ge(0)`; (d) for a trap-mode `add x, c` (overflow mode `Trap`; never `.wrap`/`.sat`) with constant `0 <= c <= 1`: if `x` carries `lt(n)` and `ge(0)`, the result carries `ge(0)` and the `add` cannot overflow (F-9); transitivity through constants only, exactly these combinations (with constants `c1`, `c2` of the value's type): `x < c1, c1 <= c2 => x < c2`; `x <= c1, c1 < c2 => x < c2`; `x <= c1, c1 <= c2 => x <= c2`; the mirrored forms for `>`, `>=`; `x > c1 => x >= c1 + 1` and `x < c1 => x <= c1 - 1` when `c1 + 1` (resp. `c1 - 1`) does not overflow (R4-09). Every premise must be available at the `refine` (F-6) | carried facts, `InBounds`, `ge(0)` |
| **J1b Block parameter (induction)** | a block parameter may have a refined type; every incoming branch argument must have a type whose fact set includes the parameter's facts (fact-set subtyping, V-TYPE-3) or be a J0 constant, and the facts must be available at the branch (F-6) | facts that hold and are available on every edge |

There is no "an analysis said so". Analyses (range analysis, an ABCD-style solver) are untrusted producers: they decide where to put `refine`; the verifier decides whether each is justified.

### 6.3 Staleness: only array lengths

Integer comparisons and `NonNull` are facts about SSA values, which never change: they never become stale. `InBounds(s)` and `str.len` snapshots of strings never become stale either (strings do not change length). What can become stale is `InBounds(a)` for an array and a length snapshot `n = array.len a`: they are killed by any operation whose `resizes` set may include `a`'s type (`array.push`, `array.pop`, a call whose summary resizes that type, every import call, 3.6).

**Linear check** (R2-13): the verifier computes once per function, for every loop of the loop-nesting forest and for the body as a whole, the bit set of array types resized inside it (array types are capped with the type graph, `MAX_GRAPH_NODES`). A use of an array `InBounds` fact or length snapshot (as an index fact, a J3 premise or a J1b branch argument) defined at `d` is accepted only if the array's type is not resized in the innermost loop that contains both `d` and the use, or, if no loop contains both, anywhere in the function. Conservative and `O(instructions + loops x array types)`. Soundness: a path from `d` to the use that leaves that loop must re-enter it through its header, and since `d` dominates the use, such a path re-executes `d`.

### 6.4 Who uses facts, and what happens if one is wrong

| Fact | Wasm backend | 8.Direct | If the producer was wrong |
|---|---|---|---|
| `InBounds(a)` on the index of `array.get/set a, i` or `str.byte a, i` | omits the bounds compare and trap block (`elem_addr` [R]) | same | the `refine` is unjustified or stale: **verifier error**, the module is not compiled; with `#check_facts` (tests, fuzzing) every use also runs `assert.fact`, trapping `assert`, so a verifier bug shows in the differential |
| `NonNull` | omits `unopt`'s null test | same | same |
| integer facts on the operand of a trap-mode `add x, c` | omits that `add`'s overflow test (F-9) | same | same |

The only operations a backend may omit because of a fact are checks the verifier proved cannot fail there (SG-1). The verifier is the trusted base: local rules, deterministic, fuzzed (`oxir_verify`), mutation-tested per rule (10.4).

### 6.5 What bounds checks 8.IR2 can remove

Checks whose index is provably below a length that is still current, typically a loop `for (const i of range(0, a.length))` accessing `a[i]` with no resize of `a`'s type in the loop. A second array indexed by the same `i` keeps its check unless the program itself compares its length with the bound (J1 on that comparison). No hoisting, no versioning, no change of trap position or kind (6.0).

### 6.6 Facts and fuel

Every pass that changes Wasm operators changes D-48 units (the unit is defined on the Wasm the canonical lowering emits, section 7). Fact producers run before the Wasm code generator and identically for every target, so every executor sees the same split-form IR. 8.Direct-only transformations (later, 6.8) must charge the canonical units (7.3).

### 6.7 Moved: exact types

`Variant` and `Target` (exact variant of a union value, exact function of a closure value) moved to 8.Direct (6.8).

### 6.8 Deferred features and their gates

| Feature | Moved to | Why | Gate before it may be added |
|---|---|---|---|
| `Unique` fact | 8.Perf | four forgeries in two rounds (R1-03, R2-01, R2-02) | a written aliasing argument covering every way a reference can be duplicated without a `retain` in the function (borrow block parameters, callee retains, closure captures, `refine` chains), an Opus BAD ACTOR round, and a generator covering every duplication path with a `#check_facts` differential clean on 5000 programs |
| Trap anticipation | 8.Perf | empty loops, hazards after the access, non-terminating inner loops, fuel higher on one-iteration loops (R1-06, R2-08) | an acyclic loop body, the hoisted length read and compare inside the `lo < n` guard, a proof that the guard costs no more units than one iteration saves (or the owner's acceptance of Q-IR2-7), and a behaviour differential including `--fuel unlimited` with a wall clock |
| `Distinct` and `restrict` | 8.Direct | forgeable through construction (R3-02); pairwise distinctness does not satisfy C11 `restrict`, which forbids any access to the restricted object through a pointer not based on it in the whole block, including a third array, a field or global load, or a callee (R3-03) | a region rule stating that, for every array marked `restrict` and written in the region, every operation in the region that may read or write that array type (array ops, calls, host calls) accesses only arrays proven distinct from it at region entry by guards (`ne` edges, never construction); a C-level differential against wasmi on the full suite and 5000 fuzz programs with `-fsanitize=undefined` where available; Opus BAD ACTOR aimed at aliasing |
| `Variant` | 8.Direct (or 8.Perf) | the construction justification was not bound to the allocated variant and admitted `clone` (R3-02) | justified only by a `switch` case edge on `tag u` or by an `alloc U::V` result for exactly `V`; mutation tests for both; note that v1 emits the tag test on every access [R `func.rs`], so this is a real fuel gain worth its own slice |
| `Target` | 8.Direct | not bound to the closure's function (R3-02) | justified only by a `closure.new` whose `func` operand is exactly `@f`; a devirtualisation differential |
| Loop versioning (J4) | 8.Direct | needed only for `restrict` | with the `restrict` gate above; the fast copy charges the original blocks' units |

---

## 7. Fuel

### 7.1 What a D-48 unit is today [R]

* The unit is defined by `oxiscript-wasm/src/cost.rs` (`COST_TABLE_VERSION` 2): a cost per **Wasm operator**, plus `len >> 6` for bulk memory operations, `pages << 10` for a successful `memory.grow`, and `ceil(declared_locals / 8)` at function entry.
* `meter.rs` instruments the **final linked module** (program, runtime support, linked Rust crates of 8.N) with a function-local budget charged per linear segment; checks at loop headers, calls, exits, `memory.grow`, before the first `global.set`, and every 32 768 unchecked units. Native `fuel: on` runs this counter and equals the reference count exactly on all 38 calibration programs [R `fuel-calibration.md` 5.3].
* The interpreter (wasmi) counts its own fuel; its units are converted by calibration (D-48 as corrected, D-54, D-63 point 3). wasmi charges per **region** at region entry (function entry, `loop` header, `if` then-part, `else`) the static cost of every operator the translator visited in the region, executed or not; so wasmi fuel = D-48 units + the "tail" of operators skipped by early exits, within about 1-3 % [R `fuel-calibration.md` 5a.1-5a.3, which cites the wasmi 2.0.3 source lines].
* `#uncharged(...)` on async blocks (AS-60) is metadata only [R A3 §5].

### 7.2 Where metering lives in v2: it stays on Wasm

v2 does **not** move metering into the IR. Reasons:

1. **Coverage.** The meter must charge everything the instance executes: the program, the runtime support (`oxiscript-rc`: allocator, RC, collector) and every linked Rust crate. The runtime and the crates never pass through OxiIR; an IR-level meter would leave them unmetered (a fail-open hole of the BA-2b2-01 kind [R `bad-actor-slice2.md`]) or need a second meter for them.
2. **Definition.** The unit is defined over Wasm operators. Charging from IR operations would be a new unit (a cost table version bump that moves every number) for no gain in agreement with wasmi.
3. **Verification.** `meter::verify` accepts a metered module only if it is byte for byte the meter's output (strip, validate, re-instrument, compare) [R `abi.md` 3.3 native fuel]. That check is simple because the meter is a pure function of the Wasm module; an IR-level meter would lose it.

What v2 adds instead:

* **Fuel-neutral IR.** `refine`, `assert.fact` (release builds), `Place::Alias`, `cap` erase to nothing; `getfield.take` and `setfield.swap` lower to the same operators as their v1 expansions where they replace them; so representation slices keep units identical (PG-1).
* **`#uncharged(...)` stays metadata, exactly as in v1** (a function attribute listing block labels; today `split_async` marks `dispatch`, `bad`, every `resume_k`, the park and re-check blocks of each site, and every `hpre*`/`edge*` loop-entry block [R `async_split.rs`]). No meter honours it, and v2 does not verify it (review R2-04 showed that an intraprocedural structural check cannot make it safe: an acyclic but recursive `#async_poll` function marked entirely `#uncharged` would run an exponential number of calls for free). Whoever later proposes honouring it (AS-60's schedule independence on native fuel-on builds) owns the safety argument and its gate: at least that only the split's own fixed instruction patterns may be uncharged, never a call, an allocation, a bulk-memory operation or a function entry, and that this is checked on the IR the split produced, not on an attribute a module brings along.

### 7.3 Units for a backend without Wasm (8.Direct)

8.Direct must charge "budget units identical to the other executors" [R roadmap 8.Direct gate] without emitting Wasm. v2 defines the unit for such a backend as **the D-48 cost of the canonical Wasm lowering of the same split-form IR**:

* A flat "cost per IR block and per edge" is **not enough** (review R1-11): one IR instruction can lower to Wasm with internal control flow whose cost depends on run-time values: `array.push` grows the buffer only when `len == cap` (an `if` around `oxi_array_grow` [R `func.rs` `ArrayPush`]); signed `div.wrap` branches on `b == -1`; every trapping check has a cold trap arm; and the meter adds rules of its own: the cost of a small straight-line callee folded into the caller (`CallClass::Free`), two extra locals for functions with bulk operations (`has_bulk`), a check before the first `global.set` in stream order, and a check every 32 768 unchecked units, which can land anywhere, including right before an import call [R `meter.rs`].
* So 8.Direct needs a **segment map**: the list of the meter's linear segments with their costs and, for each, its **origin**: the IR block, the instruction index, the internal arm of that instruction (for example `array.push`: `fast` / `grow` / `oom-trap`; `div.wrap`: `minus-one` / `other`) or the edge glue; plus the meter's check points and its **dynamic** charge sites (bulk memory `len >> 6`, `memory.grow` `pages << 10`), which are run-time amounts, not constants.
* It must be computed from the **final linked module**, by the meter's own code, not from one function in isolation (review R2-10): `CallClass::Free` is a whole-module classification of callees (including runtime-support helpers), and whether a call is to a defined function or to an import changes where the periodic 32 768-unit check falls [R `meter.rs`]. The Wasm code generator therefore records, for every function body it emits, the byte ranges that belong to each IR origin; the linker keeps program function bodies byte-identical (they come first in the merged module [R `lib.rs` `compile_inner`, `link::merge`]), so the meter can attribute each segment of the linked module to an origin.
* 8.Direct lowers every IR instruction with the **same internal arms** as the Wasm lowering (it may implement each arm differently, but it must branch on the same conditions), charges each segment where the code of its origin runs, charges the dynamic amounts at the recorded sites, and places budget checks at the recorded check points. Calls into runtime support pay what the metered runtime support pays.
* **Deferred to 8.Direct** (review R2-10, simplification): 8.IR2 only fixes these requirements and keeps the information available (IR origins on emitted byte ranges). Building the segment map, and its gate (replaying a run of every corpus and fuzz program through the map equals native `fuel: on` exactly, trap points included), belong to 8.Direct, the only consumer, scheduled last. Nothing in 8.IR2's slices depends on it.
* The segment map is tied to `COST_TABLE_VERSION` and the code generator version; a change to either regenerates it (it is computed, never stored in a program).

### 7.4 Cost table v3 (region-entry charging): evaluation and recommendation

**The proposal** (`fuel-calibration.md` 5b): change the meter to charge as wasmi does, at region entry (function, `loop` header, `if` then, `else`), the whole static cost of the region, with wasmi's default operator prices (calls 1, `return`/`nop`/`drop` 0), so that native units and wasmi fuel agree to within the replay gap without calibration.

**What the measurements say** [R `fuel-calibration.md` 5a, 5b; one machine, wasmi 2.0.3, 37 programs]:

* Agreement it would buy: the replay of wasmi's rule predicts wasmi fuel within 1 % on 29 of 37 programs, worst 7.9 % (`k_int`, unexplained 8 fuel per iteration).
* What it costs: units over-charge early exits by the tail: median 24 %, up to 54 % of wasmi's fuel on the corpus; every D-48 number moves **up** (D-55: the owner accepts movement, preferably down).
* What exists without it: D-63 point 3 already chose "enforce in each engine's own units, report converted units with the calibration error", with the one-sided guarantee "a program that fits fuel F on the interpreter uses at most about 1.05 x F common units", and says "no cost table v3".

**Analysis against the IR2 goals (performance and safety):**

| Criterion | v2 (table 2) | v3 |
|---|---|---|
| Native `fuel: on` speed | unchanged (1.42-1.86x geomean overhead measured [R D-50 amendment, BA-2b2r2-09]) | charges once per region instead of per segment: possibly fewer counter updates, possibly faster [M]; not measured |
| Agreement with wasmi | calibration, ~14 % typical, ~45 % worst, safe one-sided bound | within ~1-8 % without calibration, for wasmi 2.0.3 |
| Stability of the unit | defined by our own table over operators; changes only when we change the table or the code generator | defined by wasmi's translator structure (which regions it opens, the `if` without `else` site, constant-condition `if` [R 5a.2]); a wasmi upgrade can move it, so "no calibration" becomes "re-verify per wasmi version", which is calibration by another name |
| What the unit describes | executed work (with segment granularity) | executed work plus statically skipped work in early-exit regions; a program can lower its units by restructuring code without doing less work |
| Backends without Wasm (8.Direct, `micro`) | segment map of the canonical lowering (7.3) | must reproduce Wasm structuring regions (Beyond Relooper's `loop`/`if`/`else` nesting) inside a C or native backend: the IR would have to carry Wasm's structure |
| This wave's gate | identical fuel (PG-1) holds | impossible by definition (every number moves); would need its own differential and its own re-recorded `RECORDED` table |

**Recommendation (by D-63's criterion: predictable for programmers and models):** do **not** adopt v3 in 8.IR2. Keep D-63 point 3 as decided. Two reasons dominate: v3 ties the common unit to one interpreter's internal structure (less predictable over time, not more), and it cannot share a slice with the "identical fuel" migration gate. Instead, in slice S8 (optional, OxiPerf only), add a meter mode `region` behind a flag that implements v3 exactly as 5b describes, and measure two numbers on GitHub runners and on the night machine: native `fuel: on` overhead with `region` against `segment`, and agreement with wasmi per program. If `region` is both faster natively and within a few percent of wasmi, the owner has a measured case for a v3 decision later; nothing in v2 has to change for it (the meter stays a separate pass). This was question **Q-IR2-1** (D-65 proposes v3 for this wave, D-63 point 3 says no); lead decision 2026-12-12: no v3 in this wave, only the OxiPerf measurement mode of S8 (D-63 criterion, pending owner).

A cheaper idea to measure in the same slice: the **tail** (wasmi charges skipped operators) comes from code after an early exit inside one region. The code generator could place the code after a loop-condition `br_if` exit into its own region when it is large, lowering wasmi fuel (and the calibration spread) without changing D-48 units or engines. Whether this is worth anything is unknown [M].

---

## 8. Verifier rules

The v2 verifier keeps every v1 check (`ir.md` section 5) and its guarantees: it never panics on any input (a pre-pass checks every id, target and the canonical numbering first), types nest at most 64 levels, dominators by Cooper-Harvey-Kennedy over reverse postorder. Every rule below has a stable id; the verifier reports `VerifyError { rule, func, block, inst, msg }` so tests and bug reports can name the rule. Rules marked **(O)** run at `VerifyLevel::Ownership` only; **(P)** only in the pre-split form; **(S)** only in the split form.

### 8.1 Structure, types, values (v1 kept, v2 additions marked new)

| Rule | Check |
|---|---|
| V-STRUCT-1..n | all v1 structural checks: unique names, existing symbols, canonical numbering, entry block without parameters, block argument counts and types, `ret` matches results, switch keys fit, constants fit (v1 `ir.md` 5) |
| V-TYPE-1 (new) | `Ty::Cap(I)`: `I` is `host:<name>@<N>` and names a granted interface when verified with interfaces. `cap I` may be a value, a block parameter, a parameter or result of any function, a struct, closure-env or union-variant field, a global, and an array element (`[cap I]`, also via `array.new`, which zero-fills to `cap.none`). There is no `Opt(cap)`: source `Log | null` is boxed as in v1 |
| V-TYPE-2 (new) | `Ty::Refined(T, facts)` appears only as the type of a **`refine` result** or of a **block parameter** of the split form (every other instruction result, including `const`, `null`, `add`, loads and calls, has an unrefined type, so no fact can enter without F-1 or J1b; R10-01) (never nested in another type, never in a declaration, global, import, function signature or function-parameter `ValueInfo`); `T` is not itself `Refined`; integer facts only on integers, `InBounds` only on `i32`, `NonNull` only on a managed `T?`; every `ValueId` in a fact is in range (id pre-pass), dominates the value that carries the fact, and has a fitting type (`InBounds` operand `[T]` or `str`; a comparison operand's **base** type equals the refined value's base type, so a refined integer may be compared with); every **constant** operand of an integer fact must fit the base type (`int_fits(base(T), c)`, the check v1 applies to constants and switch keys [R `verify.rs` `int_fits`]), so `lt(2147483648)` on an `i32` is rejected and F-9's "`x < n` implies `x + 1` fits" holds (R5-02) |
| V-TYPE-3 (new) | subtyping by erasure and by fact sets: `T!{F1} <: T!{F2}` when `F2 ⊆ F1`, and `T!{F} <: T`; a base-typed value is accepted where a refined type is required only if it is a constant satisfying every fact (J0). Facts still have to be available where the value is used (F-6) |
| V-TYPE-4 (new) | type attribute `#leaf` recomputed (no managed field reachable) and must match; `#acyclic` checked as in v1 |
| V-SSA-1 | every value defined once, definition dominates every use (v1) |
| V-CFG-1 | every block target exists, argument count and types match (v1) |
| V-CFG-2 (new) | no edge enters the entry block |
| V-CFG-3 (new, S) | the reachable CFG is reducible (DJ-graph test or the RPO back-edge test with dominance: every retreating edge goes to a dominator) |
| V-ATTR-1 | unknown attributes preserved (v1) |
| V-ATTR-2 (new) | `#effects(...)` on a function, when present, is a superset of the computed effects (3.6); a function attribute can only promise less than the truth by being absent |
| V-ATTR-3 (new) | `#final` on a field is recomputed: the field is written only by `setfield.init` (and, for closure envs, by `closure.new`), **at most once per object** (R3-01: `check_init` [R `verify.rs`] today allows a second `setfield.init` of the same field in the allocating block; v2 rejects a second `setfield.init` of the same `(object, field)` for every field, managed or not, and requires all of an object's `setfield.init`s to come before any other use of it); any non-init `setfield`, `setfield.swap` or `getfield.take` of that field anywhere in the module removes `#final` |

### 8.2 Instructions (new and changed)

| Rule | Check |
|---|---|
| V-OP-TAKE | `getfield.take T.f o`: `f` is a **nullable managed** field of a struct or closure env (never a union variant field, never a non-null field, never a `cap` field: caps are flat unmanaged values (`is_flat`) and are read with `getfield`) |
| V-OP-SWAP | `setfield.swap T.f o, v`: `f` a managed field of a struct or closure env (never a union variant field), `v` has the field type, result has the field type |
| V-OP-REFINE | `refine x {facts}`: result type is `Refined(base(ty(x)), facts)` with **only the new facts** (it never copies `x`'s facts; those are premises, checked for availability, R2-01); the base type is unchanged (a `refine` never changes `T?` into `T`; `unopt` does that); only in the split form; justification rules F-1..F-4 |
| V-OP-ASSERT | `assert.fact x {facts}`: `x` is a refined value carrying at least those facts; only in modules with `#check_facts` |
| V-OP-ASYNCNEW (P) | `async.new @f(args)`: `@f` exists, has `#async(R)` and declares exactly `R` as its result (`void` for none); argument count and types match `@f`'s parameters; the result type is `ref OxPend_N` for a declared struct whose fields are exactly `{ poll: fn() -> i32, cancel: fn() -> void, take: fn() -> R }` (the lowering numbers these types [R `async_types.rs`], so the verifier checks the shape, not the name). Ownership: managed arguments are **borrowed** by `async.new` (the starter it stands for retains each one into the frame, matching A-7's `own` parameters of the body); the result is owned (count 1). Effects: ALLOC, TRAP (out of memory), RC, WRITE_HEAP on the new frame, `clobbers` empty |
| V-OP-HOST (changed) | a call of a host import: the first parameter of the import's signature is `cap I` with `I` the import's module; plus the v1 typed-boundary rules (`host::verify_imports`), extended so that an import parameter may be `cap I` (today's parameter check accepts scalars, `str`, `[u8]` and `fn` [R `verify.rs` import parameter kinds], and `Ty::Cap` is not a scalar there). The IDL records and enums that the G2 wave adds for typed isolate failures (`IsolateFailed`) lower through `host::import_sig` to the same flat typed boundary; v2 adds nothing for them beyond `cap` on the first parameter |
| V-OP-SELECT (changed) | `select c, a, b` accepts two `cap I` operands of the same interface besides scalars (today it accepts scalars only [R `verify.rs` `Select`], and `Ty::Cap` is not a scalar); `null`, `is_null`, `opt`, `unopt` stay managed-only (caps have no nullable form) |
| V-OP-CAPNONE (new) | `cap.none`: no operands, one result of type `cap I` (with `I` naming a granted interface when verified with interfaces, as V-TYPE-1); no effects |

### 8.3 Capabilities

| Rule | Check |
|---|---|
| C-1 | a value of type `cap I` is defined only as: a function parameter, a block parameter, the result of a `call`/`call_closure` whose signature returns it, `getfield` of a field of that type, `global.get` of a global of that type, `array.get`/`array.pop` of a `[cap I]`, a closure-env capture field, `select` of two caps of the same interface (V-OP-SELECT), or `cap.none`. Caps carry no facts |
| C-2 | no instruction produces a `cap` from a non-`cap` operand or from a cap of another interface (no `conv`, `bitcast`, `const`, arithmetic); `null`, `is_null`, `opt`, `unopt` never apply to caps |
| C-3 | a `cap` value is never an operand of arithmetic, ordering comparison or conversion; `eq`/`ne` only between two caps of the same interface |
| C-4 | entry points with `cap` parameters (`main`, `@host` exports that receive handles, isolate/capsule entry points, server connection entries) are exactly those the lowering's `needs` checks accept (`OXS-E0400`, `OXS-E0402`), which stay authoritative for the interfaces; with the server wave (G3: isolate entries, `Conn` moved into a connection isolate) a moved connection is a `cap` (or handle) parameter of the entry function, nothing more |

### 8.4 Ownership (O)

| Rule | Check |
|---|---|
| O-1 | the static owned-count model of `ir.md` section 4 holds: **every use of a managed value**, including `retain` and non-consuming uses, requires it to be alive: `c >= 1`, or a borrowed function parameter, or protected under O-2/O-4b, or an immortal root (`str.const`, `null`, `uninit`) (R4-02, as `ir.md` 4 states); consuming uses need `c >= 1`; `release` needs `c >= 1`; at every join all incoming counts agree; at `ret` and `cancelled` all counts are 0; trap paths exempt |
| O-2 | borrowed values (`getfield`, `array.get`, `global.get`, `borrow` block parameters) that are **not** covered by O-4b are used only while protected: no intervening operation whose **`frees`** set (3.6) can reach the borrowed object's type or that writes the field it was read from, and no `await` (P). `is_unique` and `clone` do not end such a borrow (they free nothing, R6-01/R6-02); they stay barriers for the cursor rule O-3 and for RC elision. `str.const`, `null` and `uninit` are immortal roots without counts and are always protected (`uninit` may still not reach a `borrow` block parameter, O-3) |
| O-3 | `borrow` block parameter rules 1-3 of `ir.md` 4 (cursors), unchanged, using the **`invalidates_borrow`** predicate of 3.6 (`dangerous` plus `is_unique` on the same type or any `fn`, as in v1) |
| O-4 | a call operand that the callee only borrows and that the call can clobber (callee summary's `frees` set reaches the operand's type; for a `fn` operand that is `TOP`, i.e. any clobbering callee) must have its own count, unless it is a borrowed function parameter (BA-P2d-01/02 rule). Exception O-4b below |
| O-4b | **`#final` chains are alive while their root is** (R5-01: for every use, not only calls). A *root* is a value this function holds with an owned count, or a borrowed function parameter. A value loaded by `getfield` from a `#final` field (V-ATTR-3) of a root, or of a value already covered by this rule, is *covered*, transitively along chains of `#final` fields (`opt`/`unopt`/`refine` aliases belong to the same chain, O-6). A covered value is alive at **any** use (a non-consuming use, `retain`, a field read or write through it, a **borrowed** call argument; a consuming use still needs its own count, O-1), across any clobbering operation, provided at that use: the root is a borrowed function parameter, or the root's count in the O-1 dataflow is `c >= 1`, and `c >= k + 1` at a call that consumes the root in `k` positions; and no `await` lies between the load and the use (P; A-2 forbids it anyway). Soundness: nobody but this function can drop its count on the root (and the caller keeps a borrowed parameter alive for the whole call), so the root is not freed; each `#final` link is set once and never overwritten, so each object on the chain keeps the next one alive. Examples: in `async.spawn_poll` [R `async_types.rs` `spawn_thunks`], `p` (from borrowed `e`, field `Env.p`) is used by `getfield OxPend.take` after a `call_closure`, and `sc` (`Env.sc`) by `getfield Scope.wid` after the `oxi_sched_wake` import: both covered. Writing a non-`#final` field of a covered object (`setfield OxTask.val tc, ...`) is a use of `tc`, also covered |
| O-5 | `getfield.take` result has count 1; `setfield.swap` consumes `v` and its result has count 1 |
| O-6 | `refine`, `opt`, `unopt` are aliases: they share the root's count |
| O-7 | `is_unique` operand is a non-null reference with `c >= 1` or protected |

### 8.5 Async (pre-split and split)

| Rule | Check |
|---|---|
| A-1 (P) | `await` and `cancelled` appear only in functions with `#async(R)` |
| A-2 (P, O) | no borrowed value (O-2 or O-4b class, `borrow` block parameters included) is live across an `await`; only owned values, scalars, caps and immortal roots (`str.const`, `null`, `uninit`, which are rematerialised after the resume) may be |
| A-3 (P) | `await` sites are numbered `1..k` without gaps or duplicates within a function (site 0 is the start state) |
| A-4 (P) | every managed value in `on` is alive at the `await` in the sense of O-1/O-2/O-4b (owned with `c >= 1`, or protected); a value that is also live across the `await` must be owned (A-2) |
| A-10 (P) | the `resume` and `cancel` targets of an `await` carry no block arguments (values reach them through liveness; the split adds the block parameters it needs, 5.3 1b), so `X_k` is exactly the live-in sets of the two targets (R3-07) |
| A-5 (P) | every path from an `await`'s `cancel` target ends in `cancelled` or `trap`, never in `ret`; every path from the function entry or a `resume` target ends in `ret` or `trap` or reaches an `await`, never `cancelled` |
| A-6 (P, O) | at `cancelled` all owned counts are 0 (O-1 applied to cancel paths) |
| A-7 (P) | every managed parameter of a `#async` function is `own` |
| A-8 (P) | no `borrow` block parameter on the header of a loop that contains an `await` (5.3 item 4) |
| A-9 (P) | an `#async(R)` function is never the callee of `call`, or the target of `closure.new`; it is reached only through `async.new` |
| V-ASYNC-1 (S) | no `await`, `cancelled`, `async.new` or `#async(R)` attribute remains; `#async_poll` functions have the signature `(ref AF_f) -> i32` |
| V-ASYNC-2 (S) | `#uncharged(...)` is preserved metadata, as in v1: names of existing blocks of `#async_poll` functions; nothing in v2 gives it a meaning (7.2) |

### 8.6 Facts

| Rule | Check |
|---|---|
| F-1 | every fact of a `refine` has one justification: a constant (J0), an edge (J1) or a derivation (J3, which includes carrying over an available fact of the operand); a J3 fact may use as premises facts of the same `refine` justified by J1 and facts of its operands, which must be available (F-6); a refined block parameter (J1b) is justified by its incoming arguments (every edge checked, fact-set subtyping) |
| F-2 (J1) | the `refine` is in a block with exactly one predecessor edge; that edge is the `then` or `els` edge of a `br_if` whose condition is a `cmp` or `is_null` with operands `{x, operand}`, and the fact matches the comparison and the edge's polarity |
| F-4 (J3) | each derived fact follows from facts available at the `refine` by one rule of the fixed set in 6.2, with all premises valid (F-6) at that point, including length snapshots (`n = array.len a` is a premise only while no RESIZE on `a`'s type can have run since it was computed, 6.3) |
| F-6 | at every use that relies on a fact (an `array.get/set` or `str.byte` index, `unopt`, an `add` whose overflow test is omitted, a J3 premise, a branch argument passed to a refined block parameter, a backend reading the type), the fact is available: for `InBounds` on an array and for length snapshots, the type of the array is not resized in the innermost loop containing both the fact's definition and the use (or in the function, if no loop contains both), 6.3; all other facts never become stale |
| F-7 | backends rely only on facts carried by the operand's type at the use; there is no side table of facts |
| F-9 | an `add x, c` (or `sub`/`mul` later, by the same pattern) may have its overflow test omitted by a backend only if `no_overflow(f, inst)` holds, a verifier function shared with the backends: `c` is a constant with `0 <= c <= 1` and `x` carries `lt(n)` with `n` of the same type, available at the `add` (F-6). The backend calls the same function; there is no side table |

### 8.7 Slots (checked by `slotcheck`, section 4.6; not part of `verify`)

| Rule | Check |
|---|---|
| S-1 | every `Slot` and `Tee` value has a slot of its class; parameters keep their own slots |
| S-2 | symbolic execution: every use of a `Slot` or `Tee` value that reads a slot (every use of a `Slot` value, every use after the first of a `Tee` value) reads a slot that holds exactly that value on every path |
| S-3 | block arguments then block parameters behave as a parallel move (Wasm) or as the backend's declared sequentialisation (C) |

### 8.8 Cost

The verifier is linear in instructions for 8.1-8.3 and 8.6 F-1..F-4 (J3 premises are looked up in a bounded neighbourhood, constant per fact); O-1..O-7 are the forward dataflow of `check_func` (today linear-ish; BA-P2d-03's cubic case was fixed by blaming all blocks per round [R]); F-6 needs one pass computing, per loop, the bit set of array types resized in it (`O(instructions + loops x array types)`, 6.3). Large-function tests (12 000 statements, 3000 cases, 300 awaits, 30 000 blocks) bound it [M: must stay within PG-8].

---

## 9. Text form `oxiir 2`, reading `oxiir 1`, migration

### 9.1 Grammar changes (additions to `ir.md` section 2)

```text
File       = "oxiir" ( "1" | "2" ) Module-header { Decl } ;
Ty         = ... | "cap" Interface | Ty "!" "{" Fact { "," Fact } "}" ;   (* "!{..}" only on value types, V-TYPE-2 *)
Interface  = STRING ;                                   (* "host:log@1" *)
Fact       = ("lt"|"le"|"ge"|"gt"|"ne") "(" Operand ")" | "inbounds" "(" Val ")" | "nonnull" ;   (* nothing else in 8.IR2, 6.8 *)
Operand    = Val | INT ;
Inst       = ... | Result "=" "getfield.take" FieldRef Val
                 | Result "=" "setfield.swap" FieldRef Val "," Val
                 | Result "=" "refine" Val "{" Fact { "," Fact } "}"
                 | "assert.fact" Val "{" Fact { "," Fact } "}"
                 | Result "=" "async.new" "@"name "(" [ Val { "," Val } ] ")"
                 | Result "=" "cap.none" ;
Terminator = ... | "await" INT "[" [ Val { "," Val } ] "]" "," "resume" Target "," "cancel" Target
                 | "cancelled" ;
Func attrs = ... | "#async(" Ty ")" | "#form(presplit)" ;  (* module attribute #form(presplit|split), default split *)
(* #uncharged(label, ...) stays a function attribute, as in v1 output; there are no block attributes *)
```

Examples:

```text
export func @main(%log: cap "host:log@1") -> void { ... }
%i1: i32!{lt(%n), ge(0)} = refine %i {lt(%n), ge(0)}
%x: ref Node? = getfield.take AF_f.s3 %frame
await 2 [%pend], resume check2(), cancel cancel2()
```

### 9.2 Reading `oxiir 1`

The v2 parser accepts both headers. An `oxiir 1` file is parsed with the v1 grammar (no `cap`, no facts, no new instructions or terminators; a v2-only keyword in a v1 file is a parse error naming the version) and produces a v2 `Module` with: `#form(split)`; host handles typed `i32` as written. A v1 module is **verified at `Core` level with the capability rules relaxed** (`VerifyOptions::v1_compat = true`: C-1..C-4 and V-OP-HOST's `cap` requirement off) because v1 programs pass plain `i32` handles; it can be upgraded with `ir2::upgrade_caps(&mut Module, &[Interface])`, which retypes every function parameter, block parameter, field and value whose values flow only into host-handle positions (in `tests/programs/host.oxir` that is `main`'s parameters and the handle parameters of the other exported functions [R]), by a flow analysis over the whole module, and fails (leaving the module unchanged) if a handle is computed or mixed with other integers. The printer always writes `oxiir 2`. `parse(print(m)) == m` holds for v2 modules; for a v1 text `t`, `print(parse(t))` is the v2 text of the same module, and the v1 golden suite checks that `parse_v1(t)` and `parse(t)` give the same module modulo the form attribute.

### 9.3 Migration of the lowering, code generator and goldens

| Component | Change | Slice |
|---|---|---|
| `oxiscript-ir` types, printer, parser, verifier | new variants and rules; `check_func` moves into `verify.rs` (Ownership level); effect table | S1, S4 |
| `oxiscript-ir::opt` | uses the effect table instead of private lists (`CallGraphDrops` becomes the `frees` part of the call summaries, with the same contents); runs on pre-split and split forms; fact producers in the post-split pipeline (J0/J1 and `NonNull` in S5, J3 and `InBounds` in S7) | S4, S5, S6, S7 |
| `oxiscript-lower` | types host handles as `cap`; S6: async bodies become `@f__body` with `await`/`cancelled`, explicit cancel paths, static defers and `async.new`; the transform moves into `oxiscript-ir` (or `oxiscript-async`) as `split_async` | S1 (caps), S6 |
| `oxiscript-wasm` | `erase_caps` (S1); `layout::order` moved to the IR, `place_wasm` (S2); `assign_slots` replaces `localalloc.rs` (S3); `refine` erased, checks omitted on facts (S5, S7); `getfield.take`/`setfield.swap` lowered, IR origins recorded on emitted byte ranges for 8.Direct (S6) | S1, S2, S3, S5, S6, S7 |
| `oxiscript-runtime` | S1: `HandleTable` never issues handle 0 and rejects it (3.2, R4-01/R5-03); `abi.md` 5 reserves 0; nothing else in the runtime changes | S1 |
| `meter.rs`, `oxi-native` | unchanged (meter mode `region` only in S8, flag-gated) | S8 |
| goldens: `oxiscript-ir/tests/programs/*.oxir` | kept as `oxiir 1` files (they test v1 reading) and a second copy upgraded to `oxiir 2` | S1 |
| goldens: `oxiscript-lower/tests/golden/async_a3_twice.oxir` | unchanged until S6; re-blessed in S6 with the reason "pre-split form and mode slots: explicit cancel paths, spill at park, take at resume, shared frame slots" | S6 |
| goldens: `oxiscript-wasm/tests/golden` | unchanged through S2; re-blessed in S3 with the reason "IR slot assignment: same instructions, local indices renumbered, fewer declared locals"; every changed file checked by the alpha-equivalence normaliser (4.5) | S3 |
| `fuel_cost_t7.rs::RECORDED` | re-recorded in S3 (only lower numbers allowed, as F1 did [R `frames-f1.md` Fuel]) and S6 (async programs only, lower only) | S3, S6 |

Rule for every golden re-bless: the commit message and the slice note state the reason and the oracle that justifies it (byte equality, alpha-equivalence, or "results identical and fuel lower"); a golden is never re-blessed to make a test pass without a reason.

---

## 10. Testing and proof obligations

### 10.1 The differential harness `ir2_diff`

One harness, in `oxiscript-wasm/tests` (or a small `oxiscript-ir2-diff` test crate), compiles every corpus program twice, through the v1 path (kept behind `CompileOptions::pipeline = V1` until S7 ends; the v1 code is deleted only after the BAD ACTOR round) and the v2 path, at opt 0 and opt 1, targets `device`/`web`/`server`, plain and metered, and compares:

| Oracle | Used by slices |
|---|---|
| **byte equality** of the final linked Wasm | S1, S2 (against v1 `reuse_locals = false`), S4 |
| **alpha-equivalence** of every function body (instruction sequences equal after renaming local indices; declared locals of v2 `<=` v1) | S3 |
| **behaviour**: results, trap kinds, log lines, leak counts (debug runtime `stale_object` check and `live_objects` after `collect_cycles` + `deinit`), and fuel `v2 <= v1` per call, first call included | S3, S5, S6, S7 |
| frame values per function `<=` F1; async frame bytes `<=` A3/F2 | S3, S6 |
| **each engine against itself** (R3-10): v1 against v2 on wasmi (wasmi's own fuel), v1 against v2 on native `w2c2` with `fuel: on` (D-48 units), and on the D-48 reference meter; results identical across engines, but **units are never compared across engines** (they agree only within the calibration bound, D-63 point 3, 7.4) | every slice that changes Wasm (S3, S5, S6, S7) |

Every disagreement prints the function, the first differing instruction and the IR of both pipelines. The harness also runs over the generators of 10.3 with fixed seeds (at least 5000 programs per slice gate, D-65 / 8.Direct's figure).

### 10.2 Fuel and results obligations per kind of change

* **Representation change** (S1, S2, S4): byte-identical Wasm, therefore identical fuel and results on every engine. No re-bless.
* **Code generation change without new optimisation** (S3: slots): alpha-equivalent bodies; fuel lower by exactly the locals-entry term; results identical; the formula is checked per call and per counter, using each counter's own rule: for the native meter `sum over entered functions of (locals_entry_cost(d1) - locals_entry_cost(d2))` with `d = declared locals + 2` when the function has bulk-memory operators (`has_bulk` [R `meter.rs`]), else `d = declared locals`; for wasmi its own `ceil(locals / 8)` on the plain module. (The plain `ceil(locals/8)` form is off by one for bulk functions, which is why F1 stated a `+ 1` bound [R `frames-f1.md`].)
* **Optimisation** (S5, S6, S7; in S6 with the counted exception of lowering change L-1, Q-IR2-8; the baseline is the compiler after the 8.4 wave fixes): the 8.Perf equivalence rule [R `ir.md` 4 "Optimisation levels"]: same results, trap kinds, log lines and leak counts; fuel never higher per call, first call included; out-of-memory at the limit best effort (the owner's 2026-12-08 relaxation, unchanged).

D-65 says "identical results and fuel". This spec reads it as: identical where the change is a representation change, and "never higher, with every difference explained" where a slice deliberately changes generated code, exactly as F1 was accepted (`frames-f1.md` Fuel: "every number is equal or lower"). Lead decision 2026-12-12 on **Q-IR2-2**: yes (D-63 criterion, pending owner).

### 10.3 Generators

1. **Source-level generators already in the repository** keep running unchanged on both pipelines: `bad_actor_8l_fuzz.rs`, `bad_actor_link_fuzz.rs`, the cursor chain generator of 8.Perf.2d (`ba_p2d_generated_single_owner_chain_walks`, 29 statement kinds, the one that found BA-P2d-01) [R], `structured_roundtrip`.
2. **New: an async program generator** (`ir2_gen_async`): random compositions of `await` of async callees (shallow and past the 64-level window), `select` with 2-4 arms, `scope`/`tryScope` with spawns, `defer` in blocks, loops and select arms, `?` exits, cancellation by `t.cancel()`, scope exit and `select` loss, values of every kind live across awaits (scalars, strings, arrays, structs mutated after the await, classes, closures, `let x: T;`). Oracle: transcript and leak check identical between v1 and v2 split on wasmi. On w2c2 (`oxi-native`) only for generated programs that complete within the scheduler drain that `oxi_init` and every export perform (at most 64 task polls, no host operations, no chain past the 64-level window), because `oxi-native` has no scheduler pump yet [R `implementation-f2.md` §4]; the generator tags each program with that property. If the native pump (`oxi_glue_tick`, about 60 lines per F2 §4) lands first, the restriction is dropped. This is where 8.S4c-style bugs in the split would show.
3. **New: an IR-level generator of valid-by-construction modules** (`ir2_gen`), in the spirit of wasm-smith, whose modules always pass validation so the fuzzer exercises the compiler rather than the parser [L25]: random reducible CFGs with block parameters, scalar arithmetic in all overflow modes, managed values obeying the ownership model (generated with counts tracked), `refine` with correct and deliberately incorrect justifications (the latter must be rejected), loops that resize arrays. Csmith and YARPGen show what such generators find when the oracle is differential across compilers and optimisation levels: hundreds of bugs in mature compilers (Csmith: more than 325 reported; YARPGen: more than 220) [L23, L24]. Our oracle is v1 against v2 and opt 0 against opt 1 and wasmi against w2c2.
4. **Coverage-guided fuzz targets** (8.Fuzz project, cargo-fuzz with ASan): `oxir_parse` (text parser never panics; `print(parse(x))` round-trips), `oxir_verify` (verifier never panics, linear time on large inputs), `oxir_pipeline` (verify, opt, split, place, assign, `slotcheck`, codegen on `ir2_gen` modules; any internal error or `slotcheck` failure is a finding).

### 10.4 Mutation tests for the verifier

For each rule of section 8, a test takes a valid module and applies one mutation that must be rejected with that rule's id: drop a `release` (O-1), use a load-derived borrow after an `await` (A-2), move a `refine` to a block with two predecessors (F-2), insert an `array.push` between a bounds `refine` and its use (F-6), forge a `cap` from a constant (C-2), make a cancel path end in `ret` (A-5), give a block parameter the slot of a live value (S-2, via `slotcheck`). The existing v1 mutation tests (`Op::operands_mut` based) keep running.

### 10.5 Translation validation where it is cheap

| What | Validator | Cost |
|---|---|---|
| every pass, for RC | the Ownership verifier (O-1..O-7) on the pass output: a per-function check that the output obeys the model, which is the translation-validation stance (check each output, not the compiler) [L26, L27] | linear-ish, always on in tests |
| slot assignment | `slotcheck` [L10] | linear times live slots |
| facts | the verifier's F rules; `assert.fact` under `#check_facts` in fuzzing | local |
| `split_async` mode `slots` | Ownership verifier on the output + the async generator differential; a dedicated check that every value live across a site is stored before the park and reloaded on both the resume and cancel entries | linear |
| full semantic equivalence (Alive2-style SMT translation validation [L27]) | not proposed: our passes are mostly RC and layout transformations where the RC model and differential testing give more per unit of effort; Alive2's bounded SMT approach fits peephole rewrites on scalar code, so it is the right tool if an e-graph or ISLE-like rewrite layer is added later (Crocus does this for Cranelift's ISLE lowering rules [L28]) | high |

Proof obligations that stay paper arguments, reviewed by the BAD ACTOR round and written down in the slice notes: (1) the effect table is conservative for every op (3.6); (2) the kill table of 6.3 is complete with respect to the effect table; (3) the per-loop resize check of 6.3 is sound for length snapshots (a resize outside the innermost common loop cannot happen between definition and use without leaving that loop, which re-runs the snapshot); (4) the parallel-move argument for Wasm block arguments (4.4). A mechanised proof (CompCert, CakeML, Vellvm style [L29, L30, L31]) is out of scope (D-32: no budget for certification work); the vWasm/rWasm work shows that the provably-safe route for running Wasm natively is a verified or safe-language compiler from Wasm [L32], which is the argument for keeping untrusted code on the Wasm path and 8.Direct for trusted code, as 8.Direct already says.

---

## 11. Staged implementation plan

Each slice is one Gemini task (D-31) with a brief, a Claude review, and a gate that must be green before the next slice starts. Slices S1-S4 are pure plumbing with byte-identical output, so they can be reviewed quickly; S5-S7 carry the value. One Opus BAD ACTOR round covers the stage (D-65), after S7; S8 is optional. (Round 2 merged the old async slices S6/S7 into one and moved the segment map to 8.Direct.)

| Slice | Content | Gate | Size |
|---|---|---|---|
| **S1 Types and text** | `Ty::Cap`, `Ty::Refined`, new ops and terminators in `types.rs` (`#[non_exhaustive]`, no producer yet); printer/parser `oxiir 2`, reading `oxiir 1`; verifier rules V-TYPE-1..4, C-1..C-4, V-OP-* (including V-OP-CAPNONE, V-OP-SELECT), V-CFG-2; the `is_scalar()` audit of 3.2; **the runtime fix of `HandleTable` (0 rejected by `decode`; generation bump in `insert` when the encoding would be 0, full mask kept) and the `abi.md` 5 note, with the deterministic collision and opacity tests of 3.2 (R4-01, R5-03)**; lowering types host handles as `cap`; codegen erases `cap` through an `erase_caps` step before layout | byte-identical Wasm on the corpus (PG-1). Caveat found while writing this spec: the lowering names cells by the mangled field type (`Cell_i32`, `oxiscript-lower/src/types.rs` `cell_type`) and `modlayout.rs` gives every declared type its own id, so a handle-holding cell becomes a new type `Cell_cap...` next to an `i32` cell and the type-descriptor table grows. `erase_caps` must therefore merge exactly the types the v1 lowering **keys by a mangled type** when they become identical after erasure: `Cell_*` (`cell_type`), the nullable-scalar boxes `Nb_*` (`nullable_of`) [R `oxiscript-lower/src/types.rs`], and `OxPend_*`, `OxTask_*`, `OxScope_*`, and the root and spawn thunks with their `Env_*` that `async_types.rs` keys by those types (`root_thunks`, `spawn_thunks`) [R `oxiscript-lower/src/async_types.rs`]; never closure environments (`Env_*` get a fresh id per closure, `closure_env_type`, so v1 never shared them) and never user structs (`struct A { x: i32 }` and `struct B { x: Log }` stay two types). In S1 `Log | null` is lowered exactly as in v1 (a boxed `Nb_*` whose field becomes `cap`), and every v1 zero-fill or placeholder of a host value becomes `cap.none` (erased to the same `i32.const 0`), so S1 accepts every program v1 accepts (R3-04); only `DefKind::Host` values become `cap`, `DefKind::Handle` values stay `i32` (R3-11); if that proves awkward, the S1 oracle falls back to byte identity modulo the type-descriptor table and type ids (a normaliser), decided in S1's review; round trip of every golden in both versions; mutation tests for C and V-TYPE rules; `oxir_parse`, `oxir_verify` fuzz targets run 1 h each without findings; PG-8 | M |
| **S2 Placement in the IR** | `layout::order` moved from `cfg.rs` to the IR; `place_wasm` reproduces the peephole; codegen emits from `Place` with one local per `Slot` value | byte-identical function bodies against v1 with `reuse_locals = false` with `peephole.rs` still running, and zero peephole rewrites on IR-value locals (4.3), every corpus program, opt 0/1, all targets; PG-8 | M |
| **S3 Liveness and slots** | V-CFG-3 (reducibility, the precondition of the liveness algorithm) with its mutation test; `liveness`, `live_ranges`, `assign_slots`, `slotcheck`; remove `peephole.rs` and `localalloc.rs` from the default path (kept behind `pipeline = V1`); codegen temporaries (`temp32` etc.) become pseudo-values with one-instruction ranges | alpha-equivalence; fuel formula of 10.2 per call and per counter; frames `<=` F1 (PG-3); `slotcheck` clean on corpus and 5000 generated modules; `f1_frames.rs` shapes pass; PG-8 | L |
| **S4 Effect table and Ownership verifier** | `Effects`, call summaries; `opt` and cursor inference switched to the table; `check_func` moved into `verify` (Ownership level) and extended beyond cursors: V-ATTR-3 (`#final` recomputed) and aliveness (O-1) on every managed operand with the O-2/O-4b rules on every load (O-4b needs V-ATTR-3, so both start here, R10-02), not only on cursor webs as today [R `opt.rs` checks liveness only for borrowed block parameters and tracks borrows only when cursors exist]. **In S4 the new checks report, they do not decide**: the optimiser's skip decision stays v1's predicate, so no function changes its optimisation and the Wasm stays byte-identical; every function that violates only the new checks is listed in the S4 report (expected: only the shape that lowering change L-1 of S6 fixes; the index and derived-`equals` patterns are fixed in the current compiler beforehand; any other entry blocks S6) | byte-identical Wasm (the optimiser decisions must not change: the table must reproduce today's answers; any difference is either a bug in the table or a documented, reviewed fix of an old over-approximation with its own differential; the three barrier predicates must reproduce v1 exactly: `dangerous` (including the cycle-closing `array.push`, `array.pop` and `clone`), `invalidates_borrow` (`dangerous` plus `is_unique` on the same type or any `fn`) and `try_pair` (`dangerous` plus every `is_unique`); call summaries must equal `CallGraphDrops`); every-variant test; effect miscompilation tests; V-ATTR-2 (`#effects` superset) with its mutation test; PG-8 | M |
| **S5 Facts core** | `refine` (split form only), `fact_operands` accessors and `renumber` over value types; producers in the post-split `opt` for J0/J1 (integer facts, `NonNull`) and J1b; F-rules in the verifier; backends omit `unopt` null tests on `NonNull`; `#check_facts` and `assert.fact` | behaviour differential (10.1) + fuel never higher; mutation tests for every F-rule (a `refine` that would inherit a fact, a refined block parameter fed by a weaker fact, a stale fact id after `renumber`); fact report (count of checks removed); PG-8 | M |
| **S6 Async in the IR** | lowering: `@f__body` with `await`/`cancelled`, explicit cancel paths, static defers (no `defers` stack), `async.new`; `split_async` in the IR crate, one mode (`slots`: alias-class roots, one moved count plus surrender/re-acquire of `c - 1`, `getfield.take` at resume, greedy frame slots, parameters taken at entry, `state = -2` after the `-1`/`-2` dispatch in cancel, one starter per body); the code generator records IR origins on emitted byte ranges (for 8.Direct, 7.3); rules A-1..A-10, V-ASYNC-1 (and V-ASYNC-2 as preserved metadata); O-4b and V-ATTR-3 (report-only since S4) become mandatory with the rest of the Ownership verifier; **lowering change L-1** (below); Ownership verifier mandatory on every function (no skip); opt on async bodies. The v1 async path stays behind `pipeline = V1` for the differential | the S4 report of new-check violations is empty after L-1 (and contains nothing from the index or derived-`equals` patterns, fixed beforehand) (a test lowers the nested and recursive struct writes of `bad_actor_8l.rs`, `bad_actor_8l_robust.rs` and a recursive `struct N { c: N \| null; v: i32 }` with `b.n.c.v = 1`, and verifies them at Ownership level); behaviour differential: v1 against v2 on every async test program and the async generator on wasmi, and on w2c2 within the drain restriction of 10.3; fuel never higher per call (baseline: the compiler after the 8.4 wave fixes) except the L-1 pairs, counted and reported; regression test for L-1; PG-4 (skips 0), PG-5, PG-6, PG-7 reported; async golden re-blessed with the reason "pre-split form and mode slots"; PG-8 on the 300-await shape; IR-origin records cover every byte of every program function body (a test walks them) | L |
| **S7 Bounds facts** | J3 derivation, `InBounds` (arrays and strings) and length snapshots with the per-loop resize check (6.3), F-9 overflow elision; no hoisting, no versioning on the Wasm path (6.5) | behaviour differential, fuel never higher; PG-9 report on AWFY loops and `matmul`; mutation tests: a `push` in the loop, a snapshot taken before a resize, an index refined against another array's length; PG-8 | M |
| **BAD ACTOR** (Opus, D-65) | attack: wrong facts that pass the verifier, borrows across awaits, cancel paths that leak or double-free, slot clobbering, capability forging, verifier DoS, fuel differences between v1 and v2 | findings fixed, each a regression test | — |
| **S8 (optional) meter mode `region`** | v3 as a flag-gated meter mode for OxiPerf only; codegen tail-region experiment | measurements only: native overhead `region` vs `segment`, agreement with wasmi per program; numbers go to Q-IR2-1 | S |

**Lowering changes before Ownership becomes mandatory (in S6).** S4 runs the extended Ownership checks in report-only mode on the corpus; S6 makes them mandatory, so every lowering shape they reject must be fixed first. One is an 8.IR2 slice item (L-1); two are pre-existing bugs fixed beforehand; the S4 report must show no other violation (any other entry blocks S6 and goes to the lead):

* **L-1: recursive copy-on-write field writes** (R6-02, R7-01). `cow_with` [R `oxiscript-lower/src/place.rs`] reloads the field through the parent `pv` in `cow_ok`. When the field's type can reach the parent's type (a recursive struct such as `struct N { c: N | null; v: i32 }` in `b.n.c.v = 1`; because a `fn` reaches `TOP` in the type graph, this also triggers when the inner struct holds a closure or a class that can reach the outer type), the copy branch's `setfield P.f pv, c` may, by the type-level `frees`, free `pv`'s type, so the reload is rejected although at run time `pv` is held by its parent. Fix: only when `pv` is **borrowed** (not when the parent is an SSA local, where `place_unique` already yields an owned value), and only for such a reaching hop, the lowering emits `retain pv` before the sequence and pushes `pv` onto `Fx::held`, so `finish_place` releases it **after `place_write` has finished** with the reloaded value and everything borrowed from it (the three callers of `place_write`, `assign`, `update_expr` and `mutating_call`, already bracket it with `held` and `finish_place` [R `place.rs`, `call.rs`]). Releasing `pv` right after its last use would end the borrow of the reloaded child before the final `setfield` (R7-01). Cost: one retain/release pair per borrowed reaching hop.
* **Pre-existing lowering bugs fixed before 8.IR2 starts** (R7-02, R8-01, R8-02): two patterns that the extended checks reject are bugs in **today's** compiler, and the 8.4 wave BAD ACTOR round fixes them in `oxiscript-lower`, with regression tests, before 8.IR2 starts (BA-W items, `docs/stages/8.4/bad-actor-wave.md` on branch `wave-merge` when it lands): index expressions whose index lowering released the base before the `array.get` (`expr.rs` `index_expr`, `make().xs[arr.length - 1]`), and derived `equals`/`hash` passing uncounted field and element loads to user methods (`derive.rs`). This spec does not redesign them: the v2 lowering keeps the fixed behaviour, and the S4 report must show no violation from these patterns. **The fuel baseline of every 8.IR2 gate is the compiler after those fixes**, so any retain/release pairs they add are not an 8.IR2 fuel exception.

L-1 adds retain/release pairs only where the verifier would otherwise reject the function; this is the one class of fuel increase S6 may have, counted and reported per program (question **Q-IR2-8**).

Order constraints: S2 before S3 (S3's oracle needs S2's placement); S4 before S5 and S6 (facts and async need the effect table and the Ownership verifier); S5 before S7 (bounds facts reuse S5's fact machinery). S1 can run in parallel with S2. Each brief tells the implementer the exact oracle and that a golden may only be re-blessed with the stated reason.

Time rule for implementers: no cargo builds or tests 02:00-05:30 on the owner's machine (night measurements); GitHub CI runs the gates.

---

## 12. Risks and open questions

Each item has a recommendation judged by the owner's criterion D-63: what is predictable and convenient for LLMs and programmers.

### 12.1 Open questions for the owner

Status of every row below: **lead decision 2026-12-12, D-63 criterion, pending owner** (the lead adopted each recommendation as written; the owner has not objected). After round 2, Q-IR2-5 and Q-IR2-7 are moot for 8.IR2 because trap anticipation was deferred (6.8).

| Id | Question | Recommendation | Why (D-63) |
|---|---|---|---|
| **Q-IR2-1** | Cost table v3 in this wave? D-65 proposes it; D-63 point 3 (same day) says "no cost table v3". | **No v3 in 8.IR2.** Keep D-63 point 3. Measure v3 as an OxiPerf-only meter mode (S8) and decide later with numbers. | A unit defined by our own operator table is explainable in one sentence and stable across interpreter upgrades; a unit defined by wasmi's region structure moves when wasmi changes and charges for code that did not run. Predictability wins (section 7.4). |
| **Q-IR2-2** | Does "identical fuel" (D-65 gate) allow the F1-style "never higher, difference explained" for the slot-assignment slice and the async optimisation? | **Yes**: byte-identical for representation slices, "never higher with the difference explained" for slices that deliberately improve code, as accepted for F1. | Programmers see fuel only go down, with a recorded reason; the strict check still exists where nothing should change. |
| **Q-IR2-3** | Make the Ownership verifier mandatory (a function the RC model cannot explain becomes a compiler error instead of being left unoptimised)? | **Yes, from S6.** Until then keep the counted skip. | A compiler that silently skips optimisation for code it does not understand surprises people ("why is my async code slow?"); an internal error found in our own tests is fixed once. |
| **Q-IR2-4** | Capability types in the IR (`cap host:log@1` instead of `i32`)? | **Yes** (S1). | No change for programmers (source code is unchanged); a whole class of host-handle confusion becomes impossible to compile, and bug shapes can follow capabilities. |
| **Q-IR2-5** | Trap anticipation (moving a bounds trap before a loop)? | **Deferred to 8.Perf** (round 2): two review rounds found it unsound (empty loops, hazards after the access, non-terminating inner loops) and fuel-increasing on one-iteration loops; 6.8 states the gate for bringing it back. | A removed check that cannot fail is easy to explain; a moved trap is not. |
| **Q-IR2-7** | Extend the opt-level equivalence rule to "opt 1 may reach its own outcome where opt 0 ran out of fuel first"? | **Moot for 8.IR2** (trap anticipation deferred); kept for 8.Perf, lead decision yes recorded, pending owner. | — |
| **Q-IR2-8** | Accept slightly higher fuel (one retain/release pair per occurrence) for recursive nested struct writes (L-1), so that every function passes the mandatory Ownership verifier from S6 (section 11)? (The derived `equals`/`hash` and index fixes are made in the current compiler before 8.IR2 and are part of its fuel baseline.) | **Yes.** The alternative is to keep an unverified skip for those functions, which reopens the class of silent RC bugs the verifier exists to stop. A precise alias argument that would avoid the pair is an 8.Perf item. | A rare, named construct costs a little more, every function is checked. |
| **Q-IR2-6** | Affine capabilities (a channel end moved into an isolate cannot be used afterwards, checked in the IR rather than by the host answering Denied)? | **Not now.** Keep the host rule; revisit when 8.4 part 2 adds resources (D-62). | The source checker already enforces moves for `Task`; doubling the rule in the IR adds little until resources (own/borrow handles) exist. |

### 12.2 Risks

| Risk | Effect | Mitigation / recommendation |
|---|---|---|
| S2's byte-identical placement is harder than it looks (the byte peephole sees code the IR does not: codegen temporaries, helper sequences) | S2 stalls | Already built into the plan (4.3, S2 gate): the byte peephole keeps running in S2 for codegen temporaries, and the oracle stays byte identity plus "zero peephole rewrites on IR-value locals". If temporaries resist the S3 pseudo-value treatment, a temporaries-only byte pass stays after S3, documented in S3's review; the S3 oracle (alpha-equivalence) is unaffected. |
| The effect table reproduces today's answers only approximately (S4) | opt decisions change, byte-identity fails | That is the point of S4's gate: each difference is either a bug (fix) or a reviewed improvement with its own differential; never accept "close enough". |
| Explicit cancel paths make async IR larger | compile time and code size up | PG-7 and PG-8 measure it; the cancel paths replace the generated `__cancel` code, which already exists, so the net size is expected to be similar [M]. |
| Spill-at-park changes when values are released (a value homed today lives until the frame dies; in mode `slots` it dies at its last use) | earlier destruction: `deinit` timing and leak counts could differ; out-of-memory behaviour near the limit differs | Behaviour differential with leak checks; earlier release only lowers peak memory; out-of-memory near the limit is already best effort (owner 2026-12-08). OxiScript classes have no destructor hook that ordinary code can observe; destruction is observable through the `deinit` of handle classes generated by `oxi-bindgen` for linked Rust crates (8.N [R `grammar.md` 8.N section]), through host resources released with their last reference (closures held by the host, operation cells), and through the leak and live-object counts the tests read. The differential compares the log and those counts, so any change is visible and must be reviewed (AS-16 originally promised "until its last use", so mode `slots` restores the spec rule). |
| A wrong fact passes the verifier (verifier bug) | wrong results on Wasm, memory unsafety on 8.Direct | facts are few and local; `#check_facts` runs `assert.fact` in every fuzz campaign; BAD ACTOR targets it; 8.Direct keeps the Wasm path for untrusted code (8.Direct security). |
| Two pipelines during migration (v1 path kept behind a flag) | maintenance cost | v1 path deleted right after the BAD ACTOR round; no new feature lands on v1 after S1. |
| Gemini implementers re-bless goldens to get green | silent behaviour change | every brief states the oracle; Claude review rejects any re-bless without the stated reason; byte-identity slices have no goldens to re-bless. |
| Compile time of liveness and colouring on huge generated functions | `oxi run` slower, playground slower | two-pass liveness and dominance-order colouring are near-linear; PG-8 gate on the 12 000-statement and 300-await shapes. |
| Async frame slots typed by exact `Ty` share little in practice | PG-6 small | acceptable; a later "any managed reference" slot class needs the collector to trace by the child's header and is a separate decision [M first]. |

---

## 13. Survey: what each line of work contributed

Short notes on the state of the art read for this spec; the full list with URLs is section 15. The notes say what v2 takes and what it deliberately does not take.

* **SSA form: block arguments versus phis.** Appel's observation that SSA is functional programming (a φ is a parameter of the block seen as a function) [L1] and Kelsey's CPS/SSA correspondence [L2] are the theory behind block parameters; CLIF has no phi instructions and uses block parameters, with every SSA value either a block parameter or an instruction result [L8]; MLIR's regions contain "a CFG of blocks with arguments" [L5]. v1 already chose block parameters; v2 keeps them because the ownership rule "an owned block parameter consumes its argument" is a function-call rule. *Not taken:* MLIR's nested regions and dialect system [L5]: one fixed IR with a fixed op set is easier for our verifier, our LLM implementers and our goal of a small trusted base.
* **Sea of nodes and its retreat.** Click and Paleczny's graph IR [L3] and Graal's graph IR [L4] float pure nodes; V8's Turbofan used it for a decade and replaced it with the CFG IR Turboshaft (2025): effect-heavy code pins most nodes anyway, the separate effect chain caused bugs, and the CFG halved compile time and cut cache misses about 3x [L6]. Cranelift's aegraph keeps a CFG "skeleton" of effectful instructions and floats only pure values inside the optimiser, with eager rewriting at insertion and no saturation; it reports about 2 % faster code than the classical pipeline for 7-8 % more compile time, and that the multi-version (union node) part contributes little (~0.1 %) [L9]. v2: CFG storage form, effect table that would allow an aegraph-style pass later.
* **E-graphs and rewrite DSLs.** egg's rebuilding and e-class analyses made equality saturation practical [L33]; egglog unifies it with Datalog [L34]; ISLE compiles typed term-rewriting rules to Rust and lets rules be checked for overlap and, with Crocus, verified against SMT semantics [L35, L28]. v2 does not adopt a rewrite engine (determinism, compile-time budget, P-9); the effect table and verified facts are the preconditions for a law-guarded rewrite layer (D-49) later in 8.Lab.
* **Ownership in the IR.** Swift's OSSA attaches ownership to value-operand edges and verifies that every owned value is consumed exactly once on every path, borrows stay inside their scopes, and interior pointers stay within the base's lifetime [L7]. Lean 4's IR (Counting Immutable Beans) introduced borrowed parameters with an inference heuristic and `reset`/`reuse` for in-place updates of unshared values [L11]; Perceus makes reference counting precise and garbage-free, with drop specialisation, dup/drop fusion and reuse tokens [L12]; FP² defines a statically checked fully-in-place fragment [L14]; borrow inference with lifetimes (Brandon et al., OOPSLA 2026, read in full for the optimisation survey) removes more RC operations without annotations [L45]. Roc's whole-program alias analysis (its "Morphic" solver; not the same thing as the Morphic research language of [L45]) was discussed for removal by its developers after no measurable gain, and an in-place update bug was traced to it [L44] (forum threads, not a paper: weak evidence, recorded as such). v2 takes: verified ownership (OSSA's discipline over our count model), `getfield.take`/`setfield.swap` (Swift's `load [take]`, the reset idea), a uniqueness fact instead of a whole-program analysis, deferred after round 2 to 8.Perf with a gate (6.8); until then copy-on-write keeps its run-time test.
* **Rust MIR and borrow checking.** MIR is a CFG of statements and terminators with explicit drops and explicit bounds/overflow checks as branches to panic blocks, built because analyses like borrow checking need a simple, explicit IR [L37]; Polonius reformulates borrow checking as Datalog over facts the compiler emits [L38]. v2 takes the "facts as input relations checked by simple rules" stance for its F rules; Datalog itself stays with 8.S4c (sign rules).
* **Liveness and allocation.** Two-pass liveness for strict SSA without fixpoint iteration [L13]; on-demand liveness checking [L46]; chordal interference graphs of SSA and optimal colouring in dominance order [L17]; linear scan on SSA with lifetime holes and no data-flow analysis for intervals [L15]; Binaryen's `CoalesceLocals` (liveness, interference with value numbering so copies do not interfere, greedy colouring trying two orders, back-edge copies weighted, nonlinear in locals) [L42]; LLVM's WebAssembly register stackifier (single-use expression trees on the operand stack, legality via memory and side-effect checks, `tee` for multi-use) [L16]; Cranelift's symbolic regalloc checker [L10]. v2 takes two-pass liveness, dominance-order colouring (we never spill, so colouring is the allocator), stackification as an IR placement, and the symbolic checker.
* **Async lowering.** LLVM coroutines: switched-resume (frame with resume/destroy pointers and a suspend index), returned-continuation and async lowerings; CoroSplit builds the frame by spilling values live across suspend points and reloading them; CoroElide removes the allocation [L19]. Rust overlaps generator locals that are never storage-live at the same suspension point [L20]. Kotlin compiles suspending functions to a state machine with a `label` field, locals in fields, a `COROUTINE_SUSPENDED` marker, and no state machine when every suspension is a tail call [L36]. v2's `split_async` mode `slots` is CoroSplit's spill/reload discipline with Rust's overlap, over our existing frame/poll/cancel shape. Kotlin's tail-call shortcut corresponds to AS-43 and is already exploited.
* **Fuel and gas metering.** Wasmtime offers fuel (instrumented, deterministic, "not precise when WebAssembly traps") and epochs (faster, up to 2-3x per its documentation, not deterministic) [L39]; Parity's pwasm gas injection charges each metered block's static cost at its start through an imported function [L40]; NEAR's finite-wasm instruments every basic-block boundary with gas and stack checks, at about 3x code size, and NEAR is moving to Wasmtime with a hybrid because Wasmtime's fuel lacks size-linear bulk charges and stack-height limits [L41]; wasmi charges per region at entry (our own source reading, `fuel-calibration.md` 5a). v2 keeps D-48's own meter on Wasm, records IR origins so that 8.Direct can build a segment map, and treats region-entry charging as a measured option (7.4).
* **Verified compilers and validation.** CompCert [L29], CakeML [L30] and Vellvm [L31] show what mechanised proof costs (years of expert work); translation validation checks each compiler run instead (Necula's validator for GCC [L26]; Alive2's bounded SMT validation of LLVM found 47 new bugs [L27]); Crocus verifies ISLE lowering rules with SMT [L28]; vWasm (verified, F*) and rWasm (safe Rust output) give provably safe Wasm sandboxing at near-standard speed [L32]. v2 takes per-output validation (Ownership verifier, `slotcheck`, F rules) and keeps proofs as reviewed paper obligations.
* **Bounds and aliasing.** ABCD's e-SSA plus inequality graph removes about 45 % of dynamic bounds checks with a demand-driven shortest-path proof [L18]; v2 takes e-SSA as the fact representation and leaves solvers to untrusted passes. LLVM's undefined-value repair (poison and `freeze`) [L21] and Rust's aliasing models [L22] show that `noalias` and similar assumptions need a precise semantics; OxiScript gets it for free (no UB, no slice views: distinct arrays never overlap), so a distinctness fact would be a plain identity fact; its use for C `restrict` still needs the whole-region access rule of C11, which is why `Distinct` moved to 8.Direct (6.8).
* **Capabilities.** Effekt/System C shows capabilities and effects working together with type-based escape analysis [L43]; our capabilities are values passed through `main` (P-6); v2 types them in the IR so the verifier can check their flow (C rules).
* **Fuzzing and differential testing.** Csmith [L23], YARPGen [L24] and wasm-smith [L25]: generators that produce valid programs and differential oracles across compilers and optimisation levels. v2 adds an async generator and a valid-by-construction IR generator with v1/v2, opt 0/1 and wasmi/w2c2 oracles.

---

## 14. Worked examples

The "v1" listings are real compiler output: the programs below were lowered and optimised at opt 1 by the compiler at commit 2e688e1 (`oxiscript_lower::lower` then `oxiscript_ir::opt::optimize(m, 1)`), printed with `print_module`; source locations (`!0:lo-hi`) and unreachable `dead*` blocks are removed for reading, nothing else is changed. The "v2" listings are **proposed** output, written by hand from this spec; they are what the slices must produce, not something that exists.

### 14.1 An async function with `defer` and `select`

```ts
import { Log } from "host:log";
async function nop(): void {
}
async function pause(): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(nop());
    await t;
  });
}
async function fetch(n: i32): i32 {
  await pause();
  return n + 1;
}
export async function main(log: Log): void {
  defer {
    log.write(2, "done");
  }
  const k = 5;
  select {
    case v = await fetch(k):
      log.write(2, `a ${v}`);
    case v = await fetch(k + 1):
      log.write(2, `b ${v}`);
  }
}
```

**v1, opt 1** (whole module: 44 functions, `OptStats { funcs: 44, funcs_skipped: 10, retains_before: 54, retains_after: 53, releases_before: 54, releases_after: 53 }`: the optimiser skipped 10 functions and removed one retain/release pair in the whole program). The ten, with the first complaint of `opt::check_func`: `main.1__poll`, `fetch.5__poll`, `main.1__cancel`, `fetch.5__cancel`, `pause.9__cancel`, `async.spawn_poll.15`, `async.spawn_cancel.15`, `async.root_poll.20`, `async.root_cancel.20` ("borrowed value passed to a call that can drop it": a closure loaded from a `Pending`'s `poll`/`cancel` field and called, the BA-P2d-01 rule), and `pause.9__poll` ("release at count 0": the park surrender). `nop.16__poll` and `nop.16__cancel` (no await) pass. The frame and the poll function of `main`, abridged where marked:

```text
type AF_main_1 = struct { state: i32, mode: i32, wid: u32, wgen: u32, did: u32, dgen: u32,
                          defers: [fn() -> void]?, p0: i32, h_v2: ref Cell_i32?, h_v7: ref OxPend_6?, h_v10: ref OxPend_6? }

func @main.1__poll(%f0: ref AF_main_1) -> i32 #async_poll #uncharged(bad, check1, dispatch, park2, resume1) {
dispatch:
  %st88: i32 = getfield AF_main_1.state %f0
  switch %st88, [0: entry0(), 1: resume1()], default bad()
entry0:
  %v1: i32 = getfield AF_main_1.p0 %f0                  ; the log handle, a plain i32
  %v2: ref Cell_i32 = alloc Cell_i32                     ; cell the defer reads `log` from
  setfield.init Cell_i32.v %v2, %v1
  retain %v2
  %o47: ref Cell_i32? = opt %v2
  setfield AF_main_1.h_v2 %f0, %o47                      ; homed at its definition
  %ld48: ref Cell_i32? = getfield AF_main_1.h_v2 %f0     ; ... and loaded again at every use
  %ul49: ref Cell_i32 = unopt %ld48
  retain %ul49
  %ld50: ref Cell_i32? = getfield AF_main_1.h_v2 %f0
  %ul51: ref Cell_i32 = unopt %ld50
  %v3: fn() -> void = closure.new Env_3 @defer.4(%ul51)
  %v4: [fn() -> void]? = getfield AF_main_1.defers %f0   ; defer pushed on the frame's defer stack
  %v5: [fn() -> void] = unopt %v4
  array.push %v5, %v3
  %v6: i32 = const 5
  %v7: ref OxPend_6 = call @fetch.5(%v6)
  retain %v7
  %o52: ref OxPend_6? = opt %v7
  setfield AF_main_1.h_v7 %f0, %o52
  ... (same for %v10 = call @fetch.5(%v9), homed in h_v10)
  br check1()
check1:
  %ld54: ref OxPend_6? = getfield AF_main_1.h_v7 %f0
  %ul55: ref OxPend_6 = unopt %ld54
  %v11: fn() -> i32 = getfield OxPend_6.poll %ul55
  %v12: i32 = call_closure %v11()
  ...
  br_if %v14, win3(), next5()
park2:
  %v19: u32 = call @rt.oxi_sched_cur_id()                ; four scheduler queries whose results are unused here
  %v20: u32 = call @rt.oxi_sched_cur_gen()
  %v21: u32 = call @rt.oxi_sched_cur_id()
  %v22: u32 = call @rt.oxi_sched_cur_gen()
  %v23: i32 = const 1
  %ld56: ref Cell_i32? = getfield AF_main_1.h_v2 %f0     ; surrender the static counts before parking
  %ul57: ref Cell_i32 = unopt %ld56
  release %ul57
  ... (release h_v7, release h_v10)
  %k62: i32 = const 1
  setfield AF_main_1.state %f0, %k62
  %k63: i32 = const 0
  ret %k63
resume1:
  ... (load and retain h_v2, h_v7, h_v10: re-acquire the counts)
  br check1()
join6:
  %v42: [fn() -> void]? = getfield AF_main_1.defers %f0  ; block end: pop and run the defer
  %v43: [fn() -> void] = unopt %v42
  %v44: fn() -> void = array.pop %v43
  call_closure %v44()
  release %v44
  ...
}

func @main.1__cancel(%f0: ref AF_main_1) -> void {     ; generated from a per-site table: invisible to analyses
entry0:
  %v1: i32 = getfield AF_main_1.state %f0
  switch %v1, [-1: fin2(), -2: fin2(), 1: site3()], default out1()
site3:
  ... (call the cancel closures of h_v7 and h_v10)
  br out1()
out1:
  %v8: [fn() -> void]? = getfield AF_main_1.defers %f0
  %v9: [fn() -> void] = unopt %v8
  call @async.run_defers(%v9)
  ...
}
```

**v2, pre-split form (proposed, slice S6).** One function, the cancellation path explicit, the defer static, no homing:

```text
func @main.1__body(%p0: cap "host:log@1") -> void #async(void) {
entry0:
  %v2: ref Cell_log = alloc Cell_log
  setfield.init Cell_log.v %v2, %p0
  retain %v2
  %v3: fn() -> void = closure.new Env_3 @defer.4(%v2)     ; the one open defer: run directly at block end and on cancel
  %v6: i32 = const 5
  %v7: ref OxPend_6 = async.new @fetch.5__body(%v6)        ; R1-08: a typed Pending before any frame exists
  %v8: i32 = const 1
  %v9: i32 = add %v6, %v8
  %v10: ref OxPend_6 = async.new @fetch.5__body(%v9)
  br check1()
check1:
  %v11: fn() -> i32 = getfield OxPend_6.poll %v7
  %v12: i32 = call_closure %v11()                         ; valid without retain: O-4b (%v7 is owned, OxPend_6.poll is #final)
  %v13: i32 = const 0
  %v14: bool = ne %v12, %v13
  br_if %v14, win3(), next5()
next5:
  %v15: fn() -> i32 = getfield OxPend_6.poll %v10
  %v16: i32 = call_closure %v15()
  %v18: bool = ne %v16, %v13
  br_if %v18, win4(), park2()
park2:
  await 1 [%v7, %v10], resume check1(), cancel cancel1()
win3:
  %v24: fn() -> i32 = getfield OxPend_6.take %v7
  %v25: i32 = call_closure %v24()
  %v26: fn() -> void = getfield OxPend_6.cancel %v10
  call_closure %v26()                                     ; the loser is cancelled before the arm body (AS-50)
  release %v7
  release %v10
  %h: cap "host:log@1" = getfield Cell_log.v %v2          ; the handle is read from the cell, as in v1 (review R2-07:
  ... (format and log.write through %h)                   ; %p0 itself is dead after entry0)
  br join6()
win4:
  ... (symmetric)
join6:
  call_closure %v3()                                      ; block end: the defer
  release %v3
  release %v2
  ret
cancel1:                                                  ; reached only if the task is cancelled while parked at site 1
  %c7: fn() -> void = getfield OxPend_6.cancel %v7
  call_closure %c7()
  %c10: fn() -> void = getfield OxPend_6.cancel %v10
  call_closure %c10()
  release %v7
  release %v10
  call_closure %v3()                                      ; open defers, innermost first
  release %v3
  release %v2
  cancelled
}
```

What the IR now says, and what the verifier and the optimiser can do with it:

* `await 1` has effects `SUSPEND | CALL | DROP | ...` (5.2); `%v2`, `%v3`, `%v7`, `%v10` are owned and live across it, which is legal (A-2); a load-derived borrow live across it would be rejected.
* The ownership verifier checks both exits: at `ret` and at `cancelled` every count is 0 (O-1, A-6). A missing `release %v10` on the cancel path, which today would be a leak only the debug runtime might catch, is a compile-time error.
* The bug shape "host operation never released" (5.5) runs over `cancel1` like over any other path.
* The effect table knows `oxi_sched_cur_id`/`cur_gen` read scheduler state only; whether the four unused queries in v1's `park2` can be removed is a question for S6's review (they are calls into runtime support, so their effect entry must be written down first; nothing here assumes it).

**v2, split form in mode `slots` (proposed, slice S6), the parts that change:**

```text
type AF_main_1 = struct { state: i32, mode: i32, wid: u32, wgen: u32, did: u32, dgen: u32,
                          p0: cap "host:log@1", s0: ref Cell_log?, s1: (fn() -> void)?, s2: ref OxPend_6?, s3: ref OxPend_6? }
                          ; p0 is set by the starter; the s* slots start null (managed) or cap.none
                          ; no `defers` array: the open defer set is static at every exit and at the only site

func @main.1__poll(%f0: ref AF_main_1) -> i32 #async_poll #uncharged(bad, check1, dispatch, park2, resume1) {
dispatch:
  %st: i32 = getfield AF_main_1.state %f0
  switch %st, [0: entry0(), 1: resume1()], default bad()
entry0:
  %p0: cap "host:log@1" = getfield AF_main_1.p0 %f0     ; used only here, to fill the cell
  ... (as in the pre-split entry: no homing stores, no reloads)
  br check1(%v2, %v3, %v7, %v10)
check1(%a2: ref Cell_log, %a3: fn() -> void, %a7: ref OxPend_6, %a10: ref OxPend_6):   ; SSA reconstruction (5.3 1b)
  ...
park2:
  %o2: ref Cell_log? = opt %a2
  setfield AF_main_1.s0 %f0, %o2                          ; moved into the frame: no retain, no surrender
  ... (s1 = %a3, s2 = %a7, s3 = %a10)
  %k1: i32 = const 1
  setfield AF_main_1.state %f0, %k1
  %k0: i32 = const 0
  ret %k0
resume1:
  %t2: ref Cell_log? = getfield.take AF_main_1.s0 %f0     ; moved back out: count 1, field null
  %r2: ref Cell_log = unopt %t2                           ; null test (traps null_deref); see the note below
  ...
  br check1(%r2, %r3, %r7, %r10)
}
```

Note on `%r2`: a frame field is not an SSA value, so "stored non-null at the park" is not one of J0-J3, and the split emits `unopt` (a null test). Removing it would need a justification rule for frame slots (the split is the only writer of `s*` fields); that is an S6 review item, not assumed here. The cancel function is generated from `cancel1`: for state 1 it takes `s0..s3` and runs `cancel1`'s instructions; for state 0 it releases what the starter stored (`p0` is a `cap`, an unmanaged value: nothing to release).

Expected differences [M, to be measured in S6]: no store-and-reload of homed values on the path where `fetch` completes without suspending; no release/retain of three values at every park and resume; no defer array allocation, push and pop; poll and cancel optimised by `opt` (today skipped); frame: `defers` removed, four slots instead of three homes plus the array.

### 14.2 A loop over two arrays

```ts
function addInto(dst: f64[], src: f64[]): void {
  for (const i of range(0, dst.length)) {
    dst[i] = dst[i] + src[i];
  }
}
```

**v1, opt 1:**

```text
func @addInto.2(%p0: [f64], %p1: [f64]) -> void {
entry0:
  %v2: i32 = const 0
  %v3: i32 = array.len %p0
  br join1(%v2)
join1(%j4: i32):
  %v7: bool = lt %j4, %v3
  br_if %v7, body5(), join2(%j4)
join2(%j5: i32):
  ret
join3(%j6: i32):
  %v11: i32 = const 1
  %v12: i32 = add %j6, %v11                 ; overflow-checked
  br join1(%v12)
body5:
  %v8: f64 = array.get %p0, %j4             ; bounds-checked
  %v9: f64 = array.get %p1, %j4             ; bounds-checked
  %v10: f64 = add %v8, %v9
  array.set %p0, %j4, %v10                  ; bounds-checked
  br join3(%j4)
}
```

Three bounds checks and one overflow check per iteration. `dst` and `src` may be the same array (a caller may write `addInto(a, a)`).

**v2 after slice S7 (proposed):** the loop bound is `dst`'s own length, so the `dst` accesses need no check; `src` keeps its check, because nothing in the function relates `len(src)` to the bound (trap anticipation, which would have hoisted it, is deferred, 6.8):

```text
func @addInto.2(%p0: [f64], %p1: [f64]) -> void {
entry0:
  %v2: i32 = const 0
  %v3: i32 = array.len %p0                  ; length snapshot of %p0
  br join1(%v2)
join1(%j4: i32!{ge(0)}):                    ; J1b: entry passes const 0 (J0), back edge passes %v12r
  %v7: bool = lt %j4, %v3
  br_if %v7, body5(), join2(%j4)
body5:
  %i: i32!{lt(%v3), ge(0), inbounds(%p0)} = refine %j4 {lt(%v3), ge(0), inbounds(%p0)}
                                            ; J1 for lt (only predecessor: true edge of br_if %v7); J3 for ge(0)
                                            ; (premise: %j4's type) and for inbounds(%p0) (lt(%v3), %v3 = array.len %p0, ge(0))
  %v8: f64 = array.get %p0, %i              ; no check (F-6: no resize of [f64] in the loop, so the snapshot is current)
  %v9: f64 = array.get %p1, %i              ; checked, as in v1
  %v10: f64 = add %v8, %v9
  array.set %p0, %i, %v10                   ; no check (array.set writes, it does not resize)
  br join3(%i)
join3(%j6: i32!{lt(%v3), ge(0)}):           ; fact-set subtyping: %i carries a superset
  %v11: i32 = const 1
  %v12: i32 = add %j6, %v11                 ; trap-mode add; the backend omits the overflow test: no_overflow holds
                                            ; (%v11 is const 1, %j6 carries lt(%v3)) (F-9)
  %v12r: i32!{ge(0)} = refine %v12 {ge(0)}  ; J3 (d): trap-mode add of c = 1 to %j6, which carries lt(%v3) and ge(0)
  br join1(%v12r)
join2(%j5: i32):
  ret
}
```

* Wasm: two of the three bounds compares (`dst` read and write) and the overflow test removed per iteration; nothing added. Fuel lower for every iteration, never higher [M for the amount]; results, traps and the out-of-fuel point are unchanged, because every removed check is one that cannot fail.
* If `src` is shorter than `dst`: identical to v1 (writes up to `len(src)`, then `bounds`).
* Later, in 8.Direct (6.8, not 8.IR2): versioning the loop on `ne %p0, %p1` could let the C emitter mark `dst` `restrict`, but only under a region rule that every access to `[f64]` in the region goes through pointers proven distinct from `dst` by guards (C11 `restrict` forbids any other access path, R3-03); here that holds (`src` is the only other access), so this loop would qualify once that rule exists.

### 14.3 An RC-heavy function: a list walk (AWFY List)

```ts
class Node {
  next: Node | null;
  v: i32;
  constructor(v: i32, next: Node | null) {
    this.v = v;
    this.next = next;
  }
}
function isShorterThan(x: Node | null, y: Node | null): bool {
  let xt = x;
  let yt = y;
  while (yt !== null) {
    if (xt === null) {
      return true;
    }
    xt = xt.next;
    yt = yt.next;
  }
  return false;
}
```

**v1, opt 0** (as lowered): 11 `retain` and 17 `release` in the module, the loop body alone:

```text
join1(%j2: ref Node_2?, %j3: ref Node_2?):
  retain %j3
  %v8: bool = is_null %j3
  release %j3
  ...
join7:
  retain %j2
  %v12: ref Node_2 = unopt %j2
  %v13: ref Node_2? = getfield Node_2.next %v12
  retain %v13
  release %v12
  release %j2
  retain %j3
  %v14: ref Node_2 = unopt %j3
  %v15: ref Node_2? = getfield Node_2.next %v14
  retain %v15
  release %v14
  release %j3
  br join3(%v13, %v15)
```

**v1, opt 1** (8.Perf slice 1 + cursors of 8.Perf.2d): `retains_after: 1, releases_after: 4`; the loop has no RC operation left; the block parameters became cursors:

```text
join1(%j2: borrow ref Node_2?, %j3: borrow ref Node_2?):
  %v8: bool = is_null %j3
  %v9: bool = not %v8
  br_if %v9, body5(), join2(%j2, %j3)
body5:
  %v10: bool = is_null %j2
  br_if %v10, then8(), else9()
else9:
  br join7()
join7:
  %v12: ref Node_2 = unopt %j2              ; null test again (traps null_deref): the IR cannot say it was just tested
  %v13: ref Node_2? = getfield Node_2.next %v12
  %v14: ref Node_2 = unopt %j3              ; null test again
  %v15: ref Node_2? = getfield Node_2.next %v14
  br join3(%v13, %v15)
```

**v2 (proposed, slices S4 + S5):**

```text
join1(%j2: borrow ref Node_2?, %j3: borrow ref Node_2?):
  %v8: bool = is_null %j3
  br_if %v8, join2(%j2, %j3), body5()       ; (the `not` folded into the branch polarity)
body5:
  %y: ref Node_2?!{nonnull} = refine %j3 {nonnull}   ; J1: only predecessor is the false edge of is_null %j3
  %v10: bool = is_null %j2
  br_if %v10, then8(), join7()
join7:
  %x: ref Node_2?!{nonnull} = refine %j2 {nonnull}   ; J1
  %v12: ref Node_2 = unopt %x               ; NonNull: the backend emits no null test
  %v13: ref Node_2? = getfield Node_2.next %v12
  %v14: ref Node_2 = unopt %y               ; F-6: %y is still available (nonnull is never killed)
  %v15: ref Node_2? = getfield Node_2.next %v14
  br join3(%v13, %v15)
```

The difference to v1 opt 1 here is small on purpose: the RC work was already done by 8.Perf, and the example shows what v2 changes about it.

* **Who vouches for the cursors.** In v1 the cursor flags are accepted because `opt::infer_cursors` and `check_func` agree; a function `check_func` cannot explain is silently left unoptimised, and BA-P2d-01 (a cursor passed to a call that can drop it) was found by a generator, not by the model [R]. In v2 the same rules are verifier rules (O-3, O-4) at `Ownership` level on every pass output, using the one effect table: the `getfield Node_2.next` loads are protected because nothing between them and their use has `DROP` on `Node_2` (3.6).
* **Null tests.** v1 tests `xt === null` and `yt !== null` in the source and then traps-checks the same values again in `unopt`; v2 carries the result of the first test to the second as a fact, so the backend drops two null tests per iteration [M: count in the fact report].
* **In-place updates.** For an RC-heavy function that rebuilds a structure (Towers' `popDiskFrom`/`pushDisk`, CD's vector arithmetic on unique temporaries), the run-time copy-on-write test keeps doing the in-place part (a static `Unique` fact is deferred, 6.8), and `setfield.swap` moves a reference between two fields without the protective retain/release pair that slice 1's R2 rule must keep around a store that releases [R `oxiscript-optimization-survey.md` 2.2]:

```text
; illustrative shape, hand-written (not compiler output): a protective pair around stores that release old values
  %d: ref Disk? = getfield Pile.top %from
  retain %d
  %n: ref Disk? = getfield Disk.next ...
  setfield Pile.top %from, %n
  setfield Disk.next %d, %old
  setfield Pile.top %to, %d
  release %d
; v2 shape (proposed, hand-written): moves, no counts touched
  %d: ref Disk? = setfield.swap Pile.top %from, %n0       ; old top out (owned), new top in
  ...
```

---

## 15. Sources

What was read: "PDF" = the full text was downloaded (one file per paper, into the owner's scratch directory, never executed) and searched; "page" = the web page or document was read through a fetch tool; "record" = only bibliographic records and abstracts were found, so the spec cites it for its well-known core claim only and says so. What was taken is in section 13 and at the citing sentence.

| Id | Source | Read | Taken |
|---|---|---|---|
| L1 | A. W. Appel, "SSA is Functional Programming", ACM SIGPLAN Notices 33(4):17-20, 1998. https://www.cs.princeton.edu/~appel/papers/ssafun.pdf | record (abstract and secondary descriptions) | φ as block parameters; theory of block arguments |
| L2 | R. Kelsey, "A Correspondence between Continuation Passing Style and Static Single Assignment Form", IR'95 / SIGPLAN Notices 30(3):13-22, 1995. https://bernsteinbear.com/assets/img/kelsey-ssa-cps.pdf | record | CPS/SSA correspondence |
| L3 | C. Click, M. Paleczny, "A Simple Graph-Based Intermediate Representation", IR'95, 1995. https://bernsteinbear.com/assets/img/click-ssa.pdf | record | sea of nodes (contrast) |
| L4 | G. Duboscq, T. Würthinger, L. Stadler, C. Wimmer, D. Simon, H. Mössenböck, "An Intermediate Representation for Speculative Optimizations in a Dynamic Compiler", VMIL 2013; and "Graal IR: An Extensible Declarative Intermediate Representation", APPLC 2013. https://oberon.ssw.jku.at/General/Staff/GD/APPLC-2013-paper_12.pdf | record | Graal keeps a graph IR (no claim that Graal moved away from it) |
| L5 | C. Lattner et al., "MLIR: Scaling Compiler Infrastructure for Domain Specific Computation", CGO 2021 (arXiv 2002.11054). https://arxiv.org/abs/2002.11054 | PDF | regions with blocks with arguments; verifiers per op; not adopted: dialects |
| L6 | D. Mercadier, "Land ahoy: leaving the Sea of Nodes", V8 blog, 25 March 2025. https://v8.dev/blog/leaving-the-sea-of-nodes | page | why V8 left sea of nodes; compile time halved; ~3x fewer cache misses |
| L7 | Swift project, "Ownership SSA" (docs/SIL/Ownership.md). https://github.com/swiftlang/swift/blob/main/docs/SIL/Ownership.md | page | ownership kinds, consuming uses, verifier catches leaks/double consumes/use after consume, `load [take]`-style moves |
| L8 | Cranelift IR reference (cranelift/docs/ir.md). https://github.com/bytecodealliance/wasmtime/blob/main/cranelift/docs/ir.md | page | block parameters instead of phis; memory flags |
| L9 | C. Fallin, blog post on the aegraph (acyclic e-graph) of Cranelift's mid-end, 9 April 2026 (title not recorded). https://www.cfallin.org/blog/2026/04/09/aegraph ; EGRAPHS 2023 talk https://pldi23.sigplan.org/details/egraphs-2023-papers/2/-graphs-Acyclic-E-graphs-for-Efficient-Optimization-in-a-Production-Compiler | page | CFG skeleton + floating pure values; measured ~2 % code, 7-8 % compile time, union nodes ~0.1 % |
| L10 | C. Fallin, "Cranelift, Part 3: Correctness in Register Allocation", blog, 15 March 2021. https://cfallin.org/blog/2021/03/15/cranelift-isel-3/ | page | symbolic per-output checker for allocation, used under fuzzing (model for `slotcheck`) |
| L11 | S. Ullrich, L. de Moura, "Counting Immutable Beans: Reference Counting Optimized for Purely Functional Programming", IFL 2019 (arXiv 1908.05647). https://arxiv.org/abs/1908.05647 | PDF | borrowed parameters and inference; `reset`/`reuse` |
| L12 | A. Reinking, N. Xie, L. de Moura, D. Leijen, "Perceus: Garbage Free Reference Counting with Reuse", PLDI 2021; extended version MSR-TR-2020-42. https://www.microsoft.com/en-us/research/uploads/prod/2020/11/perceus-tr-v4.pdf | PDF | precise RC, drop specialisation, dup/drop fusion, reuse tokens |
| L13 | F. Brandner, B. Boissinot, A. Darte, B. Dupont de Dinechin, F. Rastello, "Computing Liveness Sets for SSA-Form Programs", INRIA RR-7503, 2011; published as "A Non-iterative Data-Flow Algorithm for Computing Liveness Sets in Strict SSA Programs", APLAS 2011, LNCS 7078, pp. 137-154. https://core.ac.uk/download/49995972.pdf | record: the PDF hosts refused automated download (core.ac.uk 403, HAL bot wall); abstract and summaries only | at most two passes, no fixpoint, correct also for irreducible CFGs, ~1.43x faster on SPECINT 2000; the pass details in 4.2 must be checked against the full text in S3 |
| L14 | A. Lorenzen, D. Leijen, W. Swierstra, "FP²: Fully in-Place Functional Programming", ICFP 2023, PACMPL 7(ICFP):275-304. https://www.microsoft.com/en-us/research/uploads/prod/2023/05/fip-tr-v2.pdf | record | fully in-place fragment with a static check (later `@expect(in_place)` idea) |
| L15 | C. Wimmer, M. Franz, "Linear Scan Register Allocation on SSA Form", CGO 2010, pp. 170-179. https://bernsteinbear.com/assets/img/wimmer-linear-scan-ssa.pdf | record | lifetime intervals with holes, built without data-flow analysis |
| L16 | LLVM, `WebAssemblyRegStackify.cpp` (header and safety checks). https://github.com/llvm/llvm-project/blob/main/llvm/lib/Target/WebAssembly/WebAssemblyRegStackify.cpp | page (source) | stackification legality (memory, side effects), `tee` for multi-use |
| L17 | S. Hack, D. Grund, G. Goos, "Register Allocation for Programs in SSA-Form", CC 2006, pp. 247-262. https://bernsteinbear.com/assets/img/ra-programs-ssa.pdf | PDF (the copy at that URL carries no venue line) | SSA interference graphs are chordal; a post-order walk of the dominance tree is a perfect elimination order, so colouring is optimal (quadratic bound) |
| L18 | R. Bodík, R. Gupta, V. Sarkar, "ABCD: Eliminating Array Bounds Checks on Demand", PLDI 2000, pp. 321-333. https://bernsteinbear.com/assets/img/abcd.pdf ; https://homes.cs.washington.edu/~bodik/ucb/research/pldi00.html | PDF | e-SSA (π-assignments at branches and checks), inequality graph, shortest-path proof, ~45 % dynamic checks removed |
| L19 | LLVM, "Coroutines in LLVM" (docs/Coroutines.rst). https://llvm.org/docs/Coroutines.html | page | switched-resume/retcon/async lowerings; CoroSplit spills values live across suspends; CoroElide |
| L20 | T. Mandry, "Generator optimization: Overlap locals that never have storage live at the same time", rust-lang/rust PR 60187 (merged 12 June 2019); follow-up PR 63034. https://github.com/rust-lang/rust/pull/60187 | page | overlap of locals not live at the same suspension point; padding regressions in ~8 % of async fns |
| L21 | J. Lee, Y. Kim, Y. Song, C.-K. Hur, S. Das, D. Majnemer, J. Regehr, N. Lopes, "Taming Undefined Behavior in LLVM", PLDI 2017. https://www-old.cs.utah.edu/~regehr/papers/undef-pldi17.pdf | record | contradicting assumptions about undefined values caused miscompilations; poison + `freeze` |
| L22 | R. Jung, H.-H. Dang, J. Kang, D. Dreyer, "Stacked Borrows: An Aliasing Model for Rust", POPL 2020; N. Villani, J. Hostert, D. Dreyer, R. Jung, "Tree Borrows", PLDI 2025. https://plv.mpi-sws.org/rustbelt/stacked-borrows/ ; https://iris-project.org/pdfs/2025-pldi-treeborrows.pdf | record | `noalias` needs a precise aliasing model |
| L23 | X. Yang, Y. Chen, E. Eide, J. Regehr, "Finding and Understanding Bugs in C Compilers", PLDI 2011. https://www-old.cs.utah.edu/~regehr/papers/pldi11-preprint.pdf | record | random valid programs + differential oracle; >325 bugs |
| L24 | V. Livinskii, D. Babokin, J. Regehr, "Random Testing for C and C++ Compilers with YARPGen", OOPSLA 2020. https://users.cs.utah.edu/~regehr/yarpgen-oopsla20.pdf | record | generator policies; >220 bugs |
| L25 | Bytecode Alliance, `wasm-smith` crate documentation. https://docs.rs/crate/wasm-smith/latest | page | always-valid generated modules, seed-deterministic |
| L26 | G. C. Necula, "Translation Validation for an Optimizing Compiler", PLDI 2000, pp. 83-94. | record (BibTeX only) | the idea: validate each pass's output against its input (cited for the concept only) |
| L27 | N. P. Lopes, J. Lee, C.-K. Hur, Z. Liu, J. Regehr, "Alive2: Bounded Translation Validation for LLVM", PLDI 2021, pp. 65-79. https://www-old.cs.utah.edu/~regehr/alive2-pldi21.pdf | PDF | bounded SMT validation, near-zero false alarms, 47 new bugs |
| L28 | A. VanHattum, M. Pardeshi, C. Fallin, A. Sampson, F. Brown, "Lightweight, Modular Verification for WebAssembly-to-Native Instruction Selection" (Crocus), ASPLOS 2024, pp. 231-248. https://cs.wellesley.edu/~avh/veri-isle-preprint.pdf | PDF | SMT verification of ISLE rules; isel bugs can break the sandbox |
| L29 | X. Leroy, "Formal Verification of a Realistic Compiler", CACM 52(7):107-115, 2009. https://xavierleroy.org/publi/compcert-CACM.pdf | record | cost/benefit of a verified compiler |
| L30 | R. Kumar, M. O. Myreen, M. Norrish, S. Owens, "CakeML: A Verified Implementation of ML", POPL 2014. https://www.cl.cam.ac.uk/~mom22/popl14.pdf | record | verified compiler for a strict functional language |
| L31 | J. Zhao, S. Nagarakatte, M. M. K. Martin, S. Zdancewic, "Formalizing the LLVM Intermediate Representation for Verified Program Transformations" (Vellvm), POPL 2012. https://people.cs.rutgers.edu/~sn349/papers/popl12_vellvm.pdf | record | mechanised SSA IR semantics |
| L32 | J. Bosamiya, W. S. Lim, B. Parno, "Provably-Safe Multilingual Software Sandboxing using WebAssembly", USENIX Security 2022, pp. 1975-1992. https://www.usenix.org/conference/usenixsecurity22/presentation/bosamiya | record | vWasm (verified) and rWasm (safe Rust) Wasm-to-native with standard-level speed |
| L33 | M. Willsey, C. Nandi, Y. R. Wang, O. Flatt, Z. Tatlock, P. Panchekha, "egg: Fast and Extensible Equality Saturation", POPL 2021 (arXiv 2004.03082). https://arxiv.org/abs/2004.03082 | PDF | rebuilding, e-class analyses |
| L34 | Y. Zhang, Y. R. Wang, O. Flatt, D. Cao, P. Zucker, E. Rosenthal, Z. Tatlock, M. Willsey, "Better Together: Unifying Datalog and Equality Saturation" (egglog), PLDI 2023 (arXiv 2304.04332). https://arxiv.org/abs/2304.04332 | PDF | Datalog + EqSat |
| L35 | C. Fallin, "Cranelift's Instruction Selector DSL, ISLE: Term-Rewriting Made Practical", blog, 20 January 2023. https://cfallin.org/blog/2023/01/20/cranelift-isle/ | page | typed rewrite rules compiled to Rust, overlap checking |
| L36 | A. Breslav, R. Elizarov et al., "Kotlin Coroutines" design (KEEP coroutines.md). https://github.com/Kotlin/KEEP/blob/master/proposals/coroutines.md | page | state machine with `label`, locals in fields, `COROUTINE_SUSPENDED`, no state machine for tail suspensions |
| L37 | Rust RFC 1211 "MIR" (2015). https://rust-lang.github.io/rfcs/1211-mir.html | page | CFG of statements/terminators, explicit drops and checks |
| L38 | Polonius book https://rust-lang.github.io/polonius/ and A. Stjerna's thesis on Polonius; N. Matsakis's 2018 post as described there and in Oxide (arXiv 1903.00982) | page / record | borrow checking as Datalog over compiler-emitted facts (the 2018 post itself was not read) |
| L39 | Wasmtime `Config` documentation (`consume_fuel`, `epoch_interruption`). https://docs.wasmtime.dev/api/wasmtime/struct.Config.html | page | fuel deterministic but imprecise at traps; epochs faster, not deterministic |
| L40 | OpenEthereum, "WebAssembly Gas Metering" (pwasm-utils). https://openethereum.github.io/WebAssembly-GasMetering.html | page | static per-block charge at block start |
| L41 | S. Savenko, J. Meier, D. Jalali, "Replacing NEAR's Contract VM with Wasmtime", Near One blog, 1 July 2026. https://blog.nearone.org/research/2026/07/01/replacing-nears-contract-vm-with-wasmtime.html ; finite-wasm crate https://docs.rs/crate/finite-wasm/0.6.1/source/spec/runtime.mkd | page | basic-block gas instrumentation, ~3x code size, fuel lacks size-linear bulk charges |
| L42 | Binaryen, `src/passes/CoalesceLocals.cpp`. https://github.com/WebAssembly/binaryen/blob/main/src/passes/CoalesceLocals.cpp | page (source) | liveness, interference with value numbering, greedy colouring in two orders, back-edge copy weights |
| L43 | J. I. Brachthäuser, P. Schuster, E. Lee, A. Boruch-Gruszecki, "Effects, Capabilities, and Boxes: From Scope-based Reasoning to Type-based Reasoning and Back", OOPSLA 2022. https://se.cs.uni-tuebingen.de/publications/brachthaeuser22effects | record | capabilities and effects with escape analysis |
| L44 | Roc compiler Zulip archive: "remove morphic?" (January 2025) and the related bug thread (December 2024). https://roc-lang.github.io/zulip-export/stream/395097-compiler-development/topic/remove.20morphic.3F.html | record (search excerpts) | weak evidence: a whole-program uniqueness analysis without measurable gain |
| L45 | Brandon, Driscoll, Dai, Ragan-Kelley, Milano, Aiken, "Fully-Automatic Type Inference for Borrows with Lifetimes", OOPSLA 2026, DOI 10.1145/3798221 | read in full for `docs/research/oxiscript-optimization-survey.md` 4.8 (not re-read here) | borrow inference without annotations; mutable refs must return owned values |
| L46 | B. Boissinot, S. Hack, D. Grund, B. Dupont de Dinechin, F. Rastello, "Fast Liveness Checking for SSA-Form Programs", CGO 2008, pp. 35-44. https://compilers.cs.uni-saarland.de/ssasem/talks/Benoit.Boissinot.pdf | record | on-demand liveness queries |

Repository sources ([R]) are named at each sentence; the main ones: `docs/oxiscript/ir.md`, `oxiscript/oxiscript-ir/src/{types,verify,opt,async_rt}.rs`, `oxiscript/oxiscript-lower/src/{async_split,async_fn}.rs`, `oxiscript/oxiscript-wasm/src/{localalloc,peephole,meter,cost,cfg,func,frame,lib}.rs`, `docs/stages/8.2b/{frames-f1,fuel-calibration}.md`, `docs/stages/8.4/{implementation-a3,implementation-f2,isolates-part1}.md`, `docs/stages/8.4a/async-spec.md`, `docs/stages/8.Perf/bad-actor-perf2d.md`, `docs/stages/8.2b/bad-actor-slice2*.md`, `docs/oxiscript/abi.md`, `docs/research/oxiscript-optimization-survey.md`, the roadmap rows D-48, D-50, D-55, D-60, D-63, D-65, 8.Direct, 8.IR2, 8.S4c.
