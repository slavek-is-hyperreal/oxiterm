// GUI mode: every ARIA-mirror element must lie inside the canvas on every mobile page (grid clipping check).
import { launch, ready, BASE } from './lib.mjs';
import fs from 'node:fs'; import path from 'node:path';
const W = +(process.argv[2] || 360), H = +(process.argv[3] || 800);
const ex = path.resolve(path.dirname(new URL(import.meta.url).pathname), '../../../examples');
const root = process.env.OXI_EXAMPLES || ex;
const pages = [];
(function walk(d, rel) { for (const f of fs.readdirSync(d)) { const p = path.join(d, f); if (fs.statSync(p).isDirectory()) walk(p, rel + f + '/'); else if (f.endsWith('_mobile.thtml')) pages.push(rel + f.replace('_mobile', '')); } })(root, '');
const { page, close } = await launch(W, H, process.env.DPR ? { deviceScaleFactor: +process.env.DPR } : {});
let bad = 0;
for (const pg of pages.sort()) {
  await ready(page, BASE + '?gui=1&page=' + encodeURIComponent(pg));
  await page.waitForTimeout(400);
  const r = await page.evaluate(() => { const c = document.getElementById('terminal-canvas').getBoundingClientRect();
    const els = [...document.querySelectorAll('#a11y-layer *')].filter((e) => e.getBoundingClientRect().width > 0);
    const over = els.filter((e) => e.getBoundingClientRect().right > c.right + 0.75).map((e) => (e.textContent || e.id).slice(0, 24));
    return { n: els.length, over, cols: Math.round(c.width) }; });
  if (r.over.length || !r.n) { bad++; console.log('FAIL', pg, JSON.stringify(r)); } else console.log('ok  ', pg, r.n, 'nodes');
}
await close(); console.log(bad ? `${bad} pages overflow` : 'ALL FIT'); process.exit(bad ? 1 : 0);
