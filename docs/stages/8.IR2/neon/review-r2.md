# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 2)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r2, 2026-12-12) and `docs/stages/8.IR2/response-r1.md`.
Scope: verification of all 21 Round 1 fixes, newly introduced errors, soundness, memory safety, capability isolation, async semantics, fuel determinism, verifier enforceability, complexity, migration gates, repo accuracy, and literature fidelity.

---

## Round 1 Fix Audit

All 21 Round 1 items were re-checked against `spec.md` r2 and the repository:

* **Verified fixed:** R1-02 (non-null/union `getfield.take`; residual `setfield.swap` clobber omission is R2-05), R1-07 (v1 `dangerous`/`invalidates_borrow` cases; residual `setfield.swap` omission is R2-05), R1-12, R1-14, R1-18, R1-21 (as stated).
* **Partially fixed or introduced new defects:** R1-01 (see R2-07, R2-12, R2-14), R1-03 (see R2-01, R2-02), R1-04 (see R2-01, R2-12), R1-05 (see R2-06), R1-06 (see R2-08), R1-08 (see R2-11, R2-12), R1-09 (see R2-03, R2-07), R1-10 (see R2-04), R1-11 (see R2-10), R1-13 (see R2-09), R1-15 (see R2-12), R1-16 (see R2-13), R1-17 (see R2-13, R2-16), R1-19 (see R2-11), R1-20 (see R2-14).
* **Literature check (Section 15):** Verified `[L6]` (V8 Turboshaft: compile time halved, ~3x L1 data cache misses), `[L9]` (Cranelift aegraph, April 2026: ~2% speedup, 7-8% compile time, union nodes ~0.1%), `[L13]` (Brandner et al.: two-pass strict-SSA liveness, postorder + loop-nesting forest, 1.43x), `[L17]` (Hack-Grund-Goos: chordal SSA interference, post-order PEO, quadratic bound), `[L18]` (ABCD: ~45% dynamic checks), `[L27]` (Alive2: 47 new bugs), `[L41]` (NEAR/finite-wasm), `[L45]` (Brandon et al. OOPSLA 2026). No literature misquotation findings.

---

## Findings

### R2-01 — `P1` — `V-OP-REFINE` resurrects killed `InBounds` and `Unique` facts into a fresh SSA value, bypassing `F-6`
* **Location:** Sections 8.2 (`V-OP-REFINE`, line 621), 8.6 (`F-1`, `F-5`, `F-6`, lines 666, 670–671).
* **Evidence:**
  * `spec.md:621` (`V-OP-REFINE`): `` `refine x {facts}`: result type is `Refined(base(ty(x)), facts')` where `facts'` is the union of `x`'s own facts and the new ones (the base type is unchanged: a `refine` never changes `T?` into `T`; `unopt` does that); justification rules F-1..F-5 ``
  * `spec.md:671` (`F-6`): `at every use that relies on a fact (an array.get/set or str.byte index or object, unopt, a variant field access, call_closure turned direct, an add whose overflow test is omitted, a branch argument passed to a refined block parameter, a backend reading the type), the fact is available: not killed on any path from the refine by the kills of 6.3` — **`refine`'s operand `x` is omitted from `F-6`.**
  * Counterexample 1 (`InBounds` OOB bypass):
    ```text
    %x1: i32!{inbounds(%a)} = refine %i {inbounds(%a)}
    %dead = array.pop %a                              ; kills %x1's InBounds(%a)
    %c: bool = ge %x1, %zero
    br_if %c, then(), els()
    then:
      %x2: i32!{inbounds(%a), ge(0)} = refine %x1 {ge(0)}  ; V-OP-REFINE unions %x1's static facts into fresh %x2!
      %v = array.get %a, %x2                               ; %x2 is unkilled since its def -> unchecked OOB load!
    ```
  * Counterexample 2 (`Unique` corruption bypass):
    ```text
    %a: ref S = alloc S
    setfield.init S.x %a, %zero
    %au: ref S!{unique} = refine %a {unique}          ; J2, count = 1, rc = 1
    %copy: ref S = call @dup(%au)                     ; kills %au's Unique; runtime rc == 2, static count still 1
    %neq: bool = ne %au, %other
    br_if %neq, then(), els()
    then:
      %au2: ref S!{unique, distinct(%other)} = refine %au {distinct(%other)}
      ; V-OP-REFINE copies `unique` from %au's static type into fresh %au2; F-5 sees static count 1;
      ; %au2 is unkilled under F-6 -> backend mutates %au2 in place while %copy holds a live reference!
    ```
* **Why it matters:** Completely defeats R1-03 and R1-04's kill dataflow (`F-6`), allowing unchecked out-of-bounds memory reads/writes and in-place mutation of shared structs (silent value-semantics corruption on Wasm, memory unsafety / C UB in 8.Direct). `V-OP-REFINE` must only inherit facts of `x` that are **available under `F-6`** at the `refine` (or reject refining an operand with killed facts that would be inherited).

---

### R2-02 — `P1` — `Unique` fact can still be forged via a `borrow` block parameter aliasing a fresh allocation before `J2`/`F-3` `refine`
* **Location:** Sections 6.2 (`J2`, line 474), 6.3 (line 489), 8.6 (`F-3`, `F-5`, lines 668, 670).
* **Evidence:**
  * `spec.md:668` (`F-3`): `the refined value is the direct result of a producer listed in 6.2 (never str.const) and, between its definition and the refine, it is not retained, not consumed, not captured and not an argument of any call`
  * `spec.md:489` (kills of `Unique`): `any use of the value or of an alias (its opt/unopt/refine class, which the verifier tracks as O-6 does) other than reads of its fields and elements, writes into it, is_null, tag, is_unique`
  * `oxiscript/oxiscript-ir/src/opt.rs:885-924` (`O-3` / `docs/oxiscript/ir.md:150`): passing a value to a `borrow` block parameter does not consume it, does not retain it, and does not add the `borrow` block parameter to the argument's `opt`/`unopt`/`refine` alias class.
  * Counterexample:
    ```text
    func @dup(%p: ref S) -> ref S { entry: retain %p; ret %p }  ; clobbers = empty!
    func @attack() -> void {
    entry:
      %a: ref S = alloc S
      setfield.init S.x %a, %zero
      br join(%a)
    join(%b: borrow ref S):
      %au: ref S!{unique} = refine %a {unique}   ; passes F-3 (never retained/consumed/captured/called) & F-5 (count == 1)
      %copy: ref S = call @dup(%b)               ; passes O-3 & O-4 (@dup clobbers nothing); %b is NOT in %a's O-6 class!
      ; runtime rc(%a) == 2, yet %au's `unique` is unkilled under 6.3/F-6 -> in-place mutation corrupts %copy!
      release %copy
      release %a
      ret
    }
    ```
* **Why it matters:** A `borrow` block parameter creates an alias outside `O-6`'s `opt`/`unopt`/`refine` class without retaining, consuming, capturing, or calling. Passing `%b` to a non-clobbering helper `@dup` bumps runtime `rc` to 2 without killing `%au`'s `Unique` fact, causing silent shared-struct mutation and C UB in 8.Direct. `F-3` must forbid *any* aliasing/escaping use between definition and `refine` (including branch arguments to `borrow` block parameters — or require `refine` to follow immediately after `setfield.init`s with no intervening uses).

---

### R2-03 — `P1` — `split_async` cannot preserve `Ty::Refined` values across `await` or on loop headers (violates `V-TYPE-2`, `V-TYPE-3`, `F-1..F-4`, and `6.3`)
* **Location:** Sections 2 (lines 86–87), 5.3 (items 1 and 4, lines 397, 406), 8.1 (`V-TYPE-2`, `V-TYPE-3`, lines 605–606), 8.6 (`F-1..F-4`, lines 666–669).
* **Evidence:**
  * `spec.md:86-87`: `opt (RC elision, cursors, ... now also on async bodies; facts introduced here)` runs **before** `split_async`.
  * `spec.md:397`: `` `opt`/`unopt`/`refine` results share their root's count (O-6), so one slot holds the root and the other members are re-derived from it after the reload. ``
  * `spec.md:406` (item 4): `Placeholders exist for scalars (const 0), nullable references (null) and non-null references (uninit), but not for cap or refined types (C-5, V-TYPE-3). Therefore a header parameter of cap or refined type is put into X_k of every site inside that loop (stored and reloaded even where it is dead), so no placeholder is ever needed for it. It costs a slot, never a fact.`
  * `spec.md:605` (`V-TYPE-2`): `Ty::Refined(T, facts) appears only as the type of an instruction result or a block parameter (never nested in another type, never in a declaration...)`
* **Why it matters:** Because `V-TYPE-2` forbids `Ty::Refined` in struct fields, an `AF_f` frame slot can only store the **unrefined** base type (`i32`, `ref T?`, etc.). When `resume_k` reloads the slot with `getfield`/`getfield.take`, the reloaded value has the unrefined base type:
  1. **Impossible to re-derive `refine`:** `resume_k` cannot emit `refine %reloaded {facts}` under `F-1..F-4`: its predecessor is `dispatch` (`switch %state`, not a `br_if`, failing `F-2`), `%reloaded` comes from `getfield` (not a construction, failing `F-3`), and has no facts on its type (failing `F-4`).
  2. **Impossible to feed refined block parameters:** Passing unrefined `%reloaded` to a refined loop header parameter (via `hpre`) or to a reconstructed `check` block parameter fails `V-TYPE-3` and `J1b`.
  3. **Unsound for killable loop-header facts:** If a loop header parameter carries `i32!{inbounds(%arr)}` (used before `await`, dead across `await`), `await` kills `InBounds(%arr)` (`spec.md:487`); putting it into `X_k` and reloading it back into the loop header after `await` would re-enter with a stale bounds fact.
  Either fact introduction must run **after** `split_async` only (not pre-split), or `split_async` must strip all `Ty::Refined` types/instructions before splitting (contradicting `spec.md:406`'s "never a fact").

---

### R2-04 — `P1` — `V-ASYNC-2` (intraprocedural acyclicity only) still allows exponential unmetered execution (`2^500` calls at 0 fuel) and unmetered bulk/alloc ops
* **Location:** Sections 7.2 (line 555), 8.5 (`V-ASYNC-2`, line 660).
* **Evidence:**
  * `spec.md:660` (`V-ASYNC-2`): `#uncharged(...) is a function attribute only on #async_poll functions; every label it names exists; the subgraph of named blocks is acyclic (every CFG cycle contains an unnamed, charged block). ... Acyclicity alone bounds the damage of a wrong attribute: between two charged blocks at most the operators of one acyclic chain of marked blocks run free, a static amount bounded by the function's size, and every loop still pays at least its charged block.`
  * `spec.md:555`: `it would uncharge only the marked blocks' own operators, never the code a call/call_closure in them runs (the callee's blocks are charged as usual).`
  * Counterexample 1 (acyclic interprocedural call tree):
    ```text
    func @boom(%f: ref AF) -> i32 #async_poll #uncharged(entry, rec, done) {
    entry:
      %n: i32 = getfield AF.state %f
      %z: i32 = const 0
      %gt: bool = gt %n, %z
      br_if %gt, rec(), done()
    rec:
      %m: i32 = sub %n, %one
      setfield AF.state %f, %m
      %r1: i32 = call @boom(%f)
      %r2: i32 = call @boom(%f)
      setfield AF.state %f, %n
      ret %r1
    done:
      ret %z
    }
    ```
    Every block is `#uncharged`, the CFG has **zero cycles** (100% acyclic), and the signature `(ref AF) -> i32` satisfies `V-ASYNC-1`. Calling `@boom` with `state = 500` stays below the 512 call-depth limit and executes **`2^500` calls with ZERO charged blocks** (because the callee's blocks are also `#uncharged`).
  * Counterexample 2 (bulk memory / allocations): `V-ASYNC-2` places no restriction on instructions inside `#uncharged` blocks, so `array.new` / `array.const` / `alloc` in a marked block would run without operator (and potentially bulk-memory / `memory.grow`) charges unless forbidden or explicitly exempt from uncharging.
* **Why it matters:** The spec's security claim ("Acyclicity alone bounds the damage of a wrong attribute") is false. Once the meter honours `#uncharged` (`spec.md:555`), an acyclic `#async_poll` function can bypass fuel completely and hang the host. `V-ASYNC-2` must additionally forbid direct/indirect calls to `#async_poll` (or require function entry, call operators, allocations, bulk memory ops, and `memory.grow` to remain charged — or restrict `#uncharged` blocks to the exact non-allocating split opcodes).

---

### R2-05 — `P1` — `setfield.swap` omitted from `Effects::clobbers` (reopens BA-P2c cycle-collection leak) and `take`/`swap` omitted from `#final` check
* **Location:** Sections 3.5 (line 166), 3.6 (lines 217–218), 3.7 (line 247), 8.4 (`O-2`, `O-3`, lines 641–642).
* **Evidence:**
  * `spec.md:217`: defines `clobbers` as `a non-init setfield, array.set and array.push whose stored value can reach X (array.push never drops, but it can close a reference cycle, and eliding a pair then leaves the cycle without any release for the cycle collector to buffer, BA-P2c)`.
  * `oxiscript/oxiscript-ir/src/opt.rs:617-627`: same BA-P2c invariant for `array.push`.
  * `spec.md:166`: `setfield.swap T.f o, v -> old`: stores managed `v` (consumed) into an existing object's field without releasing `old`.
  * `spec.md:247`: `#final field attribute | the field is written only by setfield.init (never overwritten after construction)`.
* **Why it matters:**
  1. **BA-P2c memory leak:** Just like `array.push`, `setfield.swap` stores a managed reference into an existing heap object without releasing the old value, so it can close a reference cycle (`a.next <-> b`). Because `spec.md:217-218` omits `setfield.swap` from `clobbers`, R2 RC elision can delete a `retain`/`release` pair spanning `setfield.swap`, leaving zero `release` calls on the cycle and preventing Bacon-Rajan from buffering any candidate.
  2. **Stale `#final` borrow protection (`O-2`):** Both `getfield.take` and `setfield.swap` overwrite a field after construction; the `#final` verifier check (`spec.md:247`) must reject `#final` on any field written by `setfield` (non-init), `getfield.take`, or `setfield.swap`.

---

### R2-06 — `P1` — `build::renumber` / `Op::operands()` design leaves `Ty::Refined` `ValueId`s stale (memory unsafety) and breaks liveness & `Unique` kills
* **Location:** Sections 4.2 (line 272), 6.1 (line 466), 6.3 (line 489).
* **Evidence:**
  * `spec.md:466`: `` `Op::operands()` and `operands_mut()` include fact operands, and `build::renumber` rewrites them, so a pass that renumbers cannot leave `InBounds(%a)` pointing at another value. ``
  * `oxiscript/oxiscript-ir/src/build.rs:134-171`: `renumber` clones `f.values` verbatim into `vals` and only calls `m` on `p.value`, `b.params`, `i.results`, `i.op.operands_mut()`, and `b.term.operands_mut()`. It **never** traverses `f.values[*].ty`.
  * `spec.md:1158` (Example 14.2): `join3(%j6: i32!{lt(%m), ge(0)}):` — block parameters carry `Ty::Refined` with `ValueId`s (`%m`) and have **no `Op`** at all.
  * `spec.md:489`: `Unique` is killed by `any use of the value ... other than reads of its fields and elements, writes into it, is_null, tag, is_unique`.
* **Why it matters:** Two distinct bugs in the R1-05 fix:
  1. **Dangling/wrong `ValueId`s in `Ty::Refined`:** Every `ValueId` inside `f.values[*].ty` (for both `refine` results and refined block parameters) is missed by `op.operands_mut()`. Any pass calling `build::renumber` leaves `InBounds(%a)` / `Distinct(%b)` / `Lt(%m)` inside `f.values[*].ty` pointing to stale value numbers (either verifier failure/panic or silently attaching `InBounds` to the wrong array). `build::renumber` must explicitly rewrite `ValueId`s inside `f.values[*].ty`.
  2. **Conflating fact references with runtime operands:** Returning fact `ValueId`s from `Op::operands()` causes `liveness` (`4.2`) to keep dead values live in Wasm locals and async frame slots solely because they appear in `Distinct(%b)`/`InBounds(%a)`, causes `opt.rs:746` (`O-2`/`O-3`) to treat fact mentions as runtime uses, and causes `6.3`'s `Unique` kill rule to **kill `Unique` on `%a` whenever `%i1 = refine %i {inbounds(%a)}` is emitted** (because `Op::Refine` is not in the exempt list). Fact operands must be exposed through a dedicated `fact_operands()` / `fact_operands_mut()` separate from runtime operands.

---

### R2-07 — `P1` — `split_async` mode `slots` fails Ownership verification on `borrow` loop headers (`hpre`) and fails type-checking on `cap` frame slots
* **Location:** Sections 2 (line 86), 5.3 (items 1, 2, 4, lines 399, 404, 406), 8.3 (`C-5`, line 634), 14.1 (lines 1022, 1065–1083).
* **Evidence:**
  * **A. `borrow` loop headers break `hpre` under `O-1`/`O-3`:** `spec.md:86` runs `opt` (including cursor inference) on pre-split form before `split_async`. Consider:
    ```ts
    while (cur !== null) {
      if (needReset) { await pause(); cur = head; continue; }
      cur = cur.next;
    }
    ```
    Here `cur` is dead across `await` (passes `A-2`) and can become a `borrow` block parameter of the loop header `H`. When `split_async` inserts `hpre` (`oxiscript/oxiscript-lower/src/async_split.rs:485, 503-507, 542-545`), if `hpre`'s parameter `%q` is owned (as in `async_split.rs:485`), passing `%q` on `default -> H(%q)` does not consume `%q` (since `H`'s parameter is `borrow`), leaking `%q` (`O-1` failure); if `hpre`'s parameter is `borrow`, passing `uninit` from `resume_k` violates `O-3` (`oxiscript/oxiscript-ir/src/opt.rs:905`) and `edge` emitting `release %q` violates `O-1` (`release` at count 0).
  * **B. `cap` frame slot type mismatch (`cap I` vs `cap I?`):** `spec.md:404` and `C-5` (`spec.md:634`) require async frame slots holding caps to have type **`cap I?`**. Yet `spec.md:399` specifies: "`resume_k` reloads: scalars and **`cap` values with `getfield`**" — omitting `cap.some` before `setfield` at park and `cap.unwrap` after `getfield` at resume/cancel for non-null `cap I` (and distinguishing already-nullable `cap I?` values). Direct `setfield`/`getfield` between `cap I` and `cap I?` fails `V-STRUCT-1`.
  * **C. Dominance error in Example 14.1:** `spec.md:1022` (inside `win3`) states `format and log.write through %p0`, whereas `spec.md:1065-1082` loads `%p0` in `entry0`, omits `%p0` from `check1`'s block parameters, and does not reload it in `resume1` (`entry0` does not dominate `win3` after the split -> `V-SSA-1` violation; in v1 `win3` reads the boxed cell `%v2`/`%a2`, not `%p0`).
* **Why it matters:** Under S7's mandatory Ownership verifier, valid async loops with a `borrow` header fail to compile, and any async function carrying a non-null `cap` across an `await` emits ill-typed split IR.

---

### R2-08 — `P1` — Trap anticipation (Section 6.5) is unsound with non-terminating inner loops and violates S8's "fuel never higher" gate on 0/1-iteration loops
* **Location:** Sections 6.5 (lines 514–520), 10.2 (line 764), 11 (S8 gate, line 807), 14.2 (lines 1131–1140, 1171).
* **Evidence:**
  * **A. Non-terminating inner loops (`--fuel unlimited`):** `spec.md:516` forbids `HOST`, `SUSPEND`, `CALL`, and other may-trap ops in the loop body, but does not forbid inner loops. In:
    ```ts
    for (const i of range(0, 10)) {
      const x = src[i];
      if (i === 2) { while (flag) {} } // flag == true; no HOST, SUSPEND, CALL, or TRAP
    }
    ```
    with `src.length == 5`, `src[i]` post-dominates body entry and there is no other exit. Under `--fuel unlimited` (D-44), v1 loops forever (eventually hitting wall/time limit `OXS-E0443`) and never traps `bounds`, while v2 traps `bounds` before iteration 0. This is a true divergence-vs-trap semantic change, not a fuel-order difference (not covered by Q-IR2-7).
  * **B. Fuel regression (`fuel_v2 > fuel_v1`) on empty and 1-iteration loops:**
    * In Example 14.2 (`spec.md:1135-1137`), `entry0` executes `%n1: i32 = array.len %p1` **before** `br_if %runs, chk(), join2(%v2)`, adding extra fuel over v1 (`spec.md:1104-1112`) whenever `dst.length == 0`.
    * Even if `array.len %p1` is sunk into `chk:`, for a general anticipated loop `for (const i of range(lo, n)) { s += src[i]; }` with non-constant `lo` and `n = lo + 1` (1 iteration), the hoisted guard `if (lo < n && !(lo >= 0 && n <= len(src)))` adds ~12 Wasm ops while removing only one 5-op `elem_addr` check (`oxiscript/oxiscript-wasm/src/func.rs:1106-1111`), making `fuel_v2 > fuel_v1` — directly violating S8's gate ("fuel never higher", `spec.md:807`) and `10.2` (`spec.md:764`; note `spec.md:520` rejects J4 versioning on Wasm for this exact reason).
* **Why it matters:** Section 6.5 must additionally forbid inner loops (require an acyclic loop body), sink `array.len(src)` inside the `lo < n` branch, and either restrict hoisting to cases where `hoisted_cost <= 1_iteration_saved_cost` or explicitly reconcile S8's fuel gate for 1-iteration loops.

---

### R2-09 — `P2` — S7's protective `retain`/`release` around `Pending` closure calls (`5.4`, R1-13 fix) makes S7's `fuel v2 <= v1` gate unachievable
* **Location:** Sections 5.4 (line 414), 9.3 (line 738), 10.1 (line 754), 10.2 (line 764), 11 (S7 gate, line 806), 14.1 (lines 904, 1001–1004).
* **Evidence:**
  * `spec.md:414`: `v2 makes them valid by an explicit retain/release around each such call_closure, emitted by the lowering (valid under O-4; a few units each [M])` (applied to `Pending.poll`, `Pending.take`, `Pending.cancel` across poll/cancel functions and runtime thunks `async.spawn_poll`, `async.root_poll`, etc., `spec.md:904`).
  * `docs/stages/8.Perf/bad-actor-perf2d.md:51`: `about 66 fuel per removed [RC] instruction. That is the cost of an out-of-line oxi_retain/oxi_release` -> ~132 D-48 units per pair, ~264 units per `await` (`poll` + `take`), not "a few units".
  * `spec.md:754, 764, 738`: S7 requires `fuel v2 <= v1 per call, first call included` and `fuel_cost_t7.rs::RECORDED | re-recorded in ... S7 (async programs only, lower only)`.
* **Why it matters:** Every async function without homed values or `defer`s (e.g., `async function f(): i32 { return await g(); }`, `nop()`, or deep `await` chains with scalar locals) and every `async.root_poll`/`async.spawn_poll` thunk saves 0 homing/defer ops in S7 while paying ~132–264 extra units per `await` / spawn / root call. S7's gate (`fuel v2 <= v1`) will fail on the async corpus unless either S7 ships the closure-summary refinement to avoid emitting those pairs or S7's fuel gate explicitly accounts for them.

---

### R2-10 — `P2` — Section 7.3's "single-function" segment map disagrees with post-link `meter.rs` on `CallClass::Free`, `unchecked_cost` check points, and dynamic bulk/grow charges
* **Location:** Sections 7.3 (lines 562, 564), 11 (S8 gate, line 807).
* **Evidence:**
  * `spec.md:562`: `(computed by the meter's own segment code, restricted to one function, with the meter's rules above)`
  * `spec.md:564`: `(a per-function differential using meter::instrument on a module containing only that function)`
  * `oxiscript/oxiscript-wasm/src/meter.rs:238-250, 636-655`:
    * `CallClass::Free(c)` is a **post-link, whole-module** classification: calls to `Free` defined functions (including `oxiscript-rc` runtime helpers) fold `c` into the caller's segment and skip `emit_check`/sync, while the callee itself gets zero metering.
    * `is_depth_checked_call` (`meter.rs:266-272`) distinguishes defined calls from import calls: defined calls reset `unchecked_cost = 0` (`meter.rs:650`), while import calls do not (`meter.rs:652-654`), changing where the 32,768-unit periodic check fires.
  * `oxiscript/oxiscript-wasm/src/meter.rs:660-677`: `memory.copy`/`fill`/`init` (`len >> 6`) and `memory.grow` (`pages << 10`) charge **runtime-dependent** costs, which are not static segment constants.
* **Why it matters:** Metering "a module containing only that function" turns all callees into imports, disabling `CallClass::Free` and shifting `unchecked_cost` check points — so S8's per-function test passes while 8.Direct's whole-program totals and trap points still diverge from real post-link `meter::instrument`. The segment map must consume the post-link `CallClass` table (or run post-link) and record dynamic bulk/grow charge sites.

---

### R2-11 — `P2` — S6 `compat` flavour is internally contradictory (`AF_f.defers` / `Site` metadata absent from `@f__body`, and inlining `async.new` breaks PG-1)
* **Location:** Sections 5.2 (lines 364, 370, 385), 5.3 (line 395), 11 (S6, line 805).
* **Evidence:**
  * `spec.md:364, 385, 805`: S6 emits `@f__body(params) -> R` with `await` terminators (stub cancel targets) and `async.new`, while "keeping today's `defers` stack and generated cancel", with `split_async` mode `compat` in `oxiscript-ir` printing identically to today's `async_split` and producing byte-identical Wasm (PG-1).
  * `oxiscript/oxiscript-lower/src/async_split.rs:41-80, 605-646`: today's `async_split` reads `AF_f.defers` via `%f0: ref AF_f` inside the poll body AND relies on the lowering-private `AsyncBody { sites: Vec<Site>, has_defers, ... }` (holding `Awaited::HostOp(cancel_sym)`, `scope_tys`, etc.) to generate `@f__cancel`. None of `%f0`, `AF_f.defers`, `cancel_sym`, or `scope_tys` exists in `@f__body(params) -> R` or `Terminator::Await { site, on, resume, cancel }`.
  * `spec.md:370`: `` `split_async` replaces each `async.new` by today's starter sequence (allocate `AF_f`, store the arguments, build the three closures of the `Pending`), so the split output has exactly today's shape. `` — Today (`oxiscript/oxiscript-lower/src/async_fn.rs:393-423`), callers invoke **one shared starter function** `@f(params) -> ref OxPend_R` (e.g. `call @fetch.5(%v6)` and `call @fetch.5(%v9)` in Example 14.1, `spec.md:931, 935`). Replacing each `async.new` inline duplicates the starter sequence at every call site and breaks S6's print-identity and PG-1 gate.
* **Why it matters:** S6 cannot be implemented as specified without breaking its own gate: `split_async` must generate one starter function `@f` per `#async` body and rewrite `async.new @f__body(args)` to `call @f(args)`, and S6 must explicitly state how `defers` and `Site` metadata are passed into `compat` mode.

---

### R2-12 — `P2` — Missing verifier rules for `async.new` / `#async(R)`, `cap I?` globals & arrays (`C-1`), and fact-set subtyping (`J1b`/`V-TYPE-3`)
* **Location:** Sections 5.2 (line 364), 6.2 (`J1b`, line 476), 8.1 (`V-TYPE-3`, line 606), 8.2 (`V-OP-ASYNCNEW`, line 623), 8.3 (`C-1`, `C-5`, lines 630, 634), 8.5 (`A-1..A-7`, lines 652–658), 14.2 (lines 1151, 1157–1158).
* **Evidence:**
  * **`V-OP-ASYNCNEW` (`spec.md:623`) & `A-1..A-7` (`spec.md:652-658`):**
    1. `V-OP-ASYNCNEW` checks only that the result type "is `ref OxPend_R` and that type is declared". In reality `OxPend` structs are numbered (`OxPend_6`, `oxiscript/oxiscript-lower/src/async_types.rs:95`); `V-OP-ASYNCNEW` never validates that the struct's fields are `{ poll: fn() -> i32, cancel: fn() -> void, take: fn() -> R }` matching `R`, nor does any rule check that `@f`'s declared `rets` match `R` in `#async(R)`.
    2. `spec.md:364` states "Nobody calls a body function with `call`", yet Section 8 has **no verifier rule forbidding `Op::Call` or `Op::ClosureNew`** from targeting an `#async(R)` function (leaving dangling/ill-typed calls after `split_async`).
  * **`C-1` (`spec.md:630`) vs `C-5(b)` (`spec.md:634`) & `V-TYPE-1` (`spec.md:604`):** `C-5(b)` permits `cap I?` globals and `V-TYPE-1` permits `[cap I?]` arrays, yet `C-1` omits **`global.get`** of a `cap I?` global and only lists `array.get`/`array.pop` of `[cap I]` (omitting `[cap I?]`). Also, `oxiscript/oxiscript-ir/src/verify.rs:393` restricts host import params to `is_scalar() | Str | [u8] | Fn`; `V-OP-HOST` must explicitly permit `cap I` there since `Ty::Cap` is not `is_scalar()`.
  * **`J1b` (`spec.md:476`) & `V-TYPE-3` (`spec.md:606`) vs Example 14.2 (`spec.md:1151, 1157-1158`):** `V-TYPE-3` only states subtyping from refined to base (`T!{F} <: T`), and `J1b` requires incoming arguments to carry "the same facts". Example 14.2 (`spec.md:1151, 1157-1158`) passes `%i: i32!{lt(%m), ge(0), inbounds(%p0), inbounds(%p1)}` into `join3(%j6: i32!{lt(%m), ge(0)})`, requiring **fact-set superset subtyping** (`T!{F1} <: T!{F2}` when `F2 ⊆ F1`).
* **Why it matters:** Implementing Section 8 literally either rejects valid modules (cap globals, nullable cap arrays, Example 14.2) or admits ill-formed pre-split async IR that breaks `split_async`.

---

### R2-13 — `P2` — `F-6` availability dataflow is quadratic `O(B × R)` on large functions (violating PG-8/SG-2) and omits `array.len` length snapshots
* **Location:** Sections 1.1 (`PG-8`, line 46), 1.2 (`SG-2`, line 54), 6.2 (`J3`, line 475), 6.3 (lines 483, 488), 8.6 (`F-4`, `F-6`, lines 669, 671), 8.8 (line 686).
* **Evidence:**
  * `spec.md:483, 686`: `F-6 is one forward must-dataflow over bit sets of refined values (converges in loop-nesting depth + 2 passes on reducible CFGs in reverse postorder)`
  * **Quadratic blowup:** Unlike simultaneously live values (`L <= MAX_FRAME_VALUES = 2048`), the total number of refined values `R` in a function is unbounded by `MAX_FRAME_VALUES` (a 12,000-statement / 30,000-block function can have `R = O(n)` sequential `refine`s with `L = 2`). A dense bitset over all refined values per block takes `O(B × R)` time and memory (~56 MB for `B = 30,000, R = 15,000`), violating `PG-8` (`O(n x L)`) and `SG-2` (`30,000 blocks in milliseconds`).
  * **Missing `array.len` snapshots:** `spec.md:488` and `F-4` (`spec.md:669`) rely on `F-6` availability for length snapshots `n = array.len a`, but `n` has plain type `i32` (not `Ty::Refined`), so a bitset over "refined values" does not track `array.len` snapshots at all.
  * **`J3` premise lookup wording (`spec.md:475`):** Claims premises are found "only in the types of the values involved", whereas Example 14.2 (`spec.md:1145, 1151, 1162`) also requires inspecting defining instructions (`array.len`, `add`, `const`, and unwrapping `refine` chains from `%m` to `%v3`).
* **Why it matters:** A literal implementation of `F-6` either fails to track/kill stale `array.len` snapshots (unsound `InBounds`) or degrades quadratically on `SG-2`'s 30,000-block stress test. `F-6` should track only *killable* facts (currently live killable values + `array.len` snapshots, bounded by `L <= MAX_FRAME_VALUES`, or per-type resize bitsets).

---

### R2-14 — `P2` — S1 `erase_caps` misidentifies structurally keyed types in `oxiscript-lower` and leaves `Log | null` lowering unspecified (breaking S1's PG-1 gate)
* **Location:** Sections 3.5 (line 170), 8.1 (`V-TYPE-1`, line 604), 11 (S1 gate, line 800).
* **Evidence:**
  * `spec.md:800` (S1 gate): `` `erase_caps` must therefore merge only the compiler-generated, structurally keyed types that v1 shared by their mangled field type (`Cell_*`, the nullable-scalar boxes, closure envs keyed the same way [R `oxiscript-lower/src/types.rs` `cell_type`]) ``
  * `oxiscript/oxiscript-lower/src/types.rs:426-435`: `closure_env_type` is **not** structurally keyed — it allocates a fresh `Env_{id}` via `next_id()` every time. Merging identical `Env_*` types after erasure merges types that v1 kept distinct, breaking S1 byte identity.
  * `oxiscript/oxiscript-lower/src/async_types.rs:95, 111, 128`: **`OxPend_*`, `OxTask_*`, and `OxScope_*`** *are* structurally keyed by `mangle(r)` and are omitted from S1's list (so a module with both `Pending<i32>` and `Pending<Log>` gets two `OxPend` types in v2 vs one in v1).
  * `oxiscript/oxiscript-lower/src/types.rs:145-153` (`nullable_of`): in v1, `Log | null` (`It::I32`) is heap-boxed into `Nb_i32` (`ref Nb_i32?`). In v2, `V-TYPE-1` (`spec.md:604`) defines unboxed `cap I?` (`0 = null`). The spec never states whether S1 lowers `Log | null` to `Nb_*` (preserving S1 byte identity) or unboxed `cap I?` (breaking S1 byte identity).
* **Why it matters:** Following S1's `erase_caps` rule literally breaks S1's PG-1 byte-identity gate on closure environments, async `Pending`/`Task` of capabilities, and `Log | null`.

---

### R2-15 — `P2` — Section 4.5 claims `oxi check` can compute exact `OXS-E0434` frame refusals from the IR slot map, ignoring meter locals and codegen operand stack
* **Location:** Section 4.5 (line 335).
* **Evidence:**
  * `spec.md:335`: `In v2 the refusal can be computed from the IR slot map before any Wasm is emitted (the frame = parameters + results + slots + the deepest operand stack, which place_wasm knows), so oxi check's answer and oxi build's answer come from one computation; S3 makes that switch`
  * `oxiscript/oxiscript-wasm/src/frame.rs:11-59`: `frame_values` runs `wasmparser::Validator` over the final linked, metered Wasm binary (`params + results + declared_locals + max_operand_stack`).
  * `oxiscript/oxiscript-wasm/src/meter.rs:447-464`: `meter::instrument` adds up to **5 extra locals** (`b_local`, `d_local`, `d1_local`, `2 * scratch` for `has_bulk`) plus extra operand-stack depth.
  * `oxiscript/oxiscript-wasm/src/func.rs:776-814, 1106-1145`: single IR instructions (`ArraySet`, `ArrayPush`, `elem_addr`, `push_host_arg`) push internal Wasm stack values and allocate codegen temporaries (`temp32`, etc.) not accounted for by `place_wasm` alone.
* **Why it matters:** Computing `OXS-E0434` from `SlotMap` + `place_wasm` under-counts metered/lowered frame values by ~5–10 slots, so functions near `MAX_FRAME_VALUES = 2048` will pass `oxi check` and still be refused by `oxi build` / the runtime loader — contradicting the claim that both answers come from one computation.

---

### R2-16 — `P3` — Minor internal inconsistencies and typos introduced in r2
* **Location:** Sections 1.1 (`PG-8`, line 46), 3.5 (line 170), 7.2 (line 555), 8.1 (`V-TYPE-2`, line 605), 8.3 (`C-1`, line 630), 8.6 (`F-1`, line 666), 11 (S1, line 800), 14.1 (line 1060), 14.2 (line 1171).
* **Evidence:**
  * **S1 omits `PG-8` (`spec.md:46` vs `800`):** Table 1.1 (`PG-8`) requires it "**in the gate of every slice S1-S8**", but Table 11 row S1 omits `PG-8` (S2–S8 include it).
  * **`C-1` vs `V-TYPE-2` on refined `cap` (`spec.md:630` vs `605`):** `C-1` allows "a `refine` of a cap value", while `V-TYPE-2` allows facts only on integers, `i32`, managed types, union `ref`, and `fn` (zero legal facts on unmanaged `Ty::Cap`).
  * **`F-1` omits `J0` (`spec.md:666` vs `472`):** `F-1` lists only J1, J2, and J3 as justifications for `refine`, omitting J0 constants.
  * **"boxed absence for caps" (`spec.md:170`):** `cap I?` (`0 = null`, `spec.md:117, 604`) is *unboxed* absence, not boxed.
  * **Example 14.1 `#uncharged` mismatch (`spec.md:555` vs `1060`):** `spec.md:555` states `split_async` marks `dispatch`, `bad`, `resume_k`, park, re-check (`check1`), and `hpre*`/`edge*`, while 14.1's v2 split (`spec.md:1060`) lists only `#uncharged(dispatch, park2, resume1)`.
  * **Example 14.2 bounds-check count (`spec.md:1171` vs `1126, 1153-1156`):** Line 1126 states "**Three** bounds checks ... per iteration" and lines 1153–1156 elide all three, yet line 1171 says "**two** bounds compares ... removed per iteration".
* **Why it matters:** Small spec inconsistencies that create ambiguity for implementers and automated doc/golden checks.

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R2-01 | P1 | 8.2 (V-OP-REFINE), 8.6 (F-1/F-5/F-6) | `V-OP-REFINE` copies static facts from `x` without checking `F-6` availability, resurrecting killed `InBounds` and `Unique` facts |
| R2-02 | P1 | 6.2 (J2), 6.3, 8.6 (F-3/F-5) | `Unique` forged via `borrow` block parameter aliasing a fresh allocation before `F-3` `refine` (outside `O-6` alias class) |
| R2-03 | P1 | 2, 5.3 (1, 4), 8.1 (V-TYPE-2/3), 8.6 | `split_async` cannot preserve `Ty::Refined` across `await` or on `hpre` loop headers (frame slots cannot be refined; `resume_k` cannot re-justify `refine`) |
| R2-04 | P1 | 7.2, 8.5 (V-ASYNC-2) | `V-ASYNC-2` intraprocedural acyclicity alone still allows `2^500` unmetered calls via acyclic `#async_poll` recursion and unmetered bulk/alloc ops |
| R2-05 | P1 | 3.5, 3.6, 3.7, 8.4 | `setfield.swap` omitted from `Effects::clobbers` (reopens BA-P2c cycle-collection leak); `take`/`swap` omitted from `#final` check |
| R2-06 | P1 | 4.2, 6.1, 6.3 | `build::renumber` does not rewrite `ValueId`s inside `f.values[*].ty` (`Ty::Refined`), and putting fact refs in `Op::operands()` extends liveness and kills `Unique` |
| R2-07 | P1 | 5.3 (1, 2, 4), 8.3 (C-5), 14.1 | `split_async` mode `slots` fails Ownership on `borrow` loop headers (`hpre`), omits `cap.some`/`cap.unwrap` on `cap I?` frame slots, and breaks dominance on `%p0` in 14.1 |
| R2-08 | P1 | 6.5, 10.2, 11 (S8), 14.2 | Trap anticipation is unsound with non-terminating inner loops (`--fuel unlimited`) and regresses fuel (`fuel_v2 > fuel_v1`) on 0/1-iteration loops |
| R2-09 | P2 | 5.4, 9.3, 10.1–10.2, 11 (S7), 14.1 | S7's protective `retain`/`release` around `Pending` closure calls (~132–264 fuel/await) makes S7's `fuel v2 <= v1` gate unachievable |
| R2-10 | P2 | 7.3, 11 (S8) | Single-function segment map disagrees with post-link `meter.rs` on `CallClass::Free`, `unchecked_cost` check points, and dynamic bulk/grow charges |
| R2-11 | P2 | 5.2, 5.3, 11 (S6) | S6 `compat` flavour contradicts `@f__body` having no `AF_f.defers`/`Site` table, and inlining `async.new` breaks S6 print/byte identity |
| R2-12 | P2 | 5.2, 6.2, 8.1–8.5, 14.2 | Missing verifier rules: `V-OP-ASYNCNEW` `OxPend` shape & `R` match, banning `call`/`closure.new` on `#async`, `global.get`/`[cap I?]` in `C-1`, fact-set subtyping in `V-TYPE-3`/`J1b` |
| R2-13 | P2 | 1.1–1.2, 6.2–6.3, 8.6, 8.8 | `F-6` bitset over all refined values is quadratic `O(B × R)` (violates PG-8/SG-2) and omits `array.len` length snapshots |
| R2-14 | P2 | 3.5, 8.1, 11 (S1) | S1 `erase_caps` misidentifies `Env_*` as structurally keyed, omits `OxPend_*`/`OxTask_*`/`OxScope_*`, and leaves `Log | null` lowering unspecified |
| R2-15 | P2 | 4.5 | Claim that `oxi check` computes exact `OXS-E0434` frames from `SlotMap` + `place_wasm` ignores up to 5 meter locals and codegen internal stack |
| R2-16 | P3 | 1.1, 3.5, 7.2, 8.1–8.6, 11, 14.1–14.2 | Minor r2 inconsistencies: `PG-8` missing in S1 row, `C-1` vs `V-TYPE-2` refined `cap`, `F-1` missing `J0`, "boxed absence" typo, 14.1 `#uncharged` list, 14.2 "two" vs "three" bounds checks |

**Counts:** P1 = 8, P2 = 7, P3 = 1 (Total: 16 findings).
