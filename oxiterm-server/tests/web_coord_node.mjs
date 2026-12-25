// Runs assets/web_coord_tests.js against assets/index.html's module script in plain Node with
// a stubbed DOM (no browser, no wasm bundle): `node oxiterm-server/tests/web_coord_node.mjs [gui]`.
// Exit code 1 on any failed assertion. Not part of `cargo test` (the repo has no JS CI yet).
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const assets = join(dirname(fileURLToPath(import.meta.url)), '..', 'assets');
const html = readFileSync(join(assets, 'index.html'), 'utf8');
const tests = readFileSync(join(assets, 'web_coord_tests.js'), 'utf8');
const gui = process.argv[2] === 'gui';
let code = html.split('<script type="module">')[1].split('</script>')[0];
code = code.replace("/*__OXITERM_WEB_TEST_HOOK__*/", tests).replace(/\n\s*boot\(\);\n/, '\n');
code = code.replace(/const oxi = await import\([^;]*;/, 'const oxi = { default() {}, WebTerminal: class {} };');
if (gui) code = code.replace("const guiMode = wantLocal ||", "const guiMode = true ||");

const el = () => new Proxy(function () {}, {
  get: (t, k) => (Object.hasOwn(t, k) ? t[k] : k === 'style' ? (t.style ??= {}) : k === 'getBoundingClientRect' ? () => ({ left: 0, top: 0 })
    : k === 'classList' ? { add() {}, remove() {}, toggle() {} } : k === 'textContent' || k === 'value' ? '' : (t[k] ?? (() => el()))),
  set: (t, k, v) => { t[k] = v; return true; },
  apply: () => el(),
});
const doc = { getElementById: () => el(), createElement: () => el(), body: el(), documentElement: el(),
  addEventListener() {}, removeEventListener() {}, activeElement: null, title: '' };
const win = { innerWidth: 400, innerHeight: 800, devicePixelRatio: 1, location: { search: '', pathname: '/', hash: '' }, addEventListener() {},
  scrollTo() {}, history: { replaceState() {} }, visualViewport: null };
globalThis.WebSocket = { OPEN: 1 };
globalThis.sessionStorage = { getItem() { return null; }, setItem() {}, removeItem() {} };
const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
const names = ['document', 'window', 'matchMedia', 'ResizeObserver', 'localStorage', 'fetch'];
const fn = new AsyncFunction(...names, code.replace(/\bwindow\.__OXITERM_WEB_TEST_RESULT__/g, 'window.__R'));
await fn(doc, win, () => ({ addEventListener() {} }), class { observe() {} }, { getItem() {}, setItem() {} },
  async () => ({ ok: false }));
const r = win.__R;
if (!r) { console.error('tests did not run'); process.exit(1); }
for (const x of r.results.filter((x) => !x.pass)) console.error('FAIL', x.name, '-', x.msg);
console.log(`${gui ? 'gui' : 'cell'}: ${r.passed} passed, ${r.failed} failed`);
process.exit(r.failed ? 1 : 0);
