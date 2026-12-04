# 8.S5 round R1: friction log

Written 2026-12-03 while porting six small libraries ([ports](../../../std-preview/README.md)). One entry per place where
the language, the checker, the standard library or the tooling got in the way. Nothing was worked around silently: every
helper, tolerance or deviation in a port is named here and in the port's README. Round metrics and the ranked
"what to add next" list are in [r1-report.md](r1-report.md).

Categories: missing std, language feature, checker message, performance, compiler limit, tooling. Severity: high (blocks or
distorts real ports), medium (costs real code), low (annoyance or documented behaviour). **No compiler bug (miscompilation or wrong
accept) was hit by the six ports of the first slice; one compiler limit, S5-R1-06, rejects a valid program cleanly.** The second
slice (S5-R1-21 to S5-R1-25) fixed the AWFY bugs F-1 to F-4 of [awfy-findings](../8.Bench/awfy-findings.md), found one more
lowering bug while testing them (S5-R1-22), and added the compute-heavy port `stackblur`.

Facts checked before an entry claims a gap: `docs/oxiscript/std.md`, `grammar.md`, `ir.md`, the `oxiscript/rustlib/`
shims and `oxiscript-abi/idl/`.

| Id | Library | Category | Severity | One line |
|---|---|---|---|---|
| S5-R1-01 | all | tooling | low | an import cannot leave the entry file's directory |
| S5-R1-02 | levenshtein, base64, hex, semver | missing std | medium | no UTF-16 view of a string |
| S5-R1-03 | levenshtein | checker message | low | shift count of the type width or more traps with an "index out of bounds" text |
| S5-R1-04 | base64 (driver) | checker message | low | `xs.join(",")` gives no pointer to `std/array` `join` |
| S5-R1-05 | hex, duration | checker message | low | `any` is a reserved word, also as a variable name |
| S5-R1-06 | color (driver) | compiler limit | high | an array literal costs one Wasm local per element, 12000 per function and per module (**resolved in R2**) |
| S5-R1-07 | all | tooling | low | `host:log` cap on lines per run and bytes per line |
| S5-R1-08 | duration | language feature | low | number text differs from JS for large values |
| S5-R1-09 | color | missing std | low | `round` is ties-to-even, JS `Math.round` rounds halves up |
| S5-R1-10 | color | missing std | low | `pow`, `sin`, `cos` differ from V8 in the last place |
| S5-R1-11 | semver | missing std | low | JS coercions (`trim`, `Number(string)`, `isNaN(string)`) have no library form |
| S5-R1-12 | hex | missing std | low | no JS-style lenient `parseInt` |
| S5-R1-13 | semver, duration, color | missing std | high | no regex in pure OxiScript; `rust:regex` is a linked crate with three functions |
| S5-R1-14 | duration | missing std | high | no date or calendar type |
| S5-R1-15 | semver | checker message | low | `f()?.field` is read as optional chaining |
| S5-R1-16 | levenshtein | language feature | medium | unsigned integers cannot index an array (**resolved in R2**) |
| S5-R1-17 | base64, hex, semver | performance | medium | `join`, `fill` and string building push one byte at a time |
| S5-R1-18 | all | tooling | medium | a debug build runs the ports about 100 to 200 times slower than release |
| S5-R1-19 | all | tooling | low | a run cannot say how much fuel it used |
| S5-R1-20 | color | language feature | low | JS `-0` from `%` is lost on integers (note) |
| S5-R1-21 | stackblur | language feature | medium | a class cannot hold a non-null field of its own type, so a ring needs `next ?? self` (AWFY F-7 again) |
| S5-R1-22 | (found by the F-4 tests) | compiler bug, fixed | high | a field write through an `S \| null` struct variable narrowed to `S` failed in the lowering (`OXS-E0702`) |
| S5-R1-23 | stackblur | missing std | medium | no clamping float-to-byte conversion (what a store into `Uint8ClampedArray` does) |
| S5-R1-24 | stackblur | missing std | low | no `ToUint32` of a wide product, `>>>` on a double |
| S5-R1-25 | stackblur | language feature | low | typed-array reads past the end give `undefined` in JS and trap here (note) |
| S5-R2-01 | snarkdown, dayjs, csv | missing std | high | no regex engine with capture groups, `/gm` flags, or callback `replace` (`S5-R1-13`) |
| S5-R2-02 | dayjs | missing std | high | no `std/date` calendar arithmetic (`daysFromCivil`, `civilFromDays`, `MakeDay`) (`S5-R1-14`) |
| S5-R2-03 | snarkdown, csv | missing std | medium | no `indexOfFrom(s, needle, from)` or non-allocating `startsWithAt(s, byteIdx, pat)` in `std/string` |
| S5-R2-04 | jsonpatch | missing std | medium | no `std/json` AST (`JsonValue`), `parse`, or `stringify` (`rust:json` is host-only/string-only) |
| S5-R2-05 | jsonpatch | missing std | medium | no `insertAt` / `removeAt` / `splice` on arrays (`T[]`) in `std/array` or built-ins |
| S5-R2-06 | jsonpatch | language feature | medium | no structural `===` on unions/arrays and shared mutable references across cloned patches |
| S5-R2-07 | csv, jsonpatch | tooling / language feature | low | `Map` keeps insertion order while JS object keys sort integer indices first; test drivers need raw escaping |
| S5-R2-08 | dayjs | checker message | low | `OXS-W0006` implicit widening warnings on `i32` arithmetic passed to `i64`/`f64` params |
| S5-R2-09 | dayjs | missing std | low | ties-to-even `round` vs JS `Math.round` (`S5-R1-09`) and `1e-4` vs `1e-6` float output (`S5-R1-08`) |
| S5-R2-10 | snarkdown, csv | language feature | low | `s.slice` traps on mid-codepoint UTF-8 boundaries (`OXS-E0425`) and UTF-8 vs UTF-16 `cursor` (`S5-R1-02`) |
| S5-R2-11 | dayjs | tooling | low | vendored ESM directory uses extensionless imports requiring a custom Node loader hook |

## S5-R1-01 an import cannot leave the entry file's directory

* Library: all (test layout).
* Original: a test file in `tests/` importing `../lib`.
* OxiScript: `import { f } from "../levenshtein"` gives `OXS-E0302: the import path leaves the project root`. The
  generated driver therefore sits next to the port (`test_main.oxs`) instead of under `tests/`.
* Proposed fix: none needed for the language (the rule is a sandbox rule); a project layout with `src/` and `tests/`
  needs `oxi.toml` roots. Low.

## S5-R1-02 no UTF-16 view of a string

* Library: fastest-levenshtein, base64-js, hex-lite, semver.
* Original: `a.charCodeAt(i)`, `str.length`, `str.substr(s, 2)`, `version.length > 256` (all in UTF-16 code units).
* OxiScript: a local helper `utf16(s: string): u32[]` (13 lines) in three ports: `for (const cp of s.chars())`, emit
  one unit, or a surrogate pair above U+FFFF. semver adds `utf16Length` and a hand-written `trim`.
  Strings are UTF-8 on purpose (`s[i]` and `.length` do not exist), but every JS library indexes by code unit.
* Proposed fix: `std/string` gets `utf16Units(s): u32[]`, `utf16Length(s): i32`, `fromUtf16(units: u32[]): Result<string, string>`
  and `trimJs(s)` (JS whitespace set), documented as interop helpers. High value for the "port the world" goal.

## S5-R1-03 a shift by the width or more traps, with an index message

* Library: fastest-levenshtein (`1 << k` with `k` up to the string length; JS masks `k` to 5 bits).
* OxiScript: `x << k` with `k >= 32` at run time ends the program with "an array or string index was out of bounds
  [OXS-E0425]" (`ir.md` says the trap is `bounds`: documented, but the text names the wrong thing). A constant count is
  rejected at compile time (`OXS-E0102`, good). Written as `1u32 << (k & 31)`.
* Proposed fix: the trap text for a shift should say "shift amount out of range"; consider `x.shl(k)` / a documented
  masking form (the IR already has `.wrap`) so a port of masking code is one call.

## S5-R1-04 `xs.join(",")` gives no pointer to `std/array`

* Library: base64 test driver (a TS habit; first-try error).
* Checker: `OXS-E0108 property join does not exist on type string[]` with the help "Check the spelling or the type".
  The function exists as `join(xs, sep)` in `std/array`.
* Proposed fix: when a missing method has a same-named free function in a bundled `std` module, add that to the help
  text (and an `advice` fix with the import). Same for `parseInt`, `padStart`, `sort`.

## S5-R1-05 `any` as a variable name

* Library: hex-lite and iso8601-duration (my own variable `let any = false`, twice: 6 diagnostics, one cause).
* Checker: `OXS-E0900 any is reserved ... use a concrete type or a discriminated union`. The advice is right for a type
  and wrong for an identifier.
* Proposed fix: say "`any` is a reserved word: rename the variable" when it is used as a name. Low.

## S5-R1-06 an array literal costs one Wasm local per element (limit 12000)

* Category: compiler limit (the program is rejected with a code, nothing is miscompiled).
* Library: color-convert test driver (4000 inputs as literals); would hit any library with a large table
  (Unicode data, CRC and S-box tables above 12000 entries, sample data).
* Minimal repro: a module with one global `const T: i32[] = [0, 1, 2, ..., 12999];` (13000 literal elements, produced
  with a one-line `node -e`) and a `main` that prints `T.length`. `oxi run` says
  `OXS-E0603: @init.globals: function needs 13003 Wasm locals; the limit is 12000`. The same literal returned from an
  ordinary `function` gives the same error for that function. In a module the limit is shared by **all** globals (two
  arrays of 9000 elements give 18005 locals in `@init.globals`), and the message names no source constant.
* **Resolved in round R2 (2026-12-03):** a literal of 32 or more numbers or `bool`s (every element a literal, possibly negated)
  lowers to the new IR op `array.const`: the bytes live in a `blob` declaration of the data segment and a fresh array is
  copied from it (`memory.copy`) on every evaluation, so there is no Wasm local per element and the code does not grow with the
  table. The 13 000-element global, two 9 000-element globals and a 40 000-element literal inside a function compile and run.
  Measured on the colour test driver (183 KB of source, release build of `oxi`): Wasm 1 505 585 to 195 593 bytes, `oxi build`
  0.33 s to 0.17 s, peak memory 44 MB to 29 MB; the colour port itself is unchanged (78 656 bytes) and the driver output is
  byte-identical to `tests/expected.txt`. Limit that remains: a literal with a non-constant element (a variable, a call, a
  string, an object) keeps one local per element. Tests: `oxiscript-lower/tests/r2_arrays.rs`, `oxiscript-ir/tests/blob.rs`.
* Workaround used (in the generated test driver, not in a port): each input table is a function returning its literal
  (limit is per function), at most about 3000 elements each.
* Proposed fix: lower array literals to a data segment or a loop of stores instead of one local per element (a table of
  constants is the normal case); until then name the offending global in the message. Severity high: it is a compiler
  limit that a straight port of a lookup-table library meets.

## S5-R1-07 `host:log` caps

* Library: all (the first colour driver printed 4869 lines).
* `oxi run` keeps at most 1000 lines and 64 KiB of output per run (`MAX_LINES` and `MAX_OUTPUT_BYTES` in
  `oxiscript-playground/src/run.rs`; the rest is counted: `N log line(s) dropped (output cap)` on stderr; the long
  colour lines hit the byte cap first, at 883 lines) and cuts a line at 1024 bytes (`line truncated at 1024 bytes`). Both are announced, not silent, but a differential test cannot print one
  line per case. Workaround: generated drivers print one `name count checksum` line per group (checksum over UTF-8
  bytes), with `--verbose` in each generator for debugging.
* Proposed fix: none for `host:log` (the caps are a security choice). A future `host:fs` (8.IO) or an `oxi run --stdout-limit`
  for developers would let tests print everything. Low.

## S5-R1-08 number text differs from JS for large values

* Library: iso8601-duration (`parse("P99999999999999999999Y")`).
* Original: `String(1e20)` is `"100000000000000000000"`, `String(1e21)` is `"1e+21"`.
  OxiScript: `1e20` prints `"1e20"` (scientific from 1e16, no `+`), `-0.0` prints `"-0"` where JS prints `"0"`. This is documented
  (`grammar.md` 1.2 "Number text") and the right text for the language; it only matters when a test compares text with JS.
  The fixtures avoid such values and print `-0` explicitly on both sides.
* Proposed fix: optional `std/string` `toJsString(x: f64)` for interop ports. Low.

## S5-R1-09 `round` is ties-to-even; `Math.round` is half-up

* Library: color-convert (rounding of every public conversion, `rgb.hex`, `rgb.ansi16`, `rgb.ansi256`).
* Original: `Math.round(2.5) === 3`, `Math.round(-0.5) === -0`. OxiScript `std/math` `round(2.5)` is 2 (documented).
* Workaround: `jsRound(x)` (10 lines: `floor`, compare the fraction, restore `-0`).
* Proposed fix: add `roundHalfUp` to `std/math` and say in the std doc that `round` is not JS's `Math.round`. Low, but it
  silently changes the output of any port that rounds, so the doc line matters.

## S5-R1-10 `pow`, `sin`, `cos` differ from V8 in the last place

* Library: color-convert (`xyz`, `lab`, `lch` conversions).
* The deterministic `std/math` agrees with V8 on `pow(0.5, 2.4)` but not on every input (one-unit differences in the last
  digit of `xyzToRgb`). Documented bound is 1 to 2 ULP, so this is expected, but a byte-exact differential test is
  impossible. Test policy: bit-identical text for the 18 conversions without transcendentals; for the other six the driver
  compares with the original's raw values at relative 1e-9 and requires identical rounded results (the public API).
  Not a silent tolerance: it is written in `std-preview/color/README.md` and in the generator.
* Proposed fix: none (determinism across targets is the goal); keep the tolerance rule for every float port.

## S5-R1-11 JS coercions have no library form

* Library: semver (`inc` uses `isNaN(this.prerelease[i])` on strings such as `"1e3"`, `"0x1f"`, `"Infinity"`, `"-5"`;
  `version.trim().match(...)`).
* Workaround: `numberOfStringIsNaN` (55 lines, only the forms the identifier alphabet can spell) and `trimJs` with the
  ECMAScript whitespace table. Faithful, and tested (`1.2.3-beta.1e3` and friends are in the fixture), but nobody would
  write this by hand twice.
* Proposed fix: part of the S5-R1-02 interop helpers: `std/string` `jsNumber(s): f64` (NaN allowed) and `trimJs`. Low.

## S5-R1-12 no lenient `parseInt`

* Library: hex-lite (`parseInt(str.substr(s, 2), 16)` is used on arbitrary text; it skips whitespace, takes a sign and a
  `0x` prefix, stops at the first non-digit, gives NaN, stored as 0 in a `Uint8Array`).
* `std/string` `parseInt` is strict (`Result`), correctly: the port wrote `parseInt16AsByte` (45 lines) to reproduce the
  original on bad input, which the original does not intend.
* Proposed fix: `parseIntPrefix(s, radix): i64 | null` (longest valid prefix) in the interop helpers. Low.

## S5-R1-13 no regular expressions in pure OxiScript

* Library: iso8601-duration (module-level `new RegExp(...)`, `.match`), semver (`internal/re.js`, the `FULL` pattern),
  color-convert (`/[a-f\d]{6}|[a-f\d]{3}/i`), hex-lite (indirectly).
* Facts: `rust:regex` exists (8.N slice 1) as a linked crate with three functions, `isMatch`, `find` and `replaceAll`
  (`oxiscript/rustlib/regex.oxs`); it needs `@rust("regex")` or `[rust] crates`, about 10M+ fuel per Unicode class, and is
  not a port. It has no capture groups and no match positions, which all three libraries need.
* Workaround: hand-written scanners: `matchFull` and `classifyPre` in semver (about 120 lines for one regex family),
  `parse` scanning in duration (about 90 lines), `hexToRgb` (30 lines). Behaviour was checked against the originals on
  generated and hostile input (all pass), but each scanner is a place where the port can drift from the pattern.
* Proposed fix: `std/regex` in OxiScript (backtracking-free, linear, the `regex` crate's syntax subset: classes,
  repetition, groups with captures, anchors, case-insensitive flag), ported or generated; or extend the `rust:regex` shim
  with `captures(pattern, text): string[]` and `findAt`. This is the single biggest multiplier for the remaining ~50 ports.

## S5-R1-14 no date or calendar

* Library: iso8601-duration (`end`, `toSeconds` use `Date`, `setFullYear`, `setMonth`, `setDate`, `getTimezoneOffset`).
* There is no `host:clock`, no `std/date` (checked: std.md, abi.md, the IDL list). The port carries about 115 lines:
  proleptic Gregorian days-from-civil and back, month overflow like `MakeDay`, `TimeClip`, `toISOString`. UTC only, the
  local zone does not exist.
* Proposed fix: `std/date` with civil-from-days, days-from-civil, `isLeap`, `daysInMonth`, `toISOString`/`parseISO` on
  epoch milliseconds (pure, no zone), plus a `host:clock` capability for "now" (8.IO). High: dates are in nearly every
  application library.
* **Status (updated for `std/date` v0):** the pure calendar/UTC part is now resolved by `std/date` (`oxiscript/std/date.oxs`, documented in `docs/oxiscript/std.md`), providing value `struct` types `Date`, `DateTime` (`i64` epoch milliseconds), and `Duration`, Howard Hinnant `daysFromCivil`/`civilFromDays`, `isLeapYear`, `daysInMonth`, `daysInYear`, `dayOfWeek`, `dayOfYear`, strict ISO 8601 parsing and formatting (including `±HH:MM` conversion to UTC and `PnYnMnWnDTnHnMnS` duration parsing/addition), and end-of-month-clamped `addMonths`/`addYears`. Remaining open outside pure `std/date` v0: `host:clock` for wall-clock "now" (8.IO) and local/IANA timezones. (The `std-preview/duration` port keeps its JS-compatible `MakeDay` month-overflow / `TimeClip` / unanchored regex-like behaviour untouched.)

## S5-R1-15 `f()?.field`

* Library: semver (`Ok(parse(version)?.major)`, a TypeScript/Rust blend).
* Checker: `OXS-E0106 ?. is optional chaining; parse(version) is a Result` (three errors on the first check). The message is
  accurate; the fix is two lines (`const v = parse(version)?; return Ok(v.major);`).
* Proposed fix: none needed, or a `maybe-incorrect` fix that splits the statement. Low.

## S5-R1-16 unsigned integers cannot index an array

* Library: fastest-levenshtein (14 places `peq[a[i] as i32]`, where `a[i]` is a UTF-16 unit and a bit mask in `u32`).
* Checker: `OXS-E0100 expected i32, found u32` with the fix "Convert with `as i32`" (machine-suggested, accepted).
* Cost: noise in every table-lookup port (levenshtein, base64, color). Index by `u32` or `u8` loses nothing: the
  bounds check already rejects out-of-range values.
* Proposed fix: allow any integer type as an index (a negative signed value still traps). Medium for readability.

* **Resolved in round R2 (2026-12-03):** any integer type (`i8` to `i64`, `u8` to `u64`) indexes an array. A negative value, a
  value beyond the array and an `i64`/`u64` value outside the `i32` range all trap `bounds` (nothing wraps into range). The
  casts were removed from `std-preview/levenshtein` (9 places) and `std-preview/base64` (19 places); the differential tests
  are unchanged. Tests: `oxiscript-lower/tests/r2_lang.rs`, `oxiscript-check/tests/r2_lang.rs`.

## S5-R1-17 `join`, `fill` and string building push one byte at a time

* Library: base64 (`fromByteArray`: `join` per 3 bytes and per chunk), hex (`fromUint8Array`), semver (`sort`, `format`).
* `std/array` `join` and `fill` are `while` loops that push one byte or element per step
  (`oxiscript/std/array.oxs`, read, not profiled). Suspected, not measured: this is where the 0.37 s of the base64
  fixture (release, 40001-byte encodings) goes.
* Proposed fix: intrinsics for array fill and string concatenation of an array (a memcpy-class operation); this is
  already the shape of 8.Perf item (b) "template strings in one allocation". Medium.

## S5-R1-18 debug build is 100 to 200 times slower than release

* Library: all (test infrastructure). The same driver: base64 75 s debug against 0.39 s release, colour 60 s against
  0.75 s, semver over 120 s against 1.4 s (wasmi interpreter inside an unoptimised `oxi`).
* Consequence: `cargo test` in debug would take minutes, so `std_preview.rs` runs four heavy ports only in release or
  with `OXI_S5_FULL=1` (announced on stderr, never silent), and checks all ports in both.
* Proposed fix: `[profile.dev.package.wasmi] opt-level = 3` (and `oxiscript-runtime`) in the workspace `Cargo.toml`
  would make the debug test cost small without hurting debuggability of the rest. Not done in this round (it touches a
  shared file and every developer build). Medium.

## S5-R1-19 a run cannot say how much fuel it used

* The default budget is 10M; the levenshtein driver (229 cases) needs more, the other drivers need up to 2e9. Finding
  the number was trial and error (`--fuel`, `@limits`). `oxi run --measure` is planned (8.Lim2).
* Proposed fix: print fuel used on `oxi run -v` now, ahead of 8.Lim2. Low.

## S5-R1-20 JS `-0` from `%` on negative numbers

* Library: color-convert `ansi256.rgb` (`(rem % 6) / 5 * 255` is `-0` for `rem = -12`).
* An integer `%` cannot produce `-0`; the first port used `i32` and failed the test on `-0` against `0`. Fixed by doing the
  arithmetic in `f64` (`a % 36.0`), which is also what the original does. Not a language defect: a note for ports that
  turn a JS `number` into an integer type: the choice is observable through `-0`. Low.

## Not friction, recorded for the owner

* **Upstream bug in hex-lite 1.5.0, `fast/` build:** `toUint8Array` writes `setUint32(s / 8, ...)` where `s / 2` is
  meant, so any input of 16 or more hex digits decodes wrongly (details in `std-preview/hex/README.md`). Found while
  choosing the variant to port; the browser build is correct and is the one ported.
* Bugs that the differential tests caught **in my first versions of the ports** (all fixed, none in the compiler):
  base64 returned a shorter array than the pre-sized `Uint8Array` (`AAAA====`), colour `ansi256.rgb` lost `-0`, the
  colour driver exceeded the Wasm local limit (S5-R1-06).
* Things that worked first time and are worth keeping: module-level mutable arrays, `switch` on numbers with `default`,
  grouped `case` labels, generic helper functions with closures, exhaustive `switch` as the last statement of a function,
  `T | null` narrowing on locals, `?` propagation inside methods, classes with `Result`-returning mutating methods.

## S5-R1-21 a ring of objects needs a nullable `next` and a fallback

* Library: StackBlur (the sliding window is a circular linked list of `BlurStack` objects).
* Original: `stack = stack.next` on a field that is `null` only until the ring is closed.
* OxiScript: `class BlurStack { next: BlurStack | null = null; }` is the only way to build the ring (`OXS-E0115` for a
  non-null field of its own type, `OXS-E0119` for `this` in a constructor, AWFY F-7), and every step is a helper
  `nx(s) { return s.next ?? s; }` whose fallback never runs. One extra null test per step in the innermost loops.
* Proposed fix: the F-7 item of the 8.S5 list (allow a class to refer to itself through a non-null field assigned after
  construction, or an explicit `unsafe` initialiser for cyclic structures). Medium.

## S5-R1-22 a field write through a narrowed `S | null` struct variable failed in the lowering

* Found by: the regression tests for AWFY F-4 (the loop in the finding writes through a narrowed variable; with the
  F-4 fix the checker accepts a `s.n += 1` on `s: S | null` after a null guard, and the lowering rejected it).
* Repro: `struct S { n: i32; } function a(s: S | null): i32 { if (s === null) { return 0; } s.n += 1; return s.n; }`:
  `oxi check` ok, `oxi build` `OXS-E0702: getfield on a value of type ref S_3?, expected ref S_3` (four errors, the
  copy-on-write sequence of the struct was applied to the nullable slot). Not caused by the loop: the straight-line
  version fails the same way on the commit before this round.
* Fixed in the lowering: the copy-on-write sequence (`cow_with`) and the field-owner reads (`parent_read`) unwrap a nullable
  place, work on the value and store back the nullable form. The same bug class in a variable captured by a closure (a cell)
  and in a narrowed struct *field* of type `Inner | null` (`t.inner.v = 5`) was found by probing and fixed in the same place. Regression tests: `oxiscript-lower/tests/s5_r1_findings.rs`. A checker-accepts-but-lowering-rejects bug of
  this kind is exactly what the differential ports are meant to find; it needed a struct that is nullable and written to.

## S5-R1-23 no clamping conversion from a float to a byte

* Library: StackBlur: `pixels[i] = x` on a `Uint8ClampedArray` with `x` a double (NaN gives 0, the value is clamped to
  0..255 and rounded half to even).
* OxiScript: a local `clampByte(x: f64): u8` (14 lines: `floor`, the fraction, a parity test), because `as u8` on a
  float is not allowed without a range proof and `saturating<u8>()` exists only for integers.
* Proposed fix: `std/math` `clampToByte(x: f64): u8` (and `...F32`), documented as the WebIDL clamp conversion, next to
  the existing `round` (ties-to-even). Medium for image and audio code.

## S5-R1-24 no `ToUint32` of a double

* Library: StackBlur: `(aSum * mulSum) >>> shgSum`, where the product exceeds 2^32 for a radius above about 128.
* Correction (8.3c slice 2 BAD ACTOR S2-12): the product never reaches 2^32; its maximum, 255 (r + 1)^2 mulTable[r], is
  4,294,576,125 at r = 254. It passes 2^31 from r = 181, which is why JavaScript needs `>>>` rather than a signed `>>`; in
  the port's `i64` the mask is a no-op.
* OxiScript: the product in `i64`, `& 4294967295i64`, then `>>`; correct and short (`scaled`), but a JS author must know the
  product is reduced modulo 2^32 before the shift. Low; a `toUint32(x: f64)` in `std/math` would name it.

## S5-R1-25 typed-array reads past the end (note)

* Library: StackBlur. For a height of 1 or a radius of 255 the original reads outside the `Uint8ClampedArray`; JS gives
  `undefined`, the sums become `NaN` and the output is silently all zeros. The port traps (`OXS-E0425`). Recorded in the
  port README; the tests stay inside the contract. Not a defect of OxiScript: the trap is the intended behaviour.

## S5-R2-01 no regex engine with captures, flags, or callback `replace`

* Library: Snarkdown, Day.js, PapaParse (`S5-R1-13` revisited).
* Original: Snarkdown runs one global alternation regex with `/gm`, backreferences (`\2`), non-greedy wildcards, and a recursive `tokenize` loop calling `tokenizer.exec(md)`; Day.js parses ISO 8601 with `/^(\d{4})[-/]?(\d{1,2})?...$/` and formats tokens via `formatStr.replace(REGEX_FORMAT, (match, $1) => ...)`.
* OxiScript: 468 lines of hand-written UTF-8 byte/line scanner helpers in `std-preview/snarkdown/snarkdown.oxs` (`lineTermLen`, `isAtLineStart`, per-branch matchers returning `Match { ok, start, end, kind, g1, g2 }`) and 179 lines of manual digit/separator scanning in `std-preview/dayjs/dayjs.oxs`.
* Category: `missing std`. Severity: `high`.
* Proposed fix: add a pure-OxiScript `std/regex` (finite-state matcher with capture groups, `^`/`$` multiline mode, `execFrom`, and `replaceAllWith` callback), or a deterministic host-independent regex primitive compiled into Wasm.

## S5-R2-02 no `std/date` calendar and civil-date arithmetic

* Library: Day.js (`S5-R1-14` revisited).
* Original: relies on `new Date(Date.UTC(...))`, `getUTCFullYear`, `getUTCMonth`, `getUTCDate`, `getUTCDay`, `setUTCDate`, and V8's epoch math.
* OxiScript: 61 lines in `std-preview/dayjs/dayjs.oxs` implementing `floorDiv`, `floorMod`, `daysFromCivil`, `civilFromDays`, `makeDay`, `makeDate`, and `timeClip` (Howard Hinnant's civil calendar algorithm).
* Category: `missing std`. Severity: `high`.
* Proposed fix: add `std/date` with proleptic Gregorian UTC civil conversions, epoch-millisecond decomposition (`year`, `month`, `day`, `weekday`, `hour`, `minute`, `second`, `ms`), and month/year clamping helpers.

## S5-R2-03 no `indexOfFrom` or `startsWithAt` in `std/string`

* Library: Snarkdown, PapaParse.
* Original: `input.indexOf(delim, cursor)`, `input.indexOf(quoteChar, nextSearch)`, and `md.slice(i)` prefix checks.
* OxiScript: `s.indexOf(needle)` in built-ins accepts no start offset, and `s.slice(i, i + k)` traps with `OXS-E0425` if `i + k` falls mid-codepoint (triggered on UTF-8 inputs containing `'ś'`). Each library re-implemented `startsWithAt(s, idx, pat)` and `indexOfFrom(s, pat, from)` (~30–50 lines using `byteAt`).
* Category: `missing std`. Severity: `medium`.
* Proposed fix: add `indexOfFrom(s, needle, fromByte)` and `startsWithAt(s, byteIdx, pat)` (with safe bounds/prefix byte checks) to `std/string`.

## S5-R2-04 no `std/json` AST, parser, or serializer

* Library: fast-json-patch.
* Original: JavaScript objects, arrays, numbers, booleans, strings, `null`, and `JSON.parse` / `JSON.stringify` are built in.
* OxiScript: `oxiscript/rustlib/json.oxs` exposes only string-based host queries via `@rust("json")`, with no pure-OxiScript AST. `std-preview/jsonpatch/jsonpatch.oxs` had to define `type JsonValue` plus 230 lines of recursive-descent `parseJson` / `fmtJson` and 89 lines of AST constructors / `deepClone` / `areEquals`.
* Category: `missing std`. Severity: `medium`.
* Proposed fix: promote a canonical `JsonValue` discriminated union plus pure-OxiScript `parse` and `stringify` into `std/json` so JSON-manipulating libraries share one representation.

## S5-R2-05 no `insertAt` / `removeAt` on `T[]`

* Library: fast-json-patch.
* Original: `obj.splice(index, 0, val)` and `obj.splice(index, 1)`.
* OxiScript: 18 lines in `std-preview/jsonpatch/jsonpatch.oxs` (`arrayInsert` using `items.push(val)` + backward element shift loop; `arrayRemove` using forward shift loop + `items.pop()`).
* Category: `missing std`. Severity: `medium`.
* Proposed fix: add built-in `insert(idx, val)` / `remove(idx)` on `T[]` or generic `insertAt<T>` / `removeAt<T>` in `std/array`.

## S5-R2-06 no structural `===` on unions/arrays and aliasing under mutation

* Library: fast-json-patch.
* Original: custom recursive `areEquals` over JS values, while object literals and `deepClone` keep object identity explicit.
* OxiScript: `===` is disallowed on structs, arrays, and unions (`OXS-E0110`), requiring a 45-line recursive `areEquals` over `JsonValue`. Moreover, because `JsonValue`'s `"array"` holds `JsonValue[]` and `"object"` holds `Map<string, JsonValue>` (reference types), formatting a `PatchOp[]` log after `applyPatch` observed later in-place mutations from subsequent `add` ops until `fmtPatch` ran before mutation (or ops were cloned with `deepClone`).
* Category: `language feature`. Severity: `medium`.
* Proposed fix: derive/provide structural `equals` helpers or document clearly in std conventions where containers are reference types that require `clone()`.

## S5-R2-07 `Map` insertion order vs JS integer-key sorting, plus test escaping

* Library: PapaParse, fast-json-patch.
* Original: `Object.keys(obj)` in JS enumerates non-negative array-index integer keys (`"0"`, `"1"`, ...) in ascending numeric order before string keys; `JSON.stringify` escapes control characters cleanly.
* OxiScript: `std/collections` `Map<string, V>` preserves pure insertion order, so RFC 6902 `compare()` / `header: true` rows differ if tests iterate `keys()` naively without matching JS's key enumeration order. Additionally, printing raw `\n`/`\r`/`\t` through `host:log` formats differently unless drivers implement `quoteJsStr` (`~40` lines).
* Category: `tooling / language feature`. Severity: `low`.
* Proposed fix: note the `Object.keys` integer-key nuance for JS ports in testing docs, and expose standard string escaping in `std/json`.

## S5-R2-08 `OXS-W0006` implicit widening warnings inside `i32` expressions

* Library: Day.js.
* Original: `(other.y - this.y) * 12 + (other.M - this.M)` and `this.M + 1` operate on IEEE-754 `number`.
* OxiScript: `startOrEndOf` and `monthDiff` passed `i32` expressions directly where `i64`/`f64` was expected, triggering 2 `OXS-W0006` warnings on first check (`this.M + 1` and `(other.y - this.y) * 12 + (other.M - this.M)`). Fixed immediately with `(this.M + 1) as i64` and `((other.y - this.y) * 12 + (other.M - this.M)) as f64`.
* Category: `checker message`. Severity: `low`.
* Proposed fix: keep `OXS-W0006` (it caught exact truncation risk); already clear and actionable.

## S5-R2-09 `round` tie-breaking and float formatting threshold vs JS

* Library: Day.js (`S5-R1-08`, `S5-R1-09` revisited).
* Original: `Math.round(months)` rounds `+0.5` towards `+Infinity` (`Math.floor(x + 0.5)` / asymmetric half-up); JS `Number.prototype.toString()` switches to scientific notation below `1e-6`.
* OxiScript: `std/math` `round` rounds half to even, requiring a 9-line `jsRound(x)` in `dayjs.oxs`; built-in `f64.toString()` switches to scientific notation below `1e-4` (mismatching on `1.6667e-5` vs `0.000016667`), worked around in test formatting via fixed integer scaling (`trunc(v * 1e6)`).
* Category: `missing std`. Severity: `low`.
* Proposed fix: add `roundHalfUp` / `truncTo` in `std/math` and align `f64.toString()` scientific-notation threshold documentation (`1e-4` vs JS `1e-6`).

## S5-R2-10 UTF-8 slice traps and UTF-8 vs UTF-16 cursor offsets

* Library: Snarkdown, PapaParse (`S5-R1-02` revisited).
* Original: `str.slice(i, i + 2)` and `result.meta.cursor` count UTF-16 code units; arbitrary slice indices never fail.
* OxiScript: `snarkdown.oxs` initially trapped at runtime (`invalid UTF-8 text [OXS-E0425]`) when `slice(idx, idx + 2)` landed inside 2-byte `'ś'`; fixed via byte-wise `startsWithAt`. In `csv.oxs`, `meta.cursor` and `error.index` needed a `utf16Off(s, byteIdx)` helper to convert UTF-8 byte offsets into UTF-16 code-unit indices.
* Category: `language feature`. Severity: `low`.
* Proposed fix: add UTF-16 index conversion helpers to `std/string` for JS interop ports and prefer byte-safe `startsWithAt`.

## S5-R2-11 vendored ESM directory without `.js` extensions in Node

* Library: Day.js.
* Original: `std-preview/dayjs/upstream/esm/index.js` imports `'./constant'` and `'./utils'` without file extensions (meant for Rollup/Babel).
* OxiScript: Node 20 refuses extensionless relative ESM imports by default, so `std-preview/dayjs/tests/gen.mjs` registers an inline `node:module` resolve hook appending `.js` to load upstream unmodified under `node`.
* Category: `tooling`. Severity: `low`.
* Proposed fix: none needed in OxiScript; document the `node:module` hook pattern for R2+ `tests/gen.mjs` drivers when upstream ships unbundled ESM.

## Upstream bugs found in R2 (not friction)

* **PapaParse 5.4.1 duplicate header `inputLen`:** in `upstream/papaparse.js`, `var inputLen = input.length;` is cached before `renameDuplicateHeaders` appends `_1`, `_2`, ..., dropping trailing columns when headers collide. Both upstream and `csv.oxs` match on this behaviour (tested in `tests/gen.mjs` so both fail/pass identically; documented in `std-preview/csv/README.md`).
* **PapaParse 5.4.1 `escapeFormulae: false`:** in `upstream/papaparse.js`, checking `typeof _config.escapeFormulae === "boolean"` treats boolean `false` as enabling default formula escaping (`=`, `+`, `-`, `@`). Tested explicitly in `std-preview/csv/tests/gen.mjs` so `csv.oxs` stays bug-for-bug compatible.

