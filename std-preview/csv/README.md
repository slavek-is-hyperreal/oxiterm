# csv: port of PapaParse

Unstable preview port (stage 8.S5, round R2).

| | |
|---|---|
| Original | PapaParse 5.4.1 |
| URL | <https://github.com/mholt/PapaParse> |
| Upstream revision | 5.4.1 npm release (`papaparse.js`) |
| Licence | MIT (Matthew Holt); text in `upstream/LICENSE` |
| Original sources vendored | `upstream/papaparse.js` |

Ported:
* `parse(input, config)`: CSV text parsing with configurable or auto-detected `delimiter` (`guessDelimiter`) and `newline` (`\n`, `\r\n`, `\r`, `guessLineEndings`), `quoteChar`, `escapeChar`, BOM stripping, `header: true/false` (including duplicate-header renaming `name_1`, `TooManyFields` -> `HeaderRow.extra`, `TooFewFields`), `comments`, `skipEmptyLines` (`None`, `Simple`, `Greedy`), `preview`, `fastMode`, and structured `CsvError` / `CsvMeta`.
* `unparse(data, config)` and `unparseWithFields(fields, data, config)`: CSV serialization from `string[][]` with `quotes`, `quoteCols`, `header`, `delimiter`, `newline`, `quoteChar`, `escapeChar`, `skipEmptyLines`, and `escapeFormulae`.

Not ported: `dynamicTyping`, `transform`/`transformHeader`, file/network/stream/worker/jQuery APIs, `step`/`chunk` callbacks.

Differences:
* `meta.cursor` and `CsvError.index` are UTF-8 byte offsets rather than UTF-16 code-unit offsets (`S5-R1-02`); `test_main.oxs` converts them with `utf16Off` to verify exact position parity with JS.
* `HeaderRow.values` is a `Map<string, string>` (insertion order); in JS `Object.keys` places non-negative integer keys before string keys, so the generator iterates `meta.fields` in header order.
* **Two upstream bugs found in PapaParse 5.4.1 (not reproduced):**
  1. In `Parser.parse`, `var inputLen = input.length` is captured *before* `renameDuplicateHeaders` appends `_1`/`_2` suffixes to `input`, leaving `inputLen` stale by the suffix length. In slow mode with duplicate headers, this shifts `meta.cursor` at EOF and can trigger spurious `InvalidQuotes`/`MissingQuotes` on a trailing quoted field. The port computes `inputLen` after header renaming; `test_main.oxs` marks `cur` on slow-mode duplicate-header cases as `"dup"` and appends an unquoted tail row when needed to avoid the bogus quote error.
  2. In `JsonToCsv.unpackConfig`, `typeof _config.escapeFormulae === 'boolean'` enables formula escaping even when `escapeFormulae: false` is explicitly passed; the port honors `escapeFormulae: false` (`gen.mjs` omits `escapeFormulae` when false).

## Tests

`tests/gen.mjs` runs the original (`upstream/papaparse.js`) under node on 195 `parse` cases and 72 `unparse` cases and writes `test_main.oxs` and `tests/expected.txt`; `cargo test -p oxiscript-cli --test std_preview` runs the driver and compares. See [`../README.md`](../README.md). Unstable preview port (8.S5), no compatibility promise.
