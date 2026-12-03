# OxiScript optimisation survey: where the time goes and what to do about it (input to 8.Perf slice 2+)

Written 2026-12-02 for the owner's request "find where and how to speed OxiScript up, grounded in mathematics and computer science, including academic results that are not widely deployed yet". English, plain language; every term is explained the first time it is used. It builds on, and does not repeat, [oxiscript-memory-performance.md](oxiscript-memory-performance.md) with its [verification ledger](oxiscript-memory-performance-verification.md), [oxiscript-text-json-perf.md](oxiscript-text-json-perf.md) (D-47), [oxiscript-laws.md](oxiscript-laws.md) (D-49) and `docs/stages/8.Perf/implementation.md`.

**Evidence tags.** `[R]` repository fact (code, IR, a measurement in this repo or made for this note with the repo's own runtime); `[S]` bibliographic record and abstract checked for this note (a search-result record, a programme page or a publisher page; the full text was opened only where the row says so); `[L]` verified earlier in the memory-performance ledger and reused; `[U]` not verified here (cited from memory, check before quoting); `[Sch]` record and abstract seen on Google Scholar in the owner's browser on 2026-12-02 and relayed by the lead (no full text read here); `[S: full text read]` the whole paper was read for this note (the owner fetched the PDFs from his library on 2026-12-03; section 4.8 has what each one changed); `[P]` our proposal or estimate. **No literature speed-up is used as our expected gain**: the previous memory report got 13 of 114 claims wrong, mostly by doing that. Every gain in section 7 is derived from our own IR and our own per-operation fuel, and marked `[P]`.

---

## 0. Summary

1. **The AWFY gap is reference-counting traffic, not allocation, on half of the "allocation-heavy" rows.** List (23x slower than Node on w2c2) allocates 31 objects per iteration; Towers (6.7x) allocates 14. Their time goes into `retain`/`release` calls on pointer walks (`x = x.next`). Storage and Havlak are the real allocation rows; Richards and DeltaBlue mix RC with closures; CD allocates small immutable vector objects. Section 2 has the per-benchmark classification. [R]
2. **8.Perf slice 1 removes almost nothing on the AWFY class code**: 0% of static retain/release on List, Towers and Storage, 1.6-9% on the larger ports, against 33.9% on the corpus. The reason is rule R5 in `oxiscript_ir::opt` (keep every pair whose type is not a scalar-only struct), which was added because the out-of-memory cycle collection became flaky when candidates disappeared. Every AWFY class has a managed field, so R5 blocks them all. [R]
3. **The cycle collector is not the cost**: on List, Towers, Storage and Richards the collector ran 0 times; the candidate buffer holds 0-31 objects. The cost is the RC operations themselves: every `retain` is a runtime call, and every non-final `release` of a cycle-capable object goes through the cold `release_rc_ne_1` path, which calls `buffer_purple` to recolour the object (the `retain` before it had turned it black) and checks the destruction queue. [R] **Measured for this note: removing the retain/release instructions of the one walk loop in List (`isShorterThan`, where they are provably unnecessary: borrowed parameters, nothing in the loop can drop anything) cuts List's fuel from 16.27 M to 1.22 M per iteration (-92.5%), same result, zero leaked objects.** [R]
4. **The best-fitting literature is recent and mostly from the Koka/Lean/Roc line**: borrow inference with lifetimes (Brandon et al., OOPSLA 2026 [S]), Perceus [L] and frame-limited reuse [S], Nim's cursor inference [S]. Our closed world (every type known, monomorphised) allows one thing those papers do not use: **type-graph reachability** ("releasing a `TowersDisk` can never free a `Towers.piles` array") to prove borrows safe across stores and calls. [P]
5. **Ranked plan (section 7)**: (1) native build flags and LTO, near free; (2) fix the OOM collector's dependence on candidates, then relax R5; (3) type-reachability refinement of the elision rules; (4) loop-carried borrows ("cursors"); (5) a small-function IR inliner; (6) allocation fast path and one-block arrays (already slice 2); (7) escape analysis and scalar replacement of small objects and COW structs; (8) bounds-check elimination; then Perceus-style reuse, closure specialisation and the 8.Lab cards (e-graphs with laws, a copy-and-patch tier, frozen-region RC). Expected effect `[P]` (w2c2 wall time, items 1-7 together): List 3-8x faster (from 23x of Node to roughly 3-8x), Towers 1.6-2.5x, Havlak 2-3x, Richards 1.4-2x, CD 1.5-2x, Storage 1.3-2x, numeric rows 0-10%. On wasmi the RC items gain more (List fuel -92% measured for the walk loop alone).
6. **What not to do** (section 8): Wasm GC (P-7), biased RC (no threads), deferred/coalesced RC and LXR-style collectors (they need stack maps and raise peak memory), fast-math without law evidence, executor-specific fuel tables, nondeterministic optimisation search or learned heuristics inside the compiler, unchecked w2c2 for untrusted code.

---

## 1. Inputs and what they can say

* **AWFY smoke run** (GitHub run of 2026-12-02, 2 invocations x 3 iterations, opt 1; *indicative only*, not publishable): compiled OxiScript via w2c2 is at Node's level on numeric loops (Mandelbrot 1.0x, Sieve 0.9x, Permute 1.07x, Queens 1.6x) and 3-23x slower on object code (List 23x, Richards 8.2x, Storage 8.2x, Havlak 8.0x, Towers 6.7x, CD 3.3x, Bounce 2.9x, Json 2.9x, DeltaBlue 1.8x). wasmi is 30-130x slower than Node. wasmi without fuel is between 3.6% slower (DeltaBlue) and 13.5% faster (Mandelbrot) than with it, per row; at 2 x 3 samples that spread is mostly noise, so it does not settle D-50's 3% threshold yet. [R]
* **8.Perf results 2026-12-01** (30 x 10 per cell, opt 0 vs opt 1, same machine): slice 1 gave +7 to +55% on wasmi and +17 to +36% on compiled paths where it targeted the code (Map/Set, templates, tree); numeric loops unchanged. [R]
* **AWFY port findings** (`docs/stages/8.Bench/awfy-findings.md`): no interface values (F-5), so every hierarchy is a class with a `kind` switch or closures; no `===` on type parameters (F-6), so collections are duplicated per element type; self-parent nodes become `parent: N | null` plus an accessor (F-7); `throw` became flags (F-9). These shape what the optimiser sees: **no virtual dispatch exists to devirtualise**, there are many tiny accessor methods, and every node type has a nullable self-typed field. [R]
* **Measurements made for this note** (deterministic, no timing; the repo's own runtime on wasmi; a scratch tool, not committed): fuel of one `run(1)` call at opt 0 and opt 1, and the collector counters. Static retain/release counts from the optimiser's `OptStats` on each port. [R]

| port | static RC ops opt 0 -> opt 1 | removed | fuel `run(1)` opt 0 | opt 1 | collector runs | candidates left |
|---|---|---|---|---|---|---|
| List | 36 -> 36 | 0% | 16.50 M | 16.27 M | 0 | 31 |
| Towers | 17 -> 17 | 0% | 11.61 M | 11.20 M | 0 | 15 |
| Storage | 11 -> 11 | 0% | 14.02 M | 13.57 M | 0 | 0 |
| Richards | 209 -> 190 | 9% | 205.4 M | 196.8 M | 0 | 28 |
| Havlak | 484 -> 455 | 6% | (not run: 11.9 G per iteration, F-10) | | | |
| CD | 1246 -> 1222 | 2% | | | | |
| DeltaBlue | 508 -> 500 | 1.6% | | | | |
| Permute | | | 3.79 M | 1.40 M | 0 | 0 |
| Queens | | | 2.74 M | 1.50 M | 0 | 0 |
| Sieve | | | 1.56 M | 1.27 M | 0 | 0 |
| Bounce | | | 1.58 M | 1.39 M | 0 | 1 |

Reading: slice 1 (the peephole, mainly) cut fuel by 18-63% on the array/numeric ports and by 1.4-4% on the class ports. That matches the static counts. [R]

---

## 2. Where the time goes, benchmark by benchmark

**Terms.** *Retain* adds one to an object's reference count (RC), *release* subtracts one and frees the object at zero. A *borrow* is a use of a pointer without owning a count (safe while someone else keeps the object alive). *Cycle-capable* type: a type whose objects could, by their field types, be part of a reference cycle; the cycle collector (Bacon-Rajan trial deletion, as in Nim ORC) must look at those.

### 2.1 List: RC on a pointer walk [R]

`isShorterThan(x, y)` walks two lists. The optimised IR of one loop iteration (abridged):

```text
retain %j3; is_null %j3; release %j3            ; while (yTail !== null)
retain %j2; is_null %j2; release %j2            ; if (xTail === null)
retain %j2; unopt; getfield next; retain %v13; release %v12; release %j2   ; xTail = xTail.next
retain %j3; unopt; getfield next; retain %v15; release %v14; release %j3   ; yTail = yTail.next
```

That is 6 retains and 7 releases per iteration around four loads and two comparisons. Each is a call into the runtime. **Measured** [R]: the same optimised IR with these 13 instructions deleted by hand (a scratch experiment, not a compiler change; the static RC model then reports the two block arguments as "consumed at count 0", which is exactly the borrowed-block-parameter extension of section 4.1.1) runs `run(1)` in **1.22 M fuel instead of 16.27 M**, with the same result and zero live objects at the end. So about 92% of List's fuel is RC in this one loop. (The older per-operation figures, `retain` 41 and non-final `release` 120 fuel [L], were measured before the slab allocator and the release-dispatcher split; this direct measurement replaces them for List.) The first pair (`retain; is_null; release` with nothing in between) is exactly what slice 1's rule R1/R2 removes, but R5 keeps it because `Element` has a managed field. `tail` itself is fine (borrowed parameters, owned results). Node's JIT does none of this work. Allocation: 31 `Element`s per iteration, negligible.

### 2.2 Towers: RC on moves between piles [R]

`popDiskFrom` retains the `piles` array around `array.set` (because the store releases an old element, which the rules assume might free anything), then `retain %v13; release %v3` where both are the same disk (a *move*, kept by R5). No allocation in the loop.

### 2.3 Storage: allocation and array growth [R]

5,461 `Node`s per iteration, each a class object plus an array object plus its data block; leaves push 1-10 `null`s, which grows the data block 0 -> 4 -> 8 -> 16. About 2,480 fuel per node [R, 13.57 M / 5,461]. Node's V8 allocates by bumping a pointer in a nursery and frees the whole dead tree for free on the next minor collection.

### 2.4 Havlak: allocation, small accessors, RC [R]

`UnionFindNode.findSet` (the hottest loop) allocates a fresh `Vector` (class + array) on every call, calls the one-line accessor `up()` up to six times per iteration (each a real call, each wrapped in `retain`/`release` of the receiver), and has 24 RC instructions. The per-type collections `BBSet`, `IntSet`, `BBDict` are open-coded hash tables with chained `DictEntry` nodes.

### 2.5 Richards, DeltaBlue: RC, closures, small methods [R]

Richards dispatches tasks through closures (7 arrow functions) because interfaces cannot be values (F-5). DeltaBlue switches on a `kind` field. Both have many 1-3 line methods. 190 and 500 RC instructions remain after slice 1.

### 2.6 CD: small immutable value objects [R]

`Vector2D`/`Vector3D` are *classes* whose `plus`/`minus`/`times` allocate a new object per operation; the red-black tree adds `RBNode`s. If they were `struct`s they would still be heap objects today (structs are copy-on-write heap objects in OxiIR, `ir.md` section 1). This is the textbook case for scalar replacement (section 4.2).

### 2.7 Numeric rows: Mandelbrot, Sieve, Permute, Queens, NBody [R]

At Node's level on w2c2 already. What remains is bounds checks and address arithmetic (the 30k sort target, D-47 item 4). NBody (1.7x on w2c2) loads `f64` fields through class pointers.

### 2.8 Summary classification

| benchmark | dominant cost | secondary | fix family (section 7) |
|---|---|---|---|
| List | RC on loop-carried pointers | calls | R5 relax, cursors, type reachability |
| Towers | RC on moves and protective retains | array bounds | R5 relax, type reachability |
| Richards | RC + closure calls | small methods | R5, inliner, closure specialisation |
| DeltaBlue | RC + `kind` switches | small methods | R5, inliner |
| Havlak | allocation (per-call Vector), accessor calls | RC, hash chains | inliner, escape analysis, alloc fast path |
| Storage | allocation + array growth | release of a big tree | alloc fast path, one-block arrays |
| CD | allocation of small value objects | RC, tree | scalar replacement, alloc fast path |
| Json, Bounce | strings, arrays, objects | | D-47 items, alloc fast path |
| Sieve, Permute, Queens, Mandelbrot, NBody | bounds checks, loads | | BCE, loop hoisting |

---

## 3. Constraints every optimisation must respect

1. **Equivalence rule** (D-42, `implementation.md`): an optimised program gives the same results, trap kinds, log lines and leak counts as opt 0. The only allowed difference is one-directional: opt 1 may complete where opt 0 ran out of fuel or memory, never the reverse, and the first call never costs more fuel than at opt 0. Consequence: anything that can *raise peak memory* (deferred freeing, arenas that keep dead objects, reuse that holds a block across a call) must be bounded and tested against this rule.
2. **D-48, one budget unit on every executor.** Fuel must not depend on the executor. So every speed-up lives **in the IR or in the runtime** (both are part of the one `.wasm` every executor runs), never in one engine only. An engine-side tier (a JIT) is allowed only if it charges exactly the compiler's per-block cost once 8.2b slice 2 introduces it. Until then the wasmi fuel table is the reference.
3. **wasmi charges fuel per region, in advance** [L]: the whole static operator count of a function entry, a `loop` body, an `if` arm, whatever path runs. An optimisation that moves code from a conditional `if` arm into an always-charged region can *raise* fuel while lowering time. Inlining and code motion must be checked against this (and the first-call rule above) until D-48 replaces the table.
4. **P-7**: Core Wasm only for code paths that every engine runs; no Wasm GC, threads or exceptions in the common path.
5. **Determinism and reproducible output** (P-9): no hash-order dependence, no time-boxed search inside the compiler, no float reassociation unless a law grants it (D-49).
6. **Sandbox**: on untrusted code every unproven memory access keeps its check (w2c2 runtime checks, Wasm bounds); 8.Direct removes the Wasm layer only for trusted code.
7. **Contract of `ir.md` section 4** (owned counts, borrowed results of `getfield`/`array.get`, unprotected borrows): any new rule is verified by the existing static RC model (`opt::check_func`) on the optimised IR, which is a form of *translation validation* (checking each compiler output, not proving the compiler).

---

## 4. Survey

### 4.1 Reference counting done fast

| technique | what it does | fit for OxiIR | expected effect on AWFY |
|---|---|---|---|
| **Perceus** (Reinking, Xie, de Moura, Leijen, PLDI 2021) [L] | precise RC: every value is dropped right after its last use ("garbage free"); *drop specialisation* (inline the release of a known constructor); *reuse* of a freed cell for an allocation of the same size in the same function; FBIP ("functional but in-place": pure code that updates in place when the value is unique) | our IR already has explicit retain/release and owned/borrowed values, so the framework fits; reuse needs a `reuse` token op (allocation into a given block) | reuse: little on AWFY (imperative OO allocates and keeps; few "free then allocate same size" sites); big on struct COW updates and list rebuilding in functional-style user code |
| **Frame-limited reuse** (Lorenzen, Leijen, ICFP 2022, DOI 10.1145/3547634) [S] | drop-guided reuse with a proof that a call uses at most a constant factor more memory than the garbage-free baseline | exactly the bound our equivalence rule needs (no new OOM) | as Perceus reuse; the *bound* is what makes reuse admissible for us |
| **FP²: fully in-place functional programming** (Lorenzen, Leijen, Swierstra, ICFP 2023) [U: venue from the lead's list, not opened] | a checked fragment in which functions run without allocation | an `@expect(in_place)` assertion for the `realtime` profile (P-5) | none on AWFY; value for profiles |
| **Counting Immutable Beans** (Ullrich, de Moura, IFL 2019, arXiv 1908.05647) [L] | borrowed-parameter inference, reset/reuse | borrowed parameters are already our default (2 of 1427 parameters are `own` [R]); nothing to infer | none |
| **Borrows with lifetimes, fully inferred** (Brandon, Driscoll, Dai, Ragan-Kelley, Milano, Aiken, OOPSLA 2026, DOI 10.1145/3798221) [S: full text read] | infers Rust-style *shared* borrows with lifetimes for a pure, acyclic functional language (Morphic, its own research language; not Roc's backend as an earlier version of this note said); inserts a few `dup` where a program cannot be typed; baseline is Perceus *without reuse*: 75-100% fewer increments on 11 of 13 benchmarks, 0% on 2, speed-up 1.00-3.01x, 1.48x geometric mean | the idea transfers to our loop-carried pointers (section 4.1.1), but the paper itself says that for a mutable `ref` type a read must return an *owned* value (its section 6.6), which is exactly our class field case: we need the no-store-in-window / type-reachability argument below. Details in 4.8 | List/Towers/Havlak inner loops; see cursors |
| **Optimizing reference counting with borrowing** (Lorenzen, thesis 2021) [U] | borrow inference for Koka | as above | |
| **Reference counting with reuse in Roc** (Teeuwissen, Utrecht MSc 2023) [S, abstract] | Perceus with drop-guided reuse replaces Roc's Beans-style RC; less RC overhead; notes reuse across join points is still missed | Roc is strict like us; join points = our block parameters | same as Perceus |
| **Perceus for OCaml** (Pinto, 2023) [U] | port to a strict, impure language | closest to our setting; read before implementing reuse | |
| **First-order laziness** (Lorenzen, Leijen, Swierstra, Lindley, ICFP 2025, DOI 10.1145/3747530) [S] | lazy constructors as a first-order alternative to thunks | low fit (strict language) | none |
| **Nim ARC/ORC cursor inference** (Nim destructors documentation) [S] | a local that only reads from a structure that is not mutated meanwhile is a *cursor*: no RC at all; `{.cursor.}` lets the programmer say it | **the right model for our loop variables** (section 4.1.1) | List, Towers, Havlak |
| **Swift OSSA** (ownership SSA in SIL) [U] | ownership as part of SSA: every value is owned or guaranteed (borrowed) with explicit borrow scopes; ARC optimisation on that form | our IR is close (owned/borrowed counts); OSSA's *borrow scopes* are the missing piece for loop-carried borrows | |
| **Lobster compile-time RC** (van Oortmerssen, language docs) [U] | ownership analysis at compile time removes most RC; claimed 95% removed | claim unverified; idea same as cursors/borrows | |
| **Deferred RC** (Deutsch-Bobrow 1976) and **coalesced/sliding-view RC** (Levanoni, Petrank, OOPSLA 2001 / TOPLAS 2006) [U] | do not count stack references; log field updates and coalesce | needs stack scanning (Core Wasm has no stack maps; we would need a shadow stack) and delays freeing (raises peak memory, against rule 3.1) | not admissible now |
| **Biased RC** (Choi, Shull, Torrellas, PACT 2018, DOI 10.1145/3243176.3243195) [L] | non-atomic counts for the owning thread | we have no threads; counts are already non-atomic | none |
| **RC Immix** (Shahriyar et al., OOPSLA 2013) [U], **LXR** (Zhao, Blackburn, McKinley, PLDI 2022; arXiv 2210.17175) [L] | RC plus region-based heap, copying, concurrent tracing | need root maps, moving and threads | not admissible |
| **Deeply immutable data with cycles** (Parkinson, Clebsch, Wrigstad, ISMM 2024, DOI 10.1145/3652024.3665507) [S] | freeze a graph; compute its strongly connected components (SCCs) once; count each SCC as one unit; no cycle collector needed for frozen data | an 8.Lab card: a `freeze`/frozen-region idea for OxiUI state and JSON values (section 4.6) | none on AWFY |
| **Drop specialisation** (Perceus) [S] | replace the generic `oxi_release` by inline code that knows the type's fields | cheap and safe in a closed, monomorphised world: we know every type layout at compile time | Storage, Havlak, CD (tree release) |

#### 4.1.1 Our own case: loop-carried borrows and type reachability [P]

Two observations specific to OxiScript, both following from the closed world:

* **Type-graph reachability.** After monomorphisation we know every type and every field type. Releasing an object of type `A` can only free objects whose types are reachable from `A` through managed fields (plus, conservatively, anything a closure in that graph captures). If the protected value's type is not reachable, the store or release is *not dangerous* for it. **Caveat: the deferred destruction queue.** A final release does not free children at once; it queues the object, and a later `alloc` or `release` drains the queue (budgeted), and an allocation may run an out-of-memory collection. So an operation on an unrelated type `B` can free children of an object `C` queued earlier. The rule must therefore mark danger at the operation that *queues* (the release of `C`, judged by `C`'s reachable types) and keep the danger flag set from there to the use, and must treat any `alloc`/`release` inside the window as possibly draining what was queued before it. Today `Model::dangerous` treats every managed store and every non-leaf release as dangerous, and `Model::acyclic` treats every struct with a managed field as cycle-capable. Both can use the real field graph (the verifier already computes one for `#acyclic`). Examples: in Towers, `array.set piles[i] = disk` can drop a `TowersDisk` chain but never a `Towers` object or its `piles` array, so the protective `retain piles` is removable. Soundness argument: freeing requires a release path through fields; no such path exists in the type graph. Risk: closures and union variants must be included in the graph; a bug is a use-after-free, hence the BAD ACTOR focus.
* **Cursors (loop-carried borrows).** A block parameter of managed type is owned today (count 1, `ir.md` section 4). If, in a loop, a variable is only assigned from fields of objects that are themselves borrows of a parameter, and the loop body contains nothing that can drop those objects (by type reachability, or no stores and no calls at all), the variable can be a *borrowed* block parameter: no retain on entry, no release on each step. This needs one extension of the IR contract: "borrowed block parameters", checked by the static model (a borrowed block parameter must be derived from a value alive on every incoming edge and protected for the whole loop). In List this removes every RC instruction of `isShorterThan`. This is the Nim cursor rule [S] and the core of the OOPSLA 2026 borrow inference [S], restricted to what our model can verify.

#### 4.1.2 R5 and the out-of-memory collector [R]

R5 exists because removing pairs changed which objects the bounded out-of-memory collection (`Rt::oom_collect`, 2,048-8,192 work units) found, and a 2-cycle stress test at the memory limit then trapped where opt 0 survived (`implementation.md`, risk 1). Removing a balanced pair is sound for Bacon-Rajan: the pair's `release` only marks a live object as a candidate (a "false alarm"); the decrement that really makes a cycle garbage is still there. So the fix belongs in the runtime: make out-of-memory recovery independent of candidate order (for example a full `collect_cycles` before reporting out-of-memory, bounded by the heap size rather than by a fixed unit count), then drop R5 or limit it to types that the type graph says can really be cyclic. List's `Element` *can* form a cycle (its `next` field has its own type), so type reachability alone does not lift R5 there; the runtime fix does.

### 4.2 Allocation

| technique | idea | fit | AWFY |
|---|---|---|---|
| **Escape analysis and scalar replacement** (Choi et al. OOPSLA 1999 [U]; partial escape analysis, Stadler, Würthinger, Mössenböck, CGO 2014, DOI 10.1145/2544137.2544157 [S]) | an object that never leaves the function (or leaves only on some paths: *partial*) is replaced by its fields in locals, or allocated at the point it escapes | closed world, no reflection, no finalisers: easier than Java. Our COW structs are the prime candidate (contracts decision 10 already allows it) | Havlak `findSet`'s Vector, CD vector temporaries |
| **Mutable value semantics** (Racordon, Shabalin, Zheng, Abrahams, Saeta, JOT 2022; arXiv 2106.12678) [S, abstract] | Swift/Hylo-style values: fixed-size values live inline/on the stack, growable containers use COW | describes what our `struct` semantics allow: **inline struct fields and struct arrays** without heap objects; already planned for 8.3d (Q-SIMD-2) | CD if ported with structs; NBody |
| **Object inlining / field flattening** (Dolby, Chien, PLDI 2000) [U] | store a child object inside its parent when the child is owned exclusively | for class fields assigned once in the constructor and never shared; needs uniqueness proof | Havlak (BasicBlock edges), Richards |
| **Allocation fast path inlined** (planned 8.Perf slice 2) | size-class free-list pop emitted inline in generated code | constraints already listed in `implementation.md` (live counters, pending queue, slab `used`) | Storage, Havlak, CD |
| **Header and data in one block** for arrays with known capacity | one allocation instead of two | ABI-internal; the array layout keeps `data` as a pointer, so it can point right after the header | Storage, Havlak |
| **Free-list sharding** (mimalloc: Leijen, Zorn, de Moura, APLAS 2019) [U] | per-page free lists, a local and a deferred list, very short fast paths | design reference for our slabs; our runtime is single-threaded, so only the page-local list matters | |
| **Region inference** (Tofte, Talpin, Information and Computation 1997 [U]; Cyclone regions, Grossman et al., PLDI 2002 [U]) and **per-call arenas** | allocate all objects of a scope in one region and free it at once | frees in bulk but keeps dead objects until scope end (raises peak memory: rule 3.1) and needs a proof that nothing escapes; with RC we would have to prove no reference survives. Admissible only for proven non-escaping, bounded allocations, which escape analysis already handles better | Storage release is bulk anyway |
| **Struct-of-arrays** | store `points: P[]` as separate field arrays | changes layout of a public value type; only for compiler-private arrays or under `@layout`; ties to 8.3a/8.3b | NBody |

### 4.3 Compiler IR techniques

* **Inlining.** `opt.rs` has no inliner [R]. wasmi does not inline; Cranelift (Wasmtime) historically does not inline Wasm functions [U]; gcc inlines only within one C file (section 4.5). An IR inliner for small, non-recursive callees (accessors such as `up()`, `nextOf`, `size()`, getters) gives the RC pass a bigger window: the `retain this; call up(this); release this` around a one-line accessor disappears. Heuristic: callee size below a fixed bound, deterministic order, a code-size budget per caller. Interacts with wasmi region fuel (rule 3.3) and with the first-call fuel rule.
* **Equality saturation / e-graphs** (egg: Willsey et al., POPL 2021, DOI 10.1145/3434304 [U]; egglog: Zhang et al., PLDI 2023, DOI 10.1145/3591239 [U]; Cranelift's "aegraph", an acyclic e-graph used in its mid-end since 2022-2023 [U]). An e-graph stores many equivalent forms of an expression at once and picks the cheapest. Fits D-49: a law such as associativity or `abs(x) * abs(x) = x * x` becomes a rewrite rule, *only* when its evidence level allows it (`oxiscript-laws.md` section 6). Must be deterministic: fixed rule order, fixed iteration bound, deterministic cost-based extraction with tie-breaking by a stable order. 8.Lab card, not 8.Perf.
* **Superoptimisation** (Souper, arXiv 1711.04422 [U]; STOKE, ASPLOS 2013 [U]). Search for the shortest equivalent instruction sequence. Use offline only: superoptimise the *runtime's* hot fast paths and small peephole patterns, check them with an SMT solver, and freeze the results as fixed rewrite rules in the compiler. Never search at compile time (nondeterministic run time, rule 3.5).
* **Partial evaluation and specialisation.** Monomorphisation is already done. Closure specialisation: when a closure value's target function is known at a call site (Richards' task functions are created once and stored), call it directly and allow inlining. A guard is needed when not proven.
* **Devirtualisation.** Not applicable today: interface values do not exist (F-5) and generic bounds are monomorphised. When interface values arrive, a closed world allows *class hierarchy analysis*: an interface with one implementing type in the program is a direct call.
* **Bounds-check elimination (BCE).** ABCD (Bodík, Gupta, Sarkar, PLDI 2000, DOI 10.1145/349299.349342 [U]) proves `0 <= i < a.length` by a shortest-path argument over a constraint graph of the SSA form. Our IR helps: arrays can grow but never shrink except by `pop`, and a loop `for (i = 0; i < a.length; i++)` with no `pop` or reassignment of `a` in the body is fully provable. Already D-47 item 4.
* **Loop optimisations.** Hoist `array.len` and the data pointer, strength reduction of address arithmetic. Polyhedral optimisation (affine loop nests) only matters for `matmul`-like code; out of scope until 8.3b.
* **Laws as permission** (D-49): beyond e-graphs, a proven law (evidence level E4/E5) can let the compiler reorder a reduction for SIMD. Not an AWFY lever.

### 4.4 Interpreter speed (the wasmi path)

* **What wasmi already does** [L]: wasmi 2.x translates Wasm to an internal register-based bytecode and dispatches with tail calls; it is about 2.2x faster than wasmi 1.0 by its own changelog. Classic interpreter techniques (register machines: Shi, Casey, Ertl, Gregg, VEE 2005 [U]; threaded dispatch and superinstructions: Ertl, Gregg, JILP 2003 [U]) are therefore inside wasmi already, and improving them means contributing upstream, not changing our code.
* **What we control on this path**: the number and shape of Wasm instructions we emit. Every IR and runtime item in section 7 helps wasmi as much as or more than w2c2 (slice 1 gave +7 to +55% on wasmi). The RC calls are especially costly in an interpreter (call + region charge).
* **In-place interpretation** (Titzer, OOPSLA 2022, DOI 10.1145/3563311 [S]): Wizard interprets Wasm bytecode without translating it. Relevant to fast start-up, not to steady-state speed.
* **Copy-and-patch** (Xu, Kjolstad, OOPSLA 2021, DOI 10.1145/3485513 [S]): a baseline compiler that copies precompiled machine-code "stencils" and patches constants and jumps; their Wasm compiler beat V8's Liftoff code by 39-63% on CoreMark/PolyBench while compiling very fast. CPython 3.13's experimental JIT uses the idea [U]. Ertl and Paysan (2025, full text read, section 4.8) report that Gforth's own copy-and-patch prototype (2004) was abandoned as too brittle across GCC versions and that they know of no production system using copy-and-patch today, while plain code copying (no patching) has run in production since 2003. A copy-and-patch tier over our own IR is a **research card**: it would be our own JIT (a large security surface: writable+executable memory, a W^X policy), it does not run on microcontrollers or in browsers, and it must charge D-48 block costs. Not before 8.2b slice 2.
* **Baseline JITs that exist**: V8 Liftoff (browser, not ours to change); Wasmtime **Winch** (a single-pass baseline compiler) [U]. Wasmtime **Pulley** [S]: a portable interpreter of Cranelift-optimised code, documented as roughly 10x slower than native, compile time like Cranelift's. Pulley is worth one OxiPerf row as a possible replacement of wasmi on servers where JIT is forbidden: it would interpret *optimised* code. Fuel would then be D-48's compiler-inserted counters, not wasmi's.
* **A tiny deterministic JIT and fuel.** Possible only after D-48: the compiler inserts `budget -= block_cost` at block entries, so any executor (JIT or not) charges the same units. Before that, a JIT would have to reproduce wasmi's region fuel exactly, which is not worth it.

### 4.5 Wasm- and native-specific

* **w2c2 build flags** [R]: the native path runs `w2c2 -f 150` (150 functions per C file) and `cc -O2 -ffp-contract=off -fno-strict-aliasing`, no link-time optimisation. The runtime's `oxi_retain`/`oxi_release`/`oxi_alloc` are therefore usually in a different translation unit from user code, so gcc cannot inline them into hot loops (not checked per benchmark; the split is by function count). **Cheap experiment**: `-flto` (or one C file), `-O3`, and later profile-guided optimisation (PGO: compile, run on a training input, recompile with the profile). These change neither results nor traps (same C semantics; `-ffp-contract=off` stays), and fuel is not counted on w2c2 until D-48. PGO makes the build depend on a training run; keep the profile as a committed, versioned file so the build stays reproducible.
* **Binaryen `wasm-opt`** (Apache-2.0; stage 8.2b mentions it as "adopted or rejected after measurement" [R]): inlining, local coalescing, dead code removal on the final module; helps wasmi and Wasmtime. Must run *without* `--ignore-implicit-traps` / traps-never-happen flags (those may delete trapping code and break trap parity). Changes fuel (same module for every executor, so D-48 holds).
* **Wasm GC** (now standard in Wasm 3.0 [U]): objects managed by the engine's collector. Rejected by P-7 (wasmi and w2c2 lack it) and it would remove deterministic freeing and our `live_objects` accounting.
* **Tail calls, multi-value, memory64, SIMD128**: tail calls would help deep recursion (Havlak DFS, List `tail`) only marginally; multi-value is already used for mutating methods (`ir.md`); memory64 is a capacity feature; SIMD128 belongs to 8.3a. None is an AWFY lever.
* **Aliasing and `restrict`**: w2c2 compiles all Wasm memory accesses as accesses to one byte array, so gcc must assume everything aliases. Only 8.Direct can tell the C compiler that two arrays are distinct, and only with an IR proof. Not an AWFY lever (the gap is RC and allocation).
* **Guard pages** on 64-bit hosts let Wasmtime skip explicit bounds checks; w2c2 on 64-bit could use the same trick (reserve 4 GiB + guard), saving the `W2C2_RUNTIME_CHECKS` memory checks [U]. Unchecked vs checked costs 10-37% on our rows [R]. A card for 8.2b, not for microcontrollers.

### 4.6 Fresh and risky ideas (2020-2026) that fit a strict, closed-world, value-semantics language

| idea | source | why it fits | risk |
|---|---|---|---|
| Fully inferred borrows with lifetimes | Brandon et al., OOPSLA 2026 [S: full text read] | strongest recent result on removing RC without annotations; a Datalog-style fixpoint over finite lattices, so deterministic | designed for a *pure, acyclic* language with shared borrows only; our classes are mutable, so it needs the type-reachability argument; borrowing past a mutation point blocked in-place updates in one of their benchmarks; medium-high |
| Type-graph reachability for RC safety | [P] (our closed world; related to type-based alias analysis, Diwan, McKinley, Moss, PLDI 1998 [U]) | monomorphised, no reflection, no `any`: the type graph is exact | closures and unions must be in the graph; use-after-free if wrong; medium |
| Frame-limited reuse | ICFP 2022 [S] | gives the memory bound our equivalence rule needs | low gain on AWFY; medium |
| Frozen regions with SCC counting | ISMM 2024 [S] | OxiUI state and JSON values are often built once and then read; freezing removes them from the cycle collector | language feature (`freeze`), semantics to design; high |
| Translation validation of each optimised function | Alive2 (Lopes et al., PLDI 2021 [U]) for LLVM; our static RC model already validates RC balance | extend the validator to the new passes (cursors, inliner) so a compiler bug is caught per program, not only by tests | low risk, medium cost |
| Offline superoptimisation of runtime fast paths and peepholes | Souper, STOKE [U] | the runtime is small and hot; results frozen as rules | low; tool effort |
| E-graph mid-end with law-guarded rules | egg/egglog/aegraph [U] + D-49 | laws are first class in OxiScript, rare elsewhere | compile time; deterministic extraction needed; medium |
| Learned cost models (e.g. MLGO for inlining, Trofin et al., arXiv 2101.04808 [U]) | | could tune the inliner | only as a frozen, versioned table or tiny fixed model trained offline; never online learning; reproducibility; medium-low value for us |
| Copy-and-patch tier | OOPSLA 2021 [S]; Ertl, Paysan 2025 [S: full text read] | cheap JIT over our IR | security surface, not for MCU/browser, C-compiler-version brittleness reported by the only long-running production user of the related code-copying technique; high |

### 4.7 Additions from a Google Scholar pass (2026-12-02)

The lead ran the queries of section 9 in the owner's browser. Results that change or sharpen the survey:

**Borrow inference and RC on mutable data.**
* Brandon, Driscoll, Dai, Ragan-Kelley, Milano, Aiken, *Fully-Automatic Type Inference for Borrows with Lifetimes*, PACMPL OOPSLA 2026, DOI 10.1145/3798221, implemented in the Morphic language [S: full text read, with the 71-page supplement]. See 4.8.
* Lorenzen, Leijen, *Reference Counting with Frame Limited Reuse*, ICFP 2022 [Sch][S]. The Scholar record notes that **Koka deliberately has no automatic borrow inference, because inferred borrowing can keep objects alive longer and so break the frame-limited (bounded extra memory) guarantee**. This is a direct warning for our cursors (item 2d below): a borrowed loop variable must never extend an object's lifetime past what opt 0 does. Our cursors only *remove* RC on objects that a parameter or an outer owner already keeps alive for the whole loop, so they do not extend lifetimes; the BAD ACTOR brief must still test peak memory.
* Z. Yi, *Toka: A Systems Programming Language with Explicit Resource Semantics*, arXiv 2606.01974 (2026) [Sch]: explicitly does not attempt full borrow inference. Confirms that full inference for mutable languages is still open; our restricted, verifiable cursor rule is the realistic scope.
* Nim's cursor inference has no academic paper; it is documented only in Nim's own documentation and blog [U for the rules, S for the existence of the feature, section 4.1].

**Type-based reasoning and reference escape.**
* Y. G. Park, B. Goldberg, *Reference Escape Analysis: Optimizing Reference Counting based on the Lifetime of References*, PEPM 1991, DOI 10.1145/115865.115883 [S: full text read]. (An earlier version of this note attributed it to von Ronne et al., PPPJ 2002; that was wrong.) See 4.8.
* Davis, Pai, Palit, *Cross-Layer Characterization and AI-Assisted Diagnosis of C-to-Rust Performance*, arXiv 2611.33490 (2026) [Sch]: type-based alias metadata is present in Rust's LLVM output, yet RC checks remain. Nothing found that uses a type graph to *eliminate* RC operations; our item 2c appears to be new in this form [P], which also means no literature to lean on for its soundness: hence the BAD ACTOR focus.

**Escape analysis, compiler-inserted freeing.**
* Peng, Zhang, Ernst, Chen et al., *GoFree: Reducing Garbage Collection via Compiler-Inserted Freeing* (CGO 2025 per the lead, venue unconfirmed) [Sch]: escape analysis decides where Go objects can be freed explicitly. For us RC already frees promptly; the transferable part is their escape analysis precision on real code.
* Guyer, McKinley, Frampton, *Free-Me: a static analysis for automatic individual object reclamation*, PLDI 2006 [Sch]: the classic compiler-inserted free; same lesson.
* Soares, Góes, *Escape Analysis for SSA Form* [Sch, venue unknown]: escape analysis directly on SSA, the form our IR has; a candidate algorithm for item 2g.
* Hughes, Tratt, *Garbage Collection for Rust: The Finalizer Frontier*, PACMPL 2025 [Sch]: about finalisers in a GC for Rust; OxiScript has no finalisers, which is exactly what makes release order unobservable and our reordering/scalar replacement legal. Low direct value.

**Perceus outside pure functional languages.**
* G. Ogilvie, *Automatic Memory Reuse of Immutable Data in Kotlin*, MSc thesis, Utrecht University (dated 17 December 2024; listed as 2025) [S: full text read]. Not Perceus-style reuse, as the Scholar summary suggested; see 4.8.
* Parkinson, Clebsch, Wrigstad, ISMM 2024 [S]: SCC-level counting of frozen graphs (already in 4.6, frozen-region card).
* Nitu et al., *Adding Support for Reference Counting in the D Programming Language* (2022) [Sch]: RC in an imperative language with mutation; useful for the list of language constructs that defeat elision.

**Deterministic metering (fuel) overhead: directly relevant to D-48, D-50 and 8.2b slice 2.**
* Yedidia, Ramseyer, Mazières, *Deterministic Client: Enforcing Determinism on Untrusted Machine Code* (DeCl), USENIX OSDI 2025, pp. 633-649 [S: full text read]. Two metering schemes for native code, both keeping a gas counter in a reserved register:
  * *branch-based*: every basic block ends with "subtract the block cost, trap if negative";
  * *timer-based*: every block only subtracts (no check); the gas is checked **only at runtime calls and on a frequent timer interrupt**, and the program is terminated if it is negative. This is deterministic for an outside observer because a sandboxed program can only have visible effects through runtime calls, and the runtime checks gas before applying any call's effect.
  * Measured (integer SPEC, geometric means, Table 4): timer-based metering about 19% over native, branch-based 20-40% (higher on x86-64, where flag-preserving sequences are needed); Wasmtime 24 with fuel 76.5% (x86-64) and 109% (Arm64) over native, against 56.3% and 82.2% without fuel.
  * **Fit for D-48** [P]: our compiler-owned per-block cost is exactly their counter. Their timer variant maps onto our model if the budget is checked at every host call (D-50 already separates host calls) and at a bounded set of points (loop back-edges every N iterations, or a host-side timer), and if an out-of-budget run is reported as the same trap kind with the same unit count. **One condition our design must add**: their argument needs that guest memory is not observable after the stop; our runtime discards the instance on a trap (`ir.md` section 3), but OxiUI hosts read guest state between calls, so the trap must be raised before any host read, which the host-call check guarantees. The point at which execution stops would then vary while the reported units do not; D-48's "identical units" must be phrased as "identical units *charged when the budget check fires*", and the differential test compares the final count on runs that finish. Worth a card in 8.2b slice 2.
  * The paper's statement that Wasm interpreters cost "~2000%" and JITs "90%+" (from the lead's summary of the related DeCl material) was not found in the text read here; its own Groundhog comparison uses wasm3 and Wasmtime with fuel. Treat the 2000% figure as [U].
* Zaeske et al., *WebAssembly in Avionics: Decoupling Software from Hardware* (DASC 2023, DOI 10.1109/DASC58513.2023.10311207) [Sch]; Zaeske, Önem, Hartung, Durak, *On the Design of a WebAssembly Interpreter for Safety Critical Avionics Applications* (DASC 2025) [S: full text read]; Zaeske, Siegl, Hartung, Bauriedl, Bär, Durak, *Beyond Source Compatibility: WebAssembly as a Stable ABI for ARINC 653 Applications* (arXiv 2611.00891, 2026) [S: full text read]. See 4.8: a design paper and an ABI paper, no fuel-overhead measurements.
* Mitenkov, *Metering the Meter* (ETH thesis 2023) [Sch]: measures metering overhead; input for D-50's 3% question.
* Zhou et al., *DTVM* (deterministic smart-contract Wasm, arXiv 2025) [Sch]; Khan, Malik, Hasanov, *Taxonomy and Empirical Evaluation of WebAssembly Runtimes* (IEEE Access 2026: interpreters more than 10x slower than compiled) [Sch]; Zhang et al., *Research on WebAssembly Runtimes: A Survey* (TOSEM 2025) [Sch]: context, consistent with our 30-130x wasmi/Node ratio on object code.

**Baseline compilers and copy-and-patch.**
* Titzer, *Whose Baseline Compiler is it Anyway?*, CGO 2024 [Sch]: design space of Wasm baseline compilers; read before any own JIT tier.
* Kocourek, Křikava, Vitek, *Copy-and-Patch JIT Compiler for R* (2025) and *Leveraging Copy-and-Patch JIT for Low-Overhead Dynamic Program Analysis* (2026) [Sch]: copy-and-patch applied to a dynamic language runtime.
* M. A. Ertl, B. Paysan, *Code-Copying Compilation in Production: An Experience Report*, KPS 2025 proceedings (also EuroForth 2025) [S: full text read]. The Scholar summary ("copy-and-patch judged brittle") is half right; see 4.8.
* Moron, Wallentowitz, *JIT of WebAssembly for embedded systems* (2023) [Sch]: an embedded Wasm JIT; relevant only if `micro` ever gets a JIT (today `micro` is w2c2 AOT by D-28).

**Data layout.**
* Gyurgyik, Root, Driscoll, Radanne et al., *Decoupling Data Layouts from Algebraic Data Types* (Isomer), arXiv 2026 [Sch]: separate the logical type from its memory layout. Relevant to field flattening and struct-of-arrays (section 4.2) and to inline struct arrays (Q-SIMD-2): a layout annotation that never changes semantics fits P-3.

### 4.8 What the full texts changed (read 2026-12-03)

The owner fetched seven PDFs from his university library. Each was read in full (for the KPS 2025 proceedings only the Ertl/Paysan paper; for the Brandon supplement the examples, inference and reification appendices in full and the 60 pages of soundness proofs skimmed, not checked). Short findings, then what each means for a sub-stage of appendix A.

**Brandon, Driscoll, Dai, Ragan-Kelley, Milano, Aiken, OOPSLA 2026** [S: full text read].
* *Setting*: Morphic, a pure, call-by-value research language (roughly first-order SML after defunctionalisation by lambda-set specialisation), compiled to LLVM. The heap is acyclic, so there is no cycle collector; only arrays and the indirections of recursive types are heap objects (tuples, enums and closure environments are unboxed). Only *shared* borrows; no mutable borrows.
* *Algorithm*: three fixpoints over finite lattices (approximate lifetimes, then modes owned/borrowed, then precise lifetimes), solved per strongly connected component of the call graph in topological order, then a reification that places `dup`/`drop`. Deterministic by construction. A separate type checker for the target language certifies every inference result (Morphic runs it), which is the same shape as our static RC model checking each optimised function.
* *Numbers* (their Figure 9, Intel i5-13600K): dups eliminated 75.6-100% on 11 of 13 benchmarks, 0% on `nqueens_functional` and `primes_sieve` (nothing to remove); speed-up over their Perceus-without-reuse baseline 1.00-3.01x, geometric mean 1.48x; about 1-3 ns saved per dup/drop pair. The largest wins (`calc`, `parse_json`, 2.5-3x) are parser combinators where each combinator call did a dup/drop pair; `text_stats` (a fold with a string compare) lost its per-iteration increment/decrement and about 40% of its run time. Peak memory rose only on `unify`, by 2.5%.
* *Corrections to this note*: it is Morphic, not Roc's backend; the baseline is Perceus *without* reuse; "1.48x" is over all 13 benchmarks.
* *Limits that matter for us*: (1) section 6.6: for a mutable reference type, a read must return an *owned* value, because a later store through an alias can free it. This is exactly our `getfield` on a class. Their technique therefore does not by itself cover our classes; the cursor rule must add "no store, call or release that can drop the walked object between the read and the last use" (our R2 plus type reachability). (2) In `unify`, 6.4% of in-place array updates fell back to a copy because a borrow extended past the mutation point: a borrow that is alive at an `is_unique` makes the object look shared. (3) The best solution can depend on the input distribution (supplement, appendix A); they offer a manual `dup` as an escape hatch. (4) Tail calls must be kept: arguments of a tail call are treated as escaping. (5) Mode specialisation: a function may be compiled twice (borrowed-in/borrowed-out and owned-in/owned-out) so one owned caller does not force RC on all callers.
* *For OxiScript* [P]: our cursor rule (2d) is a strict, intraprocedural special case of their inference: loop-carried variables only, verified by our existing static model. Their result is evidence that read-heavy pointer walking is where RC elision pays most ("the more read-heavy the workload, the better"), which matches List, Towers and Havlak. Mode specialisation is a later card, not 2d.

**Park, Goldberg, PEPM 1991** [S: full text read].
* *Setting*: strict, monomorphic (with an extension to polymorphic and to non-strict) higher-order functional language; lists; no mutation. Abstract interpretation, like strictness analysis, finds for every *occurrence* of a parameter whether the reference it creates can escape the call, globally (any call) or locally (this call site).
* *Rules*: a reference created by a non-escaping occurrence needs no RC operation when created or destroyed; of two references to one object, the shorter-lived one needs no RC operations if the analysis proves the other outlives it. No implementation and no measurements in the paper; worst-case cost exponential in the number of arguments, like higher-order strictness analysis.
* *For OxiScript*: our borrowed parameters already implement the first rule (2 of 1427 parameters are `own` [R]). The second rule, "the shorter-lived of two references needs no counting", is exactly the soundness argument of 2d: the walk pointer is shorter-lived than the parameter that owns the list. Park and Goldberg have no mutation, so the mutation side condition (above) is still ours to add. It is old prior art for the idea, not a ready algorithm.

**Ogilvie, Utrecht MSc thesis (December 2024)** [S: full text read].
* *Setting*: Kotlin on the JVM, garbage-collected, *no reference counting*. An intraprocedural "used at most once" analysis (lattice 0/1/many over Kotlin's control-flow graph) and a library pattern: a function gets an extra `Mutate` flag and two code paths; the compiler sets the flag when the argument is used once.
* *Results*: none. The benchmarks were designed but not run. The thesis itself names an aliasing gap (Kotlin's alias analysis under-approximates, the analysis needs an over-approximation), so the analysis is not shown sound.
* *Correction*: this is not "Perceus-style reuse in an OO language". *For OxiScript*: low value. Our `is_unique` is a run-time uniqueness test that is already exact; a static "used once" analysis would only save the test, and 2i (Perceus reuse with the frame-limited bound) stays the better design. One idea to keep: the chained-call case (`a.map(f).filter(g)`), where the intermediate is unique by construction, is a cheap first target for 2i.

**Zaeske, Önem, Hartung, Durak, DASC 2025** [S: full text read].
* A requirements and design paper for a certifiable Wasm interpreter (DLR). No implementation numbers.
* *Fuel*: per-instruction checking is too slow; they batch it per basic block (blocks end at `br`, `br_if`, `br_table`, `else`, `call`, `call_indirect`), checking at each branch that the remaining fuel covers the *next* block's cost. This is the same unit as D-48's per-block cost, charged before the block instead of after.
* *"Handbrake"*: a polled word plus a mask checked at each branch lets a timer or an interrupt pause the guest at a block boundary and resume it later (stack-less, resumable interpreter). Deterministic pause points, unlike a signal.
* Their comparison table (2025 versions) lists wasmi at 45 kLoC and wasmtime at 310 kLoC (47 kLoC minimal build); none of the eleven interpreters met all their avionics requirements.
* *For OxiScript*: supports the D-48 design (per-block cost, checked at branches) and gives a second deterministic preemption option for 2l next to DeCl's timer variant: a polled flag at block boundaries. No overhead number to quote.

**Zaeske et al., arXiv 2611.00891 (2026)** [S: full text read].
* An ABI paper: ARINC 653 partitions compiled to Wasm, run on Wasmtime and WAMR through a shim; a generator of layout-independent accessors for host-guest structures. No performance measurements; fuel-based temporal partitioning is listed only as future work.
* Two statements relevant to us: they recommend not using Wasm 3.0 GC types in safety contexts because of nondeterminism (agrees with our "no Wasm GC", section 8), and they note that even AOT-compiled Wasm pays for bounds-checked loads and stores (unmeasured). Low relevance to 8.Perf; relevant to 8.5 (safety profile) and the host boundary.

**Ertl, Paysan, KPS 2025** [S: full text read].
* *What works*: code *copying* (concatenating GCC-compiled snippets of a threaded-code interpreter, keeping the VM instruction pointer for literals and branches) has run in production in Gforth since 2003 on about ten architectures, with a fallback to plain threaded code whenever a snippet is not relocatable. With IP-update elimination, static stack caching and superinstructions, Gforth reaches the speed of SwiftForth (a conventional native Forth compiler), about half of VFX Forth (which inlines and allocates registers), and roughly `gcc -O0`.
* *What was brittle*: their *copy-and-patch* prototype (2004) was dropped because several GCC releases broke it; they say they know of no production system using copy-and-patch today. Even code copying needed repeated workarounds for GCC changes (block reordering, code duplication in gcc-7, deduplication of dispatch code), and Clang took 699 s and 5.6 GB to compile their engine and produced code with 6.4x more instructions.
* *Other facts*: macOS on Apple silicon refuses RWX memory (W^X), which any run-time code generation must handle; Spectre v2 mitigations slowed their threaded code 2.1-7.6x (copy-and-patch is less affected because it has fewer indirect branches).
* *Correction*: "copy-and-patch judged brittle" is right for their own copy-and-patch prototype; code copying itself is their production technique. *For OxiScript*: the copy-and-patch card stays low (12), and if it is ever tried, the Gforth lessons apply: a permanent fallback to the interpreter, a relocatability check on every snippet at build time, a pinned C compiler, and W^X handling.

---

## 5. How optimisations interact with fuel and with each other

* **Fuel is charged on the final Wasm**, so fewer emitted instructions = fewer units on every executor. Rule: every pass is checked by the differential harness (`perf_8perf.rs::equivalent`), including "first call never costs more fuel than at opt 0".
* **Order of passes** [P]: inline small callees first, then RC elision (bigger windows), then cursors, then escape analysis/scalar replacement (which removes allocations and with them their RC), then peephole. The static RC model runs after each pass in tests.
* **Runtime changes come before compiler rules that depend on them**: the OOM-collector fix before relaxing R5; the allocation fast path is runtime + codegen together.

---

## 6. Measurement protocol for every slice

1. **Static numbers** in the build: retain/release before and after per corpus and per AWFY port (`OptStats`), allocations per function (new counter), inlined call sites.
2. **Deterministic numbers** (no timing, can run locally): fuel per `run(n)` on wasmi at opt 0 and opt N, collector counters, `live_objects`/`live_bytes` at the end, peak pages. These reproduce exactly and catch regressions on every pull request.
3. **Wall time on GitHub only** (OxiPerf, 30 invocations x 10 iterations, same machine for before and after, per benchmark and engine: wasmi, wasmi without fuel, Wasmtime, w2c2, w2c2-unchecked, Node). Report the ratio with a 95% interval; promotion needs the 8.Lab non-inferiority rule (upper bound of new/old below 1.02 on every other engine).
4. **Differential**: (a) opt 0 against opt N under the equivalence rule (results, trap kinds, log lines, leak counts; one-directional fuel/OOM); (b) Linked against LinkedDebug (`stale_object` trap, 0xDD poisoning) at opt N; (c) wasmi against w2c2 and Wasmtime results and traps; (d) once 8.2b slice 2 lands, identical budget units on every executor (D-48).
5. **BAD ACTOR** after each slice (owner rule), with the focus named in section 7.

---

## 7. Ranked plan for 8.Perf slices

Gains are `[P]` estimates from the IR and per-operation fuel, on the w2c2 row unless stated; they are ranges, not promises. "Cost" is implementation effort for one agent wave (S under a day, M a few days, L a week or more).

| # | item | benchmarks and expected gain [P] | cost | risk | BAD ACTOR focus | deterministic check (next to OxiPerf before/after on GitHub) |
|---|---|---|---|---|---|---|
| 1 | **Native build flags**: `-flto` or single C file, `-O3`; later PGO with a committed profile | object-heavy rows 10-40% on w2c2 (runtime fast paths inlined into callers); numeric rows 0-10% | S | low (no semantic change; check trap parity and `-ffp-contract=off` survives LTO) | none beyond the trap-parity differential | trap-parity differential w2c2 vs wasmi on the corpus; build reproducible with the committed profile |
| 2 | **OOM collector independent of candidate order**, then **relax R5** (keep it only where measured necessary) | List 2-3x (the walk loop's first pairs; the loop-carried part needs item 4), Towers 1.3-1.6x, Richards 1.2-1.5x, DeltaBlue 1.1-1.3x; wasmi gains larger | M | medium (OOM recovery, collector) | cycle shapes at the memory limit (rings, long lists, self-capturing closures), opt 0 vs opt N survival, leak counts, `stale_object` | static RC counts on the AWFY ports; `run(1)` fuel and collector counters opt 0 vs opt N; the 2-cycle OOM stress test at the memory limit survives at opt N wherever it survives at opt 0 |
| 3 | **Type-graph reachability** in `dangerous` and `acyclic` | Towers, Havlak, CD, Richards: removes protective retains around stores/calls; 1.1-1.3x on top of item 2 | S-M | medium (use-after-free if the graph misses closures/unions) | aliasing through closures, union variants, `opt`/`unopt` chains, generic instantiations sharing a field type, the deferred destruction queue drained or an OOM collection run inside the window | static RC counts per port; static RC model clean; Linked vs LinkedDebug (`stale_object`) at opt N |
| 4 | **Cursors: borrowed loop-carried block parameters** (IR contract extension + static model support) | List: the walk loop loses all RC (fuel -92% measured by hand-stripping; with items 1-2, 3-8x on w2c2); Havlak `findSet`, Towers, DeltaBlue lists | M-L | high (contract change) | stores inside the loop that drop the walked structure, calls in the loop, `pop`, reassignment of the root, nested loops | `run(1)` fuel on List (target: the hand-stripped 1.22 M measured here); static model accepts borrowed block parameters; LinkedDebug |
| 5 | **Small-function IR inliner** (size bound, no recursion, deterministic order) | Havlak 1.3-1.6x (accessors in `findSet`), Richards, DeltaBlue, CD 1.1-1.3x; enables 2-4 | M | medium (fuel regions, first-call fuel rule, code size) | fuel non-monotonicity, deep inline chains (code size bomb), recursion through closures | inlined call sites and code size per module; first-call fuel never above opt 0 on the corpus |
| 6 | **Allocation fast path inline + one-block arrays + exact growth for known sizes + drop specialisation** (slice 2 as planned) | Storage 1.3-2x, Havlak, CD, Json 1.2-1.5x | M-L | medium (runtime invariants listed in `implementation.md`) | `live_objects`/`live_bytes` parity, pending queue, last free block, LinkedDebug | `live_objects`, `live_bytes` and peak pages identical to opt 0; fuel per `new`/push in the BL06 table |
| 7 | **Escape analysis + scalar replacement** (non-escaping class objects and COW structs; partial escape later) | CD 1.5-2x (vector temporaries), Havlak `findSet` Vector, struct-heavy user code; NBody small | L | medium-high (COW semantics, `is_unique`) | struct copies that must stay copies, objects escaping through closures or host calls, traps in the middle (state must be identical) | allocations per `run(1)` (new counter) opt 0 vs opt N; COW tests (`is_unique`) unchanged |
| 8 | **Bounds-check elimination and loop hoisting** (ABCD-style on our SSA; D-47 item 4) | Sieve, Permute, Queens, sort, matmul 10-30% on wasmi, smaller on w2c2 | M | medium (a wrong proof is an out-of-bounds read) | arrays mutated by `push`/`pop` in the loop, aliasing of the same array, `i32` overflow of the index | fuzz of out-of-bounds traps (same trap, same point) opt 0 vs opt N; 30k sort within 10M fuel |
| 9 | **Perceus-style reuse with a frame-limited bound** | little on AWFY; struct COW updates and functional user code | M | medium | peak-memory rule, reuse across a trap, reuse of a block another reference still sees | peak pages never above opt 0 (frame-limited bound); leak counts |
| 10 | **Closure call specialisation** (known target, guarded) | Richards 1.1-1.3x | S-M | low-medium | closure replaced at run time, captured state | closure-replacement tests; Richards `run(1)` fuel |
| 11 | **`wasm-opt` on the final module** (if adopted per 8.2b) | all rows on wasmi and Wasmtime 5-20% | S | medium (third-party optimiser; trap flags must stay off) | trap parity, NaN handling, fuel monotonicity | trap-parity and NaN-bits differential; fuel monotonicity on the corpus |
| 12 | **8.Lab cards**: e-graph with law rules; copy-and-patch tier after D-48; Pulley row; guard-page w2c2 on 64-bit; frozen-region RC; offline superoptimised fast paths | measured per card | | | per card | per card (8.Lab rule) |

Ordering note: items 1 and 2 are independent and can start at once; 3 is small and should land with 2; 5 before 4 if 4 is too large for one wave (inlining already removes many call-site pairs); 6 is the planned slice 2 and unchanged; 8 is already ordered by D-47 inside the text/JSON work.

Projected effect if 1-7 land [P], multiplying the per-item ranges above: List 3-8x faster (23x of Node -> about 3-8x), Towers 1.6-2.5x (6.7x -> about 3-4x), Havlak 2-3x (8.0x -> about 3-4x), Richards 1.4-2x (8.2x -> about 4-6x), Storage 1.3-2x (8.2x -> about 4-6x), CD 1.5-2x (3.3x -> about 2x). The remaining gap to Node is V8's nursery allocator and inline caches; matching it on class-heavy code is not a realistic goal for an RC language in Core Wasm.

---

## 8. What not to do

* **Wasm GC** for objects: breaks P-7 (wasmi, w2c2) and deterministic freeing.
* **Deferred, coalesced or sliding-view RC; LXR/RC Immix-style heaps**: need stack maps or moving and delay freeing; peak memory rises, against the equivalence rule.
* **Biased or atomic-avoiding RC**: we have no threads; nothing to gain.
* **Region/arena inference without an escape proof**: keeps dead objects (peak memory) and changes OOM behaviour.
* **Fast-math, FMA contraction, float reassociation** without a law at the required evidence level (D-49, `ir.md` section 6).
* **Executor-specific fuel tables or "cheaper on the JIT" fuel**: breaks D-48.
* **Search at compile time** (superoptimisation, unbounded e-graph saturation, online-learned heuristics): breaks reproducible output (P-9). Offline results frozen as rules are fine.
* **Unchecked w2c2 or `-ftrapv`-like tricks for untrusted code**; **`restrict` without an IR proof** (8.Direct only).
* **`wasm-opt --ignore-implicit-traps` / traps-never-happen**: deletes trapping code.
* **Ropes, slice views, small strings in the handle**: already excluded by D-47 (ABI 1.0 string layout).
* **Optimising for fuel alone**: fuel rewards code layout (the memory ledger showed restructuring can cut fuel without less work). Always report wall time next to fuel.
* **Quoting literature speed-ups as our expected gains.**

---

## 9. Open questions

1. ~~Owner: contract extension for borrowed block parameters?~~ **Answered 2026-12-02: yes, in 8.Perf** ("worst case we roll the language back to an earlier commit; nothing is guaranteed before 1.0"). Also decided: every ranked item goes into 8.Perf, applied one at a time and cumulatively, each measured and attacked before the next (appendix A).
2. Owner: should the OxiPerf runs add a Pulley (Wasmtime interpreter) row next to wasmi, to decide whether wasmi stays the server interpreter?
3. Lead: AWFY ports could use `struct` for CD's `Vector2D`/`Vector3D` (upstream uses classes). Keep the port faithful (classes) and let scalar replacement handle it?
4. Lead: Google Scholar queries (run 2026-12-02; results in section 4.7):
   * `"borrow inference" "reference counting" mutable objects 2022..2026`
   * `"cursor inference" OR "borrowed references" Nim ARC evaluation`
   * `"type-based alias analysis" "reference counting" elimination`
   * `"escape analysis" "reference counting" "scalar replacement" WebAssembly`
   * `"Perceus" imperative OR "mutable" OR "object-oriented" reference counting reuse`
   * `"interpreter" "fuel" OR "gas metering" WebAssembly overhead deterministic 2023..2026`
   * `"copy-and-patch" WebAssembly OR "baseline compiler" 2023..2026`
   * `Brandon Driscoll "borrows with lifetimes" Morphic` (full text of the OOPSLA 2026 paper: benchmark list, which programs had no increments, behaviour with mutation)
5. ~~Lead/owner: full texts wanted from the library.~~ Delivered by the owner on 2026-12-03 and read in full (section 4.8).

---

## Appendix A. 8.Perf sub-stage order (owner decision 2026-12-02)

Every ranked item of section 7 goes into 8.Perf, **one at a time and cumulatively**: implement one sub-stage, measure it (deterministic numbers locally, wall time with OxiPerf on GitHub before/after on the same runner), run its BAD ACTOR round, merge, and only then start the next on top of it. The "before" of each sub-stage is the merged result of the previous one. The roadmap entry is the lead's; this appendix is the input.

**Common to every sub-stage** (not repeated below):
* *Deterministic check*: the 8.Perf equivalence harness (opt 0 vs opt N: results, trap kinds, log lines, leak counts; fuel/OOM differences only in the allowed direction; first-call fuel never above opt 0); Linked vs LinkedDebug (`stale_object`); the static RC model clean on all optimised IR; `run(1)` fuel, result and collector counters of all 14 AWFY ports and the 6 own workloads recorded in the sub-stage's notes (these numbers are exact and reproducible, so any change is visible without timing).
* *OxiPerf*: the full suite on GitHub, 30 invocations x 10 iterations, every engine (wasmi, wasmi without fuel, Wasmtime, w2c2, w2c2-unchecked, Node). A sub-stage is kept if it gains on its target benchmarks and passes the 8.Lab non-inferiority rule (upper bound of the 95% interval of new/old below 1.02) on all others; a loss is a revert, not a tuning loop.
* *Switch*: each sub-stage adds its own `--unstable-opt=<name>`-style switch or an opt-level gate so it can be turned off alone for the differential and for bisection.
* *Rollback*: each sub-stage is one merge commit; revert it alone. Because they are cumulative, a revert of an early one may require reverting the later ones that depend on it (dependencies listed).

| sub-stage | change | expected gain [P] (w2c2 wall time unless stated) | extra deterministic check | OxiPerf benchmarks to compare | BAD ACTOR focus | rollback note |
|---|---|---|---|---|---|---|
| **8.Perf.2a** native build flags | w2c2 C build with `-flto` (or one C file) and `-O3`; `-ffp-contract=off` kept; PGO later as a separate step with a committed profile | object rows 10-40%, numeric 0-10% | trap-parity differential w2c2 vs wasmi on the corpus; float-bit differential (no contraction slipped in through LTO) | all, w2c2 and w2c2-unchecked rows; build time recorded | none beyond trap/float parity (no semantic change) | build flags only; independent of everything else |
| **8.Perf.2b** robust OOM collection | out-of-memory recovery no longer depends on which candidates are buffered (for example a full `collect_cycles` bounded by heap size before reporting OOM); runtime only | none by itself; enables 2c | the 2-cycle stress test and new cycle shapes survive at the memory limit at least as far as before; collector work units bounded | all (must be neutral) | cycle shapes at the memory limit (rings, long lists, self-capturing closures), frame-time bound of `oxi_gc_step`, undo log under OOM | runtime only; 2c depends on it |
| **8.Perf.2c** relax R5 + type-graph reachability | drop R5 (or keep it only where 2b's tests still need it); `dangerous`/`acyclic` use the monomorphised field graph (closures and union variants included), with the destruction-queue caveat of 4.1.1 | List 2-3x, Towers 1.4-2x, Richards 1.3-1.8x, DeltaBlue 1.2-1.5x; Havlak, CD 1.1-1.3x; larger on wasmi | static RC removed per AWFY port (from today's 0-9%); `run(1)` fuel per port | List, Towers, Richards, DeltaBlue, Havlak, CD; Map/Set, tree as control | use-after-free: aliasing through closures, unions, `opt`/`unopt` chains, generic instantiations sharing field types, a drained queue or OOM collection inside the window | revert restores slice-1 rules; 2d-2e build on its predicates |

Note for 8.Perf.2c (2026-12-03): GPU handles (`Resident<T>`, stage 8.3d) are RC objects with an asynchronous end of life (their buffer is released only after the GPU fence); the type graph must model them as such and elision must never shorten that window. See the 8.3d section of the roadmap.
| **8.Perf.2d** cursors (borrowed block parameters) | IR contract extension in `ir.md` section 4 (owner-approved): a managed block parameter may be *borrowed* when every incoming value is protected for the whole loop; the static model checks it; the lowering/optimiser marks loop variables that only walk structures | List: walk loop loses all RC (`run(1)` fuel target about 1.2 M from 16.3 M); Havlak `findSet`, Towers, DeltaBlue lists | List `run(1)` fuel near 1.22 M; peak pages never above the previous sub-stage (the frame-limited warning of 4.7: a borrow must not extend a lifetime; Brandon et al. saw +2.5% peak memory on one of 13 benchmarks); no borrowed block parameter alive at an `is_unique` of the same root (Brandon et al.'s `unify` lost 6.4% of in-place updates to exactly this) | List, Havlak, Towers, DeltaBlue, tree | stores in the loop that drop the walked structure, calls in the loop, `pop`, reassignment of the root, nested and irreducible-looking loops, a borrowed parameter passed to an `own` parameter | contract change: revert together with the `ir.md` text; nothing later depends on it except 2e's heuristics. Literature (4.8): Park and Goldberg 1991 give the "shorter-lived reference needs no counting" argument; Brandon et al. 2026 show the general inference for pure code and state (section 6.6) that reads of mutable references must be owned, so our mutation side condition is required, not optional |
| **8.Perf.2e** small-function inliner | IR inliner: non-recursive callees under a fixed size bound, deterministic order, per-caller code-size budget; runs before RC elision | Havlak 1.3-1.6x, Richards, DeltaBlue, CD 1.1-1.3x; widens 2c/2d windows | inlined call sites and module size per program; first-call fuel never above opt 0; wasmi region fuel checked per corpus program | Havlak, Richards, DeltaBlue, CD, Json; numeric rows as control | fuel non-monotonicity (region charging), code-size bombs (deep chains), recursion through closures, traps keeping the same source location | independent pass; revert alone |
| **8.Perf.2f** allocation fast path (planned slice 2) | inline size-class pop in generated code; array header + data in one block when the capacity is known; exact growth for known sizes; drop specialisation for known types | Storage 1.3-2x; Havlak, CD, Json 1.2-1.5x | `live_objects`, `live_bytes`, peak pages identical to the previous sub-stage; BL06 fuel table | Storage, Havlak, CD, Json, Bounce, Map/Set, string_template | runtime invariants from `implementation.md` (pending queue, last free block, slab `used`), LinkedDebug, OOM inside the fast path | runtime + codegen pair; revert together |
| **8.Perf.2g** escape analysis + scalar replacement | SSA escape analysis (see 4.7: Soares-Góes style); non-escaping class objects and COW structs become locals; partial escape later | CD 1.5-2x; Havlak `findSet` Vector; struct-heavy user code; NBody small | allocations per `run(1)` (new static and dynamic counter) before/after; COW (`is_unique`) tests unchanged | CD, Havlak, NBody, tree, sort | struct copies that must stay copies, escape through closures or host calls, a trap in the middle of a replaced object's life (same trap, same point, same logs) | pass-local; revert alone; 2i may use its analysis |
| **8.Perf.2h** bounds-check elimination + loop hoisting | ABCD-style proofs on our SSA; hoist `array.len` and data pointer (D-47 item 4, own Opus BAD ACTOR) | Sieve, Permute, Queens, sort, matmul 10-30% on wasmi, less on w2c2 | out-of-bounds fuzz: same trap at the same point opt 0 vs opt N; 30k sort within 10M fuel | Sieve, Permute, Queens, Mandelbrot, sort, matmul, json_tokenize | `push`/`pop` in the loop, two names for one array, index overflow, known-attack row 4.17 | pass-local |
| **8.Perf.2i** reuse with a frame-limited bound | Perceus-style reuse tokens (a freed block of the right size class reused by the next allocation in the same function), only where the bound holds; first target: chained calls whose intermediate is unique by construction (the one idea worth keeping from Ogilvie 2024, 4.8) | little on AWFY; struct COW updates, functional-style user code | peak pages never above the previous sub-stage; leak counts | tree, map_set, Storage, CD | peak memory, reuse across a trap, a block still seen by another reference | depends on 2f's allocator path |
| **8.Perf.2j** closure call specialisation | a closure call whose target is proven (or guarded) becomes a direct call, then inlinable | Richards 1.1-1.3x | closure-replacement tests; Richards `run(1)` fuel | Richards, DeltaBlue | closure replaced at run time, captured state mutation, guard failure path | independent |
| **8.Perf.2k** `wasm-opt` (if 8.2b adopts it) | Binaryen on the final module, never with trap-ignoring flags | 5-20% on wasmi and Wasmtime | trap-parity and NaN-bits differential; fuel monotonicity across the corpus | all | trap deletion, NaN handling, a Binaryen bug (pin the version) | build step; revert alone |
| **8.Perf.2l** metering card (for 8.2b slice 2, not an optimisation of programs) | evaluate DeCl-style "subtract per block, check at host calls and back-edge batches" against "check every block" for the D-48 native counters | metering overhead toward the 3% D-50 threshold | units identical on every executor for finished runs; out-of-budget reported with the same trap kind and unit count | all, with and without budget counters | a host reading guest state after the budget ran out, a loop with no host calls (the back-edge batch must bound it); compare also Zaeske et al. 2025's per-block check at branches and their polled "handbrake" flag for deterministic pause points (4.8) | belongs to 8.2b; listed here so the order is visible |

8.Lab cards (e-graphs with law rules, copy-and-patch tier, Pulley row, guard-page w2c2, frozen-region RC, offline superoptimised fast paths, Isomer-style layout annotations) stay outside this order and follow the 8.Lab process.

---

## 10. Sources

Bibliographic record and abstract checked for this note `[S]` (full text not opened unless stated):

* Z. Yedidia, G. Ramseyer, D. Mazières. *Deterministic Client: Enforcing Determinism on Untrusted Machine Code.* USENIX OSDI 2025, pp. 633-649, <https://www.usenix.org/conference/osdi25/presentation/yedidia> (**full text read**: metering schemes, Table 4).

* W. Brandon, B. Driscoll, F. Dai, J. Ragan-Kelley, M. Milano, A. Aiken. *Fully-Automatic Type Inference for Borrows with Lifetimes.* PACMPL 10 (OOPSLA1), Article 113, 2026, DOI [10.1145/3798221](https://doi.org/10.1145/3798221), with its supplemental material (same DOI); artifact DOI 10.5281/zenodo.16605090 (**full text read**).
* Y. G. Park, B. Goldberg. *Reference Escape Analysis: Optimizing Reference Counting based on the Lifetime of References.* PEPM 1991, pp. 178-189, DOI [10.1145/115865.115883](https://doi.org/10.1145/115865.115883) (**full text read**).
* G. Ogilvie. *Automatic Memory Reuse of Immutable Data in Kotlin.* MSc thesis, Utrecht University, 2024 (**full text read**).
* W. Zaeske, A. C. Önem, F. Hartung, U. Durak. *On the Design of a WebAssembly Interpreter for Safety Critical Avionics Applications.* DASC 2025 (**full text read**).
* W. Zaeske, P. Siegl, F. Hartung, F. Bauriedl, N. Bär, U. Durak. *Beyond Source Compatibility: WebAssembly as a Stable ABI for ARINC 653 Applications.* arXiv [2611.00891](https://arxiv.org/abs/2611.00891), 2026 (**full text read**).
* M. A. Ertl, B. Paysan. *Code-Copying Compilation in Production: An Experience Report.* KPS 2025 proceedings; also EuroForth 2025 (**full text read**).
* A. Lorenzen, D. Leijen. *Reference Counting with Frame Limited Reuse.* ICFP 2022, DOI [10.1145/3547634](https://doi.org/10.1145/3547634).
* A. Lorenzen, D. Leijen, W. Swierstra, S. Lindley. *First-Order Laziness.* ICFP 2025, DOI [10.1145/3747530](https://doi.org/10.1145/3747530).
* J. Teeuwissen. *Reference Counting with Reuse in Roc.* MSc thesis, Utrecht 2023, <https://studenttheses.uu.nl/handle/20.500.12932/44634> (abstract).
* Nim destructors / ARC-ORC documentation, cursor inference (`doc/destructors.md` in the Nim repository; <https://nim-lang.org/docs/destructors.html>).
* M. Parkinson, S. Clebsch, T. Wrigstad. *Reference Counting Deeply Immutable Data Structures with Cycles.* ISMM 2024, DOI [10.1145/3652024.3665507](https://doi.org/10.1145/3652024.3665507).
* L. Stadler, T. Würthinger, H. Mössenböck. *Partial Escape Analysis and Scalar Replacement for Java.* CGO 2014, DOI [10.1145/2544137.2544157](https://doi.org/10.1145/2544137.2544157) (the DOI the doi.org link in the search results uses; Wikipedia gives a different prefix, not checked).
* D. Racordon, D. Shabalin, D. Zheng, D. Abrahams, B. Saeta. *Implementation Strategies for Mutable Value Semantics.* JOT 21(2), 2022; precursor arXiv [2106.12678](https://arxiv.org/abs/2106.12678) (abstracts).
* H. Xu, F. Kjolstad. *Copy-and-Patch Compilation.* OOPSLA 2021, DOI [10.1145/3485513](https://doi.org/10.1145/3485513), arXiv 2011.13127.
* B. L. Titzer. *A Fast In-Place Interpreter for WebAssembly.* OOPSLA 2022, DOI [10.1145/3563311](https://doi.org/10.1145/3563311), arXiv 2205.01183.
* Wasmtime documentation, *Using Pulley*: <https://docs.wasmtime.dev/examples-pulley.html>.

Reused from the memory-performance verification ledger `[L]`: A. Reinking, N. Xie, L. de Moura, D. Leijen, *Perceus: Garbage Free Reference Counting with Reuse*, PLDI 2021, MSR-TR-2020-42 v4 (<https://www.microsoft.com/en-us/research/publication/perceus-garbage-free-reference-counting-with-reuse-2/>); S. Ullrich, L. de Moura, *Counting Immutable Beans*, IFL 2019, arXiv [1908.05647](https://arxiv.org/abs/1908.05647); J. Choi, T. Shull, J. Torrellas, *Biased Reference Counting*, PACT 2018, DOI [10.1145/3243176.3243195](https://doi.org/10.1145/3243176.3243195); LXR, PLDI 2022, extended arXiv [2210.17175](https://arxiv.org/abs/2210.17175); wasmi 2.x fuel model and changelog; measured runtime per-operation fuel (retain 41, non-final release 120, is_unique 10).

Seen on Google Scholar `[Sch]` (2026-12-02, owner's browser; see 4.7 for each): Yi, Toka (arXiv 2606.01974); Davis, Pai, Palit (arXiv 2611.33490); Peng et al., GoFree; Guyer, McKinley, Frampton, Free-Me (PLDI 2006); Soares, Góes, Escape Analysis for SSA Form; Hughes, Tratt (PACMPL 2025); Nitu et al. (2022); Zaeske et al. (2023); Mitenkov (ETH 2023); Zhou et al., DTVM (arXiv 2025); Khan, Malik, Hasanov (IEEE Access 2026); Zhang et al. (TOSEM 2025); Titzer, CGO 2024; Kocourek, Křikava, Vitek (2025, 2026); Moron, Wallentowitz (2023); Gyurgyik et al., Isomer (arXiv 2026).

Cited from memory, not verified here `[U]` (check before quoting): Anton Lorenzen, *Optimizing Reference Counting with Borrowing* (thesis 2021); A. Lorenzen, D. Leijen, W. Swierstra, *FP²: Fully in-Place Functional Programming*, ICFP 2023; Pinto, *Perceus for OCaml* (2023); Swift SIL ownership (OSSA) documentation; Lobster memory-management documentation; L. P. Deutsch, D. G. Bobrow, CACM 1976; Y. Levanoni, E. Petrank, OOPSLA 2001 / TOPLAS 2006; R. Shahriyar et al., RC Immix, OOPSLA 2013; D. Bacon, V. T. Rajan, ECOOP 2001; J.-D. Choi et al., escape analysis, OOPSLA 1999; J. Dolby, A. Chien, object inlining, PLDI 2000; D. Leijen, B. Zorn, L. de Moura, mimalloc, APLAS 2019; M. Tofte, J.-P. Talpin, Information and Computation 1997; D. Grossman et al., Cyclone regions, PLDI 2002; M. Willsey et al., egg, POPL 2021 (DOI 10.1145/3434304); Y. Zhang et al., egglog, PLDI 2023 (DOI 10.1145/3591239); Cranelift aegraph design notes; R. Sasnauskas et al., Souper, arXiv 1711.04422; E. Schkufza, R. Sharma, A. Aiken, STOKE, ASPLOS 2013; R. Bodík, R. Gupta, V. Sarkar, ABCD, PLDI 2000 (DOI 10.1145/349299.349342); A. Diwan, K. McKinley, J. E. B. Moss, type-based alias analysis, PLDI 1998; N. Lopes et al., Alive2, PLDI 2021; M. Trofin et al., MLGO, arXiv 2101.04808; Y. Shi, K. Casey, M. A. Ertl, D. Gregg, VEE 2005; M. A. Ertl, D. Gregg, JILP 2003; Wasmtime Winch; Wasm 3.0 feature list; guard-page bounds checking in w2c2.
