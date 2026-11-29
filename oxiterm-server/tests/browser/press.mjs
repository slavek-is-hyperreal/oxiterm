import { launch, ready, BASE } from './lib.mjs';
const gui = process.argv[2] === 'gui'; const q = gui ? '&gui=1' : '';
let fails = 0; const ok = (c, m) => { console.log((c ? 'PASS ' : 'FAIL ') + m); if (!c) fails++; };
const { ctx, page, close } = await launch(412, 915);
await page.addInitScript(() => { window.__sent = []; const s = WebSocket.prototype.send; WebSocket.prototype.send = function (d) { try { window.__sent.push(Array.from(new Uint8Array(d))); } catch (e) {} return s.call(this, d); }; });
const cdp = await ctx.newCDPSession(page);
const T = (type, pts) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: pts });
await ready(page, BASE + '?page=demos/input.thtml' + q);
await page.evaluate(() => { window.__act = []; window.__sent.length = 0; window.addEventListener('touchend', () => window.__act.push(document.activeElement && document.activeElement.id)); });
// slow tap on a field (held 500 ms, no movement): still a tap, keyboard focus inside the gesture
await T('touchStart', [{ x: 200, y: 335 }]); await page.waitForTimeout(500); await T('touchEnd', []); await page.waitForTimeout(400);
ok((await page.evaluate(() => window.__act)).pop() === 'ime-input', 'slow tap (500 ms) on a field focuses #ime-input inside touchend');
// long-press drag wire: press, moves with button 0, release, off-grid move; no wheel
await page.evaluate(() => { window.__sent.length = 0; });
await T('touchStart', [{ x: 200, y: 800 }]); await page.waitForTimeout(450);
for (let i = 1; i <= 6; i++) { await T('touchMove', [{ x: 200 + i * 12, y: 800 + i * 8 }]); await page.waitForTimeout(40); }
await T('touchEnd', []); await page.waitForTimeout(300);
const ev = (await page.evaluate(() => window.__sent)).filter((m) => m[0] === 2 || m[0] === 3).map((m) => m[0] === 2 ? { b: m[5], a: m[6] } : { b: m[9], a: m[10] });
const names = ev.map((e) => `${e.b}/${e.a}`);
ok(names[0] === '0/0' && names.slice(1, -2).length >= 1 && names.slice(1, -2).every((n) => n === '0/2') && names.at(-2) === '0/1' && names.at(-1) === '5/2', 'long-press drag = press, moves(button 0), release, off-grid move: ' + names.join(' '));
ok(!ev.some((e) => e.b === 3 || e.b === 4), 'no wheel events during a long-press drag');
await close(); console.log(fails ? `${fails} FAILED` : 'ALL PASS'); process.exit(fails ? 1 : 0);
