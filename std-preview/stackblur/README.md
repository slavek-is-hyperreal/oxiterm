# stackblur: port of StackBlur (RGBA image blur)

Unstable preview port (stage 8.S5, round R1, the compute-heavy port of the round).

| | |
|---|---|
| Original | stackblur-canvas 3.0.1 (StackBlur, "a fast almost Gaussian blur") |
| URL | <https://github.com/flozz/StackBlur> (npm: stackblur-canvas) |
| Upstream revision | the npm tarball of 3.0.1 (the registry publishes no `gitHead` for this version) |
| Licence | MIT (Mario Klingemann, 2010); text in `upstream/LICENSE.txt` |
| Original sources vendored | `upstream/stackblur.mjs` (the ES module build from the tarball, what the fixtures run) |

Ported: `processImageDataRGBA`, exported as `imageDataRGBA(pixels, width, height, radius)`: the two-pass
(rows, then columns) stack blur of an RGBA byte array, in place. Not ported: the canvas and `<img>` entry points
(browser only) and the RGB variant (the same algorithm without the alpha channel).

Differences:
* `pixels` is a `u8[]`. The original writes into a `Uint8ClampedArray`, so every store of a computed value is a
  clamping, round-half-to-even conversion; the port does it in `clampByte` (S5-R1-23).
* `(sum * mul) >>> shg` multiplies in doubles and reduces to 32 bits before the shift; the port takes the product in `i64`.
* The ring of `BlurStack` objects is closed on itself, so its `next` field is `BlurStack | null` and every step is
  `nx(s)` (`s.next ?? s`, the fallback is never taken; S5-R1-21).
* Out of contract in the original, not reproduced: a height of 1 reads past the end of the typed array (JS yields
  `undefined`, the sums become `NaN` and the output is all zeros) and so does a radius of 255 (the tables have 255
  entries, `mulTable[255]` is `undefined`). The port traps with an index error. The tests stay inside the contract
  (height of at least 2, radius 1 to 254).

## Tests

`tests/gen.mjs` runs the original (`upstream/`) under node on 101 generated images (sizes from 1x2 to 40x24, radii 1 to 254,
noise, transparent regions, flat, gradient, a single bright pixel) and writes `test_main.oxs` and `tests/expected.txt`.
The driver builds the same images with a small LCG, blurs them and prints, per case, the checksum before and after and the first
two pixels. `cargo test -p oxiscript-cli --test std_preview` runs the driver and compares; the case is heavy (about 6 minutes
in a debug build, seconds in release), so it runs in release or with `OXI_S5_FULL=1`. See [`../README.md`](../README.md).
Unstable preview port (8.S5), no compatibility promise.
