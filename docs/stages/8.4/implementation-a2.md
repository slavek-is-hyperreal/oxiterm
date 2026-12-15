# Stage 8.4 Step A2 Implementation: the async front end (syntax, checker, refusal at lowering)

**Scope:** step A2 of [D-60 / async-spec.md](../8.4a/async-spec.md) (section 17, item 4): the front end only. `async`, `await`, `defer`, `select`, `s.spawn`, `scope` / `tryScope`, the async effect (AS-1..AS-6, AS-9), the affine checks (AS-8), the structured-concurrency rules that can be checked statically (AS-27, AS-28, AS-30), `@host async` and `async` interface members, reason codes. A program that uses any of it is **checked, not runnable**: lowering (the state-machine transform, A3) refuses it with `OXS-E0700`.

Not in A2 (left for later steps): the transform and its golden IR (A3), IDL `async fn` sugar and the `_async` host members (`recv_async`, ...; A4), isolates, channels, `ByteBlock`, `needs` generation for channel ends (Q-ASYNC-10; 8.4 proper), deadlock detection, the choice log, the blocking-import warnings `W0801..W0803` (they need the IDL `blocking` marker of A4).

## 1. What was built

### 1.1 Syntax (`oxiscript-syntax`)
* **AST.** `ExprKind::Await(e)`, `ExprKind::Isolate(call)`, `StmtKind::Defer(block)`, `StmtKind::Select(SelectStmt { arms })` with `SelectArm { binding: Pattern, awaited: Expr, body }`, `ArrowFn::is_async`, `TypeExprKind::Fn { is_async }`; `FnModifiers::is_async` (already a slot) is now set for functions, methods and interface members. `visit::uses_async(&Module)` finds any of them.
* **Parser.** The words `async await defer spawn isolate` stay lexed as reserved words and stay `OXS-E0900` everywhere except the positions of the spec's grammar delta (section 4.5): `async function`, `async` before a method / interface member name, `async (...) => ...` and `async x => ...`, `async (P) => R` as a type, `await Unary` (`await e?` parses as `Try(Await(e))`, `await (e?)` as `Await(Paren(Try(e)))`), `defer {` and `select {` at the start of a statement (`select` is contextual), `.spawn` / `?.spawn` as a member name, `isolate Call` as a prefix operator. `select` needs at least `case` arms of the form `case v = await e:`.
* **Formatter.** Prints all of the above in canonical form; round-trip tests cover each form and the three gate examples of the spec.
* `scope(...)` and `tryScope(...)` use the spec's **call form** (`await scope(async (s: Scope): R => { ... })`, AS-27, AS-30), so they are not syntax. (The task text of A2 said "`scope { ... }`"; the accepted spec says the call form and the examples in section 13 use it.)

### 1.2 Checker (`oxiscript-check`)
* **Types.** `Pending<R>`, `Task<R>`, `Scope`, `TryScope<E>` are opaque classes of the implicit prelude (`PRELUDE_SRC`); `Checked::async_lang` names them, `Checked::async_result(ty)` unwraps `Pending<R>` / `Task<R>`. They cannot be created with `new` (`OXS-E0119`) and are not constructible by any other way.
* **Signatures.** `FnSig::ret` (and `IfaceMethod::ret`) of an `async` declaration is `Pending<R>`, the type of a call; `FnSig::is_async` / `IfaceMethod::is_async` say why, and the body is checked against `R` (`Checker::body_ret_of`). The type of an async function value is `Fn(P, Pending<R>)`: `async (P) => R` and `(P) => Pending<R>` are one type, and a sync function type `(P) => R` never accepts an async function (AS-3). Interface conformance compares the `async` flags (AS-4): a sync method that returns `Pending<R>` does not satisfy an `async` member, and the other way round.
* **The effect (AS-1, AS-2).** `await` and `select` need an `async` function, method or arrow. Otherwise `OXS-E0800` once per body, with a machine-applicable fix: `async` is inserted after `export` and attributes (before `function`), before a method name, or before an arrow's parameter list. An `async` body that never awaits gets `OXS-W0800` (fix: remove `async `). `OXS-E0805` covers `await` / `select` in a `defer` body, a law, a module or field initialiser, a constructor and a default parameter value. `@host async` exports must return `void` (`OXS-E0801`); `export async function main` is allowed.
* **`scope` / `tryScope`** are checker builtins like `range` (`Builtin::Scope`, `Builtin::TryScope`; a declaration of the same name in the program shadows them, so an existing parameter called `scope` keeps working). `scope(body)` types `body: async (s: Scope) => R` and yields `Pending<R>`; `tryScope(body)` types `async (s: TryScope<E>) => Result<T, E>` and reports `OXS-E0808` when the body's error type differs. Members: `s.spawn(p: Pending<R>): Task<R>` (`Builtin::ScopeSpawn`; on a `TryScope<E>` the child must be `Result<_, E>`, `Builtin::TryScopeSpawn`, `OXS-E0808`), `t.cancel(): void` (`Builtin::TaskCancel`). `spawn` and `cancel` are refused in a `defer` body.
* **Affine pass (`affine.rs`, AS-8).** One pass per function body, run only when a `Pending`, `Task`, `Scope` or `TryScope` appears in it. Every use of a `Pending` / `Task` local is a move. Branches are joined (consumed on one path only is "maybe"), loops are walked once and the state the head sees again (`join(entry, end of body)`) is compared with the consumptions of outer locals inside the body, so a move inside a loop is a use after move in the next iteration (work is linear at any nesting depth, with a visit budget of 1M per function body as a backstop), `break` / `continue` / `return` / `?` check the live locals of the scopes they leave, an `async` arrow that captures one consumes it (the arrow body is analysed as a function of its own). Codes: `OXS-E0802` (live at an exit, dropped call result, overwritten live local), `OXS-E0803`, `OXS-E0804` (captured by a non-`async` closure; stored in a field, an array element type or a module `let`; returned out of a `scope` body). A `Task` live at a **`?` exit** is deliberately not reported: leaving a scope cancels its unfinished children (AS-28, spec section 6.2 example 2 must produce no diagnostic), a `Task` live at any other exit is `OXS-E0802`; a live `Pending` is always `OXS-E0802`. The pass is skipped for a body that already has errors.
* **`select`** types each arm (`Pending<R>` / `Task<R>` -> `R`), joins the arm flows like a `switch`, and consumes the awaited operands.
* **`isolate f(args)`** parses; the checker reports `OXS-E0900` (8.4 proper).

### 1.3 Lowering guard (`oxiscript-lower`)
`lower_with_budget` (the single choke point of `lower`, `lower_full`, `compile_program`, `compile_source`, the playground, page scripts and `oxi-native`) scans the parsed modules with `uses_async` and returns `OXS-E0700` "async lowering is not implemented yet (8.4 A3): ..." before any IR is produced. The two `match`es over `ExprKind` / `StmtKind` in the lowering carry the same refusal for a direct caller. `oxi check` does not lower, so it accepts such programs.

### 1.4 Tooling and docs
`oxi check --fix` applies the `E0800` fix (`report::applicability`: machine-applicable). The `W0800` fix (remove `async`) is **maybe-incorrect**, not machine-applicable as the spec's table says: removing `async` turns the call type from `Pending<R>` into `R`, so every `await` of that function becomes an error, and before A4 every leaf function warns; see open question 7. `oxi explain` has examples for every new code. `docs/oxiscript/grammar.md` section 3.5 describes the checked syntax; the AGENTS core block (template, root `AGENTS.md`, `llms.txt`) has one item saying "checked, not yet runnable" and carries no async code block, so no agent writes async code for a program that has to run today.

## 2. Reason codes registered (append-only, range 0800-0899 = async)

| Code | Emitted by | Test |
|---|---|---|
| `OXS-E0800` `await` in a function not declared `async` | `Checker::note_await` | `async_a2.rs` (`missing_async_is_e0800...`, `e0800_fix_goes_after...`, `await_in_a_sync_arrow...`), explain example |
| `OXS-E0801` `@host async` with a result other than `void` | `check_export_sig` | `host_async_exports_and_async_main` |
| `OXS-E0802` `Pending`/`Task` not consumed on every path | `affine.rs` | `a_dropped_pending...`, `consumed_on_some_paths...`, `scope_spawn_await_and_cancel`, ... |
| `OXS-E0803` use of a moved `Pending`/`Task` | `affine.rs` | `use_after_move_is_e0803`, `escapes_are_e0804` |
| `OXS-E0804` handle escapes | field / array / global types, `affine.rs`, `scope_call` | `escapes_are_e0804`, `nothing_escapes_its_scope` |
| `OXS-E0805` `await` in a forbidden context | `note_await`, `lang_member` | `forbidden_contexts_are_e0805` |
| `OXS-E0808` `tryScope` child or body with another `E` | `scope_call`, `check_try_spawn` | `try_scope_same_e_rule` |
| `OXS-W0800` `async` function without `await` | `warn_async_without_await` | `async_without_await_warns_w0800...` |

Proposed by the spec and **not** registered (nothing emits them yet): `E0806` (argument of `isolate f(...)` not sendable), `E0807` (channel capacity), `E0809` (isolate outside a network scope), `E0880` (deadlock, run time), `W0801`..`W0803` (blocking import in an `async` function). `OXS-E0700` (existing) is the refusal at lowering; `OXS-E0900` (existing) covers `isolate` and the words in positions the grammar does not allow.

## 3. Tests

* `oxiscript-syntax/tests/async_a2.rs`: parse and format round trips of every form, `await e?` versus `await (e?)`, `spawn` only after `.`, `defer` / `select` / `isolate`, the reserved words that stay reserved, the spec's `oxs-future` blocks (all three gate examples parse and re-format). Two existing tests were rewritten (not weakened): `e18_05_defer_block_is_a_statement_other_forms_report_once` (the block form is now valid, `defer g();` is still `OXS-E0900`) and the invalid-corpus case `28_async` (now `const async: i32 = 1;`, still `OXS-E0900`).
* `oxiscript-check/tests/async_a2.rs`: positive and negative tests for every rule and code above, the `--fix` text of `E0800` / `W0800`, interface conformance both ways, `tryScope` same-`E`, the early-`?` exit, and the gate examples read straight from the spec file (section 13).
* `oxiscript-lower/tests/async_a2_refusal.rs`: every async construct is refused with `OXS-E0700` by `compile_source`, `compile_program` and `lower`; a program that merely names a variable `scope` still compiles.
* `oxiscript-cli`: explain examples for the new codes; `tests/async_a2.rs` runs `oxi check --fix` and `oxi build` on async programs.

## 4. The gate examples of the spec (section 13)

* **Example 2** (`tryScope`, one child cancelled when the other fails) passes `oxi check` unchanged apart from its host imports.
* **Example 1** (two awaited host calls with `?`) passes with the `net.recv_async` / `net.connect_async` / `fs.write_file_async` members supplied by in-file stand-in classes (the `_async` members of the host interfaces are IDL `async fn` sugar, A4); `main` is renamed `entry` in the test because `main`'s parameters must be host capabilities.
* **Example 3** (isolates and channels) parses and formats; the checker stops at `isolate` (`OXS-E0900`) and at the `std/isolate` / `host:iso` modules, which belong to 8.4 proper.

## 5. What A3 needs from A2

* Per function: `Checked::fns[def].is_async` and `ret = Pending<R>`; `Checked::async_result(ty)` gives `R`. The AST says where the suspension points are: `ExprKind::Await`, `StmtKind::Select`, `StmtKind::Defer`, `ArrowFn::is_async`; `Res::Builtin(Builtin::Scope | TryScope | ScopeSpawn | TryScopeSpawn | TaskCancel)` marks the structured-concurrency calls (the `CallInfo` of a `scope` call has no type arguments: read `R` from the call's type, `Pending<R>`).
* The async function value type is `Fn(P, Pending<R>)` (no separate marker): a closure value is async iff it came from an `async` arrow (`ArrowFn::is_async`) or an `async` declaration; A3 must not infer asyncness from the type alone for a function parameter (it only needs it for calls: every call of such a value yields a `Pending`).
* `Checked::declares_async()` / `oxiscript_syntax::uses_async` are the guards to delete when A3 lands.
* The affine analysis guarantees at most one consumer per `Pending` / `Task`, so frames need no reference counting for the handle itself; a `Task` live on a `?` exit is exactly the "cancel children at scope exit" case of AS-28.

## 6. Open questions and limits

1. **Gate examples 1 and 3 do not pass the plain `oxi check` as written** (stand-ins for the A4 host members; isolates and channels are 8.4 proper). Owner: is the stand-in form acceptable for the A2 gate, or should the A2 gate wait for A4?
2. **A `Task` left over on a normal exit is `OXS-E0802`** (an error), and on a `?` exit silent. The spec's A-13 says "reported" (a warning under `safety`); the proposal table has no code for it. Owner: keep the error, or a warning code?
3. **`W0800` fires on every leaf** until awaitable host operations exist (A4): a stand-in or a real async function that only calls sync code warns. Intended by AS-2.
4. `scope` / `tryScope` are shadowable names (like `range`), not reserved words: a program that declares its own `scope` is not broken, but then the language-level name is shadowed there.
5. Tracking is per local variable: `Pending` / `Task` values inside `Result`, unions or `T | null` are not tracked (they can still not be stored in fields, arrays or globals, `OXS-E0804`); generic arrays `T[]` instantiated with a `Task` are not caught.
6. The async function *type* has no marker of its own (`async (P) => R` equals `(P) => Pending<R>`); diagnostics print the latter.
7. **`OXS-W0800` applicability.** The spec table (section 12) says machine-applicable for the removing fix; implemented as `maybe-incorrect` (the edit is still attached), because an agent running `oxi check --fix` would break every caller that awaits the leaf. Owner: keep, or attach the fix only when nothing awaits, spawns or implements an interface through the function?
