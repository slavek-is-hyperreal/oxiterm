# Stage 8.S5 Shakedown, Round 2 — Report

Four real-world JavaScript libraries were ported to OxiScript in `std-preview/` and differentially tested against the unmodified Node originals across **2,655** deterministic cases with **0 mismatches**.

## Ports and differential coverage

| Port | Original (MIT) | Cases | Groups checked | Checksum match |
|---|---|---|---|---|
| [`snarkdown/`](../../../std-preview/snarkdown/) | snarkdown 2.0.0 | 305 | Markdown -> HTML + `prevLinks` (302 + 3) | Exact |
| [`dayjs/`](../../../std-preview/dayjs/) | dayjs 1.11.13 (UTC core) | 1,813 | `parse` (136), `format` (40), `add`/`subtract` (765), `startOf`/`endOf` (40), `diff`/`isBefore`/`isAfter` (832) | Exact |
| [`csv/`](../../../std-preview/csv/) | papaparse 5.4.1 (text parse/unparse) | 267 | `p0`–`p9` parse buckets (195), `unparse` (72) | Exact |
| [`jsonpatch/`](../../../std-preview/jsonpatch/) | fast-json-patch 3.1.1 (RFC 6901/6902) | 270 | `pointer` (20), `applyPatch` (92), `compare` (158) | Exact |
| **Total** | | **2,655** | **18 summary groups** | **2,655 / 2,655** |

## Metrics

All line counts exclude blank lines and `//` / `/* */` comments.

| Port | OxiScript lines | Workaround lines | Direct-port share | Upstream lines (ported subset) | Length ratio (Oxi / Orig) | First-try `oxi check` |
|---|---:|---:|---:|---:|---:|---|
| `snarkdown` | 854 | 468 | 45.2% | 1 minified line (1,925 B) | n/a (minified) | 0 errors, 0 warnings |
| `dayjs` | 827 | 249 | 69.9% | 614 | 1.35x | 0 errors, 2 `OXS-W0006` |
| `csv` | 799 | 50 | 93.7% | 761 | 1.05x | 0 errors, 0 warnings |
| `jsonpatch` | 938 | 337 | 64.1% | 543 | 1.73x | 0 errors, 0 warnings |
| **Total** | **3,418** | **1,104** | **67.7%** | **1,918** *(3 unminified)* | **1.34x** *(3 unminified)* | **0 errors, 2 warnings** |

* **Ports without workarounds (`% bez obejść`):** **0 / 4 (0%)** at the library level (all four required missing std helpers), or **67.7%** (`2,314 / 3,418` lines) of code that translates upstream logic directly without gap-filling shims (`snarkdown`: 468 regex/scanner lines; `dayjs`: 61 calendar + 9 `jsRound` + 179 regex/ISO-parse lines; `csv`: 50 `startsWithAt`/`indexOfFrom`/`utf8Prefix` lines; `jsonpatch`: 18 `arrayInsert`/`arrayRemove` + 89 JSON AST/clone/eq + 230 JSON parse/fmt lines).
* **First-try compile errors per 100 lines:** **0.00 errors / 100 lines** (`0 / 3,418`), and **0.06 warnings / 100 lines** (`2 / 3,418` — both `OXS-W0006` in `dayjs.oxs`, resolved with explicit `as i64`). Note that four runtime/semantic differences surfaced during differential testing against Node rather than `oxi check`: UTF-8 mid-codepoint `s.slice` trap in `snarkdown` (`OXS-E0425`, fixed via `startsWithAt`), `1e-4` float formatting and V8 `<100` year parsing in `dayjs`, UTF-16 `cursor` offsets and `UndetectableDelimiter` error ordering in `csv`, and `PatchOp` value aliasing across in-place mutations in `jsonpatch`.
* **Length ratio (`stosunek długości`):** **1.34x** across the three unminified upstream subsets (`2,564 / 1,918` lines). `csv` (`1.05x`) comes closest to 1:1 once `startsWithAt`/`indexOfFrom` are available; `jsonpatch` (`1.73x`) carries its own `JsonValue` AST and parser/formatter, and `snarkdown` (`854` lines vs 1.9 KB of regex magic) expands dramatically because OxiScript has no regex engine.

## What to add next (ranked by R2 impact)

1. **`std/regex` (pure-OxiScript pattern matcher with captures, `/gm`, and callback `replace`)** — blocks `S5-R2-01` / `S5-R1-13`. Eliminates ~468 lines in `snarkdown` and ~179 lines in `dayjs` (~19% of all R2 code).
2. **`std/json` (`JsonValue` AST, `parse`, `stringify`)** — blocks `S5-R2-04`. Eliminates ~319 lines in `jsonpatch` and establishes one shared AST so JSON-facing ports do not invent incompatible unions.
3. **`std/date` (proleptic Gregorian civil calendar + UTC time decomposition)** — blocks `S5-R2-02` / `S5-R1-14`. Eliminates ~61 lines of subtle calendar arithmetic in `dayjs` and makes date/time libs practical.
4. **`std/string`: `indexOfFrom`, `startsWithAt`, and UTF-16 offset helpers** — blocks `S5-R2-03` & `S5-R2-10`. Prevents accidental `OXS-E0425` mid-codepoint `slice` traps and removes boilerplate byte scanners in `snarkdown` and `csv`.
5. **`std/array`: `insertAt` and `removeAt` (or `T[].insert` / `T[].remove`)** — blocks `S5-R2-05`. Avoids manual shift loops in `jsonpatch` and general list-editing code.
6. **`std/math`: `roundHalfUp` and clear `f64.toString()` scientific-threshold notes** — blocks `S5-R2-09`. Aligns JS-ported numeric formatting and rounding without per-port shims.
