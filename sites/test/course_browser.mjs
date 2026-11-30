// Browser test of the course (8.W2): serves dist/oxiscript with the real `_headers` rules (like csp_browser.mjs), opens lessons
// at phone and desktop size in EN and PL, types a wrong and a right answer, presses Check answers, and screenshots each step.
// Also: an endless loop in the visitor's code must not hang Check (per-check timeout, worker respawn), a compile error is shown
// with a link to its reason-code page, and the page must have no CSP violation or console error.
// Needs playwright-core: PLAYWRIGHT_CORE=/path/to/node_modules/playwright-core, PLAYWRIGHT_CHROMIUM=/path/to/chrome-headless-shell.
// Env: SITES_DIST (default sites/dist), SHOTS (screenshot directory; none if unset), PORT (default 18790).
import fs from 'node:fs';
import path from 'node:path';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import { createRequire } from 'node:module';
import { loadCourse } from '../course/lessons.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const DIST = process.env.SITES_DIST || path.join(HERE, '../dist');
const SHOTS = process.env.SHOTS || '';
const CORE = process.env.PLAYWRIGHT_CORE;
let chromium;
try { ({ chromium } = createRequire(import.meta.url)(CORE)); } catch { console.log('SKIP course_browser: playwright-core not found (set PLAYWRIGHT_CORE)'); process.exit(0); }
const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.wasm': 'application/wasm', '.xml': 'application/xml', '.txt': 'text/plain', '.svg': 'image/svg+xml' };
const globToRe = (g) => new RegExp('^' + g.replace(/[.+?^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*') + '$');
const root = path.join(DIST, 'oxiscript');
const rules = [];
{
  let cur = null;
  for (const line of fs.readFileSync(path.join(root, '_headers'), 'utf8').split('\n')) {
    if (!line.trim() || line.startsWith('#')) continue;
    if (!/^\s/.test(line)) { cur = { re: globToRe(line.trim()), h: [] }; rules.push(cur); } else if (cur) { const i = line.indexOf(':'); cur.h.push([line.slice(0, i).trim(), line.slice(i + 1).trim()]); }
  }
}
const srv = http.createServer((req, res) => {
  const u = decodeURIComponent(new URL(req.url, 'http://x').pathname);
  let f = path.join(root, u);
  if (!f.startsWith(root)) { res.writeHead(403); return res.end(); }
  if (u.endsWith('/')) f = path.join(f, 'index.html');
  const ok = fs.existsSync(f) && fs.statSync(f).isFile();
  if (!ok) f = path.join(root, '404.html');
  const merged = {};
  for (const r of rules) if (r.re.test(u)) for (const [k, v] of r.h) merged[k] = merged[k] ? merged[k] + ', ' + v : v;
  res.writeHead(ok ? 200 : 404, { 'Content-Type': MIME[path.extname(f)] || 'application/octet-stream', ...merged });
  res.end(fs.readFileSync(f));
});
const port = Number(process.env.PORT || 18790);
await new Promise((r) => srv.listen(port, '127.0.0.1', r));
const base = `http://127.0.0.1:${port}`;
const browser = await chromium.launch({ executablePath: process.env.PLAYWRIGHT_CHROMIUM, args: ['--no-sandbox'] });
let bad = 0;
const fail = (m) => { bad++; console.log('  FAIL ' + m); };
const shot = async (page, name) => { if (SHOTS) { fs.mkdirSync(SHOTS, { recursive: true }); await page.screenshot({ path: path.join(SHOTS, name + '.png'), fullPage: true }); } };
const course = loadCourse();
const states = async (page) => page.$$eval('#ls-checks li', (lis) => lis.map((l) => l.dataset.state));
const setCode = async (page, text) => { await page.fill('#pg-src', text); };
const waitDone = async (page, ms = 60000) => page.waitForFunction(() => !document.getElementById('ls-check').disabled && document.querySelectorAll('#ls-checks li[data-state="checking"]').length === 0, null, { timeout: ms });

for (const [label, viewport] of [['desktop', { width: 1100, height: 900 }], ['phone', { width: 390, height: 800 }]]) {
  for (const lang of ['en', 'pl']) {
    const ctx = await browser.newContext({ viewport });
    const page = await ctx.newPage();
    const problems = [];
    page.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') problems.push('console: ' + m.text()); });
    page.on('pageerror', (e) => problems.push('pageerror: ' + e.message));
    const prefix = lang === 'en' ? '' : '/pl';
    for (const [lv, ls] of [['zero', '03-decisions'], ['craftsman', '05-calculator']]) {
      const L = course.find((x) => x.id === lv).lessons.find((x) => x.id === ls);
      const tag = `${label}-${lang}-${lv}-${ls}`;
      await page.goto(`${base}${prefix}/course/${lv}/${ls}/`);
      await page.waitForFunction(() => !document.getElementById('ls-check').disabled, null, { timeout: 30000 });
      if ((await page.inputValue('#pg-src')) !== L.starter) fail(`${tag}: editor does not start with the starter`);
      await shot(page, `${tag}-1-start`);
      // 1. the starter: every check that should fail fails (at least one red), none passes by accident of the page
      await page.click('#ls-check'); await waitDone(page);
      let st = await states(page);
      if (!st.includes('fail') && !st.includes('trap')) fail(`${tag}: starter shows no failing check (${st})`);
      await shot(page, `${tag}-2-wrong`);
      // 2. the solution: all green
      await setCode(page, L.solution);
      await page.click('#ls-check'); await waitDone(page);
      st = await states(page);
      if (!st.every((s) => s === 'pass')) fail(`${tag}: solution not all green (${st})`);
      await shot(page, `${tag}-3-right`);
      // 3. Run shows output
      await page.click('#ls-run');
      await page.waitForFunction(() => !document.getElementById('pg-output').hidden && document.getElementById('pg-out').textContent.length > 0, null, { timeout: 30000 });
    }
    // an endless loop does not hang Check; the other lessons' checks still report (here: all fail or trap, but the page recovers)
    {
      const L = course.find((x) => x.id === 'zero').lessons.find((x) => x.id === '03-decisions');
      await page.goto(`${base}${prefix}/course/zero/03-decisions/`);
      await page.waitForFunction(() => !document.getElementById('ls-check').disabled, null, { timeout: 30000 });
      await setCode(page, L.solution.replace('function sumTo(n: i32): i32 {', 'function sumTo(n: i32): i32 {\n  while (true) {\n  }'));
      await page.click('#ls-check'); await waitDone(page, 90000);
      const st = await states(page);
      if (!(st[0] === 'pass' && st[2] === 'pass' && (st[1] === 'trap'))) fail(`${label}-${lang}: endless loop in one check should be a trap only for it (${st})`);
      await shot(page, `${label}-${lang}-loop`);
      // a compile error is shown with a link to its code page
      await setCode(page, L.solution.replace('return "positive";', 'return 5;'));
      await page.click('#ls-check');
      await page.waitForSelector('#pg-diags li a', { timeout: 30000 });
      const href = await page.getAttribute('#pg-diags li a', 'href');
      if (!/\/reference\/codes\/OXS-[EW]\d{4}\/$/.test(href)) fail(`${label}-${lang}: diagnostic code link ${href}`);
      const r = await page.goto(base + href);
      if (r.status() !== 200) fail(`${label}-${lang}: ${href} -> ${r.status()}`);
      await shot(page, `${label}-${lang}-codepage`);
    }
    if (problems.length) fail(`${label}-${lang}: ${problems.slice(0, 4).join(' | ')}`);
    await ctx.close();
  }
}
await browser.close(); srv.close();
console.log(bad ? `course browser: ${bad} problem(s)` : 'course browser: ok');
process.exit(bad ? 1 : 0);
