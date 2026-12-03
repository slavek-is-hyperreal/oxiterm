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

## Exact behaviour (for a GPU kernel that must match bit for bit)

Layout: row-major, 4 bytes per pixel `R G B A`, no row padding, `pixels.length === width * height * 4`.
API: `imageDataRGBA(pixels, width, height, radius)` blurs in place; `blur(pixels, width, height, radius): u8[]` returns a
blurred copy. `radius` is an integer from 1 to 254; `width >= 1`, `height >= 2`.
* **Edges: clamp (replicate).** A tap outside the image reads the nearest edge pixel (`min(index, size - 1)`; the initial
  window is filled with the edge pixel, weighted `radius + 1`).
* **Passes:** horizontal over every row first, written back into the same array, then vertical over every column of that result
  (so the vertical pass reads the 8-bit, already rounded output of the horizontal pass).
* **Kernel:** triangular weights (the "stack": weights `1, 2, ..., radius + 1, ..., 2, 1`, sum `(radius + 1)^2`), applied
  approximately: `value = ((sum * MUL[radius]) mod 2^32) >> SHG[radius]` with the two tables of the original, not a division
  by `(radius + 1)^2`. The tables are in `stackblur.oxs` (`MUL_TABLE`, `SHG_TABLE`, 255 entries each).
* **Alpha:** the alpha channel is blurred the same way, then the colour channels are un-premultiplied by it:
  `a' = (sumA * MUL) >>> SHG`; if `a' != 0`: `c' = ((sumC * MUL) >>> SHG) * (255 / a')` (double arithmetic), else `c' = 0`.
  Colour channels are therefore treated as **straight (not premultiplied) values weighted by the sums, then scaled by 255 / alpha**,
  exactly as in the original.
* **Rounding:** every store into a byte is the Uint8ClampedArray conversion: NaN gives 0, clamp to 0..255, round half to even
  (`clampByte`). `a'` is stored clamped (a value of 256 becomes 255) but the un-premultiply factor uses the unclamped `a'`.
* **Not defined by the original:** height 1 and radius 255 (reads past the array, JS gives zeros). Not in the fixtures.
* **Radius below 1:** the image is left unchanged, as the original's public entry points (`canvasRGBA`, `image`) do; its
  `imageDataRGBA` itself throws a `TypeError` for 0. A width of 0 traps in the port (the original returns without a change).

## Shared fixtures

`tests/fixtures/` holds nine raw RGBA8 inputs and the original's outputs (`<name>_<w>x<h>_r<radius>.in.rgba` and `.out.rgba`,
listed with their parameters and an output checksum in `INDEX.txt`): 64x48 and 256x192 images (noise, alpha holes, gradient),
sizes that are not multiples of 4 (13x9, 5x7, 7x5), a one-pixel-wide image (1x6) and a radius larger than the image (7x5, r9).
They are the same images the OxiScript driver generates (seeded LCG, ids 1000+) and are reusable by other implementations, for
example the GPU kernel of stage 8.3c. Regenerate with `node std-preview/stackblur/tests/gen.mjs`.

## Tests

`tests/gen.mjs` runs the original (`upstream/`) under node on 110 generated images (sizes from 1x2 to 40x24, radii 1 to 254,
noise, transparent regions, flat, gradient, a single bright pixel) and writes `test_main.oxs` and `tests/expected.txt`.
The driver builds the same images with a small LCG, blurs them and prints, per case, the checksum before and after and the first
two pixels. `cargo test -p oxiscript-cli --test std_preview` runs the driver and compares; the case is heavy (about 6 minutes
in a debug build, seconds in release), so it runs in release or with `OXI_S5_FULL=1`. See [`../README.md`](../README.md).
Unstable preview port (8.S5), no compatibility promise.
