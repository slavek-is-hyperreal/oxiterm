// A small, safe Markdown subset for the course and the generated reference pages. No dependencies.
// Everything is escaped; only https/http links become anchors (other links are shown as their text).
// Supported: # headings (level shifted by `shift`), paragraphs, "- " and "1. " lists, ``` fences, | tables, > quotes,
// ":::details Title" ... ":::" folds, **bold**, *italic*, `code`.

export const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

export function inlineMd(s) {
  const codes = [];
  let t = String(s).replace(/`([^`]+)`/g, (_, c) => { codes.push(c); return `\u0000${codes.length - 1}\u0000`; });
  t = esc(t);
  t = t.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (_, text, href) => {
    const u = href.replace(/&amp;/g, '&');
    return /^https?:\/\/[^\s"<>]+$/.test(u) ? `<a href="${esc(u)}" rel="noopener">${text}</a>` : text;
  });
  t = t.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>').replace(/(^|[\s(])\*([^*\s][^*]*)\*(?=[\s).,;:!?]|$)/g, '$1<em>$2</em>');
  return t.replace(/\u0000(\d+)\u0000/g, (_, i) => `<code>${esc(codes[Number(i)])}</code>`);
}

/** `opts.fence(lang, code)` may return HTML for a code block (e.g. the site's <pre class="code">); default is a plain <pre>. */
export function mdToHtml(md, opts = {}) {
  const shift = opts.shift ?? 0;
  const fence = opts.fence || ((lang, code) => `<pre class="code" data-lang="${esc(lang)}" tabindex="0"><code>${esc(code)}</code></pre>`);
  const lines = md.replace(/\r\n/g, '\n').split('\n');
  const out = [];
  const slug = opts.slug || ((t) => t.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, ''));
  const used = new Set();
  let i = 0;
  const startsBlock = (l) => /^(#{1,6} |```|\|.*\||- |\d+\. |> |:::)/.test(l);
  while (i < lines.length) {
    const l = lines[i];
    if (!l.trim()) { i++; continue; }
    let m;
    if ((m = /^(#{1,6}) (.*)$/.exec(l))) {
      const lvl = Math.min(6, m[1].length + shift);
      let id = slug(m[2].replace(/[`*]/g, '')) || 'h';
      const base = id; let n = 2;
      while (used.has(id)) id = `${base}-${n++}`;
      used.add(id);
      out.push(`<h${lvl} id="${esc(id)}">${inlineMd(m[2])}</h${lvl}>`); i++; continue;
    }
    if ((m = /^```\s*([\w-]*)/.exec(l))) {
      const code = []; i++;
      while (i < lines.length && !/^```\s*$/.test(lines[i])) code.push(lines[i++]);
      i++;
      out.push(fence(m[1] || 'text', code.join('\n')));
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
    if (/^(- |\d+\. )/.test(l)) {
      const ordered = /^\d/.test(l);
      const items = [];
      while (i < lines.length && /^(- |\d+\. )/.test(lines[i])) {
        let t = lines[i++].replace(/^(- |\d+\. )/, '');
        while (i < lines.length && /^ {2,}\S/.test(lines[i])) t += ' ' + lines[i++].trim();
        items.push(t);
      }
      const tag = ordered ? 'ol' : 'ul';
      out.push(`<${tag}>${items.map((t) => `<li>${inlineMd(t)}</li>`).join('')}</${tag}>`);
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
