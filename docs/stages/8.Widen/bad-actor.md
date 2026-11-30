# 8.Widen BAD ACTOR report (D-37)

Reviewed commit 74ba46d (main merged in 66878cd). Tests: `oxiscript/oxiscript-check/tests/bad_actor_widen.rs` (checker, 9 tests) and `oxiscript/oxiscript-lower/tests/bad_actor_widen.rs` (runtime, 10 tests). Convention as in earlier rounds: `probe_widen_*` = attack held (passes), `r_widen_*` = finding (fails until fixed).

**Verdict: merge after fixes (or after the lead decides F2/F3 as intended).** No precision loss, no miscompile, no lossy pair accepted, nothing found in lowering. Four findings (4 failing `r_widen_*` tests in `oxiscript-check`), all low/medium and about rule consistency, diagnostics or silent logic errors, not soundness. If the lead accepts F2 and F3 as intended behaviour, document that in implementation.md and the AGENTS core rule (which currently says a parameter typed by a type argument never widens) and flip those two tests to `probe_`. F1 and F4 need code.

## Findings

### F1 (medium, design hazard) integer operation silently widened: `const m: f64 = a / b`
Test: `r_widen_integer_division_into_float_gives_no_warning` (fails).
`a / b` with `i32` operands into `f64` used to be `OXS-E0100`, which forced an `as` and a thought about the division. Now it compiles and divides as integers: 7 / 2 gives `3.0`, a TypeScript author expects `3.5`. Likewise `const r: i64 = a * b` with `i32` operands traps on overflow in `i32` (46341 * 46341) although the target is `i64`. Runtime confirmed (`probe_widen_expression_forms_and_arithmetic_stays_narrow`). This follows the letter of D-37 (no promotion inside operators) but the old error was the only guard against the most common TypeScript mistake.
The docs already cover this (AGENTS core rule 1: "Integer `/` yields an integer: to average, convert both operands first", and the `mean` example converts first); the finding is the missing compiler guard only.
Suggested fix: a new warning (append-only `OXS-W....`) when the widened expression is an integer `/` or `%` into a float, or an integer `* + - <<` into a wider type or a float, with the fix "convert the operands with `as`". Or at least a sentence in grammar.md section 6 row 21 and the AGENTS core rule.

### F2 (low, inconsistency) widening into an explicit type argument of a generic class
Test: `r_widen_explicit_class_type_argument_is_not_a_widening_site` (fails on `class_ctor`, `class_method`; `free_fn_refused` passes).
`id<i64>(n)` is refused (documented), but `new Box<i64>(n)` and `b.set(n)` with `n: u32` are accepted, because the `solve` test in `calls.rs` only looks at parameters still being inferred at that call. Runtime is correct (`probe_widen_generic_class_explicit_type_arg`: `u32::MAX` into `Box<i64>`, `i32::MIN` into `Box<f64>`, `u16` into `Box<f32>`, same for `Map<i64, f64>.set`, `Set<i64>.add`). So the choice is free: either refuse (treat any parameter whose declared type mentions a class or function type parameter as strict) or accept and say so in implementation.md and grammar.md.

### F3 (low, inconsistency) closure result widens into an inferred type argument
Test: `r_widen_closure_result_into_inferred_type_argument` (fails).
`return ap(n, (t) => t)` into `i64` and `const m: i64[] = a.map((v) => v)` with `a: i32[]` are accepted: `U` is taken from the expected type and the closure result widens into it. `mk(n)` into `i64[]` and `pick(x, y)` are refused, so the rule "no widening into an inferred type argument" holds for arguments but not for closure results. Runtime correct (`probe_widen_inferred_closure_result`). Same remedy as F2.

### F4 (low, diagnostic quality) the fix for `c ? n : k` narrows the wider arm
Test: `r_widen_ternary_fix_narrows_the_wider_arm` (fails).
`const x: i64 = c ? n : k;` (`n: i32`, `k: i64`) and `return a ?? k;` (`a: i32 | null`) join to the first arm's `i32`; the offered fix is `k as i32` (maybe-incorrect, so `--fix` does not auto-apply it, but an agent does), which can lose range. Before D-37 the fixed program still failed on the `i32` to `i64` step, so a second look happened; now it compiles clean in one step. The root is the older join-to-first-arm rule. Suggested fix: when the expected type is known and one arm already has it (or the arms are a lossless widening pair), offer `n as i64` on the narrower arm instead, or offer no fix.

## What held (all passing probes)

* Independent oracle, written again from the decision text in the test (not the checker's rule), over all 90 ordered pairs: exactly 29 lossless (`probe_widen_oracle_has_29_pairs`). All 61 refused pairs at four sites (initialiser, `return a + z`, argument, assignment) stay `OXS-E0100`, and the first `as` fix applied to the source makes the program check clean (`probe_widen_refused_pairs_keep_a_working_as_fix`). The fix for `return a + b` into `f64` becomes `return (a + b as f64);`, which is `(a + b) as f64` (as binds looser): correct, and unchanged by this stage.
* Still refused: nullable assignment and argument (`i32` into `i64 | null`), compound assignment on a local or an element, array index by `u8`, enum to integer, interface method return and parameter conformance (`OXS-E0117`), function-value return and parameter variance, `let y = x; y = wider`, `const` without annotation keeps the source type, two-argument generics, `Err(e)` into `Result<_, i64>`, the flow type of a widened local stays the declared type (`i64 + i32` still `OXS-E0110`).
* Runtime equals `x as T` and the exact value for: generic classes, `Map`/`Set`, built-in method arguments (`slice(u8, ..)`), closures with captured `let acc: i64` assigned in `forEach`, two-level closures `() => () => i64`, closure passed as argument, parenthesised `((x))`, `(x as i16)` into `i64` (-300), `(x as u16)` into `f64`, `c ? n : n` into `i64`, `a ?? -3`, member and index reads, unary minus, `this.x`, `r?` into `i64`, array `push` and element store, field and global stores, default parameter, chained widening `u8 -> i16 -> i32 -> i64/f64`, bound generic method calls (`T extends Sink`), host call argument (`u8` level into the `i32` of `Log.write`).
* `f32 -> f64` bit exactness for quiet and signalling NaN with payloads, +-inf, -0.0, subnormals, MAX: equal to `as`, and to Rust's `(x as f64).to_bits()` for non-NaN (`probe_widen_float_bits`).
* Out-of-range raw host input into a `u8` parameter (-1, 300, `i32::MIN`): widened and `as` results agree (`probe_widen_out_of_range_host_input_into_small_param`). That the engine does not range-check an `i32` passed for a `u8` parameter is a pre-existing ABI property, not a widening finding.
* `as` is itself a trapping conversion (`-1i32 as u32` traps `overflow`); widening uses the same `Conv` with trap, which can never fire for the 29 allowed pairs.

## Not findings, noted

* `const z: f64 = a * b + 1` with `i64` operands reports two `OXS-E0100` (the whole expression and the literal `1`): a duplicate from the expected-type hint going into the operands; not changed by this stage (the refused path is the old `coerce_to`), not verified against the parent commit.
* A refused nullable widening (`y = x` for `y: i64 | null`) offers no `as` fix (same as before).
* Switch expressions do not exist in the language, so there is no arm-value widening site to attack.

## pathological_nesting
It lives in `oxiscript/oxiscript-syntax/tests/fuzz.rs`. Run alone (`cargo test -p oxiscript-syntax --test fuzz pathological_nesting`): debug passed (43 s, then 40 s in a second run), release passed (12 s, then 16.5 s); load average about 4.6 (not idle: other work on the machine). The implementer's failure under heavier load did not reproduce; the debug run is slow (40+ s) so a timeout or stack problem under a loaded parallel `cargo test` is plausible, but nothing to do with 8.Widen (no widening code in the syntax crate).

## Gate
* `oxiscript-check` debug, all binaries: only the four `r_widen_*` tests above fail.
* `oxiscript-lower` release, full run: all pass (no FAILED line); `bad_actor_widen` 10 of 10.
* clippy `-D warnings` on both crates with `--tests`: clean.
