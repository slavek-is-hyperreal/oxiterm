# duration: port of iso8601-duration

Unstable preview port (stage 8.S5, round R1).

| | |
|---|---|
| Original | iso8601-duration 2.2.0 |
| URL | <https://github.com/tolu/ISO8601-duration> |
| Upstream revision (npm `gitHead` of that version) | 78354359466aba871e1e1e04cb1f184074f8fc21 |
| Licence | MIT (Tobias Lundin); text in `upstream/LICENSE` |
| Original sources vendored | `upstream/index.cjs` (npm build, what the fixtures run) and `upstream/index.ts` (TypeScript source, used for the length ratio) |

Ported: `parse`, `end`, `toSeconds`, plus `toISOString` (a date helper: OxiScript has no Date).

Differences:
* A date is epoch milliseconds (`i64`); `end` and `toSeconds` work in UTC (the original uses the machine's local zone; the fixtures are generated with `TZ=UTC`). Calendar arithmetic (days from civil date and back, month overflow, TimeClip range) is written out (S5-R1-14).
* The pattern is an unanchored regular expression in the original; the port scans by hand and finds a duration anywhere in the text (S5-R1-13).
* Errors are `Err` with the original's `RangeError` text. An out-of-range result is `Err("Invalid Date")` (the original gives an Invalid Date and `NaN` seconds); the test prints both as `invalid`.
* A value above about 1e20 would print differently in JS and OxiScript (S5-R1-08); the fixtures avoid it.

## Tests

`tests/gen.mjs` runs the original (`upstream/`) under node on generated inputs and writes `test_main.oxs` and
`tests/expected.txt`; `cargo test -p oxiscript-cli --test std_preview` runs the driver and compares. See
[`../README.md`](../README.md). Unstable preview port (8.S5), no compatibility promise.
