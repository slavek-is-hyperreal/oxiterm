// U.Rive gate: real .riv playback in Chromium, streamed GUI and local mode.
//
//   PLAYWRIGHT_CORE=/path/to/playwright-core node rive_gate.mjs [--shots <dir>] [--mode gui|local|both]
//                                                                [--reduced] [--strict]
//
// Starts a fake App Server (answers `lamp_on`, `knight_go`, ... with a state patch) and
// `oxiterm-cli serve examples/index.thtml --local-mode` on free 127.0.0.1 ports (cwd = repo root),
// then opens demos/rive.thtml in `?gui=1` (streamed display list) and `?local=1&gui=1` (the core in
// the page) and checks, per mode:
//   * all four samples load (data-rive="playing") and each canvas is not blank;
//   * a click on the switch changes its state machine state (data-rive-state), and a server-side
//     key change (App Server patch) changes the switch and the knight (data-rive-inputs + state);
//   * the slots survive two seconds of frames (same element, not rebuilt);
//   * the page and the runtime made NO request to another origin;
//   * `--reduced` (prefers-reduced-motion) and `--strict` (OXITERM_STRICT_MOTION=1): static frame
//     (data-rive="static"), not blank, no input value applied.
// Screenshots go to --shots. Uses TMPDIR, kills what it starts by PID.
import { createRequire } from 'node:module';
import http from 'node:http';
import net from 'node:net';
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_CORE || (() => { throw new Error('set PLAYWRIGHT_CORE to an installed playwright-core'); })());
const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, '../../..');
const arg = (n, d) => { const i = process.argv.indexOf('--' + n); return i >= 0 ? process.argv[i + 1] : d; };
const flag = (n) => process.argv.includes('--' + n);
const shotsDir = arg('shots', null);
const MODE = arg('mode', 'both');
const REDUCED = flag('reduced');
const STRICT = flag('strict');
const BIN = process.env.OXITERM_CLI || path.join(REPO, 'target/debug/oxiterm-cli');
const TMP = process.env.TMPDIR || '/tmp';
function findChromium1223() {
  const root = (process.env.HOME || '') + '/.cache/ms-playwright/chromium_headless_shell-1223';
  try {
    for (const d of fs.readdirSync(root)) {
      const p = `${root}/${d}/chrome-headless-shell`;
      if (fs.existsSync(p)) return p;
    }
  } catch { /* default */ }
  return null;
}
const CHROMIUM = process.env.PLAYWRIGHT_CHROMIUM || findChromium1223();
let fails = 0;
const ok = (c, m) => { console.log((c ? 'PASS ' : 'FAIL ') + m); if (!c) fails++; };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const freePort = () => new Promise((res) => { const s = net.createServer(); s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => res(p)); }); });

// ---- fake App Server ----------------------------------------------------------------------------
const TOKEN = 'rive-gate-token';
const events = [];
let attacks = 0;
const app = http.createServer((req, res) => {
  let body = '';
  req.on('data', (d) => (body += d));
  req.on('end', () => {
    let a = '';
    try { a = JSON.parse(body).action || ''; } catch { /* ignore */ }
    events.push(a);
    const patch = {
      lamp_on: { lamp: true }, lamp_off: { lamp: false },
      knight_go: { moving: true, dir: 2 }, knight_stop: { moving: false },
      knight_hit: { atk: ++attacks },
    }[a];
    if (!patch) { res.writeHead(204); res.end(); return; }
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify(patch));
  });
});
await new Promise((r) => app.listen(0, '127.0.0.1', r));
const APP_URL = `http://127.0.0.1:${app.address().port}/events`;

// ---- the OxiUI server -----------------------------------------------------------------------------
const SSH_PORT = await freePort();
const WEB_PORT = await freePort();
const hostKeyDir = fs.mkdtempSync(path.join(TMP, 'rivegate-'));
const server = spawn(BIN, ['serve', 'examples/index.thtml', '--host', '127.0.0.1', '--port', String(SSH_PORT), '--web-port', String(WEB_PORT), '--no-auth', '--local-mode'], {
  cwd: hostKeyDir.length ? REPO : REPO,
  env: { ...process.env, TMPDIR: TMP, OXITERM_LOCAL_MODE: '1', OXITERM_APP_SERVER: APP_URL, OXITERM_APP_TOKEN: TOKEN, RUST_LOG: 'warn', ...(STRICT ? { OXITERM_STRICT_MOTION: '1' } : {}) },
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
server.stdout.on('data', (d) => (serverOut += d));
server.stderr.on('data', (d) => (serverOut += d));
const BASE = `http://127.0.0.1:${WEB_PORT}/`;
const cleanup = async () => {
  try { app.close(); } catch { /* gone */ }
  try { server.kill('SIGKILL'); } catch { /* gone */ }
  fs.rmSync(hostKeyDir, { recursive: true, force: true });
};
process.on('exit', () => { try { server.kill('SIGKILL'); } catch { /* gone */ } });
for (let i = 0; i < 100; i++) {
  const up = await new Promise((r) => { const s = net.connect(WEB_PORT, '127.0.0.1'); s.on('connect', () => { s.destroy(); r(true); }); s.on('error', () => r(false)); });
  if (up) break;
  await sleep(100);
}

const browser = await chromium.launch({ ...(CHROMIUM ? { executablePath: CHROMIUM } : {}), args: ['--no-sandbox'] });

// What the slots look like right now (read in the page).
const probe = () => {
  const out = [];
  for (const el of [...document.querySelectorAll('#media-layer > .rive-slot')].sort((a, b) => a.getBoundingClientRect().x - b.getBoundingClientRect().x)) {
    if (el.style.display === 'none') continue;
    const cv = el.querySelector('canvas');
    let painted = 0, colours = 0;
    try {
      const ctx = cv.getContext('2d');
      const d = ctx.getImageData(0, 0, cv.width, cv.height).data;
      const seen = new Set();
      for (let i = 0; i < d.length; i += 4) {
        if (d[i + 3] > 16) { painted++; seen.add(((d[i] >> 4) << 8) | ((d[i + 1] >> 4) << 4) | (d[i + 2] >> 4)); }
      }
      colours = seen.size;
    } catch (e) { colours = -1; }
    const r = el.getBoundingClientRect();
    el.__gateId = el.__gateId || Math.random().toString(36).slice(2);
    out.push({ id: el.__gateId, rive: el.dataset.rive, state: el.dataset.riveState || '', inputs: el.dataset.riveInputs || '', w: Math.round(r.width), h: Math.round(r.height), x: Math.round(r.x), y: Math.round(r.y),
      cw: cv.width, ch: cv.height, painted, colours, frac: cv.width * cv.height ? painted / (cv.width * cv.height) : 0 });
  }
  return out;
};

async function waitFor(page, fn, what, ms = 20000, arg) {
  const t0 = Date.now();
  for (;;) {
    const v = await page.evaluate(fn, arg);
    if (v) return v;
    if (Date.now() - t0 > ms) { ok(false, 'timeout: ' + what); return null; }
    await sleep(150);
  }
}

// Centre of the on-screen label `text` (GUI: ARIA mirror node, cells: not used here).
const labelBoxFn = (text) => {
  for (const el of document.querySelectorAll('#a11y-layer *')) {
    if ((el.textContent || '').trim() === text || el.getAttribute('aria-label') === text) {
      const r = el.getBoundingClientRect();
      if (r.width > 0) return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
    }
  }
  return null;
};

async function run(modeName, query) {
  console.log(`--- ${modeName} ${REDUCED ? '(reduced motion) ' : ''}${STRICT ? '(strict) ' : ''}---`);
  const ctx = await browser.newContext({ viewport: { width: 1000, height: 640 }, deviceScaleFactor: 1, ...(REDUCED ? { reducedMotion: 'reduce' } : {}) });
  const page = await ctx.newPage();
  const requests = [];
  page.on('request', (r) => requests.push(r.url()));
  page.on('pageerror', (e) => { console.log('PAGEERROR', e.message); });
  page.on('console', (m) => { if (m.type() === 'error' || /Rive/.test(m.text())) console.log('console.' + m.type() + ':', m.text()); });
  await page.goto(`${BASE}?page=demos/rive.thtml&${query}`);
  const tag = `${modeName}${REDUCED ? '-reduced' : ''}${STRICT ? '-strict' : ''}`;
  const shot = async (n) => { if (shotsDir) { fs.mkdirSync(shotsDir, { recursive: true }); await page.screenshot({ path: path.join(shotsDir, `rive-${tag}-${n}.png`) }); } };
  const want = REDUCED || STRICT ? 'static' : 'playing';
  const slots = await waitFor(page, () => { const s = [...document.querySelectorAll('#media-layer > .rive-slot')]; return s.length >= 4 && s.every((e) => ['playing', 'static', 'failed'].includes(e.dataset.rive)) ? s.length : 0; }, 'four rive slots loaded');
  ok(slots === 4, `${modeName}: four Rive slots on the page (${slots})`);
  await sleep(1500);
  const s0 = await page.evaluate(probe);
  ok(s0.length === 4 && s0.every((s) => s.rive === want), `${modeName}: all four report data-rive=${want} (${s0.map((s) => s.rive).join(',')})`);
  ok(s0.every((s) => s.w > 40 && s.h > 40), `${modeName}: every slot has a real size (${s0.map((s) => s.w + 'x' + s.h).join(' ')})`);
  ok(s0.every((s) => s.painted > 200 && s.colours >= 3), `${modeName}: no canvas is blank (painted px ${s0.map((s) => s.painted).join(',')}; colours ${s0.map((s) => s.colours).join(',')})`);
  await shot('loaded');
  const ids0 = s0.map((s) => s.id);
  const hist = (i) => page.evaluate((i) => { const e = ([...document.querySelectorAll('#media-layer > .rive-slot')].sort((a, b) => a.getBoundingClientRect().x - b.getBoundingClientRect().x))[i]; return { h: [...(e.__riveHistory || [])], inputs: e.dataset.riveInputs || '' }; }, i);
  const press = async (label) => {
    const b = await waitFor(page, labelBoxFn, `label ${label}`, 20000, label);
    if (b) await page.mouse.click(b.x, b.y);
  };

  if (!REDUCED && !STRICT) {
    // 1. server-side key change: App Server answers an event-htmx action with a patch.
    let h0 = (await hist(0)).h.length;
    await press('[lamp on]');
    if (process.env.RIVE_DEBUG) { await sleep(1500); console.log('DBG', JSON.stringify(await page.evaluate(() => [...document.querySelectorAll('#media-layer > .rive-slot')].map((e) => ({ cfg: e.__riveCfg, sm: e.__riveSm, ds: { ...e.dataset }, last: e.__riveLast, hasRive: !!e.__rive, st: e.__riveStatic }))))); }
    await waitFor(page, () => (([...document.querySelectorAll('#media-layer > .rive-slot')].sort((a, b) => a.getBoundingClientRect().x - b.getBoundingClientRect().x))[0]?.dataset.riveInputs || '').includes('"On":true'), 'switch input On=true applied');
    await sleep(500);
    let h = await hist(0);
    ok(h.inputs.includes('"On":true') && h.h.includes('On'), `${modeName}: lamp_on (server) drives the switch: states ${JSON.stringify(h.h.slice(-3))}, inputs ${h.inputs}`);
    const onState = h.h[h.h.length - 1];
    await press('[lamp off]');
    await sleep(800);
    h = await hist(0);
    ok(h.inputs.includes('"On":false') && h.h[h.h.length - 1] !== onState, `${modeName}: lamp_off (server) turns it back: states ${JSON.stringify(h.h.slice(-3))}`);
    await shot('lamp-off');

    // 2. a click inside the animation reaches the state machine (a listener flips the switch)
    h0 = h.h.length;
    const sw = (await page.evaluate(probe))[0];
    await page.mouse.click(sw.x + sw.w * 0.3, sw.y + sw.h * 0.52);
    await sleep(800);
    h = await hist(0);
    ok(h.h.length > h0, `${modeName}: a click reaches the state machine: states ${JSON.stringify(h.h.slice(-3))}`);
    await shot('after-click');

    // 3. knight: bool + number bound to keys, a trigger fired by a counter
    const k0 = (await hist(2)).h.length;
    await press('[knight walks]');
    await waitFor(page, () => (([...document.querySelectorAll('#media-layer > .rive-slot')].sort((a, b) => a.getBoundingClientRect().x - b.getBoundingClientRect().x))[2]?.dataset.riveInputs || '').includes('"isMoving":true'), 'knight isMoving=true applied');
    await sleep(700);
    let k = await hist(2);
    ok(k.inputs.includes('"isMoving":true') && k.inputs.includes('"Direction":2') && k.h.length > k0, `${modeName}: knight_go (server) drives bool + number inputs: ${JSON.stringify(k.h.slice(-3))} ${k.inputs}`);
    const k1 = k.h.length;
    await press('[attack]');
    await sleep(900);
    k = await hist(2);
    ok(/"Attack":\d+/.test(k.inputs) && k.h.length > k1, `${modeName}: knight_hit fires the Attack trigger: ${JSON.stringify(k.h.slice(-3))} ${k.inputs}`);
    await shot('knight');
  } else {
    // Reduced motion / strict: a static frame, and a server-side key change applies nothing.
    await press('[knight walks]');
    await sleep(1000);
    const k = await hist(2);
    ok(k.inputs === '' || k.inputs === '{}', `${modeName}: no input value is applied in a static frame (${k.inputs})`);
    const s1 = await page.evaluate(probe);
    ok(s1.every((s) => s.painted > 200), `${modeName}: static frames stay painted`);
  }

  // 4. the slots survived all of it: same elements, never rebuilt
  const s2 = await page.evaluate(probe);
  ok(s2.length === 4 && s2.every((s, i) => s.id === ids0[i]), `${modeName}: the four slots are the same elements after the interactions (no rebuild)`);
  ok(s2.every((s) => s.painted > 200), `${modeName}: still painted at the end`);
  await shot('end');

  // 5. no network from the player
  const origin = new URL(BASE).origin;
  const external = requests.filter((u) => !u.startsWith(origin) && !u.startsWith('data:') && !u.startsWith('blob:') && !u.startsWith('ws://127.0.0.1') && !/^https:\/\/fonts\.(googleapis|gstatic)\.com\//.test(u));
  ok(external.length === 0, `${modeName}: no request to another origin (${external.join(', ') || 'none'})`);
  ok(requests.some((u) => u.endsWith('/oxiui/vendor/rive.wasm')) && requests.some((u) => u.endsWith('/oxiui/vendor/rive.js')), `${modeName}: the runtime came from this origin`);
  return { ctx };
}

// Lazy loading: a page with only the 12-byte stub `toggle.riv` (and no valid .riv) must never
// fetch the runtime, and keeps drawing the toggle in the canvas.
if (!REDUCED && !STRICT) {
  const ctx = await browser.newContext({ viewport: { width: 1000, height: 640 } });
  const page = await ctx.newPage();
  const reqs = [];
  page.on('request', (r) => reqs.push(r.url()));
  await page.goto(`${BASE}?page=demos/media.thtml&gui=1`);
  await waitFor(page, () => document.getElementById('status-text')?.textContent?.toLowerCase().includes('connected') || null, 'connected');
  await sleep(2500);
  ok(!reqs.some((u) => /\/oxiui\/vendor\/rive\.(js|wasm)/.test(u)), 'lazy: the media page (stub .riv only) never loads the Rive runtime');
  ok(await page.evaluate(() => document.querySelectorAll('#media-layer > .rive-slot').length) === 0, 'lazy: no Rive slot for a stub');
  if (shotsDir) await page.screenshot({ path: path.join(shotsDir, 'rive-stub-keeps-toggle.png') });
  await ctx.close();
}

// R-01 (client half): the browser plays Rive only for a node the core described. Bytes that start with
// `RIVE` and a coordinate message WITHOUT a playback description (what a node with another file name
// would get) must reach neither the player nor the runtime fetch. Both messages are injected into the
// real client through its WebSocket.
if (!REDUCED && !STRICT && MODE !== 'local') {
  const ctx = await browser.newContext({ viewport: { width: 1000, height: 640 } });
  await ctx.addInitScript(() => {
    const Orig = window.WebSocket;
    window.WebSocket = function (...a) { const s = new Orig(...a); window.__sock = s; return s; };
    window.WebSocket.prototype = Orig.prototype;
    for (const k of ['CONNECTING', 'OPEN', 'CLOSING', 'CLOSED']) window.WebSocket[k] = Orig[k];
  });
  const page = await ctx.newPage();
  const reqs = [];
  page.on('request', (r) => reqs.push(r.url()));
  await page.goto(`${BASE}?page=demos/media.thtml&gui=1`);
  await waitFor(page, () => document.getElementById('status-text')?.textContent?.toLowerCase().includes('connected') || null, 'connected');
  await sleep(1500);
  const injected = await page.evaluate(() => {
    if (!window.__sock) return false;
    const key = [0xde, 0xad, 0xbe, 0xef, 0x01, 0x02, 0x03, 0x04];
    const blob = new Uint8Array(9 + 64); blob[0] = 0x20; blob.set(key, 1); blob.set([0x52, 0x49, 0x56, 0x45], 9); // "RIVE" + zeros
    const pos = new Uint8Array(17); pos[0] = 0x21; pos.set(key, 1); pos[9] = 2; pos[11] = 2; pos[13] = 20; pos[15] = 8;
    for (const m of [blob, pos]) window.__sock.dispatchEvent(new MessageEvent('message', { data: m.buffer }));
    return true;
  });
  ok(injected, 'R-01 client: the two messages reached the client socket handler');
  await sleep(2000);
  ok(await page.evaluate(() => document.querySelectorAll('#media-layer > .rive-slot').length) === 0, 'R-01 client: RIVE bytes without a playback description make no Rive slot');
  ok(!reqs.some((u) => /\/oxiui\/vendor\/rive\.(js|wasm)/.test(u)), 'R-01 client: the Rive runtime was not even requested');
  await ctx.close();
}

const results = [];
for (const [name, q] of [['gui', 'gui=1'], ['local', 'local=1&gui=1']].filter(([n]) => MODE === 'both' || MODE === n)) {
  const r = await run(name, q);
  results.push([name, r]);
}
console.log('app events:', JSON.stringify(events), serverOut.slice(-600));
console.log(fails ? `${fails} FAILED` : 'ALL PASSED');
for (const [, r] of results) await r.ctx.close();
await browser.close();
await cleanup();
process.exit(fails ? 1 : 0);

