# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 1)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (draft r1, 2026-12-12, commit `70d2646`).
Scope: soundness, memory safety, capability isolation, async semantics, fuel determinism, verifier enforceability, algorithmic complexity, migration gates, internal consistency, repo accuracy, and literature fidelity.

---

## Findings

### R1-01 — `P1` — Capability forgery via uninitialised `cap` struct fields (`alloc` + `getfield`) defeats SG-5
* **Location:** Sections 3.2 (line 117), 8.1 (`V-TYPE-1`, line 572), 8.3 (`C-1`, `C-2`, lines 597–598).
* **Evidence:**
  * `spec.md:117`: `/// A capability handle of one host interface, e.g. cap host:log@1. ... Not managed, not nullable`
  * `spec.md:572` (`V-TYPE-1`): `a cap is never Opt and never an array element; it may be a field of a struct or closure env`
  * `spec.md:597` (`C-1`): `a value of type cap I is defined only as: a function parameter, a block parameter, the result of getfield of a field of type cap I...`
  * `oxiscript/oxiscript-ir/src/verify.rs:834-838` (`check_init`):
    ```rust
    let need: HashSet<String> = fields
        .iter()
        .filter(|x| x.ty.is_managed() && !matches!(x.ty, Ty::Opt(_)))
        .map(|x| x.name.clone())
        .collect();
    ```
  * `oxiscript/oxiscript-ir/src/verify.rs:309`: `if g.ty.is_managed() && !matches!(g.ty, Ty::Opt(_))` (only managed globals are checked for nullability).
* **Why it matters:** `alloc` zero-fills every field (`docs/oxiscript/ir.md:84`). Because `Ty::Cap` is unmanaged and `spec.md` never extends `check_init` to require `setfield.init` on `cap` fields (nor forbids `cap` globals), an untrusted or miscompiled IR module can execute:
  ```text
  type Forge = struct { log: cap "host:log@1" }
  %o: ref Forge = alloc Forge
  %fake: cap "host:log@1" = getfield Forge.log %o
  ```
  and obtain forged capability handle `0` while passing every rule `V-TYPE-1` and `C-1..C-4`. Moreover, extending `check_init` to `Ty::Cap` creates an unresolved conflict with `split_async` mode `slots`: an async frame `AF_f` allocated in `@f` cannot initialise a frame slot holding a `cap` local that is only defined later before an `await`, because `V-TYPE-1` also forbids `Opt(Cap)` (so the slot cannot be nullable unless boxed).

---

### R1-02 — `P1` — `getfield.take` on non-nullable fields can nullify a shared object's field (memory unsafety / C UB) and misstates trapability
* **Location:** Sections 3.5 (line 161), 8.2 (`V-OP-TAKE`, line 587).
* **Evidence:**
  * `spec.md:161`: `Moves the field's reference out: result owned (count 1), field set to null. The field type must be nullable, or the object must be dead afterwards (rule V-OP-TAKE). Cannot trap.`
  * `spec.md:587` (`V-OP-TAKE`): `getfield.take T.f o: f is a managed field; its type is nullable, or o has no use after the take other than release (the object dies)`
  * `oxiscript/oxiscript-wasm/src/func.rs:692-700, 759-763`: `GetField` and `ArrayLen` on non-nullable managed references emit unchecked linear-memory loads at `obj + offset`.
  * `docs/oxiscript/abi.md:14`: `Address 0 is null. Bytes [0, 1024) are never allocated or mapped.` (In Wasm linear memory, page 0 is readable/writable zeroed memory, so dereferencing `0 + offset` does not trap.)
  * `oxiscript/oxiscript-wasm/src/func.rs:694-696` and `docs/oxiscript/ir.md:160`: union variant `FieldRef` (`U::V.f`) requires a runtime tag check trapping `bad_cast`.
* **Why it matters:** Checking only that `o` has no further syntactic use in the current function other than `release` does **not** prove the object dies. If `o` has runtime `rc >= 2` (another reference held by a global, another struct, a caller, or another local), `getfield.take` writes `0` into a **non-nullable** field of an object that remains live after `release o`. Any other alias reading `o.f` receives `0` as a non-nullable reference: Wasm silently reads/writes low linear memory (no null check is emitted), and 8.Direct C code hits null-pointer UB. For non-nullable fields, `V-OP-TAKE` must require `o` to carry a verified `Unique` fact (and no subsequent read of `o.f`). Separately, `getfield.take` (and `setfield.swap`) can trap `bad_cast` on union variant fields unless `V-OP-TAKE`/`V-OP-SWAP` forbid union variants.

---

### R1-03 — `P1` — `Unique` fact has multiple soundness holes (missing `CALL`/escape kills, `is_unique`-to-`br_if` gap in `F-2`, `str.const` in `J2`, and S5 shipping before `F-6` kills in S8)
* **Location:** Sections 6.2 (`J2`, line 448), 6.3 (line 463), 8.6 (`F-2`, `F-5`, `F-6`, lines 633, 636–637), 11 (S5 line 767 vs S8 line 770).
* **Evidence:**
  * `spec.md:463`: `Unique | retain of the value or of an alias; any consuming use (it moves away); await (other tasks run)` — `CALL`, `CALL_CLOSURE`, and `HOST` are **not** listed as killing `Unique`.
  * `docs/oxiscript/ir.md:130`: normal function parameters are borrowed (not consumed).
  * `spec.md:633` (`F-2`): checks only that the predecessor edge is `br_if` on `is_unique %x`, with no check that `%x` was not retained/aliased between `is_unique %x` and `br_if`.
  * `spec.md:448` (`J2`): `the refined value is the result of alloc, clone, array.new, array.empty, array.const, str.* producers or closure.new ... Unique, Distinct(v)` vs `oxiscript/oxiscript-wasm/src/modlayout.rs:187` and `func.rs:831-835` (`str.const` produces an immortal sticky-RC string at a fixed static address).
  * `spec.md:767` (S5): `refine producers in opt for J1/J2 (NonNull, Variant, Unique) only` vs `spec.md:770` (S8): `kills (F-6)`.
* **Why it matters:** Each of these lets a backend omit `is_unique`/`clone` and mutate a shared struct or array in place, silently violating value semantics (and causing data corruption/UB in 8.Direct):
  1. **Borrow-and-stash across a call:** `%x = alloc S; %xu = refine %x {unique}; call @stash(%xu)` where `@stash` borrows `%p0`, runs `retain %p0; global.set @G, %p0`. Caller static count remains `1`, no `retain` or consume occurred in caller, so `Unique` survives while runtime `rc == 2`. (In addition, "of an alias" in 6.3 is not locally enforceable by the verifier without alias tracking.)
  2. **Gap between `is_unique` and `br_if`:** `%u = is_unique %x; retain %x; global.set @G, %x; br_if %u, then(), els(); then: %xu = refine %x {unique}`. Passes `F-2` (edge of `br_if %u`), `F-5` (static count of `%x` is `1`), and `F-6` (kills only check *after* `refine`), while runtime `rc == 2`.
  3. **`str.const` under `J2`:** `str.const` is a `str.*` producer with `RC_STICKY` (`is_unique` is false) and identical addresses across two `str.const @d` instructions (not `Distinct`).
  4. **Slice ordering:** Introducing and consuming `Unique` in S5 before implementing `F-6` kills in S8 leaves slices S5–S7 with unkilled `Unique` facts.

---

### R1-04 — `P1` — `J1b` (refined block parameters) lacks `F-6` availability checking on incoming edges, allowing OOB memory access and `Unique` forgery
* **Location:** Sections 6.2 (`J1b`, line 450), 8.6 (`F-1`, `F-6`, lines 632, 637), 14.2 (lines 1091, 1100–1101).
* **Evidence:**
  * `spec.md:450` (`J1b`): `a block parameter may have a refined type; then every incoming branch argument must have a type carrying the same facts (checked per edge, like any block-argument type check, V-CFG-1).`
  * `spec.md:637` (`F-6`): `at every use that relies on a fact (an array.get/set index or object, unopt, a variant field access, call_closure turned direct, a backend reading the type), the fact is available: not killed on any path from the refine by the kills of 6.3` — branch arguments to refined block parameters are omitted.
  * `spec.md:1091, 1100-1101` (Example 14.2): `%v2: i32 = const 0 ... br join1(%v2)` into `join1(%j4: i32!{ge(0)})`, contradicting `V-TYPE-3` (`spec.md:574`: `a base type is never accepted where a refined type is required`).
* **Why it matters:** A value's static `Ty::Refined` type persists after its fact is killed. In:
  ```text
  loop(%i: i32!{inbounds(%a)}):
    %dead = array.pop %a    ; kills InBounds(%a)
    br loop(%i)             ; static type of %i is still i32!{inbounds(%a)}
  ```
  checking only the static type on the edge (`V-CFG-1`) without verifying `F-6` availability at the branch site re-establishes `InBounds(%a)` as fresh at `loop` entry on the next iteration after `%a` shrank — causing unchecked out-of-bounds reads/writes in Wasm and memory corruption in 8.Direct. The exact same bypass works for `ref S!{unique}` across a loop back-edge (and `F-5` only mentions `refine`, not `borrow` block parameters carrying `Unique`).

---

### R1-05 — `P1` — `Ty::Refined` placement and `ValueId`-in-`Fact` verifier checks are missing (verifier panic, dangling `ValueId`s on renumber, cross-function facts)
* **Location:** Sections 3.2 (line 121), 6.1 (lines 430–440), 8.1 (`V-TYPE-2`, line 573), 8.2 (`V-OP-REFINE`, line 589), 14.1 (line 1038).
* **Evidence:**
  * `spec.md:430-440`: `Fact::Lt(Operand)`, `Fact::InBounds(ValueId)`, `Fact::Distinct(ValueId)` embed function-local `ValueId`s inside `Ty::Refined(Box<Ty>, FactSet)`.
  * `spec.md:573` (`V-TYPE-2`): checks only that `T` is not `Refined` and that each fact kind matches `T`. It does **not** forbid `Ty::Refined` in `TypeDecl` fields, `Global`s, `Import`s, `Ty::Fn(Sig)`, `Ty::Array`, `Ty::Opt`, or `Func::params`/`Func::rets`.
  * `oxiscript/oxiscript-ir/src/verify.rs:132-239` (`ids_prepass`) and `types.rs:732-778` (`Op::operands_mut`): currently inspect only instruction/terminator operands, not `ValueId`s embedded inside `Ty` or `Fact`.
  * `spec.md:1038`: `%r2: ref Cell_log!{nonnull} = refine %t2 {nonnull}` drops `?` from `%t2: ref Cell_log?`, violating `V-OP-REFINE` (`spec.md:589`: `result type is Refined(ty(x), facts)`).
* **Why it matters:**
  1. An out-of-range `ValueId` inside a `Fact` causes an out-of-bounds panic in the verifier (violating SG-2) unless `ids_prepass` validates `ValueId`s inside `Fact`s.
  2. `V-TYPE-2` omits dominance and type checks on `Fact` operands (e.g., `a` in `InBounds(a)` must be `[T]`/`str` and dominate the `refine`/block param; `b` in `Distinct(b)` must be managed; `Variant(V)` must exist on union `T`; `Target(@f)` must exist and match `fn` signature).
  3. Any pass calling `build::renumber` (`docs/oxiscript/ir.md:26`) will leave `ValueId`s inside `Ty::Refined` / `Op::Refine` stale unless `renumber` is specified to rewrite them, which can silently turn `InBounds(%a)` into `InBounds(%other_array)` (memory unsafety).
  4. Allowing `Ty::Refined` in module-level declarations or function signatures makes function-local `ValueId`s meaningless and violates local verification.

---

### R1-06 — `P1` — Trap anticipation (Section 6.5) traps spuriously on empty loops and changes trap kinds / skips host calls when hazards follow the array access
* **Location:** Section 6.5 (lines 485–490).
* **Evidence:** `spec.md:487`:
  > In a counted loop `for (const i of range(lo, n))` whose body accesses `src[i]` on every iteration (the access block is executed on every iteration that reaches the latch: it post-dominates the body entry within the loop) and has no other exit, the check `n <= array.len(src)` (plus `lo >= 0`) may be moved in front of the loop as one compare that traps `bounds`, **provided** no operation with `HOST` or `SUSPEND` effects and no other operation that may trap lies on any path **from the loop entry to the access**...
* **Why it matters:** Two direct miscompilations pass 6.5's stated preconditions:
  1. **Zero-iteration loops (`lo >= n`):** For `for (const i of range(5, 3)) { ... src[i] ... }` with `src.length == 2` (or `range(-5, -5)`), v1 executes 0 iterations and returns normally. Hoisting `n <= array.len(src)` and `lo >= 0` unconditionally before the loop traps `bounds`. The hoisted check must be guarded by `lo < n`.
  2. **Hazards after `src[i]` in the loop body:** For:
     ```ts
     for (const i of range(0, 10)) {
       const x = src[i];
       const y = 100 / (i - 2); // or: log.write(2, `${x}`);
     }
     ```
     with `src.length == 5`, no `HOST`/`SUSPEND`/`TRAP` lies on any path *from loop entry to `src[i]`*. Yet v1 traps `div_by_zero` at `i = 2` (never reaching `i = 5`) or emits 5 `log.write` calls before trapping `bounds` at `i = 5`, whereas hoisted anticipation traps `bounds` before `i = 0` — silently changing the trap kind or dropping observable host calls. The side-effect/trap/non-termination freedom condition must cover the **entire loop body** (every path from header back to latch), not just entry-to-access.

---

### R1-07 — `P1` — Cycle-closing `array.push` (plus `clone`, `array.pop`, `is_unique`) missing from the effect table's RC-elision and cursor clobber rules
* **Location:** Sections 3.6 (lines 180–182, 206, 208), 8.4 (`O-2`, `O-3`, lines 607–608).
* **Evidence:**
  * `spec.md:206`: `array.push = WRITE_HEAP + RESIZE + ALLOC + TRAP` (neither `DROP` nor `RC`).
  * `spec.md:208`: `RC elision (R2 protection = no DROP touching x's reachable types in the window); cursors (same)`.
  * `oxiscript/oxiscript-ir/src/opt.rs:621-627`:
    ```rust
    // `array.push` never drops an old element, but if `val` can reach
    // `xty` it can close a reference cycle; eliding a borrow pair on the
    // receiver when `val` was moved would leave zero `release` calls on
    // the cycle and prevent Bacon-Rajan from buffering any candidate.
    | Op::ArrayPush { val, .. } => {
        managed(self.f, *val) && info.tg.can_reach_ty(self.f.ty(*val), xty)
    }
    ```
  * `docs/stages/8.Perf/bad-actor-perf2c.md:36` (same invariant).
  * `oxiscript/oxiscript-ir/src/opt.rs:614` (`Op::Clone { .. } => true`), `opt.rs:632-638` (`Op::ArrayPop`), and `opt.rs:652-658` (`Op::IsUnique` invalidating borrows of matching type or `Fn`).
* **Why it matters:** Switching `opt` and cursor verification (`O-2`/`O-3`) to query only `DROP` from the effect table silently drops the cycle-closing guard on `array.push` (causing permanent memory leaks when Bacon-Rajan buffers zero candidates on a closed cycle), drops `UNIQUE_TEST` invalidation on cursors (causing copy-on-write miscompilations, `bad-actor-perf2d.md:100`), and diverges from v1 on `clone` and `array.pop` (breaking S4's byte-identity gate).

---

### R1-08 — `P1` — Pre-split async function signatures contradict their own call sites (`V-STRUCT-1` type error)
* **Location:** Sections 5.2 (lines 352, 368), 8.5 (lines 618–624), 14.1 (lines 949, 956).
* **Evidence:**
  * `spec.md:352`: `An async function in pre-split form is an ordinary function with attribute #async(R)`
  * `spec.md:949` (Example 14.1, v2 pre-split): `func @main.1(%p0: cap "host:log@1") -> void #async(void)` — the IR return type is `R` (`void`, so `fetch` has signature `(i32) -> i32 #async(i32)`).
  * `spec.md:956` (same pre-split module): `%v7: ref OxPend_6 = call @fetch.5(%v6)` — binds `ref OxPend_6`, NOT `i32`.
  * `oxiscript/oxiscript-ir/src/verify.rs:885-895, 1437`: `Op::Call` requires `results` types to equal `callee`'s `sig.rets` exactly.
* **Why it matters:** As specified, every pre-split module that calls an async function fails the core verifier (`V-STRUCT-1`). The spec does not define how `#async(R)` calls produce `ref OxPend_R` (a distinct call rule, a separate op, or a starter function already emitted before `split_async` — which cannot allocate `AF_f` before `split_async` determines `AF_f`'s fields), nor how async arrows (`closure.new` targeting an `#async` function), `async main` (`spawn_root`), and `@host async` exports are represented in pre-split form.

---

### R1-09 — `P1` — `split_async` mode `slots` is unsound for `c >= 2` (every `scope`/`tryScope`), alias classes, managed params, `hpre` placeholders, and `str.const`
* **Location:** Sections 5.2 (line 368), 5.3 (items 1, 1b, 4, lines 379–383), 8.5 (`A-2`, `A-7`, lines 619, 624), 14.1 (lines 1023–1044).
* **Evidence:**
  * **`c >= 2` at `await`:** `spec.md:379` says the park block moves every managed value in `X_k` into its frame slot via `setfield` (consuming 1 count) and reloads 1 count via `getfield.take`, claiming "no surrender/re-acquire". In real code, `oxiscript/oxiscript-lower/src/async_expr.rs:391-395` keeps every `scope`/`tryScope` object `obj` at static count `c = 2` (`// one reference for the parameter s, one for the scope exit`) across every `await` inside the scope — including `pause()` in Example 14.1 (`spec.md:842`). Moving 1 count leaves `c = 1` at `ret 0` (failing `O-1`) and leaves `cancel` with 1 reloaded count when the pre-split cancel path expects 2 (leak or double-free).
  * **Alias classes (`opt`/`unopt`/`refine`):** Two aliases in `X_k` share one root count (`opt.rs:14-16`, `O-6`); spilling each value in `X_k` independently double-consumes the root. (Compare v1 `async_split.rs:223-250`, which homes per alias class.)
  * **Managed params (`A-7: own`):** `async_fn.rs:406-411` stores owned params in `AF_f.p*`. Mode `slots` never specifies loading managed params via `getfield.take` in `entry0` (without which `AF_f.p*` keeps an extra count, defeating PG-5 uniqueness on params and double-freeing if `entry0` treats them as `own`), nor specifies `state = -2` ordering in `f__cancel` against re-entrant cancel (`async_split.rs:595, 647-648`: if `state = -2` is written after `cancel_k`, re-entry runs `getfield.take` + `unopt` on already-nulled slots -> `null_deref`).
  * **`hpre` placeholders (`spec.md:383`):** Keeping `hpre` loop-entry blocks (`async_split.rs:479-525, 732-746`) requires dummy placeholder arguments on resume edges — impossible to type-check for `Ty::Cap` (`C-2` forbids synthesizing a `cap`) and `Ty::Refined` (`V-TYPE-3`/`J1b` forbid unrefined placeholders).
  * **`str.const` under `A-2`:** `O-2` (`spec.md:607`) classifies `str.const` as a borrowed value, and `A-2` (`spec.md:619`) forbids all `O-2` values live across an `await`, rejecting any string literal live across a suspension point.
* **Why it matters:** Mode `slots` fails Ownership verification and leaks/double-frees on the spec's own Example 14.1 (`scope`), and cannot compile async loops carrying `cap` or refined values or string constants across awaits.

---

### R1-10 — `P1` — `V-ASYNC-2` (`#uncharged`) is a self-attested fuel-bypass hole, misdescribes `async_split.rs`, and contradicts grammar 9.1
* **Location:** Sections 7.2 (line 525), 8.5 (`V-ASYNC-2`, line 626), 9.1 (line 673), 14.1 (line 1018).
* **Evidence:**
  * `spec.md:626` (`V-ASYNC-2`): `#uncharged names only blocks that split_async recorded as split machinery: the dispatch, bad, resume and park blocks, and the re-check blocks named by an await's resume target (today's output marks exactly these, e.g. #uncharged(bad, check1, dispatch, park2, resume1) [R, 14.1]); the split records them in a module-level list the verifier compares against`
  * `oxiscript/oxiscript-lower/src/async_split.rs:558-568`: also marks `hpre*` and `edge*` blocks (`if b.label.starts_with("hpre") || b.label.starts_with("edge")`).
  * `spec.md:525`: `set only by split_async on dispatch, resume and park blocks ... v2 only makes the marking trustworthy so that change becomes a one-line meter rule later`
  * `spec.md:673` (Section 9.1 grammar): `Block = label [ "(" ... ")" ] { "#" Attr } ":" ... ; (* block attributes: #uncharged *)` vs `spec.md:1018` (Example 14.1 v2 split): `func @main.1__poll(...) -> i32 #async_poll #uncharged(dispatch, park2, resume1)` (function attribute).
* **Why it matters:**
  1. **Fuel bypass:** Comparing a block/function attribute against a module-level list stored in the same module verifies nothing; an untrusted module or buggy pass can put any loop into both lists and pass `V-ASYNC-2`, creating an unmetered infinite loop once the meter trusts `#uncharged` (`spec.md:525`). Furthermore, `check1` executes `call_closure %poll()` (`spec.md:902`), so uncharging `check1` would uncharge the call itself. The verifier must validate structural properties of `#uncharged` blocks (acyclic, bounded split machinery, no user loops/calls) instead of comparing two self-attested lists.
  2. **False repo claim:** `async_split.rs:560` marks `hpre*`/`edge*` blocks, which `V-ASYNC-2` omits (breaking loop-containing async programs).
  3. **Grammar contradiction:** Section 9.1 specifies `#uncharged` as a block attribute while 14.1's v2 split example prints it as a function attribute.

---

### R1-11 — `P1` — Section 7.3's `(block_cost, edge_cost)` map cannot equal `meter.rs` on IR blocks with internal branches
* **Location:** Sections 7.3 (lines 529–534), 11 (S8 gate, line 770).
* **Evidence:**
  * `spec.md:531-532`: `for every IR block, the D-48 cost of the Wasm it emits for the block's instructions, and for every CFG edge, the cost of the branch glue ... 8.Direct charges budget -= block_cost at each block entry and edge_cost on each edge`
  * `spec.md:770` (S8 gate): `edge cost map equals the meter on every function of the corpus`
  * `oxiscript/oxiscript-wasm/src/func.rs`: single IR instructions emit internal Wasm `if`/`else` control flow with path-dependent `meter.rs` segment costs inside one IR basic block:
    * `Op::ArrayPush` (`func.rs:806-814`): conditional `if (len == cap) { ... call oxi_array_grow }` (~11 extra Wasm ops only on growth);
    * signed `Op::Bin(Div, Wrap)` (`func.rs:1479-1503`): `if (b == -1) { 0 - a } else { a / b }` (3 vs 4 units depending on runtime `b`);
    * `trap_if` (`func.rs:218-222`): 3 extra ops on trapping path.
  * `oxiscript/oxiscript-wasm/src/meter.rs`: `CallClass::Free` (`meter.rs:238-250, 644-646`) folds straight-line leaf costs into the caller's segment; `has_bulk` (`meter.rs:441-444, 480`) adds `+2` scratch locals to `locals_entry_cost`; `checked_entry` (`meter.rs:679-685`) checks before `global.set` using linear Wasm-stream order; `emit_sub` (`meter.rs:77-80, 647`) can fire a 32,768-unit check right before an import call (contradicting `spec.md:534`: `The meter does not check before an import call today`); and `func.rs:1006-1015` rewrites `@lw.itoa` to `oxi_str_from_i64` at opt >= 1.
* **Why it matters:** Because `ArrayPush` and signed `Div.Wrap` have runtime-branch-dependent operator costs inside a single IR basic block, a flat `(block_cost, edge_cost)` map **cannot** match `meter.rs` on corpus programs that grow arrays or divide with `div.wrap`, making both S8's gate and 8.Direct's D-48 exact-unit gate unachievable as specified.

---

### R1-12 — `P2` — `EffectInfo`'s single `touches` set conflates `READ_HEAP`, `WRITE_HEAP`, `DROP`, and `RESIZE`, breaking 8.Perf.2c/2d precision and S4's gate
* **Location:** Sections 3.6 (lines 193–200, 207–208), 11 (S4 gate, line 766).
* **Evidence:**
  * `spec.md:193-200`:
    ```rust
    pub struct EffectInfo {
        pub effects: Effects,
        /// For READ_HEAP/WRITE_HEAP/DROP/RESIZE: the set of type-graph nodes that may be touched...
        pub touches: Option<TypeSet>,
        pub caps: CapSet,
    }
    ```
  * `spec.md:766` (S4 gate): `byte-identical Wasm (the optimiser decisions must not change: the table must reproduce today's answers...)`
  * `docs/stages/8.Perf/bad-actor-perf2d.md:41`: e.g. `Planner.change` elides a `Sym` retain/release around `call @makeEdit` because `makeEdit`'s `CallGraphDrops` does not drop `Sym` (even though `makeEdit` reads `Sym` and drops other types).
* **Why it matters:** Sharing one `touches` set across `READ_HEAP`, `WRITE_HEAP`, `DROP`, and `RESIZE` means any callee that reads type `A` and drops type `B` (or reads `[f64]` and resizes `[i32]`) merges into `effects = READ_HEAP | DROP`, `touches = {A, B}` — falsely claiming it drops `A` (or resizes `[f64]`). This immediately breaks S4's byte-identity gate, regresses 8.Perf.2c/2d RC elision and cursors, and needlessly kills `InBounds` facts on unrelated array types. `EffectInfo` needs separate type sets per clobber kind (at minimum `drops`, `writes`, `resizes`).

---

### R1-13 — `P2` — Rule `O-4` and `#final` fail to verify the spec's own Example 14.1 (`call_closure` on `OxPend_6.poll`)
* **Location:** Sections 3.7 (line 235), 5.4 (line 391), 8.4 (`O-4`, line 609), 14.1 (lines 962–963, 968–969, 975–978, 991–994).
* **Evidence:**
  * `spec.md:391`: `the Pending fields are #final; the call summary for call_closure of a value loaded from field OxPend_6.poll is the union of the functions some closure.new stores into that field... which in 14.1 is only fetch.5__pollc, whose summary drops OxPend_2 but not OxPend_6`
  * `spec.md:609` (`O-4`): `a call operand that the callee only borrows and that the call can drop (callee summary has DROP on its type) must have its own count, unless it is a borrowed function parameter`
  * `oxiscript/oxiscript-ir/src/type_graph.rs:148, 193-195, 270`: `Ty::Fn(_)` maps to `NodeId::TOP`, and any struct with a `fn` field (including `OxPend_2`) reaches `NodeId::TOP` (which reaches every managed type).
* **Why it matters:** Releasing `OxPend_2` inside `fetch.5__poll` puts `NodeId::TOP` into `fetch.5__pollc`'s drop set, and `%v11` has type `fn() -> i32` (`NodeId::TOP`). Because `O-4` checks `DROP` on **the operand's type** (`TOP`), not on the `#final` container's type (`OxPend_6`), and has no `#final` exception, Example 14.1's v2 pre-split IR (`spec.md:962-963`, etc.) is rejected by `O-4`! Furthermore, even if `O-4` were amended to check the `#final` container's type, any recursive async function (`async function rec(): i32 { await rec(); }`) drops its own `OxPend` type and still requires lowering-emitted `retain`/`release` around `call_closure` (not reflected in 14.1 or S6/S7 fuel/size accounting).

---

### R1-14 — `P2` — `split_async` frame-slot interference across `await` sites is not chordal (misapplies Hack–Grund–Goos [L17] and contradicts `assign_slots`)
* **Location:** Sections 4.4 (lines 311, 318), 5.3 item 2 (line 381).
* **Evidence:**
  * `spec.md:311, 318`: dominance-preorder colouring is optimal because strict-SSA interference graphs are chordal ([L17]), via `assign_slots(f, place, lr, class)`.
  * `spec.md:381`: `Frame slots by colouring (section 4.4 with class = exact Ty...): two values share a frame field if no await site has both live across it.`
  * Counterexample: `%v1, %v2, %v3, %v4` defined in `entry`, followed by a 4-arm `switch` with one `await` per arm: `X_1 = {v1, v4}`, `X_2 = {v1, v2}`, `X_3 = {v2, v3}`, `X_4 = {v3, v4}`.
* **Why it matters:**
  1. Passing CFG `LiveRanges` to `assign_slots` allocates **4** frame slots (all 4 values are live together in `entry`), violating 5.3 item 2's sharing rule.
  2. Building the `await`-site interference graph `G_await` instead yields the chordless 4-cycle `C_4` (in general, arbitrary graphs are realizable via a `switch` with one arm per edge), which is **not chordal** — Hack–Grund–Goos [L17] does not apply, and dominance-order greedy colouring is suboptimal (e.g., order `v1, v2, v4, v3` uses 3 colours instead of 2).

---

### R1-15 — `P2` — `C-1` contradicts `C-2` (`select`), omits `call`/`call_closure` returning `cap`, and `V-TYPE-1` rejects valid OxiScript `Log[]` programs
* **Location:** Sections 8.1 (`V-TYPE-1`, line 572), 8.3 (`C-1`, `C-2`, lines 597–598).
* **Evidence:**
  * `spec.md:597` (`C-1`): `a value of type cap I is defined only as: a function parameter, a block parameter, the result of getfield of a field of type cap I, the captured field of a closure env, or a refine of a cap value`
  * `spec.md:598` (`C-2`): `select between two caps of the same interface is allowed` (contradicts `C-1`).
  * `oxiscript/oxiscript-check/src/typeexpr.rs:305` and `oxiscript/oxiscript-lower/src/types.rs:114-116, 184`: `DefKind::Host` is an ordinary first-class type in OxiScript — valid programs can return `Log` from functions/closures (`function pick(a: Log, b: Log): Log`) and construct `Log[]` arrays (`[log]`).
* **Why it matters:** Under `C-1` and `V-TYPE-1` as written, valid OxiScript programs that return a capability from a helper/closure, use `select` on caps, or store capabilities in an array (`Log[]`) will be rejected by the IR verifier in S1 (breaking corpus compatibility). Note that allowing `cap` in arrays only needs `array.new` (which zero-fills) to reject `cap` element types, just as `verify.rs:1200` already rejects non-null managed references in `array.new` while allowing `array.empty` + `array.push`.

---

### R1-16 — `P2` — `add.nowrap` / `J3` no-overflow fact is missing from `Fact`, grammar 9.1, Section 6.4, and verifier rules; `refine [using g...]` is inconsistent across sections
* **Location:** Sections 3.5 (line 163), 6.1 (lines 430–440), 6.2 (`J3`, line 449), 6.4 (lines 472–479), 8.2 (`V-OP-REFINE`, line 589), 8.6 (`F-1`..`F-7`, lines 632–638), 9.1 (lines 663–668), 14.2 (lines 1114, 1122).
* **Evidence:**
  * `spec.md:1114, 1122`: `%v12: i32!{ge(0)} = add.nowrap %j6, %v11` ... `add.nowrap is not a new instruction: it is the v1 add whose result type is refined ... the backend omits the overflow test because of the fact ... The verifier checks the J3 rule for the refined result type of an add.`
  * `spec.md:430-440` (`enum Fact`) and `spec.md:663-664` (grammar 9.1): no `NoOverflow` fact exists.
  * `spec.md:472-479` (Section 6.4): no row for `add` overflow check elision.
  * `spec.md:638` (`F-7`): `backends rely only on facts carried by the operand's type at the use; there is no side table of facts.`
  * `spec.md:163`: `refine x {facts} [using g...]` vs `spec.md:422, 589, 668, 1099, 1105` (no `using` clause).
* **Why it matters:** Example 14.2 relies on three unspecified verifier/backend mechanisms: (a) allowing `Op::Bin` (not just `refine`/block params) to produce a `Ty::Refined` result, (b) a `J3` rule deriving `ge(0)` on `add x, 1` (Section 6.2 only states no-overflow), and (c) telling the backend `add` cannot overflow without violating `F-7` (either a `NoOverflow` fact or explicit operand rule). Separately, dropping `[using g...]` from `refine` leaves `J3` premise lookup unspecified — without explicit premise operands, searching all dominating facts/length snapshots in a 12,000-statement function can degrade verification to quadratic time.

---

### R1-17 — `P2` — Complexity bounds contradict PG-8 and misstate `slotcheck`'s fixpoint bound; `PG-8` is unchecked after S3
* **Location:** Sections 1.1 (`PG-8`, line 46), 3.6 (line 207), 4.2 (line 259), 4.4 (line 311), 4.6 (line 334), 11 (lines 765–770).
* **Evidence:**
  * `spec.md:46` (`PG-8`): `every new analysis linear or O(n log n) in instructions; no fixpoint without a stated bound`.
  * `spec.md:311`: `the paper bounds it as quadratic, and in practice it costs instructions times live values` (and `spec.md:259`: `Memory is O(blocks x live values)`).
  * `spec.md:207`: SCC fixpoint bounded by `|types| x |bits|` per SCC — omits `oxiscript/oxiscript-ir/src/opt.rs:150` (`SCC_REFRESH_MAX = 64`) and `type_graph.rs:49-51, 136` (`MAX_GRAPH_NODES = 8192`, `MAX_SUMMARY_WORDS = 1 << 21`) that fixed BA-P2c-01.
  * `spec.md:334` (`slotcheck`): `with a fixpoint bounded by the loop depth (the lattice has height 2 per slot)`.
  * `spec.md:765-770`: `PG-8` appears only in S3's gate, never in S4–S8.
* **Why it matters:**
  1. `slotcheck`'s product lattice over `S` slots has height `2 * S`, not `2`; copy/alias propagation of `Conflict` across slots around a loop is not bounded by loop depth (it can take `O(S)` iterations unless an explicit bound or widened join is specified).
  2. Dropping `SCC_REFRESH_MAX` / `MAX_GRAPH_NODES` reopens BA-P2c-01 on large modules.
  3. Checking `PG-8` only at S3 misses the major compile-time additions in S4–S8 (effect table, mandatory Ownership verifier, facts + `F-6` dataflow, IR `split_async`, explicit cancel paths on the `300 awaits` benchmark).

---

### R1-18 — `P2` — S7 gate requires `wasmi` vs `w2c2` on >64-level await chains, which `oxi-native` cannot execute (no scheduler pump)
* **Location:** Sections 10.3 item 2 (line 734), 11 (S7 gate, line 769).
* **Evidence:**
  * `spec.md:734`: `ir2_gen_async: random compositions of await of async callees (shallow and past the 64-level window)... Oracle: transcript and leak check identical between v1 and v2 split, on wasmi and w2c2.`
  * `spec.md:769` (S7 gate): `behaviour differential incl. async generator, wasmi vs w2c2`.
  * `docs/stages/8.4/implementation-f2.md:52`: `` `oxi-native` has no pump. The generated glue never calls `oxi_tick`... complete for a few tasks, **not** for hundreds of children or a chain of more than about 64 awaits (one poll per 64-level segment now). ``
* **Why it matters:** The S7 gate cannot pass as written: any `ir2_gen_async` case that goes past the 64-level await window (or spawns >64 tasks) will stop early on `w2c2` while completing on `wasmi`, unless the native scheduler pump (`oxi_glue_tick`) is built as a prerequisite or the `w2c2` oracle is explicitly scoped to <=64 polls.

---

### R1-19 — `P2` — S6 `compat` print-identity gate contradicts the v2 pre-split form (`defers` stack and value numbering)
* **Location:** Sections 5.2 (line 367), 5.3 (lines 377, 385), 11 (S6 gate, line 768).
* **Evidence:**
  * `spec.md:367` (Section 5.2 pre-split form): lowering emits explicit cancel paths calling static open defers in order; Example 14.1 (`spec.md:949-1001`) has no `AF_f` parameter and no `defers` array.
  * `spec.md:377, 768` (S6 gate): `lowering emits await/cancelled and explicit cancel paths; split_async mode compat in the IR crate ... split output prints identically to today's async_split on every async test program; byte-identical Wasm (PG-1)`.
  * `spec.md:385` (Section 5.3 item 6): `In mode slots the frame's defers stack is removed`.
  * `oxiscript/oxiscript-lower/src/async_split.rs:291, 641-646`: today's `async_split` emits `AF_f.defers`, `array.push`/`array.pop`, `@async.run_defers`, and home field names `h_<name>` derived from v1's `@f__poll(%f0)` value numbering.
* **Why it matters:** If S6's lowering already emits v2 pre-split IR (no `%f0`, no `defers` stack, explicit cancel blocks), `compat` cannot print identically to today's `async_split` (nor would S7 have a `defers` stack left to remove). Conversely, if S6 keeps the `defers` stack and `%f0` frame parameter in the lowering, S6 is not implementing Section 5.2's pre-split form. The S6/S7 boundary and oracle need to be reconciled.

---

### R1-20 — `P2` — Additional gate and oracle defects across S1, S2, S3, and S5
* **Location:** Sections 1.1 (`PG-1`, `PG-2`, `PG-4`..`PG-7`, lines 39–45), 4.3 (line 299), 9.3 (line 696), 10.2 (line 726), 11 (S1, S2, S3, S5, lines 763–767), 12.2 (Risk 1, line 800).
* **Evidence:**
  * **S1 `erase_caps` type merging (`spec.md:763`):** Merging "every type whose declaration becomes identical to an earlier one after erasure" erroneously merges distinct user structs such as `struct A { x: i32 }` and `struct B { x: Log }` that v1 kept separate, shrinking the type-descriptor table and breaking S1's byte-identity oracle in the opposite direction. Only compiler-generated deduplicated types (`Cell_*`, `Nb_*`, `Env_*`) were shared in v1.
  * **S2 gate vs Risk 1 (`spec.md:299, 764` vs `800`):** `peephole.rs` eliminates `set; get` pairs inside single lowered IR instructions and on reused codegen temporaries (`func.rs:685-688, 799-803, 921-924, 936-938, 987-989, 1285-1286, 1402-1405, 1782-1788`). S2's gate (`spec.md:764`) and `PG-1` (`spec.md:39`) require byte-identity without `peephole.rs`, while Risk 1 (`spec.md:800`) permits falling back to a temporary-only byte pass and relaxing the oracle.
  * **S3 `PG-2` exact fuel formula (`spec.md:40, 726`):** Asserts exact equality `fuel_v1 - fuel_v2 == sum(ceil(locals_v1/8) - ceil(locals_v2/8))`. In `oxiscript/oxiscript-wasm/src/meter.rs:441-444, 480`, functions with bulk ops (`array.const`, etc.) add `+2` to `declared` before `div_ceil(8)` — so when `locals_v1 = 7, locals_v2 = 6`, `ceil(7/8)-ceil(6/8) = 0` while `meter.rs` changes by `ceil(9/8)-ceil(8/8) = 1`. (That is why `docs/stages/8.2b/frames-f1.md:20` bounded the difference by `ceil(removed/8) + 1`.)
  * **Slice misnumbering (`spec.md:42-45, 696, 767`):** Table 1.1 assigns async goals `PG-4`..`PG-7` to `S5`, whereas Section 11 defines `S5` as "Facts core" and `S7` as "Async optimised". Section 9.3 (`spec.md:696`) also omits `S5` from `oxiscript-wasm` changes despite S5's gate requiring a report of backend checks removed.
* **Why it matters:** Implementers following the gate table literally will hit failing or contradictory oracles on S1, S2, S3, and S5.

---

### R1-21 — `P3` — Minor factual errors, typos, and stale references
* **Location:** Header (line 3), Sections 3.2 (line 110), 3.4 (line 137), 4.2 (line 257), 6.1/6.4 (lines 433, 474), 9.2 (line 687), 12.2 (line 803).
* **Evidence:**
  * **Broken roadmap link / missing D-65 (`spec.md:3`):** Links `[8.IR2](../../roadmap/oxiscript.md#s-8-ir2)` and cites `D-65`, but `docs/roadmap/oxiscript.md` in this worktree ends at `D-64` (line 155) and has no `#s-8-ir2` anchor.
  * **Wrong counts (`spec.md:110, 137`):** Line 110 says "v2 adds three type forms" then adds two (`Cap`, `Refined`); line 137 says "v2 adds one [terminator]" then adds two (`Await`, `Cancelled`).
  * **Brandner et al. [L13] traversal direction (`spec.md:257`):** "a backward pass over a postorder of the CFG without back edges" — reversing a postorder yields reverse postorder (top-down); Pass 1 of [L13] is a **postorder** traversal (bottom-up: successors before predecessors) propagating liveness backward.
  * **False claim about class `deinit` (`spec.md:803`):** Claims "Programs observe destruction only through `deinit` of classes", but `oxiscript-syntax`/`oxiscript-check`/`oxiscript-lower` have no automatic class `deinit` destructor invoked by `oxi_release` (only explicit `.deinit()` methods on `oxi-bindgen` handle classes, `docs/oxiscript/grammar.md:209`, and planned 8.Capsule part 2 resources, `docs/roadmap/oxiscript.md:153`).
  * **`upgrade_caps` on `host.oxir` (`spec.md:687`):** States `upgrade_caps` "retypes the parameters of `main`", which misses exported functions `@read(%state: i32, ...)` and `@watch(%state: i32, ...)` in the spec's own cited example `oxiscript/oxiscript-ir/tests/programs/host.oxir:43, 63`.
  * **`InBounds` on `str` (`spec.md:433` vs `449, 474, 635, 637`):** `Fact::InBounds` says `array/str value a`, but `J3`, Section 6.4, `F-4`, and `F-6` mention only `array.len`/`array.get`/`array.set` and omit `str.len`/`str.byte`.
* **Why it matters:** Low-severity inaccuracies that cause confusion for implementers and readers, and break doc links.

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R1-01 | P1 | 3.2, 8.1 (V-TYPE-1), 8.3 (C-1..C-2) | Capability forgery via `alloc` + `getfield` on uninitialised `cap` struct fields (and conflict with `AF_f` slots) |
| R1-02 | P1 | 3.5, 8.2 (V-OP-TAKE) | `getfield.take` on non-nullable fields nullifies shared objects (`rc >= 2`) -> silent low-memory access / C UB; union-variant trapability misstated |
| R1-03 | P1 | 6.2 (J2), 6.3, 8.6 (F-2/F-5/F-6), 11 (S5/S8) | `Unique` unsoundness: missing `CALL`/escape kills, `is_unique`–`br_if` gap in F-2, `str.const` in J2, S5 before F-6 kills in S8 |
| R1-04 | P1 | 6.2 (J1b), 8.6 (F-1/F-6), 14.2 | `J1b` omits F-6 availability check on incoming branch edges -> OOB access / `Unique` forgery across loops; 14.2 violates V-TYPE-3 |
| R1-05 | P1 | 3.2, 6.1, 8.1 (V-TYPE-2), 8.2, 14.1 | `Ty::Refined` placement unrestricted and `ValueId`-in-`Fact` unchecked/un-renumbered -> verifier panic, stale `ValueId`s, cross-fn facts |
| R1-06 | P1 | 6.5 | Trap anticipation traps spuriously on empty loops (`lo >= n`) and changes trap kinds / skips host calls for hazards after the access |
| R1-07 | P1 | 3.6, 8.4 (O-2/O-3) | Cycle-closing `array.push` (and `clone`, `array.pop`, `is_unique`) missing from effect table's R2/cursor clobber rules |
| R1-08 | P1 | 5.2, 8.5, 14.1 | Pre-split `#async(R)` function signature (`-> i32`) contradicts `call @fetch.5 -> ref OxPend_6` (`V-STRUCT-1` violation) |
| R1-09 | P1 | 5.2, 5.3, 8.5 (A-2/A-7), 14.1 | `split_async` mode `slots` broken for `c >= 2` (every `scope`/`tryScope`), alias classes, managed params, `hpre` `cap`/`Refined` placeholders, `str.const` under A-2 |
| R1-10 | P1 | 7.2, 8.5 (V-ASYNC-2), 9.1, 14.1 | `V-ASYNC-2` self-attested `#uncharged` list is a fuel-bypass hole, omits `hpre*`/`edge*`, and contradicts block-vs-function attr grammar |
| R1-11 | P1 | 7.3, 11 (S8) | Flat `(block_cost, edge_cost)` map cannot match `meter.rs` on IR blocks with internal Wasm branches (`ArrayPush`, signed `Div.Wrap`, `trap_if`, `CallClass::Free`, `has_bulk`) |
| R1-12 | P2 | 3.6, 11 (S4) | Single `EffectInfo::touches` set conflates `READ_HEAP`/`WRITE_HEAP`/`DROP`/`RESIZE`, breaking 8.Perf.2c/2d precision and S4 byte-identity |
| R1-13 | P2 | 3.7, 5.4, 8.4 (O-4), 14.1 | `O-4` checks operand type (`fn` = `TOP`), not `#final` container, so Example 14.1's v2 pre-split IR fails `O-4` |
| R1-14 | P2 | 4.4, 5.3 | `await`-site frame-slot interference graph is not chordal (`C_4` counterexample), misapplying [L17] and contradicting `assign_slots` |
| R1-15 | P2 | 8.1 (V-TYPE-1), 8.3 (C-1/C-2) | `C-1` omits `select` (contradicting `C-2`) and `call`/`call_closure` returning `cap`; `V-TYPE-1` rejects valid `Log[]` programs |
| R1-16 | P2 | 3.5, 6.1–6.4, 8.2, 8.6, 9.1, 14.2 | `add.nowrap` / `NoOverflow` fact missing from `Fact`/grammar/6.4/verifier; `refine [using g...]` inconsistent across sections |
| R1-17 | P2 | 1.1 (PG-8), 3.6, 4.2, 4.4, 4.6, 11 | Quadratic analyses & missing BA-P2c-01 caps contradict PG-8; `slotcheck` fixpoint bound wrong (`2*S`, not loop depth); PG-8 unchecked after S3 |
| R1-18 | P2 | 10.3, 11 (S7) | S7 `w2c2` differential on >64-level await chains cannot pass because `oxi-native` has no scheduler pump (`implementation-f2.md:52`) |
| R1-19 | P2 | 5.2, 5.3, 11 (S6) | S6 `compat` print-identity gate contradicts v2 pre-split form (`defers` stack and value numbering) |
| R1-20 | P2 | 1.1, 4.3, 9.3, 10.2, 11, 12.2 | S1 `erase_caps` merges distinct user structs; S2 gate vs Risk 1 fallback; S3 `PG-2` off-by-1 on `has_bulk`; Table 1.1 `PG-4`..`PG-7` say `S5` instead of `S7` |
| R1-21 | P3 | 0, 3.2, 3.4, 4.2, 6.1/6.4, 9.2, 12.2 | Missing D-65/`#s-8-ir2` in roadmap; "three type forms"/"one terminator" typos; [L13] postorder direction; non-existent class `deinit` hook; `upgrade_caps` on `host.oxir`; `str` omitted from `InBounds` rules |

**Counts:** P1 = 11, P2 = 9, P3 = 1 (Total: 21 findings).
