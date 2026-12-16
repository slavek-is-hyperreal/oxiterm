// REL08-04 (release BAD ACTOR 0.0.8): `loadGuiFonts` / `loadLocalFonts` from assets/index.html in
// plain Node with stubbed `fetch`, `FontFace` and `document.fonts`. Since U.Text, fonts.json also
// lists the bundled styled faces (bold, italic, ...). They are optional: a styled face that fails
// to load (blocked, 404, decode error) must not throw away the server cell metrics and the two
// base faces, and the start of the GUI must not wait for the styled downloads.
// Usage: node oxiterm-server/tests/gui_fonts_node.mjs (exit code 1 on failure).
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const html = readFileSync(join(dirname(fileURLToPath(import.meta.url)), '..', 'assets', 'index.html'), 'utf8');
const grab = (name) => {
  const start = html.indexOf(`async function ${name}()`);
  if (start < 0) throw new Error(`${name} not found`);
  let depth = 0;
  for (let i = html.indexOf('{', start); i < html.length; i++) {
    if (html[i] === '{') depth++;
    else if (html[i] === '}' && --depth === 0) return html.slice(start, i + 1);
  }
  throw new Error(`${name} unterminated`);
};
// Plain helper functions the loaders call (absent before the fix).
const helpers = () => ['fontFaceDescriptor', 'noteFaceLoaded', 'isBaseFace', 'loadOptionalFaces'].filter((n) => html.includes(`function ${n}(`)).map((n) => {
  const start = html.indexOf(`function ${n}(`);
  let depth = 0;
  for (let i = html.indexOf('{', start); i < html.length; i++) {
    if (html[i] === '{') depth++;
    else if (html[i] === '}' && --depth === 0) return html.slice(start, i + 1);
  }
  return '';
}).join('\n');
const faces = ['oxi-mono', 'oxi-sans', 'oxi-mono-bold', 'oxi-sans-bold', 'oxi-sans-italic', 'oxi-sans-bold-italic'];
const metrics = { cell_w_px: 9.6, cell_h_px: 20, font_size_px: 16, faces: faces.map((id) => ({ id, url_path: `/oxiui/fonts/${id}.ttf` })) };
let failures = 0;
const check = (cond, msg) => { if (!cond) { failures++; console.error('FAIL', msg); } };

for (const fnName of ['loadGuiFonts', 'loadLocalFonts']) {
  for (const mode of ['styled-fails', 'styled-hangs', 'styled-ok']) {
    const added = [];
    delete globalThis.oxiLoadedFaces;
    const document = { fonts: { add: (f) => added.push(f.id) } };
    class FontFace {
      constructor(id) { this.id = id; }
      load() {
        if (!/-(bold|italic)/.test(this.id)) return Promise.resolve(this);
        if (mode === 'styled-ok') return Promise.resolve(this);
        return mode === 'styled-fails' ? Promise.reject(new Error('blocked')) : new Promise(() => {});
      }
    }
    const fetch = async () => ({ ok: true, json: async () => metrics });
    const oxi = { local_fonts_json: () => JSON.stringify(metrics), local_font_bytes: () => new Uint8Array(4) };
    const console = { warn() {}, log() {}, error() {} };
    const body = `${helpers()}\n${grab(fnName)}\nreturn ${fnName}();`;
    const run = new Function('document', 'FontFace', 'fetch', 'oxi', 'console', body);
    const timeout = new Promise((r) => setTimeout(() => r('timeout'), 500));
    const m = await Promise.race([run(document, FontFace, fetch, oxi, console), timeout]);
    check(m !== 'timeout', `${fnName} ${mode}: the GUI start waits for a styled face`);
    check(m && m.cell_w_px === 9.6, `${fnName} ${mode}: a styled face discarded the server metrics (got ${JSON.stringify(m)})`);
    await new Promise((r) => setTimeout(r, 20));
    const noted = [...(globalThis.oxiLoadedFaces || [])];
    check(noted.includes('oxi-mono') && noted.includes('oxi-sans'), `${fnName} ${mode}: base faces not reported to the painter (${noted})`);
    // The painter synthesises bold/italic for every face NOT reported: a failed or pending styled face must stay out.
    check(noted.includes('oxi-sans-bold') === (mode === 'styled-ok'), `${fnName} ${mode}: styled face reported iff it loaded (${noted})`);
    check(added.includes('oxi-mono') && added.includes('oxi-sans'), `${fnName} ${mode}: base faces not registered (${added})`);
  }
}
console.log(failures ? `gui fonts: ${failures} failed` : 'gui fonts: ok');
process.exit(failures ? 1 : 0);
