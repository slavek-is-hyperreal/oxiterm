# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 3)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r3, 2026-12-13) and `docs/stages/8.IR2/response-r2.md`.
Scope: verification of all 16 Round 2 fixes, consistency audit of the features moved out of 8.IR2 (`Unique` fact, trap anticipation, fuel segment map, `compat` async mode, `#uncharged` verification), and new soundness, safety, verifier, async, slot-allocation, and migration defects introduced or exposed by r3.

---

## Round 2 Fix & Scope-Reduction Audit

All 16 Round 2 findings were re-checked against `spec.md` r3 and the repository:

* **Verified fixed:** R2-06 (`fact_operands()` / `fact_operands_mut()` + `build::renumber` over `f.values[*].ty`), R2-08 (trap anticipation deferred; Example 14.2 rewritten), R2-13 (per-loop resize summary + `array.len` snapshots + 4-step `J3` lookup), R2-15 (`frame::frame_values` stays authoritative for `OXS-E0434`), R2-16 (all six minor r2 inconsistencies).
* **Fixed with leftover text or new defects introduced:**
  * **R2-01:** `V-OP-REFINE` no longer copies `x`'s facts (soundness fixed), but `J3` lacks a carry-over rule for non-`ge(0)` facts (see **R3-08**).
  * **R2-02:** `Unique` deferred to 8.Perf, but `"unique"` remains in the Section 9.1 grammar (see **R3-09**).
  * **R2-03:** Facts restricted to split form, but `5.3` item 1 (`spec.md:396`) still instructs `split_async` to re-derive `refine` results after reload (see **R3-09**).
  * **R2-04:** `#uncharged` reverted to unverified metadata, but `8.8` (`spec.md:709`) still describes `V-ASYNC-2` as an acyclicity check (see **R3-09**).
  * **R2-05:** `setfield.swap` added to `clobbers` and `V-ATTR-3` added for `#final`, but `V-ATTR-3` + `verify.rs::check_init` still allow overwriting `#final` fields via repeated `setfield.init` (see **R3-01**).
  * **R2-07:** `A-8` and Example 14.1 `%h` fixed; `cap.some`/`cap.unwrap` added only for `s*` frame slots while missing `AF_f.res`, `OxTask_R.val`, `OxScope_E.err`, `let l: Log;`, S1–S5 v1 `async_split`, and already-nullable `cap I?` slots (see **R3-04**).
  * **R2-09:** Replaced protective pairs with `O-4b`, which introduces a root-release Use-After-Free hole (see **R3-01**).
  * **R2-10:** Segment map moved to 8.Direct, but Sections 0 and 13 still say v2 adds it, and S6 drops the IR-origin byte-range deliverable promised by `7.3` and `9.3` (see **R3-09**).
  * **R2-11:** `compat` mode dropped and starter generation fixed, but `compat` remains in Table 10.5 (`spec.md:809`) and stale "nine slices" / "S9" references remain (see **R3-09**).
  * **R2-12:** `V-OP-ASYNCNEW`, `A-9`, `C-1`, `V-OP-HOST`, and `V-TYPE-3` added, but Section 8.2 still omits `Op::Select`/`Op::Null` extensions for `Ty::Cap` (see **R3-11**).
  * **R2-14:** `erase_caps` list fixed, but banning `cap I?` from S1 lowering conflicts directly with `C-5(a)` on `AF_f.res`, `OxTask_R.val`, `OxScope_E.err`, and S1–S5 `async_split` (see **R3-04**).

---

## Findings

### R3-01 — `P1` — `O-4b` allows Use-After-Free when the `#final` root is released or consumed before the call, and `V-ATTR-3` allows overwriting `#final` fields via repeated `setfield.init`
* **Location:** Sections 3.7 (line 247), 5.4 (line 413), 8.1 (`V-ATTR-3`, line 634), 8.4 (`O-4b`, line 665).
* **Evidence:**
  * `spec.md:665` (`O-4b`): `a root is a value this function holds with an owned count c >= 1, or a borrowed function parameter; a value loaded from a #final field (V-ATTR-3) of a root, or of a value already protected by this rule, is protected across any call, transitively along chains of #final fields ... Exception: a call that consumes the root (passes it to an own parameter or another consuming position) does not count as keeping it alive unless c >= 2 before the call.`
  * `spec.md:634` (`V-ATTR-3`): `#final on a field is recomputed: the field is written only by setfield.init (and, for closure envs, by closure.new); any non-init setfield, setfield.swap or getfield.take of that field anywhere in the module removes it`
  * `oxiscript/oxiscript-ir/src/verify.rs:781-843` (`check_init`): tracks `allocated_here` per block (never removing `obj` from `allocated_here`) and puts only **non-null managed** fields into `fresh` (line 836).
  * **Counterexample A (Use-After-Free via released/consumed root):**
    ```text
    %p: ref OxPend_6 = call @fetch(%v6)              ; owned root, c(%p) == 1
    %poll: fn() -> i32 = getfield OxPend_6.poll %p   ; loaded from #final field of owned root %p
    release %p                                       ; c(%p) == 0 -> %p and %poll are FREED
    %r: i32 = call_closure %poll()                   ; USE-AFTER-FREE!
    ```
    Similarly, consuming `%p` into a non-clobbering `setfield.init` / `own` call drops `c(%p)` to `0` before `call_closure %poll()`. `O-4b` only states an exception for *a call that consumes the root*, never requiring the root to **still** hold `c >= 1` (or be a borrowed function parameter) at the call site itself (and across every intervening instruction).
  * **Counterexample B (Overwriting `#final` via second `setfield.init`):**
    In `verify.rs:782-812`, `allocated_here.contains(obj)` remains true for the entire allocating block, and nullable fields are never tracked in `fresh`. Thus a block can legally emit `alloc Box` → `setfield.init Box.f %o, %v1` → `%x = getfield Box.f %o` → `setfield.init Box.f %o, %v2`, mutating `Box.f` after construction while passing both `check_init` and `V-ATTR-3` (contradicting `spec.md:247`: `"never overwritten after construction"`).
* **Why it matters:** Under `O-4b`, a compiler pass or malformed IR that releases/consumes a container before calling a `#final`-loaded closure passes the Ownership verifier and causes a Use-After-Free. `O-4b` must track each `#final`-chain borrow to its root `ValueId` and verify that the root still has `c >= 1` (or is a borrowed function parameter) at the call (and `c >= 2` if that call consumes it), and `V-ATTR-3`/`check_init` must enforce at most one `setfield.init` per `(obj, field)` before any non-`setfield.init` use of `obj`. (Also note `O-4b` should state whether chains pass through `opt`/`unopt`/`refine` aliases.)

---

### R3-02 — `P1` — `F-3` (`J2`) allows forging `Distinct(v)` for identical arrays (C `restrict` UB), `Variant(V)` for arbitrary variants (including on `clone`), and `Target(@f)` for wrong functions
* **Location:** Sections 6.2 (`J2`, line 498), 8.1 (`V-TYPE-2`, line 625), 8.6 (`F-3`, line 692).
* **Evidence:**
  * `spec.md:498` (`J2`): `the refined value is the direct result of alloc, clone, array.new, array.empty, array.const, or closure.new (F-3)... Only identity and shape facts come from construction, and identity never changes, so no "no escape" condition is needed | Distinct(v) for every managed v defined before it (array producers), Variant (allocation fixes the tag), Target(@f)`
  * `spec.md:625` (`V-TYPE-2`): `every ValueId in a fact is in range (id pre-pass), dominates the value that carries the fact ... Variant(V) names a variant of the union; Target(@f) names a function matching the fn type`
  * `spec.md:692` (`F-3`): `the refined value is the direct result of a producer listed in 6.2 (no string producers); only Distinct, Variant and Target come from J2`
  * **Counterexample 1 (Forged `Distinct` on identical arrays → C `restrict` UB):**
    ```text
    %a: [f64] = array.new %n
    retain %a
    %oa: [f64]? = opt %a
    global.set @G, %oa                               ; %a escapes
    %gb: [f64]? = global.get @G
    %b: [f64] = unopt %gb                            ; %b === %a!
    %a_d: [f64]!{distinct(%b)} = refine %a {distinct(%b)}
    ```
    `%b` dominates `%a_d` (satisfying `V-TYPE-2`), and `%a` is the direct result of `array.new` (satisfying `F-3`), because `F-3` never checks that `%b`'s definition **strictly dominates the producer instruction `%a`** (not merely the `refine` instruction `%a_d`).
  * **Counterexample 2 (Forged `Target(@evil)` and `Variant(Wrong)`):**
    Neither `V-TYPE-2` nor `F-3` binds `Target(@f)` to the `func` operand of `Op::ClosureNew { func, .. }` (only signature equality is checked by `V-TYPE-2`), nor binds `Variant(V)` to `Op::Alloc(TypeRef { variant: Some(V), .. })` — and `clone` is listed as a J2 producer even though `clone` of a union does **not** statically fix its variant.
* **Why it matters:** A wrong `Distinct` fact passes `F-3` and lets 8.Direct emit `restrict` on two pointers to the exact same array (C UB); a wrong `Target(@f)` diverts a closure call to an arbitrary same-signature function; a wrong `Variant(V)` omits the tag test and reads invalid union payload memory. `F-3` must explicitly require: (a) for `Distinct(v)`, `x` is a fresh allocation (`alloc`/`clone`/`array.new`/`array.empty`/`array.const`) and `v`'s definition strictly dominates `x`'s defining instruction (and `v != x`); (b) for `Variant(V)`, `x` is `Op::Alloc` with `variant == Some(V)` (never `clone`); (c) for `Target(@f)`, `x` is `Op::ClosureNew` with `func == @f`.

---

### R3-03 — `P1` — `F-8` (8.Direct `restrict` region rule) is unsound under C11 §6.7.3.1: pairwise `Distinct` among hoisted arrays does not forbid aliasing via a third array, field/global load, or callee
* **Location:** Sections 6.4 (line 525), 8.6 (`F-8`, line 696), 14.2 (line 1182).
* **Evidence:**
  * `spec.md:696` (`F-8`): `a backend that hoists an array's data pointer out of a region or marks it restrict may do so only for a single-entry region (a versioned loop copy) in which (a) the arrays are pairwise Distinct by a fact available at the region entry, (b) no operation anywhere in the region has a resizes set that may include either array's type, and (c) the hoisted array values are not redefined in the region.`
  * **Counterexample:**
    ```ts
    function f(a: f64[], b: f64[], c: f64[]): void {
      // Caller invokes f(x, y, x): a !== b, but c === a!
      for (const i of range(0, a.length)) {
        a[i] = c[i] + b[i];
      }
    }
    ```
    Or with only two array parameters and a field/global/callee: `a[i] = box.arr[i] + b[i]` where `box.arr === a`, or `a[i] = helper() + b[i]` where `helper()` reads `a` via a global. Both regions satisfy `(a)`, `(b)`, and `(c)` of `F-8` for `{a, b}` (`a` and `b` are pairwise `Distinct`, no `[f64]` resize occurs, neither `a` nor `b` is redefined).
* **Why it matters:** Under C11 §6.7.3.1, marking `double *restrict d = data(a)` promises the C compiler that **no access to any element modified through `d` occurs through any pointer not based on `d`** anywhere in the block — not merely that `d` does not alias `s = data(b)`. Reading `c[i]` or `box.arr[i]` (when `c === a`) in a loop where `a` is written through `restrict d` is **C undefined behaviour** in 8.Direct, allowing GCC/Clang to miscompile loads across stores. `F-8` must additionally require that for every hoisted array `a` of type `[T]` that is **written** in the region and marked `restrict`, every operation in the region whose `reads` or `writes` may touch `[T]` (including other `array.get`/`array.set` operands and any `call`/`call_closure`/host call) accesses only `a` itself or an array proven `Distinct(a)` at region entry.

---

### R3-04 — `P1` — `C-5(a)`, `C-2`, and S1's ban on `cap I?` in lowering reject valid OxiScript programs (`let l: Log;`, `async` returning `Log`, `Task<Log>`, `TryScope<Log>`, and S1–S5 homed `Log`)
* **Location:** Sections 3.2 (line 129), 5.3 (items 1, 1c, 4, lines 397–406), 8.3 (`C-2`, `C-5`, lines 652, 655), 11 (S1, line 823).
* **Evidence:**
  * `spec.md:129`: `Source programs may return capabilities from helpers and build arrays of them (Log[]): host types are ordinary first-class types in the checker [R oxiscript-check/src/typeexpr.rs], lowered to i32 today [R oxiscript-lower/src/types.rs DefKind::Host]; v2 lowers them to cap.`
  * `spec.md:655` (`C-5(a)`): `a non-null cap field must be initialised by setfield.init in the allocating block before the object is used, exactly like a non-null managed field (check_init [R verify.rs check_init] is extended from "managed, non-null" to "managed or cap, non-null")`.
  * `spec.md:823` (S1): `the unboxed cap I? is produced only by split_async for frame slots (S6), never by the S1 lowering (review R2-14)`.
  * Five lowering sites in the current codebase break under these rules:
    1. **`oxiscript/oxiscript-lower/src/stmt.rs:210-224` (`let l: Log;` without initialiser):** `placeholder` emits `Op::Uninit` only for `is_managed()` and falls through to `self.dummy(x)` (`Op::Const(Const::Int(0))`) for non-managed types. Under `C-2` (`spec.md:652`) and `verify.rs:974`, neither `const 0` nor `uninit` is legal for `cap I`, leaving **no legal IR lowering** for definitely-assigned `let l: Log;`.
    2. **`oxiscript/oxiscript-lower/src/async_fn.rs:147-149` (`AF_f.res`):** `async function passLog(log: Log): Log` creates `res: field_ty(cap I)`, which stays non-null `cap I` (`async_types.rs:21-27` only wraps `is_managed()`), and leaves `res` **uninitialised** at `alloc AF_f` in the starter (`async_fn.rs:402-422`) — rejected by `C-5(a)`.
    3. **`oxiscript/oxiscript-lower/src/async_types.rs:114, 142` (`OxTask_R.val`, `OxScope_E.err`):** `Task<Log>` and `TryScope<Log>` allocate `OxTask`/`OxScope` without initialising `val`/`err` (written later by `async.spawn_poll`, `async_types.rs:463, 470`) — rejected by `C-5(a)`.
    4. **`oxiscript/oxiscript-lower/src/async_split.rs:292, 742` (v1 `async_split`, still active in S1–S5):** homed `cap I` fields `h_*` are uninitialised at `alloc AF_f` (rejected by `C-5(a)`), and loop-header `cap I` placeholders emit `Op::Const(Const::Int(0))` (rejected by `C-2`).
    5. **Even in S6**, `5.3` (`spec.md:397-406`) only specifies `cap I?` + `cap.some`/`cap.unwrap` for `s*` frame slots (omitting `AF_f.res`, `OxTask_R.val`, `OxScope_E.err`), and `spec.md:398` unconditionally applies `cap.unwrap` to reloaded caps (which traps `null_deref` on an already-nullable `cap I?` value that is `null`).
* **Why it matters:** S1 cannot compile valid OxiScript programs that declare `let l: Log;` or pass `Log` through `async`/futures/tasks without violating `C-2` or `C-5(a)`, and S6 leaves `AF_f.res`/`OxTask_R.val`/`OxScope_E.err` ill-typed. `async_types::field_ty` must wrap non-null `cap I` into `cap I?` (with `cap.some`/`cap.unwrap` in `store_field`/`load_field`, already in S1, erased to `i32` by `erase_caps`), and the spec must specify a legal lowering for `let l: Log;` (e.g., `cap I?` placeholder with `null` + `cap.unwrap` on read, or SSA tracking without dummy values).

---

### R3-05 — `P1` — `Terminator::Await` effects (`5.2`) omit 7 of 13 `Effects` flags (unsound under `3.6`), and `Terminator::effects()` cannot represent `EffectInfo` sets
* **Location:** Sections 3.6 (lines 182–214, 221), 5.2 (line 386), 14.1 (line 1068).
* **Evidence:**
  * `spec.md:386`: `So await has the effects SUSPEND | CALL | WRITE_HEAP | WRITE_GLOBAL | HOST and CLOBBER on every type (3.6).`
  * `spec.md:214`: `impl Terminator { pub fn effects(&self) -> Effects; }` — returns only the `Effects` bitflags, not `EffectInfo` (`reads`, `writes`, `clobbers`, `resizes`, `caps`).
  * `spec.md:221`: `Wrong = conservative. A bit may be set when the operation cannot do it (loss of optimisation), never cleared when it can (unsoundness).`
* **Why it matters:** While a task is suspended at `await`, other tasks run arbitrary guest code that can **read heap and globals** (`READ_HEAP | READ_GLOBAL`), **resize any shared array** (`RESIZE`), **allocate** (`ALLOC`), **trap** (`TRAP`), **change reference counts** (`RC`), and **observe reference counts via `is_unique`** (`UNIQUE_TEST`). Clearing those 7 bits violates `3.6`'s soundness invariant `SG-4` (for instance, allowing a pre-split pass to eliminate a store before `await` as dead because `READ_HEAP`/`READ_GLOBAL` are absent, or to ignore `UNIQUE_TEST`/`RESIZE` across `await`). `Terminator::effects` must return `EffectInfo`, and `Terminator::Await` must have `Effects::all()` with `reads = writes = clobbers = resizes = None` (every type).

---

### R3-06 — `P1` — `4.3` (`Place`) omits `Drop` for never-read values (breaking S2's gate), and `4.2`/`4.4` (`LiveRanges` interference) assign dead block parameters onto live slots, silently clobbering live values
* **Location:** Sections 4.2 (line 272), 4.3 (lines 293–311), 4.4 (lines 323–325), 14.2 (line 1175).
* **Evidence:**
  * `spec.md:293-305`: `pub enum Place { Remat, Stack, Tee, Alias(ValueId), Slot }` — no `Drop` variant.
  * `spec.md:309, 311`: claims `place_wasm` reproduces `peephole.rs` rules A–D `"and the 'never-read set becomes drop' rule [R peephole.rs header]"` and requires S2 to achieve `"zero rewrites on locals that belong to IR values"`.
  * `oxiscript/oxiscript-wasm/src/peephole.rs:16`: `a local.set whose local is never read becomes drop (no fuel)`.
  * `oxiscript/oxiscript-wasm/src/func.rs:391-402`: `moves` emits `local.set` for every block parameter of the target block, including dead/never-read block parameters (such as `join2(%j5: i32): ret` in Example 14.2, `spec.md:1175`).
  * `spec.md:324`: `Interference is "both live at one point", read from LiveRanges`.
* **Why it matters:** Two bugs:
  1. **S2 oracle failure:** Without `Place::Drop`, `place_wasm` emits `local.set` for never-read instruction results and dead block parameters, which `peephole.rs:16` then rewrites to `drop` — failing S2's "zero peephole rewrites on IR-value locals" gate.
  2. **Silent slot clobbering in S3:** A dead block parameter (or unused `Slot` definition) is never live at any point, so its `LiveRanges` interval list is **empty**. Reading interference solely from `LiveRanges` finds zero interference between that dead parameter and any value `%res` live-in to the block, assigning both the same slot — so `moves` emits `local.set slot(%res)` and silently **overwrites live `%res`** (caught later by `slotcheck` if not fixed in the spec). `Place` needs a `Drop` variant (with `moves` emitting `drop` instead of `local.set`), and every `Slot` definition (instruction result or block parameter) must carry at least a 1-point live interval `[def_pos, def_pos + 1)` so it interferes with values live across its definition.

---

### R3-07 — `P2` — `5.3` async split bugs: `f__cancel` clobbers completed `state == -1` frames to `-2`, and `X_k` omits `resume.args`/`cancel.args` of `Terminator::Await`
* **Location:** Sections 3.4 (line 151), 5.2 (line 378), 5.3 (items 1 and 1d, lines 396, 402), 8.5 (`A-4`, line 677).
* **Evidence:**
  * **A. `state = -2` overwrites `state == -1`:**
    * `spec.md:402` (`5.3` item 1d): `` `f__cancel` first reads `state`, then writes `state = -2`, and only then runs the cancel path of the site it read; a second cancel of the same frame then finds `-2` and returns (today's `-2` no-op case [R F2 §1]). ``
    * `oxiscript/oxiscript-lower/src/async_split.rs:593-596`: in v1, `switch state` exits immediately on `-1` and `-2` **without** modifying `state`.
    * `oxiscript/oxiscript-lower/src/async_fn.rs:266-269`: for an F2-trampolined frame (`mode == 1`), `pollc` tests `state == -1` to report completion. Unconditionally writing `state = -2` before checking `state == -1` corrupts a completed frame's state to `-2`. `state = -2` must be written only after dispatching past `-1` and `-2` (in states `0` and `1..k`, before running any cancel closure or `defer`).
  * **B. `X_k` omits `resume.args` / `cancel.args`:**
    * `spec.md:151, 378`: `Await { site: u32, on: Vec<ValueId>, resume: Target, cancel: Target }` — both targets carry `args: Vec<ValueId>`.
    * `spec.md:270` (`4.2`): `a branch argument is a use at the end of the predecessor, on that edge only` (so it is **not** in `live_in[target.block]`).
    * `spec.md:396` (`5.3` item 1): defines `X_k = values live into resume or cancel`. Any value passed only in `resume.args` or `cancel.args` is missing from `live_in[resume.block] ∪ live_in[cancel.block]`, so `split_async` fails to spill and reload it (and `A-8` does not forbid `borrow` block parameters on non-loop `resume`/`cancel` targets). Either `A-*` must forbid target arguments on `Await`, or `X_k` must explicitly include `resume.args` and `cancel.args` and `A-2`/`A-8` must cover them.
* **Why it matters:** Part A breaks the frame state machine invariant relied upon by F2's `pollc` trampoline; Part B leaves dangling SSA values in `split_async` if a pre-split `Await` passes target arguments.

---

### R3-08 — `P2` — `V-OP-REFINE` + `F-1` + `J3` lack a carry-over rule for non-`ge(0)` facts, making it impossible to combine two `J1` facts onto one SSA value
* **Location:** Sections 6.1 (line 461), 6.2 (`J3`, line 499), 8.2 (`V-OP-REFINE`, line 642), 8.6 (`F-1`, `F-4`, lines 690, 693), 14.2 (lines 1161–1163).
* **Evidence:**
  * `spec.md:642` (`V-OP-REFINE`): `refine x {facts}: result type is Refined(base(ty(x)), facts) with only the new facts (it never copies x's facts; those are premises, checked for availability, R2-01)`.
  * `spec.md:690` (`F-1`): `every fact of a refine has one justification: a constant (J0), an edge (J1), a construction (J2) or a derivation (J3)`.
  * `spec.md:499` (`J3`): lists only `InBounds`, `Ge(0)` (from J0, unsigned, or `ge(0)`), `add x, c` → `ge(0)`, and `transitivity through constants only`.
* **Why it matters:** Example 14.2 (`spec.md:1161-1163`) carries `ge(0)` from `%j4` into `%i = refine %j4 {lt(%v3), ge(0), inbounds(%p0)}` only because `J3` happens to include a special case for `ge(0)`. Any other multi-branch refinement — e.g., testing `i < n` then `i >= 0` (needing to keep `lt(%n)`), testing `a !== b` then `a !== c` (needing `distinct(%b)` and `distinct(%c)` together on `%a` for `F-8` on a 3-array loop), or testing `p !== null` then `tag(p) === V` — cannot carry the earlier fact onto the new `refine` value because `V-OP-REFINE` forbids automatic inheritance and `J3` has no general carry-over rule ("if `f ∈ facts(x)` and `f` is available at the `refine` under `F-6`, then `f` is justified"). Adding that one-line rule to `J3`/`F-4` fixes it cleanly without reopening R2-01.

---

### R3-09 — `P2` — Incomplete removal of features deferred/dropped in Round 2 (grammar `"unique"`, `compat` mode in 10.5, `V-ASYNC-2` acyclicity in 8.8, `refine` in `5.3`, segment map in 0 & 13, missing IR-origin task in S6, `PG-9` versioning in S7, "nine slices" / "S9")
* **Location:** Sections 0 (lines 25, 27), 1.1 (`PG-9`, line 47), 5.3 (item 1, line 396), 7.3 (line 585), 7.4 (line 609), 8.8 (line 709), 9.1 (line 721), 9.3 (line 756), 10.5 (line 809), 11 (S6–S7, lines 828–829), 13 (line 884).
* **Evidence:**
  1. **Normative grammar still accepts `"unique"` (`spec.md:721`):** `Fact = ... | "nonnull" | "unique"` contradicts `6.0`/`6.1` (`spec.md:475`: `"the variant does not exist in 8.IR2"`).
  2. **Dropped `compat` mode still in Section 10.5 (`spec.md:809`):** `| split_async mode compat | print equality with today's async_split | free |` contradicts `5.2`/`5.3` (`spec.md:385, 393`, `response-r2.md:13`).
  3. **Removed `V-ASYNC-2` acyclicity check still in Section 8.8 (`spec.md:709`):** `V-ASYNC-2 is one acyclicity test on the marked subgraph.` contradicts `7.2` (`spec.md:575`: `"v2 does not verify it"`) and `8.5` (`spec.md:684`: `"nothing in v2 gives it a meaning"`).
  4. **Pre-split `refine` still in `5.3` item 1 (`spec.md:396`):** `` `opt`/`unopt`/`refine` results share their root's count (O-6), so one slot holds the root and the other members are re-derived from it after the reload `` contradicts `6.0` (`spec.md:444`: `"Facts exist only in the split form... split_async never has to re-justify a fact"`) and `5.3` item 4 (`spec.md:405`).
  5. **Segment map still claimed in Sections 0 and 13, while IR-origin recording is missing from Section 11:** `spec.md:25` (`v2 adds what 8.Direct needs... (a segment map...)`) and `spec.md:884` (`adds the segment map for 8.Direct`) contradict `7.3` (`spec.md:585`: `"Deferred to 8.Direct"`). Conversely, `7.3` (`spec.md:585`) and `9.3` (`spec.md:756`) assign **recording IR origins on emitted byte ranges** to `oxiscript-wasm` in slice **S6**, yet Table 11 (`spec.md:828`, row S6 — and every other slice) omits it completely (no deliverable and no gate).
  6. **`PG-9` requires loop-versioning counts from S7 (`spec.md:47`):** `PG-9` (checked by `fact report, S7`) requires `count of loops versioned for non-overlap [M]`, contradicting `6.2` (`spec.md:501`: J4 versioning is used only by 8.Direct) and `11` S7 (`spec.md:829`: `"no hoisting, no versioning on the Wasm path"`).
  7. **Stale slice numbering (`spec.md:27, 609`):** `spec.md:27` still states `"nine slices with a gate each"` (Section 11 now has 8 slices, S1–S8); `spec.md:609` calls the optional meter slice both `"slice S8"` and `"S9"` in the same paragraph.
* **Why it matters:** Implementers working from Sections 9.1, 8.8, 10.5, or 11 will either implement removed constructs (`"unique"`, `V-ASYNC-2` acyclicity, `compat`), fail an impossible metric (`PG-9` versioning in S7), or silently skip the IR-origin byte-range recording needed by 8.Direct.

---

### R3-10 — `P2` — `ir2_diff` oracle (`10.1`) requires `wasmi` and native `w2c2 (fuel: on)` to have "identical units", contradicting `7.1`, `7.4`, and D-63 point 3
* **Location:** Sections 7.1 (lines 560–561), 7.4 (line 603), 10.1 (line 779).
* **Evidence:**
  * `spec.md:779` (Table 10.1): `` | `wasmi` against native `w2c2` (`fuel: on`) on the v2 output: identical results and identical units | every slice that changes Wasm (S3, S5, S6, S7) | ``
  * `spec.md:561` (`7.1`): `The interpreter (wasmi) counts its own fuel; its units are converted by calibration (D-48 as corrected, D-54, D-63 point 3). wasmi charges per region at region entry... so wasmi fuel = D-48 units + the "tail" of operators skipped by early exits`
  * `spec.md:603` (`7.4`): `Agreement with wasmi | calibration, ~14 % typical, ~45 % worst, safe one-sided bound`
* **Why it matters:** Under D-48 as corrected / D-63 point 3, `wasmi` and native `w2c2 (fuel: on)` do **not** report identical fuel units — they agree only within the calibration bound, while native `w2c2 (fuel: on)` matches the D-48 reference meter count identically (`spec.md:560`). As written, `10.1`'s oracle is unsatisfiable on S3, S5, S6, and S7. It should specify: identical results between `wasmi` and `w2c2 (fuel: on)`, native `w2c2 (fuel: on)` units equal to the D-48 reference count, and `wasmi` fuel within the published calibration bound (or v2 `<=` v1 on each engine separately).

---

### R3-11 — `P2` — Missing Section 8.2 verifier extensions for `Op::Select` and `Op::Null` on `Ty::Cap`, and S1 ambiguity between `DefKind::Host` (`cap I`) and `DefKind::Handle` (`i32`)
* **Location:** Sections 3.2 (line 129), 8.2 (lines 636–645), 8.3 (`C-1`, `C-2`, lines 651–652), 11 (S1, line 823).
* **Evidence:**
  * `spec.md:651` (`C-1`) allows `select` of two caps (`cap I` or `cap I?`) and `null` of type `cap I?`, and `spec.md:652` (`C-2`) allows `is_null` on `cap I?`.
  * `oxiscript/oxiscript-ir/src/verify.rs:968`: `Op::Null` rejects any result type other than `Ty::Opt(_)`.
  * `oxiscript/oxiscript-ir/src/verify.rs:1105`: `Op::Select` rejects any operand where `!t.is_scalar()` (and `spec.md:645` explicitly notes `Ty::Cap` is not `is_scalar()`).
  * `oxiscript/oxiscript-ir/src/verify.rs` (`Op::IsNull`): similarly rejects non-`Ty::Opt(_)`.
  * Section 8.2 (`Instructions (new and changed)`) updates `V-OP-HOST` but omits these three existing verifier rules (`Op::Select`, `Op::Null`, `Op::IsNull`).
  * `oxiscript/oxiscript-lower/src/types.rs:184`: `DefKind::Host | DefKind::Handle => Some(It::I32)`. `spec.md:823` (S1) states `"lowering types host handles as cap"` without distinguishing `DefKind::Host` (capability interfaces like `Log`/`Fs`/`Net`, which become `cap I`) from `DefKind::Handle` (interface sub-handles like `Slot`/`Dir`/`Conn`/`Op`, which stay `i32` in `oxiscript/oxiscript-ir/src/host.rs:43` and are returned by host imports under `verify.rs:405`).
* **Why it matters:** A literal S1 implementation either rejects valid `select`/`null`/`is_null` on caps or mistakenly types `DefKind::Handle` as `cap`, breaking every host import that accepts or returns `Slot`, `Dir`, `File`, `Conn`, `Chan`, or `Op`.

---

### R3-12 — `P3` — Minor repo-accuracy and cross-reference errors
* **Location:** Sections 3.6 (line 220), 6.2 (`J3`, line 499), 6.4 (line 524), 8.5 (`A-4`, line 677), 14.2 (line 1173).
* **Evidence:**
  * **`spec.md:524` (`Variant(V)`):** claims `(v1 already elides it after a dominating switch [R ir.md 4]; v2 makes the reason explicit)`. In `oxiscript/oxiscript-wasm/src/func.rs:593-599, 694-696, 708-710`, `tag_check` is emitted unconditionally on every variant `GetField` and non-init `SetField` (`ir.md:160` was never implemented). S5's `Variant(V)` will therefore remove real Wasm tag checks and lower fuel on union switches.
  * **`spec.md:220` (`3.6` "Who uses it"):** cites `"the placement pass of section 4.4"` (placement is section **4.3**), and still mentions `"alias facts (no reassignment, no CALL that can store)"` even though SSA values cannot be reassigned and `Distinct` is never killed (`6.3`, `spec.md:513`).
  * **`spec.md:1173` (Example 14.2) & `spec.md:499` (`J3`):** the line 1173 comment `J3: %v12 = add %j6, 1 with %j6: ge(0) and c = 1 >= 0` omits the `lt(%v3)` premise required by `J3` (`spec.md:499`; `%j6` does carry `lt(%v3)`, so the IR itself is valid), and `J3` should clarify overflow modes (`add`/`add.sat`/`add.wrap`).
  * **`spec.md:677` (`A-4`):** `"every value in on is live at the await"` is vacuous because `on` is an operand list of the `await` terminator itself; `A-4` should state that every managed value in `on` is alive (owned, or protected — and owned if live across the `await` by `A-2`).
* **Why it matters:** Minor inaccuracies that can mislead implementers and reviewers checking S5 fuel diffs or verifier predicates.

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R3-01 | P1 | 3.7, 5.4, 8.1 (V-ATTR-3), 8.4 (O-4b) | `O-4b` allows Use-After-Free when the `#final` root is released/consumed before the call; `V-ATTR-3` + `check_init` allow overwriting `#final` via repeated `setfield.init` |
| R3-02 | P1 | 6.2 (J2), 8.1 (V-TYPE-2), 8.6 (F-3) | `F-3` omits dominance of `v` over the producer (forging `Distinct` on aliased arrays → C `restrict` UB) and fails to bind `Variant`/`Target` to `Alloc`/`ClosureNew` (and admits `clone` for `Variant`) |
| R3-03 | P1 | 6.4, 8.6 (F-8), 14.2 | `F-8` `restrict` region rule checks only pairwise `Distinct` among hoisted arrays, allowing C11 `restrict` UB via a third array, field/global load, or callee |
| R3-04 | P1 | 3.2, 5.3, 8.3 (C-2/C-5), 11 (S1) | `C-5(a)`, `C-2`, and S1's ban on `cap I?` in lowering reject `let l: Log;`, `async` returning `Log`, `Task<Log>`, `TryScope<Log>`, and S1–S5 homed `Log` |
| R3-05 | P1 | 3.6, 5.2, 14.1 | `Terminator::Await` effects omit `TRAP \| ALLOC \| READ_HEAP \| READ_GLOBAL \| RESIZE \| RC \| UNIQUE_TEST`, and `Terminator::effects() -> Effects` cannot express `EffectInfo` sets |
| R3-06 | P1 | 4.2, 4.3, 4.4, 14.2 | `Place` lacks `Drop` for never-read values (breaking S2's gate), and `LiveRanges` interference assigns dead block parameters (e.g. `join2(%j5)`) onto live slots, clobbering live values |
| R3-07 | P2 | 3.4, 5.2, 5.3 (1, 1d), 8.5 (A-4) | `f__cancel` clobbers completed `state == -1` frames to `-2` (breaking F2 `pollc`); `X_k` omits `resume.args`/`cancel.args` of `Terminator::Await` |
| R3-08 | P2 | 6.1, 6.2 (J3), 8.2 (V-OP-REFINE), 8.6, 14.2 | `V-OP-REFINE` + `F-1` + `J3` lack a carry-over rule for non-`ge(0)` facts, preventing combining two `J1` facts (e.g. `Distinct` chains or `lt` + `ge(0)`) |
| R3-09 | P2 | 0, 1.1, 5.3, 7.3–7.4, 8.8, 9.1, 9.3, 10.5, 11, 13 | Leftovers from removed features: `"unique"` in 9.1 grammar, `compat` in 10.5, `V-ASYNC-2` acyclicity in 8.8, `refine` in 5.3, segment map in 0 & 13, missing IR-origin task/gate in S6, `PG-9` versioning in S7, "nine slices"/"S9" |
| R3-10 | P2 | 7.1, 7.4, 10.1 | `ir2_diff` requires `wasmi` and native `w2c2 (fuel: on)` to have "identical units", contradicting `7.1`, `7.4`, and D-63 point 3 |
| R3-11 | P2 | 8.2, 8.3 (C-1/C-2), 11 (S1) | Missing Section 8.2 verifier extensions for `Op::Select`/`Op::Null`/`Op::IsNull` on `Ty::Cap`; S1 conflates `DefKind::Host` (`cap I`) with `DefKind::Handle` (`i32`) |
| R3-12 | P3 | 3.6, 6.2, 6.4, 8.5, 14.2 | Minor errors: v1 `func.rs` never elides variant `tag_check`; 3.6 mis-cites 4.4 and stale alias-fact kills; 14.2 line 1173 comment omits `lt(%v3)`; `A-4` "live" wording |

**Counts:** P1 = 6, P2 = 5, P3 = 1 (Total: 12 findings).
