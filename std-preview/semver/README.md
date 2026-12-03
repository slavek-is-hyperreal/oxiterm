# semver: port of semver (core)

Unstable preview port (stage 8.S5, round R1).

| | |
|---|---|
| Original | semver (core) 7.8.6 |
| URL | <https://github.com/npm/node-semver> |
| Upstream revision (npm `gitHead` of that version) | b37b033b585ad5e575afeccadb426ea41bc6cea4 |
| Licence | ISC (Isaac Z. Schlueter and Contributors); text in `upstream/LICENSE` |
| Original sources vendored | the files used, under `upstream/` (CommonJS, unchanged) |

Ported: strict parsing (`parse` returns a `SemVer` class like upstream), `valid`, `compare`, `rcompare`, `compareBuild`, `compareIdentifiers`, `rcompareIdentifiers`, `gt lt gte lte eq neq`, `major minor patch`, `inc` (all release types, identifier and identifierBase), `diff`, `sort`, `rsort`.
Not ported: loose mode, `includePrerelease`, ranges (`Range`, `satisfies`, `maxSatisfying`, ...), `coerce`, `clean`, the CLI.

Differences:
* Every `throw` is an `Err` with the original's message; `inc` returns null as the wrapper does.
* The `FULL` regular expression is matched by hand (`matchFull`, S5-R1-13); `String.prototype.trim` and `isNaN(string)` are reproduced (S5-R1-02, S5-R1-11).
* Numeric prerelease identifiers are `i64` below 2^53-1; a longer digit run stays a string and compares through `parseFloat`, like `+id`.
* The `identifierBase` argument is two parameters: `noBase` (`=== false`) and `base` (`Number(x) ? 1 : 0`).

## Tests

`tests/gen.mjs` runs the original (`upstream/`) under node on generated inputs and writes `test_main.oxs` and
`tests/expected.txt`; `cargo test -p oxiscript-cli --test std_preview` runs the driver and compares. See
[`../README.md`](../README.md). Unstable preview port (8.S5), no compatibility promise.
