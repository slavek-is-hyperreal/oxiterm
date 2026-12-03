# levenshtein: port of fastest-levenshtein

Unstable preview port (stage 8.S5, round R1).

| | |
|---|---|
| Original | fastest-levenshtein 1.0.16 |
| URL | <https://github.com/ka-weihe/fastest-levenshtein> |
| Upstream revision (npm `gitHead` of that version) | 03d621ba324d0f665b3b7f557429ca622560d9a3 |
| Licence | MIT (Kasper Unn Weihe); text in `upstream/LICENSE.md` |
| Original sources vendored | `upstream/mod.mjs` (npm build, what the fixtures run) and `upstream/mod.ts` (TypeScript source from the default branch fetched 2026-12-03, used for the length ratio) |

Ported: `distance` and `closest` (as `closestIndex`, returning the index; -1 for an empty list where the original returns undefined), with both Myers variants (up to 32 and above 32 UTF-16 units).

Differences:
* Strings are compared as UTF-16 code units like the original (`charCodeAt`): the port converts with a local `utf16` helper (S5-R1-02). A code point above U+FFFF counts as two units, as in JS.
* `<< k` masks `k` to 5 bits in JS; OxiScript traps for a count of 32 or more, so the port writes `& 31` where the original relies on masking (S5-R1-03).
* The match table is a module-level `u32[]` filled with `fill` and zeroed again after each call, like the original.

## Tests

`tests/gen.mjs` runs the original (`upstream/`) under node on generated inputs and writes `test_main.oxs` and
`tests/expected.txt`; `cargo test -p oxiscript-cli --test std_preview` runs the driver and compares. See
[`../README.md`](../README.md). Unstable preview port (8.S5), no compatibility promise.
