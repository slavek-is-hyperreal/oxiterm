# hex: port of hex-lite (browser build)

Unstable preview port (stage 8.S5, round R1).

| | |
|---|---|
| Original | hex-lite (browser build) 1.5.0 |
| URL | <https://github.com/kevlened/hex-lite> |
| Upstream revision (npm `gitHead` of that version) | 93e8b97e0494905ba5063f775661f1888d09ae70 |
| Licence | MIT (Len Boyette); text in `upstream/LICENSE` |
| Original sources vendored | `upstream/hex-lite.mjs` (the `dist/` browser build that is ported) and `upstream/hex-lite-fast.mjs` (the `fast/` build, not ported) |

Ported: `fromUint8Array`, `toUint8Array` of the browser build.

Differences:
* Returns `Result` with the original's message `invalid hex:<input>`.
* The original reads pairs with `parseInt(pair, 16)`, which is lenient (leading whitespace, sign, `0x`, stops at the first non-digit, NaN stored as 0). The port reproduces that with `parseInt16AsByte` (S5-R1-12).
* **Upstream bug seen while porting:** the `fast/` build of hex-lite 1.5.0 (`upstream/hex-lite-fast.mjs`) writes with `view.setUint32(s / 8, ...)` where `s / 2` is meant, so `toUint8Array("0102030405060708090a0b0c0d0e0f10")` returns `[1,5,9,13,14,15,16,0,...]`. That build is therefore not ported. No upstream issue was filed (the round had no permission to post anywhere); the owner may want to report it.

## Tests

`tests/gen.mjs` runs the original (`upstream/`) under node on generated inputs and writes `test_main.oxs` and
`tests/expected.txt`; `cargo test -p oxiscript-cli --test std_preview` runs the driver and compares. See
[`../README.md`](../README.md). Unstable preview port (8.S5), no compatibility promise.
