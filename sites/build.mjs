#!/usr/bin/env node
// Static site generator for slavekm.pl, oxiui.slavekm.pl and oxiscript.slavekm.pl (slice 8.W).
// No dependencies. Usage: node sites/build.mjs   (called by sites/build.sh, which builds the wasm first)
//
// Inputs
//   sites/i18n/<lang>.json      all strings, one file per language (en = source of truth, pl, la)
//   sites/shared, sites/<site>  css/js/assets
//   docs/roadmap/oxiui.md, oxiscript.md   STATUS of every stage + wave log times (parsed, never hand-copied)
//   docs/roadmap/public/{oxiui,oxiscript}.md (English) and public/pl/{oxiui,oxiscript}.md (Polish)   plain-language intro, groups, stage names, descriptions
//     and wave-log text of the roadmap page; the Polish site uses public/pl/, other languages fall back to English. The build fails if the two
//     files of a site do not describe exactly the same stages in the same groups.
//                 Every stage of a status table MUST have a row there (the build fails otherwise); stale rows only warn.
//   examples/demos/*.thtml      gallery pages;  sites/oxiscript/examples/*.oxs  playground + tour code
// Environment
//   OXI_LOCAL_PKG  dir with oxiterm_local.js / _bg.wasm   (7.1 local-mode bundle)
//   OXI_PLAY_PKG   dir with oxiscript_playground.js / _bg.wasm
//   ORIGIN_HOME / ORIGIN_OXIUI / ORIGIN_OXISCRIPT  override the public origins (preview uses localhost)
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { showcaseBody } from './showcase-thtml.mjs';
import { asciiHtml } from './shared/brand/oxi-ascii.mjs';
import { buildCourse, courseIndexHtml, referenceIndexHtml } from './course/pages.mjs';
import { buildBlog, loadPosts, versionOf } from './blog/blog.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, '..');
const DIST = process.env.SITES_DIST || path.join(HERE, 'dist'); // SITES_DIST / SITES_I18N_DIR: test hooks (sites/test/pipeline_label.mjs)
// One shared OxiScript version (docs/oxiscript/VERSIONING.md): read from the CLI manifest.
const OXI_VERSION = (fs.readFileSync(path.join(REPO, 'oxiscript/oxiscript-cli/Cargo.toml'), 'utf8').match(/^version = "([^"]+)"/m) || [])[1] || '0';
const ALL_LANGS = ['en', 'pl', 'la']; // la = Latin: draft, written but NOT published until the owner enables it
// Published languages. Default pl,en. Enable Latin later with SITES_LANGS=pl,en,la. `en` is always built (site root).
const LANGS = ALL_LANGS.filter((l) => l === 'en' || (process.env.SITES_LANGS || 'pl,en').split(',').map((x) => x.trim()).includes(l));
const LATIN_ON = LANGS.includes('la');
// Content flags (off by default). `SITES_FLAGS=home.about` publishes the About block on the home page once the
// owner has written it (blocks carry `"flag": "home.about"` in sites/i18n/*.json).
const FLAGS = new Set((process.env.SITES_FLAGS || '').split(',').map((x) => x.trim()).filter(Boolean));
const blockOn = (b) => !b.flag || FLAGS.has(b.flag);
const REPO_URL = 'https://github.com/slavek-is-hyperreal/oxiterm';
const SUPPORT_URL = 'https://buycoffee.to/smajcher';

const read = (p) => fs.readFileSync(p, 'utf8');
const mkdir = (p) => fs.mkdirSync(p, { recursive: true });
const write = (p, s) => { mkdir(path.dirname(p)); fs.writeFileSync(p, s); };
const copy = (a, b) => { mkdir(path.dirname(b)); fs.copyFileSync(a, b); };

const ORIGIN = {
  home: process.env.ORIGIN_HOME || 'https://slavekm.pl',
  oxiui: process.env.ORIGIN_OXIUI || 'https://oxiui.slavekm.pl',
  oxiscript: process.env.ORIGIN_OXISCRIPT || 'https://oxiscript.slavekm.pl',
  // KOVAL's site is built in the KOVAL repository; here it is only linked
  koval: process.env.ORIGIN_KOVAL || 'https://koval.slavekm.pl',
};

const SITES = {
  home: { pages: ['index'] },
  oxiui: { pages: ['index', 'gallery', 'how', 'docs', 'legacy', 'roadmap'] },
  oxiscript: { pages: ['index', 'ts', 'tour', 'course', 'reference', 'blog', 'roadmap'] },
};
// The dev blog (8.Blog): loaded and validated before anything is written, so an unsigned post or an unknown author fails the build.
const BLOG_POSTS = loadPosts();
let blogMade = null; // set by buildSite('oxiscript'): { pages, indexHtml }
const GALLERY = ['counter', 'state', 'input', 'todo', 'styles', 'showcase', 'rive'];
// Identity palette: one JSON shared with sites/test/bad_actor_contrast.mjs (the CSS tokens are checked there too).
const BRAND = JSON.parse(fs.readFileSync(path.join(HERE, 'shared/brand/palette.json'), 'utf8'));
const PALETTE = Object.fromEntries(['home', 'oxiui', 'oxiscript'].map((s) => [s, { ...BRAND.text, ...BRAND[s] }]));
const BRAND_FILES = ['oxi-cell-home.svg', 'oxi-cell-oxiui.svg', 'oxi-cell-oxiscript.svg', 'oxi-axolotl.svg', 'oxi-axolotl-small.svg'];

// ---------------------------------------------------------------- i18n
const I18N = {};
for (const l of ALL_LANGS) I18N[l] = JSON.parse(read(path.join(process.env.SITES_I18N_DIR || path.join(HERE, 'i18n'), `${l}.json`)));
const missing = new Set();
const dig = (o, key) => key.split('.').reduce((a, k) => (a == null ? undefined : a[k]), o);
function T(lang, key) {
  let v = dig(I18N[lang], key);
  if (v === undefined) {
    missing.add(`${lang}:${key}`);
    v = dig(I18N.en, key);
  }
  if (v === undefined) throw new Error(`i18n: key "${key}" missing in en.json`);
  return v;
}
const isDraft = (lang) => I18N[lang].meta.status === 'draft';

// ---------------------------------------------------------------- helpers
const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

const pagePath = (lang, id) => (lang === 'en' ? '/' : `/${lang}/`) + (id === 'index' ? '' : `${id}/`);

/** Resolve a link target: `@site` / `@site:page` (lang aware), http(s), or a site-absolute path. */
function resolveLink(site, lang, href) {
  if (href.startsWith('@')) {
    const [s, p = 'index'] = href.slice(1).split(':');
    if (!SITES[s]) throw new Error(`bad link target ${href}`);
    if (!SITES[s].pages.includes(p)) throw new Error(`bad link page ${href}`);
    return (s === site ? '' : ORIGIN[s]) + pagePath(lang, p);
  }
  if (href.startsWith('repo:')) return `${REPO_URL}/blob/main/${href.slice(5)}`;
  if (href.startsWith('repotree:')) return `${REPO_URL}/tree/main/${href.slice(9)}`;
  return safeUrl(href);
}
/** Only http, https, mailto and relative targets may reach an href or an open: action. Control characters and
 *  whitespace are stripped before the scheme is tested (browsers ignore them inside "java\tscript:"). */
function safeUrl(u) {
  const probe = String(u).replace(/[\u0000-\u0020\u007f-\u009f]/g, '').toLowerCase();
  const scheme = /^([a-z][a-z0-9+.-]*):/.exec(probe);
  if (scheme && !['http', 'https', 'mailto'].includes(scheme[1])) throw new Error(`link scheme not allowed: ${JSON.stringify(u)}`);
  if (probe.startsWith('//')) throw new Error(`protocol-relative link not allowed: ${JSON.stringify(u)}`);
  return u;
}
const isExternal = (u) => /^https?:\/\//.test(u);

/** Tiny inline markup: [text](target), `code`, **bold**. Everything else is escaped. */
function inline(site, lang, s) {
  let out = esc(s);
  out = out.replace(/`([^`]+)`/g, '<code>$1</code>');
  out = out.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
  out = out.replace(/\[([^\]]+)\]\(([^)]+)\)/g, (_, text, href) => {
    const raw = href.replace(/&amp;/g, '&');
    // only web, mail and in-site links: no javascript:, data: or other schemes in content (NEON-02 hardening)
    if (/^[A-Za-z][A-Za-z0-9+.-]*:/.test(raw) && !/^(https?:|mailto:)/i.test(raw)) throw new Error(`link scheme not allowed: ${raw.slice(0, 40)}`);
    const u = resolveLink(site, lang, raw);
    const ext = isExternal(u) && !u.startsWith(ORIGIN[site]);
    return `<a href="${esc(u)}"${ext ? ' rel="noopener"' : ''}>${text}</a>`;
  });
  return out;
}
const plain = (s) => s.replace(/\[([^\]]+)\]\([^)]+\)/g, '$1').replace(/[`*]/g, '');

// ---------------------------------------------------------------- legacy terminals page, generated from docs/archaic.md
/** docs/archaic.md (the single source: status tables per level and transport) as page blocks. Never hand-copied: change the document. */
function archaicPage(lang) {
  const lines = read(path.join(REPO, 'docs/archaic.md')).replace(/\r\n/g, '\n').split('\n');
  const blocks = [{ t: 'note', x: T(lang, 'common.docEnglishOnly') }];
  let title = 'Legacy terminals';
  let lead = '';
  let i = 0;
  const cells = (r) => r.trim().replace(/^\||\|$/g, '').split(/(?<!\\)\|/).map((c) => c.replace(/\\\|/g, '|').trim());
  while (i < lines.length) {
    const l = lines[i];
    let m;
    if (!l.trim()) { i++; continue; }
    if ((m = /^# (.*)$/.exec(l))) { title = m[1]; i++; continue; }
    if ((m = /^(#{2,3}) (.*)$/.exec(l))) { blocks.push({ t: m[1].length === 2 ? 'h2' : 'h3', x: m[2] }); i++; continue; }
    if (/^```/.test(l)) {
      const lang2 = l.replace(/^```\s*/, '').trim() || 'text';
      const code = []; i++;
      while (i < lines.length && !/^```\s*$/.test(lines[i])) code.push(lines[i++]);
      i++;
      blocks.push({ t: 'code', lang: lang2, src: code.join('\n') });
      continue;
    }
    if (/^\|.*\|\s*$/.test(l) && /^\|[\s:|-]+\|?\s*$/.test(lines[i + 1] || '')) {
      const head = cells(l); i += 2;
      const rows = [];
      while (i < lines.length && /^\|.*\|\s*$/.test(lines[i])) rows.push(cells(lines[i++]));
      blocks.push({ t: 'table', head, rows });
      continue;
    }
    if (/^\s*- /.test(l)) {
      const items = [];
      while (i < lines.length && lines[i].trim()) {
        if (/^\s*- /.test(lines[i])) items.push(lines[i].replace(/^\s*- /, '').trim());
        else if (items.length) items[items.length - 1] += ' ' + lines[i].trim();
        i++;
      }
      blocks.push({ t: 'ul', items });
      continue;
    }
    const para = [];
    while (i < lines.length && lines[i].trim() && !/^(#{1,3} |```|\||\s*- )/.test(lines[i])) para.push(lines[i++].trim());
    if (!lead) lead = para.join(' '); else blocks.push({ t: 'p', x: para.join(' ') });
  }
  blocks.push({ t: 'links', items: [{ label: 'docs/archaic.md', href: 'repo:docs/archaic.md' }] });
  const desc = lead.replace(/[`*]/g, '').slice(0, 200);
  return { title: T(lang, 'oxiui.nav.legacy'), h1: title, lead, desc, blocks };
}
/** The page object of `<site>.pages.<id>`: from the i18n files, except generated pages. */
function pageOf(site, lang, id) {
  if (site === 'oxiui' && id === 'legacy') return archaicPage(lang);
  return T(lang, `${site}.pages.${id}`);
}

// ---------------------------------------------------------------- roadmap from docs/roadmap/{oxiui,oxiscript}.md
// Both files carry a table `Stage | Status | Merged` (id in the first cell, status todo/idea/blocked/in-progress/done,
// `date, hash` or an em dash). oxiui.md also has a Done table `Stage | What | ... | Merged` (a row there is done).
// Titles and scopes come from the `#### <id> <title>` headings; the group of a stage is the `### ` heading above it.
// The wave log (measured times) is the `Slice | Implementation` table of oxiscript.md section 11.
function parseTables(md) {
  const lines = md.split('\n');
  const tables = [];
  for (let i = 0; i < lines.length; i++) {
    if (!lines[i].startsWith('|') || !/^\|[\s:|-]+\|?\s*$/.test(lines[i + 1] || '')) continue;
    const cells = (l) => l.trim().replace(/^\||\|$/g, '').split(/(?<!\\)\|/).map((c) => c.replace(/\\\|/g, '|').trim());
    const head = cells(lines[i]);
    const rows = [];
    let j = i + 2;
    while (j < lines.length && lines[j].startsWith('|')) rows.push(cells(lines[j++]));
    tables.push({ head, rows, line: i + 1 });
    i = j;
  }
  return tables;
}
const ABBREV = /(?:\b(?:e\.g|i\.e|etc|vs|cf|incl|approx|resp|no|nr|fig)|\b[A-Za-z])$/i;
/** Cut `s` to at most `n` characters at a sentence end or a word boundary: never after an abbreviation ("e.g. ", "i.e. ",
 *  "etc. ", "vs. ") and never inside an open parenthesis, bracket or backtick pair. */
function shorten(s, n) {
  const t = plain(s).replace(/\s+/g, ' ').trim();
  if (t.length <= n) return t;
  const cut = t.slice(0, n);
  const depthAt = (str) => { let d = 0; for (const c of str) { if (c === '(' || c === '[') d++; else if ((c === ')' || c === ']') && d > 0) d--; } return d; };
  let best = -1;
  for (let i = cut.indexOf('. '); i !== -1; i = cut.indexOf('. ', i + 1)) {
    if (ABBREV.test(cut.slice(0, i))) continue;
    if (depthAt(cut.slice(0, i + 1)) === 0) best = i;
  }
  if (best > n * 0.4) return cut.slice(0, best + 1);
  let out = cut.replace(/\s+\S*$/, '');
  while (depthAt(out) > 0) { // an open parenthesis: back up to before it
    const open = Math.max(out.lastIndexOf('('), out.lastIndexOf('['));
    out = out.slice(0, open).replace(/[\s,;:]+$/, '');
  }
  return out.replace(/[\s,;:(]+$/, '') + ' ...';
}
const ROADMAP_FILES = { oxiui: 'docs/roadmap/oxiui.md', oxiscript: 'docs/roadmap/oxiscript.md' };
const PUBLIC_FILES = { oxiui: 'docs/roadmap/public/oxiui.md', oxiscript: 'docs/roadmap/public/oxiscript.md' };
const PUBLIC_FILES_PL = { oxiui: 'docs/roadmap/public/pl/oxiui.md', oxiscript: 'docs/roadmap/public/pl/oxiscript.md' };
/** Languages that have their own public roadmap text; every other language falls back to the English files. */
const ROADMAP_TEXT_LANGS = ['en', 'pl'];
const roadmapLang = (lang) => (lang === 'pl' ? 'pl' : 'en');
const stripAnchors = (s) => s.replace(/<a id="[^"]*"><\/a>/g, '').trim();
const STAGE_ID = /^(?:U\.[\w-]+|\d[\w.-]*)$/;
/** "8.C Contracts" -> {id:'8.C', title:'Contracts'}; "Terminal baseline" (no id token) -> {id: whole cell, title: ''}. */
function splitStage(cell) {
  const c = stripAnchors(cell);
  const first = c.split(/\s+/)[0];
  return STAGE_ID.test(first) ? { id: first, title: c.slice(first.length).trim() } : { id: c, title: '' };
}
const stateOfStatus = (status) => (/^done\b/.test(status) ? 'done' : /^in[- ](progress|review)\b/.test(status) ? 'active' : 'planned');
const groupState = (stages) => {
  if (stages.length && stages.every((s) => s.state === 'done')) return 'done';
  return stages.some((s) => s.state !== 'planned') ? 'active' : 'planned';
};
/** docs/roadmap/public/<site>.md: the plain-English text of the roadmap page (names, descriptions, groups, intro).
 *  Layout: `## <any title>` sections are intro text (rendered in order); `## Groups` has one `### <name>` per group (a sentence,
 *  then a line `Stages: id, id`); `## Stages` has the table `Stage | Name | Plain description`; `## Wave log` (OxiScript file only)
 *  is the plain explanation shown above the wave table. Status never comes from here. */
function loadPublic(site, lang = 'en') {
  const file = (lang === 'pl' ? PUBLIC_FILES_PL : PUBLIC_FILES)[site];
  const md = read(path.join(REPO, file)).replace(/<!--[\s\S]*?-->/g, '');
  const parts = md.split(/^## /m);
  const lead = parts.shift().replace(/^# .*$/m, '').trim();
  const sections = [];
  const out = { file, lead, sections, groups: [], rows: new Map(), wave: '' };
  for (const part of parts) {
    const nl = part.indexOf('\n');
    const title = part.slice(0, nl).trim();
    const body = part.slice(nl + 1).trim();
    const key = title.toLowerCase();
    if (key === 'groups') {
      for (const g of body.split(/^### /m).slice(1)) {
        const gl = g.indexOf('\n');
        const gbody = g.slice(gl + 1);
        const m = /^Stages:\s*(.+)$/m.exec(gbody);
        if (!m) throw new Error(`roadmap: group "${g.slice(0, gl).trim()}" in ${file} has no "Stages: id, id" line`);
        out.groups.push({ title: g.slice(0, gl).trim(), blurb: gbody.replace(/^Stages:.*$/m, '').trim(), ids: m[1].split(',').map((x) => plain(x).trim()).filter(Boolean) });
      }
    } else if (key === 'stages') {
      const t = parseTables(body).find((x) => x.head[0] === 'Stage' && x.head[1] === 'Name');
      if (!t) throw new Error(`roadmap: table "Stage | Name | Plain description" not found in ${file}`);
      for (const r of t.rows) {
        const id = plain(r[0]).trim();
        if (out.rows.has(id)) throw new Error(`roadmap: stage "${id}" appears twice in ${file}`);
        out.rows.set(id, { name: plain(r[1]), what: plain(r[2] || '') });
      }
    } else if (key === 'wave log') out.wave = body;
    else sections.push({ title, body });
  }
  return out;
}
const PUBLIC = { en: { oxiui: loadPublic('oxiui'), oxiscript: loadPublic('oxiscript') }, pl: { oxiui: loadPublic('oxiui', 'pl'), oxiscript: loadPublic('oxiscript', 'pl') } };
/** The Polish and English public files of a site must describe the same stages in the same groups, so they cannot drift. */
for (const site of ['oxiui', 'oxiscript']) {
  const en = PUBLIC.en[site], pl = PUBLIC.pl[site];
  const problems = [];
  const onlyEn = [...en.rows.keys()].filter((id) => !pl.rows.has(id));
  const onlyPl = [...pl.rows.keys()].filter((id) => !en.rows.has(id));
  if (onlyEn.length) problems.push(`${pl.file} has no row for: ${onlyEn.join(', ')} (present in ${en.file})`);
  if (onlyPl.length) problems.push(`${en.file} has no row for: ${onlyPl.join(', ')} (present in ${pl.file})`);
  const shape = (p) => p.groups.map((g) => g.ids.join(',')).join(' | ');
  if (shape(en) !== shape(pl)) problems.push(`${en.file} and ${pl.file} group the stages differently (same groups, same ids, same order required)`);
  if (!!en.wave !== !!pl.wave) problems.push(`${en.file} and ${pl.file}: only one has a "## Wave log" section`);
  if (problems.length) throw new Error(`roadmap (${site}): English and Polish public files differ:\n  ${problems.join('\n  ')}`);
}
/** Wave log slice ids that are not stage ids of the status tables. */
const WAVE_ALIAS = { '8.D': '8.D0', '8.W': '8.W1' };
/** "~45 min", "31 min (+3 min ...)", "~1 h incl. ..." -> {approx, value:'45 min'}; anything else (not logged ...) -> null. */
function duration(cell) {
  const m = /^(~?)\s*(\d+(?:[.,]\d+)?)\s*(min|h)\b/.exec(plain(cell).trim());
  return m ? { approx: m[1] === '~', value: `${m[2]} ${m[3]}` } : null;
}
function roadmapData(site, rl) {
  const file = ROADMAP_FILES[site];
  const pub = PUBLIC[rl][site];
  const md = read(path.join(REPO, file));
  const tables = parseTables(md);
  const status = tables.find((t) => t.head[0] === 'Stage' && t.head[1] === 'Status' && t.head[2] === 'Merged');
  if (!status) throw new Error(`roadmap: status table (Stage | Status | Merged) not found in ${file} (format changed?)`);
  // Done rows (`Stage | What | ... | Merged`, oxiui.md section 3) that are not in the status table count as done stages.
  const stages = [];
  const seen = new Set();
  const push = (id, state) => { if (!seen.has(id)) { seen.add(id); stages.push({ id, state }); } };
  for (const t of tables) {
    if (t.head[0] !== 'Stage' || t.head[1] !== 'What' || t.head[t.head.length - 1] !== 'Merged') continue;
    for (const r of t.rows) { const id = splitStage(r[0]).id; if (!status.rows.some((x) => stripAnchors(x[0]) === id)) push(id, 'done'); }
  }
  for (const r of status.rows) push(stripAnchors(r[0]), stateOfStatus(r[1].toLowerCase()));
  // The public file must describe every stage (so the two cannot drift) and place it in exactly one group.
  const problems = [];
  const missing = stages.filter((s) => !pub.rows.has(s.id)).map((s) => s.id);
  if (missing.length) problems.push(`${pub.file} has no row for ${missing.length} stage(s) of ${file}: ${missing.join(', ')}. Add a row "| <id> | <short name> | <1-2 plain sentences> |" to the Stages table and the id to a group.`);
  const grouped = new Map();
  for (const g of pub.groups) for (const id of g.ids) grouped.set(id, (grouped.get(id) || 0) + 1);
  const ungrouped = stages.filter((s) => !grouped.has(s.id) && pub.rows.has(s.id)).map((s) => s.id);
  if (ungrouped.length) problems.push(`${pub.file}: stage(s) in no group: ${ungrouped.join(', ')} (add them to a "Stages:" line under "## Groups")`);
  const twice = [...grouped].filter(([, n]) => n > 1).map(([id]) => id);
  if (twice.length) problems.push(`${pub.file}: stage(s) in more than one group: ${twice.join(', ')}`);
  if (problems.length) throw new Error(`roadmap (${site}):\n  ${problems.join('\n  ')}`);
  const known = new Set(stages.map((s) => s.id));
  for (const id of pub.rows.keys()) if (!known.has(id)) console.warn(`roadmap warning: ${pub.file} describes "${id}", which is not a stage in ${file} (stale row, or a stage without a status row)`);
  for (const id of grouped.keys()) if (!known.has(id)) console.warn(`roadmap warning: ${pub.file}: group lists "${id}", which is not a stage in ${file}`);
  for (const s of stages) { const r = pub.rows.get(s.id); s.name = r.name; s.what = r.what; }
  const groups = pub.groups.map((g) => {
    const list = g.ids.map((id) => stages.find((s) => s.id === id)).filter(Boolean);
    return { title: g.title, blurb: g.blurb, state: groupState(list), count: list.length, done: list.filter((s) => s.state === 'done').length, stages: list };
  }).filter((g) => g.count);
  return { file, publicFile: pub.file, lead: pub.lead, sections: pub.sections, groups, stages };
}
/** The wave log (measured times) is the `Slice | Implementation` table of oxiscript.md section 11 and is shown on both sites.
 *  Names and descriptions come from the public stage rows of either file; times and counts are taken from the table. */
function waveData(rl) {
  const wt = parseTables(read(path.join(REPO, ROADMAP_FILES.oxiscript))).find((t) => t.head[0] === 'Slice' && t.head[1] === 'Implementation');
  if (!wt) throw new Error(`roadmap: wave log table (Slice | Implementation) not found in ${ROADMAP_FILES.oxiscript}`);
  const col = (n) => wt.head.indexOf(n);
  const [ci, cb, cf, cn] = ['Implementation', 'BAD ACTOR', 'Fixes', 'Findings'].map(col);
  if ([ci, cb, cf, cn].some((i) => i < 0)) throw new Error('roadmap: wave log columns changed (need Implementation, BAD ACTOR, Fixes, Findings)');
  const lookup = (id) => PUBLIC[rl].oxiscript.rows.get(id) || PUBLIC[rl].oxiui.rows.get(id);
  const missing = [];
  const rows = wt.rows.map((r) => {
    const raw = plain(r[0]).trim().split(/\s+/)[0];
    const id = WAVE_ALIAS[raw] || raw;
    const d = lookup(id);
    if (!d) { missing.push(raw); return null; }
    const found = /^(\d+)\b/.exec(plain(r[cn]).trim());
    return { id: raw, name: d.name, what: d.what, build: duration(r[ci]), review: duration(r[cb]), fixes: duration(r[cf]), found: found ? Number(found[1]) : null };
  });
  if (missing.length) throw new Error(`roadmap: wave log slice(s) with no description in docs/roadmap/public/*.md: ${missing.join(', ')} (add a stage row, or an alias in WAVE_ALIAS in sites/build.mjs)`);
  return rows;
}
const ROADMAPS_BY = Object.fromEntries(ROADMAP_TEXT_LANGS.map((l) => [l, { oxiui: roadmapData('oxiui', l), oxiscript: roadmapData('oxiscript', l) }]));
const WAVE_BY = Object.fromEntries(ROADMAP_TEXT_LANGS.map((l) => [l, waveData(l)]));
const roadmapOf = (site, lang) => ROADMAPS_BY[roadmapLang(lang)][site];
const waveOf = (lang) => WAVE_BY[roadmapLang(lang)];
const stateLabel = (lang, s) => T(lang, `common.state.${s}`);

// ---------------------------------------------------------------- code blocks
const readExample = (name) => read(path.join(HERE, 'oxiscript/examples', `${name}.oxs`));
const readTs = (name) => read(path.join(HERE, 'oxiscript/ts-compare', `${name}.ts`));
function demoSource(id) {
  return stripBack(read(path.join(REPO, 'examples/demos', `${id}.thtml`)));
}
const RIVE_SAMPLES = ['light_switch.riv', 'juice.riv', 'death_knight.riv', 'off_road_car.riv'];
/** The Rive demo of the repository drives its buttons through App Server actions; the static site has no App Server, so the
 *  copy served here uses the built-in state actions (set/inc) on the same page keys, and points at the same-origin media directory. */
function riveDemoSource(media) {
  let s = demoSource('rive');
  const sub = (a, b) => { if (!s.includes(a)) throw new Error(`rive demo: pattern not found: ${a}`); s = s.split(a).join(b); };
  sub('../assets/rive/', `../${media.dir}/`);
  sub('event-htmx="lamp_on"', 'event-htmx="set:lamp=true"');
  sub('event-htmx="lamp_off"', 'event-htmx="set:lamp=false"');
  sub('event-htmx="knight_go"', 'event-htmx="set:moving=true"');
  sub('event-htmx="knight_stop"', 'event-htmx="set:moving=false"');
  sub('event-htmx="knight_hit"', 'event-htmx="inc:atk"');
  s = s.replace(/[ \t]*<text[^>]*event-htmx="media\.thtml"[^>]*>&lt; Media<\/text>\n?/, ''); // standalone page: no link to the repository's examples index
  sub('Cells and SSH show a toggle; the GUI client plays the real file.', 'The browser plays the real files here; a terminal over SSH shows a toggle instead.');
  return s;
}
/** Gallery pages are served standalone: drop the "< Back" link that points at the examples index. */
function stripBack(src) {
  return src.replace(/[ \t]*<text[^>]*event-htmx="\.\.\/features\.thtml"[^>]*>&lt; Back<\/text>\n?/g, '');
}
const pre = (code, lang) => `<pre class="code" data-lang="${lang}" tabindex="0"><code>${esc(code.replace(/\n+$/, ''))}</code></pre>`;


// ---------------------------------------------------------------- pipeline diagram (how-it-works)
/** Inline SVG in two layouts (wide: left to right; tall: top to bottom), toggled by a media query in site.css.d/oxiui.css.
 * Labels come from i18n oxiui.pipeline.*; "|" in a label starts a new line. No style attributes: classes only (strict CSP).
 * Each SVG has its own id prefix (dgw / dgt): the page check forbids duplicate ids. */
function pipelineSvg(lang) {
  const P = (k) => T(lang, 'oxiui.pipeline.' + k);
  const lines = (x, y, str, cls, dy, anchor) => '<text class="' + cls + '" text-anchor="' + anchor + '" x="' + x + '" y="' + y + '">' + String(str).split('|').map((l, i) => '<tspan x="' + x + '"' + (i ? ' dy="' + dy + '"' : '') + '>' + esc(l) + '</tspan>').join('') + '</text>';
  const box = (x, y, w, h, cls) => '<rect class="dg-box ' + cls + '" x="' + x + '" y="' + y + '" width="' + w + '" height="' + h + '" rx="8"/>';
  const edge = (id, d, kind, ends) => '<path class="dg-edge dg-' + kind + '" d="' + d + '"' + (ends.includes('s') ? ' marker-start="url(#' + id + kind + ')"' : '') + (ends.includes('e') ? ' marker-end="url(#' + id + kind + ')"' : '') + '/>';
  const mk = (id, kind) => '<marker id="' + id + kind + '" class="dg-mk-' + kind + '" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0 0 L10 5 L0 10 z"/></marker>';
  const open = (id, cls, vb) => '<svg class="dg ' + cls + '" viewBox="' + vb + '" role="img" aria-labelledby="' + id + '-t ' + id + '-d" xmlns="http://www.w3.org/2000/svg" focusable="false"><title id="' + id + '-t">' + esc(P('title')) + '</title><desc id="' + id + '-d">' + esc(P('desc')) + '</desc><defs>' + mk(id, 'pat') + mk(id, 'act') + '</defs>';
  const SINKS = [['ssh', 'done'], ['web', 'done'], ['local', 'done'], ['fb', 'done'], ['gpu', 'done'], ['sr', 'done'], ['future', 'planned']];
  const cls = (st) => (st === 'planned' ? 'dg-plan' : st === 'partial' ? 'dg-part' : 'dg-pat');
  const tag = (x, y, st, anchor) => '<text class="dg-tag dg-tag-' + st + '" text-anchor="' + anchor + '" x="' + x + '" y="' + y + '">' + esc((st === 'planned' ? '○ ' : st === 'partial' ? '◑ ' : '● ') + P('status.' + st)) + '</text>';

  // ---------------- wide
  const W = 'dgw';
  const INTERACTIVE = [0, 1, 2, 3, 5]; // sinks with an input path back to the core (SSH, browser x2, OxiDE evdev, ARIA mirror clicks)
  let w = open(W, 'dg-wide', '0 0 1030 600');
  w += box(8, 190, 140, 90, 'dg-pat') + lines(78, 228, P('src.t'), 'dg-t', 16, 'middle') + lines(78, 250, P('src.s'), 'dg-s', 15, 'middle');
  w += box(196, 30, 190, 420, 'dg-pat dg-core') + lines(291, 54, P('core.t'), 'dg-t', 16, 'middle') + lines(291, 72, P('core.s'), 'dg-s', 14, 'middle');
  [['parse', 100], ['state', 214], ['layout', 328]].forEach(([k, y]) => { w += '<rect class="dg-sub" x="212" y="' + y + '" width="158" height="92" rx="6"/>' + lines(291, y + 38, P('core.' + k), 'dg-s2', 18, 'middle'); });
  w += edge(W, 'M291 192 V214', 'pat', 'e') + edge(W, 'M291 306 V328', 'pat', 'e');
  w += box(420, 150, 150, 150, 'dg-pat dg-list') + lines(495, 190, P('list.t'), 'dg-t', 16, 'middle') + lines(495, 222, P('list.s'), 'dg-s', 16, 'middle');
  w += edge(W, 'M148 235 H196', 'pat', 'e') + edge(W, 'M386 235 H420', 'pat', 'e');
  const RY = (i) => 28 + i * 70; // sink box top
  w += '<text class="dg-cap" x="612" y="16">' + esc(P('sinks')) + '</text>';
  w += edge(W, 'M570 225 H592 M592 ' + (RY(0) + 31) + ' V' + (RY(6) + 31), 'pat', '');
  SINKS.forEach(([k, st], i) => {
    const y = RY(i);
    w += box(612, y, 380, 62, cls(st)) + lines(624, y + 23, P(k + '.t'), 'dg-t', 16, 'start') + lines(624, y + 42, P(k + '.s'), 'dg-s', 14, 'start') + tag(980, y + 23, st, 'end');
    w += edge(W, 'M592 ' + (y + 31) + ' H612', 'pat', 'e');
  });
  // events: stubs from the interactive sinks join one spine, which runs under the sinks back to the core
  w += edge(W, 'M1014 ' + (RY(0) + 31) + ' V560 H330 V450', 'act', 'e');
  INTERACTIVE.forEach((i) => { w += edge(W, 'M992 ' + (RY(i) + 31) + ' H1014', 'act', ''); });
  w += lines(672, 552, P('events'), 'dg-lbl', 15, 'middle');
  w += box(8, 330, 150, 80, 'dg-act dg-app') + lines(83, 362, P('app.t'), 'dg-t', 16, 'middle') + lines(83, 384, P('app.s'), 'dg-s', 15, 'middle');
  w += edge(W, 'M158 370 H196', 'act', 'se');
  w += lines(83, 436, P('appEdge'), 'dg-lbl', 15, 'middle');
  w += '</svg>';

  // ---------------- tall
  const Tn = 'dgt';
  let t = open(Tn, 'dg-tall', '0 0 360 1200');
  t += box(8, 8, 150, 76, 'dg-pat') + lines(83, 36, P('src.t'), 'dg-t', 16, 'middle') + lines(83, 56, P('src.s'), 'dg-s', 15, 'middle');
  t += box(202, 8, 150, 76, 'dg-act dg-app') + lines(277, 36, P('app.t'), 'dg-t', 16, 'middle') + lines(277, 56, P('app.s'), 'dg-s', 15, 'middle');
  t += edge(Tn, 'M83 84 V140', 'pat', 'e') + edge(Tn, 'M277 84 V140', 'act', 'se');
  t += lines(266, 106, P('appEdge'), 'dg-lbl', 14, 'end') + '<g transform="translate(0 20)">';
  t += box(30, 120, 306, 216, 'dg-pat dg-core') + lines(183, 142, P('core.t'), 'dg-t', 16, 'middle') + lines(183, 158, P('core.s').replace('|', ' '), 'dg-s', 14, 'middle');
  [['parse', 170], ['state', 216], ['layout', 262]].forEach(([k, y]) => { t += '<rect class="dg-sub" x="46" y="' + y + '" width="274" height="40" rx="6"/>' + lines(183, y + 17, P('core.' + k), 'dg-s2', 14, 'middle'); });
  t += lines(183, 326, P('events'), 'dg-lbl', 15, 'middle');
  t += edge(Tn, 'M183 336 V366', 'pat', 'e');
  t += box(30, 366, 306, 64, 'dg-pat dg-list') + lines(183, 392, P('list.t'), 'dg-t', 16, 'middle') + lines(183, 412, P('list.s').replace('|', ' '), 'dg-s', 15, 'middle');
  t += '<text class="dg-cap" x="30" y="452">' + esc(P('sinks')) + '</text>';
  const TY = (i) => 474 + i * 100;
  t += edge(Tn, 'M30 398 H14 V' + (TY(6) + 46), 'pat', '');
  SINKS.forEach(([k, st], i) => {
    const y = TY(i);
    t += box(30, y, 306, 92, cls(st)) + lines(42, y + 22, P(k + '.t'), 'dg-t', 16, 'start') + lines(42, y + 42, P(k + '.s'), 'dg-s', 15, 'start') + tag(42, y + 80, st, 'start');
    t += edge(Tn, 'M14 ' + (y + 46) + ' H30', 'pat', 'e');
  });
  // events: stubs from the interactive sinks join a spine on the right that climbs to the core
  t += edge(Tn, 'M350 ' + (TY(5) + 46) + ' V236 H336', 'act', 'e');
  INTERACTIVE.forEach((i) => { t += edge(Tn, 'M336 ' + (TY(i) + 46) + ' H350', 'act', ''); });
  t += '</g></svg>';
  return '<figure class="pipeline">' + w + t + '</figure>';
}

// ---------------------------------------------------------------- HTML blocks
const LATIN_WIDGETS = new Set(['latinnote']); // hidden while Latin is unpublished
// Owner 2026-11-26: no Latin site for now; only the in memoriam dedication stays, shown once the owner
// has written its text and name (placeholders start with '[' and keep it hidden).
const dedicationReady = (lang) => !T(lang, 'home.dedication.text').startsWith('[') && !T(lang, 'home.dedication.name').startsWith('[');
function renderBlock(site, lang, b, ctx) {
  const I = (s) => inline(site, lang, s);
  switch (b.t) {
    case 'h2': { const id = b.id ? ` id="${esc(b.id)}"` : ''; return `<h2${id}>${I(b.x)}</h2>`; }
    case 'h3': return `<h3>${I(b.x)}</h3>`;
    case 'p': return `<p>${I(b.x)}</p>`;
    case 'note': return `<p class="note">${I(b.x)}</p>`;
    case 'ul': return `<ul>${b.items.map((i) => `<li>${I(i)}</li>`).join('')}</ul>`;
    case 'ol': return `<ol>${b.items.map((i) => `<li>${I(i)}</li>`).join('')}</ol>`;
    case 'table':
      return `<div class="tablewrap"><table><thead><tr>${b.head.map((h) => `<th scope="col">${I(h)}</th>`).join('')}</tr></thead><tbody>${b.rows.map((r) => `<tr>${r.map((c) => `<td>${I(c)}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;
    case 'code': return pre(b.oxs ? readExample(b.oxs) : b.src, b.lang || (b.oxs ? 'oxs' : 'text'));
    case 'compare':
      return `<div class="compare"><figure><figcaption>TypeScript</figcaption>${pre(readTs(b.cmp), 'ts')}</figure><figure><figcaption>OxiScript</figcaption>${pre(readExample(b.cmp), 'oxs')}</figure></div>`;
    case 'links':
      return `<p class="links">${b.items.map((i) => { const u = resolveLink(site, lang, i.href); return `<a class="btn${i.primary ? ' primary' : ''}" href="${esc(u)}"${isExternal(u) ? ' rel="noopener"' : ''}>${esc(i.label)}</a>`; }).join(' ')}</p>`;
    case 'html': return b.html; // generated by sites/course/pages.mjs from repository files (already escaped there)
    case 'widget': return (LATIN_WIDGETS.has(b.id) && !LATIN_ON) || (b.id === 'dedication' && !dedicationReady(lang)) ? '' : widget(site, lang, b.id, b, ctx);
    default: throw new Error(`unknown block type ${b.t}`);
  }
}

const appUrl = (site, lang, thtml) => `/app/?local=1&amp;page=${encodeURIComponent(thtml)}`.replace(/%2F/g, '/');

function iframeStarter(site, lang, thtml, titleKey) {
  return `<div class="demo" data-demo><div class="demo-poster"><p>${esc(T(lang, 'common.demoHint'))}</p><button type="button" class="btn primary" data-iframe-src="${appUrl(site, lang, thtml)}" data-iframe-title="${esc(T(lang, titleKey))}">${esc(T(lang, 'common.runDemo'))}</button><p class="note">${esc(T(lang, 'common.demoWeight'))}</p></div></div>`;
}

/** Paragraphs and `- ` bullet lists of the public roadmap files (no relative links: only the inline() subset with https links). */
function mdBlocks(site, lang, md) {
  return md.split(/\n\s*\n/).map((blk) => {
    const lines = blk.trim().split('\n');
    if (lines.every((l) => /^- /.test(l))) return `<ul>${lines.map((l) => `<li>${inline(site, lang, l.slice(2))}</li>`).join('')}</ul>`;
    return `<p>${inline(site, lang, lines.join(' '))}</p>`;
  }).join('');
}
/** The stage id next to its name; ids that are words ("Terminal baseline") would only repeat the name in another language, so they are skipped. */
const sidHtml = (id) => (STAGE_ID.test(id) ? ` <span class="sid">${esc(id)}</span>` : '');
function roadmapHtml(site, lang) {
  const R = roadmapOf(site, lang);
  const WAVE = waveOf(lang);
  const badge = (s) => `<span class="badge s-${s}">${esc(stateLabel(lang, s))}</span>`;
  const dur = (d) => (d ? `${d.approx ? esc(T(lang, 'common.about')) + ' ' : ''}${esc(d.value)}` : `<span class="note">${esc(T(lang, 'common.notRecorded'))}</span>`);
  let h = `<p class="note">${esc(T(lang, 'common.roadmapSource'))}${ROADMAP_TEXT_LANGS.includes(lang) ? '' : ' ' + esc(T(lang, 'common.roadmapEnglishOnly'))}</p>`;
  if (R.lead) h += mdBlocks(site, lang, R.lead);
  for (const sec of R.sections) h += `<h2 class="sub">${esc(sec.title)}</h2>${mdBlocks(site, lang, sec.body)}`;
  h += `<h2 class="sub">${esc(T(lang, 'common.groups'))}</h2><ul class="phases">${R.groups.map((g) => `<li>${badge(g.state)} <strong>${esc(g.title)}</strong> (${g.done}/${g.count})</li>`).join('')}</ul>`;
  h += `<h2 class="sub">${esc(T(lang, 'common.stages'))}</h2>`;
  for (const g of R.groups) {
    h += `<section class="rm-group"><h3>${esc(g.title)} <span class="note">(${g.done}/${g.count})</span></h3>${g.blurb ? `<p class="note">${esc(g.blurb)}</p>` : ''}`;
    h += `<div class="tablewrap"><table class="rm"><thead><tr><th scope="col">${esc(T(lang, 'common.colSlice'))}</th><th scope="col">${esc(T(lang, 'common.colStatus'))}</th><th scope="col">${esc(T(lang, 'common.colWhat'))}</th></tr></thead><tbody>${g.stages.map((s) => `<tr><td class="c-name"><strong>${esc(s.name)}</strong> ${sidHtml(s.id)}</td><td class="c-state">${badge(s.state)}</td><td class="c-what">${esc(s.what)}</td></tr>`).join('')}</tbody></table></div></section>`;
  }
  h += `<h2 class="sub" id="wave-log">${esc(T(lang, 'common.waveLog'))}</h2>`;
  if (PUBLIC[roadmapLang(lang)].oxiscript.wave) h += mdBlocks(site, lang, PUBLIC[roadmapLang(lang)].oxiscript.wave);
  h += `<div class="tablewrap"><table class="rm wv"><thead><tr><th scope="col">${esc(T(lang, 'common.colSlice'))}</th><th scope="col">${esc(T(lang, 'common.colWhat'))}</th><th scope="col">${esc(T(lang, 'common.waveBuild'))}</th><th scope="col">${esc(T(lang, 'common.waveReview'))}</th><th scope="col">${esc(T(lang, 'common.waveFixes'))}</th><th scope="col">${esc(T(lang, 'common.waveFound'))}</th></tr></thead><tbody>`;
  h += WAVE.map((w) => `<tr><td class="c-name"><strong>${esc(w.name)}</strong> ${sidHtml(w.id)}</td><td class="c-what">${esc(w.what)}</td><td class="c-m" data-label="${esc(T(lang, 'common.waveBuild'))}">${dur(w.build)}</td><td class="c-m" data-label="${esc(T(lang, 'common.waveReview'))}">${dur(w.review)}</td><td class="c-m" data-label="${esc(T(lang, 'common.waveFixes'))}">${dur(w.fixes)}</td><td class="c-m" data-label="${esc(T(lang, 'common.waveFound'))}">${w.found === null ? dur(null) : w.found}</td></tr>`).join('');
  h += `</tbody></table></div>`;
  h += `<p class="note"><a href="${REPO_URL}/blob/main/${R.publicFile}" rel="noopener">${esc(R.publicFile)}</a> | <a href="${REPO_URL}/blob/main/${R.file}" rel="noopener">${esc(R.file)}</a></p>`;
  return h;
}

const courseEnv = { T: (l, k) => T(l, k), pagePath };
/** Labels of a lesson page for lesson.js: its own `oxiscript.lesson.*` plus the playground's run/trap messages. */
function lessonLabels(lang) {
  const L = {};
  for (const k of Object.keys(dig(I18N.en, 'oxiscript.lesson'))) L[k] = T(lang, `oxiscript.lesson.${k}`);
  for (const k of ['warning', 'error', 'line', 'stop', 'outputEmpty', 'noMain', 'noMainStatus', 'running', 'ran', 'stopped', 'timeout', 'loadTimeout', 'stoppedBecause', 'dropped', 'moreLines', 'runFailed', 'cannotRun', ...PG_RUN_KEYS.filter((x) => x.startsWith('trap_'))]) L[k] = T(lang, `oxiscript.playground.${k}`);
  return L;
}

function widget(site, lang, id, b, ctx) {
  switch (id) {
    case 'demo': return iframeStarter(site, lang, `${lang}/index.thtml`, 'common.demoTitle');
    case 'gallery':
      return GALLERY.map((g) => `<article class="card gallery-item" id="ex-${g}"><h3>${esc(T(lang, `oxiui.gallery.${g}.title`))}</h3><p>${esc(T(lang, `oxiui.gallery.${g}.desc`))}</p>${iframeStarter(site, lang, `demos/${g}.thtml`, `oxiui.gallery.${g}.title`)}<details><summary>${esc(T(lang, 'common.showSource'))}</summary>${pre(demoSource(g), 'thtml')}</details></article>`).join('');
    case 'roadmap': return roadmapHtml(site, lang);
    case 'pipeline': return pipelineSvg(lang);
    case 'projectcards':
      return `<div class="cards">${['oxiui', 'oxiscript', 'koval'].map((s) => `<article class="card project project-${s}"><h3><a href="${ORIGIN[s]}${pagePath(lang, 'index')}">${esc(T(lang, `common.sites.${s}`))}</a></h3><p>${esc(T(lang, `home.cards.${s}.text`))}</p><p class="links"><a class="btn primary" href="${ORIGIN[s]}${pagePath(lang, 'index')}">${esc(T(lang, `home.cards.${s}.cta`))}</a></p></article>`).join('')}<article class="card project project-next"><h3>${esc(T(lang, 'home.cards.next.title'))}</h3><p>${esc(T(lang, 'home.cards.next.text'))}</p></article></div>`;
    case 'latinnote': return `<p class="note latin-note">${esc(T(lang, 'home.latinNote'))}</p>`;
    case 'dedication':
      return `<aside class="dedication" lang="la" aria-labelledby="ded-h"><h2 id="ded-h" lang="${lang}">${esc(T(lang, 'home.dedication.title'))}</h2><p class="ded-text">${esc(T(lang, 'home.dedication.text'))}</p><p class="ded-name">${esc(T(lang, 'home.dedication.name'))}</p><p class="ded-note" lang="${lang}">${esc(T(lang, 'home.dedication.note'))}</p></aside>`;
    case 'playground': return playgroundHtml(site, lang, ctx);
    case 'course': return courseIndexHtml(courseEnv, lang);
    case 'reference': return referenceIndexHtml(courseEnv, lang);
    case 'blog': return blogMade.indexHtml(lang);
    default: throw new Error(`unknown widget ${id}`);
  }
}

// Run / Check / Format feedback texts of the playground (i18n keys under oxiscript.playground.*).
const PG_RUN_KEYS = ['runNote', 'stop', 'outputTitle', 'outputEmpty', 'noMain', 'noMainStatus', 'loadingRunner', 'running', 'ran', 'stopped', 'timeout', 'bigInput', 'loadTimeout', 'stoppedBecause', 'dropped', 'moreLines', 'runFailed', 'cannotRun', 'checkedOk', 'checkedProblems', 'formatSame', 'formatChanged', 'hint',
  ...['overflow', 'div_by_zero', 'bounds', 'bad_cast', 'null_deref', 'out_of_memory', 'assert', 'bad_utf8', 'panic', 'unreachable', 'out_of_fuel', 'stack_overflow', 'memory_bounds', 'host_denied', 'host_bad_argument', 'host_error', 'rejected', 'limits_refused', 'limit', 'engine'].map((r) => `trap_${r}`)];

function playgroundHtml(site, lang, ctx) {
  const labels = {};
  for (const k of ['check', 'format', 'run', 'examples', 'apply', 'explain', 'noProblems', 'problems', 'loading', 'failed', 'close', 'line', 'formatFailed', 'formatted', 'sourceLabel', 'warning', 'error', 'fixes', 'staleFix', 'fixFailed', 'tooLargeTitle', 'tooLarge', 'discardAsk', 'discard', 'keepEditing', ...PG_RUN_KEYS]) labels[k] = T(lang, `oxiscript.playground.${k}`);
  const compilerEnglish = T(lang, 'oxiscript.playground.compilerEnglish'); // empty on the English page
  const examples = fs.readdirSync(path.join(HERE, 'oxiscript/examples')).filter((f) => f.endsWith('.oxs')).sort().map((f) => ({ id: f.replace(/\.oxs$/, ''), src: read(path.join(HERE, 'oxiscript/examples', f)) }));
  const json = (o) => JSON.stringify(o).replace(/</g, '\\u003c');
  return `<section class="pg" id="playground" data-codes="${pagePath(lang, 'reference/codes')}" data-wasm="${ctx.playJs}" data-runner="${ctx.runnerJs}" data-worker="${ctx.workerJs}" aria-labelledby="pg-h">
<h2 id="pg-h">${esc(T(lang, 'oxiscript.playground.title'))}</h2>
<div class="pg-bar">
<label>${esc(labels.examples)} <select id="pg-ex"></select></label>
<button type="button" class="btn" id="pg-check" disabled>${esc(labels.check)}</button>
<button type="button" class="btn" id="pg-format" disabled>${esc(labels.format)}</button>
<button type="button" class="btn" id="pg-run" disabled aria-describedby="pg-run-note">${esc(labels.run)}</button>
<button type="button" class="btn" id="pg-stop" hidden>${esc(labels.stop)}</button>
<span class="pg-status" id="pg-status" role="status" aria-live="polite">${esc(labels.loading)}</span>
</div>
<p class="note" id="pg-run-note">${esc(labels.runNote)}</p>
<p class="note" id="pg-hint" hidden></p>
<p class="pg-confirm" id="pg-confirm" role="alert" hidden></p>
<div class="pg-output" id="pg-output" hidden>
<h3>${esc(labels.outputTitle)}</h3>
<canvas class="pg-canvas" id="pg-canvas" width="320" height="200" hidden role="img" aria-label="${esc(T(lang, 'oxiscript.playground.canvasLabel'))}"></canvas>
<pre class="code" id="pg-out" tabindex="0"></pre>
<p class="note" id="pg-out-note"></p>
</div>
<div class="pg-editor">
<pre class="pg-gutter" id="pg-gutter" aria-hidden="true">1</pre>
<div class="pg-pane"><div class="pg-mirror" id="pg-mirror" aria-hidden="true"></div>
<textarea id="pg-src" spellcheck="false" autocapitalize="off" autocomplete="off" wrap="off" maxlength="200000" aria-label="${esc(labels.sourceLabel)}"></textarea></div>
</div>
<p class="note" id="pg-big" hidden></p>
${compilerEnglish ? `<p class="note">${esc(compilerEnglish)}</p>` : ''}
<ul class="pg-diags" id="pg-diags"></ul>
<div class="pg-explain" id="pg-explain" hidden></div>
<p class="fine pg-version">${esc(T(lang, 'oxiscript.playground.versionNote').replace('{v}', OXI_VERSION))}</p>
<script type="application/json" id="pg-labels">${json(labels)}</script>
<script type="application/json" id="pg-examples">${json(examples)}</script>
</section>`;
}

// ---------------------------------------------------------------- page chrome
// Brand: the "Oxi cell" marks (favicon + header) and Oxi the axolotl are hand-written SVG files in sites/shared/brand,
// copied to a content-hashed directory (ctx.brand) so they cache immutably. Used through <img>: no inline SVG, no CSS needed.
const brandImg = (ctx, file, cls, w, h) => `<img class="${cls}" src="${ctx.brand}/${file}" width="${w}" height="${h}" alt="">`;

function layout(site, lang, id, page, ctx) {
  const t = (k) => T(lang, k);
  const urlFor = (l) => ORIGIN[site] + pagePath(l, id);
  const nav = SITES[site].pages.length > 1
    ? SITES[site].pages.map((p) => `<a href="${pagePath(lang, p)}"${p === id || id.startsWith(p + '/') ? ' aria-current="page"' : ''}>${esc(t(`${site}.nav.${p}`))}</a>`).join('')
    : '';
  const projects = ['home', 'oxiui', 'oxiscript', 'koval'].map((s) => `<a href="${ORIGIN[s]}${pagePath(lang, 'index')}"${s === site ? ' aria-current="true"' : ''}>${esc(t(`common.sites.${s}`))}</a>`).join('');
  // a page that exists in some languages only (a one-language blog post): the switcher of the others points to the blog index
  const avail = ctx.langAvail || LANGS;
  const langs = LANGS.map((l) => `<a href="${pagePath(l, avail.includes(l) ? id : 'blog')}" hreflang="${I18N[l].meta.htmlLang}" lang="${I18N[l].meta.htmlLang}"${l === lang ? ' aria-current="true"' : ''} title="${esc(I18N[l].meta.name)}">${esc(I18N[l].meta.short)}</a>`).join('');
  const hreflangs = avail.map((l) => `<link rel="alternate" hreflang="${I18N[l].meta.htmlLang}" href="${urlFor(l)}">`).join('') + `<link rel="alternate" hreflang="x-default" href="${urlFor(avail.includes('en') ? 'en' : avail[0])}">`;
  const draft = isDraft(lang) ? `<p class="draft" role="note">${esc(t('common.draft'))}</p>` : '';
  // Oxi in the hero corner: ASCII on the terminal-flavoured OxiUI site, the vector axolotl elsewhere (small head on phones).
  const heroArt = site === 'oxiui'
    ? `<pre class="oxi-ascii" aria-hidden="true">${asciiHtml()}</pre>`
    : `<picture><source media="(max-width: 599px)" srcset="${ctx.brand}/oxi-axolotl-small.svg">${brandImg(ctx, 'oxi-axolotl.svg', '', 240, 190)}</picture>`;
  const hero = page.hero ? `<header class="hero"><div class="hero-text"><p class="eyebrow">${esc(t(`common.sites.${site}`))}</p><h1>${inline(site, lang, page.hero.title)}</h1><p class="lead">${inline(site, lang, page.hero.lead)}</p></div><div class="hero-art${site === 'oxiui' ? ' ascii' : ''}" aria-hidden="true">${heroArt}</div></header>` : `<h1>${esc(page.h1 || page.title)}</h1>${page.lead ? `<p class="lead">${inline(site, lang, page.lead)}</p>` : ''}${ctx.is404 ? brandImg(ctx, 'oxi-axolotl.svg', 'notfound-oxi', 240, 190) : ''}`;
  const body = (page.blocks || []).filter(blockOn).map((b) => renderBlock(site, lang, b, ctx)).join('\n');
  const viewLink = ctx.noView ? '' : `<a class="viewlink" href="/app/?local=1&amp;page=${lang}/${id}.thtml" title="${esc(t('common.viewInOxiuiTitle'))}">${esc(t('common.viewInOxiui'))}</a>`;
  const title = id === 'index' ? `${t(`common.sites.${site}`)}: ${page.title}` : `${page.title} · ${t(`common.sites.${site}`)}`;
  const pal = PALETTE[site];
  return `<!doctype html>
<html lang="${I18N[lang].meta.htmlLang}" data-site="${site}">
<head>
<meta charset="utf-8">
${ctx.is404 ? META_CSP + '\n' : ''}<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${esc(title)}</title>
<meta name="description" content="${esc(page.desc || t(`${site}.pages.index.desc`))}">
<meta name="color-scheme" content="dark light">
<meta name="theme-color" content="${pal.bg}" media="(prefers-color-scheme: dark)">
<meta name="theme-color" content="${pal.lbg}" media="(prefers-color-scheme: light)">
<link rel="canonical" href="${urlFor(lang)}">
${hreflangs}
${ctx.headExtra || ''}
<link rel="icon" type="image/svg+xml" href="${ctx.brand}/oxi-cell-${site}.svg">
<link rel="stylesheet" href="/assets/${ctx.cssHash}/site.css">
<meta property="og:title" content="${esc(title)}"><meta property="og:type" content="website"><meta property="og:url" content="${urlFor(lang)}">
</head>
<body>
<a class="skip" href="#main">${esc(t('common.skip'))}</a>
<header class="top">
<nav class="bar projects" aria-label="${esc(t('common.projects'))}"><div class="wrap"><span class="bar-label">${esc(t('common.projects'))}:</span> ${projects}<span class="spacer"></span><nav class="lang" aria-label="${esc(t('common.language'))}">${langs}</nav></div></nav>
<div class="bar"><div class="wrap"><a class="brand" href="${pagePath(lang, 'index')}">${brandImg(ctx, `oxi-cell-${site}.svg`, 'mark', 28, 28)}<span>${esc(t(`common.sites.${site}`))}</span></a><nav class="main" aria-label="${esc(t('common.menu'))}">${nav}</nav></div></div>
</header>
<main id="main" class="wrap">
${draft}
${hero}
${body}
</main>
<footer class="foot"><div class="wrap">
<div class="foot-grid">
<section><h2>${esc(t('common.honestTitle'))}</h2><p>${inline(site, lang, t('common.honest'))}</p></section>
<section><h2>${esc(t('common.support'))}</h2><p>${esc(t('common.supportText'))}</p><p><a class="btn primary" href="${SUPPORT_URL}" rel="noopener">${esc(t('common.supportButton'))}</a></p></section>
<section><h2>${esc(t('common.projects'))}</h2><p class="foot-links">${projects}<a href="${REPO_URL}" rel="noopener">${esc(t('common.repo'))}</a></p><p>${viewLink}</p></section>
</div>
<p class="fine foot-oxi">${brandImg(ctx, 'oxi-axolotl-small.svg', '', 56, 49)}<span>${esc(t('common.footerFine'))}</span></p>
</div></footer>
<script src="/assets/${ctx.jsHash}/site.js" defer></script>
${ctx.extraScript || ''}
</body>
</html>
`;
}

// ---------------------------------------------------------------- THTML (view this page in OxiUI)
const tx = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

function thtmlPage(site, lang, id, page, mobile, media) {
  // 80 columns: the live-demo iframe on the HTML pages is 960 px wide, which is an 84 column grid (a 1200 px window: 98 columns);
  // a wider page is clipped on the right. Phones get the 36 column _mobile file (client threshold innerWidth < 800).
  const W = mobile ? 36 : 80;
  const pal = PALETTE[site];
  const t = (k) => T(lang, k);
  const out = [];
  const textL = (cls, s) => out.push(`  <text class="${cls}">${tx(s)}</text>`);
  const btn = (label, target) => out.push(`  <box style="flex-direction: row;"><box class="btn" event-htmx="${tx(target)}"><text style="height: 1;">${tx(label)}</text></box></box>`);
  // A list row: a marker column and wrapping text (replaces the old "- item" text lines).
  const li = (marker, s) => out.push(`  <box style="flex-direction: row; margin-top: 1;"><text class="mk">${tx(marker)}</text><text class="li" style="flex: 1;">${tx(s)}</text></box>`);
  const navRow = SITES[site].pages.length > 1
    ? SITES[site].pages.map((p) => `<text class="navi${p === id ? ' cur' : ''}" event-htmx="${p}.thtml"> ${tx(t(`${site}.nav.${p}`))} </text>`).join('')
    : '';
  // The index page of every site is a showcase (sites/showcase-thtml.mjs); the other pages are generated from the same blocks as the HTML.
  const sc = id === 'index'
    ? showcaseBody({ site, lang, mobile, W, t, pal, tx, plain, media, page, readExample, urlOf: (s) => `${ORIGIN[s]}${pagePath(lang, 'index')}`, blockOn, latinOn: LATIN_ON })
    : null;
  out.push(`<style>
text { fg: ${pal.fg}; }
.brand { fg: ${pal.acc}; height: 1; margin-right: 3; }
.h1 { fg: ${pal.acc}; wrap: word; margin-top: 1; font-weight: bold; }
.h2 { fg: ${pal.pat}; wrap: word; margin-top: 1; font-weight: bold; }
.p { fg: ${pal.fg}; wrap: word; margin-top: 1; }
.dim { fg: ${pal.muted}; wrap: word; margin-top: 1; }
.navi { fg: ${pal.muted}; height: 1; margin-right: 2; }
.cur { fg: ${pal.acc}; font-weight: bold; }
.card { border-style: rounded; border-color: ${pal.line}; padding-left: 1; padding-right: 1; flex-direction: column; margin-top: 1; }
.btn { border-style: single; border-color: ${pal.acc}; fg: ${pal.acc}; padding-left: 1; padding-right: 1; height: 3; align-items: center; margin-top: 1; }
.code { fg: ${pal.pat}; height: 1; }
.mk { fg: ${pal.pat}; height: 1; width: 3; }
.li { fg: ${pal.fg}; wrap: word; }
.ox-g { fg: ${pal.acc}; height: 1; }
.ox-b { fg: ${pal.coral}; height: 1; }
@media (render: gui) { .page-sans { font-family: sans-serif; } }
.mono { font-family: monospace; }
${sc ? sc.css : ''}</style>
<box class="page-sans" style="flex-direction: column; width: ${W}; bg: ${pal.bg}; padding: 1;">`);
  out.push(`  <box style="flex-direction: ${mobile ? 'column' : 'row'};${mobile ? '' : ' height: 1;'}"><text class="brand">${tx(t(`common.sites.${site}`))}  </text>${navRow}</box>`);
  if (sc) {
    out.push(sc.body);
  } else {
    const hero = page.hero;
    textL('h1', hero ? hero.title : page.h1 || page.title);
    if (hero) textL('p', plain(hero.lead));
    else if (page.lead) textL('p', plain(page.lead));
  }
  if (isDraft(lang)) textL('dim', t('common.draft'));
  const codeLines = (src) => {
    out.push(`  <box class="card mono">`);
    for (const l of src.replace(/\n+$/, '').split('\n').slice(0, 24)) {
      const line = l.replace(/\t/g, '  ');
      out.push(`    <text class="code mono">${tx(line.length > W - 8 ? line.slice(0, W - 9) + '~' : line || ' ')}</text>`);
    }
    out.push('  </box>');
  };
  for (const b of (page.blocks || []).filter(blockOn).filter((x) => !sc || sc.keep(x))) {
    switch (b.t) {
      case 'h2': case 'h3': textL('h2', plain(b.x)); break;
      case 'p': case 'note': textL('p', plain(b.x)); break;
      case 'ul': case 'ol': b.items.forEach((i, n) => li(b.t === 'ol' ? `${n + 1}.` : '*', plain(i))); break;
      case 'table':
        b.rows.forEach((r) => textL('p', r.map(plain).join(' | ')));
        break;
      case 'code': codeLines(b.oxs ? readExample(b.oxs) : b.src); break;
      case 'compare': codeLines(readTs(b.cmp)); codeLines(readExample(b.cmp)); break;
      case 'links':
        for (const i of b.items) {
          const u = resolveLink(site, lang, i.href);
          btn(i.label, u.startsWith('/') ? `open:${ORIGIN[site]}${u}` : `open:${u}`);
        }
        break;
      case 'widget': if (!(LATIN_WIDGETS.has(b.id) && !LATIN_ON) && !(b.id === 'dedication' && !dedicationReady(lang))) thtmlWidget(b.id); break;
    }
  }
  function thtmlWidget(wid) {
    switch (wid) {
      case 'demo': btn(t('common.runDemo'), 'index.thtml'); break;
      case 'gallery': for (const g of GALLERY) { textL('h2', t(`oxiui.gallery.${g}.title`)); textL('dim', t(`oxiui.gallery.${g}.desc`)); btn(t('common.runDemo'), `../demos/${g}.thtml`); } break;
      case 'roadmap':
        textL('dim', t('common.roadmapSource'));
        textL('h2', t('common.stages'));
        for (const g of roadmapOf(site, lang).groups) { textL('p', g.title); for (const s of g.stages) li('*', `[${stateLabel(lang, s.state)}] ${s.name}: ${s.what}`); }
        textL('h2', t('common.waveLog'));
        for (const w of waveOf(lang)) li('*', `${w.name}: ${w.build ? w.build.value : t('common.notRecorded')}`);
        break;
      case 'projectcards':
        for (const s of ['oxiui', 'oxiscript', 'koval']) { textL('h2', t(`common.sites.${s}`)); textL('p', t(`home.cards.${s}.text`)); btn(t(`home.cards.${s}.cta`), `open:${ORIGIN[s]}${pagePath(lang, 'index')}`); }
        break;
      case 'pipeline': break; // the numbered list and the table that follow are the text version
      case 'latinnote': textL('dim', t('home.latinNote')); break;
      case 'dedication':
        textL('h2', t('home.dedication.title')); textL('p', t('home.dedication.text')); textL('p', t('home.dedication.name')); textL('dim', t('home.dedication.note'));
        break;
      case 'playground': textL('p', t('oxiscript.playground.thtmlNote')); btn(t('common.backToHtml'), `open:${ORIGIN[site]}${pagePath(lang, id)}`); break;
      case 'course': T(lang, 'oxiscript.course.levels').forEach((l) => li('*', `${l.name}: ${l.text}`)); break;
      case 'blog': {
        textL('p', t('oxiscript.blog.intro'));
        for (const p of BLOG_POSTS.slice(0, 8)) { const v = p.text[versionOf(p, lang)]; li('*', `${v.date} ${v.title} (${v.author})`); }
        btn(t('oxiscript.blog.title'), `open:${ORIGIN[site]}${pagePath(lang, 'blog')}`);
        break;
      }
      case 'reference': for (const k of ['changelog', 'std', 'differences', 'codes']) li('*', `${t(`oxiscript.reference.items.${k}.title`)}: ${t(`oxiscript.reference.items.${k}.desc`)}`); break;
    }
  }
  btn(t('common.backToHtml'), `open:${ORIGIN[site]}${pagePath(lang, id)}`);
  if (!(page.blocks || []).some((b) => b.t === 'links' && b.items.some((i) => i.href === SUPPORT_URL))) btn(t('common.supportButton'), `open:${SUPPORT_URL}`);
  textL('dim', t('common.honest').replace(/\[([^\]]+)\]\([^)]+\)/g, '$1'));
  out.push('</box>');
  return out.join('\n') + '\n';
}

// ---------------------------------------------------------------- app (local-mode client) + assets
function patchClient(mediaDir) {
  let h = read(path.join(REPO, 'oxiterm-server/assets/index.html'));
  const must = (from, to) => { if (!h.includes(from)) throw new Error(`app client: pattern not found: ${from}`); h = h.split(from).join(to); };
  must("const wantLocal = pageParams.get('local') === '1';", 'const wantLocal = true; // static site: local mode only, no WebSocket fallback');
  must("'/oxiui/local/pages.json'", "'./pages.json'");
  // Media (SVG, Lottie JSON, .mmd) live in the content-hashed directory /app/<mediaDir>/ (the page src is `../<mediaDir>/file`, so the
  // relative path the core asks for already starts with that directory): fetch it from the app root, not from /oxiui/local/asset/.
  must("'/oxiui/local/asset/'", "'./'");
  // lottie-web "light" (MIT, SVG renderer), vendored in oxiterm-server/assets/vendor and copied beside the media: same origin, no CDN.
  must("'oxiui/vendor/lottie_light.min.js'", `'./${mediaDir}/lottie_light.min.js'`);
  // Rive (U.Rive): runtime and wasm same origin beside the media, loaded only when a .riv node is on screen (never from a CDN).
  must("sc.src = 'oxiui/vendor/rive.js';", `sc.src = './${mediaDir}/rive.js';`);
  must("new URL('oxiui/vendor/rive.wasm', document.baseURI).href", `new URL('./${mediaDir}/rive.wasm', document.baseURI).href`);
  must('/*__OXITERM_WEB_TEST_HOOK__*/', '');
  h = h.replace('<title>OxiTerm Console</title>', '<title>OxiUI</title><link rel="icon" href="data:,">').replace(/OxiTerm Console/g, 'OxiUI');
  // No third-party requests: drop the Lottie CDN script tag (the player is vendored, see above).
  h = h.replace(/\s*<script src="https:\/\/cdnjs[^>]*><\/script>/g, '');
  if (/https?:\/\/(?!localhost)[^"' )]*\.(js|css)/.test(h.replace(/<script type="module">[\s\S]*$/, ''))) throw new Error('app client: external resource remains');
  // Fonts come from the embedded faces in local mode; drop the third-party font request (no trackers).
  h = h.replace(/\s*<link rel="preconnect"[^>]*>/g, '').replace(/\s*<link href="https:\/\/fonts\.googleapis\.com[^>]*>/g, '');
  // F7: the static demo has no App Server, so there is no app token to keep. Every Web Storage access of the copied
  // client goes to an inert object: nothing is read from or written to the visitor's browser.
  h = h.replace(/\b(?:local|session)Storage\b/g, 'noStore'); // also in comments, so the output never names Web Storage
  must('<script type="module">\n', '<script type="module">\n        const noStore = { getItem() { return null; }, setItem() {}, removeItem() {} }; // static site: nothing is stored\n');
  // 0x33 open-URL: http(s) and mailto only (generated `open:` links never need anything else)
  must("window.open(url, '_blank', 'noopener');", "if (/^(https?:|mailto:)/i.test(url)) window.open(url, '_blank', 'noopener');");
  // F6: no inline script or style, so the strict CSP applies to /app/ too. The caller writes both files.
  const styleM = /<style>([\s\S]*?)<\/style>/.exec(h);
  const scriptM = /<script type="module">([\s\S]*?)<\/script>/.exec(h);
  if (!styleM || !scriptM) throw new Error('app client: inline <style>/<script type="module"> not found');
  return { html: h, css: styleM[1], js: scriptM[1], styleTag: styleM[0], scriptTag: scriptM[0] };
}
const hashOf = (buf) => crypto.createHash('sha256').update(buf).digest('hex').slice(0, 10);

/** Mermaid source of the OxiScript pipeline diagram, generated per language from i18n (labels are copy). `dir`: TD (a 6 node LR chain is 113 columns wide; the page is 96). */
function pipelineMmd(lang, dir) {
  const n = (k) => T(lang, `oxiscript.showcase.pipeline.nodes.${k}`);
  if (/[\[\](){}"|;<>\x00-\x1f\x7f\u2028\u2029]/.test(['src', 'parse', 'check', 'ir', 'wasm', 'run'].map(n).join(''))) throw new Error('pipeline diagram: label contains Mermaid syntax characters');
  return `flowchart ${dir}\n    A[${n('src')}] --> B[${n('parse')}]\n    B --> C[${n('check')}]\n    C --> D[${n('ir')}]\n    D --> E[${n('wasm')}]\n    E --> F[${n('run')}]\n`;
}

/** Media of the OxiUI pages of one site (SVG, Lottie JSON, Mermaid text, the Lottie player): ONE content-hashed directory
 *  /app/<hash>/, so the existing `/app/<hash>/*` immutable rule covers it. Pages reference it as `../<hash>/<file>` (relative to
 *  the page, inside the app base: the 7.6 rule); the patched client fetches it from the app root. */
function buildMedia(site, out) {
  const files = {};
  const brandDir = path.join(HERE, 'shared/brand');
  for (const f of ['oxi-axolotl.svg', 'oxi-axolotl-small.svg']) files[f] = fs.readFileSync(path.join(brandDir, f));
  if (site === 'oxiui') {
    for (const f of ['bell.json']) files[f] = fs.readFileSync(path.join(HERE, 'shared/showcase', f));
    // the vendored Lottie player (MIT) and its licence, from the server client's vendor directory
    for (const f of ['lottie_light.min.js', 'LICENSE-lottie-web.txt', 'rive.js', 'rive.wasm', 'LICENSE-rive-canvas.txt']) files[f] = fs.readFileSync(path.join(REPO, 'oxiterm-server/assets/vendor', f));
    // the four sample .riv files of the Rive demo (+ their licence note); the demo page points at them through riveDemoSource()
    for (const f of RIVE_SAMPLES.concat('LICENSE-rive-runtime-samples.txt')) files[f] = fs.readFileSync(path.join(REPO, 'examples/assets/rive', f));
  }
  if (site === 'oxiscript') {
    for (const l of LANGS) files[`pipeline-td.${l}.mmd`] = Buffer.from(pipelineMmd(l, 'TD'));
  }
  const names = Object.keys(files).sort();
  const dir = hashOf(Buffer.concat(names.flatMap((n) => [Buffer.from(n + '\0'), files[n]])));
  for (const n of names) write(path.join(out, 'app', dir, n), files[n]);
  return { dir, src: (f) => `../${dir}/${f}` };
}

function buildPagesJson(site, extraPages, media) {
  const pages = {};
  const dirs = new Set(['demos', ...LANGS]);
  for (const lang of LANGS) {
    for (const id of SITES[site].pages) {
      const page = pageOf(site, lang, id);
      pages[`${lang}/${id}.thtml`] = thtmlPage(site, lang, id, page, false, media);
      pages[`${lang}/${id}_mobile.thtml`] = thtmlPage(site, lang, id, page, true, media);
    }
  }
  Object.assign(pages, extraPages);
  return JSON.stringify({ start: 'en/index.thtml', actions: false, truncated: false, dirs: [...dirs], pages });
}

function copyBundle(pkgDir, outDir, names) {
  const files = {};
  for (const n of names) {
    if (!fs.existsSync(path.join(pkgDir, n))) throw new Error(`missing ${path.join(pkgDir, n)}`);
    files[n] = fs.readFileSync(path.join(pkgDir, n));
  }
  // The local-mode core can offer `host:storage@1` backed by the browser's Web Storage (for scripts that keep a key). The static
  // site promises that nothing is stored in the visitor's browser, so the glue's getter is cut off: the core then sees "no storage".
  const glue = names.find((n) => n === 'oxiterm_local.js');
  if (glue) {
    const g = files[glue].toString('utf8');
    const getter = 'const ret = arg0.localStorage;';
    if (g.includes('__wbg_localStorage_') && !g.includes(getter)) throw new Error('local bundle: Web Storage getter not found (wasm-bindgen output changed)');
    files[glue] = Buffer.from(g.split(getter).join('const ret = null; // static site: nothing is stored in the browser'));
  }
  const wasm = names.find((n) => n.endsWith('.wasm'));
  const hash = hashOf(files[wasm]);
  for (const n of names) write(path.join(outDir, hash, n), files[n]);
  return hash;
}

function buildSite(site) {
  const out = path.join(DIST, site);
  fs.rmSync(out, { recursive: true, force: true });
  mkdir(out);
  const ctx = {};
  // shared assets, hashed names -> immutable caching
  const css = read(path.join(HERE, 'shared/site.css')) + '\n' + read(path.join(HERE, 'shared/site.css.d', `${site}.css`));
  const js = read(path.join(HERE, 'shared/site.js'));
  ctx.cssHash = hashOf(css); ctx.jsHash = hashOf(js);
  write(path.join(out, 'assets', ctx.cssHash, 'site.css'), css);
  write(path.join(out, 'assets', ctx.jsHash, 'site.js'), js);
  const brandFiles = BRAND_FILES.map((f) => [f, read(path.join(HERE, 'shared/brand', f))]);
  const bh = hashOf(brandFiles.map(([f, s]) => f + s).join('\n'));
  ctx.brand = `/assets/${bh}/brand`;
  for (const [f, s] of brandFiles) write(path.join(out, 'assets', bh, 'brand', f), s);

  // OxiUI local-mode app (every site can show "view this page in OxiUI")
  const localPkg = process.env.OXI_LOCAL_PKG || path.join(HERE, '.build/pkg_local');
  if (localPkg) {
    const hash = copyBundle(localPkg, path.join(out, 'app'), ['oxiterm_local.js', 'oxiterm_local_bg.wasm']);
    const media = buildMedia(site, out);
    const pc = patchClient(media.dir);
    // the client script lives in /app/<content hash>/ and imports the wasm bundle from its own hashed directory
    if (!pc.js.includes("'./oxiterm_local.js'")) throw new Error('app client: bundle import not found');
    const cjs = pc.js.replace("'./oxiterm_local.js'", `'../${hash}/oxiterm_local.js'`);
    const ch = hashOf(cjs + pc.css);
    write(path.join(out, 'app', ch, 'client.js'), cjs);
    write(path.join(out, 'app', ch, 'client.css'), pc.css);
    const client = pc.html.replace(pc.styleTag, () => `<link rel="stylesheet" href="./${ch}/client.css">`).replace(pc.scriptTag, () => `<script type="module" src="./${ch}/client.js"></script>`);
    write(path.join(out, 'app/index.html'), client);
    const extra = {};
    for (const g of GALLERY) {
      extra[`demos/${g}.thtml`] = g === 'rive' ? riveDemoSource(media) : demoSource(g);
      const m = path.join(REPO, 'examples/demos', `${g}_mobile.thtml`);
      if (fs.existsSync(m)) extra[`demos/${g}_mobile.thtml`] = g === 'rive' ? read(m).split('../assets/rive/').join(`../${media.dir}/`) : stripBack(read(m));
    }
    write(path.join(out, 'app/pages.json'), buildPagesJson(site, extra, media));
    for (const f of ['NotoSans-OFL.txt', 'NotoSansMono-OFL.txt']) copy(path.join(REPO, 'oxiterm-renderer/assets/fonts', f), path.join(out, 'app/licenses', f));
  }
  if (site === 'oxiscript') {
    const playPkg = process.env.OXI_PLAY_PKG || path.join(HERE, '.build/pkg_play');
    if (!playPkg) throw new Error('OXI_PLAY_PKG not set');
    const hash = copyBundle(playPkg, path.join(out, 'play'), ['oxiscript_playground.js', 'oxiscript_playground_bg.wasm']);
    ctx.playJs = `/play/${hash}/oxiscript_playground.js`;
    // The runner (compiler + wasmi runtime, a few hundred KB more) is loaded by a Web Worker only when Run is first pressed.
    const runPkg = process.env.OXI_RUN_PKG || path.join(HERE, '.build/pkg_run');
    const rhash = copyBundle(runPkg, path.join(out, 'play'), ['oxiscript_runner.js', 'oxiscript_runner_bg.wasm']);
    ctx.runnerJs = `/play/${rhash}/oxiscript_runner.js`;
    const wjs = read(path.join(HERE, 'oxiscript/js/runner-worker.js'));
    const wh = hashOf(wjs);
    write(path.join(out, 'assets', wh, 'runner-worker.js'), wjs);
    ctx.workerJs = `/assets/${wh}/runner-worker.js`;
    const pjs = read(path.join(HERE, 'oxiscript/js/playground.js'));
    const ph = hashOf(pjs);
    write(path.join(out, 'assets', ph, 'playground.js'), pjs);
    ctx.extraScript = `<script type="module" src="/assets/${ph}/playground.js"></script>`;
  }
  const exactPages = SITES[site].pages;
  let splats = [];
  const extraUrls = [];
  if (site === 'oxiscript') {
    // the course and the reference: generated pages under /course/ and /reference/ (sites/course/pages.mjs)
    const made = buildCourse({ site, LANGS, T: (l, k) => T(l, k), layout, pagePath, pre, write, out, ctx, REPO, hashOf, labelsFor: lessonLabels });
    for (const { lang, id } of made.pages) extraUrls.push(ORIGIN[site] + pagePath(lang, id));
    blogMade = buildBlog({ site, LANGS, T: (l, k) => T(l, k), layout, pagePath, pre, write, out, ORIGIN, ctx, posts: BLOG_POSTS, langName: (l) => I18N[l].meta.name });
    for (const { lang, id } of blogMade.pages) extraUrls.push(ORIGIN[site] + pagePath(lang, id));
    // one CSP/Cache-Control rule per directory with a splat (Cloudflare allows 100 rules): /course/*, /reference/*, /blog/* per language
    splats = LANGS.flatMap((lang) => ['course', 'reference', 'blog'].map((d) => `${pagePath(lang, d)}*`));
  }

  // pages
  const urls = [];
  for (const lang of LANGS) {
    for (const id of SITES[site].pages) {
      const page = pageOf(site, lang, id);
      const pctx = { ...ctx };
      if (!(site === 'oxiscript' && id === 'index')) delete pctx.extraScript;
      if (site === 'oxiscript' && id === 'blog') pctx.headExtra = `<link rel="alternate" type="application/atom+xml" title="${esc(T(lang, 'oxiscript.blog.feedTitle'))}" href="${pagePath(lang, 'blog')}feed.xml">`;
      const dir = path.join(out, pagePath(lang, id));
      write(path.join(dir, 'index.html'), layout(site, lang, id, page, pctx));
      urls.push(ORIGIN[site] + pagePath(lang, id));
    }
  }
  urls.push(...extraUrls);
  write(path.join(out, '404.html'), layout(site, 'en', 'index', { title: T('en', 'common.notFound.title'), h1: T('en', 'common.notFound.title'), lead: LANGS.map((l) => T(l, 'common.notFound.lead')).join(' / '), blocks: [{ t: 'links', items: [{ label: LANGS.map((l) => T(l, 'common.notFound.home')).join(' / '), href: '@' + site, primary: true }] }] }, { ...ctx, extraScript: '', is404: true }));
  write(path.join(out, 'robots.txt'), `User-agent: *\nAllow: /\nSitemap: ${ORIGIN[site]}/sitemap.xml\n`);
  write(path.join(out, 'sitemap.xml'), `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${urls.map((u) => `<url><loc>${u}</loc></url>`).join('\n')}\n</urlset>\n`);
  write(path.join(out, '_headers'), headers([...LANGS.flatMap((lang) => exactPages.filter((id) => !(splats.length && (id === 'course' || id === 'reference' || id === 'blog'))).map((id) => ({ p: pagePath(lang, id), wasm: site === 'oxiscript' && id === 'index' }))), { p: '/404.html', wasm: false }], out, ctx.workerJs, splats));
  return out;
}

// Content-Security-Policy (F6). Cloudflare Pages merges the headers of EVERY matching `_headers` rule (two CSPs would
// both be enforced = their intersection), so the policies are attached to explicit, NON-overlapping paths: one rule
// per HTML page and one for /app/*. sites/check.mjs verifies that no path gets two different CSPs.
const CSP_BASE = ["default-src 'self'", "img-src 'self' data:", "font-src 'self'", "connect-src 'self'", "frame-src 'self'", "frame-ancestors 'self'", "object-src 'none'", "base-uri 'none'", "form-action 'none'"];
const cspPage = (wasm, meta = false) => [...CSP_BASE.filter((d) => !(meta && d.startsWith('frame-ancestors'))), `script-src 'self'${wasm ? " 'wasm-unsafe-eval'" : ''}`, "style-src 'self'"].join('; ');
// A real 404 is matched by Cloudflare against the REQUESTED path (which has no per-page rule), so 404.html carries its
// policy in a <meta> too (frame-ancestors is not allowed in a meta policy and is simply left out there).
const META_CSP = `<meta http-equiv="Content-Security-Policy" content="${cspPage(false, true)}">`;
// /app/* (the copied 7.1 client, now with its script and style in files): wasm for the OxiUI core, blob: for the
// media layer / canvas helpers. Still no inline script or style, no remote origins.
const cspApp = () => [...CSP_BASE.map((d) => (d.startsWith('img-src') ? "img-src 'self' data: blob:" : d)), "script-src 'self' 'wasm-unsafe-eval'", "style-src 'self'", "media-src 'self' blob:", "worker-src 'self' blob:"].join('; ');

// Cache-Control (same discipline as the CSP: Cloudflare Pages does NOT let a later rule replace an earlier one, the
// values of every matching rule for the same header name are JOINED with a comma; so a hashed file must match exactly one
// rule that sets Cache-Control). Hashed directories get one explicit rule each (`/app/<hash>/*`, `/play/<hash>/*`,
// `/assets/<hash>/*`: immutable); every unhashed entry point (HTML, /app/, pages.json, licenses) gets its own non-overlapping
// rule (`max-age=0, must-revalidate`). No broad `/app/*` or `/assets/*` rule sets Cache-Control. sites/check.mjs enforces it.
const CC_IMMUTABLE = 'public, max-age=31536000, immutable';
const CC_REVALIDATE = 'public, max-age=0, must-revalidate';
// The worker script runs the visitor's program, so its own response carries a policy (workers use the CSP of their script):
// it may load itself, the runner module and the runner wasm, and nothing else.
const cspWorker = () => ["default-src 'none'", "script-src 'self' 'wasm-unsafe-eval'", "connect-src 'self'"].join('; ');

function headers(htmlPaths, out, workerPath, splats = []) {
  const pageRules = htmlPaths.map(({ p, wasm }) => `${p}\n  Content-Security-Policy: ${cspPage(wasm)}\n  Cache-Control: ${CC_REVALIDATE}\n`).join('\n');
  // generated sections (course lessons, reference pages): ONE rule per language directory, not one per page (Cloudflare allows 100 rules)
  const splatRules = splats.map((p) => `${p}\n  Content-Security-Policy: ${cspPage(false)}\n  Cache-Control: ${CC_REVALIDATE}\n`).join('\n');
  const llms = fs.existsSync(path.join(out, 'llms.txt')) ? `/llms.txt\n  Cache-Control: ${CC_REVALIDATE}\n  Content-Type: text/plain; charset=utf-8\n\n` : '';
  // Atom feeds (8.Blog): served as application/atom+xml (the /blog/* splat rule gives them CSP and Cache-Control)
  const feeds = splats.filter((p) => p.endsWith('/blog/*')).map((p) => `${p.slice(0, -1)}feed.xml\n  Content-Type: application/atom+xml; charset=utf-8\n\n`).join('');
  const hashed = [];
  for (const top of ['app', 'play', 'assets']) {
    const d = path.join(out, top);
    if (!fs.existsSync(d)) continue;
    for (const n of fs.readdirSync(d).sort()) if (/^[0-9a-f]{10}$/.test(n) && fs.statSync(path.join(d, n)).isDirectory()) hashed.push(`/${top}/${n}/*`);
  }
  const hasApp = fs.existsSync(path.join(out, 'app/index.html'));
  const appRules = hasApp ? `/app/
  Content-Security-Policy: ${cspApp()}
  Cache-Control: ${CC_REVALIDATE}

/app/index.html
  Cache-Control: ${CC_REVALIDATE}

/app/licenses/*
  Cache-Control: ${CC_REVALIDATE}

/app/pages.json
  Cache-Control: public, max-age=300, must-revalidate

/app/*
  Content-Security-Policy: ${cspApp()}

` : '';
  return `# Cloudflare Pages headers (see sites/DEPLOY.md). Rules MERGE (same header name from several rules is JOINED): never give a path a second Content-Security-Policy or a second Cache-Control.
/*
  X-Content-Type-Options: nosniff
  Referrer-Policy: strict-origin-when-cross-origin
  Permissions-Policy: accelerometer=(), camera=(), display-capture=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=()

# One CSP per HTML page (strict: no inline script or style, own origin only; 'wasm-unsafe-eval' only on the playground page)
${pageRules}
${splatRules}
${llms}${feeds}${appRules}${workerPath ? `# the playground runner worker script (defence in depth)
${workerPath}
  Content-Security-Policy: ${cspWorker()}

` : ''}# Content-hashed, never changes: one explicit rule per hashed directory
${hashed.map((h) => `${h}\n  Cache-Control: ${CC_IMMUTABLE}\n`).join('\n')}
/app/*.wasm
  Content-Type: application/wasm

/play/*.wasm
  Content-Type: application/wasm
`;
}

for (const s of Object.keys(SITES)) {
  const out = buildSite(s);
  console.log(`built ${s} -> ${path.relative(REPO, out)}`);
}
if (missing.size) {
  const by = {};
  for (const m of missing) { const [l] = m.split(':'); (by[l] ||= []).push(m.slice(l.length + 1)); }
  for (const [l, ks] of Object.entries(by)) console.warn(`i18n: ${l} is missing ${ks.length} key(s) (English shown): ${ks.slice(0, 8).join(', ')}${ks.length > 8 ? ', ...' : ''}`);
}
