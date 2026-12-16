# 8.IR2 OxiIR v2 Specification — Independent BAD ACTOR Review (Round 12)

Reviewer: Gemini 4 Neon (independent BAD ACTOR).
Target: `docs/stages/8.IR2/spec.md` (r12, 2026-12-13) and `docs/stages/8.IR2/response-r11.md`.
Scope: final check — verify `R11-01` and `R11-02` are resolved as `response-r11.md` claims, check that no rule, gate, example or slice still depends on the removed `slots` parts, and perform a last full pass for `P1`/`P2` issues only.

---

## Round 11 Fix Audit

* **`R11-01` and `R11-02` (`slots` mode deferred):** **Verified moved out of 8.IR2.** Section 5.6 (`spec.md:436-438`) defers `slots`, `getfield.take`, `setfield.swap`, `PG-5`, and `PG-6` with a gate explicitly naming `R11-01` and `R11-02` as regression tests; `getfield.take`, `setfield.swap`, `V-OP-TAKE`/`V-OP-SWAP`, and `O-5` are removed from Sections 3.5, 3.6, 8.2, 8.4, and 9.1; `PG-5`/`PG-6` are marked deferred (`spec.md:43-44`) and `PG-7` is restated (`spec.md:45`).
* **Residual dependencies and newly exposed defects in Section 5.3:** Five issues remain (`3 P1`, `2 P2`):
  * Three `P1` defects in the rewritten Section 5.3 (reproducing A3/F2 homing from the pre-split IR): `store_home` is specified as moving owned counts without `retain` (**R12-01**), `@f__cancel` executes A-6 `release`s after `park` has already surrendered those counts (**R12-02**), and `own` managed parameters (`A-7`) plus an owned-local `defers` array (`5.3 item 3`) contradict either memory safety or S6's fuel gate under unchanged homing (**R12-03**).
  * Two `P2` leftovers from the removed `slots` mode: top-level gates `SG-3`, `SG-6`, Section 3.7, and `Q-IR2-3`/`Q-IR2-8` still mandate Ownership verification on split-generated poll/cancel bodies (**R12-04**), and worked example 14.1, Section 4.4, Section 0, and rule `A-10` still rely on removed `slots` mechanisms (**R12-05**).

---

## Findings

### R12-01 — `P1` — `5.3 item 2` specifies `store_home` as moving owned counts without `retain`, causing a use-after-free / double-free on every owned homed value
* **Location:** Section 5.3 item 2 (`spec.md:408`).
* **Evidence:**
  * `spec.md:408`:
    > 2. **Homing, unchanged.** Every value live into the resume or cancel target of an `await` gets a frame field `h_<value>`, written right after its definition (the field holds a reference of its own: **an owned definition moves its count there, a borrowed one is retained first**) and loaded at every use; ... The static owned counts of the pre-split function at each park are surrendered (`release`) before parking and re-acquired (`retain`) at resume, exactly as today's `owned_counts_at_parks` does.
  * `oxiscript/oxiscript-lower/src/async_split.rs:712-718`:
    ```rust
    // the field always holds a reference of its own: the source program's retains and releases of `v` are kept
    // (applied to the loaded value), so reference counts, and with them copy-on-write, are those of the
    // unsplit program plus one
    let _ = owned;
    if managed {
        self.push(insts, Op::Retain { val: v }, &[]);
    }
    ```
  * The spec's own v1 listing in Section 14.1 (`spec.md:922-926, 937-940`) shows v1 emitting `retain %v2` and `retain %v7` for owned `alloc` and `call` definitions right before storing them into `AF_main_1.h_v2` and `AF_main_1.h_v7`.
* **Why it matters:** Because `split_async` keeps the pre-split body's own `release` instructions and also surrenders static owned counts (`release`) at every `park`, the frame field's reference must be an *extra* reference (`+1`) for every managed homed value, owned and borrowed alike. Implementing `spec.md:408` as written (moving an owned definition's single count into `h_<value>` without `retain`, copied from the stale doc-comment at `async_split.rs:15-16, 703-704`) leaves the object at refcount 1 instead of 2; the first `release` (at `park` surrender or at the normal `release`) frees the object while `AF_f.h_<value>` still points to it, causing a use-after-free on resume/cancel and a double-free when `AF_f` is destroyed.

---

### R12-02 — `P1` — `@f__cancel` running the pre-split `await` cancel target (`5.3 item 4`) double-frees every live owned value after `park` has already surrendered their counts
* **Location:** Section 5.2 (`spec.md:395`), Section 5.3 items 2 & 4 (`spec.md:408, 410`), Section 8.5 (`A-6`, `spec.md:664`), Section 11 (`S6`, `spec.md:806`), Section 14.1 (`spec.md:1036-1046`).
* **Evidence:**
  * `spec.md:395` (`5.2`):
    > In v2 the lowering emits, for each `await`, the cancel target block with exactly what today's generated cancel does for that state: cancel the awaited child ..., cancel the children of the open scopes innermost first, run the open `defer`s innermost first, **release the owned values that are live**, and end in `cancelled`.
  * `spec.md:664` (`A-6`):
    > at `cancelled` all owned counts are 0 (O-1 applied to cancel paths)
  * `spec.md:408` (`5.3 item 2`):
    > The static owned counts of the pre-split function at each park are surrendered (`release`) before parking and re-acquired (`retain`) at resume, exactly as today's `owned_counts_at_parks` does.
  * `spec.md:410` (`5.3 item 4`):
    > 4. **Cancel.** `@f__cancel` dispatches on `state` as today (`-1` and `-2` return at once without writing `state`; for state 0 or a site it writes `state = -2` first, then runs that site's cancel path); the cancel code of each site is taken from the explicit cancel target of its `await` (5.2) instead of the lowering-private site table, and must be the code today's generated cancel runs for that state.
  * `oxiscript/oxiscript-lower/src/async_split.rs:310-312, 396-402, 586-653`: v1's `build_cancel` emits **no** `release` instructions for homed values, because `park` already surrendered the static owned counts and the frame destructor releases the `h_*` fields when `AF_f` is freed.
* **Why it matters:** In pre-split form, `A-6` requires every `cancel_k` block to `release` all owned values live at `await k` (e.g. `spec.md:1041-1045`: `release %v7; release %v10; release %v3; release %v2`). When the task parks at `park_k`, `5.3 item 2` has already surrendered (`release`d) those exact static counts, leaving only the frame's own `h_*` references alive. Executing `cancel_k` in `@f__cancel` with homed loads (without stripping the surrendered-count `release`s or re-acquiring `park_counts[k]` on cancel entry — neither of which `5.3` specifies) drops the frame's own references to 0, causing a use-after-free during `cancel_k` (e.g. if a subsequent `defer` reads a cell or `defers`) and a double-free when `AF_f` is destroyed. Conversely, re-acquiring `park_counts[k]` at cancel entry would emit extra `retain`+`release` pairs that v1's `build_cancel` does not execute, violating both `5.3 item 4` ("must be the code today's generated cancel runs for that state") and S6's fuel gate (`spec.md:806`). Additionally, `state = 0` has no `await` site or explicit cancel target (`A-3`, `spec.md:660`: sites are `1..k`), so "for state 0 or a site ... then runs that site's cancel path" is undefined for `state = 0` (which should only write `state = -2` and return).

---

### R12-03 — `P1` — `own` managed parameters (`A-7`) and owned-local `defers` (`5.3 item 3`) contradict either memory safety (double-free) or S6's fuel gate under unchanged homing
* **Location:** Section 5.2 (`spec.md:395-396`), Section 5.3 items 2–3 (`spec.md:408-409`), Section 8.2 (`V-OP-ASYNCNEW`, `spec.md:628`), Section 8.5 (`A-7`, `spec.md:665`), Section 11 (`S6` gate, `spec.md:806`).
* **Evidence:**
  * `spec.md:396` & `665` (`A-7`): "every managed parameter of a `#async` function is `own`."
  * `spec.md:395` & `409` (`5.3 item 3`): "the `defers` array is an owned local that the body pushes to and pops from, and that the split homes into the frame's `defers` field".
  * `spec.md:806` (`S6` gate): "fuel never higher per call (baseline: the compiler after the 8.4 wave fixes) except the L-1 pairs, counted and reported".
  * v1 behaviour in `oxiscript/oxiscript-lower/src/async_fn.rs:192-207, 396-411`, `async_expr.rs:524-557`, and `async_split.rs:265-294, 706-709`:
    * The starter `@f` retains each managed argument once (`+1`) into `AF_f.p{i}` and allocates `AF_f.defers` once (`+1`); `build_poll` loads both `AF_f.p{i}` and `AF_f.defers` as **borrowed** (static count 0, `owned: false`), and `async_split` marks `p{i}` `prehomed: true`. Thus v1 emits **zero** `retain`/`release` pairs on unmutated managed parameters or on `defers` at entry, park, resume, or `ret`.
* **Why it matters:** In v2 pre-split form, because every managed parameter is `own` (`A-7`) and `%defers` is an owned local (`5.3 item 3`), both enter with static count **1**, so `O-1` requires `@f__body` to emit `release` on both at `ret` (and `cancelled`), and `owned_counts_at_parks` sees count **1** for both at every `await` (pre-split `opt` cannot remove `release` of an `own` parameter or an owned local without breaking `O-1`):
  1. **Managed parameters:** Under today's starter (which places count 1 in `AF_f.p{i}`, matching `V-OP-ASYNCNEW` at `spec.md:628`), if `split_async` keeps v1's `prehomed` without retaining `%p{i}` at `entry0`, then `@f__body`'s `release %p{i}` at `ret` (or `park`'s surrender) frees `AF_f.p{i}`'s sole reference -> **double-free** when `AF_f` is destroyed (even for an async function with no `await`). If `split_async` instead emits `retain %p{i}` at `entry0` (count 2: 1 for `AF_f.p{i}`, 1 for `@f__body`), then every async function with an unmutated managed parameter pays extra `retain`/`release` pairs at entry, exit, and every park/resume -> **higher fuel than v1**, failing S6's fuel gate.
  2. **`defers` local:** Homing owned local `%defers` under `5.3 item 2` adds `retain` on store, `release` at every `park`, `retain` at every `resume`, and `release` at `ret` -> **higher fuel than v1** on every async function with `defer` (including worked example 14.1). Furthermore, `split_async` is an IR-to-IR pass with no lowering-private metadata, yet `5.3 item 3` does not specify how `split_async` distinguishes the `defers` local from any user `[fn() -> void]` local so as to map it to `AF_f.defers`, nor does it prevent a `null_deref` trap if `AF_f.defers` is allocated in `entry0` rather than the starter and `@f__cancel` runs at `state = 0`.

---

### R12-04 — `P2` — Safety gates `SG-3`, `SG-6`, Section 3.7, and `Q-IR2-3`/`Q-IR2-8` still mandate Ownership verification on split-generated poll/cancel bodies, contradicting Section 5.3 and S6
* **Location:** Section 1.2 (`SG-3`, `spec.md:55`; `SG-6`, `spec.md:58`), Section 3.7 (`spec.md:240`), Section 12.1 (`Q-IR2-3`, `spec.md:836`; `Q-IR2-8`, `spec.md:840`).
* **Evidence:**
  * `spec.md:55` (`SG-3`):
    > every function that a pass changed passes the ownership verifier after the pass (in debug builds and tests every function, always); **poll and cancel functions included**
  * `spec.md:58` (`SG-6`):
    > Checked by: verifier rules A-1..A-10 and V-ASYNC-1, **ownership verifier on the split output**
  * `spec.md:240` (Section 3.7):
    > **Producers must emit Ownership-valid IR.** The lowering, every pass and **`split_async`**. In tests and debug builds every function is verified at `Ownership` level after every pass; ... S6 makes it an error **once poll and cancel functions are expressible**
  * `spec.md:836` (`Q-IR2-3`) and `spec.md:840` (`Q-IR2-8`) likewise state without qualification that *every* function passes the mandatory Ownership verifier from S6.
  * Contradicts Section 5.3 (`spec.md:414`) and Section 11 S6 (`spec.md:806`):
    > The Ownership verifier is mandatory (from S6) on the pre-split form, where the RC model holds exactly, and on every function **except the split-generated `#async_poll` and `__cancel` bodies**.
* **Why it matters:** These are leftovers from the removed `slots` mode. As written, S6 cannot satisfy `SG-3`, `SG-6`, or Section 3.7's producer requirement because split-generated `#async_poll` and `__cancel` bodies are deliberately verified by debug homing asserts and differential leak counts rather than by `VerifyLevel::Ownership`.

---

### R12-05 — `P2` — Worked example 14.1, Section 4.4, Section 0, and rule `A-10` still depend on removed `slots`-mode constructs
* **Location:** Section 0 (`spec.md:19`), Section 4.4 (`spec.md:330`), Section 8.5 (`A-10`, `spec.md:662`; `A-8`, `spec.md:666`), Section 14.1 (`spec.md:991, 999, 1032-1033, 1043-1044`).
* **Evidence:**
  1. **Worked example 14.1 (`spec.md:991, 999, 1032-1033, 1043-1044`)** still shows the removed static open-defer set:
     > **v2, pre-split form (proposed, slice S6).** One function, the cancellation path explicit, **the defer static**, no homing:
     > `%v3: fn() -> void = closure.new Env_3 @defer.4(%v2)     ; the one open defer: run directly at block end and on cancel`
     > `call_closure %v3()` (at `join6` and `cancel1`, with no `defers` array, no `array.push`/`array.pop`, and no `async.run_defers`).
     This directly contradicts Section 5.2 (`spec.md:395`), Section 5.3 item 3 (`spec.md:409`), Section 5.6 (`spec.md:438`: "a static open-defer set instead of the `defers` array" is deferred), Section 9.3 (`spec.md:734`), Section 11 S6 (`spec.md:806`), and the immediately following paragraph in 14.1 itself (`spec.md:1057`: "the `defers` array ... produced by `split_async` from the pre-split body").
  2. **Section 4.4 client table (`spec.md:330`) and Section 0 (`spec.md:19`)** still claim `split_async` uses IR slot assignment to share frame fields:
     * `spec.md:330`: "`split_async` (section 5.3) | exact `Ty` of the value (two values share a frame field only if their types are equal, so the frame stays an ordinary typed struct the cycle collector can trace) | a frame field"
     * `spec.md:19`: "Liveness and slot assignment in the IR (section 4), shared by the Wasm backend (Wasm locals), the async split (frame fields) and any later backend."
     This contradicts Section 5.3 (`spec.md:408`, one `h_<value>` field per homed value, no sharing) and Section 5.6 (`spec.md:438`, frame-field sharing deferred).
  3. **Section 8.5 rules `A-10` (`spec.md:662`) and `A-8` (`spec.md:666`)**:
     * `A-10`: "the `resume` and `cancel` targets of an `await` carry no block arguments (values reach them through liveness; **the split adds the block parameters it needs, 5.3 1b**), so **`X_k`** is exactly the live-in sets of the two targets (R3-07)" — cites deleted subsection `5.3 1b`, undefined symbol `X_k`, and removed SSA-reconstruction block parameters.
     * `A-8`: cites `(5.3 item 4)` (now **Cancel** instead of **Loops**, item 5 at `spec.md:411`).
* **Why it matters:** Implementers use Sections 4.4, 8.5, and worked example 14.1 as the concrete contract for S3 and S6; leaving removed `slots`-mode frame sharing, static-defer IR, and `5.3 1b` references in the spec creates direct internal contradictions with Section 5.3 and S6.

---

## Summary Table

| Id | Severity | Spec Location | Short Description |
|---|---|---|---|
| R12-01 | P1 | 5.3 item 2 (`spec.md:408`) | `store_home` is specified as moving owned counts without `retain`, contradicting `async_split.rs:712-718` and causing a use-after-free / double-free on every owned homed value |
| R12-02 | P1 | 5.2, 5.3 (2, 4), 8.5 (`A-6`), 11 (`S6`), 14.1 | `@f__cancel` runs explicit pre-split `cancel_k` blocks (which `release` all live owned values per `A-6`) after `park` already surrendered those counts, double-freeing every live owned value on cancel (and `state = 0` has no site cancel path) |
| R12-03 | P1 | 5.2, 5.3 (2–3), 8.2, 8.5 (`A-7`), 11 (`S6`) | `own` managed parameters (`A-7`) and owned-local `defers` (`5.3 item 3`) under unchanged homing cause either double-free or extra `retain`/`release` pairs that violate S6's fuel gate, and `split_async` has no IR rule to identify `AF_f.defers` |
| R12-04 | P2 | 1.2 (`SG-3`, `SG-6`), 3.7, 12.1 (`Q-IR2-3`, `Q-IR2-8`) | Top-level gates and Section 3.7 still mandate Ownership verification on split-generated poll/cancel bodies, contradicting 5.3 and S6 |
| R12-05 | P2 | 0, 4.4, 8.5 (`A-10`, `A-8`), 14.1 | Worked example 14.1 (static defer), Section 4.4 / 0 (frame-field slot sharing), and `A-10` (`5.3 1b`, `X_k`, block parameters) still depend on removed `slots`-mode parts |

**Counts:** P1 = 3, P2 = 2, P3 = 0 (Total: 5 findings).
