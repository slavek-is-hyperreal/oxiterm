# snarkdown: port of snarkdown

Unstable preview port (stage 8.S5, round R2).

| | |
|---|---|
| Original | snarkdown 2.0.0 |
| URL | <https://github.com/developit/snarkdown> |
| Upstream revision | 2.0.0 npm release (`snarkdown.es.js`) |
| Licence | MIT (Jason Miller; declared in upstream `package.json`, see `upstream/LICENSE-NOTE`) |
| Original sources vendored | `upstream/snarkdown.es.js` |

Ported: `parse(md, prevLinks?)` — headings (`#`..`######` and setext `===`/`---`), paragraphs/linebreaks, bold/italic/strikethrough, inline code, fenced and indented/poetry code blocks, links, reference links (`[ref]: url` and `prevLinks`), images, ordered/unordered lists, blockquotes, horizontal rules, backslash escapes, and HTML attribute encoding.

Differences:
* OxiScript has no pure regular expression engine with capture groups (`S5-R1-13`), so the 11-branch `/gm` tokenizer regex, reference-link pre-pass, and `outdent` / list-item rewrites are implemented by hand over UTF-8 byte indices with code-point stepping (`utf8SeqLen`).
* `prevLinks` is passed as `Map<string, string> | null` (optional, default `null`).
* Case-folding for reference link keys uses `std/string` `toLowerAscii` (ASCII letters only).

## Tests

`tests/gen.mjs` runs the original (`upstream/snarkdown.es.js`) under node on 305 generated and edge-case Markdown inputs (including 3 `prevLinks` cases) and writes `test_main.oxs` and `tests/expected.txt`; `cargo test -p oxiscript-cli --test std_preview` runs the driver and compares. See [`../README.md`](../README.md). Unstable preview port (8.S5), no compatibility promise.
