import { createRequire } from 'node:module';
import fs from 'node:fs';
// Playwright is not a repo dependency: point PLAYWRIGHT_CORE at an installed playwright-core.
const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_CORE || '/vectorlegis_ssd_pool/żyćko/olx-mcp/node_modules/playwright-core');
export async function launch(w = 412, h = 915, extra = {}) {
  fs.rmSync('/tmp/oxi-mob', { recursive: true, force: true });
  const ctx = await chromium.launchPersistentContext('/tmp/oxi-mob', {
    headless: true, viewport: { width: w, height: h }, deviceScaleFactor: 2.625, isMobile: true, hasTouch: true,
    userAgent: 'Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130 Mobile Safari/537.36',
    args: ['--no-sandbox'], ...extra });
  const page = ctx.pages()[0] || await ctx.newPage();
  page.on('pageerror', (e) => console.log('PAGEERROR', e.message));
  return { ctx, page, close: async () => { await ctx.close(); fs.rmSync('/tmp/oxi-mob', { recursive: true, force: true }); } };
}
export const BASE = process.env.OXI_BASE || 'http://127.0.0.1:8187/';
export async function ready(page, url) {
  await page.goto(url);
  await page.waitForFunction(() => document.getElementById('status-text')?.textContent?.toLowerCase().includes('connected'), null, { timeout: 15000 });
  await page.waitForTimeout(800);
}
export const info = (page) => page.evaluate(() => {
  const c = document.getElementById('terminal-canvas');
  const r = c.getBoundingClientRect();
  return { iw: innerWidth, sw: document.documentElement.scrollWidth, cw: r.width, ch: r.height, left: r.left, top: r.top, url: location.search, active: document.activeElement?.id };
});
