// BAD ACTOR 7.4: the pure helpers of assets/index.html under hostile input, in plain Node
// (`node oxiterm-server/tests/bad_actor_74_node.mjs`). Not part of `cargo test` (no JS CI).
// Lines starting `FINDING` assert desired behaviour that fails today (exit code stays 0 for
// them unless STRICT=1); `PROBE` lines must pass (exit 1 otherwise).
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const html = readFileSync(join(dirname(fileURLToPath(import.meta.url)), '..', 'assets', 'index.html'), 'utf8');
// Pull a top-level `function name(...) {...}` (or `const NAME = ...;`) out of the module script.
function extract(name) {
  const i = html.indexOf(`function ${name}(`);
  if (i < 0) throw new Error('missing ' + name);
  let depth = 0, j = html.indexOf('{', i);
  for (; j < html.length; j++) {
    if (html[j] === '{') depth++;
    else if (html[j] === '}' && --depth === 0) break;
  }
  return html.slice(i, j + 1);
}
const src = ["const IME_SENTINEL = '\\u200b';", ...['imeTextToCodepoints', 'imeDiff', 'normalizePagePath', 'textFieldAt', 'touchScrollNotches', 'isImeComposingKey'].map(extract)].join('\n');
const h = new Function(`${src}; return { imeTextToCodepoints, imeDiff, normalizePagePath, textFieldAt, touchScrollNotches, isImeComposingKey };`)();

let probeFails = 0, findings = 0;
const probe = (c, m) => { console.log((c ? 'PASS  PROBE   ' : 'FAIL  PROBE   ') + m); if (!c) probeFails++; };
const finding = (c, m) => { console.log((c ? 'PASS  FINDING ' : 'FAIL  FINDING ') + m); if (!c) findings++; };

// --- IME text -> code points -------------------------------------------------------------
probe(JSON.stringify(h.imeTextToCodepoints('a\u0000\u0007\u001b\t\u007fb')) === JSON.stringify([97, 98]),
      'C0 controls, ESC, TAB and DEL from the IME are never sent as keys');
probe(JSON.stringify(h.imeTextToCodepoints('\r\n')) === JSON.stringify([13, 13]), 'CRLF = two Enters (each line break is an Enter)');
probe(JSON.stringify(h.imeTextToCodepoints('\u{1F600}\u{10FFFF}')) === JSON.stringify([0x1F600, 0x10FFFF]), 'astral code points whole');
probe(JSON.stringify(h.imeTextToCodepoints('\ud800x')) === JSON.stringify([0xd800, 120]), 'a lone surrogate passes as 0xD800 (the server decoder refuses it: dropped, no crash)');
probe(h.imeTextToCodepoints(null).length === 0 && h.imeTextToCodepoints(undefined).length === 0 && h.imeTextToCodepoints(12).length === 2, 'non-string input is coerced, never throws');
{
  const big = 'x'.repeat(1_000_000);
  const t = Date.now();
  const n = h.imeTextToCodepoints(big).length;
  probe(n === 1_000_000 && Date.now() - t < 2000, `1 MB paste maps in ${Date.now() - t} ms (but becomes ${n} WS messages: see F-05)`);
}
// F-10: private-use code points pass the filter, and the server reads U+F700..F703 as focus
// navigation and U+F729/F72B/F72D/F72E as Home/End/PageDown/PageUp: pasted text containing them
// moves the focus / scrolls instead of typing.
finding(!h.imeTextToCodepoints('').some((c) => c >= 0xE000 && c <= 0xF8FF),
  'F-10: IME text with private-use key codes (U+F701 ArrowDown, U+F72E PageUp) is not sent as navigation keys: ' + JSON.stringify(h.imeTextToCodepoints('')));

// --- sentinel diff -----------------------------------------------------------------------
probe(JSON.stringify(h.imeDiff('​abc')) === JSON.stringify({ backspaces: 0, text: 'abc' }), 'text after the sentinel is sent');
probe(JSON.stringify(h.imeDiff('')) === JSON.stringify({ backspaces: 1, text: '' }), 'a removed sentinel is one Backspace');
probe(h.imeDiff('a​​b').backspaces === 1 && h.imeDiff('a​​b').text === 'ab', 'sentinels in the middle (IME reorder) are stripped, one Backspace at most');
// An IME that REPLACES the whole value (select-all + type, autocorrect over the sentinel) costs
// the server one real character: one Backspace plus the new text. Owner note, needs a device.
console.log('INFO  imeDiff("Hello") =', JSON.stringify(h.imeDiff('Hello')), '(replacing the sentinel deletes one server-side character)');

// --- page path ---------------------------------------------------------------------------
for (const [raw, want] of [['a/../b.thtml', 'b.thtml'], ['../x', null], ['/etc/passwd', null], ['a\\b', null], ['', null], ['a/..', null], ['./a//b', 'a/b']]) {
  probe(h.normalizePagePath(raw) === want, `normalizePagePath(${JSON.stringify(raw)}) = ${JSON.stringify(h.normalizePagePath(raw))}`);
}
probe(h.normalizePagePath(null) === null && h.normalizePagePath({}) === null, 'non-string page is null');
// The server's normalizer refuses NUL; the client keeps it (the server then refuses the 0x31): cosmetic.
console.log('INFO  normalizePagePath("a\\u0000b") =', JSON.stringify(h.normalizePagePath('a\u0000b')), '(server: refused)');

// --- text field hit test / touch scroll ----------------------------------------------------
probe(h.textFieldAt([{ x: 0, y: 0, w: 0, h: 0 }], 0, 0) === null, 'a zero-size field is never hit');
probe(h.textFieldAt([{ x: 65535, y: 65535, w: 65535, h: 65535 }], 1, 1) === null, 'a huge off-grid field does not cover the screen');
probe(h.textFieldAt([], NaN, NaN) === null && h.textFieldAt([{ x: 0, y: 0, w: 5, h: 5 }], NaN, 1) === null, 'NaN tap hits nothing');
{
  const r = h.touchScrollNotches(1e12, 30, 6);
  probe(r.notches === 6, 'a flick is capped at 6 notches per touchmove');
  const z = h.touchScrollNotches(100, 0, 6);
  probe(z.notches === 0 && z.acc === 0, 'a zero cell height sends nothing');
  const n = h.touchScrollNotches(NaN, 30, 6);
  probe(!n.notches, 'NaN travel sends nothing');
}
probe(h.isImeComposingKey({ keyCode: 229 }) && h.isImeComposingKey({ isComposing: true }) && !h.isImeComposingKey(null), 'composition keys detected, null safe');

console.log(`${probeFails} probe failure(s), ${findings} finding(s) reproduced`);
process.exit(probeFails || (process.env.STRICT && findings) ? 1 : 0);
