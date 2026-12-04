# BAD ACTOR report: 8.Std2 wave 1 (`std/csv`, `std/encoding`, `std/random`)

Round of 2026-12-04, Opus. The changes attacked are the three wave-1 branches, each one commit on `dev`: `gate/std-csv`, `gate/std-encoding` and `gate/std-random`. They were combined on branch `ba-std2-w1`, and the shared lists were merged by hand: std registration, `std.md`, AGENTS.md, the AGENTS template, `llms.txt`, SKILL.md, CHANGELOG and the check tests.

Tests: `oxiscript/oxiscript-lower/tests/bad_actor_std2_w1.rs`, 17 tests plus the fuzz-seed self-test. They run on the device target and with `OXI_TARGET=web`.

The expectations do **not** come from the in-tree references of the wave. Those references copy the OxiScript code step by step: the CSV DFA has the same Lf-mode CR handling, and the random reference uses the same algorithms. The expectations here come from these sources instead:

- the RFCs: RFC 4180 and the RFC 4648 section 10 vectors;
- Rust's `str::from_utf8().valid_up_to()`, `String::from_utf16`, `String::from_utf16_lossy`, `encode_utf16`, `char_indices` and `u128`;
- published PRNG vectors. For xoshiro256** from state (1, 2, 3, 4): 11520, 0, 1509978240, ..., the test vector of the `rand_xoshiro` crate. For SplitMix64 with seed 1234567: 6457827717110365317, ..., from `splitmix64.c`. Line-by-line ports of the reference C reproduce both, and so does `std/random`;
- the `std-preview` PapaParse, base64-js and hex ports.

The wave's own Rust reference in `std_csv.rs` (`ref_parse_dfa`, `ref_unparse`) now follows the CSV-1, CSV-2, CSV-3 and CSV-8 rules too, so its differential fuzz checks the new behaviour. `std_csv` and this file pass with `OXI_FUZZ_SEED` set to 1 through 18.

## Findings

| Id | Severity | Module | Input | Fix | Test |
|---|---|---|---|---|---|
| CSV-1 | medium | csv | In `CsvNewline.Lf` mode, `parse("a\r\nb")` gave `[["a\r\nb"]]`, and the comment line `#x\r\n` swallowed the next record. All three scanning loops (fast unquoted, slow unquoted, comment) skipped a CR together with the LF that follows it. | `skipDataCr`: in `Lf` mode only the CR is consumed, and the LF ends the record. CR LF still counts as one physical line. | `csv1_lf_mode_keeps_crlf_lf_as_record_end` |
| CSV-2 | medium | csv | Delimiter `","` with quote `"x,"`: `unparse([["ax","b"]])` wrote `ax,b`, and `parse` of that text failed with `UnexpectedQuote`. The overlap check tested prefixes only, so pairs such as `("ab","b")` and `("ab","ba")` passed. A quote that begins with its own suffix (`"''"`, `"aa"`) makes the doubling escape ambiguous. | `patternsConflict` (containment, plus a suffix of either pattern equal to a prefix of the other) and `hasBorder`, both checked in `parseOptions` and `formatOptions` validation. Such options are now `InvalidOptions`. | `csv2_overlapping_delimiter_and_quote_are_rejected` |
| CSV-3 | medium | csv | `parse(unparse(rows, opts.toFormatOptions()), opts)` lost data in three cases. (a) A record whose text starts with the comment prefix (`#a`, or `#` followed by the delimiter `;`) was dropped, because `FormatOptions` had no comment. (b) The BOM-stripping parser lost a leading U+FEFF of the first cell. (c) With a delimiter that has a border (`::`), `["a:","b"]` came back as `["a", ":b"]`. Found by the random round-trip fuzz. | `FormatOptions.comment` (a new trailing default parameter of `formatOptions`), carried by `toFormatOptions`. `unparse` re-writes a record with a quoted first cell when its text starts with the comment. It quotes a BOM-led first cell, and a non-last cell when cell + delimiter has an earlier delimiter match. With an empty `quoteChar` such rows are `Err(InvalidOptions)`, never silent loss. | `csv3_unparse_guards_comment_bom_and_bordered_delimiter`, `csv_random_round_trip_all_dialects` (600 random tables, 9 dialects, 4 newline modes) |
| CSV-4 | low | csv | With a BOM, `parseBytes` reported the `InvalidUtf8` column counting the 3 BOM bytes (`1:6`), while every parse error on line 1 excludes them (`1:3`). | `findBadUtf8Pos(bytes, stripBom)` uses the parser's convention. Documented in std.md. | `csv4_invalid_utf8_column_matches_parser_after_bom`, `csv_parse_bytes_error_offset_matches_rust_valid_up_to` |
| CSV-5 | info | csv | `Cr` mode with CR LF input counts the LF as one more line, so line numbers drift by one per record. This is a misconfiguration: `Auto` handles CR LF. | Documented in std.md (`CsvNewline`). | none |
| CSV-6 | info | csv | `[]` and `[""]` are the same CSV text (an empty line), so `[]` does not round-trip. This is inherent in CSV. | Documented in std.md (`unparse`). The fuzz leaves zero-cell rows out. | none |
| CSV-7 | info | csv | Fuel for hostile shapes is linear but not small. 100 000 empty columns (`,` repeated) cost about 73 M fuel (about 730 per field). 50 000 escaped `""` pairs cost about 31 M, and an unterminated 200 000-byte quoted field about 36 M. The default budget is 10 M fuel per call (`Limits::default().fuel_per_call`), so inputs of this size need a raised `@limits` fuel. The `parseTable` column test (23.7 M at 1 000 columns, 34.1 M at 2 000) includes the harness building its input, so it is no per-cell parser figure; its ratio of 1.43 shows no quadratic growth. | No change: linear, measured (ratio about 2.1 when n doubles). Recorded for the 8.Perf list. | `csv_hostile_shapes_and_fuel` |
| CSV-8 | low | csv | With an empty `quoteChar`, a trailing `[""]` record (for example `[["#a"], [""]]`) was written as `#a\r\n`, which reads back as one record. The row was silently dropped, while every other unwritable cell is `Err`. Found by `csv_random_round_trip_all_dialects` under `OXI_FUZZ_SEED=2` and `6`. | The trailing `[""]` record is always forced to `""`, so without a quote character the result is `Err(InvalidOptions)`. | `csv3_unparse_guards_comment_bom_and_bordered_delimiter` |
| GATE-1 | low | encoding tests | `gate/std-encoding` failed the gate's `cargo clippy --all-targets -D warnings` with 5 lints in `tests/std_encoding.rs` (`is_multiple_of`, `as_chunks`, byte string, repeated push). | Fixed the lints; clippy for all 11 gate crates is clean on the combined branch. | the gate clippy step |

No finding in `std/encoding` or `std/random`. What was checked, and passed:

- **encoding**
  - Every byte string of length 0 to 2 (65 793 inputs) round-trips through all six codecs.
  - Exhaustive canonical-tail sweeps cover std and URL alphabets, padded and unpadded, with every ASCII byte in the last symbol. Exactly 4/64 two-symbol endings and 16/64 three-symbol endings are accepted, and each accepted one re-encodes to itself.
  - The RFC 4648 section 10 vectors pass. 32 hostile padded strings are rejected: misplaced `=`, whitespace, NUL, the other alphabet, non-ASCII, extra padding.
  - Hex rejects odd length, `0x`, signs, spaces and Arabic digits.
  - 300 random arrays agree with an RFC-table encoder and with the `std-preview` base64-js and hex ports.
  - All 65 536 single UTF-16 units: strict decoding errs exactly on surrogates, lossy decoding gives U+FFFD, and `chars()`/`utf16Units` round-trip. 4 096 surrogate pairs decode to the right code point.
  - 400 surrogate-biased random unit sequences agree with `String::from_utf16` and `from_utf16_lossy`.
  - Both offset conversions agree with Rust at every index from -1 to len+1, including indices inside a code point and between the halves of a pair.
- **random**
  - The published xoshiro256** and SplitMix64 vectors pass. `seedRng` equals xoshiro256** over the first four SplitMix64 outputs for 21 seeds.
  - Engineered states were solved with modular inverses of 5 and 9 so that the first output is `2^64-1` or `0`:
    - `nextF64` is exactly `1 - 2^-53` and `nextF32` is `1 - 2^-24`;
    - `rangeF64(1, nextUp(1))` returns `1`;
    - `rangeF64(-MAX, MAX)` stays below `MAX`;
    - the 128-bit product edges (`x = bound = 2^64-1`) match `u128`.
  - 38 `belowU64` bounds, 30 `rangeU64`, 28 `belowU32` and 40 signed pairs for `rangeI64`/`rangeI32` (including `[I64_MIN, I64_MAX)`, `[I64_MIN, 0)` and `[-3, 2)`) all agree with Lemire's method on native `u128`, in two's complement.
  - The Lemire threshold-and-reject shape was checked exhaustively at 8-bit width (every bound 1..255 gives exactly uniform counts).
  - Chi-squared tests pass on 4 small ranges and on 24 shuffle orders for both `shuffle` and `shuffled`.
  - Fork, split and clone hold their properties: the parent advances exactly 4 draws, two forks differ, a child shares no output with the parent, and a clone is independent.
  - 17 invalid-argument calls all return `Err`.

## Not done / limits

- A complete 2^32 exhaustive Lemire check inside the VM is too slow. The exhaustive check runs at 8-bit width on the same algorithm shape, and the 32/64-bit code is pinned to the `u128` reference.
- The `std-preview/csv` comparison covers RFC-clean tables (no trailing `[""]` row, no leading or trailing spaces). The documented differences are pinned by the wave's own test.
