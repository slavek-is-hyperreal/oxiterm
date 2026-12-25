// One tab = one session, and the parameters of the page's address (`session`, `act`).
//
//   PLAYWRIGHT_CORE=/path/to/playwright-core node tab_session.mjs
//
// Starts a fake App Server, `oxiterm-cli serve examples/index.thtml --local-mode`
// (OXITERM_CLI=<binary>, default target/debug/oxiterm-cli), a TCP relay in front of it (to cut
// connections) and a page of another origin, all on free 127.0.0.1 ports. Headless shell only.
// Uses TMPDIR, kills what it starts by PID.
import { createRequire } from 'node:module';
import http from 'node:http';
import net from 'node:net';
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_CORE || (() => { throw new Error('set PLAYWRIGHT_CORE to an installed playwright-core'); })());
const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const BIN = process.env.OXITERM_CLI || path.join(REPO, 'target/debug/oxiterm-cli');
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
const listen = (s) => new Promise((r) => s.listen(0, '127.0.0.1', () => r(s.address().port)));
const freePort = async () => { const s = net.createServer(); const p = await listen(s); await new Promise((r) => s.close(r)); return p; };

const events = [];
const app = http.createServer((req, res) => {
  let body = '';
  req.on('data', (d) => (body += d));
  req.on('end', () => { try { events.push(JSON.parse(body)); } catch { events.push(null); } res.writeHead(204); res.end(); });
});
const APP_PORT = await listen(app);
const opened = () => events.filter((e) => e && e.action === 'opened').map((e) => e.state.act);

const WEB_PORT = await freePort();
const server = spawn(BIN, ['serve', 'examples/index.thtml', '--host', '127.0.0.1', '--port', String(await freePort()), '--web-port', String(WEB_PORT), '--no-auth', '--local-mode'], {
  cwd: REPO, stdio: ['ignore', 'pipe', 'pipe'],
  env: { ...process.env, OXITERM_LOCAL_MODE: '1', OXITERM_APP_SERVER: `http://127.0.0.1:${APP_PORT}/events`, OXITERM_APP_TOKEN: 'tab-session-token', RUST_LOG: 'warn' },
});
let serverOut = '';
server.stdout.on('data', (d) => (serverOut += d));
server.stderr.on('data', (d) => (serverOut += d));
process.on('exit', () => { try { server.kill('SIGKILL'); } catch { /* gone */ } });
for (let i = 0; i < 100; i++) {
  const up = await new Promise((r) => { const s = net.connect(WEB_PORT, '127.0.0.1'); s.on('connect', () => { s.destroy(); r(true); }); s.on('error', () => r(false)); });
  if (up) break;
  await sleep(100);
}

const live = new Set();
const relay = net.createServer((a) => {
  const b = net.connect(WEB_PORT, '127.0.0.1');
  for (const [x, y] of [[a, b], [b, a]]) { live.add(x); x.pipe(y); x.on('error', () => {}); x.on('close', () => { live.delete(x); y.destroy(); }); }
});
const BASE = `http://127.0.0.1:${await listen(relay)}/`;
const other = http.createServer((req, res) => {
  res.writeHead(200, { 'Content-Type': 'text/html' });
  res.end(req.url === '/frame' ? `<iframe src="${BASE}"></iframe>` : '<title>other</title>');
});
const OTHER = `http://localhost:${await listen(other)}`;

const browser = await chromium.launch({ ...(CHROMIUM ? { executablePath: CHROMIUM } : {}), args: ['--no-sandbox'] });
const ctx = await browser.newContext({ viewport: { width: 1000, height: 700 } });
const wsUrls = [];
ctx.on('page', (p) => {
  p.on('websocket', (w) => wsUrls.push(w.url()));
  p.on('pageerror', (e) => ok(false, 'page error: ' + e.message));
});
const status = (p) => p.evaluate(() => document.getElementById('status-text').textContent.toLowerCase());
const token = (p) => p.evaluate(() => sessionStorage.getItem('oxiterm_session_token'));
async function ready(p) {
  await p.waitForFunction(() => document.getElementById('status-text')?.textContent?.toLowerCase() === 'connected' && sessionStorage.getItem('oxiterm_session_token'), null, { timeout: 30000 });
  await sleep(500);
  return token(p);
}
const open = async (q) => { const p = await ctx.newPage(); await p.goto(BASE + q); return [p, await ready(p)]; };

try {
  const [a, tokA] = await open('');
  const calm = async (what) => { await sleep(700); ok(await status(a) === 'connected' && await token(a) === tokA, `${what}: the first tab keeps its session`); };

  const [b, tokB] = await open(`?session=${tokA}&page=features.thtml`);
  ok(tokB !== tokA, 'an address with the token of another tab gives a new session');
  ok(!b.url().includes('session') && b.url().includes('features'), `the address is cleaned (${b.url()})`);
  await calm('address with a token');

  await b.reload();
  ok(await ready(b) === tokB, 'a reload keeps the session of the tab');
  for (const s of [...live]) s.destroy();
  await b.waitForFunction(() => document.getElementById('status-text').textContent.toLowerCase() !== 'connected', null, { timeout: 5000 }).catch(() => {});
  ok(await ready(b) === tokB, 'a cut connection comes back to the same session');
  await ready(a);
  await calm('reconnect');

  await b.goto(`${BASE}?page=index.thtml`);
  const tokB2 = await ready(b);
  ok(tokB2 !== tokB && tokB2 !== tokA, 'a link opened in the same tab gives a new session');

  const [clone] = await Promise.all([ctx.waitForEvent('page'), a.evaluate(() => { window.open(location.href); })]);
  ok(await ready(clone) !== tokA, 'a tab opened by the page (with a copy of its storage) gives a new session');
  await calm('window.open');
  // what "Duplicate tab" does: the storage and the history entry are both copied
  await clone.evaluate((t) => sessionStorage.setItem('oxiterm_session_token', t), tokA);
  await clone.reload();
  ok(await ready(clone) !== tokA, 'a duplicated tab gives a new session');
  await calm('duplicate');

  ok(opened().length === 0, 'no number, no event');
  const [c, tokC] = await open('?act=111111');
  const [d] = await open('?act=222222&page=features.thtml');
  await sleep(500);
  ok(JSON.stringify(opened()) === '["111111","222222"]', `two tabs, two numbers (${JSON.stringify(opened())})`);
  const ids = events.filter((e) => e.action === 'opened').map((e) => e.session_id);
  ok(ids[0] !== ids[1], 'in two sessions');
  ok(!c.url().includes('act') && !d.url().includes('act'), 'the number leaves the address');
  await c.reload();
  ok(await ready(c) === tokC, 'the tab with a number keeps its session on reload');
  for (const s of [...live]) s.destroy();
  await sleep(1500);
  await ready(c);
  for (const q of ['?act=1234567', '?act=12a456', '?act=123456&act=123456', '?act=']) await (await open(q))[0].close();
  ok(opened().length === 2, `reload, reconnect and malformed numbers send nothing (${JSON.stringify(opened())})`);
  const [l] = await open('?local=1&act=333333');
  await sleep(500);
  ok(opened()[2] === '333333' && !l.url().includes('local'), 'a number in local mode goes through a server session');

  const o = await ctx.newPage();
  await o.goto(OTHER);
  const [p] = await Promise.all([ctx.waitForEvent('page'), o.evaluate((u) => { window.w = window.open(u); }, BASE)]);
  await ready(p);
  ok(await p.evaluate(() => window.opener === null), 'the page has no opener');
  ok(await o.evaluate(() => window.w.closed), 'the opener has no window');
  await o.evaluate(() => { try { window.w.location = 'about:blank'; } catch { /* refused */ } });
  await sleep(500);
  ok(p.url().startsWith(BASE), 'the opener cannot move the page');
  const f = await ctx.newPage();
  await f.goto(OTHER + '/frame');
  await sleep(1000);
  ok(!f.frames().some((x) => x !== f.mainFrame() && x.url().startsWith(BASE)), 'no frame of another page');

  ok(wsUrls.length > 5 && !wsUrls.some((u) => /session|act=/.test(u)), 'no token in the address of a WebSocket');
} catch (e) {
  ok(false, String(e && e.stack || e));
}
console.log(fails ? `${fails} FAILED ${serverOut.slice(-1500)}` : 'ALL PASSED');
await browser.close();
for (const s of [app, relay, other]) s.close();
server.kill('SIGKILL');
process.exit(fails ? 1 : 0);
