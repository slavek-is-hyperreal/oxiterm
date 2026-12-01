// A small, safe Markdown subset for the course and the generated reference pages. No dependencies.
// Everything is escaped; only https/http links become anchors (other links are shown as their text).
// Supported: lesson steps (:::predict, :::trace, :::parsons, :::faded: see shared/stepdsl.mjs), # headings (level shifted by `shift`), paragraphs, "- ", "* " and "1. " lists (API lists "`sig` — text" get .api layout), ``` fences, | tables, > quotes,
// ":::details Title" ... ":::" folds, ":::compare" (fences side by side), a lone ```oxs-err OXS-Exxxx fence (captioned "rejected"), **bold**, *italic*, `code`, short inline TeX ($\\le 1$, $10^6$); whole-line HTML comments are dropped.

import { STEP_NAMES } from './shared/stepdsl.mjs';

export const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

// Inline TeX as written in the docs for GitHub ($\le 1$, $10^6$, $O(n)$, $-\infty$): shown as plain text with
// Unicode symbols and superscripts. Only short formula-like spans; anything else between dollars is left alone.
const TEX = { '\\le': '≤', '\\ge': '≥', '\\lt': '<', '\\gt': '>', '\\infty': '∞', '\\cdot': '·', '\\times': '×', '\\ne': '≠', '\\approx': '≈', '\\log': 'log' };
const SUP = { 0: '⁰', 1: '¹', 2: '²', 3: '³', 4: '⁴', 5: '⁵', 6: '⁶', 7: '⁷', 8: '⁸', 9: '⁹', '-': '⁻', n: 'ⁿ' };
export function texToText(f) {
  let t = f.replace(/\{,\}/g, ',').replace(/\\[a-z]+/g, (c) => TEX[c] ?? c.slice(1));
  t = t.replace(/\^\{?([0-9n-]+)\}?/g, (_, e) => [...e].map((ch) => SUP[ch] ?? ch).join(''));
  return t.replace(/\s*([≤≥≠≈×<>])\s*/g, ' $1 ').replace(/\s+/g, ' ').trim();
}
const mathSpans = (t) => t.replace(/\$([^$\s](?:[^$\n]{0,38}[^$\s])?)\$(?!\d)/g, (all, f) => (/^[-+\\A-Za-z0-9^_{}()=<>.,·\s]+$/.test(f) && /[\\^()0-9]/.test(f) ? texToText(f) : all));

export function inlineMd(s) {
  const codes = [];
  let t = String(s).replace(/`([^`]+)`/g, (_, c) => { codes.push(c); return `\u0000${codes.length - 1}\u0000`; });
  t = esc(mathSpans(t));
  t = t.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (_, text, href) => {
    const u = href.replace(/&amp;/g, '&');
    return /^(https?:\/\/[^\s"<>]+|\/reference\/codes\/OXS-[A-Z]\d{4}\/)$/.test(u) ? `<a href="${esc(u)}" rel="noopener">${text}</a>` : text;
  });
  t = t.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>').replace(/(^|[\s(])\*([^*\s][^*]*)\*(?=[\s).,;:!?]|$)/g, '$1<em>$2</em>');
  return t.replace(/\u0000(\d+)\u0000/g, (_, i) => `<code>${esc(codes[Number(i)])}</code>`);
}

/** `opts.fence(lang, code)` may return HTML for a code block (e.g. the site's <pre class="code">); default is a plain <pre>. */
export function mdToHtml(md, opts = {}) {
  const shift = opts.shift ?? 0;
  const fence = opts.fence || ((lang, code) => `<pre class="code" data-lang="${esc(lang)}" tabindex="0"><code>${esc(code)}</code></pre>`);
  // HTML comments (markers such as <!-- ULP_TABLE_START --> for doc tooling) are never shown; fences are kept as is.
  const lines = md.replace(/\r\n/g, '\n').split('\n').filter((l, k, all) => {
    if (!/^\s*<!--.*-->\s*$/.test(l)) return true;
    return all.slice(0, k).filter((x) => /^```/.test(x)).length % 2 === 1;
  });
  const out = [];
  const slug = opts.slug || ((t) => t.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, ''));
  const used = new Set();
  let i = 0;
  const startsBlock = (l) => /^(#{1,6} |```|\|.*\||[-*] |\d+\. |> |:::)/.test(l);
  while (i < lines.length) {
    const l = lines[i];
    if (!l.trim()) { i++; continue; }
    if (/^ {0,3}([-*_])( *\1){2,} *$/.test(l)) { out.push('<hr>'); i++; continue; }
    let m;
    if ((m = /^(#{1,6}) (.*)$/.exec(l))) {
      const lvl = Math.min(6, m[1].length + shift);
      let id = slug(m[2].replace(/[`*]/g, '')) || 'h';
      const base = id; let n = 2;
      while (used.has(id)) id = `${base}-${n++}`;
      used.add(id);
      out.push(`<h${lvl} id="${esc(id)}">${inlineMd(m[2])}</h${lvl}>`); i++; continue;
    }
    if ((m = /^:::compare\s*$/.exec(l))) {
      // two or more fences side by side (stacked on a phone): ```ts is the TypeScript column, ```oxs the OxiScript one
      const cols = []; i++;
      while (i < lines.length && !/^:::\s*$/.test(lines[i])) {
        const f = /^```\s*([\w-]*)/.exec(lines[i++]);
        if (!f) continue;
        const code = [];
        while (i < lines.length && !/^```\s*$/.test(lines[i])) code.push(lines[i++]);
        i++;
        cols.push(`<figure><figcaption>${f[1] === 'ts' ? 'TypeScript' : 'OxiScript'}</figcaption>${fence(f[1] || 'text', code.join('\n'))}</figure>`);
      }
      i++;
      out.push(`<div class="compare">${cols.join('')}</div>`);
      continue;
    }
    if ((m = /^```\s*oxs-err\s+(OXS-[A-Z]\d{4})\s*$/.exec(l))) {
      // a rejected example: captioned with the reason code (linked to its page)
      const code = []; i++;
      while (i < lines.length && !/^```\s*$/.test(lines[i])) code.push(lines[i++]);
      i++;
      out.push(`<figure class="rejected"><figcaption>${esc(opts.rejected || 'Rejected by the checker:')} <a href="/reference/codes/${m[1]}/"><code>${m[1]}</code></a></figcaption>${fence('oxs-err', code.join('\n'))}</figure>`);
      continue;
    }
    if ((m = /^```\s*([\w-]*)/.exec(l))) {
      const code = []; i++;
      while (i < lines.length && !/^```\s*$/.test(lines[i])) code.push(lines[i++]);
      i++;
      out.push(fence(m[1] || 'text', code.join('\n')));
      continue;
    }
    if ((m = new RegExp(`^:::(${STEP_NAMES.join('|')})\\s*$`).exec(l))) {
      // a lesson step (predict, trace, parsons, faded): opts.step turns its block into the placeholder of the page
      const inner = []; i++;
      while (i < lines.length && !/^:::\s*$/.test(lines[i])) inner.push(lines[i++]);
      i++;
      out.push(opts.step ? opts.step(m[1], inner.join('\n')) : '');
      continue;
    }
    if ((m = /^:::details\s*(.*)$/.exec(l))) {
      const inner = []; i++;
      while (i < lines.length && !/^:::\s*$/.test(lines[i])) inner.push(lines[i++]);
      i++;
      out.push(`<details class="hint"><summary>${inlineMd(m[1] || 'Hint')}</summary>${mdToHtml(inner.join('\n'), { ...opts, shift })}</details>`);
      continue;
    }
    if (/^\|.*\|\s*$/.test(l) && /^\|[\s:|-]+\|?\s*$/.test(lines[i + 1] || '')) {
      const cells = (r) => r.trim().replace(/^\||\|$/g, '').split(/(?<!\\)\|/).map((c) => c.replace(/\\\|/g, '|').trim());
      const head = cells(l); i += 2;
      const rows = [];
      while (i < lines.length && /^\|.*\|\s*$/.test(lines[i])) rows.push(cells(lines[i++]));
      out.push(`<div class="tablewrap"><table><thead><tr>${head.map((h) => `<th scope="col">${inlineMd(h)}</th>`).join('')}</tr></thead><tbody>${rows.map((r) => `<tr>${r.map((c) => `<td>${inlineMd(c)}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`);
      continue;
    }
    if (/^([-*] |\d+\. )/.test(l)) {
      const ordered = /^\d/.test(l);
      const items = [];
      while (i < lines.length && /^([-*] |\d+\. )/.test(lines[i])) {
        let t = lines[i++].replace(/^([-*] |\d+\. )/, '');
        const sub = [];
        while (i < lines.length && (/^ {2,}\S/.test(lines[i]) || (sub.length && !lines[i].trim() && /^ {2,}[-*] /.test(lines[i + 1] || '')))) {
          // an indented "- " / "* " starts a nested list: everything indented from there on belongs to it
          if (sub.length || /^ {2,}[-*] /.test(lines[i])) sub.push(lines[i++].replace(/^ {2,4}/, ''));
          else t += ' ' + lines[i++].trim();
        }
        items.push(sub.length ? { t, sub: mdToHtml(sub.join('\n'), { ...opts, shift }) } : t);
      }
      const tag = ordered ? 'ol' : 'ul';
      // API entries ("`sig`, `sig2` — what it does"): signatures on their own line(s), the description below.
      const api = (t) => typeof t === 'string' && /^((?:`[^`]+`(?:,\s*)?)+)\s+—\s+(.*)$/.exec(t);
      const li = (t) => (typeof t === 'string' ? `<li>${inlineMd(t)}</li>` : `<li>${inlineMd(t.t)}${t.sub}</li>`);
      if (!ordered && items.length > 1 && items.filter(api).length >= items.length / 2) {
        out.push(`<ul class="api">${items.map((t) => {
          const a = api(t);
          if (!a) return li(t);
          const sigs = a[1].match(/`[^`]+`/g).map((c) => `<code>${esc(c.slice(1, -1))}</code>`).join('');
          return `<li><div class="sig">${sigs}</div><div class="desc">${inlineMd(a[2])}</div></li>`;
        }).join('')}</ul>`);
        continue;
      }
      out.push(`<${tag}>${items.map(li).join('')}</${tag}>`);
      continue;
    }
    if (/^> /.test(l)) {
      const q = [];
      while (i < lines.length && /^> ?/.test(lines[i])) q.push(lines[i++].replace(/^> ?/, ''));
      out.push(`<blockquote class="note">${inlineMd(q.join(' '))}</blockquote>`);
      continue;
    }
    const para = [];
    while (i < lines.length && lines[i].trim() && !(para.length && startsBlock(lines[i]))) para.push(lines[i++].trim());
    out.push(`<p>${inlineMd(para.join(' '))}</p>`);
  }
  return out.join('\n');
}

/** A lesson file: `---` front matter (flat `key: value`, plus `checks:` with indented `name: label` lines), then the body. */
export function parseLesson(text) {
  const m = /^---\n([\s\S]*?)\n---\n?([\s\S]*)$/.exec(text.replace(/\r\n/g, '\n'));
  if (!m) throw new Error('lesson file has no front matter');
  const meta = { checks: {} };
  let inChecks = false;
  for (const line of m[1].split('\n')) {
    if (!line.trim()) continue;
    if (inChecks && /^\s+\S/.test(line)) {
      const c = /^\s+(check_\w+):\s*(.*)$/.exec(line);
      if (!c) throw new Error(`bad check line: ${line}`);
      meta.checks[c[1]] = c[2];
      continue;
    }
    inChecks = false;
    const k = /^(\w+):\s*(.*)$/.exec(line);
    if (!k) throw new Error(`bad front matter line: ${line}`);
    if (k[1] === 'checks') inChecks = true; else meta[k[1]] = k[2];
  }
  return { meta, body: m[2].trim() };
}
