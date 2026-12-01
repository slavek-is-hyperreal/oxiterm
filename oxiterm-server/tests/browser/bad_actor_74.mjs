// BAD ACTOR 7.4 browser checks (shipped client, real server). Not part of `cargo test`.
//   OXI_BASE=http://127.0.0.1:PORT/ PLAYWRIGHT_CORE=... node oxiterm-server/tests/browser/bad_actor_74.mjs
// Uses its own Chromium profile under $TMPDIR (not /tmp). Exit 1 if a finding reproduces.
//   F-05: a long IME commit (insertText of N chars into #ime-input) reaches the field whole.
//   F-03: a mouse button released OUTSIDE the canvas sends a release, so button-less hover moves
//         afterwards cannot keep dragging.
import { createRequire } from 'node:module';
import fs from 'node:fs';
import path from 'node:path';
const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_CORE || (() => { throw new Error('set PLAYWRIGHT_CORE to an installed playwright-core'); })());
const BASE = process.env.OXI_BASE || 'http://127.0.0.1:8187/';
const N = +(process.env.N || 1000);
const tmp = path.join(process.env.TMPDIR || '.', 'ba74-chromium');
let fails = 0;
const ok = (c, m) => { console.log((c ? 'PASS ' : 'FAIL ') + m); if (!c) fails++; };

async function launch(mobile) {
  fs.rmSync(tmp, { recursive: true, force: true });
  const ctx = await chromium.launchPersistentContext(tmp, {
    headless: true, viewport: mobile ? { width: 412, height: 915 } : { width: 1280, height: 800 },
    deviceScaleFactor: mobile ? 2.625 : 1, isMobile: mobile, hasTouch: mobile, args: ['--no-sandbox'] });
  const page = ctx.pages()[0] || await ctx.newPage();
  page.on('pageerror', (e) => console.log('PAGEERROR', e.message));
  // Log every client -> server WS message (tag + bytes) for wire-level assertions.
  await page.addInitScript(() => {
    window.__sent = [];
    const orig = WebSocket.prototype.send;
    WebSocket.prototype.send = function (d) { try { window.__sent.push(Array.from(new Uint8Array(d.buffer || d))); } catch (e) { /* text */ } return orig.call(this, d); };
  });
  return { ctx, page, close: async () => { await ctx.close(); fs.rmSync(tmp, { recursive: true, force: true }); } };
}
async function ready(page, url) {
  await page.goto(url);
  await page.waitForFunction(() => document.getElementById('status-text')?.textContent?.toLowerCase().includes('connected'), null, { timeout: 15000 });
  await page.waitForTimeout(800);
}
const textboxes = (page) => page.evaluate(() => Array.from(document.querySelectorAll('#a11y-layer [role=textbox]')).map((e) => {
  const r = e.getBoundingClientRect();
  return { x: r.left + r.width / 2, y: r.top + r.height / 2, w: r.width, h: r.height, html: e.outerHTML.slice(0, 4000), text: e.getAttribute('aria-valuetext') ?? e.textContent };
}));

// ---- F-05: long IME commit (GUI mode, phone: the ARIA mirror carries the field value) ----
{
  const { page, close } = await launch(true);
  await ready(page, BASE + '?page=demos/input.thtml&gui=1');
  const tb = await textboxes(page);
  ok(tb.length > 0, `input page has text fields (${tb.length})`);
  if (tb.length) {
    await page.touchscreen.tap(tb[0].x, tb[0].y); await page.waitForTimeout(600);
    const active = await page.evaluate(() => document.activeElement?.id);
    ok(active === 'ime-input', 'tap on the field focuses the IME bridge (' + active + ')');
    const text = Array.from({ length: N }, (_, i) => String.fromCharCode(97 + (i % 26))).join('');
    await page.evaluate(() => { window.__sent.length = 0; });
    await page.keyboard.insertText(text);
    await page.waitForTimeout(2500);
    const sentCommits = await page.evaluate(() => window.__sent.filter((m) => m[0] === 4).length);
    const sentKeys = await page.evaluate(() => window.__sent.filter((m) => m[0] === 1).length);
    ok(sentCommits === 1 && sentKeys === 0, `client sent one 0x04 commit frame instead of per-char 0x01 (commits=${sentCommits}, keys=${sentKeys})`);
    const after = await textboxes(page);
    const html = after[0]?.html || '';
    const m = html.match(/[a-z]{20,}/g) || [];
    const longest = m.reduce((a, b) => (b.length > a.length ? b : a), '');
    let k = 0; while (k < longest.length && longest[k] === text[k]) k++;
    console.log(`field value now ${longest.length} of ${N} chars, first difference at index ${k}`);
    ok(longest === text, `F-05: the field holds the whole ${N}-char commit (has ${longest.length})`);
  }
  await close();
}

// ---- F-03: release outside the canvas (desktop mouse, both modes) ----
for (const gui of [false, true]) {
  const { page, close } = await launch(false);
  await ready(page, BASE + '?page=demos/showcase.thtml' + (gui ? '&gui=1' : ''));
  const c = await page.evaluate(() => { const r = document.getElementById('terminal-canvas').getBoundingClientRect(); return { l: r.left, t: r.top, w: r.width, h: r.height }; });
  // Press inside the canvas, drag out of it (above the canvas), release outside, then hover back in.
  const x0 = c.l + c.w / 2, y0 = c.t + 40;
  await page.mouse.move(x0, y0); await page.waitForTimeout(100);
  await page.mouse.down(); await page.waitForTimeout(100);
  await page.evaluate(() => { window.__sent.length = 0; });
  await page.mouse.move(x0, c.t - 20 > 0 ? c.t - 20 : 2, { steps: 5 });
  await page.mouse.move(c.l + c.w + 50 < 1280 ? c.l + c.w + 50 : 1279, 5, { steps: 5 });
  await page.mouse.up();
  await page.waitForTimeout(100);
  await page.mouse.move(x0 + 100, y0 + 80, { steps: 10 }); await page.waitForTimeout(300);
  const sent = await page.evaluate(() => window.__sent);
  const ptr = sent.filter((m) => m[0] === 2 || m[0] === 3);
  const action = (m) => (m[0] === 2 ? m[6] : m[10]);
  const button = (m) => (m[0] === 2 ? m[5] : m[9]);
  const releases = ptr.filter((m) => action(m) === 1).length;
  const bareMoves = ptr.filter((m) => action(m) === 2 && button(m) === 5).length;
  console.log(`${gui ? 'gui' : 'cell'}: after the outside release: ${releases} release(s), ${bareMoves} button-less move(s)`);
  ok(releases > 0 || bareMoves === 0, `F-03 ${gui ? 'gui' : 'cell'}: a release reaches the server before button-less moves (releases ${releases}, bare moves ${bareMoves})`);
  await close();
}
console.log(fails ? `${fails} FAILED` : 'all passed');
process.exit(fails ? 1 : 0);
