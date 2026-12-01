// 8.Blog: posts that exist in one language only. Builds the three sites into a scratch dir with the fixture blog
// (sites/test/blog-fixtures/onelang: an owner post in Polish only, a lead post in English only) and runs sites/check.mjs on it:
// no broken link, no page without a source, and the other language's index shows the "(only in ...)" note.
// Also: the build must FAIL for the unsigned and the unknown-author fixtures.
//   node sites/test/blog_onelang.mjs   (needs the same wasm bundles as sites/build.mjs; never writes sites/dist)
import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path'; import { spawnSync } from 'node:child_process'; import { fileURLToPath } from 'node:url';
const SITES = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const FIX = path.join(SITES, 'test/blog-fixtures');
const tmp = fs.mkdtempSync(path.join(process.env.TMPDIR || os.tmpdir(), 'oxi-blog-'));
let bad = 0;
const ok = (c, m) => { console.log((c ? 'ok   ' : 'FAIL ') + m); if (!c) bad++; };
const run = (script, env) => spawnSync('node', [path.join(SITES, script)], { env: { ...process.env, SITES_DIST: path.join(tmp, 'dist'), ...env }, encoding: 'utf8' });

for (const [dir, re] of [['unsigned', /unsigned post/], ['unknown-author', /unknown author/]]) {
  const r = run('build.mjs', { SITES_BLOG_DIR: path.join(FIX, dir) });
  ok(r.status !== 0 && re.test(r.stderr + r.stdout), `build fails for the ${dir} fixture`);
}
const b = run('build.mjs', { SITES_BLOG_DIR: path.join(FIX, 'onelang'), SITES_BLOG_PER_PAGE: '1' });
ok(b.status === 0, 'build with one-language posts succeeds');
if (b.status !== 0) console.log((b.stderr || b.stdout).slice(0, 600));
const dist = path.join(tmp, 'dist/oxiscript');
const has = (p) => fs.existsSync(path.join(dist, p));
ok(has('pl/blog/2026-01-03-owner-polish-only/index.html') && !has('blog/2026-01-03-owner-polish-only/index.html'), 'Polish-only post: Polish page only');
ok(has('blog/2026-01-04-english-only/index.html') && !has('pl/blog/2026-01-04-english-only/index.html'), 'English-only post: English page only');
const rd = (p) => (has(p) ? fs.readFileSync(path.join(dist, p), 'utf8') : '');
const enIdx = rd('blog/index.html') + rd('blog/page/2/index.html'); // per page 1: two index pages
const plIdx = rd('pl/blog/index.html') + rd('pl/blog/page/2/index.html');
ok(has('blog/page/2/index.html') && has('pl/blog/page/2/index.html'), 'pagination: page 2 exists in both languages');
ok(/\(only in Polish\)/.test(enIdx) && /href="\/pl\/blog\/2026-01-03-owner-polish-only\/"/.test(enIdx), 'English index lists the Polish-only post with a note and the Polish URL');
ok(/\(tylko po angielsku\)/.test(plIdx) && /href="\/blog\/2026-01-04-english-only\/"/.test(plIdx), 'Polish index lists the English-only post with a note and the English URL');
const post = has('blog/2026-01-04-english-only/index.html') ? fs.readFileSync(path.join(dist, 'blog/2026-01-04-english-only/index.html'), 'utf8') : '';
ok(!/hreflang="pl" href=/.test(post) && /href="\/pl\/blog\/"[^>]*hreflang="pl"/.test(post), 'English-only post: no Polish alternate, the switcher points to the Polish index');
const plOnly = rd('pl/blog/2026-01-03-owner-polish-only/index.html');
ok(plOnly && !/href="https:\/\/[^"]*\/blog\/2026-01-03-owner-polish-only\/"[^>]*>/.test(plOnly.replace(/<link rel="canonical"[^>]*>/, '').replace(/<link rel="alternate" hreflang="(pl|x-default)"[^>]*>/g, '').replace(/ hreflang="pl"[^>]*>/g, '>')) && !/hreflang="en" href/.test(plOnly) && /hreflang="x-default" href="https:\/\/[^"]*\/pl\/blog\/2026-01-03/.test(plOnly), 'Polish-only post: x-default points to the Polish page, no English alternate');
const c = run('check.mjs', { SITES_BLOG_DIR: path.join(FIX, 'onelang'), SITES_BLOG_PER_PAGE: '1' });
ok(c.status === 0 && /sites check: ok/.test(c.stdout), 'sites/check.mjs passes on the one-language blog');
if (c.status !== 0) console.log((c.stderr || c.stdout).slice(0, 800));
fs.rmSync(tmp, { recursive: true, force: true });
process.exit(bad ? 1 : 0);
