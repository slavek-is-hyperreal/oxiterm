# awfy_json: Are We Fast Yet Json

Port of the benchmark of the same name from [Are We Fast Yet](https://github.com/smarr/are-we-fast-yet) (Stefan Marr et al.) to OxiScript (`main.oxs`, our port: no upstream OxiScript port exists). The JavaScript row is the upstream JavaScript file at the pinned commit (see `upstream/PIN`), driven by `main.js` with AWFY's own verification. The upstream file is vendored verbatim. There is no Rust or C twin (AWFY has none and this suite has not added one), so the rows have no `rust-native` baseline.

Size: `n = 10` in the `server` profile, `1` for `--quick` (benchmark() runs (parse a fixed document, verified)). Sizes were chosen from wasmi fuel (deterministic) so one iteration costs roughly 0.2 to 0.3 billion fuel, not from timings; the first GitHub run should correct them.

## What the port does and where it deviates from upstream

OxiPerf awfy_json: port of the Are We Fast Yet Json (upstream json.js, pinned in upstream/PIN).
run(n) = n times benchmark() (parse the fixed 25.8 KB RAP document), each verified upstream-side (an object
with a `head` object and an `operations` array of 156 entries); the checksum is the sum of those 156s.
Deviations (see the suite README):
 * the input document is the upstream string literal, copied by tools/ (generated, not edited): it is ASCII, so
   byte offsets are character offsets;
 * the parser keeps the input as a `u8[]` (string.bytes(), once per parse) and `current` as a byte (-1 = end),
   because OxiScript has no per-character string indexing; upstream's one-character substrings become byte
   comparisons, the capture buffer is still a string built with `+` and `slice`;
 * JsonValue/JsonArray/JsonObject/JsonString/JsonNumber/JsonLiteral (a class hierarchy) are ONE class JsonValue
   with a `kind`; the three literals are shared module constants as upstream's static fields;
 * `throw` (parse errors, which never happen for the verified input) sets the parser's `failed` flag; the
   HashIndexTable collision `throw 'not implemented'` becomes a -1 index;
 * som's Vector is ported (generic).

See also `docs/stages/8.Bench/awfy-findings.md` for the language gaps behind these deviations.
