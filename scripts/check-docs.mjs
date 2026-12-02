#!/usr/bin/env node
// Documentation drift check (docs/process/documentation-is-done.md). Fast (< 5 s), no network, no build.
//
//   node scripts/check-docs.mjs            run every check, exit 1 on a finding
//   node scripts/check-docs.mjs --notes    also print the informational notes (registry codes never mentioned in code)
//
// Checks:
//   status    every stage in the status tables of docs/roadmap/{oxiscript,oxiui}.md has one stage heading whose
//             "(status ...)" and "Status:" line agree with the table; no stage heading without a table row
//   codes     every OXS-xNNNN named in Rust sources, docs, skills and templates exists in oxiscript-abi/registry/codes.txt;
//             every registry code is mentioned somewhere outside the registry (else it is listed as a note)
//   links     every relative markdown link and every backticked repo path in the tracked docs points at a tracked
//             file or directory, and every `#anchor` exists in the target markdown file
//   public    docs/roadmap/public/{,pl/}{oxiui,oxiscript}.md describe the same stage ids (sites/build.mjs checks this
//             too, but only when the sites are built)
//   version   the newest released "## OxiScript x.y.z" heading of CHANGELOG.md equals the version of every oxiscript crate
//
// Allowlist: scripts/check-docs.allow (one `check|needle|reason` per line). A finding whose text contains the needle is
// dropped; the reason is mandatory, so an exception is always explained.
import { execFileSync } from 'node:child_process';
import { readFileSync, existsSync, statSync } from 'node:fs';
import { dirname, join, normalize, posix } from 'node:path';

const ROOT = execFileSync('git', ['rev-parse', '--show-toplevel'], { encoding: 'utf8' }).trim();
const rd = (p) => readFileSync(join(ROOT, p), 'utf8');
const tracked = execFileSync('git', ['ls-files', '-z'], { cwd: ROOT, encoding: 'utf8', maxBuffer: 1 << 28 }).split('\0').filter(Boolean);
const trackedSet = new Set(tracked);
const trackedDirs = new Set();
for (const f of tracked) { let d = posix.dirname(f); while (d !== '.' && !trackedDirs.has(d)) { trackedDirs.add(d); d = posix.dirname(d); } }
const exists = (p) => trackedSet.has(p) || trackedDirs.has(p);

const findings = [];
const notes = [];
const add = (check, msg) => findings.push({ check, msg });

// ---- allowlist
const allow = [];
if (existsSync(join(ROOT, 'scripts/check-docs.allow'))) {
  for (const [i, line] of rd('scripts/check-docs.allow').split('\n').entries()) {
    if (!line.trim() || line.startsWith('#')) continue;
    const parts = line.split('|');
    if (parts.length < 3 || !parts[2].trim()) { add('allow', `scripts/check-docs.allow:${i + 1}: need "check|needle|reason" with a reason`); continue; }
    allow.push({ check: parts[0].trim(), needle: parts[1].trim(), used: false });
  }
}

// ---- markdown helpers
const stripCode = (s) => s.replace(/^```[\s\S]*?^```/gm, (m) => m.replace(/[^\n]/g, ' '));
function parseTables(md) {
  const lines = md.split('\n'); const out = [];
  for (let i = 0; i < lines.length; i++) {
    if (!lines[i].startsWith('|') || !/^\|[\s:|-]+\|?\s*$/.test(lines[i + 1] || '')) continue;
    const cells = (l) => l.replace(/^\||\|\s*$/g, '').split(/(?<!\\)\|/).map((c) => c.trim());
    const head = cells(lines[i]); const rows = [];
    let j = i + 2; while (j < lines.length && lines[j].startsWith('|')) { rows.push(cells(lines[j])); j++; }
    out.push({ head, rows, line: i + 1 }); i = j;
  }
  return out;
}
const stripAnchors = (s) => s.replace(/<a id="[^"]*"><\/a>/g, '').trim();
const norm = (s) => { s = s.replace(/[*_`]/g, '').trim().toLowerCase(); return /^done\b/.test(s) ? 'done' : /^in[- ]progress|^in review/.test(s) ? 'in-progress' : /^todo/.test(s) ? 'todo' : /^idea/.test(s) ? 'idea' : /^blocked/.test(s) ? 'blocked' : /^conditional/.test(s) ? 'conditional' : s.split(/[ ,;(]/)[0]; };
const slug = (h) => h.toLowerCase().replace(/<[^>]*>/g, '').replace(/[`*_]/g, (c) => (c === '_' ? '_' : '')).replace(/[^\p{L}\p{N}\s_-]/gu, '').trim().replace(/\s/g, '-');

// ---------------------------------------------------------------- status
// Heading forms: "#### 8.X Title (todo; ...)" or "#### U.X Title" followed by a "- Status: ..." / "Status: ..." line.
function statusCheck(file) {
  const md = rd(file); const lines = md.split('\n');
  const tables = parseTables(md);
  const st = tables.find((t) => t.head[0] === 'Stage' && t.head[1] === 'Status' && t.head[2] === 'Merged');
  if (!st) { add('status', `${file}: status table (Stage | Status | Merged) not found`); return; }
  const table = new Map();
  for (const r of st.rows) { const id = stripAnchors(r[0]); if (table.has(id)) add('status', `${file}: stage ${id} twice in the status table`); table.set(id, { status: norm(r[1]), raw: r[1], merged: r[2] }); }
  // done rows of oxiui.md section 3 and oxiscript.md section 3 count as done and are not required in the status table
  const heads = new Map(); // id -> {status (from parens), line, bodyStatus}
  for (let i = 0; i < lines.length; i++) {
    const m = /^#{3,5} (\d+\.[A-Za-z0-9-]+|U\.[A-Za-z0-9-]+|\d+\.\d+[a-z]?)\s+(.*)$/.exec(lines[i]);
    if (!m) continue;
    const id = m[1]; const rest = m[2];
    const par = [...rest.matchAll(/\(([^()]*(?:\([^()]*\)[^()]*)*)\)\s*$/g)].map((x) => x[1]);
    const paren = par.length ? par[par.length - 1] : '';
    let body = null;
    for (let j = i + 1; j < lines.length && !/^#{2,5} /.test(lines[j]); j++) { const sm = /^(?:- )?\*{0,2}Status\*{0,2}:\s*(.*)$/.exec(lines[j]); if (sm) body = sm[1]; else { const s2 = /Status:\s*(todo|in progress|in-progress|done|idea|blocked)/i.exec(lines[j]); if (s2 && !body && /^- /.test(lines[j]) && /Depends on|Status/.test(lines[j])) body = s2[1]; } }
    const want = 's-' + id.toLowerCase().replace(/\./g, '-');
    if ((table.has(id) || /^(8|U)\./.test(id)) && !(lines[i - 1] || '').includes(`id="${want}`) && !(lines[i - 2] || '').includes(`id="${want}`)) add('status', `${file}:${i + 1}: stage heading ${id} has no anchor <a id="${want}"></a> (links to #${want} would break)`);
    heads.set(id, { line: i + 1, paren, body, title: rest });
  }
  for (const [id, row] of table) {
    const h = heads.get(id);
    if (!h) { const parent = id.replace(/[a-z]$/, ''); if (row.status === 'done' || (parent !== id && heads.has(parent))) continue; /* done stages live in the section-3 table; 8.S4a-c are parts of the 8.S4 heading */ add('status', `${file}: stage ${id} is in the status table (${row.status}) but has no stage heading "#### ${id} ..."`); continue; }
    const same = (a, b) => a === b || (a === 'blocked' && b === 'todo') || (a === 'todo' && b === 'blocked');
    const hs = h.paren ? norm(h.paren.replace(/^never run;\s*/, '')) : '';
    const known = ['done', 'in-progress', 'todo', 'idea', 'blocked', 'conditional'];
    if (hs && known.includes(hs) && !same(hs, row.status)) add('status', `${file}:${h.line}: ${id} heading says "${h.paren}" but the status table says "${row.raw}" (${row.merged})`);
    if (h.body) { const bs = norm(h.body); if (known.includes(bs) && !same(bs, row.status)) add('status', `${file}:${h.line}: ${id} "Status:" line says "${h.body.slice(0, 60)}" but the status table says "${row.raw.slice(0, 60)}"`); }
    if (row.status === 'done' && !/[0-9a-f]{7}/.test(row.merged)) add('status', `${file}: ${id} is done but the Merged cell "${row.merged}" has no commit hash`);
  }
  for (const [id, h] of heads) {
    if (!table.has(id) && !(id.startsWith('8.') || id.startsWith('U.') || /^\d/.test(id))) continue;
    if (!table.has(id) && !(table.has(id + 'a')) && h.paren && /(todo|in progress|idea)/.test(h.paren)) add('status', `${file}:${h.line}: stage heading ${id} ("${h.paren.slice(0, 40)}") has no row in the status table`);
  }
  return { table, heads };
}
for (const f of ['docs/roadmap/oxiscript.md', 'docs/roadmap/oxiui.md']) statusCheck(f);

// ---------------------------------------------------------------- codes
const registry = new Set([...rd('oxiscript/oxiscript-abi/registry/codes.txt').matchAll(/^code (OXS-[A-Z]\d{4})$/gm)].map((m) => m[1]));
const CODE = /OXS-[EWPLI]\d{4}/g;
const codeFiles = tracked.filter((f) => /\.(rs|md|oxs|txt|toml|mjs|json|idl|thtml)$/.test(f) && !f.startsWith('sites/blog/') && !f.startsWith('docs/history/') && !f.startsWith('docs/research/') && f !== 'oxiscript/oxiscript-abi/registry/codes.txt' && !f.endsWith('/package-lock.json') && !f.startsWith('oxiscript/rustlib/') && !/\.min\./.test(f));
const mentioned = new Map(); // code -> first file
for (const f of codeFiles) {
  let t; try { t = rd(f); } catch { continue; }
  if (t.length > 3_000_000) continue;
  for (const m of t.matchAll(CODE)) {
    const c = m[0];
    if (!mentioned.has(c)) mentioned.set(c, new Set());
    mentioned.get(c).add(f);
  }
}
const SENTINELS = new Set(['OXS-E0000', 'OXS-E9999', 'OXS-P0001', 'OXS-P9999']); // test placeholders
for (const [c, fs] of mentioned) if (!registry.has(c) && !SENTINELS.has(c)) add('codes', `${c} is named in ${[...fs].slice(0, 3).join(', ')} but is not in oxiscript-abi/registry/codes.txt`);
for (const c of [...registry].sort()) if (!mentioned.has(c)) notes.push(`registry code ${c} is not named anywhere outside the registry (planned, or emitted through a computed string)`);

// ---------------------------------------------------------------- links
const mdFiles = tracked.filter((f) => f.endsWith('.md') && !f.startsWith('sites/blog/') && !f.startsWith('sites/course/') && !f.startsWith('docs/history/') && !f.startsWith('docs/research/') && !f.startsWith('docs/stages/') && !f.includes('node_modules/') && !f.startsWith('test_screenshots/') && !f.startsWith('oxiscript/oxiscript-cli/tests/'));
const anchorCache = new Map();
function anchorsOf(file) {
  if (anchorCache.has(file)) return anchorCache.get(file);
  const t = rd(file); const set = new Set(); const seen = new Map();
  for (const m of t.matchAll(/<a id="([^"]+)"/g)) set.add(m[1]);
  for (const m of stripCode(t).matchAll(/^#{1,6}\s+(.*?)\s*#*$/gm)) { let s = slug(m[1]); const n = seen.get(s) || 0; seen.set(s, n + 1); set.add(n ? `${s}-${n}` : s); }
  anchorCache.set(file, set); return set;
}
const PATH_ROOTS = ['docs/', 'oxiscript/', 'scripts/', 'sites/', 'editors/', 'examples/', 'oxiterm-', 'apps/', 'deploy/', '.github/', '.claude/', 'bench/'];
const SKIP_PATH = /[*<>{}$]|\.\.\.|\bXXX\b|^(?:docs|oxiscript)\/?$/;
for (const f of mdFiles) {
  const text = stripCode(rd(f)); const dir = posix.dirname(f);
  // markdown links
  for (const m of text.matchAll(/\[[^\]]*\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g)) {
    let tgt = m[1]; if (/^(https?:|mailto:|tel:|data:)/.test(tgt)) continue;
    const [pathPart, anchor] = tgt.split('#');
    const line = text.slice(0, m.index).split('\n').length;
    let resolved = pathPart ? posix.normalize(pathPart.startsWith('/') ? pathPart.slice(1) : posix.join(dir, pathPart)) : f;
    if (resolved.endsWith('/')) resolved = resolved.slice(0, -1);
    if (pathPart && !exists(resolved)) { add('links', `${f}:${line}: link target ${tgt} does not exist`); continue; }
    if (anchor && resolved.endsWith('.md') && trackedSet.has(resolved) && !anchorsOf(resolved).has(anchor) && !anchorsOf(resolved).has(decodeURIComponent(anchor))) add('links', `${f}:${line}: anchor #${anchor} not found in ${resolved}`);
  }
  // backticked repo paths (not in docs/history, not placeholders)
  for (const m of text.matchAll(/`([^`\n]+)`/g)) {
    let p = m[1].trim().replace(/[.,;:]+$/, '').replace(/:\d+(?:[-,]\d+)*$/, '').replace(/#.*$/, '');
    if (p.includes(' ') || SKIP_PATH.test(p) || !(PATH_ROOTS.some((r) => p.startsWith(r)) || /^[a-z0-9._-]+\/SKILL\.md$/.test(p))) continue;
    if (!/[A-Za-z0-9_]$/.test(p) && !p.endsWith('/')) continue;
    if (p.startsWith('oxiterm-') && !p.includes('/')) continue; // a crate name, not a path
    if (/^docs\/stages\/[^/]+$/.test(p) || true) { /* directories count */ }
    const q = p.endsWith('/') ? p.slice(0, -1) : p;
    if (exists(q) || exists(posix.join(dir, q))) continue;
    const line = text.slice(0, m.index).split('\n').length;
    add('links', `${f}:${line}: path \`${p}\` does not exist`);
  }
}

// ---------------------------------------------------------------- public roadmaps
function publicIds(file) {
  const t = rd(file); const ids = new Set();
  const tab = parseTables(t).find((x) => x.head[0] === 'Stage');
  if (!tab) { add('public', `${file}: table "Stage | Name | ..." not found`); return ids; }
  for (const r of tab.rows) ids.add(stripAnchors(r[0]));
  return ids;
}
for (const site of ['oxiui', 'oxiscript']) {
  const en = publicIds(`docs/roadmap/public/${site}.md`); const pl = publicIds(`docs/roadmap/public/pl/${site}.md`);
  for (const id of en) if (!pl.has(id)) add('public', `docs/roadmap/public/pl/${site}.md has no row for stage ${id} (English has it)`);
  for (const id of pl) if (!en.has(id)) add('public', `docs/roadmap/public/${site}.md has no row for stage ${id} (Polish has it)`);
  const full = parseTables(rd(`docs/roadmap/${site}.md`)).find((t) => t.head[0] === 'Stage' && t.head[1] === 'Status' && t.head[2] === 'Merged');
  if (full) for (const r of full.rows) { const id = stripAnchors(r[0]); if (!en.has(id)) add('public', `docs/roadmap/public/${site}.md has no row for stage ${id} (it is in the status table)`); }
}

// ---------------------------------------------------------------- version
{
  const cl = rd('CHANGELOG.md');
  const m = /^## OxiScript (\d+\.\d+\.\d+)\b/m.exec(cl);
  if (!m) add('version', 'CHANGELOG.md: no "## OxiScript x.y.z" heading');
  else {
    for (const f of tracked.filter((x) => /^oxiscript\/oxiscript-[^/]+\/Cargo\.toml$/.test(x))) {
      const v = /^version = "([^"]+)"$/m.exec(rd(f));
      if (v && v[1] !== m[1]) add('version', `${f} is ${v[1]} but the newest released CHANGELOG heading is OxiScript ${m[1]}`);
    }
    const tags = execFileSync('git', ['tag', '--list', 'oxiscript-v*'], { cwd: ROOT, encoding: 'utf8' }).trim();
    if (tags && !tags.split('\n').includes(`oxiscript-v${m[1]}`)) notes.push(`git tag oxiscript-v${m[1]} not found locally (tags may not be fetched)`);
  }
}

// ---------------------------------------------------------------- report
const kept = findings.filter((f) => {
  const a = allow.find((x) => (x.check === f.check || x.check === '*') && f.msg.includes(x.needle));
  if (a) { a.used = true; return false; }
  return true;
});
for (const a of allow) if (!a.used && a.check !== 'allow') kept.push({ check: 'allow', msg: `scripts/check-docs.allow: entry "${a.check}|${a.needle}" matches nothing (remove it)` });
if (process.argv.includes('--notes')) for (const n of notes) console.log(`note: ${n}`);
for (const f of kept) console.log(`${f.check}: ${f.msg}`);
console.log(kept.length ? `\ncheck-docs: ${kept.length} finding(s)` : `check-docs: ok (${tracked.length} tracked files, ${registry.size} registry codes, ${mdFiles.length} markdown files)`);
process.exit(kept.length ? 1 : 0);
