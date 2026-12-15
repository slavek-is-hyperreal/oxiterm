# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 6)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r6, 2026-12-13) and `docs/stages/8.IR2/response-r5.md`.
Scope: verification of all 4 Round 5 fixes (in particular soundness and coverage of unified `O-4b` against `oxiscript-lower` async thunks), and audit of the strengthened `O-1`/`O-2` borrow rules against the full `oxiscript-lower` corpus.
Severity discipline: `P1` strictly for unsoundness or a gate that cannot pass; `P2` for a real inconsistency or gap; `P3` for minor wording/cross-reference issues.

---

## Round 5 Fix Audit

All 4 Round 5 findings were checked against `spec.md` r6 and the repository:

* **Verified fixed:**
  * **R5-01 (`O-4b` generalised for every use):** Verified in `3.7` (line 246), `5.4` (line 418), `8.4` (`O-2`, `O-4b`, lines 644, 647). Checked against `oxiscript/oxiscript-lower/src/async_types.rs:357-497` (`async.root_poll`, `async.root_cancel`, `async.spawn_poll`, `async.spawn_cancel`, `async.cancel_children`, `async.cancel_task`, `async.run_defers`), `async_fn.rs:251-424` (`pollc`, `drvpoll`, `drvcancel`, `cancelc`, `takec`, starter), `async_rt.rs:107-207` (`op_done`), and `async_expr.rs:388-437` (`scope_await`).
    * **Soundness:** Sound. Every `#final` field is written at most once per object in the allocating block before any other use (`V-ATTR-3`, line 615) or by `closure.new`, so `#final` chains are immutable DAGs; requiring the root to be a borrowed function parameter or have `c >= 1` (`c >= k + 1` at a call consuming it `k` times) ensures the root stays live across the use, and `O-1` still requires `c >= 1` for every consuming use (so covered values with `c = 0` cannot be consumed). In `opt.rs:880-924`, owned branch arguments are consumed before `borrow` branch arguments are checked, so a branch cannot simultaneously consume a root's last count and pass a covered value to a `borrow` block parameter.
    * **Coverage:** Accepts `async.spawn_poll` (`p`, `tc`, `sc` across `call_closure` and `oxi_sched_wake`), `async.root_poll`, `async.spawn_cancel`, `async.root_cancel`, `op_done`, and `scope_await`'s `children` argument to `async.cancel_children`.
    * Minor post-split wording leftovers in `A-2`, `A-4`, and `O-4b` are recorded as **R6-03**.
    * **New gate-blocking defects exposed by auditing the strengthened `O-1`/`O-2` against non-`#final` loads in `oxiscript-lower`:** see **R6-01** and **R6-02**.
  * **R5-02 (`V-TYPE-2` `int_fits` on constant fact operands):** Verified in `V-TYPE-2` (line 606). Every constant operand of an integer fact must satisfy `int_fits(base(T), c)`, and `ValueId` comparison operands match `base(T)`. `J0`, `J3`, and `F-9` are now sound across all signed and unsigned integer widths (`i8`..`i64`, `u8`..`u64`).
  * **R5-03 (Handle-0 runtime fix and tests):** Verified in `SG-5` (line 57), `3.2` (line 128), `9.3` (line 737), and `S1` (line 803). Checked against `oxiscript/oxiscript-runtime/src/handle.rs:60-135`: `decode` rejecting `h == 0` before XOR, `insert` bumping `e.generation = (e.generation + 1) & GEN_MASK` when `encode == 0` (guaranteed nonzero since `(g + 1) & 0x7FFF != g & 0x7FFF`), deterministic collision tests for fresh and reused slots, opacity assertion, and `9.3` `oxiscript-runtime` row all align.
  * **R5-04 (all 5 minor post-r4 leftovers):** Verified fixed in `4.3` (lines 306–308), `4.6` (line 349), `V-TYPE-1` (line 605), `V-OP-TAKE` (line 621), `V-OP-CAPNONE` (line 628), `S6` (line 808), and `14.1` (line 1087).

---

## Findings

### R6-01 — `P1` — `O-2` invalidates non-`#final` loads on `is_unique`, rejecting `oxiscript-lower/src/place.rs::cow_with` on every copy-on-write struct write in the corpus (breaks S4 PG-1 and S6 mandatory Ownership)
* **Location:** Sections 3.6 (line 216), 3.7 (line 235), 8.4 (`O-1`, `O-2`, lines 643–644), 11 (`S4`, `S6`, lines 806, 808).
* **Evidence:**
  * `spec.md:643` (`O-1`): `every use of a managed value, including retain and non-consuming uses, requires it to be alive: c >= 1, or a borrowed function parameter, or protected under O-2/O-4b, or an immortal root`
  * `spec.md:644` (`O-2`): `borrowed values (getfield, array.get, global.get, borrow block parameters) that are not covered by O-4b are used only while protected: no intervening operation whose clobbers set (3.6) can reach the borrowed object's type or that writes the field it was read from, no is_unique on its type or on a fn (the v1 invalidates_borrow rule), and no await (P).`
  * `oxiscript/oxiscript-ir/src/opt.rs:648-660`: `invalidates_borrow(Op::IsUnique { obj }, xty)` returns `true` whenever `strip_opt(ty(obj)) == strip_opt(xty)`.
  * `oxiscript/oxiscript-lower/src/place.rs:367-409, 473-500` (`place_unique` / `cow_with`), emitted for every field write to a `struct` stored in a `class` field, array element, global, or closure `Cell`:
    ```rust
    // place.rs:399 (or 368 cell/cap, 372 global, 382 struct/class field):
    let cur = self.fb.emit1(Op::ArrayGet { arr: *arr, idx: *idx }, ety.clone()); // borrowed, NOT #final, c(cur) == 0
    // place.rs:484 (inside cow_with):
    let u = self.fb.emit1(Op::IsUnique { obj: cur }, It::Bool);                  // O-2 kills `cur`!
    ...
    self.fb.term(Terminator::BrIf { cond: u, then: tgt(ok, &[]), els: tgt(copy, &[]) });
    self.start_block(copy);
    let c = self.fb.emit1(Op::Clone { obj: cur }, ty.clone());                   // place.rs:493: NON-CONSUMING USE OF DEAD `cur`!
    ```
  * Real corpus tests exercising this exact IR (`spec.md:33` defines corpus to include all `oxiscript-lower` tests): `oxiscript/oxiscript-lower/tests/programs_managed.rs:146, 152` (`cs[1].n = 7; ps[i].x += 0.5;`), `bad_actor_8l.rs:166-188`, `bad_actor_8l_fuzz.rs:236`, `bad_actor_s5_r1b.rs:170, 182`, `bad_actor_8l_robust.rs:119`.
  * Why v1 accepted it: v1 `opt.rs:761-785, 811` only tracked non-cursor borrows when `has_cursors` was true and only enforced `is_alive` on `is_block_param_borrowed` (cursors) and `Call`/`CallClosure` arguments. `docs/stages/8.Perf/bad-actor-perf2d.md:100` explains why `is_unique` was in `invalidates_borrow`: `"A struct cursor could make is_unique answer 'unique' where opt 0 sees a shared value. The model invalidates the cursor at is_unique of its type..."`
* **Why it matters:** `is_unique` (`oxiscript-rc/src/wasm.rs:525`) only reads an object's header refcount; it never frees or mutates any object. Invalidating borrows on `is_unique` is a **refcount-preservation rule for cursor inference (`O-3`) and RC elision R3 (`opt.rs:1644`)**, NOT an object-aliveness rule for `getfield`/`array.get`/`global.get`. Because `O-2` currently includes `no is_unique` for all non-`#final` loads:
  1. In **S4** (`spec.md:806`), every corpus function containing `cow_with` (all of which v1 optimised) fails `O-1`/`O-2` at `clone cur` (`place.rs:493`) and becomes newly skipped, so `opt` stops optimising them — breaking S4's byte-identical Wasm gate (PG-1);
  2. In **S6** (`spec.md:808`), once Ownership verification becomes mandatory (no skip), every such valid program fails to compile with an internal error.
  **Required fix:** Restrict `is_unique` (`UNIQUE_TEST`) invalidation to `O-3` (`borrow` block parameters / cursors) and RC elision R3; remove `no is_unique` from `O-2`'s aliveness rule for ordinary `getfield`/`array.get`/`global.get` loads.

---

### R6-02 — `P1` — `Op::Clone` in `clobbers = ALL` (and `setfield` on recursive structs) kills borrowed `pv` across `cow_with` in `place.rs:375-397`, rejecting nested-struct corpus tests in S4 and S6
* **Location:** Sections 3.6 (line 216), 8.4 (`O-1`, `O-2`, lines 643–644), 11 (`S4`, `S6`, lines 806, 808).
* **Evidence:**
  * `spec.md:216` (`3.6`): `v1 answers "can this op invalidate a borrow of type X" with Model::dangerous plus invalidates_borrow [R opt.rs around the dangerous match]: ... every call_closure, intrinsic, clone, load, store` (`oxiscript/oxiscript-ir/src/opt.rs:614`: `Op::Clone { .. } => true`).
  * `spec.md:806` (`S4`): requires BOTH `aliveness (O-1) on every managed operand and the O-2 protection rule on every load`, AND `byte-identical Wasm ... the clobbers set must reproduce Model::dangerous + invalidates_borrow exactly, including ... clone`.
  * `oxiscript/oxiscript-lower/src/place.rs:375-397, 492-499` (`place_unique` for `Place::Field`, emitted for every 2+ level nested struct write through a mutable container, e.g. `c.ps[0].i.v = 7` in `bad_actor_8l.rs:168`, `c.b.a.x = 2` in `bad_actor_8l.rs:183`, `a.c.c...c.v = 5` in `bad_actor_8l_robust.rs:119`):
    ```rust
    let pv = self.parent_write(parent)?; // place.rs:376: BORROWED `array.get` or non-#final `getfield` from outer cow_with's reload()!
    let cur = self.fb.emit1(Op::GetField { field: fr.clone(), obj: pv }, fty.clone()); // place.rs:382
    self.cow_with(
        cur,
        move |fx| Some(fx.fb.emit1(Op::GetField { field: fr2.clone(), obj: pv }, ft2.clone())), // place.rs:386 (in cow_ok)
        move |fx, c| {
            fx.fb.emit0(Op::SetField { field: fr3.clone(), obj: pv, val: c, init: false });     // place.rs:388 (in cow_copy)
            Some(())
        },
    )
    ```
    In `cow_copy`, `place.rs:493` executes `c = clone cur` (`clobbers = ALL`), which **kills `pv` under `O-2`**, immediately before line 388 (`setfield Outer.q pv, c`) and line 386 (`getfield Outer.q pv` in `cow_ok`).
  * Real runtime implementation in `oxiscript/oxiscript-rc/src/rt.rs:1945-1974`: `clone_obj` only allocates a copy, copies payload bytes, and retains child references — it **never** releases or drops any object.
  * Additionally, for a **recursive** struct (`struct N { c: N | null; v: i32; }` with `b.n.c.v = 1`), `setfield N.c pv, c` (`place.rs:388`) has `clobbers` reaching `N` (`pv`'s type), so even after removing `clone` from `O-2` clobbers, `setfield` still kills `pv` before `cow_ok`'s `getfield N.c pv` (`place.rs:386, 498`).
* **Why it matters:** Even after fixing **R6-01**, `S4` (`spec.md:806`) cannot satisfy both of its stated requirements simultaneously on `bad_actor_8l.rs:158-190` and `bad_actor_8l_robust.rs:111-121`: keeping `clone` in `clobbers = ALL` causes `O-2` to kill `pv` at `place.rs:493`, turning functions that v1 optimised into newly-skipped functions in S4 (breaking PG-1 byte identity) and hard compiler errors in S6. And for recursive nested struct writes, `place.rs:375-397` itself needs a lowering fix (e.g. retaining `pv` across `cow_with` or avoiding the `pv` reload in `cow_ok`) before S6 makes Ownership mandatory — which changes IR/Wasm and therefore cannot be forced into S4's byte-identical gate.
  **Required fix:**
  1. Separate `Op::Clone` (which never drops, `rt.rs:1945`) out of `O-2` borrow invalidation (either remove `clone` from `clobbers` with a documented S4 diff if it ever changes an `opt` decision, or keep `clone` only in the `opt` legacy barrier during S4 if byte identity needs it);
  2. Explicitly schedule the `place.rs:375-397` lowering fix (for recursive nested struct writes where `setfield` clobbers `pv`'s type before `cow_ok`'s reload) before S6 turns Ownership skips into errors (and note how S4 handles any such function under its byte-identity gate).

---

### R6-03 — `P3` — Minor `O-2`/`O-4b` cross-reference wording leftovers in `A-2`, `A-4`, and `O-4b`
* **Location:** Sections 8.4 (`O-4b`, line 647) and 8.5 (`A-2`, `A-4`, lines 657, 659).
* **Evidence:**
  1. `spec.md:644` (`O-2`) now explicitly excludes `O-4b`-covered values (`borrowed values (...) that are not covered by O-4b`), but `A-2` (`spec.md:657`) still writes `no borrowed value (O-2 class, borrow block parameters included) is live across an await` and `A-4` (`spec.md:659`) still writes `alive at the await in the sense of O-1/O-2` (should name `O-2/O-4b` in both, matching `O-4b`'s own statement `no await lies between the load and the use (P; A-2 forbids it anyway)`).
  2. `spec.md:647` (`O-4b`) lists `(a non-consuming use, retain, a field read or write through it, a call argument)` — writing `a borrowed call argument` makes clear it does not waive `O-1`'s `c >= 1` requirement for `own` call arguments.
* **Why it matters:** Minor cross-reference cleanup after R5-01's refactor of `O-2`/`O-4b`.

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R6-01 | P1 | 3.6, 3.7, 8.4 (O-1/O-2), 11 (S4, S6) | `O-2` invalidates non-`#final` loads on `is_unique`, rejecting `oxiscript-lower/src/place.rs::cow_with` (`is_unique cur` -> `clone cur`) on every copy-on-write struct write in the corpus (breaks S4 PG-1 and S6 mandatory Ownership) |
| R6-02 | P1 | 3.6, 8.4 (O-1/O-2), 11 (S4, S6) | `Op::Clone` in `clobbers = ALL` (and `setfield` on recursive structs) kills borrowed `pv` across `cow_with` in `place.rs:375-397`, rejecting nested-struct corpus tests (`bad_actor_8l.rs:168, 183`, `bad_actor_8l_robust.rs:119`) in S4 and S6 |
| R6-03 | P3 | 8.4 (O-4b), 8.5 (A-2, A-4) | Minor `O-2`/`O-4b` cross-reference leftovers (`A-2`/`A-4` omit `O-4b`; `O-4b` says `a call argument` instead of `a borrowed call argument`) |

**Counts:** P1 = 2, P2 = 0, P3 = 1 (Total: 3 findings).
