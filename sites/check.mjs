#!/usr/bin/env node
// CI-ready checks for the three static sites (run after build.sh):
//  1. i18n parity: every language file has exactly the keys of en.json
//  2. every internal link / asset / anchor in dist/**/*.html resolves; every THTML page referenced
//     (app links, event-htmx navigation) exists in app/pages.json
//  3. light HTML well-formedness (tag nesting, duplicate ids)
//  4. Latin is not published unless SITES_LANGS enables it
//  5. no placeholder text (`[PLACEHOLDER`, `[DO UZUPE`) in any text output unless SITES_ALLOW_PLACEHOLDERS=1
//  6. every `repo:`/`repotree:` link (github .../blob|tree/main/<path>) resolves in this working tree (F5)
//  7. security hygiene of the output: no inline script/style/handlers, no javascript:/data: URLs, no Web Storage,
//     and exactly one (identical) Content-Security-Policy per path in `_headers` (F6, F7, F10), at most one Cache-Control per
//     path, exactly one immutable one for every content-hashed path
// Exit code 1 on any problem. External (http/https) links are not fetched (CI has no network guarantee).
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, '..');
const REPO_URL = 'https://github.com/slavek-is-hyperreal/oxiterm';
// Files that slice 8.D adds to main (root AGENTS.md, docs/oxiscript/llms.txt). The site already links to exactly
// these paths; until 8.D is merged they do not exist in this tree, so they are allowed to be missing.
// TODO(8.D merge): DELETE this allowlist once both files exist on main; the check then enforces them like any other link.
const DIST = process.env.SITES_DIST || path.join(HERE, 'dist');
const SITES = ['home', 'oxiui', 'oxiscript'];
const errors = [];
const err = (m) => errors.push(m);

// 1. i18n parity
const flat = (o, p = '', out = {}) => {
  if (Array.isArray(o)) { out[p + '[]'] = o.length; o.forEach((v, i) => flat(v, `${p}[${i}]`, out)); }
  else if (o && typeof o === 'object') for (const [k, v] of Object.entries(o)) flat(v, p ? `${p}.${k}` : k, out);
  else out[p] = typeof o;
  return out;
};
const en = flat(JSON.parse(fs.readFileSync(path.join(HERE, 'i18n/en.json'), 'utf8')));
for (const l of ['pl', 'la']) {
  const o = flat(JSON.parse(fs.readFileSync(path.join(HERE, `i18n/${l}.json`), 'utf8')));
  for (const k of Object.keys(en)) if (!(k in o)) err(`i18n ${l}: missing ${k}`); else if (o[k] !== en[k]) err(`i18n ${l}: ${k} differs from en (${o[k]} vs ${en[k]})`);
  for (const k of Object.keys(o)) if (!(k in en)) err(`i18n ${l}: extra key ${k}`);
}

const langs = (process.env.SITES_LANGS || 'pl,en').split(',').map((s) => s.trim());
const walk = (d) => fs.readdirSync(d, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(path.join(d, e.name)) : [path.join(d, e.name)]));

const VOID = new Set(['meta', 'link', 'br', 'hr', 'img', 'input', 'source', 'wbr']);
function wellFormed(file, html) {
  const stack = [];
  const ids = new Set();
  const re = /<!--[\s\S]*?-->|<(\/?)([a-zA-Z][a-zA-Z0-9-]*)((?:"[^"]*"|'[^']*'|[^>"'])*)>/g;
  let m;
  const body = html.replace(/<script[\s\S]*?<\/script>/g, '<script></script>').replace(/<pre[\s\S]*?<\/pre>/g, '<pre></pre>');
  while ((m = re.exec(body))) {
    if (m[0].startsWith('<!--')) continue;
    const [, close, tag, attrs] = m;
    const t = tag.toLowerCase();
    if (t === 'doctype') continue;
    if (!close) {
      const id = /\sid="([^"]*)"/.exec(attrs);
      if (id) { if (ids.has(id[1])) err(`${file}: duplicate id ${id[1]}`); ids.add(id[1]); }
      if (!VOID.has(t) && !attrs.trim().endsWith('/')) stack.push(t);
    } else {
      const top = stack.pop();
      if (top !== t) { err(`${file}: </${t}> closes <${top}>`); return ids; }
    }
  }
  if (stack.length) err(`${file}: unclosed <${stack[stack.length - 1]}>`);
  return ids;
}

for (const site of SITES) {
  const root = path.join(DIST, site);
  if (!fs.existsSync(root)) { err(`dist/${site} missing: run sites/build.sh`); continue; }
  const files = walk(root);
  const rel = (f) => '/' + path.relative(root, f).split(path.sep).join('/');
  const exists = new Set(files.map(rel));
  const pagesFile = path.join(root, 'app/pages.json');
  const pages = fs.existsSync(pagesFile) ? JSON.parse(fs.readFileSync(pagesFile, 'utf8')).pages : {};
  const idsOf = {};
  const htmls = files.filter((f) => f.endsWith('.html'));
  for (const f of htmls) {
    if (rel(f).startsWith('/app/')) continue;
    idsOf[rel(f)] = wellFormed(`${site}${rel(f)}`, fs.readFileSync(f, 'utf8'));
  }
  const resolve = (from, href) => {
    let u = href.split('#')[0].split('?')[0];
    if (!u) return from;
    if (!u.startsWith('/')) u = path.posix.join(path.posix.dirname(from), u);
    if (u.endsWith('/')) u += 'index.html';
    return u;
  };
  for (const f of htmls) {
    const from = rel(f);
    if (from.startsWith('/app/')) continue;
    const html = fs.readFileSync(f, 'utf8');
    for (const m of html.matchAll(/\s(?:href|src)="([^"]*)"/g)) {
      const h = m[1].replace(/&amp;/g, '&');
      if (/^(https?:|mailto:|data:)/.test(h)) continue;
      const target = resolve(from, h);
      if (!exists.has(target)) { err(`${site}${from}: broken link ${h}`); continue; }
      const hash = h.includes('#') ? h.split('#')[1] : '';
      if (hash && idsOf[target] && !idsOf[target].has(hash)) err(`${site}${from}: missing anchor ${h}`);
      if (h.startsWith('/app/') && h.includes('page=')) {
        const p = decodeURIComponent(new URL(h, 'http://x').searchParams.get('page'));
        if (!(p in pages)) err(`${site}${from}: OxiUI page ${p} not in pages.json`);
      }
    }
    for (const m of html.matchAll(/data-iframe-src="([^"]*)"/g)) {
      const p = decodeURIComponent(new URL(m[1].replace(/&amp;/g, '&'), 'http://x').searchParams.get('page'));
      if (!(p in pages)) err(`${site}${from}: demo page ${p} not in pages.json`);
    }
    if (!langs.includes('la') && /hreflang="la"|lang="la"|href="\/la\//.test(html)) err(`${site}${from}: Latin leaked into a build without la`);
  }
  // THTML navigation targets
  for (const [name, text] of Object.entries(pages)) {
    for (const m of text.matchAll(/event-htmx="([^"]+)"/g)) {
      for (const a of m[1].split(/[;,]/)) {
        if (!a.endsWith('.thtml')) continue;
        const target = path.posix.normalize(path.posix.join(path.posix.dirname(name), a));
        if (!(target in pages)) err(`${site} app page ${name}: navigates to missing ${a}`);
      }
    }
    if (!langs.includes('la') && name.startsWith('la/')) err(`${site}: Latin THTML page ${name} published`);
  }
  if (!langs.includes('la') && files.some((f) => rel(f).startsWith('/la/'))) err(`${site}: /la/ exists in the build`);
  const sm = fs.readFileSync(path.join(root, 'sitemap.xml'), 'utf8');
  if (!langs.includes('la') && /\/la\//.test(sm)) err(`${site}: sitemap lists Latin`);
  console.log(`${site}: ${htmls.length} html files, ${Object.keys(pages).length} OxiUI pages checked`);
}

// 5-7. whole-output scans
const TEXT_EXT = new Set(['.html', '.json', '.xml', '.txt', '.js', '.css', '.thtml', '']);
const allowPlaceholders = process.env.SITES_ALLOW_PLACEHOLDERS === '1';
const globToRe = (g) => new RegExp('^' + g.replace(/[.+?^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*') + '$');
for (const site of SITES) {
  const root = path.join(DIST, site);
  if (!fs.existsSync(root)) continue;
  const files = walk(root);
  const rel = (f) => '/' + path.relative(root, f).split(path.sep).join('/');
  const seenRepo = new Set();
  for (const f of files) {
    const ext = path.extname(f);
    if (!TEXT_EXT.has(ext)) continue;
    const text = fs.readFileSync(f, 'utf8');
    const where = `${site}${rel(f)}`;
    if (!allowPlaceholders && /\[PLACEHOLDER|\[DO UZUPE/.test(text)) err(`${where}: placeholder text in the output (set SITES_ALLOW_PLACEHOLDERS=1 only for a private preview)`);
    if (/\b(?:local|session)Storage\b|document\.cookie|indexedDB/.test(text.replace(/__wbg_localStorage_[0-9a-f]+/g, '')) || /arg0\.localStorage/.test(text)) err(`${where}: uses browser storage or cookies (the privacy wording says it does not)`);
    for (const m of text.matchAll(new RegExp(REPO_URL.replace(/[.\/]/g, '\\$&') + '/(blob|tree)/main/([^"\'\\\\\\s)#?<>]+)', 'g'))) seenRepo.add(`${m[1]}:${decodeURIComponent(m[2])}`);
    if (ext === '.html') {
      const body = text.replace(/<script type="application\/json"[\s\S]*?<\/script>/g, '').replace(/<pre[\s\S]*?<\/pre>/g, '<pre></pre>');
      if (/<script(?![^>]*\ssrc=)[^>]*>/i.test(body)) err(`${where}: inline <script>`);
      if (/<style[\s>]/i.test(body)) err(`${where}: inline <style>`);
      if (/\sstyle\s*=/i.test(body)) err(`${where}: inline style="" attribute`);
      if (/\son[a-z]+\s*=/i.test(body)) err(`${where}: inline event handler attribute`);
      for (const m of text.matchAll(/\s(?:href|src|action|data-iframe-src)="([^"]*)"/g)) {
        const v = m[1].replace(/&amp;/g, '&').replace(/[\u0000-\u0020]/g, '').toLowerCase();
        if (/^data:image\/svg\+xml/.test(v) || v === 'data:,') continue; // the inline favicons
        const sch = /^([a-z][a-z0-9+.-]*):/.exec(v);
        if (sch && !['http', 'https', 'mailto'].includes(sch[1])) err(`${where}: URL scheme ${sch[1]}: in ${m[1].slice(0, 60)}`);
      }
    }
    if (rel(f) === '/app/pages.json') {
      for (const m of text.matchAll(/open:([^"\s<>]*)/g)) if (!/^(https?:\/\/|mailto:)/i.test(m[1].replace(/\\n|\\t/g, ''))) err(`${where}: open: target ${m[1].slice(0, 60)}`);
    }
  }
  for (const k of seenRepo) {
    const kind = k.slice(0, k.indexOf(":")), p = k.slice(k.indexOf(":") + 1);
    const abs = path.join(REPO, p);
    if (!abs.startsWith(REPO + path.sep)) { err(`${site}: repo link escapes the repository: ${p}`); continue; }
    if (!fs.existsSync(abs)) { err(`${site}: repo link target missing in the working tree: ${kind}/main/${p}`); continue; }
    const isDir = fs.statSync(abs).isDirectory();
    if (kind === 'blob' && isDir) err(`${site}: /blob/main/${p} is a directory (use repotree:)`);
    if (kind === 'tree' && !isDir) err(`${site}: /tree/main/${p} is a file (use repo:)`);
  }
  const playPaths = new Set(langs.map((l) => (l === 'en' ? '/' : `/${l}/`)));
  // _headers: every path must get at most one distinct CSP (rules merge, two policies = their intersection)
  const hf = path.join(root, '_headers');
  if (!fs.existsSync(hf)) { err(`${site}: _headers missing`); continue; }
  const rules = []; let cur = null;
  for (const line of fs.readFileSync(hf, 'utf8').split('\n')) {
    if (!line.trim() || line.startsWith('#')) continue;
    if (!/^\s/.test(line)) { cur = { pattern: line.trim(), h: [] }; rules.push(cur); } else if (cur) cur.h.push(line.trim());
  }
  // Cloudflare Pages allows ONE splat per pattern: a rule such as /app/*/* is not guaranteed to match anything
  for (const r of rules) if ((r.pattern.match(/\*/g) || []).length > 1) err(`${site}: _headers pattern "${r.pattern}" has more than one splat (avoid: matching with several splats is not guaranteed; use one explicit rule per path)`);
  const cspOf = (r) => r.h.filter((h) => /^Content-Security-Policy:/i.test(h)).map((h) => h.replace(/^[^:]+:\s*/, ''));
  for (const f of files) {
    const rp = rel(f);
    const urlPaths = rp.endsWith('/index.html') ? [rp, rp.slice(0, -'index.html'.length)] : [rp];
    for (const u of urlPaths) {
      // Cache-Control: Cloudflare joins the values of every matching rule, so a path may match at most ONE rule that sets it;
      // content-hashed paths must get exactly one, and it must be immutable; nothing else may be immutable.
      const ccs = rules.filter((r) => globToRe(r.pattern).test(u)).flatMap((r) => r.h.filter((h) => /^Cache-Control:/i.test(h)));
      const hashedPath = /^\/(app|play|assets)\/[0-9a-f]{10}\//.test(u);
      if (ccs.length > 1) err(`${site}${u}: ${ccs.length} Cache-Control headers apply (${ccs.map((h) => h.replace(/^[^:]+:\s*/, '')).join(' | ')}); Cloudflare joins them`);
      if (hashedPath && !(ccs.length === 1 && /immutable/.test(ccs[0]) && /max-age=31536000/.test(ccs[0]))) err(`${site}${u}: hashed file without exactly one immutable Cache-Control (${ccs.length ? ccs.join(' | ') : 'none'})`);
      if (!hashedPath && ccs.some((h) => /immutable/.test(h))) err(`${site}${u}: unhashed path is marked immutable`);
      const pols = new Set(rules.filter((r) => globToRe(r.pattern).test(u)).flatMap(cspOf));
      if (pols.size > 1) err(`${site}${u}: ${pols.size} different Content-Security-Policy headers apply (they would be intersected)`);
      if (rp.endsWith('.html') && pols.size === 0 && u === urlPaths[urlPaths.length - 1]) err(`${site}${u}: no Content-Security-Policy applies`);
      for (const pol of pols) {
        if (/'unsafe-inline'|'unsafe-eval'|\*(?=[ ;]|$)/.test(pol.replace(/\*\.[a-z]/g, ''))) err(`${site}${u}: CSP is not strict: ${pol}`);
        if (/wasm-unsafe-eval/.test(pol) && !(rp.startsWith('/app/') || (site === 'oxiscript' && playPaths.has(u)) || (site === 'oxiscript' && /^\/assets\/[0-9a-f]{10}\/runner-worker\.js$/.test(rp)))) err(`${site}${u}: CSP allows wasm but the page does not need it`);
      }
    }
  }
}

// 8. the dev blog (8.Blog, D-22): the author rules hold for the sources, and the output is complete and well formed
{
  const blog = await import('./blog/blog.mjs');
  const fixtures = path.join(HERE, 'test/blog-fixtures');
  // exactly the two allowed authors
  const allowed = Object.keys(blog.CONFIG.authors).sort();
  if (JSON.stringify(allowed) !== JSON.stringify(['Claude (Opus), lead agent', 'Sławek Majcher'].sort())) err(`blog: the author allow-list must be exactly the lead agent and the owner, found ${JSON.stringify(allowed)}`);
  // an unsigned post and an unknown author must fail the loader (the build runs the same loader)
  for (const [dir, re] of [['unsigned', /unsigned post/], ['unknown-author', /unknown author "Mallory"/]]) {
    try { blog.loadPosts(path.join(fixtures, dir)); err(`blog: fixture ${dir} was accepted (it must fail)`); } catch (e) { if (!re.test(e.message)) err(`blog: fixture ${dir} failed for the wrong reason: ${e.message}`); }
  }
  try { if (blog.loadPosts(path.join(fixtures, 'onelang')).length !== 2) err('blog: the one-language fixtures did not load'); } catch (e) { err(`blog: one-language fixtures rejected: ${e.message}`); }
  // the real posts load, and every output page matches them
  const posts = blog.loadPosts();
  const root = path.join(DIST, 'oxiscript');
  const read = (p) => (fs.existsSync(path.join(root, p)) ? fs.readFileSync(path.join(root, p), 'utf8') : null);
  const pageUrl = (lang, id) => (lang === 'en' ? '/' : `/${lang}/`) + id + '/';
  const htmlOf = (u) => read(u.slice(1) + 'index.html');
  // a small XML well-formedness check for the feeds (Node has no XML parser): tag stack, five named entities + numeric references only
  const xmlProblem = (xml) => {
    if (!/^<\?xml version="1\.0" encoding="utf-8"\?>\n<feed xmlns="http:\/\/www\.w3\.org\/2005\/Atom"/.test(xml)) return 'not an Atom feed root';
    if (/[\u0000-\u0008\u000B\u000C\u000E-\u001F]/.test(xml)) return 'control character';
    const stack = [];
    const re = /<(\/?)([A-Za-z][\w:.-]*)((?:\s+[\w:.-]+="[^"<]*")*)\s*(\/?)>|<\?xml[^>]*\?>|[^<]+|</g;
    let m, text = '';
    while ((m = re.exec(xml))) {
      if (m[0] === '<') return 'stray <';
      if (m[2] === undefined) { if (!m[0].startsWith('<?')) text += m[0]; continue; }
      if (m[1]) { if (stack.pop() !== m[2]) return `</${m[2]}> closes the wrong element`; } else if (!m[4]) stack.push(m[2]);
      for (const a of m[3].matchAll(/="([^"]*)"/g)) text += a[1];
    }
    if (stack.length) return `unclosed <${stack[stack.length - 1]}>`;
    for (const e of text.matchAll(/&([^;\s]*);?/g)) if (!/^&(amp|lt|gt|quot|apos|#\d+|#x[0-9a-fA-F]+);$/.test(e[0])) return `bad entity ${e[0]}`;
    for (const t of ['id', 'title', 'updated', 'author']) if (!xml.includes(`<${t}>`)) return `missing <${t}>`;
    return '';
  };
  if (fs.existsSync(root)) {
    const feedXml = {};
    for (const lang of langs) {
      const idx = pageUrl(lang, 'blog');
      const feedUrl = idx + 'feed.xml';
      const xml = read(feedUrl.slice(1));
      if (!xml) { err(`oxiscript${feedUrl}: feed missing`); } else {
        const pr = xmlProblem(xml);
        if (pr) err(`oxiscript${feedUrl}: ${pr}`);
        feedXml[lang] = xml;
        if (!(htmlOf(idx) || '').includes(`type="application/atom+xml"`)) err(`oxiscript${idx}: no feed <link rel="alternate">`);
      }
      // every index page (/blog/, /blog/page/N/): collect the links
      const linked = new Set(); let allIdx = '';
      for (let n = 1, more = true; more; n++) {
        const u = n === 1 ? idx : `${idx}page/${n}/`;
        const h = htmlOf(u);
        if (h === null) { if (n === 1) err(`oxiscript${u}: blog index missing`); break; }
        allIdx += h;
        for (const m of h.matchAll(/<h2 class="post-title"><a href="([^"]+)"/g)) linked.add(m[1]);
        more = h.includes(`href="${idx}page/${n + 1}/"`);
        if (n > 50) { err('blog: runaway pagination'); break; }
      }
      for (const p of posts) {
        const vl = p.text[lang] ? lang : p.text.en ? 'en' : 'pl';
        const u = pageUrl(vl, `blog/${p.slug}`);
        if (!linked.has(u)) err(`oxiscript${idx}: post ${p.slug} is not linked from the index (expected ${u})`);
        if (posts.indexOf(p) < blog.CONFIG.feedEntries && !(feedXml[lang] || '').includes(`:${lang}/${p.slug}</id>`)) err(`oxiscript${feedUrl}: post ${p.slug} missing from the feed`);
        if (!p.text[lang] && !/<p class="note">\((only in|tylko po|solum|available|dostępne|praesto)/.test(allIdx)) err(`oxiscript${idx}: ${p.slug} exists in one language but the index shows no note`);
      }
    }
    for (const p of posts) {
      for (const lang of langs) {
        const u = pageUrl(lang, `blog/${p.slug}`);
        const h = htmlOf(u);
        if (!p.text[lang]) { if (h !== null) err(`oxiscript${u}: page exists without a ${lang} source`); continue; }
        if (h === null) { err(`oxiscript${u}: post page missing`); continue; }
        const v = p.text[lang];
        if (!new RegExp(`<time datetime="${v.date}">`).test(h)) err(`oxiscript${u}: no <time datetime="${v.date}">`);
        const a = /data-author="([^"]*)"/.exec(h);
        const authorName = a && a[1].replace(/&quot;/g, '"').replace(/&amp;/g, '&');
        if (!authorName || !blog.CONFIG.authors[authorName]) err(`oxiscript${u}: rendered author ${JSON.stringify(authorName)} is not on the allow-list`);
        else if (authorName !== v.author) err(`oxiscript${u}: rendered author differs from the source`);
        if (v.ai !== /class="ai-note"/.test(h)) err(`oxiscript${u}: the AI-written note ${v.ai ? 'is missing' : 'is shown for a human author'}`);
        if (/<(?:script|link|img|iframe)\b[^>]*\s(?:src|href)="https?:\/\/(?!oxiscript\.slavekm\.pl)/.test(h.replace(/<a\b[^>]*>/g, ''))) err(`oxiscript${u}: loads an external resource`);
      }
    }
    // headers: one rule per blog directory, and it matches the index, the posts and the feed
    const hdr = read('_headers') || '';
    for (const lang of langs) {
      const splat = pageUrl(lang, 'blog') + '*';
      if (hdr.split('\n').filter((l) => l === splat).length !== 1) err(`oxiscript _headers: expected exactly one rule "${splat}"`);
    }
  }
}

if (errors.length) {
  console.error(`\n${errors.length} problem(s):`);
  for (const e of errors.slice(0, 80)) console.error('  ' + e);
  process.exit(1);
}
console.log('sites check: ok');
