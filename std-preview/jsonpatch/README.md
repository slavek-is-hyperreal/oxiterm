# jsonpatch: port of fast-json-patch

Unstable preview port (stage 8.S5, round R2).

| | |
|---|---|
| Original | fast-json-patch 3.1.1 |
| URL | <https://github.com/Starcounter-Jack/JSON-Patch> |
| Upstream revision | 3.1.1 npm release (`upstream/*.mjs`) |
| Licence | MIT (Joachim Wester); text in `upstream/LICENSE.txt` |
| Original sources vendored | `upstream/core.mjs`, `upstream/duplex.mjs`, `upstream/helpers.mjs` |

Ported:
* `JsonValue` discriminated union (`null`, `bool`, `number`, `string`, `array` (`JsonValue[]`), `object` (`Map<string, JsonValue>`)) with constructors (`jNull`, `jBool`, `jNum`, `jStr`, `jArr`, `jObj`), `deepClone`, `areEquals`, `parseJson`, and `toJsonString`. (No JSON AST existed in `std/` or `std-preview/`; `rust:json` only operates on raw strings.)
* RFC 6901 JSON Pointer: `getValueByPointer`, `tryGetValueByPointer`, `escapePathComponent`, `unescapePathComponent`.
* RFC 6902 JSON Patch (`PatchOp`): `applyOperation`, `applyPatch`, `applyReducer`, `validate` supporting all 6 operations (`add`, `remove`, `replace`, `move`, `copy`, `test`), `validateOperation`, and `mutateDocument` (`true`/`false`), returning `Result<..., PatchError>`.
* Diff generation: `compare(tree1, tree2, invertible)` producing `PatchOp[]` (with optional `test` guards when `invertible` is `true`).

Not ported: `observe` / `unobserve` / `generate` (DOM/WeakMap live object observers).

Differences:
* JSON documents are typed `JsonValue` unions instead of JS dynamic objects; `PatchOp` is a 6-variant discriminated union instead of plain JS objects.
* Failures return `Err(PatchError)` (`OPERATION_PATH_INVALID`, `OPERATION_PATH_UNRESOLVABLE`, `OPERATION_PATH_CANNOT_ADD`, `OPERATION_FROM_UNRESOLVABLE`, `OPERATION_PATH_ILLEGAL_ARRAY_INDEX`, `OPERATION_VALUE_OUT_OF_BOUNDS`, `TEST_OPERATION_FAILED`) instead of throwing `JsonPatchError`. `tryGetValueByPointer` returns `JsonValue | null` (matching JS `getValueByPointer` returning `undefined` on missing keys).
* `JsonValue` objects store entries in `std/collections` `Map<string, JsonValue>` (insertion order), whereas JS `Object.keys` orders non-negative integer keys before string keys; the test generator uses non-integer object keys so key order matches.
* `parseJson` handles standard JSON escapes including `\uXXXX` via `std/string` `fromCodePoint` (UTF-16 surrogate pairs in `\uD800\uDC00` form are not combined).

## Tests

`tests/gen.mjs` runs the original (`upstream/core.mjs` and `upstream/duplex.mjs`) under node on 20 JSON Pointer lookups, 92 `applyPatch`+`validate` cases, and 158 `compare`+round-trip `applyPatch` cases (270 total) and writes `test_main.oxs` and `tests/expected.txt`; `cargo test -p oxiscript-cli --test std_preview` runs the driver and compares. See [`../README.md`](../README.md). Unstable preview port (8.S5), no compatibility promise.
