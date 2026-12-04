# 8.S5 round R2: BAD ACTOR report on `std/date` v0

Reviewed: branch `gate/std-date` at 9aafbf5 (`oxiscript/std/date.oxs`, written by Gemini through the supervisor), 2026-12-04.
Tests: `oxiscript/oxiscript-lower/tests/std_date.rs`. The tests named `ba_*` are new. Each one compiles a harness of
`@host` exports and runs it under the **default** `Limits`, so any trap or fuel overrun fails the test. The results are
compared with an independent Rust reference. The seeds come from `testsupport/fuzz_seed.rs`, so the nightly
`OXI_FUZZ_SEED` explores new inputs.

**Verdict: merge after the fixes on this branch.** The calendar core, the arithmetic and the `Duration` parser held every
attack. The ISO 8601 date-time parser could not read some of its own output (BA-1), and it rejected some valid instants
near the `i64` edges (BA-2). Both are fixed. The format limits of `Duration` are now documented and pinned (BA-3 to BA-5).

## Findings

| Id | Severity | Input | Finding | Fix | Test |
|---|---|---|---|---|---|
| BA-1 | medium | `fromEpochMs(I64_MIN).toISOString()` = `-292275055-05-16T16:47:04.192Z`; any `Date` with \|year\| > 999 999, e.g. `+1000000-01-01` | `formatYear` writes 7 to 9 year digits for years outside ±999 999, but `parseIsoDatePrefix` accepted exactly 6. So `parseDateTime(dt.toISOString())` failed for every `DateTime` more than about 1 million years from year 0 (both `i64` ends), and `parseDate` failed the same way for the `Date` range ±999 999 999. The commit's property test allowed this failure (`rc == 3` was accepted outside ±999 999), although `std.md` says every `i64` value is a valid `DateTime` | The expanded year takes a sign and 6 to 9 digits. Nine digits covers `MAX_YEAR` and keeps `parseDigitsExact` inside `i32`, where 10 digits would trap. A zero year with `-` at any width is still rejected. Explicit bounds checks replace `n < 13`. The `rc == 3` escape in the old test is removed | `ba_format_round_trip_and_calendar_whole_range`, `ba_datetime_parse_differential_and_mutation_fuzz`, `property_roundtrip_and_differential_against_rust_reference` |
| BA-2 | low | `+292278994-08-17T08:12:55.807+01:00` (exactly `I64_MAX` in UTC); `-292275055-05-16T15:47:04.192-01:00` (exactly `I64_MIN`) | `parseDateTime` first built the *local* instant with `atTime` and then subtracted the offset, so a valid UTC instant whose local wall time is outside `i64` returned `Err`. This could only be reached once BA-1 was fixed. A run with only this fix reverted fails on the first input | The offset is applied to the time of day (`floorDiv` and `floorMod` by one day), and the result goes through `combineDaysAndTod` with checked arithmetic. The local instant is never built | `ba_datetime_parse_differential_and_mutation_fuzz` (fixed inputs, ±1 ms around both edges) |
| BA-3 | low | `duration(1, 0, 0, -1)` | `formatDuration` writes `P1Y-1D`, and `parseDuration` rejects it. ISO 8601 has no per-component sign, so this cannot be fixed | documented in `std.md` | `ba_duration_format_limits_are_pinned` |
| BA-4 | low | `duration(I64_MIN)`; `seconds = I64_MAX, milliseconds = 1` | The output `-P9223372036854775808Y` does not parse back because the magnitude overflows. When `seconds * 1000 + milliseconds` overflows, the fallback writes the non-ISO `PT9223372036854775807S1ms` | documented in `std.md` | `ba_duration_format_limits_are_pinned` |
| BA-5 | low | `duration(0, 0, 0, 0, 0, 0, 1, 1500)` | Seconds and milliseconds are folded together: `PT2.5S` parses back as `(2, 500)`. That is the same span, but `equals` (which compares fields) is `false` | documented in `std.md`. Anything `parseDuration` returns round-trips exactly, which is checked by fuzz | `ba_duration_format_limits_are_pinned`, `ba_duration_parse_add_and_round_trip_fuzz` |
| BA-6 | info (process) | — | The commit message says "tested against a Rust reference", but `ref_days_from_civil` and `ref_civil_from_days` in the test are a transcription of the same Hinnant algorithm, so a shared mistake would pass. The new reference counts signed leap years and days before each year, uses a month table, inverts by adjusting a year estimate, finds the weekday from the 2024-01-01 anchor, and uses `i128` for every instant | new reference (`ba_*` helpers) | all `ba_*` tests |

## Attacks that held

* **Traps at the `i64` and `i32` extremes.** None found. The arithmetic fuzz ran 1 500 rounds. Each round covers `addDays`,
  `addMonths` and `addYears` on `Date` (with `n` both wild and moderate, and dates up to ±999 999 999 years), and
  `addMilliseconds/Seconds/Minutes/Hours/Days/Months/Years` and `diffMs` on `DateTime`. The inputs include `I64_MIN`,
  `I64_MAX` and values within 10^11 of either. The result or `Err` matches the reference every time. `civilFromDays` returns
  `Err` exactly outside the `Date` range, checked up to ±4.5·10^11 days.
* **Parser inputs.** 6 000 strings: 1 500 generated date-times, the date part of each, and one mutation of each of those.
  A mutation deletes, truncates, replaces or inserts `0 9 - + : T t Z z . , P Y M W D H S`, space, the non-ASCII digits `٣` and `１`, and `é`. 31 fixed cases
  cover: empty input, truncated forms, trailing characters and NUL, `+2024-…`, `-0000-…`, `-000000`, `+000000`, 7 and 10
  digit years, `-2147483648`, `24:00:00`, `23:59:60`, `±24:00`, `-23:59`, a 13-digit fraction, and lowercase `t`/`z`.
  `byteAt` (which traps when out of range) is never reached out of range. `parseDate` and `parseDateTime` agree with the
  reference grammar for every input.
* **Weekday and day of year.** These are checked on 2 010 day counts over the whole `Date` range, negative years included,
  and on 2 006 epoch-millisecond values (`DateTime.dayOfWeek` and `dayOfYear`). `daysFromCivil` is the inverse on all of
  them.
* **Duration.** 2 427 inputs: generated `P…T…` strings with fractions on any unit (`.` and `,`), magnitudes up to
  `9223372036854775808`, all three signs, and their mutations. 27 fixed cases include `P`, `PT`, `-P`, `P1YT`, `P1Y2W`,
  `PT1.5H30M`, `PT.5S`, `P1.5D`, lowercase units, out-of-order and repeated units, and 30 leading zeros. The fields match
  the reference. `addDuration` matches the reference (month clamp, then days, then time, all checked) from wild start
  instants.
* **HashEq.** Every round trip also compares `hash()` of the parsed value with the original's (`Date`, `DateTime` and
  `Duration`). The `law`s in `date.oxs` say the same.
* **Private fields.** `const d: Date = { y: 2024, m: 2, d: 30 };` in user code is `OXS-E0119`, so an invalid `Date` cannot be
  constructed from outside the module.
* **Fuel of a single call** (default limit 10 M):

  | Input | Fuel |
  |---|---|
  | date-time with offset | 15 k |
  | format and parse of `I64_MIN` | 30 k |
  | 100-digit fraction | 32 k |
  | 4 000-digit fraction | 290 k |
  | duration fraction, 100 digits | 19 k |
  | duration fraction, 4 000 digits | 357 k |
  | 100 leading zeros | 29 k |
  | 4 000 leading zeros | 952 k |

  Cost grows linearly with input length; no loop is quadratic. A host string argument is capped at 4 096 bytes
  (`HOST_PAYLOAD_MAX`), so 4 000 digits is the largest input the test can pass in.

## Design choices recorded, not changed

`24:00:00`, leap seconds `:60`, offsets `±24:00` and up, and a 4-digit year with a sign are rejected. `-00:00` is accepted
as UTC. `P1Y2W`, which mixes weeks with other units, is accepted (ISO 8601-2). Lowercase `t`/`z` are accepted (RFC 3339).
A date-time fraction takes only `.`, and digits after milliseconds are truncated, not rounded. `+HHMM` and `+HH:MM` are
both accepted. `addDuration` adds months first, then days, then time.
