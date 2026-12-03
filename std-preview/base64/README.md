# base64: port of base64-js

Unstable preview port (stage 8.S5, round R1).

| | |
|---|---|
| Original | base64-js 1.5.1 |
| URL | <https://github.com/beatgammit/base64-js> |
| Upstream revision (npm `gitHead` of that version) | 88957c9943c7e2a0f03cdf73e71d579e433627d3 |
| Licence | MIT (Jameson Little); text in `upstream/LICENSE` |
| Original sources vendored | `upstream/index.cjs` |

Ported: `byteLength`, `toByteArray`, `fromByteArray`.

Differences:
* The original throws; the port returns `Result` with the same message (`Invalid string. Length must be a multiple of 4`). `new Uint8Array(-1)` (input `====`) is a RangeError in JS and `Err("range")` here.
* A character outside the alphabet decodes as 0, exactly like `undefined << n` in the original; `-` and `_` are accepted as 62 and 63. Lookup is by UTF-16 unit (local `utf16` helper, S5-R1-02).
* The output array is pre-sized with zeros like `new Uint8Array(n)` (found by the differential test: `AAAA====` has length 2 in the original).

## Tests

`tests/gen.mjs` runs the original (`upstream/`) under node on generated inputs and writes `test_main.oxs` and
`tests/expected.txt`; `cargo test -p oxiscript-cli --test std_preview` runs the driver and compares. See
[`../README.md`](../README.md). Unstable preview port (8.S5), no compatibility promise.
