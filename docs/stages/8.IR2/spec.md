# 8.IR2 OxiIR v2: specification

Status: draft r1 for review (2026-12-12). Stage [8.IR2](../../roadmap/oxiscript.md#s-8-ir2), owner decision D-65. Author: lead research agent (Claude Opus 5.5). Implementation: Gemini slices with a Claude review and one Opus BAD ACTOR round (D-31, D-33, D-65).

This document says what OxiIR v2 is, why each part exists, how it is checked, and in which order it is built. It is written for three readers: the owner (sections 0, 1, 12 and the boxes marked *In short*), the implementers (sections 3 to 11 with the Rust sketches) and the reviewer (every claim about our code names the file it comes from; every claim about the literature names the source in section 14).

Conventions. **[R]** a fact read in this repository (file named). **[L]** a fact from a source in section 14 (number given, e.g. [L7]). **[P]** a proposal of this spec. **[M]** a number that does not exist yet and must be measured; nothing marked [M] is a claim. "v1" is OxiIR as specified in `docs/oxiscript/ir.md` and implemented in `oxiscript/oxiscript-ir/src/` at commit 2e688e1; "v2" is this document.

---

## 0. In short

OxiIR v1 is a typed SSA IR with block parameters, explicit `retain`/`release`, no undefined behaviour and a verifier that never panics [R `ir.md`]. It is a good base and v2 keeps all of it. The async wave showed three things v1 cannot say (D-65): where values die (local reuse runs on finished Wasm bytes, F1), where a program suspends (async is already split into frames and poll functions before the IR exists, A3/F2), and what the compiler knows that a direct native backend needs (arrays that cannot overlap, proven bounds, exact types).

v2 adds, in this order of importance:

1. **One effect model for every operation** (section 3.6). It answers "can this operation drop, write, allocate, trap, call the host or suspend?" in one table. Today the same question is answered three times, slightly differently: in the RC elision rules, in cursor inference and in the "unprotected borrow" rule of `ir.md` section 4. Bounds facts, alias facts, code motion and the async split need the same answer. One table, used by the verifier and by every pass, removes a whole class of disagreement bugs (BA-P2d-01 was one).
2. **Ownership as a verified property** (section 3.7). The static owned-count model of `ir.md` section 4 (`opt::check_func`) becomes part of the verifier in an "ownership" mode, so a pass that breaks it is rejected, not run. Two operations close the holes that make async poll functions unexplainable today: `getfield.take` (move a reference out of a field) and `setfield.swap`.
3. **Liveness and slot assignment in the IR** (section 4), shared by the Wasm backend (Wasm locals), the async split (frame fields) and any later backend. It replaces `oxiscript-wasm/src/localalloc.rs` and reproduces the peephole decisions in the IR so the Wasm bytes can be compared one to one.
4. **Suspension as IR** (section 5). An `await` terminator exists only in a "pre-split" form of the IR; one IR-to-IR pass (`split_async`), run once before every backend, lowers it to exactly the frames, poll and cancel functions of today. AS-40's reason (the transform exists once, never per backend) is kept; its conclusion (no IR construct) is dropped.
5. **Facts** (section 6): refinement values (`refine`) that carry "in bounds", "not the same array", "unique" and "exact closure target" as SSA values. A fact is never trusted: either the verifier re-derives it from a dominating check or allocation, or a run-time guard establishes it (loop versioning). A wrong fact is a verifier error, never a wrong result and never a memory error.
6. **Capability types** (section 3.2): host handles become `cap host:log@1` values instead of plain `i32`, so the verifier proves that a host call uses a handle that came from `main` for that interface.
7. **Text form `oxiir 2`** (section 9). The parser reads `oxiir 1` unchanged.

Fuel (section 7): metering stays where it is, a post-link pass over Wasm, because it must also meter the runtime support and the linked Rust crates that never pass through OxiIR, and because the D-48 unit is defined over Wasm operators. v2 adds what 8.Direct needs to charge the same units without Wasm (a per-edge cost map derived from the canonical Wasm lowering). **Cost table v3** (region-entry charging) is evaluated in section 7.4: the recommendation is **not to adopt it in this wave** (D-63 point 3 already says "no cost table v3"; D-65 proposes it; the conflict is the owner's to settle, question Q-IR2-1), but to build it as an OxiPerf-only meter mode so the decision can be taken on measured overhead and agreement.

The migration gate (identical results and fuel on the whole corpus against v1, D-65) is met by construction for the slices that only change the representation (they must emit the same Wasm bytes); the one slice that changes code generation (IR slot assignment) uses the F1 criterion: fuel never higher, the difference bounded by the locals removed (section 10.2). Section 11 cuts the work into nine slices with a gate each.

---

## 1. Design goals as measurable requirements

Every requirement has an identifier, a measure, the test that checks it and the decision or stage it comes from. "Corpus" means every `.oxs` program the repository already runs in differential tests: the `oxiscript-lower` test programs, the `perf_8perf.rs::equivalent` set, the OxiPerf workloads (`bench/oxiperf`, AWFY set, own programs, ported libraries, calibration kernels), the std modules with their tests, and the async tests (`async_a3*.rs`, `async_f2*.rs`).

### 1.1 Performance

| Id | Requirement | Measure | Checked by | From |
|---|---|---|---|---|
| PG-1 | Representation slices change nothing that runs | final linked Wasm byte-identical to v1 for every corpus program at opt 0 and opt 1, every target | `ir2_diff` harness (10.1), slices S1, S2, S4, S6 | D-65 gate |
| PG-2 | Slot assignment never costs fuel | per program and per call: `fuel_v2 <= fuel_v1`; `fuel_v1 - fuel_v2 <= ceil(locals_removed/8) + copies_removed` | `ir2_diff`, slice S3 (same form as `f1_frames.rs::assert_equivalent`) | D-65, F1, D-55 |
| PG-3 | Frames not larger than F1 | per function: Wasm frame values (`frame::frame_values`) `<=` F1's | `ir2_diff`, S3 | D-65 gate |
| PG-4 | Async code is optimised like sync code | `OptStats::funcs_skipped` on the async corpus goes from "every `#async_poll` and `__cancel` function" [R A3 item 7] to 0; retain/release removed in poll functions reported | `opt` stats on `async_*` tests, S5 | D-65, 8.Perf |
| PG-5 | A homed value is not one count too high | homed struct mutated after an `await` is updated in place when it is unique (today it is always cloned [R A3 item 2/4]); count of `clone` executed in the async corpus [M] | dynamic counter in debug runtime, S5 | 8.Perf |
| PG-6 | Async frames shrink | bytes per frame (sum of field sizes) `<=` A3/F2 frames for every async function; mean reduction reported [M] | `ir2_diff` frame report, S5 | D-65 |
| PG-7 | Await code size shrinks or stays | Wasm bytes per `await` site (2.4 KB today [R A3 item 5]) `<=` today [M] | size report, S5 | D-61 note on size |
| PG-8 | Compile time stays linear | v2 pipeline (lower + verify + passes + codegen) `<= 1.15x` v1 wall time on the corpus and on the generated large-function suite (12 000 statements, 3000 cases, 300 awaits); every new analysis linear or `O(n log n)` in instructions; no fixpoint without a stated bound | OxiPerf compile rows on one machine, interpreter included (D-65 gate) [M] | P-10, BA-P2c-01, BA-P2d-03 |
| PG-9 | 8.Direct gets the facts | for the AWFY loops and `matmul`: count of `array.get`/`array.set` whose bounds check is removed by a verified fact, count of loops versioned for non-overlap [M]; the 8.Direct gate (measured win over w2c2) stays with 8.Direct | fact report, S8 | 8.Direct, D-65 |

### 1.2 Safety

| Id | Requirement | Measure | Checked by | From |
|---|---|---|---|---|
| SG-1 | No undefined behaviour, also with facts | every operation has a defined result or traps (as v1); a fact never removes a check unless the verifier re-derives it or a dominating run-time guard establishes it; there is no "trusted fact" in untrusted code | verifier rules F-1..F-9 (section 8), mutation tests that corrupt facts must be rejected | P-9, 8.Direct security |
| SG-2 | The verifier is total and fast | never panics on any input; linear-ish time (30 000 blocks in milliseconds as today [R `ir.md` 5]) | coverage-guided fuzz target `oxir_verify` (new), generated large functions | `ir.md` 5, 8.Fuzz |
| SG-3 | Ownership is verified, not assumed | every function that a pass changed passes the ownership verifier after the pass (in debug builds and tests every function, always); poll and cancel functions included | `verify_with(Ownership)` in every pass test; the opt-0/opt-1 differential | BA-P2d-01/02, 8.Perf |
| SG-4 | One clobber model | the elision rules, cursor checks, unprotected-borrow rule, bounds facts, alias facts, code motion and the async split query the same `Effects` table (section 3.6); no pass keeps a private list of "operations that can drop" | code review rule + a test that every `Op` variant has an `effects()` entry | BA-P2d-01 |
| SG-5 | Capabilities cannot be forged | the first argument of every host import call is a `cap` value of that import's interface, derived from a `main` (or `@host`, isolate entry) parameter by moves only; no arithmetic creates a `cap` | verifier rule C-1..C-4 | P-6, D-63 (2), D-64 (2) |
| SG-6 | Suspension is checked | after `split_async` no `await` remains; before it, no borrowed value is live across an `await`; every value live across an `await` is homed exactly once; the cancel path releases what the poll path owns | verifier rules A-1..A-8, ownership verifier on the split output | AS-14, AS-54, A3 item 7 |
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
  -> opt (RC elision, cursors, ... now also on async bodies; facts introduced here)
  -> split_async (IR -> IR; frame slots from liveness)                [section 5]
  -> OxiIR v2, split form (verified: no `await` remains)
  -> opt (post-split clean-up, same passes)
  -> backend-independent analyses: liveness, placement, slot assignment   [section 4]
  -> oxiscript-wasm: structuring -> emits with the slot map (no byte peephole, no localalloc)
  -> link -> meter.rs (unchanged) -> frame check
  -> (8.Direct, later) C emitter from the same split-form IR, slot map optional, facts used, edge cost map
```

Rule: **every backend consumes the split form only.** The pre-split form exists for optimisation, for bug shapes (8.S4c) and for the verifier. This keeps AS-40's one-transform property [R `async-spec.md` AS-40].

---

## 3. The core

### 3.1 What stays exactly as in v1

All of `ir.md` sections 1-6 stays normative unless a subsection below changes it: monomorphised; block parameters instead of phis; explicit `retain`/`release`; every operation defined or trapping with a `TrapKind`; `#[non_exhaustive]` `Ty`/`Op`/`Terminator`; canonical value numbering; source locations; attributes preserved by passes; NaN bits unobservable; no fused multiply-add; evaluation order = textual order of instructions; deterministic compiler output.

Why block parameters and a CFG, not phis or a sea of nodes. Block parameters are the same SSA information as phis, written as function parameters of the block (Appel [L1]; the CPS/SSA correspondence of Kelsey [L2]); Cranelift's CLIF [L8] and MLIR [L5] use them, and they make "a branch passes values" and "a block is a small function" literally true, which our ownership rules rely on (an owned block parameter consumes its argument). A sea of nodes (Click and Paleczny [L3]; the Graal IR [L4] keeps a graph IR) lets pure nodes float, but V8 left it for a CFG IR (Turboshaft) in 2025 because most JavaScript operations sit on the effect or control chain anyway, the separate effect chain caused bugs, and the CFG halved compile time and cut cache misses about 3x [L6]. Our language is effect-heavy in the same way (every RC operation, store and call is ordered), so v2 stays a CFG. Where floating pure values pay off (GVN, rematerialisation, loop-invariant motion), Cranelift's aegraph shows the right compromise: a CFG "skeleton" of effectful instructions with pure values floating only inside the optimiser, elaborated back into the CFG [L9]; v2's effect model (3.6) is what makes such a pass possible later (8.Lab card), without changing the stored form.

### 3.2 Types

v2 adds three type forms. Everything else is v1.

```rust
#[non_exhaustive]
pub enum Ty {
    // ... all v1 variants unchanged ...
    /// A capability handle of one host interface, e.g. `cap host:log@1`. Lowered to i32 at the Wasm boundary.
    /// Not managed, not nullable, no arithmetic, no comparison except `eq`/`ne` with another `cap` of the same interface.
    Cap(String),
    /// Refinement: a value of type `T` that carries facts (section 6). `refine` produces it; it is a subtype of `T`
    /// (usable wherever `T` is), erased by every backend. Printed `T!{facts}`.
    Refined(Box<Ty>, FactSet),
}
```

* **`cap I`** (SG-5). In v1 a host handle is an `i32` parameter of `main` [R `tests/programs/host.oxir`], so nothing in the IR stops a program from passing `%log + 1` or the `state` handle to a `log` import; the host checks the handle at run time. In v2 the lowering types the parameters of `main` (and of `@host` exports that receive handles, and of isolate and capsule entry points) as `cap host:x@N`, and every host import's first parameter is `cap` of its own module (`host::import_sig` already knows the interface [R `host.rs`]). The verifier then proves C-1..C-4 (section 8): a `cap` value comes only from a parameter, a block parameter, a field of a capability-holding struct or closure capture of the same type, and flows only by moves and copies. The Wasm and C backends erase it to `i32`; the ABI does not change. Capability flow becomes visible to bug shapes: "which functions can reach `host:fs`" is a reachability query over `cap host:fs@1` values (8.S4c). Isolate channel ends (`host:tx@1`, `host:rx@1`) are caps like any other; their move semantics (the parent's end answers Denied after `start_begin` [R `isolates-part1.md`]) stay a host rule in v2; an affine `cap` (consumed by an `own` import parameter, unusable afterwards) is open question Q-IR2-6.
* **`T!{facts}`** (section 6). A refined value is the same bits as `T`. Backends may use its facts; the verifier checks that every refined value is justified.
* **Nothing else.** No first-class aggregates, no tuples, no generic types: scalar replacement of small structs (8.Perf item 5) stays a pass over v2, not a type change. Vector types (`Ty::Vec`) and device buffers stay the planned slots of `contracts.md` 3.

### 3.3 Values and SSA

* Every value is defined once; its definition dominates every use (unreachable blocks excluded); canonical numbering is kept (the verifier still rejects anything else, and every pass that edits definitions calls `build::renumber`).
* **Strict SSA is a requirement, not a convenience:** the liveness algorithm of section 4 needs it (Brandner et al. [L13]), and the verifier already enforces dominance.
* **Reducible control flow.** v1 lets the verifier accept an irreducible CFG and lets the Wasm backend reject it with `OXS-E0600` [R `cfg.rs`, A3 item 5]. v2 makes reducibility a verifier rule (V-CFG-3) for the split form, because liveness (section 4.2), structuring and loop facts rely on it; the lowering already produces only reducible CFGs (A3 inserts `hpre` blocks to keep resumes reducible [R A3 2.5]). A producer that cannot keep reducibility is a compiler bug, reported with the old code `OXS-E0600` (meaning unchanged).

### 3.4 Control flow and terminators

v1 terminators stay: `br`, `br_if`, `switch` (mandatory `default`), `ret`, `trap`. v2 adds one, legal only in the pre-split form:

```rust
#[non_exhaustive]
pub enum Terminator {
    Br(Target), BrIf { cond: ValueId, then: Target, els: Target },
    Switch { value: ValueId, cases: Vec<(i64, Target)>, default: Target },
    Ret(Vec<ValueId>), Trap(TrapKind),
    /// Pre-split form only (section 5). Suspend until `on` can make progress, then continue at `resume`
    /// (normal completion of the wait) or at `cancel` (the task is being cancelled while parked here).
    Await { site: u32, on: Awaitable, resume: Target, cancel: Target },
}
```

`Awaitable` names what is waited on (section 5.2). There is no `unreachable` terminator separate from `trap unreachable`, no `unwind` edge (no exceptions, D-24), no `invoke`.

### 3.5 Instructions: what changes

v2 keeps every v1 instruction with its v1 semantics (`ir.md` section 3 table). It adds:

| Instruction | Operands -> result | Semantics | Why |
|---|---|---|---|
| `getfield.take T.f o` | `ref T -> field type` (managed field) | Moves the field's reference out: result **owned** (count 1), field set to null. The field type must be nullable, or the object must be dead afterwards (verifier O-7). Cannot trap. | async homing without the extra count (PG-5); Swift's `load [take]` [L7]; Lean's `reset` idea [L11] for the reuse pass |
| `setfield.swap T.f o, v` | `-> old` | Stores `v` (consumed), returns the old value **owned** (no release). | moves between piles (Towers) without retain/release pairs; homing updates |
| `refine x {facts} [using g...]` | `T -> T!{facts}` | No run-time effect. Introduces facts justified by its position or by its `using` operands (section 6). | facts as values (e-SSA, ABCD [L18]) |
| `assert.fact x {facts}` | `T!{facts} -> ()` | Debug builds only (`#check_facts` module attribute): checks the facts at run time, traps `assert` on failure. Removed by every backend in release builds. | differential fuzzing of the fact machinery |
| `cap.null` | — | **does not exist**: there is no way to make a `cap` out of nothing (rule C-2). Listed so implementers do not add it. | SG-5 |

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
    /// For READ_HEAP/WRITE_HEAP/DROP/RESIZE: the set of type-graph nodes that may be touched (closed world:
    /// every type is known after monomorphisation; `TypeGraph` of 8.Perf.2c). `None` = every node.
    pub touches: Option<TypeSet>,
    /// For HOST: the capability interfaces used.
    pub caps: CapSet,
}

impl Op { pub fn effects(&self, m: &Module, f: &Func, summaries: &CallSummaries) -> EffectInfo; }
impl Terminator { pub fn effects(&self) -> Effects; }
```

* **Per instruction, from one match** (every `Op` variant must have an arm; a test enumerates the variants). Examples: `getfield` = READ_HEAP on its field's type; `setfield` of a managed field = WRITE_HEAP + RC + DROP on the old value's reachable types; `array.push` = WRITE_HEAP + RESIZE + ALLOC + TRAP; `retain` = RC; `release` = RC + DROP (DROP narrowed to "leaf" when the type is pointer-free); `is_unique` = UNIQUE_TEST; `call @f` = CALL + the callee's summary; `call @import` = HOST + CALL + DROP on any closure it was given (`fn` arguments are consumed by the host, `abi.md` 5.4) + caps.
* **Call summaries** are computed once per module bottom-up over the call graph (strongly connected components iterated to a fixpoint over a finite lattice of bit sets and type sets: bounded by `|types| x |bits|` per SCC), as `CallGraphDrops` does today for drops [R `opt.rs`]. `call_closure` uses the union of the summaries of every function that some `closure.new` in the module can put behind that `fn` type (closed world; exact when an exact-target fact is present, section 6).
* **Who uses it:** the ownership verifier ("unprotected borrow": a borrow derived from a load stays valid until the next op with DROP on a type that can reach it, or WRITE_HEAP on the field it came from); RC elision (R2 protection = no DROP touching `x`'s reachable types in the window); cursors (same); bounds facts (no RESIZE touching the array's type between the fact and its use); alias facts (no reassignment, no CALL that can store); code motion and hoisting (no TRAP reordering across HOST or WRITE_*: observable order); `split_async` (SUSPEND); the placement pass of section 4.4 (a value may stay on the Wasm operand stack only across ops without effects that it conflicts with); 8.S4c bug shapes (effect edges) and the `#effects(...)` attribute of `ir.md` 1, which v2 computes and checks instead of trusting (V-ATTR-2).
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
* **Producers must emit Ownership-valid IR.** The lowering, every pass and `split_async`. In tests and debug builds every function is verified at `Ownership` level after every pass; in release builds after the last pass for functions a pass changed (SG-3). A function the model cannot explain is now a **compiler bug** with an internal error, not a silent "skip". Transition: during slices S1-S4 the skip stays (as a counted, reported number, PG-4), and S5 makes it an error once poll and cancel functions are expressible.

This is the OSSA lesson of Swift SIL: ownership attached to value-operand edges and checked by a verifier catches leaks, double consumes and uses after a consume, per function, on every compilation [L7]. Our count model is more permissive than OSSA (a value may carry a count above 1 after `retain`; OSSA has exactly one consume per owned value), and v2 keeps ours because the lowering and 8.Perf passes are built on it; it is checked with the same rigour.

**Ownership facts a pass may record** (all verified, never trusted):

| Fact | Meaning | Introduced by | Checked by |
|---|---|---|---|
| `borrow` block parameter (v1) | cursor without a count | `opt::infer_cursors` | Ownership verifier rules 1-3 of `ir.md` 4 (unchanged) |
| `own` function parameter (v1) | callee consumes one count | lowering, borrow inference | Ownership verifier (callers pass `c >= 1`) |
| `unique` (section 6) | count is exactly 1 and not sticky | `refine` after `is_unique` true edge, or fresh `alloc`/`clone`/`array.new` with no intervening escape | verifier rule F-5 |
| `leaf` type attribute | objects of this type hold no managed fields (release never frees anything else) | computed from the type graph | verifier recomputes (V-TYPE-4, today `#acyclic` is checked the same way [R `ir.md` 5]) |

**In-place update (reuse).** Perceus reuse [L12] and Lean's `reset`/`reuse` [L11] turn "allocate a new cell while the old one dies" into an in-place update when the old cell is unique. v1 already has the copy-on-write test `is_unique` and `clone` [R `ir.md` 3]. v2 needs no new instruction for reuse: `is_unique x` on the true edge produces `refine x {unique}`, and a store into a `unique`-refined object is a store into memory nobody else sees. FBIP's fully-in-place guarantee [L14] (no allocation, constant stack, checked statically) is a possible later `@expect(in_place)` built on the same fact; not part of 8.IR2.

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

* **Algorithm.** For strict SSA on a reducible CFG, live-in and live-out sets of all blocks are computed in **two passes without iteration to a fixpoint** (Brandner, Boissinot, Darte, Dupont de Dinechin, Rastello [L13]): a backward pass over a postorder of the forward CFG (without back edges) collects partial liveness; a second pass propagates the live-in set of each loop header to the blocks of its loop body along the loop-nesting forest. Our verifier already requires strict SSA, and v2 requires reducibility (3.3), so the precondition holds. On-demand queries ("is `v` live at `p`?") use the liveness-checking technique of Boissinot et al. [L12b] when a pass needs only a few answers (the async split asks per suspension point).
* **Block parameters and arguments** follow the standard treatment of phis: a block parameter is defined at the start of its block; a branch argument is a use at the end of the predecessor, on that edge only (it is live-out of the predecessor for that successor, not for the others).
* **Representation.** Per block a sparse or dense bit set over value ids (dense when the function has fewer than 4096 values, sparse otherwise; both deterministic). Memory is `O(blocks x live values)`; the generated 12 000-statement and 3000-case functions of `f1_frames.rs` are the size tests.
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
}
pub fn place_wasm(f: &Func, order: &[BlockId], fx: &EffectTable) -> Vec<Place>;
```

`place_wasm` reproduces, value by value, the decisions `peephole.rs` takes on bytes today (rules A-D and the "never-read set becomes drop" rule [R `peephole.rs` header]). It is Wasm-specific and lives in `oxiscript-wasm`, but it runs on the IR, before emission, and it may look at the effect table (a value stays on the operand stack across operations only if moving it there does not change which operation traps first or which host call sees it: the same legality condition as LLVM's WebAssembly register stackifier [L16], whose safety check rejects moves across memory writes, side effects and multi-def instructions). The async split uses its own placement (`Remat` for constants, `Slot` for everything else live across a suspension).

**Oracle for this step (slice S2):** with slot assignment switched off (one local per `Slot` value, numbered as v1 numbers them), the v2 code generator must produce **byte-identical** function bodies to v1 with `CompileOptions::reuse_locals = false` (v1's peephole output before F1) for every corpus program. This is a strict, cheap differential: any disagreement points at one value.

### 4.4 Slot assignment

Values placed `Slot` are assigned slots **per slot class**. The class function is a parameter, so one allocator serves every backend:

| Client | Slot class | What a slot is |
|---|---|---|
| Wasm backend | Wasm value type of `Ty` (`i32`, `i64`, `f32`, `f64`; `cap`, `ptr`, managed refs are `i32` on wasm32, `D-13`) | a Wasm local |
| `split_async` (section 5.4) | exact `Ty` of the value (two values share a frame field only if their types are equal, so the frame stays an ordinary typed struct the cycle collector can trace) | a frame field |
| C backend (8.Direct, optional) | C type | a C local (only to bound C compile time on huge functions; gcc and clang allocate registers themselves) |

* **Algorithm: SSA colouring in dominance order.** The interference graph of a strict SSA program is chordal, and colouring the values greedily in an order compatible with dominance (a preorder walk of the dominator tree, instructions in order, block parameters first) uses exactly as many colours per class as the maximum number of simultaneously live values of that class (Hack, Grund, Goos [L17]). We never spill (a Wasm function has as many locals as it declares; a frame has as many fields as needed), so colouring alone is the allocator: **the frame is exactly the maximum live set per class**, which is never more than F1's hull-based scan of the same values (F1's ranges contain the precise ranges). Determinism: ties broken by the lowest free slot index, slots numbered grouped by class in the fixed class order `i32, i64, f32, f64` (F1's order [R `localalloc.rs`]).
* **Interference** is "both live at one point", read from `LiveRanges`; an `Alias` value takes its target's slot and extends its liveness; a `Tee` value's first use is on the stack, its range starts at the tee.
* **Block parameters and parallel copies.** The Wasm backend passes branch arguments by pushing every argument and then setting the parameters in reverse order [R `func.rs` `moves`]: the operand stack makes the copy parallel, so no argument can be overwritten before it is read. Therefore a block parameter interferes with exactly the values live at the start of its block (other than itself), and a parameter may share the slot of its own argument when that argument dies at the edge (then the copy reads and writes the same slot; slice S3 keeps the copy for byte comparability and a later peephole may drop it). A backend that copies sequentially (C) must use a parallel-copy sequentialisation with a temporary for cycles; that is the backend's obligation, checked by `slotcheck` (4.6).
* **Parameters** keep their own slots (Wasm parameters are fixed); a value whose first reference would read the zero initialisation (none exist in verified IR, but the rule of F1 is kept as a defensive check) gets its own slot.

```rust
pub struct SlotMap { pub slot: Vec<Option<u32>>, pub classes: Vec<(SlotClass, u32 /*count*/)> }
pub fn assign_slots(f: &Func, place: &[Place], lr: &LiveRanges, class: impl Fn(&Ty) -> SlotClass) -> SlotMap;
```

### 4.5 What it replaces, and the gate

Slice S3 removes `localalloc.rs` and the byte peephole from `body.rs`: the code generator emits `local.get/set/tee` from `Place` and `SlotMap`. Gate (PG-2, PG-3): for every corpus program, at opt 0 and opt 1, every target and metered: results identical; the instruction sequence of every body equal to v1's **up to a renaming of local indices** (checked by normalising both bodies); declared locals `<=` v1 per function; therefore fuel `<=` v1 with a difference of at most `ceil(locals_removed / 8)` per call (the locals-entry charge [R `cost.rs`]); frames `<=` F1. Goldens of `oxiscript-wasm/tests/golden` re-blessed with that reason. Expected effect: frames shrink where F1's hulls were loose (functions with long `if`/`else` chains and loops whose values die early) [M].

### 4.6 `slotcheck`: translation validation of slot assignment

Colouring is easy to get subtly wrong (a forgotten interference at a loop back edge, a parameter that clobbers a live argument). Cranelift's register allocator is checked per compilation by a symbolic checker: an abstract interpretation over the allocated code in which every physical location holds the symbolic name of the virtual value it contains (or "unknown"/"conflicted"); every read must find the right name; on control flow the states are joined to a fixpoint; it gives no false positives and runs under fuzzing [L10]. v2 ships the same for slots:

* input: the IR function, its `Place` and `SlotMap`, the layout order;
* state: per slot, the value id it holds (or `Unknown`/`Conflict`);
* transfer: a definition writes its slot; an `Alias` read reads its target's slot; branch arguments then block parameters as a parallel move; at joins, the meet of predecessor states;
* check: every use of a `Slot` value reads a slot holding exactly that value; reports the first failing (block, instruction, value).

It runs in debug builds and tests on every compiled function, in the `ir2_diff` harness and in fuzzing; it is linear in instructions times live slots per block, with a fixpoint bounded by the loop depth (the lattice has height 2 per slot). It does not prove the allocator correct; it proves each output correct, which is what a differential and fuzzing campaign needs ("checking a result is usually easier than computing it" [L10]).

---

## 5. Suspension and resumption as IR

### 5.1 Today [R]

The lowering already works in two phases inside `oxiscript-lower`, but the first phase is not a verified IR form [R `async_split.rs` header, `implementation-a3.md` 2]:

1. The async body is lowered "as if `await` did not suspend": each suspension point is a loop `check -> (ready | park -> check)`; `check` polls the awaited thing (a `Pending` through its `poll` closure, a `Task` cell, an `OpCell` of a host operation) and the fail-fast flag of an enclosing `tryScope`; `park` registers the waker and ends in a call of the marker `@__park(site, operands...)`, an `oxi:rt` import that exists only while the pass has not run.
2. `async_split` adds the dispatch block (`switch state`, 0 = start, k = resume at site k, trapping default, -1 done, -2 cancelled), one `resume_k` per site, rewrites every park into "store `state = k`, return 0", inserts `hpre` blocks in front of loop headers so resumes keep the CFG reducible, generates `f__cancel` from the sites (cancel the awaited child or host operation, then the children of every open scope innermost first, then run the registered `defer` closures, set state -2), and **homes** every value live into any re-check block: a frame field `h_<value>` written right after the definition and read at every use, holding a reference of its own; the static owned counts of the unsplit function are surrendered at each park and re-acquired at each resume.
3. F2 added the await trampoline (the `poll` closure counts nesting in the global `@async.depth`; at 64 levels the callee is handed to a driver task) and block-scoped `defer` (an async function keeps the closure on the frame's `defers` stack; leaving the block pops and runs it) [R `implementation-f2.md` 1-2].

What this costs: poll and cancel functions fail the RC model and are not optimised [R A3 item 7]; a homed struct is always cloned before a write, because the field's own reference makes it look shared [R A3 item 2/4]; a homed value lives until the frame dies (AS-16 relaxed); each `await` costs about 2.4 KB of Wasm [R A3 item 5]; and nothing downstream of the lowering (optimiser, bug shapes, verifier) can see where a program suspends.

### 5.2 The pre-split form

An `async` function in pre-split form is an ordinary function with attribute `#async(R)` whose body contains **`await` terminators** where today's `@__park` markers are, and **`cancelled` terminators** at the end of its cancellation paths.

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
* **The cancellation path is explicit IR.** Today `f__cancel` is generated by the split from a per-site table, so the cancel code is invisible to every analysis. In v2 the lowering emits, for each `await`, the cancel target block with exactly what today's generated cancel does for that state: cancel the awaited child (`call_closure` of the `Pending`'s `cancel`, the scheduler cancel of a `Task`, the interface's `op_cancel` for a host operation), cancel the children of the open scopes innermost first, run the open `defer`s innermost first, release the owned values that are live, and end in `cancelled`. Because the set of open defers at each site is static (F2 §2: "the number to run at each exit is static"), the cancel path calls them in order.
* **Semantics of `await` for the RC model** (section 5.3): parking runs other tasks, which may write any object reachable from shared state and may drop any reference that is not owned by this task. So `await` has the effects `SUSPEND | CALL | DROP | WRITE_HEAP | WRITE_GLOBAL | HOST` on every type (3.6). Owned values and borrowed function parameters (the frame owns them) stay valid; **a borrow derived from a load does not survive an `await`** (A-2). This is the "unprotected borrow" rule of `ir.md` 4 with `await` added to the list of operations that can run arbitrary code; it is exactly what makes the source rule AS-14 checkable on the IR.
* `cancelled` is a function exit for the balance rule: all owned counts are 0 there.

### 5.3 The split: `split_async` (IR -> IR, one pass, before every backend)

Input: a verified pre-split module. Output: a verified split module with exactly the shape of today's lowering (frame struct `AF_f`, `@f`, `@f__poll` with `#async_poll`, `@f__cancel`, the three `Pending` closures, the F2 wrappers), and no `await` or `cancelled` left (V-ASYNC-1). It runs once, in `oxiscript-ir` (or a small `oxiscript-async` crate), so the Wasm backend, `oxi-native` (it consumes Wasm) and 8.Direct never see suspension (AS-40's reason kept).

Two modes:

* **Mode `compat` (slice S6):** reproduces today's homing (store at definition, load at every use, surrender and re-acquire counts), today's site numbering, `hpre` blocks and the generated cancel function. Its oracle is strict: the split output **prints identically** to today's `async_split` output for every async program in the corpus (`async_a3_twice.oxir` and every async test program), so the final Wasm is byte-identical (PG-1).
* **Mode `slots` (slice S7, the optimisation):**
  1. **Spill at the suspension, reload at the resume** (the CoroSplit discipline of LLVM: values live across a suspend point are spilled to frame slots and reloaded as needed [L19]). For each `await` site `k`, the set `X_k` = values live into `resume` or `cancel` (liveness of section 4.2, on the pre-split CFG). The park block stores every value of `X_k` into its frame slot, managed values **moved** in (`setfield`, consuming: no retain), then stores `state = k` and returns 0. `resume_k` reloads them: scalars with `getfield`, managed values with **`getfield.take`** (owned, field nulled). The cancel entry for site `k` does the same reloads and branches to the lowering's cancel path. Counts are exactly those of the unsplit program: no surrender/re-acquire, no extra count, so a unique struct stays unique across an `await` and copy-on-write updates it in place (PG-5).
  2. **Frame slots by colouring** (section 4.4 with class = exact `Ty`, managed slot fields typed `T?` so `take` can null them): two values share a frame field if no `await` site has both live across it. This is the "overlapping generator locals" layout of Rust: a local live across only some suspension points may share storage with others that are never live at the same suspension point [L20] (Rust needed a second fix for padding regressions in about 8% of async functions [L20]; our frame fields are word-sized or 8-byte scalars in a struct laid out by `modlayout.rs`, so padding is reported by PG-6, not assumed away).
  3. **A suspension that does not happen costs nothing extra.** Awaiting a callee that completes synchronously (AS-43) never reaches the park block, so no spill and no reload run; today a homed value pays a store at its definition and a load at every use on every path [R A3 2.3]. Expected effect: lower fuel on hot paths through async code [M].
  4. **Loops.** Resumes into a loop body keep using today's `hpre` construction (A3 2.5): the split output must stay reducible (V-CFG-3).
  5. **Constants and `uninit`** are rematerialised (F2 §3), never stored.
  6. **F2 trampoline and defers.** The `poll`/`take`/`cancel` closures and `@async.depth` are generated exactly as today (the decision lives in the `poll` closure, not at await sites [R F2 §1], so it is independent of the split mode). In mode `slots`, a defer in an async function whose open set is static at every exit and every cancel edge is called directly; the frame's `defers` stack remains only for defers registered in loops with a dynamic count [P; measure the saving, M].

Cost: one pass over the function plus liveness; linear in instructions times awaits (each `await` site queries liveness once).

### 5.4 What the IR now lets optimisations see

* **RC elision and cursors on async code** (PG-4): poll and cancel functions pass the ownership verifier, so `opt` stops skipping them. Elision runs on the pre-split form, where an `await` is one operation with known effects instead of a dispatch switch and a return.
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

---

## 6. Facts for 8.Perf and 8.Direct

### 6.1 The rule

**A fact is never trusted.** Every fact a backend or pass relies on is either re-derived by the verifier from the IR around it, or established by a run-time check that dominates its use. There are no "trusted facts" (no `#assume`, no `noalias` attribute an analysis may set without proof), in trusted or untrusted code, because the same IR feeds the Wasm backend (where a wrong fact gives wrong results inside the sandbox) and 8.Direct (where a wrong `restrict` or a removed bounds check is C undefined behaviour, i.e. a memory-safety hole with no sandbox behind it, 8.Direct security). LLVM's experience is the warning: optimisations that made contradicting assumptions about undefined values produced end-to-end miscompilations until the semantics were repaired (Lee et al. [L21]); Rust needed a full aliasing model (Stacked Borrows, then Tree Borrows [L22]) to say when `noalias` is justified. OxiScript avoids the problem by construction: it has no undefined behaviour to exploit, and a fact is a checked certificate, not a promise.

**How facts are represented: refinement values (e-SSA).** ABCD eliminates bounds checks by first putting the program into *extended SSA*: at each conditional branch and each check it inserts a new name (a π-assignment) for the tested variables, so a fact learned on one edge belongs to a distinct SSA value; then it proves `x < A.length` as a shortest path in an inequality graph over those names, on demand [L18]. v2 adopts the representation (not the solver): a fact is attached to a **refined value** produced by `refine`:

```text
%ok: bool = lt %i, %n
br_if %ok, body(), exit()
body:
  %i1: i32!{lt(%n)} = refine %i {lt(%n)}          ; justified by the edge: the only predecessor branches on lt %i, %n
```

Uses that want the fact use `%i1`; all others may keep using `%i`. Backends erase `refine` (it is an alias, `Place::Alias`, 4.3). The verifier checks each `refine` locally.

```rust
pub struct FactSet(SmallVec<[Fact; 2]>);
#[non_exhaustive]
pub enum Fact {
    // integers (operands are SSA values or constants)
    Lt(Operand), Le(Operand), Ge(Operand), Gt(Operand), Ne(Operand),
    InBounds(ValueId),        // 0 <= x < array.len(a) for array/str value a, at the point of the refine
    // references
    NonNull,                  // a T? value that is not null (unopt cannot trap)
    Distinct(ValueId),        // not the same object as the given managed value
    Unique,                   // reference count exactly 1, not sticky (copy-on-write test would say true)
    Variant(String),          // a union value of this variant (field access needs no tag test)
    Target(String),           // a closure value whose function is @name (call_closure may become call)
}
```

### 6.2 How a fact is introduced and justified

| Justification | Rule (checked by the verifier, rule numbers of section 8) | Facts it can give |
|---|---|---|
| **J1 Edge guard** | the `refine` is in a block whose **only** predecessor edge is the true (or false) edge of a `br_if` on a `cmp`/`is_null`/`is_unique`/`eq`-of-references whose operands are the refined value and the fact's operand (F-2); or a `switch` case edge on `tag u` (variant) | `Lt/Le/Ge/Gt/Ne`, `NonNull`, `Unique`, `Distinct`, `Variant` |
| **J2 Construction** | the refined value is the result of `alloc`, `clone`, `array.new`, `array.empty`, `array.const`, `str.*` producers or `closure.new`, and no operation between the definition and the `refine` lets it escape (no consuming use, no `retain`) (F-3) | `Unique`, `Distinct(v)` for every `v` defined before it, `Variant` (allocation fixes the tag), `Target(@f)` |
| **J3 Derivation** | a fixed, small rule set over already-justified facts, each rule one line in the verifier (F-4): `x < n` and `n <= array.len(a)` (from `n = array.len a`, or a refined `n` with `Le`) gives `InBounds(a)` when also `x >= 0`; `x >= 0` from a constant, an unsigned type, or `Ge(0)`; `x < n` with `n <= MAX` gives "`x + 1` does not overflow"; transitivity through constants only | `InBounds`, `Ge(0)`, no-overflow on `add x, 1` |
| **J4 Guarded region (versioning)** | a pass duplicates a region behind a run-time check (J1) whose true edge enters the copy with refined values; the false edge enters the unchanged original | any J1 fact, at region granularity |

There is no J5 "an analysis said so". Analyses (range analysis, an ABCD-style solver, alias analysis, cursor inference) are untrusted producers: they decide *where* to put `refine` and guards; the verifier decides whether each one is justified.

### 6.3 How a fact stays valid: kills

A fact describes the moment of the `refine`. Uses later in the function rely on it only while nothing could have changed it. The verifier computes, by a forward "available facts" dataflow (must-analysis: intersection at joins; reducible CFG, so it converges in loop depth + 2 passes), which refined values are still valid at each use, with these **kills**, taken from the effect table (3.6):

| Fact | Killed by |
|---|---|
| `InBounds(a)` | any operation with `RESIZE` whose `touches` may include `a`'s type (`array.push`, `array.pop`, a call whose summary has `RESIZE` on that type, `await`) |
| `Unique` | `retain` of the value or of an alias; any consuming use (it moves away); `await` (other tasks run) |
| `Distinct(b)` | never (object identity does not change); the fact is about identity, and two distinct arrays never share a data block: `array.*` producers and `clone` always make a new data block, and there are no slice views (D-47 rejected them; `abi.md` array layout: a header with its own data pointer [R `func.rs` `elem_addr`]). A test asserts this layout invariant for every array producer |
| `NonNull`, `Variant`, `Target` | never for an SSA value (a value does not change; a field re-read is a new value) |
| `Lt/Le/Ge/Gt/Ne` on scalars | never (SSA scalars are immutable) |

A use of a refined value at a point where its fact is killed is a verifier error (F-6). This is the same clobber model as the unprotected-borrow rule and RC elision (SG-4), so a bounds fact cannot survive a call that can `pop` the array for the same reason a borrow cannot survive a call that can drop its object.

### 6.4 Who uses facts, and what happens if one is wrong

| Fact | Wasm backend uses it to | 8.Direct uses it to | If the producer was wrong |
|---|---|---|---|
| `InBounds(a)` on the index of `array.get/set a, i` | omit the bounds compare and the trap block (`elem_addr` [R]) | omit the check, index the data pointer directly | the `refine` is not justified or is killed: **verifier error**, the module is not compiled. With `#check_facts` (tests, fuzzing) every use also runs `assert.fact`, trapping `assert`, so a verifier bug is caught by the differential |
| `NonNull` | omit `unopt`'s null test | same | same |
| `Variant(V)` | omit the tag test of a variant field access (v1 already elides it after a dominating `switch` [R `ir.md` 4]; v2 makes the reason explicit) | same | same |
| `Unique` | skip `is_unique` and the `clone` branch (in-place update) | same; also lets reuse write into the old cell | same |
| `Distinct(b)` | nothing (Wasm cannot express it) | emit `restrict` on the two array data pointers in the region where both are refined | same |
| `Target(@f)` | `call @f` instead of `call_indirect` | direct call, inlining | same |

The safety argument: the only operations a backend may omit because of a fact are checks that the verifier has proved cannot fail at that point (SG-1). The verifier is the trusted base; it is small (each rule is local), deterministic, fuzzed (`oxir_verify`) and covered by mutation tests that corrupt every fact kind and expect a rejection (section 10.4).

### 6.5 Bounds without versioning: trap anticipation

Our language has no `catch` (D-24, `AGENTS.md` 4) and after a trap the instance is never called again, only discarded [R `abi.md` 3.4]. So the **memory writes a doomed call makes before its trap are unobservable**; only host calls (log lines, files, sockets) and the trap kind are observable. That allows a cheap form of bounds-check hoisting that languages with exceptions cannot use:

* In a counted loop `for (const i of range(lo, n))` whose body accesses `src[i]` on every iteration (the access block is executed on every iteration that reaches the latch: it post-dominates the body entry within the loop) and has no other exit, the check `n <= array.len(src)` (plus `lo >= 0`) may be moved in front of the loop as one compare that traps `bounds`, **provided** no operation with `HOST` or `SUSPEND` effects and no other operation that may trap lies on any path from the loop entry to the access (the other traps must themselves be proven impossible, or the trap kind could change from, say, `overflow` to `bounds`), and `src` is not resized in the loop (F-6 kill rule).
* Then every `src[i]` in the loop gets `InBounds(src)` by J3 from the hoisted guard's edge (J1) and the loop bound.
* Effect on results: none (same trap kind; no observable effect is skipped). Effect on fuel: lower (the trap happens earlier, and every iteration saves the compare). This is inside the 8.Perf equivalence rule (opt 1 may complete or trap with less fuel, never more) [R `ir.md` 4 "Optimisation levels"].
* Where the anticipation conditions fail (an early `break`, a host call in the body), the bounds check stays; versioning (J4) is not used on the Wasm path in 8.IR2, because on the slow path the guard adds fuel and could turn a `bounds` trap at the budget's edge into an out-of-fuel trap (opt 1 must never trap where opt 0 does not). 8.Perf may revisit this with measurements.

### 6.6 Facts and fuel: the target-independence rule

Every pass that changes Wasm operators changes D-48 units (the unit is defined on the Wasm the canonical lowering emits, section 7). Therefore:

* **Fuel-relevant passes are target-independent.** Every pass that runs before the Wasm code generator runs identically for every target (the interpreter path, native fuel-on, the playground and 8.Direct see the same split-form IR).
* **8.Direct-only transformations run after the edge cost map is computed** (section 7.3) and charge from it. Loop versioning for `restrict` (J4 with `Distinct`) is such a transformation: the fast copy of a block charges the cost of the original block. So 8.Direct's units equal every other executor's units by construction (8.Direct gate, D-48), whatever it does with facts.

### 6.7 Exact types

After monomorphisation every value has an exact static type except two kinds of values whose dynamic shape varies: union values (which variant) and closure values (which function). `Variant` and `Target` facts cover both. Interfaces as values do not exist (F-5 in the survey [R `oxiscript-optimization-survey.md` 4.3]); if they arrive, an exact-implementation fact joins the list with J1 (a type test) and J2 (construction) justifications.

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
* **`#uncharged` becomes a verified block attribute in the split form**, set only by `split_async` on dispatch, resume and park blocks. Honouring it in the native meter (AS-60's schedule independence on native fuel-on builds) is a cost-table change (units move down), outside this wave; v2 only makes the marking trustworthy so that change becomes a one-line meter rule later.

### 7.3 Units for a backend without Wasm (8.Direct)

8.Direct must charge "budget units identical to the other executors" [R roadmap 8.Direct gate] without emitting Wasm. v2 defines the unit for such a backend as **the D-48 cost of the canonical Wasm lowering of the same split-form IR**:

* The Wasm code generator, given a function, can also return an **edge cost map**: for every IR block, the D-48 cost of the Wasm it emits for the block's instructions, and for every CFG edge, the cost of the branch glue (argument moves, `br`, `br_if`, structuring wrappers) charged on that edge. It is computed with `cost::op_cost` on the emitted body before linking, by the same segment rules as `meter.rs` restricted to one function.
* 8.Direct charges `budget -= block_cost` at each block entry and `edge_cost` on each edge, plus the locals-entry charge, plus the bulk and grow rules, and calls into runtime support pay what the metered runtime support pays (8.Direct links the metered runtime or charges its recorded per-call costs; that choice belongs to 8.Direct).
* **Obligation:** on every corpus and fuzz program, the 8.Direct total equals native `fuel: on` exactly (the 8.Direct gate already demands identical units). The edge cost map is unit-tested against the meter: for each function, the sum of the map along every executed path of a test run equals the metered count (a per-function differential using `meter::instrument` on a module containing only that function).
* Trap points: 8.Direct checks the budget at the same kinds of points as the meter (loop headers, calls, exits, before host calls); since a trap ends the instance and only host calls are observable, a budget trap is precise with respect to everything observable when a check precedes every host call.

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
| Backends without Wasm (8.Direct, `micro`) | edge cost map of the canonical lowering (7.3) | must reproduce Wasm structuring regions (Beyond Relooper's `loop`/`if`/`else` nesting) inside a C or native backend: the IR would have to carry Wasm's structure |
| This wave's gate | identical fuel (PG-1) holds | impossible by definition (every number moves); would need its own differential and its own re-recorded `RECORDED` table |

**Recommendation (by D-63's criterion: predictable for programmers and models):** do **not** adopt v3 in 8.IR2. Keep D-63 point 3 as decided. Two reasons dominate: v3 ties the common unit to one interpreter's internal structure (less predictable over time, not more), and it cannot share a slice with the "identical fuel" migration gate. Instead, in slice S9 (optional, OxiPerf only), add a meter mode `region` behind a flag that implements v3 exactly as 5b describes, and measure two numbers on GitHub runners and on the night machine: native `fuel: on` overhead with `region` against `segment`, and agreement with wasmi per program. If `region` is both faster natively and within a few percent of wasmi, the owner has a measured case for a v3 decision later; nothing in v2 has to change for it (the meter stays a separate pass). This is open question **Q-IR2-1** for the owner, because D-65 proposes v3 for this wave and D-63 point 3 says no.

A cheaper idea to measure in the same slice: the **tail** (wasmi charges skipped operators) comes from code after an early exit inside one region. The code generator could place the code after a loop-condition `br_if` exit into its own region when it is large, lowering wasmi fuel (and the calibration spread) without changing D-48 units or engines. Whether this is worth anything is unknown [M].

---

## 8. Verifier rules

The v2 verifier keeps every v1 check (`ir.md` section 5) and its guarantees: it never panics on any input (a pre-pass checks every id, target and the canonical numbering first), types nest at most 64 levels, dominators by Cooper-Harvey-Kennedy over reverse postorder. Every rule below has a stable id; the verifier reports `VerifyError { rule, func, block, inst, msg }` so tests and bug reports can name the rule. Rules marked **(O)** run at `VerifyLevel::Ownership` only; **(P)** only in the pre-split form; **(S)** only in the split form.

### 8.1 Structure, types, values (v1 kept, v2 additions marked new)

| Rule | Check |
|---|---|
| V-STRUCT-1..n | all v1 structural checks: unique names, existing symbols, canonical numbering, entry block without parameters, block argument counts and types, `ret` matches results, switch keys fit, constants fit (v1 `ir.md` 5) |
| V-TYPE-1 (new) | `Ty::Cap(I)`: `I` is `host:<name>@<N>` and names a granted interface when verified with interfaces; a `cap` is never `Opt`, never an array element, never a managed field of a non-capability struct type unless the struct is marked `#caps` (capability bundles of 8.4 isolates) |
| V-TYPE-2 (new) | `Ty::Refined(T, facts)`: `T` is not itself `Refined`; every fact kind is legal for `T` (integer facts on integers, `InBounds` on `i32`, reference facts on managed types, `Variant` on a union `ref`, `Target` on `fn`) |
| V-TYPE-3 (new) | a refined type is accepted wherever its base type is (subtyping by erasure); a base type is never accepted where a refined type is required |
| V-TYPE-4 (new) | type attribute `#leaf` recomputed (no managed field reachable) and must match; `#acyclic` checked as in v1 |
| V-SSA-1 | every value defined once, definition dominates every use (v1) |
| V-CFG-1 | every block target exists, argument count and types match (v1) |
| V-CFG-2 (new) | no edge enters the entry block |
| V-CFG-3 (new, S) | the reachable CFG is reducible (DJ-graph test or the RPO back-edge test with dominance: every retreating edge goes to a dominator) |
| V-ATTR-1 | unknown attributes preserved (v1) |
| V-ATTR-2 (new) | `#effects(...)` on a function, when present, is a superset of the computed effects (3.6); a function attribute can only promise less than the truth by being absent |

### 8.2 Instructions (new and changed)

| Rule | Check |
|---|---|
| V-OP-TAKE | `getfield.take T.f o`: `f` is a managed field; its type is nullable, or `o` has no use after the take other than `release` (the object dies) |
| V-OP-SWAP | `setfield.swap T.f o, v`: `f` managed, `v` has the field type, result has the field type |
| V-OP-REFINE | `refine x {facts}`: result type is `Refined(ty(x), facts)`; justification rules F-1..F-5 |
| V-OP-ASSERT | `assert.fact x {facts}`: `x` is a refined value carrying at least those facts; only in modules with `#check_facts` |
| V-OP-HOST (changed) | a call of a host import: the first parameter of the import's signature is `cap I` with `I` the import's module; plus the v1 typed-boundary rules (`host::verify_imports`) |

### 8.3 Capabilities

| Rule | Check |
|---|---|
| C-1 | a value of type `cap I` is defined only as: a function parameter, a block parameter, the result of `getfield` of a field of type `cap I`, the captured field of a closure env, or a `refine` of a `cap` value |
| C-2 | no instruction produces a `cap` from a non-`cap` operand (no `conv`, `bitcast`, `const`, `select` of caps from scalars; `select` between two caps of the same interface is allowed) |
| C-3 | a `cap` value is never an operand of arithmetic, ordering comparison or conversion; `eq`/`ne` only between two caps of the same interface |
| C-4 | exported functions with `cap` parameters are `main`, `@host` exports declared to receive handles, and isolate/capsule entry points; the lowering's `needs` checks (`OXS-E0400`, `OXS-E0402`) stay authoritative for which interfaces those are |

### 8.4 Ownership (O)

| Rule | Check |
|---|---|
| O-1 | the static owned-count model of `ir.md` section 4 holds: consuming uses need `c >= 1`; `release` needs `c >= 1`; at every join all incoming counts agree; at `ret` and `cancelled` all counts are 0; trap paths exempt |
| O-2 | borrowed values (`getfield`, `array.get`, `global.get`, `str.const`, `borrow` block parameters) are used only while protected: no intervening operation whose effects (3.6) include `DROP` on a type that can reach the borrowed object or `WRITE_HEAP` on the field it was read from, and no `await` (P) |
| O-3 | `borrow` block parameter rules 1-3 of `ir.md` 4 (cursors), unchanged, using the effect table |
| O-4 | a call operand that the callee only borrows and that the call can drop (callee summary has `DROP` on its type) must have its own count, unless it is a borrowed function parameter (BA-P2d-01/02 rule) |
| O-5 | `getfield.take` result has count 1; `setfield.swap` consumes `v` and its result has count 1 |
| O-6 | `refine`, `opt`, `unopt` are aliases: they share the root's count |
| O-7 | `is_unique` operand is a non-null reference with `c >= 1` or protected |

### 8.5 Async (pre-split and split)

| Rule | Check |
|---|---|
| A-1 (P) | `await` and `cancelled` appear only in functions with `#async(R)` |
| A-2 (P, O) | no value that is only borrowed-from-a-load (O-2 class) is live across an `await`; borrowed function parameters and owned values may be |
| A-3 (P) | `await` sites are numbered `1..k` without gaps or duplicates within a function (site 0 is the start state) |
| A-4 (P) | every value in `on` is live at the `await` |
| A-5 (P) | every path from an `await`'s `cancel` target ends in `cancelled` or `trap`, never in `ret`; every path from the function entry or a `resume` target ends in `ret` or `trap` or reaches an `await`, never `cancelled` |
| A-6 (P, O) | at `cancelled` all owned counts are 0 (O-1 applied to cancel paths) |
| V-ASYNC-1 (S) | no `await`, no `cancelled`, no `#async(R)` attribute remains; `#async_poll` functions have the signature `(ref AF_f) -> i32` |
| V-ASYNC-2 (S) | `#uncharged` appears only on blocks created by `split_async` (the split records them in a module-level list the verifier compares against) |

### 8.6 Facts

| Rule | Check |
|---|---|
| F-1 | a `refine` names exactly one justification: an edge (J1), a construction (J2), a derivation (J3) |
| F-2 (J1) | the `refine` is in a block with exactly one predecessor edge; that edge is the `then` or `els` edge of a `br_if` whose condition is a `cmp`/`is_null`/`is_unique`/reference `eq`/`ne` with operands `{x, operand}` (or a `switch` case edge on `tag x`), and the fact matches the comparison and the edge's polarity |
| F-3 (J2) | the refined value is the direct result of a producer listed in 6.2 and has no consuming use, `retain` or escape between its definition and the `refine` |
| F-4 (J3) | each derived fact follows from facts available at the `refine` by one rule of the fixed set in 6.2, with all premises valid (F-6) at that point |
| F-5 | `Unique` only on a managed value whose static owned count at the `refine` is exactly 1 (O) |
| F-6 | at every use that relies on a fact (an `array.get/set` index or object, `unopt`, a variant field access, `call_closure` turned direct, a backend reading the type), the fact is available: not killed on any path from the `refine` by the kills of 6.3 |
| F-7 | backends rely only on facts carried by the operand's type at the use; there is no side table of facts |

### 8.7 Slots (checked by `slotcheck`, section 4.6; not part of `verify`)

| Rule | Check |
|---|---|
| S-1 | every `Slot` value has a slot of its class; parameters keep their own slots |
| S-2 | symbolic execution: every use of a `Slot` value reads a slot that holds exactly that value on every path |
| S-3 | block arguments then block parameters behave as a parallel move (Wasm) or as the backend's declared sequentialisation (C) |

### 8.8 Cost

The verifier is linear in instructions for 8.1-8.3 and 8.6 F-1..F-5; O-1..O-7 are the forward dataflow of `check_func` (today linear-ish; BA-P2d-03's cubic case was fixed by blaming all blocks per round [R]); F-6 is one forward must-dataflow over bit sets of refined values (converges in loop depth + 2 passes on reducible CFGs). Large-function tests (12 000 statements, 3000 cases, 300 awaits, 30 000 blocks) bound it [M: must stay within PG-8].

---

## 9. Text form `oxiir 2`, reading `oxiir 1`, migration

### 9.1 Grammar changes (additions to `ir.md` section 2)

```text
File       = "oxiir" ( "1" | "2" ) Module-header { Decl } ;
Ty         = ... | "cap" Interface | Ty "!" "{" Fact { "," Fact } "}" ;
Interface  = STRING ;                                   (* "host:log@1" *)
Fact       = ("lt"|"le"|"ge"|"gt"|"ne") "(" Operand ")" | "inbounds" "(" Val ")" | "nonnull" | "unique"
           | "distinct" "(" Val ")" | "variant" "(" Ident ")" | "target" "(" "@"name ")" ;
Operand    = Val | INT ;
Inst       = ... | Result "=" "getfield.take" FieldRef Val
                 | Result "=" "setfield.swap" FieldRef Val "," Val
                 | Result "=" "refine" Val "{" Fact { "," Fact } "}"
                 | "assert.fact" Val "{" Fact { "," Fact } "}" ;
Terminator = ... | "await" INT "[" [ Val { "," Val } ] "]" "," "resume" Target "," "cancel" Target
                 | "cancelled" ;
Func attrs = ... | "#async(" Ty ")" | "#form(presplit)" ;  (* module attribute #form(presplit|split), default split *)
Block      = label [ "(" ... ")" ] { "#" Attr } ":" ... ;     (* block attributes: #uncharged *)
```

Examples:

```text
export func @main(%log: cap "host:log@1") -> void { ... }
%i1: i32!{lt(%n), ge(0)} = refine %i {lt(%n), ge(0)}
%x: ref Node? = getfield.take AF_f.s3 %frame
await 2 [%pend], resume check2(), cancel cancel2()
```

### 9.2 Reading `oxiir 1`

The v2 parser accepts both headers. An `oxiir 1` file is parsed with the v1 grammar (no `cap`, no facts, no new instructions or terminators; a v2-only keyword in a v1 file is a parse error naming the version) and produces a v2 `Module` with: `#form(split)`; host handles typed `i32` as written. A v1 module is **verified at `Core` level with the capability rules relaxed** (`VerifyOptions::v1_compat = true`: C-1..C-4 and V-OP-HOST's `cap` requirement off) because v1 programs pass plain `i32` handles; it can be upgraded with `ir2::upgrade_caps(&mut Module, &[Interface])`, which retypes the parameters of `main` and every value that flows only into host-handle positions, and fails (leaving the module unchanged) if a handle is computed. The printer always writes `oxiir 2`. `parse(print(m)) == m` holds for v2 modules; for a v1 text `t`, `print(parse(t))` is the v2 text of the same module, and the v1 golden suite checks that `parse_v1(t)` and `parse(t)` give the same module modulo the form attribute.

### 9.3 Migration of the lowering, code generator and goldens

| Component | Change | Slice |
|---|---|---|
| `oxiscript-ir` types, printer, parser, verifier | new variants and rules; `check_func` moves into `verify.rs` (Ownership level); effect table | S1, S4 |
| `oxiscript-ir::opt` | uses the effect table instead of private lists (`CallGraphDrops` becomes the DROP part of the call summaries); runs on pre-split and split forms | S4, S5 |
| `oxiscript-lower` | types host handles as `cap`; async bodies end parks in `await` and emit explicit cancel paths ending in `cancelled`; `async_split.rs` moves into `oxiscript-ir` (or `oxiscript-async`) as `split_async` mode `compat` | S1 (caps), S6 (async) |
| `oxiscript-wasm` | `layout::order` moved to the IR; `place_wasm` replaces `peephole.rs`; `assign_slots` replaces `localalloc.rs`; `cap` erased to i32; `refine` erased; `getfield.take`/`setfield.swap` lowered; edge cost map | S2, S3, S8 |
| `meter.rs`, runtime, `oxi-native` | unchanged (meter mode `region` only in S9, flag-gated) | S9 |
| goldens: `oxiscript-ir/tests/programs/*.oxir` | kept as `oxiir 1` files (they test v1 reading) and a second copy upgraded to `oxiir 2` | S1 |
| goldens: `oxiscript-lower/tests/golden/async_a3_twice.oxir` | unchanged until S7 (S6 must print identically); re-blessed in S7 with the reason "split mode slots: spill at park, take at resume, shared frame slots" | S6, S7 |
| goldens: `oxiscript-wasm/tests/golden` | unchanged through S2; re-blessed in S3 with the reason "IR slot assignment: same instructions, local indices renumbered, fewer declared locals"; every changed file checked by the alpha-equivalence normaliser (4.5) | S3 |
| `fuel_cost_t7.rs::RECORDED` | re-recorded in S3 (only lower numbers allowed, as F1 did [R `frames-f1.md` Fuel]) and S7 (async programs only, lower only) | S3, S7 |

Rule for every golden re-bless: the commit message and the slice note state the reason and the oracle that justifies it (byte equality, alpha-equivalence, or "results identical and fuel lower"); a golden is never re-blessed to make a test pass without a reason.

---

## 10. Testing and proof obligations

### 10.1 The differential harness `ir2_diff`

One harness, in `oxiscript-wasm/tests` (or a small `oxiscript-ir2-diff` test crate), compiles every corpus program twice, through the v1 path (kept behind `CompileOptions::pipeline = V1` until S9 ends; the v1 code is deleted only after the BAD ACTOR round) and the v2 path, at opt 0 and opt 1, targets `device`/`web`/`server`, plain and metered, and compares:

| Oracle | Used by slices |
|---|---|
| **byte equality** of the final linked Wasm | S1, S2 (against v1 `reuse_locals = false`), S4, S6 |
| **alpha-equivalence** of every function body (instruction sequences equal after renaming local indices; declared locals of v2 `<=` v1) | S3 |
| **behaviour**: results, trap kinds, log lines, leak counts (debug runtime `stale_object` check and `live_objects` after `collect_cycles` + `deinit`), and fuel `v2 <= v1` per call, first call included | S3, S5, S7, S8 |
| frame values per function `<=` F1; async frame bytes `<=` A3/F2 | S3, S7 |
| `wasmi` against native `w2c2` (`fuel: on`) on the v2 output: identical results and identical units | every slice that changes Wasm (S3, S7, S8) |

Every disagreement prints the function, the first differing instruction and the IR of both pipelines. The harness also runs over the generators of 10.3 with fixed seeds (at least 5000 programs per slice gate, D-65 / 8.Direct's figure).

### 10.2 Fuel and results obligations per kind of change

* **Representation change** (S1, S2, S4, S6): byte-identical Wasm, therefore identical fuel and results on every engine. No re-bless.
* **Code generation change without new optimisation** (S3: slots): alpha-equivalent bodies; fuel lower by exactly the locals-entry term; results identical; the formula is checked per call (`fuel_v1 - fuel_v2 == sum over entered functions of (ceil(locals_v1/8) - ceil(locals_v2/8))`).
* **Optimisation** (S5, S7, S8): the 8.Perf equivalence rule [R `ir.md` 4 "Optimisation levels"]: same results, trap kinds, log lines and leak counts; fuel never higher per call, first call included; out-of-memory at the limit best effort (the owner's 2026-12-08 relaxation, unchanged).

D-65 says "identical results and fuel". This spec reads it as: identical where the change is a representation change, and "never higher, with the difference explained" where a slice deliberately changes generated code, exactly as F1 was accepted (`frames-f1.md` Fuel: "every number is equal or lower"). This reading is open question **Q-IR2-2**.

### 10.3 Generators

1. **Source-level generators already in the repository** keep running unchanged on both pipelines: `bad_actor_8l_fuzz.rs`, `bad_actor_link_fuzz.rs`, the cursor chain generator of 8.Perf.2d (`ba_p2d_generated_single_owner_chain_walks`, 29 statement kinds, the one that found BA-P2d-01) [R], `structured_roundtrip`.
2. **New: an async program generator** (`ir2_gen_async`): random compositions of `await` of async callees (shallow and past the 64-level window), `select` with 2-4 arms, `scope`/`tryScope` with spawns, `defer` in blocks, loops and select arms, `?` exits, cancellation by `t.cancel()`, scope exit and `select` loss, values of every kind live across awaits (scalars, strings, arrays, structs mutated after the await, classes, closures, `let x: T;`). Oracle: transcript and leak check identical between v1 and v2 split, on wasmi and w2c2. This is where 8.S4c-style bugs in the split would show.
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
| `split_async` mode `compat` | print equality with today's `async_split` | free |
| `split_async` mode `slots` | Ownership verifier on the output + the async generator differential; a dedicated check that every value live across a site is stored before the park and reloaded on both the resume and cancel entries | linear |
| full semantic equivalence (Alive2-style SMT translation validation [L27]) | not proposed: our passes are mostly RC and layout transformations where the RC model and differential testing give more per unit of effort; Alive2's bounded SMT approach fits peephole rewrites on scalar code, so it is the right tool if an e-graph or ISLE-like rewrite layer is added later (Crocus does this for Cranelift's ISLE lowering rules [L28]) | high |

Proof obligations that stay paper arguments, reviewed by the BAD ACTOR round and written down in the slice notes: (1) the effect table is conservative for every op (3.6); (2) the kill table of 6.3 is complete with respect to the effect table; (3) trap anticipation (6.5) only moves a trap across operations without observable effects; (4) the parallel-move argument for Wasm block arguments (4.4). A mechanised proof (CompCert, CakeML, Vellvm style [L29, L30, L31]) is out of scope (D-32: no budget for certification work); the vWasm/rWasm work shows that the provably-safe route for running Wasm natively is a verified or safe-language compiler from Wasm [L32], which is the argument for keeping untrusted code on the Wasm path and 8.Direct for trusted code, as 8.Direct already says.

---

## 11. Staged implementation plan

Each slice is one Gemini task (D-31) with a brief, a Claude review, and a gate that must be green before the next slice starts. Slices S1-S4 are pure plumbing with byte-identical output, so they can be reviewed quickly; S5-S8 carry the value. One Opus BAD ACTOR round covers the stage (D-65), after S8; S9 is optional.

| Slice | Content | Gate | Size |
|---|---|---|---|
| **S1 Types and text** | `Ty::Cap`, `Ty::Refined`, new ops and terminators in `types.rs` (`#[non_exhaustive]`, no producer yet); printer/parser `oxiir 2`, reading `oxiir 1`; verifier rules V-TYPE-1..4, C-1..C-4, V-OP-*; lowering types host handles as `cap`; codegen erases `cap` | byte-identical Wasm on the corpus (PG-1); round trip of every golden in both versions; mutation tests for C and V-TYPE rules; `oxir_parse`, `oxir_verify` fuzz targets run 1 h each without findings | M |
| **S2 Placement in the IR** | `layout::order` moved from `cfg.rs` to the IR; `place_wasm` reproduces the peephole; codegen emits from `Place` with one local per `Slot` value | byte-identical function bodies against v1 with `reuse_locals = false`, every corpus program, opt 0/1, all targets | M |
| **S3 Liveness and slots** | `liveness`, `live_ranges`, `assign_slots`, `slotcheck`; remove `peephole.rs` and `localalloc.rs` from the default path (kept behind `pipeline = V1`); codegen temporaries (`temp32` etc.) become pseudo-values with one-instruction ranges | alpha-equivalence; fuel formula of 10.2 per call; frames `<=` F1 (PG-3); `slotcheck` clean on corpus and 5000 generated modules; `f1_frames.rs` shapes pass; compile time `<= 1.15x` (PG-8) | L |
| **S4 Effect table and Ownership verifier** | `Effects`, call summaries; `opt` and cursor inference switched to the table; `check_func` moved into `verify` (Ownership level), skip still allowed but counted | byte-identical Wasm (the optimiser decisions must not change: the table must reproduce today's answers; any difference is either a bug in the table or a documented, reviewed fix of an old over-approximation with its own differential); every-variant test; effect miscompilation tests | M |
| **S5 Facts core** | `refine` producers in `opt` for J1/J2 (`NonNull`, `Variant`, `Unique`) only; F-rules in the verifier; `#check_facts` and `assert.fact` | behaviour differential (10.1) + fuel never higher; mutation tests for F-rules; fact report (count of checks removed) | M |
| **S6 Pre-split form, compat split** | lowering emits `await`/`cancelled` and explicit cancel paths; `split_async` mode `compat` in the IR crate; A-rules | split output prints identically to today's `async_split` on every async test program; byte-identical Wasm (PG-1) | L |
| **S7 Async optimised** | `split_async` mode `slots` (spill at park, `getfield.take` at resume, shared frame slots), Ownership verifier mandatory on poll/cancel (no skip), opt on async bodies, static defers | behaviour differential incl. async generator, wasmi vs w2c2; PG-4 (skips 0), PG-5, PG-6, PG-7 reported; async golden re-blessed with reason | L |
| **S8 Bounds facts and the edge cost map** | J3 derivation, `InBounds`, trap anticipation for counted loops (6.5), kills (F-6); edge cost map (7.3) with its per-function differential against `meter.rs` | behaviour differential, fuel never higher; PG-9 report on AWFY loops and `matmul`; edge cost map equals the meter on every function of the corpus | M |
| **BAD ACTOR** (Opus, D-65) | attack: wrong facts that pass the verifier, borrows across awaits, cancel paths that leak or double-free, slot clobbering, capability forging, verifier DoS, fuel differences between v1 and v2 | findings fixed, each a regression test | — |
| **S9 (optional) meter mode `region`** | v3 as a flag-gated meter mode for OxiPerf only; codegen tail-region experiment | measurements only: native overhead `region` vs `segment`, agreement with wasmi per program; numbers go to Q-IR2-1 | S |

Order constraints: S2 before S3 (S3's oracle needs S2's placement); S4 before S5 and S7 (facts and async optimisation need the effect table and the Ownership verifier); S6 before S7. S1 can run in parallel with S2. Each brief tells the implementer the exact oracle and that a golden may only be re-blessed with the stated reason.

Time rule for implementers: no cargo builds or tests 02:00-05:30 on the owner's machine (night measurements); GitHub CI runs the gates.
