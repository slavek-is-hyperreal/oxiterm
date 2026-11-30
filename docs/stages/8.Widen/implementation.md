# 8.Widen: implicit lossless numeric widening (D-37)

## Design

The rule lives in one place in the checker and is applied only at three kinds of site.

* `oxiscript-check/src/ty.rs`: `widens_losslessly(from, to)` computes the allowed pairs from bit widths (signed to wider signed, unsigned to wider unsigned, unsigned to strictly wider signed, `f32` to `f64`, integer to float when the significand holds it: 24 bits for `f32`, 53 for `f64`, so `i16/u16` fit `f32`, `i32/u32` fit `f64`). The tests spell the 29 allowed pairs out by hand and compare with all 90 ordered pairs.
* `oxiscript-check/src/expr.rs`: `is_widening` and `coerce_widen_to` (records an ordinary `Coercion { from, to }` for the node, otherwise falls back to the exact `coerce_to`). `assignable` is **unchanged**, so inference, `as`, union joins, `sub_norepr` and operators cannot see widening.
  * Widening sites (use `coerce_widen_to`): `expr_to` (declared-type initialisers of locals, globals, fields, default parameters, `return`), simple assignment `x = n` (locals, fields, array elements), call arguments (functions, methods, constructors, host calls, built-in methods) and the result of a closure with an expected return type.
  * Strict sites (new `expr_to_exact`): array-literal elements, object-literal fields. `switch` labels keep `coerce_to`.
  * Calls (`calls.rs`): a parameter whose declared type mentions a type parameter inferred at that call stays strict (see F2/F3 below); every other parameter widens.
  * After `y = x` or `let y: i64 = x`, the flow-narrowing step is skipped when the coercion is a widening (it would otherwise narrow `y` to `i32`).
* `oxiscript-lower/src/expr.rs`: `coerce` gets a `Num -> Num` case that emits `Op::Conv { ovf: Trap }`, the instruction `x as T` uses. Every lowering path already applies the recorded coercion in `expr()`, so no site needed special handling (verified by `every_accepted_site_lowers`, which covers local, global and field initialisers, default parameters, local, field, `this`, global and array-element assignment, function, method, constructor, closure, generic-bound, `std/math` and host-call arguments, returns, expression-body closures and a narrowed nullable local).
* No new reason code: a refused pair is still `OXS-E0100` (with the `as` fix); operators are still `OXS-E0110`.

## Decisions for the lead (from the three-site rule)

* Refused, `as` needed: object-literal fields `{ x: n }`, array-literal elements `[n]`, `Ok(n)` into `Result<i64, E>` (generic constructor argument), `c ? a : b`, `a ?? b`, `T | null` in any form (`i32 | null` to `i64 | null`, and `i32` to `i64 | null`), `switch` labels. TypeScript users will hit `{ x: n }` and `Ok(n)` often; allowing them is a small follow-up (object fields use the same coercion machinery) but was outside the decision as worded.
* BAD ACTOR round 1 (F2/F3, lead decision): one rule. A parameter whose type is known before argument inference widens like a non-generic one: explicit type arguments (`id<i64>(n)`, `new Box<i64>(x)`), an instantiated class method, a closure result into a type argument fixed by the expected type. Only a parameter whose type parameter is inferred from this call's own arguments or its expected type (`pick(x, y)`, `mk(n)` into `i64[]`) stays strict. In `calls.rs` the strict test is `targs.is_empty() && the parameter mentions a type parameter being solved`.
* F1: new warning `OXS-W0006` (hook in `coerce_widen_to`): an integer `+ - * / %` expression (parentheses looked through) widened to a float or a wider integer. The fix wraps every non-literal leaf of the arithmetic tree in `as T` (so `a * b + 1` becomes `(a as i64) * (b as i64) + 1`); maybe-incorrect. Not reported: plain variables and literals, `+% +|` family (explicit narrow arithmetic), float sources.
* F4: the fix for `c ? n : k` and `a ?? k` with different numeric widths widens the narrower arm (`(n as i64)`); no fix when the narrower side is the nullable left of `??` (`as` cannot convert it), or when the pair does not widen (`i32` vs `u32`).
* The duplicate `OXS-E0100` on `const z: f64 = a * b + 1` (i64 operands): checked with `oxi check --json` on `const z: f64 = a * b + 1;` and `return a * b + 1;` in an `f64` function: one `OXS-E0100` per site (`summary.errors` 2 for the two sites), identical on the parent commit 74ba46d^ (built separately) and now. Not reproduced through the CLI; if it exists at the raw checker level it is not caused by this stage (refused pairs still go through the unchanged `coerce_to`).
* Accepted extras that follow from the sites: `a[i] = n`, `a.push(n)`, a default-parameter initialiser, a closure's return value.

## Files

Code: `oxiscript-check/src/{ty,expr,calls,stmt}.rs`, `oxiscript-lower/src/expr.rs`, `oxiscript-cli/src/examples.rs` (the `oxi explain OXS-E0100` example now uses `i64`->`f64`).
Docs: `docs/oxiscript/grammar.md` (status line, section 1.1 rule 4, new section 6 row 21), `docs/oxiscript/contracts.md`, `oxiscript/oxiscript-cli/templates/common/AGENTS.md` (core rule 1, new `mean` example, `widen` example now `i64`->`f64`), synced to `AGENTS.md` and `docs/oxiscript/llms.txt`, `.claude/skills/oxiscript-authoring/SKILL.md`.

## Tests

* `oxiscript-check/tests/widen.rs`: every ordered pair x 8 sites (init, assignment, field assignment, function/method/constructor argument, `return`, closure return): allowed pairs accepted, all others exactly `OXS-E0100`; host-call argument (`u8` level into `i32`); operators, comparisons, compound assignment still `OXS-E0110`; array types, nullable, object fields, `Ok(n)`, `? :`, `??`, array literals, generics: a parameter inferred from the call's own arguments (`pick(x, y)`) or the expected type (`mk(n)`) refused, explicit type arguments and instantiated classes accepted; `OXS-W0006` cases with the fix applied and re-checked clean; F4 branch fixes; literals unchanged; flow type of a widened local stays declared.
* `oxiscript-lower/tests/widen.rs`: differential over the 29 pairs and edge values (MIN, MIN+1, -1, 0, 1, MAX-1, MAX, 2^24 and 2^53 neighbours; f32: +-0, subnormal, MAX/MIN, +-inf, NaN): widened result equals the `as` result and also the exact value computed in Rust; absolute values (`u32::MAX`->`i64`/`f64`, `i8::MIN`, `u16::MAX`->`f32`, `i32::MIN/MAX`->`f64`); a program exercising local/field/`this`/global/array-element assignment, method, constructor, closure, generic-bound, `std/math` and host-call arguments, and returns.

## Gate

Final run after the BAD ACTOR fixes F1-F4:

* oxiscript-check (debug): 226 passed, 0 failed (full run before the last test-only tweaks; includes `widen` 14 and `bad_actor_widen` 8: the two F2/F3 tests became one probe, `probe_widen_known_parameter_types_widen`).
* oxiscript-lower (release): 332 passed, 0 failed (includes `widen` 3 and `bad_actor_widen` 10).
* oxiscript-cli (release): 77 passed, 0 failed; the `agent_test` first-try record now expects `OXS-W0006` for `02_lerp` and `08_stats` (they divide integers into a float).
* oxiscript-playground (release) and oxiscript-syntax (release): pass.
* `cargo clippy --all-targets -- -D warnings`: clean for syntax, check, lower, cli, playground.
