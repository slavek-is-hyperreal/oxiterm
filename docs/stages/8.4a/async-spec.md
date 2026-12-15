# 8.4a Async specification: tasks, scopes, cancellation, isolates and channels

Status: **specification for owner review**, 2026-12-09. Stage [8.4a Async specification](../../roadmap/oxiscript.md#s-8-4a). Design document only: no compiler code changes. Author: Claude Opus 5.5 (lead agent), with advisor review.

Gate of 8.4a (roadmap): "spec reviewed by the owner; a paper lowering of three examples to OxiIR without changing existing IR". The three lowerings are in section 13; each was parsed, verified and checked against the host boundary with the **unchanged** `oxiscript-ir` crate (section 13.0). The owner review is the remaining half of the gate.

**Normative language.** Rules are numbered `AS-n`. "Must" and "must not" bind implementations; the rest is rationale. Every OxiScript example is **future syntax**: it does not pass today's checker and is fenced `oxs-future` (never `oxs`, which the test suite compiles). IR examples are fenced `oxir`, IDL and reports `text`.

**Evidence tags** (as in the research notes): **[V]** primary source read for this document (web page, or source code in the repository or in the pinned crate); **[S]** seen in search results only; **[R]** repository fact, file named; **[P]** projection or proposal, not measured.

---

## 0. Relation to earlier documents

This document is the normative 8.4a specification. It **builds on** two research notes and does not re-decide what the owner already decided:

1. [`docs/research/oxiscript-async-spec.md`](../../research/oxiscript-async-spec.md) (2026-11-27, rules `A-1..A-81`). Its five questions were answered by the owner in [D-35](../../roadmap/oxiscript.md#d-35): **explicit `async`; plain result type `R` with `Pending<R>` for an unawaited call; cancellation = the task is not resumed, plus `defer`; reserve `defer` (done since: `defer` is in `keywords.rs` and `grammar.md` 1); reload cancels tasks.** Rules `A-n` of that note stay in force unless this document amends them; amendments are listed in section 0.1.
2. [`docs/research/concurrency-exchange-blocks.md`](../../research/concurrency-exchange-blocks.md) (2026-12-09) and the owner's decisions of 2026-12-09 recorded in [8.4 Concurrency and ecosystem](../../roadmap/oxiscript.md#s-8-4): Kahn process networks; exchange blocks with owner states `FREE` / `OWNED(A)` / `OWNED(B)` that may form **trees**; **declared** channel capacity; `send` on a full channel waits (backpressure), `trySend` returns `Err(Busy)`; a stream that closes early gives `Err(Truncated)`; a network where everyone waits is a **deterministic deadlock trap** with a who-waits-on-what report; the `select` choice log is **available by default**; snapshots are **authenticated with a host key**; hibernation is **declared** at compile time.

New inputs since the first note, folded in here: the [8.IO Files, processes and network for programs](../../roadmap/oxiscript.md#s-8-io) capabilities (`host:net`, `host:proc`, `host:fs`, `host:clock`, all synchronous today) as the first real waits; the [D-50](../../roadmap/oxiscript.md#d-50) amendment of 2026-12-09 (native fuel off by default); [D-48](../../roadmap/oxiscript.md#d-48) one budget unit on every target; JSPI browser versions, now checked against primary sources (section 11.4); the fact that the browser runs guests inside wasmi compiled to wasm32 (section 11.4), which changes what JSPI can do for us.

### 0.1 Amendments to the 2026-11-27 rules

| Rule | Was | Now | Why |
|---|---|---|---|
| A-16 | "A failing child never cancels its siblings automatically" | Still true for `scope`. A second, explicit construct `tryScope` cancels the siblings on the first `Err` (AS-30). | The roadmap asks for "one child cancelled when the other fails"; making it a separate, visibly nondeterministic construct keeps `scope` deterministic (AS-31). |
| A-26 | Fuel = per-entry engine fuel; polls charged like any code | Scheduler work and the re-check blocks of `poll` are **not charged** to the program; an await costs a fixed table cost (AS-60). | With D-48 and Kahn networks, per-isolate fuel must not depend on how often a task was woken. |
| A-65 | Isolate operations are host operations; channel design left to 8.4 | Channel semantics fixed here (section 10), following the owner's 2026-12-09 decisions. | 8.4 now depends on this spec. |
| A-6 | "There is no blocking wait, ever" | No blocking wait in the **language**. Hosts keep **blocking imports** (the existing synchronous `host:net`/`host:proc` calls) as a separate, honest category (AS-20). | 8.IO shipped blocking imports; they are useful and correct for sequential programs. |

---

## 1. Summary of the decisions

1. **The async effect is inferred and checked, the keyword is written** (AS-1..AS-6; confirms D-35). The checker computes "may suspend" transitively for every function; a function that awaits must say `async`, and a missing `async` is an error with a machine-applicable fix. Signatures, interfaces, function types and `@host` exports therefore show the effect.
2. **One lowering everywhere: a state-machine transform in the front end** (section 7). An async function becomes a heap frame (an ordinary IR `struct`) with `start`, `poll` and `cancel` functions. The produced IR uses only existing constructs; `Terminator::Await` stays a reserved name in the documented extension point and is **not added** (AS-40).
3. **Two kinds of host wait** (section 5): *blocking imports* (exist today; stop the whole instance; fine for sequential programs) and *awaitable operations* (begin import + completion callback + cancel import; the language's `await`). An IDL `async fn` is sugar for the second; it is additive to an existing capability version.
4. **Structured concurrency** (section 6): every task and every isolate belongs to a scope; no detached task can outlive its scope; leaving a scope cancels what was not awaited. `scope` is deterministic; `tryScope` (fail-fast) and `select` are the explicit nondeterministic constructs.
5. **Cooperative cancellation** (section 8): observed only at a suspended `await`, where the task is simply not resumed; `defer` blocks run innermost first; owned exchange blocks are freed, RC objects released, host operations cancelled through their cancel import.
6. **Determinism** (section 9): Kahn determinism for programs that use only scopes, `await` on specific handles and channels; replay determinism (delivery log + choice log) for everything else. Fuel is charged so that it is **schedule-independent** (AS-60).
7. **Isolates and channels** (section 10): a channel has a declared capacity; `send` on a full channel and `recv` on an empty one are awaits; `trySend` returns `Err(Busy)` and is an explicit choice; a network where every isolate waits on the network itself is stopped with a deterministic deadlock report.
8. **Targets** (section 11): wasmi (server, playground, browser core), w2c2 native, `micro` (ESP32 under FreeRTOS, no threads assumed) all run the same transformed code. **JSPI is not needed for `await`.** It is shipped in Chrome/Edge 137, Firefox 153 and Safari 27 (verified, section 11.4), but in our browser architecture a JSPI suspension would freeze the whole page core; its role is narrow (blocking imports of guests that run on the browser's own engine, e.g. future capsules). The fallback for blocking imports in single-threaded hosts is wasmi's resumable calls, not Asyncify.

Open questions for the owner: section 16, Q-ASYNC-6..12 (continuing Q-ASYNC-1..5 of D-35), each with a recommendation. What blocks 8.4: section 17.

---

## 2. Constraints in force (read for this document)

| Fact | Source |
|---|---|
| `async await spawn isolate yield defer move` are reserved (`OXS-E0900`); a reserved word after `.` is reported too (`parse_ident` in member position) | `grammar.md` 1; `oxiscript-syntax/src/parser/expr.rs` `pf_member` [R] |
| No exceptions; `e?` returns the `Err` with the same `E`; traps poison the instance | `AGENTS.md` 4; `abi.md` 3.4 [R] |
| Host calls return `Result<T, i32>`; at the IR boundary a `result<..>` import returns `(i32 status[, value])`, the capability handle is the first argument, `str`/`[u8]` are borrowed, a `fn` argument is consumed | `oxiscript-ir/src/host.rs` `import_sig`; `ir.md` 3 [R] |
| **The host never re-enters the guest during an import**; callbacks only between turns; releases queued to quiescent points | `abi.md` 5.3, 5.4; roadmap "Invariants and specs in force" [R] |
| Callbacks carry at most one `str`/`bytes` of at most 4096 bytes; bulk data is pulled (out-buffer protocol) | `abi.md` 5.2, 5.4 [R] |
| `host:http` already has the begin/event/pull/cancel shape (`request(..., cb: OnEvent)`, `read`, `cancel`), events between turns | `abi.md` 5.7, `idl/http.idl` [R] |
| `host:net@1`, `host:proc@1`, `host:fs@1` are **synchronous**: `accept`, `recv`, `connect`, `write` wait up to 30 s; `proc.run` waits up to 600 s; a server loop inside one `main` call is one turn bound by that call's fuel and time | `idl/net.idl`, `idl/proc.idl`, `idl/fs.idl` comments [R] |
| `host:clock@1` reads time only; there is no timer capability for programs outside OxiUI (`host:ui` timers) | `idl/clock.idl`, `abi.md` 5.5 [R] |
| IR: `Ty`, `Op`, `Terminator` are `#[non_exhaustive]`; `Terminator::Await` is a **planned** slot named in `ir.md` 7 and `contracts.md` 3, no variant exists in code; attributes on functions are open-ended and preserved by passes; source locations `!file:lo-hi` on every instruction | `oxiscript-ir/src/types.rs`, `lib.rs`; `ir.md` 1, 7 [R] |
| The IR verifier does **not** check RC balance; no standalone RC-balance checker exists as a pass today | `ir.md` 4, 5; `verify.rs` header [R] |
| One linear memory (ABI 1.0); no threads, GC, EH, multi-memory in any target | `abi.md` 1, 3.6 [R] |
| D-48: one cost table, per-block charges on every executor; D-50 (amended 2026-12-09): native fuel off by default, on for hosting/untrusted; interpreter fuel always on; host calls charged in milliseconds | roadmap D-48, D-50 [R] |
| The browser runs guests in **wasmi compiled to wasm32** (`oxiterm-web` feature `local` -> `oxiterm-core` -> `oxiscript-runtime`; the playground's `run` feature -> `oxiscript-runtime`); D-27: wasmi is the engine in the browser and the playground | `oxiterm-web/Cargo.toml`, `oxiterm-core/Cargo.toml`, `oxiscript-playground/Cargo.toml` [R] |
| wasmi 2.0.3 (the pinned version) has resumable calls: `ResumableCall::{Finished, HostTrap, OutOfFuel}` with `resume` | `Cargo.lock`; crate source `src/engine/resumable.rs` [V] |
| Capability versions are part of the import module name; a host may offer `@1` and `@2` side by side | `abi.md` 3.5 [R] |

---

## 3. Terms

* **Task**: one cooperative thread of control inside one instance (one heap, one Wasm thread). Tasks never run in parallel with each other; they interleave only at `await`.
* **Isolate**: a separate instance (own linear memory, own heap, own scheduler, own fuel) of a module. Isolates may run in parallel. They share nothing; they talk through channels.
* **Turn**: one guest entry (`oxi_init`, a `cb:` trampoline, a `@host` export, `oxi_tick`). The scheduler runs at the end of a turn.
* **Await point / suspension**: an `await` whose operand is not yet complete; the task's frame is parked and the turn continues with other tasks.
* **Frame**: the heap object holding an async function's state across suspensions.
* **Host operation (op)**: work the host performs between turns, started by a *begin* import, finished by a *completion* callback, abandoned by a *cancel* import.
* **Blocking import**: an ordinary synchronous import that may take long (today's `net.recv`); the whole instance waits inside it.
* **Delivery log**: the sequence of host deliveries (callbacks, ticks, completions) into one instance. **Choice log**: the record of explicit nondeterministic choices (section 9.3).
* **Kahn-clean**: a program or network that uses no explicit choice construct (section 9.2).

---

## 4. The async effect

### 4.1 Decision: written keyword, inferred and checked effect

* **AS-1.** A function that may suspend (contains `await`, or calls an async function and awaits it, transitively through its body) has the **async effect**. The checker infers the effect for every function body from its `await` sites (an `await` is the only way to suspend; calling an async function without `await` does not suspend, it yields a `Pending<R>`, A-8).
* **AS-2.** A function with the async effect must be declared `async` (`async function`, `async` method, `async (p: P): R => ...` arrow). Missing `async`: proposed `E0800` with a machine-applicable fix that inserts `async`. `async` on a function without any `await`: proposed warning `W0800` with a fix that removes it.
* **AS-3.** The effect is part of the **function type**: `async (P) => R` is a different type from `(P) => R`. An async function value is never accepted where a sync function type is expected, except where A-32 already allows it (an async arrow passed to a `void` host callback, which starts a root task).
* **AS-4.** Interfaces declare it: `interface Source { async next(): Result<u8[], i32>; }`. A class or struct satisfies an `async` member only with an `async` method of the same signature. (Interfaces cannot infer anything: they have no body.)
* **AS-5.** Exports: `export async function` is ordinary module visibility. `export async function main(...)` is allowed (A-30). `@host export async function f(...): void` is allowed: the Wasm export is synchronous, starts a root-scope task, polls it once and returns (A-31); the `@host` parameter rules of `OXS-E0121` apply unchanged, and the result must be `void` (an async `@host` with another result type: proposed `E0801`).
* **AS-6.** Effect polymorphism is **not** in v1: a higher-order function is either sync or async in its parameter types. `std/array` `map` takes a sync callback; `std/async` offers `mapAsync`, `forEachAsync`. The IR's `#effects` slot remains the place for a later polymorphic form.

**Why written (and not fully inferred).** Alternatives considered:

| Option | For | Against | Verdict |
|---|---|---|---|
| (a) **Written keyword, effect inferred and checked** (this spec, D-35) | A TypeScript reader sees `async` where TS has it; signatures stay stable and explicit (`AGENTS.md` already requires explicit exported types); interfaces and function types need a spelling anyway; the fix-it makes the keyword cheap to write; agents and code review can rely on it | The keyword is written once per async function (colouring stays visible) | **Chosen** |
| (b) Fully inferred, no keyword (Koka/OCaml-effects style) | Least typing | Adding one `await` deep inside a helper silently changes the type, frame size and ABI shape of every caller up to `main`, `@host` exports and interface conformance; a TS developer cannot tell from a signature that a call returns `Pending`; error messages point far from the cause | Rejected |
| (c) Inferred inside a module, written at boundaries (exports, `@host`, interfaces, function types) | Less typing for private helpers | Two rules to learn; refactoring a helper into an export changes what must be written; the fix-it of (a) already removes most of the typing cost | Rejected; may be revisited after real use |

The roadmap's wording "async as an inferred effect" is satisfied by AS-1 (the effect *is* inferred, and checked); the owner fixed the surface in D-35. The roadmap scope line should read "inferred and checked effect, written keyword" (section 17 lists the edit; this branch only changes the status line).

### 4.2 Calls, `await`, `Pending`, `Task`

Unchanged from the first note and D-35, restated because the examples depend on them:

* **AS-7.** Calling an async function evaluates the arguments in order and returns `Pending<R>` without running the body (A-8). `await p` drives it to completion in the current task; `s.spawn(p)` gives it its own task in scope `s` and returns `Task<R>`.
* **AS-8.** `Pending<R>`, `Task<R>`, `Sender<T>`, `Receiver<T>` and exchange-block handles are **affine** (move-only, consumed exactly once on every path; A-9). They may not be stored in a module-level `let`, captured by a non-async closure, or placed in a non-affine container. Proposed codes: `E0802` (unconsumed `Pending`/`Task`, error; a `Task` live at scope exit is cancelled and reported, A-13), `E0803` (used after move), `E0804` (escapes).
* **AS-9.** `await e?` means `(await e)?` (A-7). The whitespace rule of `?` is unchanged (`AGENTS.md` 9).
* **AS-10.** `spawn` and `isolate` become usable in exactly two positions when this lands: `spawn` as a **member name** after `.` (`s.spawn(...)`), and `isolate` as a **prefix operator** before a call (`isolate producer(tx, 100)`, section 10.1). Everywhere else they stay `OXS-E0900`. (Today `parse_ident` reports a reserved word after `.` as well; the parser change is small and local to `pf_member`.)
* **AS-11.** `await` is not allowed in: `defer` bodies, laws, `kernel`/`parallel` bodies, module initialisers, constructors, `@host` exports that are not `async` (A-66, A-27, A-5.7 of the first note). Each is proposed `E0805` with the context named in the message.

### 4.3 `Result`, `?` and errors across `await`

* **AS-12.** An async function's declared result type is the plain `R` (D-35). With `R = Result<T, E>`, `?` inside it returns `Err(e)` from the async function exactly like in sync code: the frame stores the `Err` as its result and reports "done". There is no automatic conversion of `E` (`AGENTS.md` 4) and no hidden error variant for cancellation (AS-50).
* **AS-13.** Host operations awaited through the IDL sugar return `Result<T, i32>` (the host status), like every host call today. Channel operations return `Result<T, ChanError>` with `enum ChanError { Closed, Truncated, Overflow }` (section 10.3); `trySend` returns `Result<void, Busy<T>>` (section 10.4).

### 4.4 Closures, captures and RC lifetimes across `await`

* **AS-14.** A value is stored in the frame **iff** it is live across an await (the transform computes liveness on the checked CFG). Every other value stays an SSA value of one poll. Frame fields are **owned** references: a value that was borrowed before the await (a parameter, a `getfield`) is `retain`ed into the frame, because the IR's "unprotected borrow" rule (`ir.md` 4) forbids a borrow that lives across any call, and a suspension is a return to the scheduler.
* **AS-15.** A closure created before an await and used after it is one frame field holding one reference to the closure object (layout `{fn_index, env}` unchanged). Its captured variables keep their existing representation (a captured `let` is a cell); a cell shared with another task of the same instance is visible to that task, and changes can be observed only at await points (one instance = one thread, no data race).
* **AS-16.** Lifetimes are the RC lifetimes of the frame: a value referenced by a frame field is released when the field is overwritten (the transform clears a field after its last use, as the lowerings show with `setfield ... null`), when the task completes (the frame is released by its owner: the awaiting parent or the scope's task cell) or when it is cancelled (section 8). The transform never extends a lifetime past the value's last use **in the source**, plus at most the remainder of the poll in which that use happens.
* **AS-17.** Frames form a tree by ownership (parent frame -> awaited child frame; scope -> task cells -> child frames); wakers are generational ids, never references (A-40), so the machinery creates no RC cycle. User data can still form cycles (a frame holding a class graph); frames are not `#acyclic` and the existing cycle collector handles them.
* **AS-18.** An `async` arrow captures like any arrow; affine values (`Pending`, `Task`, endpoints, blocks) may be captured only by an `async` arrow that is itself consumed exactly once (spawned or awaited), otherwise `E0804`.

### 4.5 Grammar delta

The additions to `grammar.md` (same EBNF notation; `+=` adds alternatives to an existing rule). Everything not listed is unchanged; `spawn`, `isolate`, `async`, `await`, `defer` stay reserved everywhere else (`OXS-E0900`).

```text
FnModifier   += "async" ;                 (* before "function", before a method or interface member name,
                                             before an arrow's parameter list: async (s: Scope): R => { ... } *)
FnType       += "async" "(" [ Params ] ")" "=>" Type ;
Unary        += "await" Unary              (* prefix, precedence of the unary operators *)
              | "isolate" Call ;           (* the operand must be a call of a named function *)
(* AS-9: a postfix try "?" written directly after an await expression's operand applies to the
   awaited result: "await e?" is "(await e)?"; "await (e?)" keeps the other reading.          *)
MemberName    = IDENT | "spawn" ;          (* after "." and "?." *)
Statement    += DeferStmt | SelectStmt ;
DeferStmt     = "defer" Block ;
SelectStmt    = "select" "{" SelectArm { SelectArm } "}" ;
                                           (* "select" is contextual: a statement that starts with the
                                              identifier select followed by "{" *)
SelectArm     = "case" ( IDENT | "_" ) "=" "await" Unary ":" { Statement } ;
```

The `oxs-future` examples of this document were checked by hand against this delta plus today's grammar: `async` arrows passed to `scope`/`tryScope`/`iso.network`, `await e?` in `const` initialisers, `await p;` as an expression statement, `return await c;`, `s.spawn(...)` and `n.spawn(isolate f(...))`, and the `select` statement of AS-32. Types such as `Pending`, `Task`, `Scope`, `TryScope`, `Network`, `Sender`, `Receiver`, `ByteBlock` are ordinary names from `std/async`, `std/isolate` and `host:iso`, not grammar.

---

## 5. Host waits: blocking imports and awaitable operations

### 5.1 Two categories

* **AS-20. Blocking import.** An ordinary synchronous import that may wait (today: `net.connect`, `net.accept`, `net.recv`, `net.write`, `proc.run`; any `fs` call on slow media). The whole instance waits inside the import; no other task of the instance runs, no callback is delivered (the no-re-entry rule). This is correct for sequential programs and stays allowed. Inside an `async` function, a call to an import the IDL marks `blocking` is proposed warning `W0801` ("blocks every task of this instance; use the awaitable form").
* **AS-21. Awaitable operation.** A begin import that takes a completion callback and returns an operation handle; the completion is delivered **between turns, never inside the begin call** (no "Zalgo", A-24); a cancel import abandons it; bulk results are pulled with the existing out-buffer protocol. `host:http@1` already has this shape.
* **AS-22. Contract** (from A-19, restated as binding for every awaitable op): the completion fires **exactly once, or never after a successful cancel**; a completion that races a cancel is dropped by the host (operation ids are generational per instance); cancelling a finished operation releases its unread result and is not an error.

### 5.2 IDL sugar: `async fn`

* **AS-23.** In the IDL, `async fn name(params) -> result<T>;` is declaration sugar expanded by the IDL front end and `oxi-bindgen` into:

```text
handle Op;                                                  // once per interface
callback Done(op: Op, status: i32, value: i32);             // once per interface
fn name_begin(params, cb: Done) -> result<Op>;
fn op_cancel(op: Op) -> result<void>;                       // once per interface
// T is a scalar or a handle: it arrives in `value`.
// T is str or bytes: `value` is the length; a pull function `name_take(op: Op) -> result<T>`
// (out-buffer protocol) is generated, or an existing pull call is named (net.chunk).
```

  The generated OxiScript wrapper is ordinary `std/async` code: allocate a waiting cell, pass a closure over it as `cb`, `?` on the begin status, park until the cell is done, `?` on the completion status, return the value (A-20). The paper lowerings inline exactly this.
* **AS-24. Versioning.** Adding `async fn` members to an existing interface is **additive** (new import fields in the same `host:x@N`): a module that imports them is refused by an older host with the existing `OXS-E0401` (unknown function) at link time, exactly like a missing capability. A major version is bumped only when an existing function changes meaning. The verification of section 13 uses the real `net.idl` and `fs.idl` with the proposed additions appended (`@1`). (`abi.md` 3.5 says capability versions live in the module name; it does not yet say that additions stay in the same version: section 17 lists the one-line clarification.)
* **AS-25. Which waits get an awaitable form first** (8.IO capabilities, in order of benefit):

| Capability call | Today | Awaitable form | Why first |
|---|---|---|---|
| `proc.run` | blocks up to 600 s | `async fn run(cmd) -> result<Run>` | the longest wait; a build tool or App Server running a child stops everything |
| `net.accept`, `net.recv`, `net.connect`, `net.write` | block up to 30 s each | `async fn` each | a server with more than one connection needs to wait on several at once; today a server loop is one turn bound by one call's fuel and time (net.idl). With awaits, a waiting server is **not inside any guest call**, so the per-call time limit applies to work, not to idle time |
| `fs.read*`, `fs.write_file`, `fs.append` | synchronous | `async fn` (optional on native; needed for browser storage backends such as OPFS later) | uniformity; native files are fast enough to stay blocking at first |
| timers | none outside OxiUI | new `host:timer@1` with `async fn sleep(ms: u32) -> result<void>` (A-22) | `withTimeout`, retries, polling; `host:clock` has no timer and stays read-only |
| `http.request` | already begin/event/pull | `async fn` wrapper only | no host change |

* **AS-26.** The synchronous forms are **not removed**: a sequential tool keeps calling `net.recv` directly. Both forms of one call exist in one interface. **Naming rule:** host members keep the IDL names exactly, as today (`get_i64`, `write_file`); an IDL `async fn name` is seen by OxiScript as the member `name_async` (an `async` method of the capability type) and expands at the ABI to `name_begin` + the interface's `Done` callback + `op_cancel` (+ `name_take` for `str`/`bytes` results, unless the IDL names an existing pull call). So `await net.recv_async(conn, 65536, 5000)?` calls `recv_begin`, while blocking `net.recv(...)` stays as it is (Q-ASYNC-11 asks whether a versioned interface is preferred).

---

## 6. Structured concurrency

### 6.1 Scopes

* **AS-27.** Every task belongs to exactly one scope. The root scope of an instance owns the tasks started by `async main`, `@host async` exports and async callbacks (A-17). A scope is opened with `await scope(async (s: Scope): R => { ... })` (A-12); children are started with `s.spawn(p)` (A-13).
* **AS-28. No detached tasks.** There is no `spawn` without a scope, no `Task` that can be stored where it outlives its scope (AS-8), no global task registry visible to the program. When a scope's body exits (end, `return`, `?`), every child not yet awaited is **cancelled** and the scope returns only after all children are finished or cancelled (cancellation is synchronous inside one instance, section 8, so this "join" costs no extra wait). Children that were awaited are already finished.
* **AS-29.** A network scope (AS-69) also owns **isolates** (section 10.1): leaving the scope cancels an isolate that was not awaited (a cooperative cancel request delivered into the isolate at its next turn, then a hard stop by the host after a host-defined deadline) and frees the channel ends the scope still holds.

### 6.2 Fail-fast: `tryScope`

* **AS-30.** `await tryScope(async (s: TryScope<E>): Result<T, E> => { ... })` is a scope whose children must have result type `Result<U, E>` (same `E`). When the **first** child finishes with `Err(e)`: every other child is cancelled, the body itself is cancelled at its current await, and `tryScope` returns `Err(e)`. If the body returns first, the ordinary scope exit rule applies. Example 2 (section 13.2) is this construct.
* **AS-31.** `tryScope` is an **explicit nondeterministic construct**: which child "fails first" depends on the order of completions. The choice (scope id, index of the failing child) is appended to the choice log (section 9.3). A program that must be Kahn-deterministic uses `scope` and awaits children in a fixed order (`const x = await ta?; const y = await tb?;`): if `ta` fails, the body returns and the scope exit cancels `tb`; if `tb` fails first, nothing happens until `ta` is done, so the error returned is always `ta`'s when both fail. This is slower to react but its result never depends on timing.

Alternatives considered for "cancel siblings on failure":

| Option | Verdict |
|---|---|
| (a) `scope` cancels siblings on any `Err` automatically (Kotlin `coroutineScope`, Trio) | Rejected: the scope cannot know which results are failures in general (a child returning `Result` may be a value the parent inspects), and it would make every scope timing-dependent. |
| (b) **Separate `tryScope`, explicit and logged** | **Chosen**: the nondeterminism is visible in the source, like `+%` for wrap-around. |
| (c) Library only (`std/async` `firstError(tasks)` built from `select`) | Possible and cheap; kept as the implementation strategy of `tryScope` in std if the compiler does not inline it. The language-level name exists so the checker can enforce "same `E`" and the cancellation of the body. |

### 6.3 Selection

* **AS-32.** `select` waits for the first of several awaitables and runs the matching arm:

```oxs-future
select {
  case m = await rx.recv():
    handle(m);
  case _ = await timer.sleep_async(1000u32):
    log.write(3, "no data within one second");
}
```

  `select` is a statement (grammar in section 4.5): each arm names one awaitable; the statement suspends until the first completes, binds its result to the arm's name (`_` discards it) and runs that arm's statements. The arms that lose are cancelled (their pending operations are cancelled through AS-22; a loser's `recv` that had already completed returns its block to the channel head, so nothing is lost or reordered, section 10.3). The chosen arm index is logged (AS-61). `withTimeout` (A-55) is library code over `select`. The spelling is Q-ASYNC-12; the semantics are fixed here.

---

## 7. Lowering: the state-machine transform

### 7.1 Where it runs and what it produces

* **AS-40. Decision on `Terminator::Await`.** The transform runs in `oxiscript-lower` on the checked program, before OxiIR is built, and emits ordinary verified OxiIR: structs for frames, closures for type erasure, `switch` for dispatch, calls. **No new IR construct is added.** `Terminator::Await` stays a reserved name in `ir.md` 7 / `contracts.md` 3 for one possible future use: an optimisation pass that wants to see the unsplit CFG (for example, to merge frames of non-escaping awaits). Adding it would be additive (`#[non_exhaustive]`), but every consumer (verifier, codegen, w2c2 path, cost table) would then need a second lowering; nothing in v1 needs it. Section 13 shows that all three gate examples are expressible without it.

  Alternative rejected: *lower to `Terminator::Await` and split in the backend*. It would put the transform into every backend (wasm codegen, any later native backend) instead of once, and the D-48 cost table would have to understand suspension.

* **AS-41.** For an async function `f` the transform generates (A-35..A-41, unchanged):
  * `type F_f = struct { state: i32, <owned params>, <locals live across an await>, <pending op / child frame fields>, res: <result> }`;
  * `@f__start(params) -> ref F_f`: allocates the frame, stores the owned arguments, `state = 0`;
  * `@f__poll(ref F_f) -> i32`: `switch state` with a trapping `default`; returns `0` pending (parked) or `1` done (result in `res`);
  * `@f__cancel(ref F_f) -> void`: cancels what the current state waits on (a child frame first, then a host op through its cancel import, then scope children), runs registered `defer` blocks, marks the frame cancelled.
* **AS-42.** States: `0` initial, one per await site, then done, then cancelled. Every resume **re-checks** its condition (a wake is a hint); spurious wakes are harmless and uncharged (AS-60).
* **AS-43.** Awaiting an async callee polls the child frame directly in the same poll (a static call): if the child completes synchronously, the parent continues **without suspending**. Awaiting a host op or a channel op always parks at least once (AS-21). (Revised by step F2: this holds for up to 64 awaited callees polled inside one another. A callee polled for the first time at that depth is started as a scheduler task of its own, so the await suspends once even if the callee would complete at once; the Wasm stack of a chain of awaits is bounded by 64 levels per task, not by the chain. See `docs/stages/8.4/implementation-f2.md` section 1.)
* **AS-44.** Awaiting a host op inlines the AS-23 wrapper: allocate an `OpCell { done, status, value, wid, wgen }`, `retain` it, wrap it in a closure `DoneEnv { cell }` whose function sets the fields and calls `sched_wake(wid, gen)`, pass the closure as the consumed `fn` argument of the begin import, store the cell and the op handle in the frame, park by writing the current task id into the cell. The host's single reference to the closure is released by the host after the completion (abi.md 5.4 balance rule).
* **AS-45.** (Revised by step F2.) A `defer` block runs when the **enclosing block** is left: at its end, at `return` / `?` / `break` / `continue` (those paths release the open blocks innermost first, so the defers run before the locals of their block die), last registered first; a function that is not `async` has the same rule (a defer registered by a statement that executed is always reachable at the block exit, so the lowering knows statically how many to run at each exit). In an `async` function every registered closure is also on the frame's `defers` stack, popped when its block is left; `@f__cancel` runs what is still on the stack, last first, which is exactly the defers of the blocks that are open at the suspension point. Before F2 a `defer` ran at the end of the function (the original wording: "from every exit path and from `cancel`, guarded by a per-frame bit mask"), which made a `defer` inside a `scope` body wait for the whole function.
* **AS-46. Function attributes** (existing open-ended attribute syntax, preserved by passes): `#async_poll` marks a generated poll function; `#uncharged("label", ...)` names the blocks the transform inserted (state dispatch, re-check, park). They carry the fuel rule of AS-60 to the cost-table pass without any IR change.
* **AS-47.** Scheduler, `sched_wake`, `sched_spawn`, `sched_cancel`, `choice_log`: runtime-support code linked with the program (the `oxiscript-rc` family), module-level state that resets with the instance (A-34). Run queue FIFO, at most `MAX_POLLS_PER_TURN` polls per turn (A-25).

### 7.2 Cost and size [P]

Per async function: one frame type, three functions; per await site: one state, about 30-60 bytes of Wasm; scheduler about 1-1.5 KB (first note 6.5, still a projection). One heap allocation per awaited call and one `OpCell` + one closure per host op. On `micro` these are the whole price; no engine feature is used.

---

## 8. Cancellation

* **AS-50. How a cancel is observed.** It is not observed by the cancelled code: a cancelled task is a task whose frame is never polled again (D-35). Cancellation happens only while the task is parked at an await or not yet started (one instance is one thread, so it can never interrupt straight-line code). The only user code that runs is `defer` blocks. No error value, no polling of a flag, no "swallowed cancel" bug. A task that needs to report partial progress writes it before awaiting (A-50 rationale).
* **AS-51. Sources of cancellation.** (1) Scope exit with unconsumed children (AS-28); (2) `t.cancel()` on a `Task` (consumes the handle); (3) `tryScope` after the first failure (AS-30); (4) the losers of a `select` (AS-32); (5) instance shutdown (`oxi_deinit`: with `defer`s), reload or trap (without `defer`s, A-59, A-63); (6) an isolate's owner scope exits (AS-29).
* **AS-52. Order.** Leaf first: the awaited child frame chain, then the scope children in reverse spawn order, then the task's own `defer`s in reverse registration order, then the frame is released (A-51). (Revised by step F2: a chain of awaited callees that is longer than 64 levels is cancelled one 64-level segment after the other: within a segment the order is as stated, but the `defer`s of an outer segment run before those of the segment it was waiting for, because the nested cancel of a segment boundary is queued instead of run inside the outer cancel, which would nest the stack as deep as the chain.)
* **AS-53. Host operations.** The generated `cancel` calls the op's cancel import (AS-22). Side effects the host already performed are not undone; idempotency is the capability's documented contract (A-53).
* **AS-54. RC objects.** Releasing the frame releases every frame field (ordinary RC drop: each field's pointer map). Objects shared with other tasks survive; objects only the frame owned are freed; cycles go to the collector. Releasing happens inside the cancelling turn, so memory is reclaimed deterministically.
* **AS-55. Owned exchange blocks.** A block `OWNED(self)` held in a frame field is freed with the frame (its owner state goes from `OWNED(A)` to freed; a tree is freed with all its children). A block already sent is not the sender's: it belongs to the channel (`FREE`). A **pending `send`** that is cancelled before its block entered the channel queue frees the block (it was moved at the call, so the sender cannot get it back; a sender that wants it back uses `trySend`); a send whose block already entered the queue is committed and is not undone by a later cancel. A **pending `recv`** that is cancelled after the host already assigned a block to it (`OWNED(B)` in the host, not yet taken) puts the block back at the head of the channel queue (so order and content are preserved and no block is lost); after `take` the block belongs to the receiver's frame and follows the first sentence.
* **AS-56.** A `defer` body cannot `await`, `spawn`, `send` or cancel (A-27, A-52); a trapping `defer` poisons the instance.
* **AS-57.** No shielding in v1 (A-56): a step that must complete belongs in a host operation (for example an atomic `write_file`) or in `host:state`.

---

## 9. Determinism and fuel

### 9.1 Two levels

* **AS-58. Kahn determinism.** For a Kahn-clean program (section 9.2) the following are independent of scheduling, of the number of cores and of the speed at which host operations complete, **given the same input data**: every value computed, the contents and order of every channel's token history, every isolate's fuel (AS-60), the final results, and whether the network deadlocks (and the deadlock report, AS-73). Basis: Kahn 1974 for unbounded channels; with bounded channels and blocking writes the network stays determinate and the deadlock outcome is schedule-independent, but capacity becomes part of the program's meaning (Geilen and Basten 2003, cited in the research note [U]); hence capacities are declared (owner decision (3)).
  **Owner decision D-63 (2026-12-12):** this holds while no isolate stops. By default a stopping isolate is a kill switch: the whole network stops with one deterministic trap and report. For `supervised` isolates and capsules the network goes on, and results are deterministic only up to the failure point (how many messages an upstream isolate sent before seeing the closed channel depends on timing). Effects already sent outside are never undone.
  **Servers (D-64):** one `supervised` isolate per connection (`iso.spawnSupervised(entry, conn)`), `std/supervise` strategies (`restart` with a restart budget, `ignore`, `escalate`) and `serve(listener, handler, limits)`, per-connection limits declared once, graceful `drain(timeout)`, per-connection replay from the choice log, per-isolate counters in the run report; `oxi new --template server` shows the pattern. Arrival order of connections and data is outside input recorded in the choice log, so a server is replayable, not Kahn-deterministic.
* **AS-59. Replay determinism.** For any program, behaviour inside one instance is a function of the module, the **delivery log** and the **choice log** (A-44 extended). For a network, the per-isolate delivery logs plus the choice log reproduce a run exactly. "Input data" from host operations (bytes received, file contents, clock readings) is part of the delivery log.

Where effects of two tasks on the **same capability** interleave (two tasks writing to one `Log`, one file), their order follows completion order, which is an input, not a choice. Proposed lint `W0802`: two tasks that can run concurrently in one scope both use the same capability value; message "the order of their effects depends on timing". It is a warning, not an error: logging from several tasks is normal.

### 9.2 What is an explicit choice

A program is **Kahn-clean** iff it uses none of: `select`, `tryScope`, `trySend`, `withTimeout`/`sleep`-based races, `host:clock` reads used for control flow, and it does not share a capability between concurrently running tasks for effects whose order matters (AS-59 lint). Each explicit construct is marked in the source like `+%` is for wrap-around: the word itself says "this depends on timing". The checker reports per function whether it is Kahn-clean (an effect bit next to the async effect), and the run report says which choice constructs ran.

### 9.3 The choice log

* **AS-61.** Every explicit choice appends one entry `{isolate, task, construct kind, site (source location), chosen index}` to the choice log. **On by default** (owner decision (4)); the programmer may turn it off per program (`[runtime] choice_log = false` in `oxi.toml`, or `@limits`-style attribute) [P: spelling, section 16 Q-ASYNC-9]. `oxi run --replay LOG` forces the same choices; a recorded choice that cannot be honoured (the arm's operand did not complete in the replayed run) is a replay divergence report, not a trap.
* **AS-62.** Inside one instance the delivery log already determines every choice (A-44), so the choice log is redundant there for exact replay. It is still kept because (1) it is small (only decisions), (2) a test can force choices without recording all bytes of all deliveries, and (3) **across isolates there is no single delivery log**: the network's interleaving is only reproducible from the choices.

### 9.4 Fuel (D-48, D-50)

* **AS-60. Await cost is fixed; waiting and scheduling are free.** Under D-48's per-block charging, the blocks named by `#uncharged` (state dispatch, re-checks after a wake, parking) cost **0**; every other block of a poll function costs what the same source code would cost in a sync function; each await site additionally costs a fixed table entry `c_await` once per completed await (charged in the resume block). Scheduler code (runtime support) is charged to the **housekeeping budget**, like the cycle collector's work (abi.md 4), never to the program. Result: the units a task consumes depend only on the path its own code takes, not on how many times it was woken; per-isolate fuel of a Kahn-clean network is schedule-independent (AS-58). Channel `send`/`recv` cost fixed table entries (never the bytes actually copied, research note 1.3).
* **AS-63. Until D-48 reaches the interpreter path.** Today wasmi charges its own per-instruction fuel, which would count re-checks and scheduler work. Until the 8.2b slice-2 cost table is used on the interpreter path, fuel of async programs on wasmi is reproducible for the same delivery log (A-45) but may differ by the uncharged work between schedules; the run report says so. Proposed: the async slices do not ship before the D-48 per-block charging exists on wasmi (section 17).
* **AS-64. Per isolate, per task.** Each isolate has its own fuel budget, its own memory and its own limits (owner 2026-12-09); budgets are per turn as today (`fuel_per_call` reset at every entry) plus an optional per-isolate total. **Per-task** accounting is informational: when the D-48 counter is an in-code global (native, and wasmi once AS-63 is resolved), the scheduler reads it before and after each poll and attributes the difference to the task for `oxi run --measure` (D-52); with engine fuel only, per-task numbers are not available and the report says so. No per-task limits in v1.
* **AS-65. Host time (D-50).** A blocking import's wall-clock time is host time, charged to the D-50 millisecond budget of the instance. The time between an awaitable op's begin and its completion is **not** guest time and not host CPU time: it is charged to nothing, bounded by the op's own timeout and by the run's wall-clock limit (8.Lim). The host's own work for an op (copying, parsing) is host time.
* **AS-66. Native fuel off.** With D-50's native default (fuel off), scheduling, cancellation and the deadlock trap work the same; only budget enforcement and per-task numbers are absent, and the report says the run was unmetered. Hosting, the playground and page scripts never run unmetered (D-50).

---

## 10. Isolates and channels (the interface 8.4 builds on)

### 10.1 Isolates

* **AS-69. Isolates are a capability.** Creating isolates and channels needs the capability `Isolates` (`import { Isolates } from "host:iso";`, a parameter of `main` and a `needs` line like any other, P-6). `await iso.network(async (n: Network): R => { ... })` opens a **network scope**: a scope (AS-27, AS-28) that can additionally create channels (`n.channel<T>(capacity)`) and start isolates (`n.spawn(isolate f(args))`). A plain `Scope` rejects a `PendingIsolate` (proposed `E0809`). The deadlock rule (AS-80) is evaluated per network.
* **AS-70.** `isolate f(args)` (prefix operator on a call of an exported function of the same program, or of an imported capsule entry later, [8.Capsule OxiCapsule](../../roadmap/oxiscript.md#s-8-capsule)) yields a `PendingIsolate<R>`; `n.spawn(isolate f(args))` starts a **new instance** and returns `Task<Result<R, IsolateError>>`, awaited like any task. Arguments must be **sendable**: numbers, `bool`, enums, strings (copied), plain-data structs (copied), exchange blocks and block trees (moved), channel endpoints (moved), capabilities (moved; an isolate gets only what is moved into it, `contracts.md` 3). Classes, closures, `Pending`/`Task` are not sendable (proposed `E0806`).
* **AS-71.** An isolate runs `f` as its root task with its own scheduler; its result is copied back when it finishes. Awaiting an isolate's task gives `Result<R, IsolateError>` with `enum IsolateError { Trapped, OutOfFuel, OutOfMemory, TimeLimit, Cancelled }`: a stop of the isolate (trap or limit) is an `Err` for the awaiting task, never a trap of the parent, which decides to restart or stop (the "capsule failed" behaviour of 8.Capsule). When `R` is itself a `Result`, the two error types stay separate (no automatic conversion, `AGENTS.md` 4).

### 10.2 Channels

* **AS-72.** `const ch = n.channel<T>(capacity)` creates a channel with a **declared** capacity (a constant expression of type `i32`, `>= 1`; proposed `E0807` otherwise) and returns `Channel<T> { tx: Sender<T>; rx: Receiver<T> }`, both affine. One sender and one receiver per channel (Kahn: single writer, single reader). A program that needs fan-in uses one channel per producer and a merging isolate with `select` (explicit choice).
* **AS-73. Operations.** `await tx.send(v)` moves `v` into the channel; if the queue holds `capacity` items the task waits (**backpressure**, never a drop). `await rx.recv()` returns `Result<T | null, ChanError>`: the next item, or `null` after the sender closed and the queue is empty. `tx.close()` (sync) ends the stream; dropping a `Sender` closes it. There is **no emptiness test**: no `isEmpty`, no `len`, no non-blocking `tryRecv` in Kahn-clean code (a non-blocking receive exists only as an arm of `select`).
* **AS-74. Declared-length streams.** `n.channel<T>(capacity, { length: k })` declares the total number of items. A `send` beyond `k` returns `Err(Overflow)` at that `send` (the extra item is not sent); a stream closed after fewer than `k` items gives the receiver `Err(Truncated)` where it would have received the next item (owner decision (3)). A block's own size is fixed at allocation; writing past it is the ordinary bounds trap.

### 10.3 Exchange blocks

* **AS-75.** `T` of a channel is plain data copied on send, or an exchange block (`Block<S>` with `S` a plain-data struct, `ByteBlock` for raw bytes) **moved** on send: owner states `OWNED(A)` -> `FREE` (in the channel) -> `OWNED(B)`; blocks may contain handles to child blocks and so form **trees** (owner decision (1)); no cycles; no pointer into an isolate's private heap. Use after move is a compile error (`E0803`); the runtime owner check is the second net (a trap, never a silent read).
* **AS-76. Representation on Core Wasm today** (what section 13.3 lowers): a block is an ordinary `[u8]` (or plain struct) in the sender's linear memory; `send` copies it out through the borrowed `bytes` argument of the begin import and the sender releases its copy at once; `recv` copies it into the receiver's memory with the out-buffer protocol. The **semantics are a move** (the compiler forbids any later use; fuel is charged from the cost table, not from the bytes copied) and the **implementation is a copy**, exactly as the owner allowed for engines without shared memory (8.4 text). Payload size per call is bounded by the existing 64 KiB bulk limit; larger blocks are moved in chunks by the runtime-support code or wait for AS-77.
* **AS-77. Zero-copy (native, later browser) needs one IR addition.** A block that lives outside the instance's linear memory (a host arena on native, a transferable `ArrayBuffer` in a browser worker) is accessed through a handle. Two ways:
  1. **Expressible today:** the handle is an `i32` of a `host:block` capability, accessed by imports (`block_get_u8(b, i)`, `block_write(b, off, bytes)`, `send(tx, b)`). Correct and already verifiable; too slow for per-element access in loops.
  2. **The smallest IR change** (open question Q-ASYNC-7): a managed type `Ty::Block(S)` plus two ops `block.get`/`block.set` (field or element at offset, typed like `getfield`/`array.get`) that lower to "owner check, then load/store at base+offset"; a new trap kind `moved` (`TrapKind` 11) for a failed owner check. Owner check per access, hoistable per loop (only the owning isolate can send its block). This is the research note's "intrinsics plus handle" (2), made typed so untrusted IR still has no raw addresses (`ir.md` 4).
* **AS-78. Cancellation and blocks:** AS-55.

### 10.4 `trySend`

* **AS-79.** `tx.trySend(v): Result<void, Busy<T>>` sends without waiting if there is room; otherwise it returns `Err` with the value handed back (`{ kind: "busy"; value: T }`, or `{ kind: "closed"; value: T }`), so a moved block is never lost (the MERA-400 "busy" answer, owner decision (3)). `trySend` observes how full the channel is, so it is an **explicit choice** (AS-61 logs it; it makes the function not Kahn-clean).

### 10.5 Deadlock

* **AS-80. Detection.** The network runtime (the host that runs the isolates) stops the network with a **deadlock** when all of these hold at a quiescent point (between turns of every isolate): no isolate has a runnable task; no isolate is inside a blocking import; no awaitable host operation that can complete from **outside** the network is pending (a timer, a socket, a file, a process, a UI event registration, an external channel end held by the host); every parked task waits on a channel operation, an isolate's end, or a task of its own instance that is itself waiting. For a Kahn-clean network this state is reached under every schedule or under none (AS-58), so the trap is deterministic. It never uses a timeout.
* **AS-81. The trap.** All isolates of the network stop; the run ends with proposed code `E0880` (a run-time stop reported by the host, like fuel exhaustion: `oxi_trap_kind` stays 0). The report lists, for every isolate, every parked task and what it waits on, with the source location carried on the begin call (`!file:lo-hi` in the IR), and the wait-for cycle or the reason no one can proceed:

```text
error[E0880]: deadlock: every isolate of the network waits and nothing outside can wake it
  isolate #0 main      task 1  waits for the end of isolate #1 (producer)      at main.oxs:14:3  `await p?`
  isolate #1 producer  task 1  waits to send on channel #0: full (4 of 4)      at main.oxs:27:5  `await out.send(b)?`
  channel #0 (ByteBlock, capacity 4): receiver held by isolate #0, task 1, which does not read it
  cycle: #0 waits for #1 to end; #1 waits for #0 to read
  help: start the consumer before awaiting the producer, or read from the channel in isolate #0
```

* **AS-82.** Inside a single instance without isolates the same rule applies when `async main` (or a `@host async` task under `oxi run`) is parked with nothing that can wake it (no pending op, no registered callback): `oxi run` reports `E0880` with the task list instead of hanging. A page script waiting for a UI event is not deadlocked (the registration is an outside source).

### 10.6 Snapshots and hibernation

* **AS-83.** Frames and scheduler state are **never** part of a snapshot: their layout is specific to one compiled version (A-60). A program that declares hibernation (owner decision (7)) is snapshotted only at a quiescent point **between messages** (all isolates parked or idle, no op in flight that the snapshot would lose: the MERA-400 "detach only between transfers" rule), and only its `StateBlock`s are written; on resume `main` runs again and restarts its tasks from the state blocks (A-60's idempotent restart). Snapshots are authenticated with the host key and a monotonic counter (owner decision (6)); this spec adds nothing to that design beyond the quiescence rule.

---

## 11. Execution per target

### 11.1 wasmi (servers, `oxi run`, playground, browser core)

* **AS-90.** The transformed module runs unchanged; the scheduler runs at the end of each guest entry; `oxi_tick` returns `now_ms` while the run queue is not empty (A-25). Awaitable ops are implemented by the host with its own event loop (native `oxi run`: a poll/epoll loop or threads inside the host, never visible to the guest).
* **AS-91. Blocking imports in a single-threaded host** (the OxiUI server, the browser core, an ESP32 host loop) use **wasmi resumable calls**: the host function returns a resumable host trap, `call_resumable` returns `ResumableCall::HostTrap` to the embedder, which keeps running its own event loop and later calls `resume` with the import's results (wasmi 2.0.3 `ResumableCall::{Finished, HostTrap, OutOfFuel}` [V]). While suspended the instance is "inside an import": no deliveries, no other entry (the no-re-entry rule holds). Resumable fuel exhaustion (`OutOfFuel`) is not used to extend budgets (8.Lim stays the only way).

### 11.2 Native (w2c2)

* **AS-92.** The same Wasm goes through w2c2; poll functions become C functions with a `switch`. One OS thread per isolate (or a pool); inside an isolate one thread, the same scheduler. Blocking imports block the isolate's thread only. Channels between isolates use the host's queues; with zero-copy blocks (AS-77) the owner state store is a release store and the receiver's load an acquire (research note 2). Fuel follows D-50 (off by default natively, on for hosting); per-block charges and `#uncharged` work as in AS-60 when on.

### 11.3 `micro` (ESP32-S3, FreeRTOS, no threads assumed)

* **AS-93.** One FreeRTOS task runs the host loop and all isolates of the program in the deterministic round-robin of A-67 (`--sched=det`), each isolate a separate w2c2 instance with its own memory. Awaitable ops are driven by the board host's event loop (network stack callbacks, GPIO interrupts turned into completions queued for the next turn). Blocking imports block everything and are discouraged on `micro` (proposed warning `W0803` under the `micro` target for a blocking import inside an async function). The second core of the ESP32-S3 is an optimisation for later (one isolate per core), never required. Frames are heap objects in PSRAM/SRAM like any object; `realtime` profile: non-recursive async call graphs only, static frame sizes, bounded spawn sites (A-78). The board-emulation mode of D-48 reports the same units as on the board.

### 11.4 Browser and JSPI

**Verified facts** (primary sources read 2026-12-09):

| Browser | First version with JSPI on by default | Date | Source | Tag |
|---|---|---|---|---|
| Chrome | 137 | 2025-05-27 | Chrome 137 release notes, entry "JavaScript Promise Integration (JSPI)" | [V] |
| Edge | 137 | 2025-05-29 | Microsoft Edge 137 web platform release notes list "JavaScript Promise Integration (JSPI) in WebAssembly"; date from web-features | [S] (Microsoft page seen in search excerpts only; web-features page [V]) |
| Firefox | 153 | 2026-07-21 | MDN "Firefox 153 release notes for developers", WebAssembly: "JavaScript Promise Integration (JS-PI) is now enabled" (bug 2044809); in 152 behind the preference `javascript.options.wasm_js_promise_integration` (search excerpt) | [V] |
| Safari | 27 | 2026-09-14 | Apple "Safari 27 Release Notes", WebAssembly: "Added support for WebAssembly JavaScript Promise Integration (JSPI). (170260385)" | [V] |

The web-features entry `wasm-jspi` agrees with all four and marks JSPI Baseline "newly available" from 2026-09-14 [V]. The V8 blog post introducing the final API says "available in Chrome 137, and in Firefox 139" [V]; the Firefox part contradicts MDN, which is authoritative for Firefox (139 was at most a flag build). So the roadmap's claim (Chrome/Edge 137, Firefox 153, Safari 27) is **confirmed**.

**What JSPI does and why it does not carry `await`.** JSPI suspends the Wasm stack between a `WebAssembly.promising` export and a `WebAssembly.Suspending` import until a promise settles. In our browser architecture the guest is not a browser Wasm instance: it is interpreted by wasmi, which is itself part of the page core compiled to wasm32 (`oxiterm-web` -> `oxiterm-core` -> `oxiscript-runtime`; the playground likewise). A JSPI suspension inside a guest's host call would suspend **the whole core**: every script of the page, the UI core, rendering input. Even for a guest running directly on the browser engine, a suspension blocks that whole instance (no-re-entry), so all its tasks would serialise behind one wait.

* **AS-94. Decision.** Language `await` never depends on JSPI. In the browser, awaitable ops are implemented in the host's JS bridge with promises, and the completion is queued for the next turn exactly like `host:http` events today. The state-machine transform is the only mechanism on every target.
* **AS-95. JSPI's role (narrow, optional).** (1) A **blocking import** of a guest that runs on the browser's own engine in its own instance (not done today; candidates: a future "browser-native" fast path, and 8.Capsule capsules compiled for the browser whose language runtime expects synchronous I/O, which is the use Apple's announcement names). (2) Host bridge code at a quiescent point that must call a promise-only browser API synchronously (WebCrypto for the snapshot MAC key, OPFS), where freezing the core for that call is acceptable. Neither is required for 8.4.
* **AS-96. Fallback for browsers without JSPI and for wasmi.** Blocking imports in the browser core use wasmi resumable calls (AS-91), which work in every browser that runs Wasm, because the suspension happens inside wasmi, not in the browser engine. **Asyncify** (Binaryen, Apache-2.0) is rejected: it instruments the whole module (size and speed cost on every function that might be on a suspending path), needs a build step on every target, and gives nothing that resumable calls and the state machine do not already give.
* **AS-97. Isolates in the browser.** One Web Worker per isolate (the worker-instance backend of 8.4), each with its own core instance; channels are `postMessage` with **transferable** `ArrayBuffer`s for blocks (the source buffer is detached, the engine-level owner check, research note 1.2 [S]); `SharedArrayBuffer` is not used (it needs cross-origin isolation; research note open question 5 is still the owner's).

### 11.5 WASI 0.3 and the Component Model

WASI 0.3.0 was released on 2026-06-11 (wasi.dev) with `async func`, `stream<T>` and `future<T>` native in the Component Model canonical ABI [S: search excerpts of bytecodealliance.org and wasi.dev; one secondary source gives February 2026, which wasi.dev contradicts]. **AS-98.** Our begin/completion/cancel shape maps one to one onto a component `async func` and our channels onto `stream<T>` (a stream also carries a separate completion future, which matches our `Truncated` rule), so an adapter (`contracts.md` 3, "Component Model adapter: a generator, not a dependency") can expose an OxiScript isolate as a component and import component async functions as awaitable ops. Not in v1; it is the natural interface of 8.Capsule (capsules are components described in WIT).

---

## 12. Errors and proposed reason codes

**Proposed only: none of these is added to `codes.txt` by this document**, and they are written without the `OXS-` prefix until registered (the documentation check accepts only registered `OXS-` codes) (the registry is append-only; codes are added with the slice that implements them, each with a test). Range `E0800-0899` is unused today (`codes.rs` lists 0001-0099 syntax, 0100-0299 types, 0300-0399 names, 0400-0499 capabilities, 0500-0599 profiles, 0900-0999 reserved syntax); the proposal is to assign it to "async, tasks, isolates, channels".

| Code | Severity | Phase | Title | Fix |
|---|---|---|---|---|
| E0800 | error | types | `await` in a function not declared `async` | machine-applicable: insert `async` |
| E0801 | error | types | `@host async` export with a non-`void` result | change the result to `void`, report through state |
| E0802 | error | types | `Pending`/`Task`/endpoint/block not consumed on every path | add `await`, `.cancel()`, `close()` (suggestions) |
| E0803 | error | types | use after move (block, endpoint, `Pending`, `Task`, capability moved into an isolate) | — |
| E0804 | error | types | affine value escapes (stored in a module `let`, a non-affine field, captured by a sync closure) | — |
| E0805 | error | types | `await` in a forbidden context (`defer`, law, kernel/parallel, initialiser, constructor) | — |
| E0806 | error | types | argument of `isolate f(...)` is not sendable | — |
| E0807 | error | types | channel capacity not a positive constant | — |
| E0808 | error | types | `tryScope` child with a different error type `E` | map the error first |
| E0809 | error | types | `isolate f(...)` spawned outside a network scope (`iso.network`) | — |
| E0880 | error | run | deadlock (AS-80, AS-81), with the wait report | — |
| W0800 | warning | types | `async` function without `await` | machine-applicable: remove `async` |
| W0801 | warning | types | blocking import inside an `async` function | use the awaitable form |
| W0802 | warning | types | two concurrent tasks use one capability (effect order depends on timing) | — |
| W0803 | warning | target | blocking import inside an `async` function on target `micro` | — |
| Trap kind 11 `moved` | trap | run | owner check failed on a block handle (only with AS-77 option 2) | — |

Existing codes reused: `OXS-E0900` for `spawn`/`isolate` outside their new positions; `OXS-E0400`/`E0401` for ungranted capabilities and unknown `_begin` functions on an older host; fuel, memory and time stops unchanged.

---

## 13. The gate: three paper lowerings to OxiIR

### 13.0 How they were checked

Each IR listing below was parsed with `oxiscript_ir::parse_module` and checked with `oxiscript_ir::host::verify_with_interfaces` (the structural verifier plus the typed host-boundary check that the runtime and code generator run before linking), using the **unchanged** crate of this branch, against the real `idl/log.idl`, `idl/net.idl` and `idl/fs.idl` with the proposed additions of section 13.4 appended, plus the proposed `host:tx`, `host:rx` and `host:iso` interfaces. Harness: a scratch crate outside the repository with a path dependency on `oxiscript-ir` and `oxiscript-abi`. Result: all three `OK` (6, 12 and 8 functions). Two mutations (a wrong callback type in an import, a wrong result type of a field read) were rejected, so the check is not vacuous. The listings were extracted back from this document and re-checked after writing.

**What the check does not cover.** RC balance (no RC-balance checker exists as a pass; `ir.md` 4 says the 8.M checker is responsible and the verifier does not do it), so retain/release counts were written by hand following `ir.md` 4 and are a gate item of the implementation slice; runtime-support bodies (`sched_wake`, `sched_spawn`, `sched_cancel`, `choice_log`) and the unchanged synchronous out-buffer sequences (`chunk_result`, `take_result`) are elided as `trap unreachable`; source locations (`!file:lo-hi`) are illustrative byte ranges.

**Existing constructs used, and nothing else:** `struct`/`union`/`closure` types, `alloc`, `getfield`/`setfield`, `opt`/`unopt`, `null`, `tag`, `switch` with a trapping default, `br`/`br_if` with block parameters, `call` of functions and typed host imports (consumed `fn` closure arguments), `closure.new`, `global.get` of module globals, `array.new`/`array.set`/`array.get`, `conv`, `retain`/`release`, open-ended function attributes, source locations. **No `Terminator::Await`.**

### 13.1 Example 1: a sequential program awaiting two host calls with `?`

Source (future syntax). Read from a granted connection with `host:net`, then write what arrived to a file with `host:fs`, both awaited, errors propagated with `?`:

```oxs-future
import { Log } from "host:log";
import { Net, Conn } from "host:net";
import { Fs, Dir } from "host:fs";

async function fetchAndStore(net: Net, fs: Fs, conn: Conn, dir: Dir): Result<i32, i32> {
  const n = await net.recv_async(conn, 65536, 5000)?;    // awaitable op: begin, park, complete
  const data = net.chunk(conn)?;                         // synchronous pull (out-buffer protocol)
  await fs.write_file_async(dir, "in.bin", data)?;         // second awaitable op
  return Ok(n);
}

export async function main(log: Log, net: Net, fs: Fs): void {
  const conn = await net.connect_async(0, 5000);
  const dir = fs.root(0);
  switch (conn.kind) {
    case "err":
      log.write(4, `connect failed: ${conn.error}`);
    case "ok":
      switch (dir.kind) {
        case "err":
          log.write(4, `no directory: ${dir.error}`);
        case "ok":
          const r = await fetchAndStore(net, fs, conn.value, dir.value);
          switch (r.kind) {
            case "ok":
              log.write(2, `stored ${r.value} bytes`);
            case "err":
              log.write(4, `failed with status ${r.error}`);
          }
      }
  }
}
```

Lowering of `fetchAndStore` (`main` lowers the same way and is omitted):

```oxir
oxiir 1
module "async_ex1"

; ---- shared by every async function (runtime support, section 7.6) ----
type ResI = union { Ok { value: i32 }, Err { error: i32 } }
type ResB = union { Ok { value: [u8] }, Err { error: i32 } }
; the waiting cell of one host operation: written by the completion callback, read by the frame
type OpCell = struct { done: bool, status: i32, value: i32, wid: u32, wgen: u32 }
; environment of the completion closure handed to the host (the host owns one reference)
type DoneEnv = closure { cell: ref OpCell }

import @net_recv_begin = "host:net@1" "recv_begin" (i32, i32, i32, i32, fn(i32, i32, i32) -> void) -> (i32, i32)
import @net_chunk = "host:net@1" "chunk" (i32, i32, [u8]) -> (i32, i32)
import @net_op_cancel = "host:net@1" "op_cancel" (i32, i32) -> i32
import @fs_write_begin = "host:fs@1" "write_file_begin" (i32, i32, str, [u8], fn(i32, i32, i32) -> void) -> (i32, i32)
import @fs_op_cancel = "host:fs@1" "op_cancel" (i32, i32) -> i32

data @path = "in.bin"

; the task currently being polled (set by the scheduler before each poll)
global @cur_id: u32 = 0
global @cur_gen: u32 = 0

; scheduler: make task (id, gen) ready; a stale generation is ignored (body elided)
func @sched_wake(%id: u32, %gen: u32) -> void {
entry:
  trap unreachable
}

; the completion callback: runs between turns (cb: trampoline), never inside the begin import
func @op_done(%env: ref DoneEnv, %op: i32, %status: i32, %value: i32) -> void {
entry:
  %c: ref OpCell = getfield DoneEnv.cell %env
  setfield OpCell.status %c, %status
  setfield OpCell.value %c, %value
  %t: bool = const true
  setfield OpCell.done %c, %t
  %id: u32 = getfield OpCell.wid %c
  %gen: u32 = getfield OpCell.wgen %c
  call @sched_wake(%id, %gen)
  ret
}

; unchanged synchronous lowering of `net.chunk(conn)` (the out-buffer protocol with its
; retry loop of oxiscript-lower call.rs); body elided in this paper lowering
func @chunk_result(%net: i32, %conn: i32) -> ref ResB {
entry:
  trap unreachable
}

; ---- async function fetchAndStore(net: Net, fs: Fs, conn: Conn, dir: Dir): Result<i32, i32> ----
; frame: parameters (owned by the frame), the live-across-await local `n`, the pending op
type FS = struct { state: i32, net: i32, fs: i32, conn: i32, dir: i32, cell: ref OpCell?, op: i32, n: i32, res: ref ResI? }

func @fas__start(%net: i32, %fs: i32, %conn: i32, %dir: i32) -> ref FS {
entry:
  %f: ref FS = alloc FS
  %z: i32 = const 0
  setfield FS.state %f, %z
  setfield FS.net %f, %net
  setfield FS.fs %f, %fs
  setfield FS.conn %f, %conn
  setfield FS.dir %f, %dir
  ret %f
}

; 0 = pending (parked), 1 = done (result in FS.res)
func @fas__poll(%f: ref FS) -> i32 #async_poll #uncharged("entry", "w1", "park1", "w2", "park2", "bad") {
entry:
  %st: i32 = getfield FS.state %f
  switch %st, [0: s0(), 1: w1(), 2: w2()], default bad()
s0:
  ; await net.recv(conn, 65536, 5000)?  -- begin the host operation
  %cell: ref OpCell = alloc OpCell
  retain %cell
  %cb: fn(i32, i32, i32) -> void = closure.new DoneEnv @op_done(%cell)
  %net: i32 = getfield FS.net %f
  %conn: i32 = getfield FS.conn %f
  %max: i32 = const 65536
  %tmo: i32 = const 5000
  %bs: i32, %op: i32 = call @net_recv_begin(%net, %conn, %max, %tmo, %cb) !0:212-241
  %z0: i32 = const 0
  %bok: bool = eq %bs, %z0
  br_if %bok, s0ok(), s0err()
s0err:
  ; the begin itself failed: `?` returns Err(status). The closure argument was consumed anyway
  ; (a `fn` argument always is); the host releases it at its next quiescent point (abi.md 5.4).
  release %cell
  br fail(%bs)
s0ok:
  setfield FS.op %f, %op
  %co: ref OpCell? = opt %cell
  setfield FS.cell %f, %co
  br w1()
w1:
  %cc: ref OpCell? = getfield FS.cell %f
  %c: ref OpCell = unopt %cc
  %d: bool = getfield OpCell.done %c
  br_if %d, r1(), park1()
park1:
  %id: u32 = global.get @cur_id
  %gen: u32 = global.get @cur_gen
  setfield OpCell.wid %c, %id
  setfield OpCell.wgen %c, %gen
  %one: i32 = const 1
  setfield FS.state %f, %one
  %p: i32 = const 0
  ret %p
r1:
  %s1: i32 = getfield OpCell.status %c
  %n: i32 = getfield OpCell.value %c
  %nul: ref OpCell? = null
  setfield FS.cell %f, %nul
  %z1: i32 = const 0
  %ok1: bool = eq %s1, %z1
  br_if %ok1, got(%n), fail(%s1)
got(%nv: i32):
  ; `n` is live across the next await: it goes into the frame
  setfield FS.n %f, %nv
  ; const data = net.chunk(conn)?  -- synchronous, unchanged lowering
  %net2: i32 = getfield FS.net %f
  %conn2: i32 = getfield FS.conn %f
  %rb: ref ResB = call @chunk_result(%net2, %conn2)
  %tg: u32 = tag %rb
  %okt: u32 = const 0
  %isok: bool = eq %tg, %okt
  br_if %isok, chok(), cherr()
cherr:
  %ce: i32 = getfield ResB::Err.error %rb
  release %rb
  br fail(%ce)
chok:
  %data: [u8] = getfield ResB::Ok.value %rb
  ; await fs.write_file(dir, "in.bin", data)?  -- begin; `data` is borrowed by the import
  %cell2: ref OpCell = alloc OpCell
  retain %cell2
  %cb2: fn(i32, i32, i32) -> void = closure.new DoneEnv @op_done(%cell2)
  %fs: i32 = getfield FS.fs %f
  %dir: i32 = getfield FS.dir %f
  %path: str = str.const @path
  %ws: i32, %op2: i32 = call @fs_write_begin(%fs, %dir, %path, %data, %cb2) !0:281-319
  ; `data` is not live across the await: released before suspending (not a frame field)
  release %rb
  %z2: i32 = const 0
  %wok: bool = eq %ws, %z2
  br_if %wok, s2ok(), s2err()
s2err:
  release %cell2
  br fail(%ws)
s2ok:
  setfield FS.op %f, %op2
  %co2: ref OpCell? = opt %cell2
  setfield FS.cell %f, %co2
  br w2()
w2:
  %cc2: ref OpCell? = getfield FS.cell %f
  %c2: ref OpCell = unopt %cc2
  %d2: bool = getfield OpCell.done %c2
  br_if %d2, r2(), park2()
park2:
  %id2: u32 = global.get @cur_id
  %gen2: u32 = global.get @cur_gen
  setfield OpCell.wid %c2, %id2
  setfield OpCell.wgen %c2, %gen2
  %two: i32 = const 2
  setfield FS.state %f, %two
  %p2: i32 = const 0
  ret %p2
r2:
  %s2: i32 = getfield OpCell.status %c2
  %nul2: ref OpCell? = null
  setfield FS.cell %f, %nul2
  %z3: i32 = const 0
  %ok2: bool = eq %s2, %z3
  br_if %ok2, okres(), fail(%s2)
okres:
  ; return Ok(n): n is reloaded from the frame after the resume
  %nn: i32 = getfield FS.n %f
  %r: ref ResI = alloc ResI::Ok
  setfield.init ResI::Ok.value %r, %nn
  br fin(%r)
fail(%e: i32):
  %er: ref ResI = alloc ResI::Err
  setfield.init ResI::Err.error %er, %e
  br fin(%er)
fin(%out: ref ResI):
  %ro: ref ResI? = opt %out
  setfield FS.res %f, %ro
  %three: i32 = const 3
  setfield FS.state %f, %three
  %dn: i32 = const 1
  ret %dn
bad:
  trap unreachable
}

; cancellation: called by the scheduler only while the frame is parked (state 1 or 2);
; it cancels the pending host operation; the host drops a late completion (generational op ids)
func @fas__cancel(%f: ref FS) -> void {
entry:
  %st: i32 = getfield FS.state %f
  switch %st, [1: c1(), 2: c2()], default out()
c1:
  %net: i32 = getfield FS.net %f
  %op: i32 = getfield FS.op %f
  %s: i32 = call @net_op_cancel(%net, %op)
  br out()
c2:
  %fs: i32 = getfield FS.fs %f
  %op2: i32 = getfield FS.op %f
  %s2: i32 = call @fs_op_cancel(%fs, %op2)
  br out()
out:
  %nul: ref OpCell? = null
  setfield FS.cell %f, %nul
  %four: i32 = const 4
  setfield FS.state %f, %four
  ret
}
```

What it shows: the frame holds the owned parameters, the op handle and cell, and only `n` among the locals (it is the only value live across the second await; `data` is released before suspending, AS-14); `start`/`poll`/`cancel`; `switch` on the state with a trapping default; the inlined AS-23 wrapper (cell, closure consumed by the begin import, park by writing the current task id); every `?` (begin status, completion status, the synchronous `chunk` result) is a branch to one `fail(%e)` block that builds the `Err` with the same `E` (no conversion); the cancel function reaches the host through `op_cancel` for whichever op is pending; `#uncharged` names the dispatch, re-check and park blocks (AS-60).

### 13.2 Example 2: structured concurrency, one child cancelled when the other fails

Source (future syntax):

```oxs-future
import { Net, Conn } from "host:net";

async function part(net: Net, conn: Conn): Result<i32, i32> {
  return Ok(await net.recv_async(conn, 4096, 5000)?);
}

async function both(net: Net, a: Conn, b: Conn): Result<i32, i32> {
  return await tryScope(async (s: TryScope<i32>): Result<i32, i32> => {
    const ta = s.spawn(part(net, a));
    const tb = s.spawn(part(net, b));
    const x = await ta?;       // if tb fails first, the scope cancels ta and this body
    const y = await tb?;
    return Ok(x + y);
  });
}
```

Lowering (the scope body is a literal async arrow, so it is inlined into the frame of `both`, A-12):

```oxir
oxiir 1
module "async_ex2"

type ResI = union { Ok { value: i32 }, Err { error: i32 } }
type OpCell = struct { done: bool, status: i32, value: i32, wid: u32, wgen: u32 }
type DoneEnv = closure { cell: ref OpCell }

import @net_recv_begin = "host:net@1" "recv_begin" (i32, i32, i32, i32, fn(i32, i32, i32) -> void) -> (i32, i32)
import @net_op_cancel = "host:net@1" "op_cancel" (i32, i32) -> i32

global @cur_id: u32 = 0
global @cur_gen: u32 = 0

; ---- runtime support (bodies elided) ----
func @sched_wake(%id: u32, %gen: u32) -> void {
entry:
  trap unreachable
}
; registers a task: `poll` returns 0 pending / 1 done; `cancel` is called at most once, only
; while the task is parked or not yet started; returns the task's (id, generation)
func @sched_spawn(%poll: own fn() -> i32, %cancel: own fn() -> void) -> (u32, u32) {
entry:
  trap unreachable
}
; cancels task (id, gen) now: calls its cancel closure, frees its slot; stale generation = no-op
func @sched_cancel(%id: u32, %gen: u32) -> void {
entry:
  trap unreachable
}
; appends one entry to the choice log (section 9.3): kind 2 = "fail-fast scope", index = child
func @choice_log(%kind: i32, %index: i32) -> void {
entry:
  trap unreachable
}
func @op_done(%env: ref DoneEnv, %op: i32, %status: i32, %value: i32) -> void {
entry:
  %c: ref OpCell = getfield DoneEnv.cell %env
  setfield OpCell.status %c, %status
  setfield OpCell.value %c, %value
  %t: bool = const true
  setfield OpCell.done %c, %t
  %id: u32 = getfield OpCell.wid %c
  %gen: u32 = getfield OpCell.wgen %c
  call @sched_wake(%id, %gen)
  ret
}

; ---- the fail-fast scope: shared by the parent body and the children's thunks ----
; failed/err/who: the first failure; wid/wgen: the parent task while it is parked
type Sc = struct { failed: bool, err: i32, who: i32, wid: u32, wgen: u32 }
; Task<Result<i32, i32>> handle: result cell of one child
type TCell = struct { done: bool, ok: bool, val: i32, err: i32, tid: u32, tgen: u32, wid: u32, wgen: u32 }

; ---- async function part(net: Net, conn: Conn): Result<i32, i32> { return Ok(await net.recv(conn, 4096, 5000)?); }
type P = struct { state: i32, net: i32, conn: i32, cell: ref OpCell?, op: i32, res: ref ResI? }

func @part__poll(%f: ref P) -> i32 #async_poll #uncharged("entry", "w1", "park", "bad") {
entry:
  %st: i32 = getfield P.state %f
  switch %st, [0: s0(), 1: w1()], default bad()
s0:
  %cell: ref OpCell = alloc OpCell
  retain %cell
  %cb: fn(i32, i32, i32) -> void = closure.new DoneEnv @op_done(%cell)
  %net: i32 = getfield P.net %f
  %conn: i32 = getfield P.conn %f
  %max: i32 = const 4096
  %tmo: i32 = const 5000
  %bs: i32, %op: i32 = call @net_recv_begin(%net, %conn, %max, %tmo, %cb)
  %z: i32 = const 0
  %bok: bool = eq %bs, %z
  br_if %bok, s0ok(), s0err()
s0err:
  release %cell
  br fin_err(%bs)
s0ok:
  setfield P.op %f, %op
  %co: ref OpCell? = opt %cell
  setfield P.cell %f, %co
  br w1()
w1:
  %cc: ref OpCell? = getfield P.cell %f
  %c: ref OpCell = unopt %cc
  %d: bool = getfield OpCell.done %c
  br_if %d, r1(), park()
park:
  %id: u32 = global.get @cur_id
  %gen: u32 = global.get @cur_gen
  setfield OpCell.wid %c, %id
  setfield OpCell.wgen %c, %gen
  %one: i32 = const 1
  setfield P.state %f, %one
  %p: i32 = const 0
  ret %p
r1:
  %s: i32 = getfield OpCell.status %c
  %v: i32 = getfield OpCell.value %c
  %nul: ref OpCell? = null
  setfield P.cell %f, %nul
  %z1: i32 = const 0
  %ok: bool = eq %s, %z1
  br_if %ok, fin_ok(%v), fin_err(%s)
fin_ok(%x: i32):
  %r: ref ResI = alloc ResI::Ok
  setfield.init ResI::Ok.value %r, %x
  br fin(%r)
fin_err(%e: i32):
  %er: ref ResI = alloc ResI::Err
  setfield.init ResI::Err.error %er, %e
  br fin(%er)
fin(%out: ref ResI):
  %ro: ref ResI? = opt %out
  setfield P.res %f, %ro
  %two: i32 = const 2
  setfield P.state %f, %two
  %dn: i32 = const 1
  ret %dn
bad:
  trap unreachable
}

func @part__cancel(%f: ref P) -> void {
entry:
  %st: i32 = getfield P.state %f
  %one: i32 = const 1
  %parked: bool = eq %st, %one
  br_if %parked, c1(), out()
c1:
  %net: i32 = getfield P.net %f
  %op: i32 = getfield P.op %f
  %s: i32 = call @net_op_cancel(%net, %op)
  br out()
out:
  %nul: ref OpCell? = null
  setfield P.cell %f, %nul
  %three: i32 = const 3
  setfield P.state %f, %three
  ret
}

; the type-erased scheduler entry of a spawned `part`: poll, publish into the TCell,
; record the first failure in the scope and wake both the joiner and the scope's waiter
type PThunk = closure { fr: ref P, tc: ref TCell, sc: ref Sc, index: i32 }
type PCancel = closure { fr: ref P }

func @part__thunk(%env: ref PThunk) -> i32 {
entry:
  %f: ref P = getfield PThunk.fr %env
  %r: i32 = call @part__poll(%f)
  %z: i32 = const 0
  %pend: bool = eq %r, %z
  br_if %pend, pending(), done()
pending:
  %p: i32 = const 0
  ret %p
done:
  %tc: ref TCell = getfield PThunk.tc %env
  %res: ref ResI? = getfield P.res %f
  %rv: ref ResI = unopt %res
  %tg: u32 = tag %rv
  %okt: u32 = const 0
  %isok: bool = eq %tg, %okt
  br_if %isok, pok(), perr()
pok:
  %v: i32 = getfield ResI::Ok.value %rv
  setfield TCell.val %tc, %v
  %t: bool = const true
  setfield TCell.ok %tc, %t
  br wake()
perr:
  %e: i32 = getfield ResI::Err.error %rv
  setfield TCell.err %tc, %e
  %sc: ref Sc = getfield PThunk.sc %env
  %already: bool = getfield Sc.failed %sc
  br_if %already, wake(), first()
first:
  %t2: bool = const true
  setfield Sc.failed %sc, %t2
  setfield Sc.err %sc, %e
  %ix: i32 = getfield PThunk.index %env
  setfield Sc.who %sc, %ix
  br wake()
wake:
  %t3: bool = const true
  setfield TCell.done %tc, %t3
  %wid: u32 = getfield TCell.wid %tc
  %wgen: u32 = getfield TCell.wgen %tc
  call @sched_wake(%wid, %wgen)
  %sc2: ref Sc = getfield PThunk.sc %env
  %sid: u32 = getfield Sc.wid %sc2
  %sgen: u32 = getfield Sc.wgen %sc2
  call @sched_wake(%sid, %sgen)
  %d: i32 = const 1
  ret %d
}

func @part__cancel_thunk(%env: ref PCancel) -> void {
entry:
  %f: ref P = getfield PCancel.fr %env
  call @part__cancel(%f)
  ret
}

; s.spawn(part(net, conn)): arguments evaluated and the frame allocated now; it first runs
; after the spawning task suspends or ends its turn
func @spawn_part(%net: i32, %conn: i32, %sc: ref Sc, %index: i32) -> ref TCell {
entry:
  %f: ref P = alloc P
  %z: i32 = const 0
  setfield P.state %f, %z
  setfield P.net %f, %net
  setfield P.conn %f, %conn
  %tc: ref TCell = alloc TCell
  retain %tc
  retain %f
  retain %sc
  %th: fn() -> i32 = closure.new PThunk @part__thunk(%f, %tc, %sc, %index)
  %ca: fn() -> void = closure.new PCancel @part__cancel_thunk(%f)
  %id: u32, %gen: u32 = call @sched_spawn(%th, %ca)
  setfield TCell.tid %tc, %id
  setfield TCell.tgen %tc, %gen
  ret %tc
}

; ---- async function both(net: Net, a: Conn, b: Conn): Result<i32, i32>
;      { return await tryScope(async (s) => { const ta = s.spawn(part(net, a)); const tb = s.spawn(part(net, b));
;                                              const x = await ta?; const y = await tb?; return Ok(x + y); }); }
; the scope body is a literal async arrow, so it is inlined into the frame of `both`
type B = struct { state: i32, net: i32, a: i32, b: i32, sc: ref Sc?, ta: ref TCell?, tb: ref TCell?, x: i32, res: ref ResI? }

func @both__poll(%f: ref B) -> i32 #async_poll #uncharged("entry", "wa", "wa2", "parka", "wb", "wb2", "parkb", "bad") {
entry:
  %st: i32 = getfield B.state %f
  switch %st, [0: s0(), 1: wa(), 2: wb()], default bad()
s0:
  %sc: ref Sc = alloc Sc
  %net: i32 = getfield B.net %f
  %a: i32 = getfield B.a %f
  %b: i32 = getfield B.b %f
  %i0: i32 = const 0
  %i1: i32 = const 1
  %ta: ref TCell = call @spawn_part(%net, %a, %sc, %i0)
  %tb: ref TCell = call @spawn_part(%net, %b, %sc, %i1)
  %sco: ref Sc? = opt %sc
  setfield B.sc %f, %sco
  %tao: ref TCell? = opt %ta
  setfield B.ta %f, %tao
  %tbo: ref TCell? = opt %tb
  setfield B.tb %f, %tbo
  br wa()
wa:
  ; every resume inside a fail-fast scope body checks the scope first
  %sca: ref Sc? = getfield B.sc %f
  %scv: ref Sc = unopt %sca
  %fa: bool = getfield Sc.failed %scv
  br_if %fa, failed(), wa2()
wa2:
  %tca: ref TCell? = getfield B.ta %f
  %tav: ref TCell = unopt %tca
  %da: bool = getfield TCell.done %tav
  br_if %da, ga(), parka()
parka:
  %id: u32 = global.get @cur_id
  %gen: u32 = global.get @cur_gen
  setfield TCell.wid %tav, %id
  setfield TCell.wgen %tav, %gen
  %sca2: ref Sc? = getfield B.sc %f
  %scv2: ref Sc = unopt %sca2
  setfield Sc.wid %scv2, %id
  setfield Sc.wgen %scv2, %gen
  %one: i32 = const 1
  setfield B.state %f, %one
  %p: i32 = const 0
  ret %p
ga:
  ; `await ta?`: Ok gives x; Err returns from the scope body (the scope exit cancels tb)
  %oka: bool = getfield TCell.ok %tav
  br_if %oka, gaok(), gaerr()
gaok:
  %xa: i32 = getfield TCell.val %tav
  setfield B.x %f, %xa
  br wb()
gaerr:
  %ea: i32 = getfield TCell.err %tav
  br exit_err(%ea)
wb:
  %scb: ref Sc? = getfield B.sc %f
  %scbv: ref Sc = unopt %scb
  %fb: bool = getfield Sc.failed %scbv
  br_if %fb, failed(), wb2()
wb2:
  %tcb: ref TCell? = getfield B.tb %f
  %tbv: ref TCell = unopt %tcb
  %db: bool = getfield TCell.done %tbv
  br_if %db, gb(), parkb()
parkb:
  %id2: u32 = global.get @cur_id
  %gen2: u32 = global.get @cur_gen
  setfield TCell.wid %tbv, %id2
  setfield TCell.wgen %tbv, %gen2
  %scb2: ref Sc? = getfield B.sc %f
  %scbv2: ref Sc = unopt %scb2
  setfield Sc.wid %scbv2, %id2
  setfield Sc.wgen %scbv2, %gen2
  %two: i32 = const 2
  setfield B.state %f, %two
  %p2: i32 = const 0
  ret %p2
gb:
  %okb: bool = getfield TCell.ok %tbv
  br_if %okb, gbok(), gberr()
gberr:
  %eb: i32 = getfield TCell.err %tbv
  br exit_err(%eb)
gbok:
  ; return Ok(x + y): x reloaded from the frame
  %yb: i32 = getfield TCell.val %tbv
  %xx: i32 = getfield B.x %f
  %sum: i32 = add %xx, %yb
  %r: ref ResI = alloc ResI::Ok
  setfield.init ResI::Ok.value %r, %sum
  br fin(%r)
failed:
  ; the first failing child cancels the rest: the choice "which child failed first" depends on
  ; completion order, so it is logged (replay reproduces it)
  %scf: ref Sc? = getfield B.sc %f
  %scfv: ref Sc = unopt %scf
  %ef: i32 = getfield Sc.err %scfv
  %who: i32 = getfield Sc.who %scfv
  %k: i32 = const 2
  call @choice_log(%k, %who)
  br exit_err(%ef)
exit_err(%e: i32):
  ; scope exit with an error: cancel every child; a finished child has a stale generation (no-op)
  %tc1: ref TCell? = getfield B.ta %f
  %t1: ref TCell = unopt %tc1
  %id1: u32 = getfield TCell.tid %t1
  %g1: u32 = getfield TCell.tgen %t1
  call @sched_cancel(%id1, %g1)
  %tc2: ref TCell? = getfield B.tb %f
  %t2: ref TCell = unopt %tc2
  %id2b: u32 = getfield TCell.tid %t2
  %g2: u32 = getfield TCell.tgen %t2
  call @sched_cancel(%id2b, %g2)
  %er: ref ResI = alloc ResI::Err
  setfield.init ResI::Err.error %er, %e
  br fin(%er)
fin(%out: ref ResI):
  ; scope exit: drop the scope and the task cells (children are finished or cancelled)
  %nsc: ref Sc? = null
  setfield B.sc %f, %nsc
  %nta: ref TCell? = null
  setfield B.ta %f, %nta
  %ntb: ref TCell? = null
  setfield B.tb %f, %ntb
  %ro: ref ResI? = opt %out
  setfield B.res %f, %ro
  %three: i32 = const 3
  setfield B.state %f, %three
  %dn: i32 = const 1
  ret %dn
bad:
  trap unreachable
}

; cancelling `both` (its own parent gave up) cancels the scope's children first
func @both__cancel(%f: ref B) -> void {
entry:
  %st: i32 = getfield B.state %f
  %one: i32 = const 1
  %two: i32 = const 2
  %p1: bool = eq %st, %one
  %p2: bool = eq %st, %two
  %pk: bool = or %p1, %p2
  br_if %pk, kids(), out()
kids:
  %tc1: ref TCell? = getfield B.ta %f
  %t1: ref TCell = unopt %tc1
  %id1: u32 = getfield TCell.tid %t1
  %g1: u32 = getfield TCell.tgen %t1
  call @sched_cancel(%id1, %g1)
  %tc2: ref TCell? = getfield B.tb %f
  %t2: ref TCell = unopt %tc2
  %id2: u32 = getfield TCell.tid %t2
  %g2: u32 = getfield TCell.tgen %t2
  call @sched_cancel(%id2, %g2)
  br out()
out:
  %four: i32 = const 4
  setfield B.state %f, %four
  ret
}
```

What it shows: `spawn` allocates the child frame now and hands two type-erased closures (poll thunk, cancel thunk) to the scheduler (`@spawn_part`); a child's thunk publishes its result into its `TCell` and, on the first `Err`, records it in the shared scope cell `Sc` and wakes **both** its joiner and the scope's waiter; the parent re-checks `Sc.failed` at every resume inside the fail-fast body (`wa`, `wb`, uncharged); the failure path logs the choice (kind 2, index of the failing child: AS-31, AS-61), then `exit_err` cancels every child with `sched_cancel` (a finished child has a stale generation, so the call is a no-op) and the cancelled child's `part__cancel` cancels its pending `recv` at the host; `fin` clears the scope's fields (scope exit releases the task cells, AS-28); `both__cancel` shows that cancelling the parent cancels the scope's children first (AS-52). Replacing `tryScope` by `scope` removes the `Sc` cell, the `failed` checks and the choice log: the deterministic form of AS-31.

### 13.3 Example 3: producer and consumer isolates, backpressure, deadlock

Source (future syntax). The producer moves 100 blocks of 4096 bytes through a channel of capacity 4; the consumer sums the first byte of each block:

```oxs-future
import { Log } from "host:log";
import { Isolates, Network, IsolateError } from "host:iso";
import { ByteBlock, Sender, Receiver, ChanError } from "std/isolate";

export async function producer(out: Sender<ByteBlock>, frames: i32): Result<i32, ChanError> {
  for (const i of range(0, frames)) {
    const b = ByteBlock.alloc(4096);           // fixed size; writing past it is the bounds trap
    b.set(0, (i % 256) as u8);
    await out.send(b)?;                        // moves b; waits while 4 blocks are queued
    // b.set(1, 0u8);                          // would be E0803: b was moved
  }
  out.close();
  return Ok(frames);
}

export async function consumer(inp: Receiver<ByteBlock>): Result<i32, ChanError> {
  let sum: i32 = 0;
  while (true) {
    const m = await inp.recv()?;              // waits while the channel is empty
    if (m === null) {
      return Ok(sum);                          // the producer closed the channel
    }
    sum = sum + (m.get(0) as i32);
  }
}

export async function main(log: Log, iso: Isolates): void {
  const total = await iso.network(async (n: Network): i32 => {
    const ch = n.channel<ByteBlock>(4);                 // declared capacity 4
    const p = n.spawn(isolate producer(ch.tx, 100));    // moves the sending end into isolate 1
    const c = n.spawn(isolate consumer(ch.rx));         // moves the receiving end into isolate 2
    await p;                                            // Result<Result<i32, ChanError>, IsolateError>, ignored here
    return sumOf(await c);
  });
  log.write(2, `sum ${total}`);
}

function sumOf(r: Result<Result<i32, ChanError>, IsolateError>): i32 {
  switch (r.kind) {
    case "err":
      return -1;                                        // the consumer isolate trapped or hit a limit
    case "ok":
      switch (r.value.kind) {
        case "ok":
          return r.value.value;
        case "err":
          return -1;                                    // Closed, Truncated or Overflow
      }
  }
}
```

The **deadlocking** variant changes the order in `main`: it awaits the producer before starting the consumer.

```oxs-future
    const ch = n.channel<ByteBlock>(4);
    const p = n.spawn(isolate producer(ch.tx, 100));
    await p;                                    // the producer fills 4 slots, then waits forever
    const c = n.spawn(isolate consumer(ch.rx)); // never reached
```

Lowering: the producer and the consumer (each runs in its own isolate) and the deadlocking network task. The `Network` scope's capability `iso` is the frame field `Net0.iso`; for brevity the isolate's two-level result is carried in the `OpCell` as status (0 = finished, else the `IsolateError` code) and value (the producer's `i32` result, its own `ChanError` folded into the status), which is a detail of the generated wrapper, not of the IR:

```oxir
oxiir 1
module "async_ex3"

type ResI = union { Ok { value: i32 }, Err { error: i32 } }
type ResB = union { Ok { value: [u8] }, Err { error: i32 } }
type OpCell = struct { done: bool, status: i32, value: i32, wid: u32, wgen: u32 }
type DoneEnv = closure { cell: ref OpCell }

; a Sender and a Receiver are capabilities (one endpoint each), moved into the isolate
import @tx_send_begin = "host:tx@1" "send_begin" (i32, [u8], fn(i32, i32, i32) -> void) -> (i32, i32)
import @tx_close = "host:tx@1" "close" (i32) -> i32
import @tx_op_cancel = "host:tx@1" "op_cancel" (i32, i32) -> i32
import @rx_recv_begin = "host:rx@1" "recv_begin" (i32, fn(i32, i32, i32) -> void) -> (i32, i32)
import @rx_op_cancel = "host:rx@1" "op_cancel" (i32, i32) -> i32
import @iso_channel = "host:iso@1" "channel" (i32, i32) -> (i32, i32)
import @iso_start_begin = "host:iso@1" "start_begin" (i32, i32, i32, i32, i32, fn(i32, i32, i32) -> void) -> (i32, i32)

global @cur_id: u32 = 0
global @cur_gen: u32 = 0

func @sched_wake(%id: u32, %gen: u32) -> void {
entry:
  trap unreachable
}
func @op_done(%env: ref DoneEnv, %op: i32, %status: i32, %value: i32) -> void {
entry:
  %c: ref OpCell = getfield DoneEnv.cell %env
  setfield OpCell.status %c, %status
  setfield OpCell.value %c, %value
  %t: bool = const true
  setfield OpCell.done %c, %t
  %id: u32 = getfield OpCell.wid %c
  %gen: u32 = getfield OpCell.wgen %c
  call @sched_wake(%id, %gen)
  ret
}
; unchanged synchronous lowering of `rx.take(op)` (out-buffer protocol); body elided
func @take_result(%rx: i32, %op: i32) -> ref ResB {
entry:
  trap unreachable
}

; ======== isolate 1: export async function producer(out: Sender<ByteBlock>, frames: i32): Result<i32, ChanError>
;   for (const i of range(0, frames)) { const b = ByteBlock.alloc(4096); b.set(0, (i % 256) as u8); await out.send(b)?; }
;   out.close(); return Ok(frames);
type Pr = struct { state: i32, tx: i32, frames: i32, i: i32, cell: ref OpCell?, op: i32, res: ref ResI? }

func @producer__poll(%f: ref Pr) -> i32 #async_poll #uncharged("entry", "w1", "park", "bad") {
entry:
  %st: i32 = getfield Pr.state %f
  switch %st, [0: s0(), 1: w1()], default bad()
s0:
  %z: i32 = const 0
  br loop(%z)
loop(%i: i32):
  %fr: i32 = getfield Pr.frames %f
  %more: bool = lt %i, %fr
  br_if %more, body(%i), done()
body(%bi: i32):
  ; const b = ByteBlock.alloc(4096): on Core Wasm without shared memory the block is an
  ; ordinary [u8] in this isolate's memory (fixed length: writing past it is the bounds trap)
  %n: i32 = const 4096
  %b: [u8] = array.new %n
  %m: i32 = const 256
  %r: i32 = rem %bi, %m
  %v: u8 = conv.wrap %r
  %z0: i32 = const 0
  array.set %b, %z0, %v
  ; await out.send(b)?: the host copies the block out at the call (the block is now FREE,
  ; owned by the channel); the completion arrives only when the block has entered the
  ; channel's queue: with the queue full (capacity reached) the task stays parked = backpressure
  %cell: ref OpCell = alloc OpCell
  retain %cell
  %cb: fn(i32, i32, i32) -> void = closure.new DoneEnv @op_done(%cell)
  %tx: i32 = getfield Pr.tx %f
  %bs: i32, %op: i32 = call @tx_send_begin(%tx, %b, %cb) !1:233-251
  ; the move: the sender's copy is released here; the checker has already rejected any later use
  release %b
  %z1: i32 = const 0
  %bok: bool = eq %bs, %z1
  br_if %bok, sent(%bi), serr(%bs)
serr(%e0: i32):
  release %cell
  br fail(%e0)
sent(%si: i32):
  setfield Pr.i %f, %si
  setfield Pr.op %f, %op
  %co: ref OpCell? = opt %cell
  setfield Pr.cell %f, %co
  br w1()
w1:
  %cc: ref OpCell? = getfield Pr.cell %f
  %c: ref OpCell = unopt %cc
  %d: bool = getfield OpCell.done %c
  br_if %d, r1(), park()
park:
  %id: u32 = global.get @cur_id
  %gen: u32 = global.get @cur_gen
  setfield OpCell.wid %c, %id
  setfield OpCell.wgen %c, %gen
  %one: i32 = const 1
  setfield Pr.state %f, %one
  %p: i32 = const 0
  ret %p
r1:
  %s: i32 = getfield OpCell.status %c
  %nul: ref OpCell? = null
  setfield Pr.cell %f, %nul
  %z2: i32 = const 0
  %ok: bool = eq %s, %z2
  br_if %ok, next(), fail(%s)
next:
  ; the loop variable is reloaded from the frame after the resume
  %ii: i32 = getfield Pr.i %f
  %k1: i32 = const 1
  %i1: i32 = add %ii, %k1
  br loop(%i1)
done:
  %tx2: i32 = getfield Pr.tx %f
  %cs: i32 = call @tx_close(%tx2)
  %frs: i32 = getfield Pr.frames %f
  %rr: ref ResI = alloc ResI::Ok
  setfield.init ResI::Ok.value %rr, %frs
  br fin(%rr)
fail(%e: i32):
  %er: ref ResI = alloc ResI::Err
  setfield.init ResI::Err.error %er, %e
  br fin(%er)
fin(%out: ref ResI):
  %ro: ref ResI? = opt %out
  setfield Pr.res %f, %ro
  %two: i32 = const 2
  setfield Pr.state %f, %two
  %dn: i32 = const 1
  ret %dn
bad:
  trap unreachable
}

func @producer__cancel(%f: ref Pr) -> void {
entry:
  %st: i32 = getfield Pr.state %f
  %one: i32 = const 1
  %pk: bool = eq %st, %one
  br_if %pk, c1(), out()
c1:
  %tx: i32 = getfield Pr.tx %f
  %op: i32 = getfield Pr.op %f
  %s: i32 = call @tx_op_cancel(%tx, %op)
  br out()
out:
  %nul: ref OpCell? = null
  setfield Pr.cell %f, %nul
  %three: i32 = const 3
  setfield Pr.state %f, %three
  ret
}

; ======== isolate 2: export async function consumer(inp: Receiver<ByteBlock>): Result<i32, ChanError>
;   let sum: i32 = 0;
;   while (true) { const m = await inp.recv()?; if (m === null) { return Ok(sum); } sum = sum + (m.get(0) as i32); }
type Co = struct { state: i32, rx: i32, sum: i32, cell: ref OpCell?, op: i32, res: ref ResI? }

func @consumer__poll(%f: ref Co) -> i32 #async_poll #uncharged("entry", "w1", "park", "bad") {
entry:
  %st: i32 = getfield Co.state %f
  switch %st, [0: top(), 1: w1()], default bad()
top:
  ; await inp.recv(): parks while the channel is empty (Kahn: a blocking read, no emptiness test)
  %cell: ref OpCell = alloc OpCell
  retain %cell
  %cb: fn(i32, i32, i32) -> void = closure.new DoneEnv @op_done(%cell)
  %rx: i32 = getfield Co.rx %f
  %bs: i32, %op: i32 = call @rx_recv_begin(%rx, %cb) !2:150-166
  %z: i32 = const 0
  %bok: bool = eq %bs, %z
  br_if %bok, began(), berr()
berr:
  release %cell
  br fail(%bs)
began:
  setfield Co.op %f, %op
  %co: ref OpCell? = opt %cell
  setfield Co.cell %f, %co
  br w1()
w1:
  %cc: ref OpCell? = getfield Co.cell %f
  %c: ref OpCell = unopt %cc
  %d: bool = getfield OpCell.done %c
  br_if %d, r1(), park()
park:
  %id: u32 = global.get @cur_id
  %gen: u32 = global.get @cur_gen
  setfield OpCell.wid %c, %id
  setfield OpCell.wgen %c, %gen
  %one: i32 = const 1
  setfield Co.state %f, %one
  %p: i32 = const 0
  ret %p
r1:
  ; status 0 and value = block length; value -1 = closed after the last block (m === null);
  ; a declared-length stream that closed early completes with the Truncated status
  %s: i32 = getfield OpCell.status %c
  %len: i32 = getfield OpCell.value %c
  %nul: ref OpCell? = null
  setfield Co.cell %f, %nul
  %z1: i32 = const 0
  %ok: bool = eq %s, %z1
  br_if %ok, gotm(), fail(%s)
gotm:
  %m1: i32 = const -1
  %closed: bool = eq %len, %m1
  br_if %closed, endok(), take()
take:
  ; the block arrives: copied into this isolate's memory (OWNED(B))
  %rx2: i32 = getfield Co.rx %f
  %op2: i32 = getfield Co.op %f
  %rb: ref ResB = call @take_result(%rx2, %op2)
  %tg: u32 = tag %rb
  %okt: u32 = const 0
  %tok: bool = eq %tg, %okt
  br_if %tok, use(), terr()
terr:
  %te: i32 = getfield ResB::Err.error %rb
  release %rb
  br fail(%te)
use:
  %blk: [u8] = getfield ResB::Ok.value %rb
  %z2: i32 = const 0
  %b0: u8 = array.get %blk, %z2
  %b0i: i32 = conv %b0
  %sm: i32 = getfield Co.sum %f
  %sm2: i32 = add %sm, %b0i
  setfield Co.sum %f, %sm2
  ; the block is dropped at the end of the iteration (its last use): freed in this isolate
  release %rb
  br top()
endok:
  %fs: i32 = getfield Co.sum %f
  %rr: ref ResI = alloc ResI::Ok
  setfield.init ResI::Ok.value %rr, %fs
  br fin(%rr)
fail(%e: i32):
  %er: ref ResI = alloc ResI::Err
  setfield.init ResI::Err.error %er, %e
  br fin(%er)
fin(%out: ref ResI):
  %ro: ref ResI? = opt %out
  setfield Co.res %f, %ro
  %two: i32 = const 2
  setfield Co.state %f, %two
  %dn: i32 = const 1
  ret %dn
bad:
  trap unreachable
}

func @consumer__cancel(%f: ref Co) -> void {
entry:
  %st: i32 = getfield Co.state %f
  %one: i32 = const 1
  %pk: bool = eq %st, %one
  br_if %pk, c1(), out()
c1:
  %rx: i32 = getfield Co.rx %f
  %op: i32 = getfield Co.op %f
  %s: i32 = call @rx_op_cancel(%rx, %op)
  br out()
out:
  %nul: ref OpCell? = null
  setfield Co.cell %f, %nul
  %three: i32 = const 3
  setfield Co.state %f, %three
  ret
}

; ======== the network (isolate 0), the DEADLOCKING version of section 13.3:
;   (inside iso.network(async (n: Network): i32 => { ... }), iso = the host:iso capability)
;   const ch = n.channel<ByteBlock>(4);
;   const p = n.spawn(isolate producer(ch.tx, 100));
;   await p;                                    // waits for the producer to finish ...
;   const c = n.spawn(isolate consumer(ch.rx)); // ... but nobody reads before that
; the isolate start is a host operation whose completion is the isolate's end (value = its i32 result)
type Net0 = struct { state: i32, iso: i32, ch: i32, cell: ref OpCell?, op: i32, res: ref ResI? }

func @net0__poll(%f: ref Net0) -> i32 #async_poll #uncharged("entry", "w1", "park", "bad") {
entry:
  %st: i32 = getfield Net0.state %f
  switch %st, [0: s0(), 1: w1()], default bad()
s0:
  %iso: i32 = getfield Net0.iso %f
  %cap: i32 = const 4
  %cs: i32, %ch: i32 = call @iso_channel(%iso, %cap)
  %z: i32 = const 0
  %cok: bool = eq %cs, %z
  br_if %cok, mk(), fail(%cs)
mk:
  setfield Net0.ch %f, %ch
  %cell: ref OpCell = alloc OpCell
  retain %cell
  %cb: fn(i32, i32, i32) -> void = closure.new DoneEnv @op_done(%cell)
  %entry_producer: i32 = const 1
  %end_tx: i32 = const 0
  %frames: i32 = const 100
  %iso2: i32 = getfield Net0.iso %f
  %ss: i32, %op: i32 = call @iso_start_begin(%iso2, %entry_producer, %ch, %end_tx, %frames, %cb) !0:118-159
  %z1: i32 = const 0
  %sok: bool = eq %ss, %z1
  br_if %sok, started(), serr()
serr:
  release %cell
  br fail(%ss)
started:
  setfield Net0.op %f, %op
  %co: ref OpCell? = opt %cell
  setfield Net0.cell %f, %co
  br w1()
w1:
  %cc: ref OpCell? = getfield Net0.cell %f
  %c: ref OpCell = unopt %cc
  %d: bool = getfield OpCell.done %c
  br_if %d, r1(), park()
park:
  ; after the producer has sent 4 blocks, it is parked on a full channel and this task is
  ; parked on the producer's end: no runnable task in any isolate, no host operation that can
  ; complete from outside the network -> the runtime stops the network with the deadlock report
  %id: u32 = global.get @cur_id
  %gen: u32 = global.get @cur_gen
  setfield OpCell.wid %c, %id
  setfield OpCell.wgen %c, %gen
  %one: i32 = const 1
  setfield Net0.state %f, %one
  %p: i32 = const 0
  ret %p
r1:
  %s: i32 = getfield OpCell.status %c
  %v: i32 = getfield OpCell.value %c
  %nul: ref OpCell? = null
  setfield Net0.cell %f, %nul
  %z2: i32 = const 0
  %ok: bool = eq %s, %z2
  br_if %ok, okv(%v), fail(%s)
okv(%x: i32):
  %rr: ref ResI = alloc ResI::Ok
  setfield.init ResI::Ok.value %rr, %x
  br fin(%rr)
fail(%e: i32):
  %er: ref ResI = alloc ResI::Err
  setfield.init ResI::Err.error %er, %e
  br fin(%er)
fin(%out: ref ResI):
  %ro: ref ResI? = opt %out
  setfield Net0.res %f, %ro
  %two: i32 = const 2
  setfield Net0.state %f, %two
  %dn: i32 = const 1
  ret %dn
bad:
  trap unreachable
}
```

What it shows. **Backpressure:** the producer's `send_begin` copies the block out (the move: `release %b` right after the call, AS-76) and its completion is delivered only when the block has entered the queue; with 4 blocks queued the producer stays parked in `park`, consuming no fuel (AS-60), until the consumer's `recv` frees a slot. **Recv on empty:** the consumer parks in `park` until a block or the close arrives; `value = -1` is end of stream (`m === null`), a non-zero status is `Err(Truncated)` or `Err(Closed)`. **Deadlock:** in the variant, isolate 0 parks in `@net0__poll` waiting for the producer's end, the producer parks on a full channel after four sends, and the consumer was never started; no task is runnable and no outside operation is pending, so the runtime raises `E0880` with the report of AS-81; the source locations on the begin calls (`!0:118-159`, `!1:233-251`) are what the report prints. The correct `main` starts both isolates before awaiting either.

**What cannot be expressed with today's IR (stated exactly):**

1. **A block type with an owner state.** In this lowering a block is a `[u8]` in the isolate's own memory and the move is a copy plus `release`; the move rule is enforced only by the checker (`E0803`). The IR has no type for "a block that lives outside linear memory", no owner-state word, and no runtime owner check. That is enough for correctness on Core Wasm (the sender's copy is gone, so there is nothing to misuse), but not for zero-copy. Smallest change: AS-77 option 2 (`Ty::Block(S)`, `block.get`/`block.set`, trap kind `moved`). Open question Q-ASYNC-7.
2. **Block trees.** A tree is serialised into one payload by runtime-support code in this representation (child handles become offsets); with option 2 a child handle is a field of type `Block(S2)` inside `S`, owned by its parent. Same open question.
3. **Which isolate entry is started.** `start_begin` takes an entry index into a table the compiler would emit (one entry per function used with `isolate`); the table is a manifest addition (`oxi.manifest` custom section), not an IR change.

Everything else (backpressure, recv on empty, close, `Truncated`, deadlock detection, the report's source locations, cancellation of a pending send or recv) is expressed with existing constructs plus host behaviour.

### 13.4 Proposed IDL used by the lowerings

Additions to the existing interfaces (appended to the real `net.idl` and `fs.idl`, same `@1`, AS-24) and the new channel and isolate interfaces (the expanded form of `async fn`; a program never writes these names):

```text
interface Net "host:net" @1 {
    // ... all existing members of idl/net.idl unchanged ...
    // PROPOSED 8.4a additions (expanded form of `async fn recv(conn: Conn, max: i32, timeout_ms: i32) -> result<i32>`)
    handle Op;
    callback Done(op: Op, status: i32, value: i32);
    fn recv_begin(conn: Conn, max: i32, timeout_ms: i32, cb: Done) -> result<Op>;
    fn connect_begin(index: i32, timeout_ms: i32, cb: Done) -> result<Op>;   // value = the Conn handle
    fn op_cancel(op: Op) -> result<void>;
}

interface Fs "host:fs" @1 {
    // ... all existing members of idl/fs.idl unchanged ...
    // PROPOSED 8.4a additions (expanded form of `async fn write_file(dir: Dir, path: str, data: bytes) -> result<void>`)
    handle Op;
    callback Done(op: Op, status: i32, value: i32);
    fn write_file_begin(dir: Dir, path: str, data: bytes, cb: Done) -> result<Op>;
    fn op_cancel(op: Op) -> result<void>;
}

// PROPOSED 8.4a: channel endpoints and isolates
interface Tx "host:tx" @1 {
    handle Op;
    callback Done(op: Op, status: i32, value: i32);
    fn send_begin(data: bytes, cb: Done) -> result<Op>;
    fn try_send(data: bytes) -> result<void>;
    fn close() -> result<void>;
    fn op_cancel(op: Op) -> result<void>;
}
interface Rx "host:rx" @1 {
    handle Op;
    callback Done(op: Op, status: i32, value: i32);
    fn recv_begin(cb: Done) -> result<Op>;
    fn take(op: Op) -> result<bytes>;
    fn op_cancel(op: Op) -> result<void>;
}
interface Iso "host:iso" @1 {
    handle Chan;
    handle Op;
    callback Done(op: Op, status: i32, value: i32);
    fn channel(capacity: i32) -> result<Chan>;
    fn start_begin(entry: i32, chan: Chan, end: i32, arg: i32, cb: Done) -> result<Op>;
    fn op_cancel(op: Op) -> result<void>;
}
```

`Tx` and `Rx` are capabilities whose instance **is** one channel end: moving an endpoint into an isolate moves a capability, which is exactly the existing rule "an isolate gets only what is moved into it" (`contracts.md` 3). Their handles appear in the isolate's `needs` like any capability; whether the checker should generate those `needs` lines from the entry's parameters is open question Q-ASYNC-10.

---

## 14. Prior art: what we take and what we do not

| System | We take | We do not take |
|---|---|---|
| **Rust async** (state machines, `Future`, executors, cancellation by drop) | Compiler-generated state machines as the lowering; cancellation = not polled again; must-use pending values | `Pin` (frames own their data, never self-reference); executor choice as an ecosystem split (one runtime-support scheduler); "cancel safety" folklore (cancellation only at awaits, `defer`, AS-55 rules for channel ops) |
| **Kotlin coroutines** | Structured concurrency (`coroutineScope`), cooperative cancellation at suspension points, timeouts as library code | Cancellation as an exception (`CancellationException`); automatic sibling cancellation on every failure (we make it explicit: `tryScope`) |
| **Trio nurseries** | Children cannot outlive the block; the nursery object passed explicitly (`s.spawn`) | Join-by-default at block exit (we cancel unconsumed children, A-13: an early `?` must not wait for slow siblings) |
| **Swift structured concurrency and actors** | Task groups bound to scopes; region-based isolation (SE-0414) as the model for "no use after send" | Cancellation as a polled flag; actors with re-entrant mailboxes (our isolates are Kahn processes with fixed channels; re-entrancy is excluded by the no-re-entry rule) |
| **Erlang** | Isolated processes with private heaps, per-process accounting (reductions ~ per-isolate fuel), "let it crash" with the parent deciding (AS-71) | Unbounded mailboxes with selective receive in arrival order (nondeterministic by default; ours is deterministic by default, choice explicit); preemptive scheduling inside a process |
| **occam / CSP / transputer** | Channels as the only communication, `ALT` as the one explicit choice (our `select`), usage rules checked by the compiler (single reader/writer) | Synchronous rendezvous channels only (we have declared capacities); `PRI ALT` without a log |
| **Kahn process networks** | The determinacy theorem and its conditions (blocking reads, single reader/writer, no emptiness test) as the definition of Kahn-clean (section 9.2); deadlock as a schedule-independent property with bounded channels | Unbounded channels and Parks's run-time capacity growth (capacity is declared and part of the program's meaning, owner decision (3)) |
| **JSPI** | Verified availability (section 11.4); a narrow role for blocking imports of guests on the browser's own engine and for host bridge code | Language `await` built on JSPI (it would suspend the whole page core, section 11.4) |
| **Asyncify** | Nothing | Whole-module instrumentation; replaced by the state machine (language) and wasmi resumable calls (blocking imports) |
| **WASI 0.3 / Component Model async** (`async func`, `stream<T>`, `future<T>`) | The begin/completion/cancel shape is compatible; adapter later for 8.Capsule (AS-98) | A dependency in v1 (the Component Model is out of scope initially, roadmap invariants R3-178) |
| **Go** | `context`-style cancellation is subsumed by scopes | Stackful goroutines (need stack switching; not in Core Wasm, P-7) |
| **Zig** | The lesson: async is cross-cutting and must be specified before the compiler hardens; the `Io` interface passed explicitly = our capabilities | Removing and redesigning later |

---

## 15. Out of scope for v1

* `Promise<T>` objects, `.then`, shared or multi-consumer futures, `Promise.all/race/any` over arbitrary values (scopes, `select` and std helpers instead).
* Generators, `yield`, `for await`, async iterators, `Stream<T>` in the language (channels cover streaming between isolates).
* Effect polymorphism (AS-6); async `drop`/destructors; shielding from cancellation; per-task fuel limits.
* Multi-producer or multi-consumer channels (fan-in through a merging isolate with `select`); `Frozen<T>` shared immutable blocks (research note open question 2, still the owner's).
* Zero-copy blocks (AS-77 option 2) in the first slice; snapshots of tasks or frames; migrating frames across reloads.
* Preemption inside a task; shared-memory Wasm threads; Wasm stack switching; JSPI-based `await`; Asyncify.
* Component Model export of isolates (AS-98) and `host:dom` async APIs (8.Dom waits for 8.4).

---

## 16. Questions for the owner (decided 2026-12-09)

**Owner decision 2026-12-09: every recommendation below is accepted (Q-ASYNC-6..12).** Each with a recommendation. Decided here and easy to reverse (not asked): the `E0800` range, `MAX_POLLS_PER_TURN = 64`, `max_tasks = 1024`, the names `OpCell`, `tryScope`, `ByteBlock`.

1. **Q-ASYNC-6 `tryScope`: a language construct or only a library function?** Recommendation: **language-level name** (`tryScope`), implemented over `select` in std where possible; the checker enforces "same `E`" and the cancellation of the body. It keeps the explicit nondeterminism visible in the source.
2. **Q-ASYNC-7 Zero-copy blocks: add `Ty::Block(S)` + `block.get/set` + trap kind `moved` to OxiIR (AS-77 option 2) in 8.4, or start with copy semantics (AS-76) and add it after measuring?** Recommendation: **start with copies** (correct on every engine, no IR change, the gate of 8.4 "parallel = sequential" does not need speed), add option 2 in a measured follow-up when a workload (images, audio, JSON documents) shows the copy cost. Not reversible cheaply later: none, the source language is the same either way.
3. **Q-ASYNC-8 Async slices before D-48 per-block charging is on the interpreter path?** Recommendation: **no**, wait for 8.2b slice 2's cost table on wasmi, so async fuel is schedule-independent from the first release (AS-63). If you want async earlier, ship it with a report line "fuel of async programs may vary between schedules".
   **Owner correction 2026-12-11:** the agreement of fuel units between the interpreter and native code is to come from long measurements and calibration per target (D-48, D-54: a stress test on the target calibrates fuel to the common units, pinned to the code generator version, with a recalibration notice), not from compiling the D-48 counter into code the interpreter runs. That counter made the 0.0.75 interpreter about 2x slower and is being removed from the interpreter path. Q-ASYNC-8 therefore reads: no async release before calibrated units agree between engines independently of the schedule.
4. **Q-ASYNC-9 Turning the choice log off: where?** Recommendation: on by default as you decided; off only by the programmer in `oxi.toml` `[runtime] choice_log = false` (a request like `[limits]`), never by an attribute in the source, so a library cannot silently disable it.
5. **Q-ASYNC-10 Channel endpoints as capabilities: should `needs` lines for `host:tx`/`host:rx` be generated by the checker from an isolate entry's parameters?** Recommendation: **yes, generated** (a programmer writes `Sender<T>` in the signature, never `host:tx` in `oxi.toml`); `OXS-E0402` keeps applying to the program's own `main`.
6. **Q-ASYNC-11 Names of awaitable host calls: `net.recv_async(...)` next to blocking `net.recv(...)`, or a versioned interface where `recv` itself is awaitable (`host:net@2`)?** Recommendation: **the `_async` suffix in `@1`** (`recv_async`, `write_file_async`: additive, AS-24; existing programs and the counter App Server keep working; the suffix follows the existing snake_case IDL names and tells the reader the call must be awaited). Alternative: `@2` with `async fn recv` and blocking calls removed, cleaner names, but every existing program must migrate.
7. **Q-ASYNC-12 `select` syntax.** Recommendation: the `select { case v = await e: ...; }` form of AS-32 (reads like `switch`, the reserved-word list already has nothing better); alternative: a std function over an array of arms, which needs closures for every arm and is harder for the checker to make exhaustive.

---

## 17. What blocks 8.4 now, and the next steps

1. ~~Owner review of this document (the 8.4a gate) and answers to Q-ASYNC-6..12.~~ Done 2026-12-09: all recommendations accepted.
2. **D-48 per-block charging on the interpreter path** ([8.2b AOT release path](../../roadmap/oxiscript.md#s-8-2b), slice 2: the shared cost table, also used on wasmi), for AS-60/AS-63; until then async fuel is not schedule-independent.
3. **Documentation follow-ups** (one line each, after the review): roadmap 8.4a scope line "inferred and checked effect, written keyword"; `abi.md` 3.5: adding functions to an interface keeps its version; `ir.md` 7: `Terminator::Await` stays reserved and is not needed by the transform (AS-40); `contracts.md` 3 row "Threads / isolates": same sentence.
4. **Implementation order** (each with BAD ACTOR and the leak check, first note section 12, unchanged in shape): A1 scheduler + `OpCell` + `host:timer` with a virtual clock; A2 front end (`async`/`await`, effect inference AS-1, affine checks AS-8, codes); A3 transform (this section 13 as golden IR, RC-balance by test); A4 IDL `async fn` sugar and the `_async` forms of `proc.run` and `net.*`; then 8.4 proper: isolates, channels, deadlock detection, choice log and replay, `--sched=det`, randomised-schedule tests for the "parallel = sequential" gate.
5. Nothing in 8.4 Concurrency and ecosystem depends on 8.3b Auto-vectoriser v0 (owner 2026-12-09), on JSPI, or on any Wasm proposal.

---

## 18. Sources

Repository [R]: `docs/roadmap/oxiscript.md` (D-27, D-35, D-48, D-50, P-4, 8.4a, 8.4, 8.Capsule, 8.Dom, 8.IO, invariants paragraph); `docs/research/oxiscript-async-spec.md`; `docs/research/concurrency-exchange-blocks.md`; `docs/oxiscript/abi.md` (3.4, 3.5, 3.6, 4, 5.2-5.10); `docs/oxiscript/ir.md` (1-7); `docs/oxiscript/contracts.md` 3; `docs/oxiscript/grammar.md` 1; `oxiscript/oxiscript-abi/idl/{net,proc,fs,clock,http,state}.idl`; `oxiscript/oxiscript-ir/src/{host,verify,types,lib}.rs`; `oxiscript/oxiscript-lower/src/call.rs` (`out_buffer_call`); `oxiscript/oxiscript-syntax/src/parser/expr.rs`; `oxiscript/oxiscript-abi/src/codes.rs`; `docs/stages/8.2b/implementation-slice1.md`; `docs/stages/8.IO/slice2.md`; `oxiterm-web/Cargo.toml`, `oxiterm-core/Cargo.toml`, `oxiscript/oxiscript-playground/Cargo.toml`; `Cargo.lock` (wasmi 2.0.3).

Crate source [V]: wasmi 2.0.3 `src/engine/resumable.rs` (`ResumableCall::{Finished, HostTrap, OutOfFuel}`, `resume`).

Web, read for this document [V] or seen in search excerpts [S]:

1. Chrome 137 release notes (JSPI; stable 2025-05-27): https://developer.chrome.com/release-notes/137 [V]
2. Microsoft Edge 137 web platform release notes (JSPI listed): https://learn.microsoft.com/en-us/microsoft-edge/web-platform/release-notes/137 [S]
3. MDN, Firefox 153 release notes for developers (JS-PI enabled; released 2026-07-21): https://developer.mozilla.org/en-US/docs/Mozilla/Firefox/Releases/153 [V]
4. MDN, Firefox 152 release notes (preference `javascript.options.wasm_js_promise_integration`): https://developer.mozilla.org/en-US/docs/Mozilla/Firefox/Releases/152 [S]
5. Apple, Safari 27 Release Notes (released 2026-09-14; WebAssembly: JSPI support, 170260385): https://developer.apple.com/documentation/safari-release-notes/safari-27-release-notes [V]
6. WebKit blog, News from WWDC26 (Safari 27 beta adds JSPI; porting code that expects synchronous I/O): https://webkit.org/blog/17967/news-from-wwdc26-webkit-in-saf [V]
7. web-features explorer, `wasm-jspi` (Chrome/Edge 137, Firefox 153, Safari 27; Baseline newly available 2026-09-14): https://web-platform-dx.github.io/web-features-explorer/features/wasm-jspi [V]
8. V8 blog, "WebAssembly JSPI has a new API" / "Introducing the WebAssembly JavaScript Promise Integration API" (says Chrome 137 and Firefox 139; the Firefox number contradicts MDN): https://v8.dev/blog/jspi [V]
9. WASI 0.3 announcement and release page (async func, stream, future; 0.3.0 on 2026-06-11): https://bytecodealliance.org/articles/WASI-0.3 , https://wasi.dev/releases/wasi-p3 [S]
10. Binaryen Asyncify (Apache-2.0): https://github.com/WebAssembly/binaryen [U: licence and design recalled, not re-read]
11. Kahn process networks (conditions of determinacy): https://en.wikipedia.org/wiki/Kahn_process_networks [S, via the research note]
12. Swift SE-0414 region-based isolation: https://github.com/swiftlang/swift-evolution/blob/main/proposals/0414-region-based-isolation.md [S, via the research note]
13. The prior-art references of the first note (Rust async book, Kotlin docs, SE-0304, Trio, Erlang, Zig) are listed in `docs/research/oxiscript-async-spec.md` section 14 with their tags.
