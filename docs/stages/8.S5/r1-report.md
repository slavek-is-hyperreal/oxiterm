# 8.S5 round R1: report and health metrics

Date 2026-12-03. Scope of this round (a small first round, owner's "puść ten test"): six small permissively licensed
libraries ported and tested against their originals, plus the friction log ([friction-r1.md](friction-r1.md)). The second
slice of R1 (same day, see the end of this file) fixed the AWFY findings F-1 to F-4 and added the compute-heavy port. **Not part of
this round:** the 8.3c foundation (a separate agent) and the OxiPerf run.

## What was ported

| Port | Original, version | Licence | Ported |
|---|---|---|---|
| `levenshtein` | fastest-levenshtein 1.0.16 (TypeScript) | MIT | whole module |
| `base64` | base64-js 1.5.1 | MIT | whole module |
| `hex` | hex-lite 1.5.0, browser build | MIT | whole browser build (the `fast/` build has an upstream bug, not ported) |
| `color` | color-convert 3.1.3 | MIT | 24 conversions of about 60 |
| `semver` | semver 7.8.6 | ISC | strict parse, compare, inc, diff, sort; no ranges |
| `duration` | iso8601-duration 2.2.0 (TypeScript) | MIT | whole module, plus a date helper |

Upstream URLs, revisions, licence texts and exact scope: `std-preview/<port>/README.md` and `upstream/`.

## Differential tests

Each generator runs the original under node (seeded inputs, hostile cases included) and writes the fixture; the Rust test
`oxiscript/oxiscript-cli/tests/std_preview.rs` runs every port through `oxi check`, `oxi fmt --check` and `oxi run`.

| Port | Cases | Result |
|---|---|---|
| levenshtein | 209 distances, 20 closest | identical |
| base64 | 83 encodings, 129 decodings (errors included) | identical |
| hex | 46 encodings, 224 decodings (lenient `parseInt` cases included) | identical |
| color | 4869 conversions in 24 groups | 18 groups bit-identical; 6 with pow/sin/cos within 1e-9 relative and identical rounded output |
| semver | 224 parses, 432 comparisons x 8 operators, 441 identifier pairs, 432 diffs, 5016 `inc` calls, 43 sorts | identical |
| duration | 175 parses, 1260 `end`, 1260 `toSeconds`, 30 ISO strings | identical |

About 14 000 compared results in total. Three test targets in the Rust file, all green in a debug build (heavy ports skipped
by design, announced) and in release (all six run, 3.9 s).

## Health metrics

* **Ported without workaround.** 0 of 6 libraries needed no gap-filling helper. By lines: 28% of the port code (521 of
  1864 non-comment lines) is helper code that exists only because of a language or standard-library gap (estimate from the
  helpers named in the friction log: UTF-16 view, regex scanners, calendar, JS coercions, `jsRound`), 72% is direct
  translation. Per library: levenshtein 8%, base64 9%, color 11%, semver 35%, duration 42%, hex 77% (hex is 24 lines upstream).
  The public API of every port is complete for its stated scope.
* **Compile errors on the first try.** 9 diagnostics in 2095 lines of first-try port code, 0.43 per 100 lines, from three
  causes (the reserved word `any` used as a variable, twice, 6 diagnostics; `f()?.field`, 3). Levenshtein, base64 and
  color checked clean at once; one more error in a generated driver (`xs.join`). The author had the authoring skill loaded,
  so this is the rate of an informed writer, not of a model writing TypeScript from habit. Run-time divergences found by the
  differential tests in first versions: 3 (base64 array size, colour `-0`, driver local limit), all fixed.
* **TS to OxiScript length.** Non-blank, non-comment lines, original (TS where the source is TS, otherwise JS, only the
  ported part) against the port:

| Port | Original | OxiScript | Ratio |
|---|---|---|---|
| levenshtein (TS) | 138 | 161 | 1.17 |
| base64 (JS) | 117 | 146 | 1.25 |
| hex (JS) | 19 | 91 | 4.79 |
| color subset (JS) | 445 | 445 | 1.00 |
| semver subset (JS) | 555 | 745 | 1.34 |
| duration (TS) | 102 | 276 | 2.71 |
| total | 1376 | 1864 | 1.35 |

  Ports that need only language features sit at 1.0 to 1.3; the big ratios are exactly the gaps (regex, Date, lenient
  JS coercions).
* **Performance against the original (rough).** `oxi run` of a whole driver on the release build (wasmi interpreter,
  compile included, about 0.04 s) against `node` running the generator (startup 0.05 s plus input generation plus the
  original): levenshtein 0.12 s against 0.11 s, hex 0.13 against 0.07, base64 0.37 against 0.12, duration 0.43 against
  0.11, colour 0.77 against 0.14, semver 1.3 against 0.26. Net of start-up and compile this is about 1.5x to 8x slower than
  V8 on these workloads; no number here is a benchmark (one machine, shared, three runs, best taken). A debug `oxi` is 100
  to 200 times slower than release ([S5-R1-18](friction-r1.md)). Proper numbers belong to an OxiPerf run.
  **Update (2026-12-03, later):** performance against the originals is now measured by OxiPerf (`origin lib`, workloads `lib_levenshtein`, `lib_base64`, `lib_hex`, `lib_color`, `lib_semver`, `lib_duration`, `lib_stackblur`: each runs the port on every OxiScript engine and the original library under node on the same deterministic input with the same checksum; see [docs/bench/oxiperf.md](../../bench/oxiperf.md)). The rough whole-driver numbers above are superseded and kept only as the historical record.
* **Compiler bugs found.** 0 miscompilations and 0 checker false accepts (not looked for systematically: the ports were the
  test). One compiler limit that rejects a valid program (array literals: one Wasm local per element,
  [S5-R1-06](friction-r1.md)). One upstream bug in the original (hex-lite `fast/`).
* **Friction entries.** 20 (3 high, 4 medium, 13 low; S5-R1-06 is a compiler limit, not a bug).

## What to add next (ranked)

1. **`std/regex`** (pure, linear time, captures and positions), or at least `captures` and `findAt` in the `rust:regex`
   shim: S5-R1-13. Biggest multiplier for the remaining ports (semver ranges, dates, parsers).
2. **`std/date`** (civil date arithmetic, `toISOString`/`parseISO` on epoch ms) and a `host:clock`: S5-R1-14.
3. **Array literals as data** (no local per element) so lookup tables of any size compile: S5-R1-06.
4. **UTF-16 and JS-interop helpers in `std/string`** (`utf16Units`, `utf16Length`, `trimJs`, `jsNumber`, `parseIntPrefix`,
   `toJsString`) and `roundHalfUp` in `std/math`: S5-R1-02, 08, 09, 11, 12.
5. **Unsigned integer indexes**: S5-R1-16.
6. **Faster `join`, `fill` and string building** (8.Perf item b): S5-R1-17.
7. **Optimised dev profile for the wasmi crates** so debug `cargo test` is usable: S5-R1-18.
8. Diagnostics: shift-trap text, `join` pointer to `std/array`, `any` as an identifier, fuel used on `oxi run -v`
   (S5-R1-03, 04, 05, 19).

## Open items for the next slice of R1

The AWFY findings F-1 to F-4 (checker accepts what lowering rejects, null narrowing in closures and loops), a
compute-heavy port (image filter or matrices) and the 8.3c compute foundation; the OxiPerf run that every round ends with;
the BAD ACTOR round for any language-core change that follows from the list above (this round changed no compiler code).

## Second slice: AWFY fixes and the compute-heavy port

* **AWFY F-1 to F-4** ([awfy-findings.md](../8.Bench/awfy-findings.md)): F-1 (`T | null === T`) and F-2 (`let x: T;` without
  initialiser) are supported in the lowering, F-3 and F-4 (narrowing lost across a field write in a closure or loop) by a more
  precise rule in the checker; no new reason code. A fifth bug, S5-R1-22 (field write through a narrowed `S | null` struct
  variable, `OXS-E0702`), was found by the F-4 tests and fixed. Regression tests: `oxiscript-lower/tests/s5_r1_findings.rs`
  (run, leak-free), `oxiscript-check/tests/s5_r1_narrowing.rs` (accept and must-reject).
* **`stackblur`** (StackBlur 3.0.1, MIT, `processImageDataRGBA`): 110 generated images (nine of them are the shared fixtures in `tests/fixtures/`), output checksums and first pixels
  identical to the original under node. Non-blank, non-comment lines of the ported part: 239 in the original (tables included), 782 in the port, because the formatter prints a table one number per line (510 lines); without the two tables 205 against 272, ratio 1.33. Friction: S5-R1-21 (ring needs `next ?? self`), S5-R1-23 (no clamping float-to-byte conversion), S5-R1-24 (no `ToUint32`),
  S5-R1-25 (typed-array out-of-range reads are `NaN` in JS, a trap here). Ported without a gap-filling helper: no (helpers `nx`,
  `clampByte`, `scaled`, about 30 of the 272 lines, 11%). First-try compile errors of the port: 0. Run time (release `oxi`, one machine, compile included): 1.3 s for the 110-case driver against 0.13 s for `node tests/gen.mjs` (original plus input generation plus fixture writing), about 10x; in a debug build the driver takes about 6 minutes, so `std_preview.rs` runs it only in release or with `OXI_S5_FULL=1` (the merge gate does not necessarily build release for this test: the local release run is the verification, all 110 cases identical).
* Friction entries after this slice: 25.
