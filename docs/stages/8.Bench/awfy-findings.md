# Are We Fast Yet in OxiScript: findings for 8.S5

Written 2026-12-02 while porting the 12 missing Are We Fast Yet (AWFY) benchmarks (Bounce, List, NBody, Permute,
Queens, Storage, Towers, Richards, DeltaBlue, Havlak, Json, CD) to OxiScript. Every program passes `oxi check`
and produces upstream's verified result in wasmi and in Node (tiny sizes, local; no timing was taken locally).
This file lists what the language, checker, lowering and library got in the way of, with a minimal repro each
and the workaround used in the port (the workaround is also described in each suite's `README.md`). Nothing was
hacked around silently. Items 1 to 4 are compiler bugs (the checker accepts a program the lowering rejects, or
narrows wrongly); items 5 to 9 are language gaps for the 8.S5 list; items 10 to 13 are notes.

## Compiler bugs

**Status 2026-12-03 (8.S5 round R1, branch `gate/s5-r1b`): F-1 to F-4 are fixed, with regression tests; one remaining
imprecision is listed under F-4.** Decisions in short: F-1 and F-2 by supporting the program in the lowering (the checker
was right to accept: `null` equals only `null`; definite assignment is proven), F-3 and F-4 by making the narrowing rule
precise in the checker (a field write cannot change what a variable is) while keeping every rule that is needed for
soundness. No new reason code: nothing that was rejected before is rejected differently, nothing is newly rejected.

### F-1. Equality between a nullable and a non-null value passes `oxi check` and fails in the lowering (`OXS-E0702`)

Seen in: DeltaBlue, Havlak, CD, Json (the first three ports failed to build until every such comparison was
rewritten). Affects `T | null === T` for classes, `string`, and numbers; also `T | null === T | null`.

```oxs
class B {
  next: B | null = null;
}

function same(a: B, b: B | null): bool {
  return a === b;
}

export function main(): void {}
```

`oxi check`: ok. `oxi build`: `OXS-E0702: @same.5: block entry0: comparison needs equal operand types and a bool
result`. Same with `(xs: (i32 | null)[], v: i32) => xs[0] === v` and `string === string | null`.
Workaround: narrow first (`if (b !== null && a === b)`), or a helper such as `same(a, b)` that tests for null
first. The red-black tree of CD needed a `same`/`sameNode` helper for 11 comparisons.
Expected: either accept (null is never equal to a non-null value) or reject in the checker with a real code.

**Status: fixed in the lowering (`oxiscript-lower`, `Fx::nullable_equality`).** The checker is right to accept: `===`
between `T | null` and `T`, or between two nullable values, is well defined (a null equals only a null; otherwise the
inner values are compared, by identity for classes). The lowering now branches on the null tests and compares the
unwrapped values (also for a local that the checker narrowed to `null`). Tests: `oxiscript-lower/tests/s5_r1_findings.rs`
(`f1_equality_with_nullable_operands`: class, string, numbers, bool, enum; one side narrowed, either order, inside `&&`,
`?:` and loops; leak-free).

### F-2. `let x: T;` without an initialiser, assigned in both branches of an `if`, fails in the lowering (`OXS-E0700`)

Seen in: Havlak `ControlFlowGraph.createNode`, Json `endCapture`.

```oxs
class B {
  n: i32 = 0;
}

class M {
  items: (B | null)[] = [];

  get(i: i32): B {
    let node: B;
    const existing = this.items[i];
    if (existing !== null) {
      node = existing;
    } else {
      node = new B();
    }
    return node;
  }
}

export function main(): void {}
```

`oxi check`: ok (definite assignment accepted). `oxi build`: `OXS-E0700: a variable without a lowering slot`
(`oxiscript-lower/src/expr.rs`, `read_key`; the message names no function, a bisect over the 900-line Havlak file
took most of an hour). Workaround: initialise at the declaration (`const node = existing ?? new B();`).

**Status: fixed in the lowering.** The variable had no slot because a non-null reference has no value to start from.
It now starts as a null of its own type (the IR verifier accepts `null` typed as a non-null `ref` or `fn` type; definite assignment,
already proven by the checker, guarantees it is never read before the first assignment, and releasing null is a no-op).
Tests: `uninit_decl.oxs` in `oxiscript-lower/tests/fixtures/s5_r1/` (class, struct, union, closure, string, array,
captured by a closure); an assignment that happens only inside a loop body stays `OXS-E0118` at the use after the loop
(`oxiscript-check/tests/s5_r1_narrowing.rs`, `uninit_assigned_only_in_a_loop_is_still_rejected`).

### F-3. Null narrowing is lost inside a closure that writes a field of the narrowed parameter (`OXS-E0105`)

Seen in: Richards (the task functions are closures over the scheduler).

```oxs
class P {
  v: i32 = 0;
}

function c(p: P | null): i32 {
  const f = (q: P | null): i32 => {
    if (q === null) {
      return 0;
    }
    q.v = 1;
    return q.v;
  };
  return f(p);
}

export function main(): void {}
```

`q.v = 1` and the following `q.v` report "`q` may be null here" although the guard returns. Reading only
(`return q.v`) is fine. Workaround: the closure only forwards to a method (`(w, d) => this.handlerFn(w, d)`).

**Status: fixed in the checker.** The pre-pass that finds "names assigned in a closure" counted `q.v = 1` as an assignment
to `q`. It now separates the variable being rebound (`q = ...`, every fact about it dies) from a write through it
(`q.v = ...`, `q.d[i] = ...`: only facts about fields below `q` can change; a class reference, nullness and a union variant
cannot, the discriminant is read-only `OXS-E0109`). Soundness kept and tested (`oxiscript-check/tests/s5_r1_narrowing.rs`):
a closure or loop that rebinds the variable still loses the narrowing; a write to a narrowed struct field in a loop or in a
closure called later still loses it; and a closure created while a struct-field fact holds no longer inherits it when the
function writes that field (or calls a `mutating` method on the struct) anywhere, before or after the closure is created.
That last case looks, by code inspection (not reproduced on the base commit), like it was already a hole for `mutating` calls before this round; it is closed.

### F-4. Null narrowing is lost after a loop whose body writes a field of another object (`OXS-E0105`)

Seen in: Richards worker task.

```oxs
class P {
  v: i32 = 0;
  d: i32[] = [0, 0];
}

class D {
  count: i32 = 0;
}

function loopNarrow(work: P | null, data: D): i32 {
  if (work === null) {
    return 0;
  }
  work.v = 0;
  for (let i = 0; i < 2; i++) {
    data.count += 1;
    work.d[i] = data.count;
  }
  return work.v;
}

export function main(): void {}
```

Errors on `work.d[i]` and on `return work.v` (the version without the loop is accepted). Workaround: copy the
narrowed value into a `const w: P = work;` after the guard.

**Status: fixed in the checker** (same change as F-3: a field or element write at the loop head no longer counts as a
rebinding of the root variable). Writing a field of a *different* object never touched the narrowed local; writing a field
of the narrowed object cannot change whether the local is null. The fix made the lowering run into a separate bug,
S5-R1-22 in [friction-r1.md](../8.S5/friction-r1.md) (a field write through an `S | null` struct variable narrowed to `S`),
fixed too. **Remaining imprecision (not unsound, rejected before this round too):** for a *struct* variable, a field write in a
loop or closure (`s.n += 1`) still drops the narrowing of every field path below the variable (`s.inner !== null` no longer
holds after the loop) because the pre-pass tracks names, not field names; narrowing of the variable itself is kept. Per-field
tracking is a possible later refinement.

## Language gaps

### F-5. An interface cannot be the type of a value (`OXS-E0115`); no `extends`

Every AWFY macro benchmark is an object-oriented hierarchy (Richards tasks, DeltaBlue constraints, Json values,
Havlak and CD collections). `interface Shape { area(): i32; } class Holder { items: Shape[] = []; }` gives
`OXS-E0115: interface Shape cannot be used as the type of a value yet: interfaces are generic bounds only`.
Workaround: one class with a `kind` field and a `switch`/`if` chain in every method (DeltaBlue `Constraint`,
Json `JsonValue`), or a union of fields (Richards `TaskData`), or a generic bound that is monomorphised (CD's
`RedBlackTree<K extends Comparable<K>, V>` works). This is the biggest deviation from upstream in the suite and the
one that most changes what a benchmark measures (no virtual dispatch is measured at all).

### F-6. `===` is not defined on a type parameter (`OXS-E0110`)

AWFY's `som` Vector/Set/IdentitySet/IdentityDictionary compare elements by identity.

```oxs
class Vec<T> {
  storage: (T | null)[] = [];
  at(i: i32, x: T): bool {
    return this.storage[i] === x;
  }
}

export function main(): void {}
```

`operator === cannot be applied to types T | null and T`; with `T extends SomeInterface` it is still `T` and `T`.
Workaround: ports of the identity collections per element type (Havlak: `BBSet`, `LoopSet`, `IntSet`, `BBDict`),
and `Vector.remove` as a function over the concrete element type (DeltaBlue). A bound such as `T extends class`
(identity-comparable) or an `identical(a, b)` intrinsic would remove about 150 lines of duplicated collections.

### F-7. A class cannot have a non-null field of its own type, and `this` is gated in a constructor (`OXS-E0115`, `OXS-E0119`)

Havlak's `UnionFindNode.parent` is initialised to the node itself.
`class N { parent: N; constructor() { this.parent = this; } }` gives `OXS-E0115: N contains itself by value`
(although a class is a reference) and `OXS-E0119: this cannot be used before every field is assigned`.
Workaround: `parent: N | null = null` and an accessor `up(): N { return this.parent ?? this; }`, one extra branch
on the hottest loop of the benchmark (union/find).

### F-8. No `\b` and `\f` string escapes (`OXS-E0013`)

Json's escape reader appends `'\b'` and `'\f'`. `\x08` and `\x0C` work (used). Minor, but a JSON library
written in OxiScript hits it immediately.

### F-9. No exceptions: every upstream `throw` became a flag

Towers (illegal move), Richards (`findTask`), DeltaBlue (cycle, unsatisfiable required constraint, failed
self-checks), Json (parse errors), CD/Havlak (none). They are failure paths that never run for the verified
inputs, so the measured path is unchanged, but each port needed a `failed` field or a sentinel to keep the
program total. `Result` would have forced a signature change through the whole parser (Json) or planner
(DeltaBlue), which upstream does not have.

## Notes

### F-10. Havlak is very expensive on wasmi: 11.9 billion fuel per iteration at `n = 1`

The smallest size upstream verifies (`innerIterations = 1`: 51 loop-finding passes over a 5213-node graph) costs
11 916 695 625 fuel, about 5 s per iteration at wasmi's usual 2 to 2.5 billion fuel per second. With 3 warm-up
and 10 timed iterations per invocation and 30 invocations that is hours for the wasmi row alone (and the same
again for `oxiscript-wasmi-nofuel`), so the lead should decide how to run Havlak on GitHub (fewer invocations,
or `--workloads` split). There is no smaller verified size. For comparison the other macro sizes chosen
(from fuel, not from time) are 0.2 to 0.3 billion fuel, except NBody at the upstream default of 250 000 steps
(1.0 billion, about 0.45 s).

### F-11. Default recursion limit (512) was enough

Havlak, List, CD, Richards and DeltaBlue all ran with `max_recursion_depth: 512` (checked with a temporary
change, not kept). Deep recursion is therefore not a problem for wasmi here; Wasmtime and w2c2 have their own
stack limits that only the first GitHub run will show.

### F-12. `Math.sin`/`Math.cos` agree with V8 on CD

CD uses them to place the aircraft. The collision counts match upstream and Node for n = 2 (42), 10 (390) and
100 (4305, wasmi only), so the deterministic `std/math` implementations are close enough for this benchmark.
No claim beyond the collision count is made.

### F-13. Licences: Richards and DeltaBlue are not vendored

`richards.js` and `deltablue.js` carry no licence header; both point to Mario Wolczko's Java translation of the
Sun Labs pages, whose source terms sit behind an export-control click-through
(`web.archive.org/web/20050825101121/http://www.sunlabs.com/people/mario/java_benchmarking/`) that could not be read.
The roadmap (8.Bench) already says "DeltaBlue not copied until its old licence terms are cleared". The files are not
committed: `bench/oxiperf/drivers/fetch_restricted_upstream.sh` downloads them from the pinned commit and checks
their SHA-256 (git-ignored; the workflow runs it). The OxiScript ports are our translations of that algorithm and are
committed; whether a translation is a derivative work of the Wolczko code is a question for the owner. Havlak is
Apache-2.0 (Google), CD is BSD-style (Purdue, Apple), NBody and Mandelbrot come from the Computer Language
Benchmarks Game (Revised BSD); each suite's `upstream/PIN` names the licence of its files.
