# BAD ACTOR report: `std/js` (8.S5 R3)

Round of 2026-12-05 on branch `gemini-std-js` (base `b5849be`). Started by a Gemini session (quota ran out), finished by Claude (Sonnet with Opus advisor). Scope: `oxiscript/std/js.oxs`, `oxiscript/oxiscript-lower/tests/std_js.rs`, the `std/js` section of `docs/oxiscript/std.md`.

Attack suite: `oxiscript/oxiscript-lower/tests/bad_actor_std_js.rs` (8 tests). The oracles were audited, not trusted:

| area | oracle | independent of the module? |
|---|---|---|
| whitespace | hard-coded table of the 25 ECMA-262 WhiteSpace and LineTerminator code points (no `char::is_whitespace`: U+0085 and U+180E are excluded, U+FEFF is included), plus an exhaustive scan of all code points | yes |
| `toJsString` | the properties of ECMA-262 6.1.6.1.20 checked on the output (grammar of the positional and scientific forms, Rust `str::parse::<f64>` round-trip, strict minimality of the digit count, closest candidate and tie-to-even through exact big-integer distances) plus a pinned table | yes: it never derives the digits, it only verifies them |
| `jsNumber` | StrDecimalLiteral grammar prefilter, then Rust `parse::<f64>` for decimals; radix literals through a bit-vector rounder (round half even with sticky bit) | yes (Rust `from_str` is used only after the grammar prefilter, so `inf`/`nan` spellings cannot slip through) |
| `parseIntPrefix`, `parseFloatPrefix` | prefix scanner plus `i64::from_str_radix` / `parse::<f64>` | yes |
| `jsRound` | exact `i128` Euclidean division of `x + 0.5` | yes |
| `jsMod` | exact `u128` modular exponentiation, cross-checked inside the oracle against Rust `%` (exact fmod) | yes |
| anchors | `ba_hardcoded_javascript_anchor_table`: values known from JavaScript, no oracle code at all | yes |

## Findings

| id | severity | input | expected | was | fix | test |
|---|---|---|---|---|---|---|
| JS-1 | medium | `toJsString(2^-24)` (and `-2^-24`) | `"5.960464477539063e-8"`. The exact value is `5.9604644775390625e-8`, an exact tie between `...062` and `...063` at 16 digits, but `...062` converts back to the next smaller double, so it is not a candidate in ECMA-262 step 5 and the tie rule does not apply | `"5.960464477539062e-8"`, which does not round-trip (`parse` gives `0x3e6fffffffffffff`, one ULP below `2^-24`) | `tieAdjustOddSignificand` lowered the last digit whenever `x` was an exact midpoint, without checking that the lower candidate still rounds to `x`. At a power of two the gap below `x` is half the gap above it, so the lower half of the tie can lie outside the rounding interval. New `lowerTieCandidateKeepsValue` checks the candidate with `parseFloat` (only on the rare tie path and only when the mantissa field is zero and the exponent field is above 1) | `ba_to_js_string_powers_of_two_midpoints_and_thresholds` (the pinned table entry and the sweep over every power of two with neighbours and constructed midpoints) |
| JS-2 | low (test) | the interrupted session's pinned table only printed mismatches with `eprintln!` | a failed pinned value fails the test | JS-1 would not have been reported by that table | the table now asserts | same test |

No other disagreement was found: whitespace, `jsNumber` (radix literals up to 1024 bits with sticky bits, 5000-digit mantissas and exponents, exponents with 20 digits, `+0x10` and `-0x10` are NaN), `parseIntPrefix` (radix 0/1/2/36/37/negative/`i32::MIN`/`i32::MAX`, `0x` handling, `i64` bounds, 2000-digit radix-36 input), `parseFloatPrefix` (`1e+`, `-.5x`, `Infinityx`, huge exponents), `jsRound` (`0.49999999999999994`, `-0.5`, `2^52 + 0.5`, `-2^53`, sign of zero), `jsMod` (sign, `-0`, NaN, infinities, subnormals, large exponent gaps) all agree with the oracles and with `ba_hardcoded_javascript_anchor_table`. Seeded differential fuzz (`testsupport/fuzz_seed.rs`): 1500+ random doubles and 500 decimal-neighbourhood doubles for `toJsString`, 800 prefix strings, 1500 rounding inputs and a mod matrix, no further disagreement.

Documented behaviour (not a bug): `parseIntPrefix("-0")` returns `0` (`i64` has no negative zero, JavaScript would give `-0`). `parseIntPrefix` returns `null` when the value does not fit in `i64` (JavaScript would return a double); it never traps, also for a 2000-digit radix-36 string.

## Fuel

Numbers printed by the module author's `std_js::hostile_inputs_and_fuel_linearity` (re-run in this round; this round's `ba_fuel_linearity_hostile_shapes` asserts linearity but prints nothing) (100 versus 4000 input bytes, a 40x size step; fuel per call):

| shape | 100 B | 4000 B | per byte (4000 B) | ratio for 40x input |
|---|---:|---:|---:|---:|
| `trimJs`, whitespace run | 22658 | 872858 | 218 | 38.5x |
| `jsNumber`, whitespace run | 27440 | 877588 | 219 | 32.0x |
| `jsNumber`, hex digits | 18383 | 689183 | 172 | 37.5x |
| `parseFloatPrefix`, whitespace run | 32836 | 877921 | 219 | 26.7x |
| `parseFloatPrefix`, digits | 16404 | 457446 | 114 | 27.9x |
| `parseIntPrefix`, whitespace run | 20430 | 765278 | 191 | 37.5x |

Linear everywhere, no quadratic joins. Fixed costs: `toJsString` about 16.7k fuel per call, `jsRound` 103, `jsMod` worst case 4549.

Three biggest cost sources: (1) whitespace skipping at about 190 to 220 fuel per byte, per-position work in `jsSpaceByteLenAt`; an ASCII fast path is the obvious candidate (not profiled further in this round). (2) `toJsString`: it calls `x.toString()` and then re-scans and re-copies the digits (about 16.7k fuel per call), and the tie path now adds a `parseFloat`, which runs only for exact midpoints. (3) `jsMod` worst case, bounded by the exponent gap (4.5k fuel).
