import { launch, ready, info, BASE } from './lib.mjs';
import crypto from 'node:crypto';
const gui = process.argv[2] === 'gui';
const W = +(process.argv[3] || 412), H = +(process.argv[4] || 915);
const q = gui ? '&gui=1' : '';
let fails = 0;
const ok = (c, m) => { console.log((c ? 'PASS ' : 'FAIL ') + m); if (!c) fails++; };
const { page, close } = await launch(W, H);
const hash = async () => crypto.createHash('md5').update(await page.screenshot({ clip: { x: 0, y: 0, width: W, height: H } })).digest('hex');
const pageParam = async () => new URL(await page.evaluate(() => location.href)).searchParams.get('page');
const settle = (ms = 700) => page.waitForTimeout(ms);
const swipe = async (x, y0, y1, steps = 12) => {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y: y0 }] });
  for (let i = 1; i <= steps; i++) await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x, y: y0 + (y1 - y0) * i / steps }] });
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  await cdp.detach();
};
await ready(page, BASE + '?page=index.thtml' + q);
const i0 = await info(page);
ok(i0.sw <= i0.iw, `no horizontal page overflow (scrollWidth ${i0.sw} <= innerWidth ${i0.iw})`);
ok(i0.cw <= i0.iw + 0.5, `canvas fits (${i0.cw.toFixed(1)} <= ${i0.iw})`);
// navigate back and forth twice by taps
// the mobile front page is taller than the phone (owner 2026-11-27): swipe to its end first
{ const cdp = await page.context().newCDPSession(page);
  for (let k = 0; k < 3; k++) {
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: 200, y: 750 }] });
    for (let i = 1; i <= 20; i++) { await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: 200, y: 750 - 25 * i }] }); await page.waitForTimeout(16); }
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }); await settle(400);
  } }
const FEATURES_Y = 512;   // "Features & Demos" button after scrolling to the end (412x915)
await page.touchscreen.tap(202, FEATURES_Y); await settle();
ok((await pageParam()) === 'features.thtml', 'tap Features & Demos -> ' + await pageParam());
const demos = await page.evaluate(() => 0);

// tap Input Demo (3rd item)
await page.touchscreen.tap(200, 448); await settle();
ok((await pageParam()) === 'demos/input.thtml', 'tap Input Demo -> ' + await pageParam());
// the IME textarea must be the active element INSIDE the touch gesture (window touchend runs after the canvas handler)
await page.evaluate(() => { window.__act = []; window.addEventListener('touchend', () => window.__act.push(document.activeElement && document.activeElement.id), false); });
await page.touchscreen.tap(200, 335); await settle(500);   // first input box
const act1 = await page.evaluate(() => window.__act);
ok(act1[act1.length - 1] === 'ime-input', 'tap on an input field focuses #ime-input synchronously (activeElement at touchend: ' + JSON.stringify(act1) + ')');
const ime = await page.evaluate(() => { const e = document.getElementById('ime-input'); const r = e.getBoundingClientRect(); const cs = getComputedStyle(e);
  return { r: [r.left, r.top, r.width, r.height], display: cs.display, vis: cs.visibility, ro: e.readOnly, im: e.inputMode, eh: e.enterKeyHint, vw: innerWidth, vh: innerHeight }; });
ok(ime.r[2] >= 1 && ime.r[3] >= 1 && ime.display !== 'none' && ime.vis !== 'hidden' && !ime.ro && ime.im === 'text' && ime.r[0] >= 0 && ime.r[1] >= 0 && ime.r[0] + ime.r[2] <= ime.vw && ime.r[1] + ime.r[3] <= ime.vh, 'IME textarea focusable and inside the viewport ' + JSON.stringify(ime));
// type through the IME bridge and see the page state change ("Typed:" text) -> proves the keys arrive
const beforeType = await hash();
await page.keyboard.insertText('ab'); await settle(500);
const afterType = await hash();
ok(afterType !== beforeType, 'text typed through the IME bridge reaches the page (frame changed)');
// tap elsewhere (the title area, no field) closes the IME
await page.touchscreen.tap(60, 130); await settle(300);
const act2 = await page.evaluate(() => window.__act);
ok(act2[act2.length - 1] !== 'ime-input', 'tap outside any field blurs the IME (activeElement: ' + act2[act2.length - 1] + ')');
// ...and it stays closed: later frames still mark the field focused on the server, they must not refocus it
// (owner phone test 2026-11-27: the keyboard came back after a tap beside the field, depending on timing)
// closing the keyboard resizes the viewport: the server re-lays the page and the focused field moves
const vp0 = page.viewportSize();
await page.setViewportSize({ width: vp0.width, height: Math.round(vp0.height * 0.6) }); await settle(800);
await page.setViewportSize(vp0); await settle(1500);
const act3 = await page.evaluate(() => document.activeElement?.id);
ok(act3 !== 'ime-input', 'the IME stays closed after later frames (activeElement: ' + act3 + ')');
// a tap on the field again opens the keyboard again (inputmode back to "text")
await page.touchscreen.tap(200, 335); await settle(500);
const re = await page.evaluate(() => [document.activeElement?.id, document.getElementById('ime-input').inputMode]);
ok(re[0] === 'ime-input' && re[1] === 'text', 'a second tap on the field refocuses the IME with inputmode text (' + JSON.stringify(re) + ')');
await page.touchscreen.tap(60, 130); await settle(300);
// tap Back, then forward, twice
const seen = [];
for (let k = 0; k < 2; k++) {
  if (gui) { const b = await page.evaluate(() => { const e = [...document.querySelectorAll('#a11y-layer button')].find((x) => /back/i.test(x.textContent)); const r = e.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; }); await page.touchscreen.tap(b[0], b[1]); }
  else await page.touchscreen.tap(325, 145);
  await settle();       // "< Back"
  seen.push(await pageParam());
  await page.touchscreen.tap(200, 448); await settle();       // Input Demo again
  seen.push(await pageParam());
}
ok(seen.every((p) => p && !p.includes('..')), 'page= never contains .. after navigating back and forth twice: ' + JSON.stringify(seen));
ok(seen[0] === 'features.thtml' && seen[1] === 'demos/input.thtml', 'page= values are the clean ids');
// browser back/forward (popstate) also resolves from the app root
await page.goBack(); await settle(900);
const bp = await pageParam();
ok(bp && !bp.includes('..'), 'history.back page= clean: ' + bp);
const i1 = await info(page);
ok(i1.sw <= i1.iw, `no horizontal overflow on a demo page (scrollWidth ${i1.sw} <= ${i1.iw})`);
await page.screenshot({ path: `${process.env.SCRATCH || process.env.TMPDIR || "/tmp"}/mobile-fix/pw/e2e_end_${gui?'gui':'cell'}.png` });
await close();
console.log(fails ? `${fails} FAILED` : 'ALL PASS');
process.exit(fails ? 1 : 0);
