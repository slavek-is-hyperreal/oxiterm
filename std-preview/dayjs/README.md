# dayjs: port of dayjs (UTC core)

Unstable preview port (stage 8.S5, round R2).

| | |
|---|---|
| Original | dayjs 1.11.13 (core + `utc` plugin) |
| URL | <https://github.com/iamkun/dayjs> |
| Upstream revision | 1.11.13 npm release (`upstream/esm/`) |
| Licence | MIT (iamkun); text in `upstream/LICENSE` |
| Original sources vendored | `upstream/esm/` |

Ported: UTC-only `Dayjs` class and `utc(str)`, `utcMs(ms)`, `utcUnix(sec)` constructors; ISO 8601 parsing (including dayjs `REGEX_PARSE` for strings without trailing `Z` and ISO 8601 with `Z` or `±HH:mm`/`±HHmm` offsets); `format()` with `YYYY`, `YY`, `MM`, `M`, `DD`, `D`, `d`, `HH`, `H`, `hh`, `h`, `a`, `A`, `mm`, `m`, `ss`, `s`, `SSS`, `Z`, `ZZ`, and `[escaped]` literals (default `"YYYY-MM-DDTHH:mm:ss[Z]"`); `add` / `subtract` (`year`, `month`, `week`, `day`, `hour`, `minute`, `second`, `millisecond`); `diff` (integer truncated via `absFloor` and float); `startOf` / `endOf` (`year`, `month`, `week`, `day`, `hour`, `minute`, `second`); `isBefore` / `isAfter` / `isSame`; `day()` (weekday 0=Sunday..6=Saturday), `year()`, `month()`, `date()`, `hour()`, `minute()`, `second()`, `millisecond()`, `daysInMonth()`, `unix()`, `valueOf()`, `isValid()`, `toISOString()`.

Not ported: locales (English/UTC only) and local/non-UTC timezones (`S5-R1-14`).

Differences:
* Calendar arithmetic (proleptic Gregorian `daysFromCivil`/`civilFromDays`, `MakeDay`, `TimeClip` ±8.64e15 ms) is implemented in OxiScript (`S5-R1-14`) without JS `Date`.
* `new Date(...)` fallback for non-ISO legacy strings (such as `"0050-01-01Z"` without `T`) is not ported; only dayjs `REGEX_PARSE` and standard ISO 8601 strings are accepted (`invalidDayjs()` otherwise).
* `add(n, "day")` uses `jsRound` (round half up, `S5-R1-09`) rather than `std/math` `round` (ties to even).
* `diff` returns `f64` (`NAN` when invalid); `day()`/`year()`/... return `i32` (`0` when invalid). `test_main.oxs` prints float `diff` values scaled to integer micro-units (`trunc(v * 1e6)`) so JS/OxiScript number formatting differences (`S5-R1-08`) do not obscure exact numerical agreement.

## Tests

`tests/gen.mjs` loads `upstream/esm/` under node (via a tiny `node:module` extensionless-import resolve hook) and generates 1813 cases across 5 groups (`parse`, `format`, `add`, `startEnd`, `diffCmp`), writing `test_main.oxs` and `tests/expected.txt`; `cargo test -p oxiscript-cli --test std_preview` runs the driver and compares. See [`../README.md`](../README.md). Unstable preview port (8.S5), no compatibility promise.
