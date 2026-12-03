# color: port of color-convert (conversions) with color-name

Unstable preview port (stage 8.S5, round R1).

| | |
|---|---|
| Original | color-convert (conversions) with color-name 3.1.3 (color-name 2.1.1) |
| URL | <https://github.com/Qix-/color-convert> |
| Upstream revision (npm `gitHead` of that version) | 5c106a633b5cd2de554d9c287ad31f9eeca7a271 (color-name: ac6cd6f0e4105534fd8da9ce6707dfecd7dd7d93) |
| Licence | MIT (Heather Arthur, Josh Junon; color-name: Dmitry Ivanov); text in `upstream/LICENSE and LICENSE-color-name` |
| Original sources vendored | `upstream/conversions.mjs` (only change: the `color-name` import path), `upstream/color-name.mjs` |

Ported (24 conversions): rgb to hsl, hsv, hwb, cmyk, xyz, lab, ansi16, ansi256, hex; hsl to rgb, hsv; hsv to rgb, hsl, ansi16; hwb, cmyk, xyz to rgb; xyz to lab; lab to xyz, lch; lch to lab; ansi16 and ansi256 to rgb; hex to rgb. `roundAll` is the rounding of the original's public wrapper.
Not ported: keyword (needs the colour-name table), oklab, oklch, hcg, apple, gray, and `route.js` (conversion chaining).

Differences:
* `Math.round` rounds halves up, `std/math` `round` rounds ties to even: `jsRound` reproduces JS (S5-R1-09).
* Functions using pow, sin or cos (`rgbToXyz`, `rgbToLab`, `xyzToRgb`, `xyzToLab`, `labToXyz`, `lchToLab`) differ from V8 in the last place; the test compares them against the original's raw values with a relative tolerance of 1e-9 and requires identical rounded results (S5-R1-10). The other 18 conversions are bit-identical (checksum of the printed text).
* `hsvToRgb` returns an empty list where the original returns undefined (hue below 0). Inputs are expected in range, as documented upstream.
* `hexToRgb` takes the text (the original takes a number or a string) and finds the first run of 6 or 3 hex digits by hand: no regex (S5-R1-13).

## Tests

`tests/gen.mjs` runs the original (`upstream/`) under node on generated inputs and writes `test_main.oxs` and
`tests/expected.txt`; `cargo test -p oxiscript-cli --test std_preview` runs the driver and compares. See
[`../README.md`](../README.md). Unstable preview port (8.S5), no compatibility promise.
