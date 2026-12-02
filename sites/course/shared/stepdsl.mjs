// Lesson step blocks (build time, pure). In a lesson text a step is a block
//
//   :::predict
//   id: p1
//   q: What will the program write?
//   code:
//     show("A");
//     show("B");
//   options:
//   - A / B
//   - B / A
//   answer: 1
//   explain: ...
//   :::
//
// `key: value` is a string; `key:` followed by indented lines is a literal block (common indent removed), or a list when its
// first line starts with `- `. Step kinds: predict (choice or value), trace, parsons, faded (see STEP_KINDS).

export const STEP_NAMES = ['predict', 'trace', 'parsons', 'faded'];

/** Read a block body into { key: string | string[] }. */
export function parseBlock(body) {
  const lines = body.replace(/\r\n/g, '\n').split('\n');
  const out = {};
  let i = 0;
  while (i < lines.length) {
    const l = lines[i];
    if (!l.trim()) { i++; continue; }
    const m = /^([a-z][A-Za-z0-9]*):\s?(.*)$/.exec(l);
    if (!m) throw new Error(`step: cannot read line "${l}"`);
    i++;
    if (m[2].trim() !== '' ) { out[m[1]] = m[2].trim(); continue; }
    const blk = [];
    while (i < lines.length && (/^\s/.test(lines[i]) || !lines[i].trim() || /^- /.test(lines[i]))) {
      // a list may start at column 0 ("- item"); a literal block is indented
      if (!lines[i].trim() && (i + 1 >= lines.length || !(/^\s/.test(lines[i + 1]) || /^- /.test(lines[i + 1])))) break;
      blk.push(lines[i++]);
    }
    while (blk.length && !blk[blk.length - 1].trim()) blk.pop();
    if (blk.length && /^\s*- /.test(blk[0])) out[m[1]] = blk.filter((x) => x.trim()).map((x) => x.replace(/^\s*- ?/, '').trimEnd());
    else {
      const indent = Math.min(...blk.filter((x) => x.trim()).map((x) => /^ */.exec(x)[0].length));
      out[m[1]] = blk.map((x) => x.slice(indent)).join('\n');
    }
  }
  return out;
}

const need = (b, k, what) => { if (b[k] === undefined || b[k] === '') throw new Error(`step ${what}: "${k}" is missing`); return b[k]; };
const list = (v) => (Array.isArray(v) ? v : v === undefined ? [] : String(v).split(',').map((s) => s.trim()).filter(Boolean));

/** A block as a normalised step object. Throws a readable error for a malformed step. */
export function buildStep(kind, body) {
  const b = parseBlock(body);
  const id = need(b, 'id', kind);
  const what = `${kind} ${id}`;
  const base = { type: kind, id, q: b.q || '', explain: b.explain || '', slip: b.slip || b.hint || '', tag: b.tag || null }; // `hint` (kids lessons) is an alias of `slip`
  if (!/^[a-z][a-z0-9_]*$/.test(id)) throw new Error(`step ${what}: id must be lower case letters, digits and _`);
  if (kind === 'predict') {
    if (b.options !== undefined) {
      const options = list(b.options);
      const answer = Number(need(b, 'answer', what)) - 1;
      if (!(options.length >= 2 && answer >= 0 && answer < options.length)) throw new Error(`step ${what}: needs 2+ options and answer in 1..${options.length}`);
      const tags = list(b.tags).map((t) => (t === '-' ? null : t));
      // why: one reason per option (elaborated feedback): for the right option why it is right, for a wrong one the likely
      // misconception behind it. Optional here; the CI requires it in the course lessons.
      const why = list(b.why);
      if (why.length && why.length !== options.length) throw new Error(`step ${what}: ${why.length} "why" line(s) for ${options.length} option(s)`);
      return { ...base, mode: 'choice', code: b.code || '', options, answer, tags, why, verify: b.verify || '' };
    }
    // typed answer: `why` (string) is the reason shown with the right answer, `whyWrong` is shown only after a wrong one
    return { ...base, mode: 'value', code: b.code || '', value: String(need(b, 'value', what)), tag: b.tag || null, why: Array.isArray(b.why) ? b.why.join(' ') : b.why || '', whyWrong: b.whyWrong || '' };
  }
  if (kind === 'trace') {
    const vars = list(need(b, 'vars', what));
    const code = need(b, 'code', what);
    const rows = list(need(b, 'rows', what)).map((r) => {
      const parts = r.split('|').map((s) => s.trim());
      const line = Number(parts[0]);
      const cells = parts.slice(1).map((c) => (c === '-' ? { given: true, v: '' } : c.startsWith('=') ? { given: true, v: c.slice(1) } : { given: false, v: c }));
      if (!(line >= 1 && cells.length === vars.length)) throw new Error(`step ${what}: row "${r}" needs a line number and ${vars.length} cells`);
      return { line, cells };
    });
    return { ...base, code, vars, rows, sim: b.sim || '' };
  }
  if (kind === 'parsons') {
    const lines = need(b, 'lines', what).split('\n');
    return { ...base, lines, distractors: list(b.distractors) };
  }
  if (kind === 'faded') {
    const code = need(b, 'code', what);
    const answers = list(need(b, 'answers', what)).map((a) => a.split(/\s+\|\s+/).map((s) => s.trim())); // alternatives are separated by " | " (a lone pipe is an answer: ||)
    const gaps = (code.match(/___/g) || []).length;
    if (gaps !== answers.length) throw new Error(`step ${what}: ${gaps} gap(s) but ${answers.length} answer(s)`);
    return { ...base, code, answers };
  }
  throw new Error(`unknown step kind ${kind}`);
}

/** All step blocks of a lesson body, in order. */
export function extractSteps(md) {
  const out = [];
  const re = new RegExp(`^:::(${STEP_NAMES.join('|')})[ \\t]*\\n([\\s\\S]*?)^:::[ \\t]*$`, 'gm');
  for (const m of md.matchAll(re)) out.push(buildStep(m[1], m[2]));
  return out;
}
