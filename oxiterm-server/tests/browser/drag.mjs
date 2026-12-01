import { launch, ready, BASE } from './lib.mjs';
import crypto from 'node:crypto';
const gui = process.argv[2] === 'gui'; const q = gui ? '&gui=1' : '';
const shotOnly = process.argv[3] === 'shot';
const { ctx, page, close } = await launch(1100, 760, { isMobile: false, hasTouch: false, deviceScaleFactor: 1, userAgent: undefined });
await ready(page, BASE + '?page=demos/showcase.thtml' + q);
const canvasShot = async (n) => { const b = await page.locator('#terminal-canvas').screenshot(); require_fs.writeFileSync(`${process.env.SCRATCH || process.env.TMPDIR || "/tmp"}/mobile-fix/pw/${n}.png`, b); return b; };
import fs from 'node:fs'; const require_fs = fs;
const hash = (b) => crypto.createHash('md5').update(b).digest('hex');
const b0 = await canvasShot(`drag0_${gui?'gui':'cell'}`);
if (shotOnly) { await close(); process.exit(0); }
const r = await page.evaluate(() => { const c = document.getElementById('terminal-canvas').getBoundingClientRect(); return [c.left, c.top, c.width, c.height]; });
const hx = r[0] + (+process.argv[4]), hy = r[1] + (+process.argv[5]);
await page.mouse.move(hx, hy); await page.mouse.down();
let x = hx, y = hy;
for (let i = 0; i < 60; i++) { x += (i % 7 < 4 ? 1 : -1) * (1 + (i % 3)) * 9.6; y += (i % 5 < 3 ? 1 : -1) * (i % 2) * 20; await page.mouse.move(x, y); if (process.env.DELAY) await page.waitForTimeout(+process.env.DELAY); }
if (process.env.FINAL) { x += +process.env.FINAL * 9.6; await page.mouse.move(x, y); }
await page.mouse.up(); await page.waitForTimeout(800);
const b1 = await canvasShot(`drag1_${gui?'gui':'cell'}`);
await page.setViewportSize({ width: 900, height: 700 }); await page.waitForTimeout(800); await page.setViewportSize({ width: 1100, height: 760 }); await page.waitForTimeout(1200);
const b2 = await canvasShot(`drag2_${gui?'gui':'cell'}`);
console.log(gui ? 'gui' : 'cell', 'live == fresh full frame:', hash(b1) === hash(b2), 'moved:', hash(b0) !== hash(b1));
await close();
