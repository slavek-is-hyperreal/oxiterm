// U.ChatDemo end to end, browser local mode, against a LOCAL MOCK Gemini server (never the real API).
//
//   PLAYWRIGHT_CORE=/path/to/playwright-core node chat_demo.mjs [--shots <dir>]
//
// Starts: (1) a mock Gemini server on 127.0.0.1 (CORS preflight, SSE stream, key check),
// (2) `oxiterm-cli serve` on free 127.0.0.1 ports with local mode, the mock as the ONLY allowed
// host (test-only loopback flag) and a copy of the chat page pointed at the mock,
// (3) a recording proxy in front of the OxiUI server that logs EVERY request it receives.
// Environment: OXI_GUI=1 adds `&gui=1` (the GUI renderer), OXI_PHONE=1 uses a phone viewport with touch (the
// mobile page; scrolling by touch gestures).
// Then drives Chromium: key entry -> stored -> message -> streamed answer -> reload keeps the key
// -> forget key. Checks that no request that reaches the OxiUI server ever carries the key.
// Everything is killed by PID at the end. Uses TMPDIR (never /tmp); never touches 192.168.1.155.
import { createRequire } from 'node:module';
import http from 'node:http';
import net from 'node:net';
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_CORE || '/vectorlegis_ssd_pool/żyćko/olx-mcp/node_modules/playwright-core');
const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, '../../..');
const TMP = process.env.TMPDIR || '/vectorlegis_ssd_pool/oxiterm/scratch/chatdemo';
const shotsDir = process.argv.includes('--shots') ? process.argv[process.argv.indexOf('--shots') + 1] : null;
const BIN = process.env.OXITERM_CLI || path.join(REPO, 'target/debug/oxiterm-cli');
// Page scripts run wasmi inside the page's wasm: the old chromium_headless_shell-1187 build runs out of V8
// zone memory on that (renderer crash); a current Chromium (1223) is fine. PLAYWRIGHT_CHROMIUM overrides.
const NEW_CHROME = path.join(process.env.HOME || '', '.cache/ms-playwright/chromium-1223/chrome-linux64/chrome');
const CHROMIUM = process.env.PLAYWRIGHT_CHROMIUM || (fs.existsSync(NEW_CHROME) ? NEW_CHROME : '');
const KEY = 'AIzaSyMOCKKEY_for_tests_only_0123456789';
const GUI = !!process.env.OXI_GUI;
const PHONE = !!process.env.OXI_PHONE;
let fails = 0;
const ok = (c, m) => { console.log((c ? 'PASS ' : 'FAIL ') + m); if (!c) fails++; };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const freePort = () => new Promise((res) => { const s = net.createServer(); s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => res(p)); }); });

// ---- 1. the mock Gemini server --------------------------------------------------------------
const mockLog = [];
const sseLine = (text) => `data: {"candidates":[{"content":{"parts":[{"text":${JSON.stringify(text)}}],"role":"model"},"index":0}]}\r\n\r\n`;
const mock = http.createServer((req, res) => {
  let body = '';
  req.on('data', (d) => (body += d));
  req.on('end', async () => {
    mockLog.push({ method: req.method, url: req.url, headers: req.headers, body });
    const cors = { 'Access-Control-Allow-Origin': req.headers.origin || '*', 'Access-Control-Allow-Headers': 'x-goog-api-key, content-type', 'Access-Control-Allow-Methods': 'POST, OPTIONS' };
    if (req.method === 'OPTIONS') { res.writeHead(204, cors); res.end(); return; }
    if (req.headers['x-goog-api-key'] !== KEY) {
      res.writeHead(400, { ...cors, 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ error: { code: 400, message: 'API key not valid. Please pass a valid API key.', status: 'INVALID_ARGUMENT' } }));
      return;
    }
    if (req.method === 'GET' && req.url.startsWith('/v1beta/models?')) {
      // ListModels: page 1 = a REAL answer of the API (65 models, 31 KB, pretty printed, only `generateContent`, no
      // `streamGenerateContent`) with a nextPageToken added; page 2 = 150 synthetic models with 600-character descriptions
      // that contain fake members (about 170 KB): the script must read both in small slices without a trap.
      const second = req.url.toUpperCase().includes('PAGETOKEN=T%2F%2B%3D');
      let page;
      if (second) {
        const big = [];
        for (let i = 0; i < 150; i++) big.push({ name: `models/big-${i}-flash`, version: '001', displayName: `Big ${i}`, description: ('lorem ipsum \u0105 '.repeat(30)) + ' "name": "models/trap", "nextPageToken": "evil"', inputTokenLimit: 1, outputTokenLimit: 2, supportedGenerationMethods: ['generateContent', 'countTokens'], temperature: 1, topP: 0.95, topK: 64, thinking: true });
        page = { models: big };
      } else {
        page = { ...JSON.parse(fs.readFileSync(path.join(REPO, 'oxiterm-core/tests/fixtures/gemini_models_real.json'), 'utf8')), nextPageToken: 'T/+=' };
      }
      res.writeHead(200, { ...cors, 'Content-Type': 'application/json' });
      res.end(JSON.stringify(page, null, second ? 0 : 2));
      return;
    }
    if (!/^\/v1beta\/models\/[A-Za-z0-9._-]+:streamGenerateContent\?alt=sse$/.test(req.url)) { res.writeHead(404, cors); res.end('{"error":{"message":"no"}}'); return; }
    res.writeHead(200, { ...cors, 'Content-Type': 'text/event-stream' });
    if (body.includes('LONGANSWER')) {
      // 90 lines, one event each, 70 ms apart: the page must stay at the bottom while it streams
      for (let i = 1; i <= 90; i++) { res.write(sseLine(`long line ${i}\n`)); await sleep(70); }
      res.end();
      return;
    }
    const full = sseLine('Mock ') + sseLine('answer ą ') + sseLine('streamed.');
    // split in the middle of lines and of the second event, with pauses
    const cuts = [20, full.length >> 1, full.length - 5, full.length];
    let from = 0;
    for (const c of cuts) { res.write(full.slice(from, c)); from = c; await sleep(250); }
    res.end();
  });
});
await new Promise((r) => mock.listen(0, '127.0.0.1', r));
const MOCK_PORT = mock.address().port;
const MOCK_ORIGIN = `http://127.0.0.1:${MOCK_PORT}`;

// ---- 2. the app directory: the real page + script, pointed at the mock -------------------------
const appDir = fs.mkdtempSync(path.join(TMP, 'chatapp-'));
const thtml = fs.readFileSync(path.join(REPO, 'examples/demos/chat.thtml'), 'utf8').replace('http-hosts="generativelanguage.googleapis.com"', `http-hosts="${MOCK_ORIGIN}"`);
const oxs = fs.readFileSync(path.join(REPO, 'examples/demos/chat.oxs'), 'utf8').replace('"https://generativelanguage.googleapis.com"', `"${MOCK_ORIGIN}"`);
if (thtml.includes('generativelanguage') || oxs.includes('generativelanguage.googleapis.com";')) throw new Error('page not redirected to the mock');
fs.writeFileSync(path.join(appDir, 'chat.thtml'), thtml);
// the phone variant (picked by the client on a narrow viewport)
fs.writeFileSync(path.join(appDir, 'chat_mobile.thtml'), fs.readFileSync(path.join(REPO, 'examples/demos/chat_mobile.thtml'), 'utf8').replace('http-hosts="generativelanguage.googleapis.com"', `http-hosts="${MOCK_ORIGIN}"`));
fs.writeFileSync(path.join(appDir, 'chat.oxs'), oxs);

// ---- 3. the OxiUI server behind a recording proxy -----------------------------------------------
const SSH_PORT = await freePort();
const WEB_PORT = await freePort();
const server = spawn(BIN, ['serve', path.join(appDir, 'chat.thtml'), '--host', '127.0.0.1', '--port', String(SSH_PORT), '--web-port', String(WEB_PORT), '--no-auth', '--local-mode'], {
  env: { ...process.env, TMPDIR: TMP, OXITERM_HTTP_ALLOW: MOCK_ORIGIN, OXITERM_HTTP_TEST_LOOPBACK: '1', OXITERM_LOCAL_MODE: '1', RUST_LOG: 'warn', ...(process.env.OXI_DEV ? { OXITERM_DEV: '1' } : {}) },
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
server.stdout.on('data', (d) => (serverOut += d));
server.stderr.on('data', (d) => (serverOut += d));
const proxyLog = [];
const proxy = http.createServer((req, res) => {
  const chunks = [];
  req.on('data', (d) => chunks.push(d));
  req.on('end', () => {
    const body = Buffer.concat(chunks);
    proxyLog.push({ method: req.method, url: req.url, headers: JSON.stringify(req.headers), body: body.toString('latin1') });
    const up = http.request({ host: '127.0.0.1', port: WEB_PORT, method: req.method, path: req.url, headers: req.headers }, (ur) => { res.writeHead(ur.statusCode, ur.headers); ur.pipe(res); });
    up.on('error', () => { res.writeHead(502); res.end(); });
    up.end(body);
  });
});
await new Promise((r) => proxy.listen(0, '127.0.0.1', r));
const PROXY_PORT = proxy.address().port;
const BASE = `http://127.0.0.1:${PROXY_PORT}/`;

const cleanup = async () => {
  try { proxy.close(); } catch {}
  try { mock.close(); } catch {}
  try { server.kill('SIGKILL'); } catch {}
  fs.rmSync(appDir, { recursive: true, force: true });
};
process.on('exit', () => { try { server.kill('SIGKILL'); } catch {} });

// wait for the web port
for (let i = 0; i < 100; i++) {
  const up = await new Promise((r) => { const s = net.connect(WEB_PORT, '127.0.0.1'); s.on('connect', () => { s.destroy(); r(true); }); s.on('error', () => r(false)); });
  if (up) break;
  await sleep(100);
}

// ---- 4. the browser ------------------------------------------------------------------------------
const profile = fs.mkdtempSync(path.join(TMP, 'pw-'));
const ctx = await chromium.launchPersistentContext(profile, { headless: true, ...(CHROMIUM ? { executablePath: CHROMIUM } : {}), viewport: PHONE ? { width: 412, height: 915 } : { width: 1000, height: 900 }, ...(PHONE ? { deviceScaleFactor: 2.625, isMobile: true, hasTouch: true } : {}), args: ['--no-sandbox', ...(process.env.OXI_CHROME_ARGS ? process.env.OXI_CHROME_ARGS.split(' ') : [])] });
const page = ctx.pages()[0] || (await ctx.newPage());
const consoleErrors = [];
page.on('pageerror', (e) => consoleErrors.push('PAGEERROR ' + e.message));
page.on('console', (m) => { if (m.type() === 'error' || /script error/i.test(m.text())) consoleErrors.push(m.text()); });
const pageRequests = [];
page.on('request', (r) => pageRequests.push({ url: r.url(), method: r.method(), body: r.postData() || '' }));

const shot = async (name) => { if (shotsDir) { fs.mkdirSync(shotsDir, { recursive: true }); await page.screenshot({ path: path.join(shotsDir, name + '.png') }); } };
const a11yText = () => page.evaluate(() => document.getElementById('a11y-layer')?.innerText || '');
const waitText = async (re, ms = 8000) => { const t0 = Date.now(); while (Date.now() - t0 < ms) { if (re.test(await a11yText())) return true; await sleep(100); } return false; };
const load = async () => {
  await page.goto(BASE + '?local=1&page=chat.thtml' + (GUI ? '&gui=1' : ''));
  await page.waitForFunction(() => document.getElementById('status-text')?.textContent?.toLowerCase().includes('local'), null, { timeout: 20000 });
  await sleep(800);
};
// Move the focus (Tab / Shift+Tab, the way a keyboard user does) to the element whose accessible text
// matches; the page mirrors the focused node into the ARIA layer. Coordinates are not used on purpose.
const focusedText = () => page.evaluate(() => {
  const c = document.getElementById('terminal-canvas');
  const id = c && c.getAttribute('aria-activedescendant');
  const el = id && document.getElementById(id);
  if (!el) return '';
  return (el.getAttribute('aria-label') || '') + ' ' + (el.innerText || '') + ' ' + (el.getAttribute('placeholder') || '');
});
const clickText = async (re) => {
  await page.evaluate(() => document.getElementById('terminal-canvas')?.focus());
  const seen = [];
  for (let i = 0; i < 14; i++) {
    const t = await focusedText();
    seen.push(t.trim().slice(0, 30));
    if (new RegExp(re.source, "i").test(t)) return true;
    await page.keyboard.press('Tab');
    await sleep(120);
  }
  console.log('  (focus order seen: ' + JSON.stringify(seen) + ')');
  return false;
};
const press = async (re) => { if (!(await clickText(re))) return false; await page.keyboard.press('Enter'); await sleep(300); return true; };

try {
  await load();
  await shot('1-setup');
  if (process.env.OXI_DEBUG) {
    const idx = await page.evaluate(async () => { const r = await fetch('/oxiui/local/pages.json'); const j = await r.json(); return { start: j.start, pages: Object.keys(j.pages), scripts: Object.keys(j.scripts || {}), http_allow: j.http_allow, lb: j.http_loopback_test }; });
    console.log('INDEX', JSON.stringify(idx));
    console.log('A11Y', (await a11yText()).slice(0, 600));
  }
  const dump = await a11yText();
  ok(/api key/i.test(dump) || /key/i.test(dump), 'first screen asks for the API key');
  ok(!/Browser mode only/.test(dump), 'local mode: no "browser mode only" notice');

  // key entry
  ok(await clickText(/paste your key|api key/), 'focus the key field');
  await page.keyboard.type(KEY, { delay: 5 });
  await sleep(300);
  const withKey = await a11yText();
  ok(!withKey.includes(KEY), 'the typed key is not in the ARIA mirror');
  ok(await press(/save key/), 'press "Save key"');
  ok(await waitText(/Gemini 2\.5 Flash/, 15000), 'the model list (ListModels: the real answer + a big second page) is shown');
  const listText = await a11yText();
  ok(/Gemini 2\.5 Pro/.test(listText) && !/TTS|Nano Banana|Lyria/.test(listText), 'chat models only (no speech/image/music models)');
  ok(/\* Gemini 2\.5 Flash \(gemini-2\.5-flash\)/.test(listText), 'the first plain "flash" model is preselected');
  await shot('2a-models');
  ok(await press(/gemini 2\.5 pro/), 'pick "Gemini 2.5 Pro" with the keyboard');
  await sleep(300);
  ok(await press(/start chat/), 'press "Start chat"');
  await sleep(600);
  await shot('2-chat');
  ok(await waitText(/Ready|Type a message/), 'chat screen shown');
  const stored = await page.evaluate(() => Object.entries(localStorage).filter(([k]) => k.startsWith('oxiterm.oxs.')));
  ok(stored.some(([k, v]) => v === KEY && k.endsWith(':gemini_key')), 'key stored in this browser (localStorage, app prefix)');
  ok(!(await a11yText()).includes(KEY), 'the key is not shown anywhere on the page');

  // a message
  ok(await clickText(/ask something/), 'focus the message field');
  await page.keyboard.type('Hello mock', { delay: 5 });
  await page.keyboard.press('Enter');
  ok(await waitText(/You: Hello mock/), 'my message appears');
  // streamed: the first part shows before the whole answer
  const sawPartial = await waitText(/AI: Mock/, 6000);
  const partial = await a11yText();
  ok(sawPartial && !/streamed\./.test(partial), 'the answer starts to appear while the stream is still running');
  ok(await waitText(/Mock answer ą streamed\./, 8000), 'the whole streamed answer is shown');
  await shot('3-answer');
  ok(mockLog.some((m) => m.method === 'GET' && m.url.startsWith('/v1beta/models?pageSize=100') && m.headers['x-goog-api-key'] === KEY && !m.url.includes(KEY)), 'ListModels sent the key only in the header');
  ok(mockLog.some((m) => m.method === 'POST' && m.url.includes('/models/gemini-2.5-pro:')), 'the chosen model is used');
  ok(mockLog.some((m) => m.method === 'POST' && m.headers['x-goog-api-key'] === KEY && !m.url.includes(KEY) && !m.body.includes(KEY)), 'the mock received the key only in the x-goog-api-key header');
  ok(mockLog.filter((m) => m.method === 'POST').every((m) => /"contents":\[\{"role":"user"/.test(m.body)), 'request body is the Gemini contents JSON');

  // ---- U.Scroll: the conversation is a scroll box ------------------------------------------------
  // The ARIA mirror lists only what shows inside the box, so it tells which messages are in view.
  const countAnswers = async () => ((await a11yText()).match(/streamed\./g) || []).length;
  for (let n = 1; n <= 10; n++) {
    const before = await countAnswers();
    ok(await clickText(/ask something/), `focus the message field (turn ${n})`);
    await page.keyboard.type(`turn${n}`, { delay: 5 });
    await page.keyboard.press('Enter');
    const t0 = Date.now();
    while (Date.now() - t0 < 8000 && (await countAnswers()) <= before && n > 1) await sleep(100);
    if (n === 1) await sleep(1500);
    // the mock answers with a pause between its parts: wait for the end of this answer
    await sleep(900);
  }
  await shot('5-many-turns');
  let seen = await a11yText();
  ok(/You: turn10/.test(seen), 'the newest message is in view (the box follows the conversation)');
  ok(!/You: turn1(?!\d)/.test(seen), 'the oldest message is scrolled out of the box (ARIA lists only the visible part)');
  const canvasBox = await page.evaluate(() => { const r = document.getElementById('terminal-canvas').getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height }; });
  const overBox = { x: canvasBox.x + canvasBox.w * 0.4, y: canvasBox.y + canvasBox.h * (11 / 24) };
  const scrollBox = async (dy) => {
    if (PHONE) {
      const cdp = await ctx.newCDPSession(page);
      await cdp.send('Input.synthesizeScrollGesture', { x: Math.round(overBox.x), y: Math.round(overBox.y), yDistance: -dy, gestureSourceType: 'touch', speed: 800 });
      await cdp.detach();
    } else {
      await page.mouse.move(overBox.x, overBox.y);
      for (let i = 0; i < Math.ceil(Math.abs(dy) / 120); i++) { await page.mouse.wheel(0, dy < 0 ? -120 : 120); await sleep(70); }
    }
    await sleep(500);
  };
  await scrollBox(-1200);
  seen = await a11yText();
  ok(/You: turn1(?!\d)/.test(seen) && !/You: turn10/.test(seen), 'scrolling up over the box shows the oldest messages (wheel / touch drag)');
  await shot('6-scrolled-up');
  await scrollBox(1200);
  seen = await a11yText();
  ok(/You: turn10/.test(seen), 'scrolling down returns to the newest message');

  // a long streamed answer stays at the bottom, and a view scrolled up keeps its place
  ok(await clickText(/ask something/), 'focus the message field (long answer)');
  await page.keyboard.type('LONGANSWER', { delay: 5 });
  await page.keyboard.press('Enter');
  await sleep(2500);
  await shot('7-long-streaming');
  const region = { x: Math.round(canvasBox.x), y: Math.round(canvasBox.y + canvasBox.h * (5 / 24)), width: Math.round(canvasBox.w * 0.9), height: Math.round(canvasBox.h * (12 / 24)) };
  const snap = () => page.screenshot({ clip: region });
  const s1 = await snap();
  await sleep(1200);
  const s2 = await snap();
  ok(!s1.equals(s2), 'while the long answer streams the box keeps showing its newest text (the picture moves)');
  await scrollBox(-600);
  const held1 = await snap();
  await sleep(1500);
  const held2 = await snap();
  ok(held1.equals(held2), 'scrolled up while text keeps arriving: the view does not move');
  await shot('8-long-held');
  await scrollBox(3600);
  await sleep(4500);
  await shot('9-long-end');
  // nothing may be wider than the viewport (phone: the page must fit, no clipped title / bar / scrollbar)
  const wide = await page.evaluate(() => {
    const vw = document.documentElement.clientWidth;
    const bad = [];
    // the first mirror node is the screen root: it is as wide as the viewport and shifted by the page centering, so it is skipped
    for (const el of document.querySelectorAll('#a11y-layer *')) {
      if (el.id === 'oxi-a11y-0') continue;
      const r = el.getBoundingClientRect();
      if (r.width > 0 && (r.right > vw + 1 || r.left < -1)) bad.push((el.innerText || el.getAttribute('aria-label') || el.tagName).slice(0, 30).replace(/\n/g, '|') + ' left=' + Math.round(r.left) + ' right=' + Math.round(r.right) + ' ' + el.tagName + '#' + el.id + ' kids=' + el.children.length);
    }
    const dump = [...document.querySelectorAll('#a11y-layer *')].slice(0, 14).map((e) => { const r = e.getBoundingClientRect(); return (e.id || e.tagName) + ':' + Math.round(r.left) + '-' + Math.round(r.right) + ' ' + (e.innerText || '').slice(0, 12).replace(/\n/g, '|'); });
    const c = document.getElementById('terminal-canvas').getBoundingClientRect();
    return { vw, bad, dump: bad.length ? dump : undefined, canvasRight: c.right, sw: document.documentElement.scrollWidth };
  });
  ok(wide.bad.length === 0 && wide.canvasRight <= wide.vw + 1 && wide.sw <= wide.vw + 1, 'no content is wider than the viewport ' + JSON.stringify(wide).slice(0, 900));

  // reload: the stored key is used straight away
  await load();
  ok(await waitText(/Ready|Type a message/), 'after a reload the stored key skips the first screen');

  // forget
  // change model: lists again, preselects the stored model, "Start chat" returns to the chat
  ok(await press(/change model/), 'press "Change model"');
  ok(await waitText(/Gemini 2\.5 Flash/, 15000) && /\* Gemini 2\.5 Pro/.test(await a11yText()), 'the list is shown again with the stored model preselected');
  ok(await press(/start chat/), 'back to the chat');
  await sleep(500);
  ok(await press(/forget key/), 'press "Forget key"');
  await sleep(500);
  const after = await page.evaluate(() => Object.entries(localStorage).filter(([k]) => k.startsWith('oxiterm.oxs.')));
  ok(!after.some(([, v]) => v === KEY), 'forget removes the key from the browser');
  ok(await waitText(/api key/i), 'back on the key screen');
  await shot('4-forgotten');

  // nothing the OxiUI server saw contains the key
  const leak = proxyLog.filter((r) => (r.url + r.headers + r.body).includes(KEY) || (r.url + r.headers + r.body).includes(encodeURIComponent(KEY)));
  ok(proxyLog.length > 3 && leak.length === 0, `no request to the OxiUI server (${proxyLog.length} recorded) carried the key`);
  ok(pageRequests.filter((r) => r.url.startsWith(BASE)).every((r) => !r.url.includes(KEY) && !r.body.includes(KEY)), 'no page request to our origin carried the key');
  ok(!serverOut.includes(KEY), 'the server log does not contain the key');
  ok(!/OxiScript Error|Script error/.test(await a11yText()), 'no script error banner');
  ok(consoleErrors.filter((e) => !/favicon|status of 404/.test(e)).length === 0, 'no console errors: ' + consoleErrors.slice(0, 3).join(' | '));
} catch (e) {
  console.log('FAIL exception: ' + (e && e.stack || e));
  fails++;
  await shot('error').catch(() => {});
} finally {
  await ctx.close().catch(() => {});
  fs.rmSync(profile, { recursive: true, force: true });
  await cleanup();
}
console.log(fails ? `${fails} FAILED` : 'ALL PASS');
process.exit(fails ? 1 : 0);
