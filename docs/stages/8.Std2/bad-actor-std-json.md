# BAD ACTOR report: `std/json` (8.Std2)

Round of 2026-12-05 on branch `gemini-std-json` (base `89a59a3` / `08685e5`). Started by a Gemini session (quota ran out), finished and re-checked by Claude (Sonnet with Opus advisor). Scope: `oxiscript/std/json.oxs`, `oxiscript/oxiscript-lower/tests/std_json.rs`, the `std/json` section of `docs/oxiscript/std.md`, `docs/research/json-fast-parsing.md`.

Attack suite: `oxiscript/oxiscript-lower/tests/bad_actor_std_json.rs` (11 tests). Oracles that are independent of the module under test: `serde_json` 1.0.154 (acceptance, semantic equality, escaping), Rust `f64::from_str` (bit-exact parsing) and `{x:?}` (shortest round-trip), `str::from_utf8().valid_up_to()` (UTF-8 error offsets), and a locally written JSONTestSuite-style corpus (`y_` accept, `n_` reject, `i_` implementation-defined, pinned to the strict module spec). No network access was used.

## Findings

| id | severity | input | expected | was | fix | test |
|---|---|---|---|---|---|---|
| JSON-1 | low | `parseBytes([0x22,0xC2,0x41,0x22])`, and other 2/3/4-byte sequences with a bad continuation byte | `InvalidUtf8` at offset 1 (start of the broken sequence, equal to Rust `valid_up_to()` and to the module's own convention for truncated/overlong/surrogate sequences) | `validateUtf8Bytes` reported `i+1`, `i+2` or `i+3`, pointing at the valid ASCII byte after the broken lead and miscounting the column | all 6 bad-continuation branches report `i` | `ba_parse_bytes_utf8_and_bom_offsets` |
| JSON-2 | low | `parseBytes([0x80], {maxDepth: -1})` | `InvalidOptions@0:1:1` (options are checked before the input, as in `parse` and `validate`) | `InvalidUtf8@0:1:1` | `parseBytes` checks `maxDepth < 0` first | `ba_parse_bytes_utf8_and_bom_offsets` |
| JSON-3 | low (docs) | `std.md` `std/json` section | states out-of-`i64` integer promotion, `parseBytes` check order and `InvalidUtf8` offset convention, and that `U+007F`, `U+2028/2029` and non-ASCII pass through `escapeString` raw | was silent on all three | wording added | `bad_actor_8std::std_md_and_sources_agree`, `ba_numbers_bit_exact_and_shortest_roundtrip`, `ba_duplicates_key_order_positions_and_escaping` |
| JSON-4 | low | `SerTask` | no dead variants in the serializer hot loop | variant `raw` was never constructed; its `switch` arm was unreachable | removed | `ba_seeded_differential_fuzz_vs_serde_json`, `std_json` |
| JSON-5 | medium (open, outside this module) | flat object whose keys collide in the low 14 bits of the string hash (found by brute force in Rust, 5-char alphanumeric keys) | parse cost linear in the document size (acceptance condition) | `std/collections.Map` slots by `hash & mask` and `hash_str` is plain FNV-1a 64 with no finaliser, so low bits collide cheaply and linear probing degrades to O(n^2): 1000 keys cost 91.1M fuel (benign keys: 9.4M, 9.7x), 4000 keys cost 1349M fuel (benign: 37.0M, 36.5x); 4x the keys cost 14.8x the fuel (benign 4.0x) | OPEN, not fixed in this round. Mixing the hash before masking does not help: an attacker filters on the mixed value at the same cost (about 2^14 tries per key), because any public unkeyed hash can be searched. Real options for the lead: (A) a seeded hash in `std/collections.Map` (iteration is insertion-ordered, so only fuel cost changes, never visible order; the cost is that fuel per call becomes seed-dependent, which touches deterministic replay); (B) a bounded worst case, for example falling back to an ordered structure once probing exceeds a threshold; (C) a json-local mitigation such as a key-count limit in `ParseOptions`. The fuel limit turns the attack into a refusal, it does not make the cost linear. Until it is resolved the linear-fuel acceptance condition does not hold for untrusted input with attacker-chosen keys (documented in `std.md`) | `ba_object_key_hash_flooding_cost_is_measured` (measures and prints; asserts only that benign cost is linear) |

All other attack classes were clean (below). Severity of JSON-1 is low: it is an off-by-one in the error offset of an already rejected input, the rejection itself was always correct.

## Checked and clean

1. RFC 8259 conformance (`ba_rfc8259_jsontestsuite_y_n_i`): 95 `y_`, 173 `n_`, 22 `i_` cases and all 32 control characters (raw and after an escape) agree with `serde_json`, and `parse` and `validate` agree on code, offset, line and column. Rejected: leading zeros, `1.`, `.5`, `-.5`, `1e`, `+1`, `NaN`, `Infinity`, comments, trailing commas, whitespace outside the four allowed, BOM, empty document, several values, lone and reversed surrogate escapes.
2. Numbers (`ba_numbers_bit_exact_and_shortest_roundtrip`): `i64` bounds and `2^53 +- 1` exact as `int`; `-0` and `-0.0` keep the sign; out-of-`i64` integers promote to `float`; 58 hard rounding cases (Clinger/Eisel-Lemire boundaries, subnormal ties, 800 to 5000 digit mantissas) bit-exact against `f64::from_str`; 622 random and edge `f64` bit patterns stringify to the shortest form (equal to Rust `{x:?}`) and round-trip bit-exactly.
3. Exponent and digit-count arithmetic (`ba_exponent_and_digit_count_never_trap_and_match_rust`, added in this round): exponents with 20 and 42 digits, around `2^31` and `2^32`, `i64::MIN` and `i64::MAX` and one past, `0e<huge>`, `-0e<huge>`, 400-digit mantissas with `e-400`/`e401`, the `f64::MAX` boundary and half-ULP neighbours: no trap, `NumberOverflow` exactly where Rust gives infinity, bit-exact otherwise, `parse`/`validate` parity. The exponent accumulator saturates at 10^9 and `decExp` is `i64`.
4. Depth (`ba_depth_100k_no_stack_overflow`, `ba_deep_objects_equals_clone_drop_no_stack_overflow`): 100k `[` is `DepthExceeded@128` at the default limit; 100k nested arrays and 100k nested objects `{"a":{"a":...}}` with a raised limit survive `parseBytes`, `clone`, `equals`, `stringify`, `validate` and drop, with no leaks at `finish()`. Added this round: objects and `equals`/`clone` were not covered before.
5. Duplicate-key policies, key-order stability (200 keys), error positions across `\n`, `\r\n` and 2/3/4-byte characters, `stringify` escaping of all 128 ASCII values, `U+2028/2029`, multi-byte text (byte-identical to `serde_json`) are clean (`ba_duplicates_key_order_positions_and_escaping`).
6. Seeded differential fuzz (`ba_seeded_differential_fuzz_vs_serde_json`): 400 valid documents plus 300 mutated ones (including injected invalid UTF-8 through `parseBytes`), zero disagreements with `serde_json`, zero `parse`/`validate` disagreements.

## Fuel per byte and cost sources

Measured in `wasmi` (`ba_fuel_linearity_and_cost_profile`, `std_json::fuel_per_byte_and_linearity_on_synthetic_datasets`). Only the current numbers are given: the earlier before/after comparison was not re-measured on the base commit, so no claim is made about the effect of JSON-4.

| dataset | small / large (B) | validate | parse | stringify (fuel/B) |
|---|---|---:|---:|---:|
| `twitter_like` | 16558 / 67138 | 278.6 / 279.4 | 605.2 / 600.2 | 567.7 / 562.2 |
| `canada_like` | 9108 / 36144 | 356.2 / 359.6 | 590.4 / 584.9 | 667.8 / 668.2 |
| `citm_like` | 14910 / 59910 | 307.7 / 306.4 | 547.5 / 538.5 | 795.7 / 784.1 |

Micro-shapes at 1x / 4x / 16x size (fuel/B, validate | parse | stringify):

| shape | sizes (B) | validate | parse | stringify |
|---|---|---|---|---|
| plain string | 4002 / 16002 / 64002 | 43.8 / 50.2 / 50.0 | 45.0 / 50.5 / 50.1 | 262.8 / 260.0 / 259.2 |
| escaped string | 4002 / 16002 / 64002 | 82.1 / 81.2 / 80.9 | 113.0 / 109.9 / 108.9 | 178.8 / 176.0 / 175.2 |
| huge digits | 4002 / 16002 / 64002 | 67.5 / 66.4 / 66.1 | 549.1 / 219.1 / 136.5 | constant (3 output bytes) |
| int array | 1891 / 8891 / 38891 | 1016.4 / 889.0 / 828.6 | 1175.1 / 1022.7 / 949.5 | 1122.6 / 892.4 / 826.0 |
| float array | 6001 / 24001 / 96001 | 383.5 / 381.1 / 387.5 | 442.9 / 431.1 / 436.9 | 657.1 / 661.2 / 659.7 |
| flat object | 2581 / 10981 / 48981 | 475.4 / 444.4 / 418.0 | 814.3 / 730.5 / 663.0 | 705.7 / 666.1 / 615.3 |
| array of objects | 3801 / 15201 / 60801 | 465.1 / 465.2 / 465.5 | 1003.0 / 987.5 / 986.3 | 954.8 / 950.3 / 952.1 |
| deep array | 1001 / 4001 / 16001 | 425.7 / 420.0 / 418.0 | 1958.1 / 1928.7 / 1921.8 | 1807.3 / 1793.7 / 1786.8 |

Cost is linear for every benign shape (16x input never inflates fuel/B). The one super-linear case is adversarial key collisions (JSON-5).

Three biggest cost sources (priorities for 8.Perf):

1. Object materialisation: every `{...}` creates a `Map` (one object plus five arrays, then `rehash(8)` on the first `set`, a `hash()` call and linear probing). `parse` minus `validate` is about 520 fuel/B on the array-of-objects shape (53 percent of parse), about 320 on `twitter_like`. Deep nesting boxes a frame per level (parse 1922 vs validate 418 on the deep array). Direction: flat key/value arrays for small objects, or a streaming cursor that does not build the DOM for skipped fields.
2. Per-token boxing and per-byte scanning: even `validate` pays 829 fuel/B on short integers and 388 on floats, against 50 for a plain string scan. Each string, key and number returns a freshly allocated `StrScan`/`NumScan` wrapped in `Result`, and `skipWs`, string and number loops do one `byteAt` per byte. Direction: a shared mutable cursor returning a status code, and word-at-a-time scanning.
3. `stringify`: it is dearer than `parse` on strings (259 vs 50 fuel/B). `appendEscapedBytes` scans a clean slice and then pushes it byte by byte; `Map.entries()` allocates an array plus one `MapEntry` per field; `stringifyImpl` allocates two to three `SerTask` union objects per element; each `f64` goes through an intermediate `string`. Direction: a block append of a string slice into `u8[]`, index-based frames instead of task objects, single-pass escaping.
