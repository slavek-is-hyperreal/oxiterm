// 8.Draw browser check: the REAL runner bundle (wasm32, in Chromium) draws the same pixels as the native
// goldens (oxiscript-playground/tests/golden_draw/goldens.txt), and the playground page shows and animates
// the canvas. Usage: node sites/test/draw_playground.mjs   (needs sites/dist/oxiscript from sites/build.sh)
// Chromium: headless shell 1223 only (CHROME=<path> overrides).
import fs from 'node:fs'; import path from 'node:path'; import os from 'node:os';
import { fileURLToPath } from 'node:url';
import { serve, chromium } from './bad_actor_run_lib.mjs';
const HERE = path.dirname(fileURLToPath(import.meta.url));
const goldens = fs.readFileSync(path.join(HERE, '../../oxiscript/oxiscript-playground/tests/golden_draw/goldens.txt'), 'utf8')
  .split('\n').filter((l) => l && !l.startsWith('#')).map((l) => l.split(' '));
const shellDir = path.join(os.homedir(), '.cache/ms-playwright');
const found = fs.readdirSync(shellDir).filter((d) => d.startsWith('chromium_headless_shell-1223'))
  .map((d) => path.join(shellDir, d, fs.readdirSync(path.join(shellDir, d)).find((x) => x.startsWith('chrome-headless-shell')), 'chrome-headless-shell'));
const exe = process.env.CHROME || found[0];
const examples = Object.fromEntries(['turtle', 'ball', 'pong'].map((n) => [n, fs.readFileSync(path.join(HERE, `../oxiscript/examples/${n}.oxs`), 'utf8')]));

// FNV-1a 64 over (w le32, h le32, rgba): the same function as oxiscript_canvas::Canvas::hash.
function fnv(w, h, rgba) {
  let x = 0xcbf29ce484222325n; const P = 0x100000001b3n; const M = (1n << 64n) - 1n;
  const eat = (b) => { x ^= BigInt(b); x = (x * P) & M; };
  for (const v of [w, h]) for (let i = 0; i < 4; i++) eat((v >>> (8 * i)) & 255);
  for (const b of rgba) eat(b);
  return x.toString(16).padStart(16, '0');
}

const { srv, base } = await serve('oxiscript', Number(process.env.PORT || 18961));
const browser = await chromium.launch({ executablePath: exe, args: ['--no-sandbox'] });
const page = await (await browser.newContext()).newPage();
const errors = []; page.on('pageerror', (e) => errors.push(String(e)));
await page.goto(base + '/', { waitUntil: 'networkidle' });
const runnerUrl = await page.evaluate(() => document.getElementById('playground').dataset.runner);
await page.evaluate(async (u) => { const m = await import(u); await m.default(); window.__r = m; }, runnerUrl);
let bad = 0;
for (const [name, frames, hash] of goldens) {
  const got = await page.evaluate(([src, n]) => {
    const j = JSON.parse(window.__r.canvas_start(src, 0, 320, 200));
    let left = n; while (left > 0) { const s = JSON.parse(window.__r.canvas_step(Math.min(left, 16))); if (!s.ran) break; left -= s.ran; }
    const px = window.__r.canvas_pixels(); window.__r.canvas_stop();
    return { ok: j.ok, w: j.canvas && j.canvas.width, h: j.canvas && j.canvas.height, px: Array.from(px) };
  }, [examples[name], Number(frames)]);
  const h = fnv(got.w, got.h, got.px);
  const ok = h === hash;
  if (!ok) bad++;
  console.log(`${ok ? 'same ' : 'DIFF '} ${name}@${frames} browser ${h} native ${hash}`);
}
// the page: pick turtle, press Run, the canvas shows; pick ball, the canvas keeps changing
async function canvasHash() { return page.evaluate(() => { const c = document.getElementById('pg-canvas'); const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data; let s = 0; for (let i = 0; i < d.length; i += 97) s = (s * 31 + d[i]) >>> 0; return { w: c.width, h: c.height, hidden: c.hidden, s }; }); }
await page.waitForFunction(() => !document.getElementById('pg-run').disabled, null, { timeout: 30000 });
await page.selectOption('#pg-ex', 'turtle');
await page.click('#pg-run');
await page.waitForFunction(() => !document.getElementById('pg-canvas').hidden, null, { timeout: 30000 });
const t = await canvasHash();
console.log('page turtle canvas', JSON.stringify(t));
if (t.hidden || t.w !== 320 || t.h !== 200 || t.s === 0) { bad++; console.log('FAIL turtle canvas not shown'); }
await page.screenshot({ path: process.env.SHOT_DIR ? path.join(process.env.SHOT_DIR, 'playground-turtle.png') : os.tmpdir() + '/x.png' });
await page.selectOption('#pg-ex', 'ball');
await page.click('#pg-run');
await page.waitForFunction(() => !document.getElementById('pg-stop').hidden, null, { timeout: 30000 });
const a = await canvasHash(); await page.waitForTimeout(700); const b = await canvasHash();
console.log('page ball', JSON.stringify(a), JSON.stringify(b));
if (a.s === b.s) { bad++; console.log('FAIL ball did not animate'); }
if (process.env.SHOT_DIR) await page.screenshot({ path: path.join(process.env.SHOT_DIR, 'playground-ball.png') });
await page.click('#pg-stop');
await page.waitForFunction(() => document.getElementById('pg-stop').hidden, null, { timeout: 5000 });
const c1 = await canvasHash(); await page.waitForTimeout(400); const c2 = await canvasHash();
if (c1.s !== c2.s) { bad++; console.log('FAIL Stop did not stop the animation'); }
if (errors.length) { bad++; console.log('page errors', errors); }
console.log(bad ? `FAILED ${bad}` : 'OK');
await browser.close(); srv.close();
process.exit(bad ? 1 : 0);
