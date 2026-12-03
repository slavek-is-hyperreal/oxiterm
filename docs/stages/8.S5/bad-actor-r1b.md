# 8.S5 round R1 part b: BAD ACTOR report

Reviewed: branch `worktree-agent-a476902cc51e8e6a8` at fd5878d (AWFY F-1 to F-4 fixed, S5-R1-22, the StackBlur port), 2026-12-03.
Tests: `oxiscript/oxiscript-lower/tests/bad_actor_s5_r1b.rs` (7 tests, every program passes `oxi check` and must lower,
run with the expected log and free every object; `run_log` also compares the Stub runtime) and
`oxiscript/oxiscript-cli/tests/std_preview.rs` (`stackblur_out_of_contract`).

**Verdict: merge after the fixes on this branch.** The checker change (rebinding versus write-through in `AssignedNames`,
`any_recv` when entering a closure) held every attack. The new lowering (`nullable_equality`, the `let x: T;` placeholder,
copy-on-write through nullable places) held too. Two older bugs of the same class ("`oxi check` accepts, the lowering
rejects with `OXS-E0702`") were found next to F-1 and fixed. Both are on `main` as well (checked on a build of origin/main
aab7aea); this branch did not introduce them.

## Findings

| Id | Severity | Finding | Status | Commit |
|---|---|---|---|---|
| BA-1 | high | `u?.kind` on a `U \| null` union passed `oxi check` and failed in the lowering (`OXS-E0702: tag needs a union reference`): the discriminant read ignored `?.`; so did `u?.kind === "a"`, `const k = u?.kind`, `x.u?.kind`. Pre-existing on main | fixed (`Fx::optional_discriminant`; `discr_compare` leaves `?.` to the nullable comparison) | 41aadf9 |
| BA-2 | high | `switch` over a `T \| null` scrutinee with value labels (`string`, numbers, enums, `bool`; also `switch (u?.kind)`) passed `oxi check` and failed in the lowering (`OXS-E0702`): the label was compared with the boxed nullable scrutinee, and integer and enum labels built an IR `switch` on it. Pre-existing on main | fixed (`label_eq`: null equals only null, otherwise the inner values; no constant table on a nullable scrutinee) | 41aadf9 |
| BA-3 | low | The IR verifier now accepts `null` typed as any non-null `ref` or `fn`, everywhere, not only for the placeholder of `let x: T;`. A future lowering bug that produces a null reference would no longer be caught by the verifier; it would read through address 0 of linear memory (inside the sandbox). Today nothing reaches it: 20 probes that use, write, call or capture a placeholder before its first assignment are all `OXS-E0118` (field write, compound assignment, `++`, `mutating` call, `push`, element write, `for of`, `x = x`, template, closure created before the assignment, one arm of an `if`) | fixed in R2 (`uninit` op; the verifier accepts `null` only for nullable types) | |
| BA-4 | low | Checker precision, not soundness: `x === y` with `x` a local narrowed to `null` and `y` of a non-null type `T` is `OXS-E0110` ("`null` and `B`"), while `x === y` with `y: T \| null` is accepted. The F-1 text reads as if both were accepted. The lowering branch for the first form (`nullable_equality`, `(None, Some)` with a non-null value) is unreachable today | fixed in R2 (accepted for a local declared `T \| null`; constant result) | |
| BA-5 | low | Checker precision: `switch` over `Color \| null` or `bool \| null` with every member and `case null` is still `OXS-E0101` "does not handle: non-null values" (a `default` is needed); exhaustiveness over the inner enum or `bool` is not counted | fixed in R2 | |
| BA-6 | low | StackBlur port: a radius below 1 (out of contract) blurred the image with a meaningless window and returned plausible data silently; the original's `imageDataRGBA` throws, and its public entry points (`canvasRGBA`, `image`) return without a change | fixed (returns unchanged, README updated; `std_preview.rs` `stackblur_out_of_contract` also pins the traps for height 1 and radius 255) | 814c047 |

## Attacks that held

**1. `AssignedNames` (rebinding versus write-through).** Every case below is rejected with `OXS-E0105` as it should be:
a `mutating` method that clears `this.f` and then reads `this.f.x`; `s.a = o` and then `s.a.f.x`; a closure created while
`s.f` is narrowed, with `s.f = null` after it (straight line, nested closures two levels deep on both sides, through `w.s.f`);
a loop that sets the narrowed field to `null` on one iteration; a closure that calls a `mutating` method on the root
(`s.clear()`, `w.s.clear()`). `this = o` in a `mutating` method does not exist (`OXS-E0015`), so the `This` root that is not an
`Ident` cannot hide a rebinding. Destructuring assignment does not exist (only in declarations). Union variants cannot change by a
field write (`kind` is read-only), and `property v does not exist on type U` guards a closure created inside a `case` whose
variable or field is rebound afterwards (also in a loop of closures). The F-3 case (`p.next = null; p.n = 5` in a closure, `p`
narrowed) is accepted and runs correctly.

**2. `any_recv` when entering a closure.** Facts below a root that is written or called on anywhere in the function (before or
after the closure is created, in any closure) are dropped; facts about the root itself (its nullness) are kept unless it is rebound
anywhere. No counter-example found: struct values cannot be aliased, class fields and array elements are never narrowed, module `let`s
are never narrowed.

**3. `nullable_equality`.** A seeded differential fuzz (`fuzz_nullable_equality_against_model`, 12 programs x 24 comparisons by
default, `OXI_FUZZ_SEED` for more; 8 extra seeds run locally on the final generator) compares `T | null` / `T` / null-narrowed locals for classes (identity),
`i32`, `f64` (NaN, -0.0), `string` (by content, owned concatenations), `bool`, enums, `===` and `!==`, either order, plain, inside
`&&` and inside `?:`, against a Rust model; every operand logs a tag, so the test also checks that each side is evaluated exactly
once, left to right. All equal, no leaks. Mixed types (`i64 | null === i32`, `B | null === C`, structs, unions, arrays, closures,
`Result`, a generic `T | null === T`) stay `OXS-E0110`.

**4. The `let x: T;` placeholder.** See BA-3 for the 20 rejected probes. Running programs: assigned on every arm of a `switch`,
assigned twice, assigned inside `while (true)` before `break`, captured by a closure after the assignment, never assigned on a path
that returns early (the null placeholder is released at the end of the scope), declared inside a loop body with `continue` before the
assignment on half of the iterations (closures keep each iteration's object). All leak-free in the Linked runtime, same log in Stub.

**5. Copy-on-write through nullable places.** A `mutating` method writing `this.s.inner.v`, `this.s.inner.xs[0]` and
`this.s.items[0].v` with two nullable levels narrowed; a copy of an `S | null` written through (`b.inner.v = 9`, `b.n++`, `b.n *= 3`)
leaves the original unchanged; a closure writing a narrowed captured `S | null` twice; elements of `(S | null)[]` copied out and
written. Arrays inside a copied struct are shared, which is the documented rule (`contracts.md`: arrays are reference objects, struct
copies are shallow for array fields), not a finding.

**6. StackBlur (`std-preview/stackblur`).** A separate driver (BAD ACTOR scratch, not tracked) ran the vendored original
(`upstream/stackblur.mjs`, only that file, under node, offline) and the port on the same seeded images and compared two 32-bit hashes
of the whole output per case: **74 of 74 identical** (radii 100, 137, 200 and 254 on 512x384 noise and alpha-hole images;
width 1 with heights 2, 3, 7, 50 and 300 at radii 1, 5, 100 and 254; 40 random sizes up to 70x91 with random radii 1 to 254;
6 random sizes up to 300x301 with radii 100 to 254), in a release build in 28 s. Out of contract: height 1 and radius 255 trap
with `OXS-E0425` as the README says (the original returns zeros), a width of 0 traps (the original returns unchanged); see BA-6
for a radius below 1. Recipe to rebuild the driver: a 32-bit LCG (`s = s * 1103515245 + 12345`, value `(s >>> 8) % n`, seed
`0x2545F491`) draws the random groups in the order listed; the images are made with the generator of `test_main.oxs` (kinds 0
and 1, ids from 5000); per case two hashes of the output bytes (`h = h * 31 + b` and FNV-1a, both mod 2^32).

## Commands

`cargo test -p oxiscript-lower --test bad_actor_s5_r1b`; more fuzz: `OXI_FUZZ_SEED=<n>` with the same command.
