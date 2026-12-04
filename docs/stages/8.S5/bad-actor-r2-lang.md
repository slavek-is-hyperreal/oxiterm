# 8.S5 round R2, language fixes from R1: BAD ACTOR report

Reviewed: branch `worktree-agent-a469013635621982f` at 9956ab6 (BA-3 `uninit`, BA-4 null-narrowed `===`, BA-5 nullable
`switch` exhaustiveness, S5-R1-06 `array.const`, S5-R1-16 any integer array index), 2026-12-04.
Tests: `oxiscript/oxiscript-lower/tests/bad_actor_s5_r2.rs` (10 tests; every program passes `oxi check`, must lower and run
with the expected log, free every object, and match the Stub runtime), `oxiscript/oxiscript-check/tests/bad_actor_s5_r2.rs`
(3 tests) and `oxiscript/oxiscript-ir/tests/uninit.rs` (`uninit_is_never_read`).

**Verdict: merge after the fixes on this branch.** The five changes held. The attacks on the narrowing that BA-4 relies on
found two older bugs of the class "`oxi check` accepts, the lowering rejects" (both on `main` as well, checked on a build
of origin/main ebc635e), one of them a compiler panic. They are fixed here.

## Findings

| Id | Severity | Finding | Status | Commit |
|---|---|---|---|---|
| BA-R2-01 | medium | A field path narrowed to `null` (`if (s.f === null) { const z: i32 \| null = s.f; }`, also `s.f ?? 4`, `{ f: s.f }`, `this.f` in a method, a call argument) passed `oxi check` and failed in the lowering with `OXS-E0700: a bare null value without a nullable context`. This is the "`const z = s.f;` after `s.f === null`" item of the brief: `const z = s.f;` without a type is `OXS-E0103` (cannot infer the type of `null`, as for a local narrowed to `null`; precision, kept), the typed forms were the bug. Pre-existing on main | fixed: a path narrowed to exactly `null` lowers like a local narrowed to `null` (no read, the typed null of the context) | f4fc7aa |
| BA-R2-02 | high | An operand of type `never` next to a value of another type: `` `${fail() === 5} ${fail() + 1} ${5 === fail()} ${fail() < 2}` `` (with `fail(): never`) **panicked the compiler** (`value expected`; each part alone compiled); a local or field narrowed to `never` in unreachable code (`let h: i32 \| null = null; if (h !== null) { h === 5 }`, `h + 1`, `h < 1`, `` `${h}` ``, `-h`, `h = h + 1`, `h === null \|\| h === 5`) failed with `OXS-E0702` (mismatched `cmp`/`add` operand types) or `OXS-E0700` (converting to text). BA-4 makes such comparisons reachable from more code. Pre-existing on main | fixed: the checker records a `never` -> `T` coercion where the context needs a `T` (expected type, the other operand of `===`/arithmetic/ordering, a template part); the lowering traps `unreachable` at a path narrowed to `never` and gives the context a dummy in the dead block; a binary of type `never` emits nothing | f4fc7aa |
| BA-R2-03 | low | BA-3 follow-up asked in the brief: the verifier accepted `uninit` as an operand of `getfield`, `call`, `retain`, `ret`. A future lowering bug reading the placeholder would read through address 0 | fixed: the result of `uninit` may only be released, passed as a branch argument or written as a `setfield` value (the cell of a captured `let x: T;`, found by this round's own test); every other direct use is rejected. Uses through block parameters stay the checker's definite assignment (a data-flow rule would reject valid joins from dead arms) | f4fc7aa |
| BA-R2-04 | low | Duplicate labels in a `switch` over `Color \| null` (`case Color.Red` twice, `case null` twice; on main with a `default`) were accepted silently; on a plain `Color` the same is `OXS-E0116`. Not unsound (first match wins). Pre-existing on main | fixed: `OXS-E0116` | f4fc7aa |
| BA-R2-05 | low | `OXS-E0101` for `Color \| null` / `bool \| null` said "does not handle: non-null values" also when only one member was missing | fixed: names the missing members (`Color.Green, Color.Blue`, `false`); open inner types keep "non-null values" | f4fc7aa |

## Attacks that held

**S5-R1-16, any integer index.** `i8`/`i16` negative, `u32` from 2^31 to 2^32-1, `i64`/`u64` at 2^31, 2^31+1, -2^31,
-2^31-1, 2^32+1, 2^32+2, `u32::MAX`, `i64::MIN`, `u64::MAX`, 2^63: all trap `bounds` (read, write, `+=`, `++`, `?.[]`), none
wraps into range. Side effects in array, index and value are evaluated once each, left to right (`AiVAuVOj`), also for a
compound assignment with a `u8` index and for `?.[i64]`. Nested `m[j][j] = 99` with `j: i64`, `for of` with a `u8` counter.

**S5-R1-06, `array.const`.** A seeded differential (`fuzz_array_const_against_element_path`, all 11 scalar element types,
32 to 71 elements, extremes, `-0.0`, denormals, `f32::MAX`, negated integer literals in float arrays incl. `-0`, the default
seed plus `OXI_FUZZ_SEED` 1..40 locally) compares the literal (asserted to take `array.const`) with the same elements built
by two literals below the threshold and `concat`, element by element, floats by their bits: all equal. No aliasing: two calls,
a loop, two equal literals in one function, an `i32[]` and a `u32[]` sharing one blob, `push` on one copy. `i64::MIN`,
`u64::MAX`, 2^63, `bool`. Managed elements and a non-constant element never take the path; `-(1)` and `- 2` do. The
optimiser cannot merge two `array.const` (they are allocations with an effect); there is no other IR consumer than the Wasm
backend. Blob names (`b<n>`) cannot collide with string data (`s<n>`, helper data `lw_*`), and the verifier rejects duplicate
data names. NaN payloads cannot be written as literals. Note, not a finding: the IR verifier trusts `DataDecl::bytes()` for a
`raw` declaration built in code with invalid hex (the parser rejects it), which only the lowering produces.

**BA-4.** Narrowing to `null` across loops (`for`, `while` with the assignment after the comparison), closures that assign
the variable (before or after), a closure created while narrowed and called after the assignment, re-assignment to `null`,
`&&`/`||`: every result correct. A field path narrowed to `null` still gets `OXS-E0110` for `s.f === 5` (by design, only
locals).

**Narrowing to `null` of a field, now trusted by the lowering (BA-R2-01).** Class fields are never narrowed (`a.f !== null`
then `a.f.byteLength` is `OXS-E0105`), so a write through an alias (`b.f = "x"` with `b = a`, `g(a)`, a closure) is always
seen. Struct fields: a closure writing `s.f`, a `mutating` call `s.set()`, a nested `w.s.f`: the read after it gives the
written value. A loop that assigns after an `x !== null` test logs on the later iterations (no `never` trap reached).

**BA-5.** All members plus `case null`, grouped labels, `null` first, `default` with full coverage, an enum without members
(`case null` alone is exhaustive and correct), `switch` expressions over `Color | null` and `bool | null`, a missing member in
a `switch` expression, a label of another enum (`OXS-E0100`), a label through a `const` alias (not counted, conservative).

## Commands

`cargo test -p oxiscript-lower --test bad_actor_s5_r2`; more fuzz: `OXI_FUZZ_SEED=<n>` with the same command.
`cargo test -p oxiscript-check --test bad_actor_s5_r2`, `cargo test -p oxiscript-ir --test uninit`.
