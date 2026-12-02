// Lesson steps in the browser: predict, trace, parsons, faded (course plan v2, 5.1). The logic is in steps-core.mjs.
// Everything is built with the DOM API (no inline styles or handlers: the page CSP forbids them). Every control is a real
// button, input or radio, so the keyboard works without a mouse; Parsons lines move with buttons or Alt+Arrow keys.
// No step is a grade: a step says what matches and what does not, and a learner can always show the answer after trying.
import { checkPredict, checkTrace, shuffleIndexes, checkParsons, checkFaded, splitGaps } from './steps-core.mjs';
import { parsePicOption } from './draw.mjs';

const SHOW_ANSWER_AFTER = 2;   // tries before "show the answer" appears (a guess; the plan has no number)

function el(tag, attrs = {}, ...kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === false || v === null || v === undefined) continue;
    if (k === 'class') e.className = v; else if (k === 'html') e.innerHTML = v; else e.setAttribute(k, v === true ? '' : String(v));
  }
  for (const c of kids) if (c !== null && c !== undefined) e.append(c.nodeType ? c : document.createTextNode(String(c)));
  return e;
}
const escHtml = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const fill = (s, o) => String(s).replace(/\{(\w+)\}/g, (_, k) => (k in o ? o[k] : `{${k}}`));
const codeBlock = (text) => el('pre', { class: 'code', tabindex: '0' }, el('code', {}, text));

/** `html(step.q)` etc. are escaped inline Markdown made at build time (md.mjs inlineMd), so innerHTML is safe here. */
export function mountSteps(root, steps, L, msgs, onEvent = () => {}, ext = null) {
  const byId = new Map(steps.map((s) => [s.id, s]));
  const done = new Set();
  const total = steps.length;
  const progress = root.querySelector('[data-steps-progress]');
  const mark = (id) => { done.add(id); if (progress) progress.textContent = fill(L.stepsDone, { n: done.size, m: total }); };
  if (progress) progress.textContent = fill(L.stepsDone, { n: 0, m: total });
  for (const host of root.querySelectorAll('.step[data-step-id]')) {
    const s = byId.get(host.dataset.stepId);
    if (!s) continue;
    host.textContent = '';
    const build = { predict, trace, parsons, faded }[s.type];
    build(host, s, L, msgs, (ev) => { onEvent({ id: s.id, kind: s.type, ...ev }); if (ev.finished) mark(s.id); }, ext);
  }
}

function heading(host, s, L, key) {
  const h = el('p', { class: 'step-kind' }, L[key]);
  host.append(h);
  if (s.q) host.append(el('p', { class: 'step-q', html: s.q }));
}

function result(host, ok, text, extra) {
  let r = host.querySelector('.step-result');
  if (!r) { r = el('div', { class: 'step-result', role: 'status', 'aria-live': 'polite' }); host.append(r); }
  r.textContent = '';
  r.dataset.state = ok ? 'ok' : 'todo';
  r.append(el('p', { class: 'step-verdict' }, text));
  if (extra) for (const e of extra) r.append(e);
}

/** After a failed Check: the likely slip (a misconception named in plain words), when the lesson has one; else the sentence of the step's `tag:` misconception. */
function slipOf(s, L, msgs) {
  if (s.slip) return [el('p', { class: 'step-slip' }, el('strong', {}, L.stepSlip + ' '), el('span', { html: s.slip }))];
  if (s.tag && msgs && msgs.tags[s.tag]) return [el('p', { html: escHtml(msgs.tags[s.tag]).replace(/`([^`]+)`/g, '<code>$1</code>') })];
  return null;
}

// ---- predict
function predict(host, s, L, msgs, emit, ext) {
  host.dataset.kind = 'predict';
  heading(host, s, L, 'stepPredict');
  if (s.code) host.append(codeBlock(s.code));
  const form = el('form', { class: 'step-form', novalidate: true });
  const group = el('fieldset', { class: 'step-options' }, el('legend', { class: 'sr' }, s.q ? s.q.replace(/<[^>]+>/g, '') : L.stepPredict));
  let getAnswer;
  if (s.mode === 'choice') {
    s.options.forEach((o, i) => {
      const id = `${s.id}-o${i}`;
      const pic = parsePicOption(o);
      if (pic) {
        // a picture choice (drawing lessons): a canvas drawn by the page from the option's own program, plus a text alternative
        const cv = el('canvas', { class: 'pic-canvas pic-opt', width: '160', height: '120', role: 'img', 'aria-label': pic.alt });
        const lab = el('label', { for: id, class: 'pic-label' }, el('span', { class: 'pic-name' }, fill(L.picOption, { n: i + 1 })), cv, el('span', { class: 'pic-alt' }, pic.alt));
        group.append(el('div', { class: 'step-opt step-pic' }, el('input', { type: 'radio', name: s.id, id, value: String(i) }), lab));
        if (ext && ext.picture) ext.picture(pic.code).then((r) => { if (r) { cv.width = r.w; cv.height = r.h; cv.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(r.pixels.buffer, r.pixels.byteOffset, r.pixels.length), r.w, r.h), 0, 0); } }).catch(() => {});
        return;
      }
      group.append(el('div', { class: 'step-opt' }, el('input', { type: 'radio', name: s.id, id, value: String(i) }), el('label', { for: id, html: o })));
    });
    getAnswer = () => { const c = form.querySelector('input:checked'); return c ? c.value : null; };
  } else {
    group.append(el('label', { for: `${s.id}-v`, class: 'step-lbl' }, L.stepYourAnswer), el('input', { type: 'text', id: `${s.id}-v`, class: 'step-in', autocomplete: 'off', autocapitalize: 'off', spellcheck: 'false' }));
    getAnswer = () => form.querySelector('input[type=text]').value.trim() || null;
  }
  const btn = el('button', { type: 'submit', class: 'btn' }, L.stepAnswer);
  form.append(group, btn);
  host.append(form);
  form.addEventListener('submit', (e) => {
    e.preventDefault();
    const a = getAnswer();
    if (a === null) { result(host, false, L.stepPickFirst); return; }
    const r = checkPredict(s, a);
    for (const i of form.querySelectorAll('input')) i.disabled = true;
    btn.disabled = true;
    const extra = [];
    const html = (t) => escHtml(t).replace(/`([^`]+)`/g, '<code>$1</code>');
    // elaborated feedback (Hattie and Timperley 2007; Keuning et al. 2018): WHY the chosen answer is right or not, naming the
    // misconception of a wrong one; then the right answer with its reason. A typed answer has `whyWrong` (after a wrong one)
    // and `why` (with the right value).
    const why = s.mode === 'choice' ? (s.why || [])[Number(a)] : (r.correct ? '' : s.whyWrong);
    if (why) extra.push(el('p', { class: 'step-why', html: why }));
    if (!r.correct && !why && r.tag && msgs.tags[r.tag]) extra.push(el('p', { html: html(msgs.tags[r.tag]) }));
    if (!r.correct && s.mode === 'choice') {
      const pa = parsePicOption(s.options[s.answer]);
      extra.push(el('p', {}, L.stepRightAnswer + ' ', pa ? el('span', {}, fill(L.picOption, { n: s.answer + 1 }) + ': ' + pa.alt) : el('span', { html: s.options[s.answer] })));
      if ((s.why || [])[s.answer]) extra.push(el('p', { class: 'step-why', html: s.why[s.answer] }));
    }
    if (!r.correct && s.mode === 'value') extra.push(el('p', {}, L.stepRightAnswer + ' ', el('code', {}, s.value)));
    if (s.mode === 'value' && s.why) extra.push(el('p', { class: 'step-why', html: s.why }));
    if (s.explain && !(s.mode === 'value' && s.why)) extra.push(el('p', { html: s.explain }));
    result(host, r.correct, r.correct ? L.stepRight : L.stepNotQuite, extra);
    emit({ type: 'predict_answer', choice: s.mode === 'choice' ? Number(a) : null, correct: r.correct, finished: true });
  });
}

// ---- trace: the variable table, one row per line that runs
function trace(host, s, L, msgs, emit) {
  host.dataset.kind = 'trace';
  heading(host, s, L, 'stepTrace');
  const lines = s.code.split('\n');
  host.append(el('ol', { class: 'step-code', start: '1' }, ...lines.map((l) => el('li', {}, el('code', {}, l)))));
  const table = el('table', { class: 'step-trace' });
  table.append(el('caption', { class: 'sr' }, L.stepTraceCaption));
  table.append(el('thead', {}, el('tr', {}, el('th', { scope: 'col' }, L.stepTraceLine), ...s.vars.map((v) => el('th', { scope: 'col' }, v)))));
  const inputs = [];
  const body = el('tbody');
  s.rows.forEach((r, ri) => {
    inputs[ri] = [];
    const tr = el('tr', {}, el('th', { scope: 'row' }, el('span', {}, String(r.line)), el('code', { class: 'step-linetxt' }, (lines[r.line - 1] || '').trim())));
    r.cells.forEach((c, ci) => {
      if (c.given) { tr.append(el('td', {}, c.v === '' ? el('span', { 'aria-label': L.stepEmpty }, '–') : c.v)); inputs[ri][ci] = null; return; }
      const inp = el('input', { type: 'text', class: 'step-cell', autocomplete: 'off', autocapitalize: 'off', spellcheck: 'false', 'aria-label': fill(L.stepCellLabel, { line: r.line, v: s.vars[ci] }) });
      inputs[ri][ci] = inp;
      tr.append(el('td', {}, inp));
    });
    body.append(tr);
  });
  table.append(body);
  host.append(el('div', { class: 'tablewrap' }, table));
  const btn = el('button', { type: 'button', class: 'btn' }, L.stepCheck);
  const bar = el('p', { class: 'step-bar' }, btn);
  host.append(bar);
  let tries = 0;
  const read = () => inputs.map((row) => row.map((i) => (i ? i.value : '')));
  const mismatch = (cells, wrong) => { for (const row of inputs) for (const i of row) if (i) { i.removeAttribute('aria-invalid'); i.dataset.state = ''; } for (const [r, c] of wrong) { inputs[r][c].setAttribute('aria-invalid', 'true'); inputs[r][c].dataset.state = 'bad'; } void cells; };
  btn.addEventListener('click', () => {
    tries++;
    const cells = read();
    const r = checkTrace(s, cells);
    mismatch(cells, r.wrong);
    const open = s.rows.reduce((n, row) => n + row.cells.filter((c) => !c.given).length, 0);
    result(host, r.ok, r.ok ? L.stepTraceOk : fill(L.stepTraceSome, { n: open - r.wrong.length, m: open }), r.ok ? (s.explain ? [el('p', { html: s.explain })] : null) : slipOf(s, L, msgs));
    if (r.ok) { emit({ type: 'trace_done', tries, finished: true }); return; }
    if (tries >= SHOW_ANSWER_AFTER && !host.querySelector('.step-show')) {
      const sh = el('button', { type: 'button', class: 'btn step-show' }, L.stepShowAnswer);
      bar.append(' ', sh);
      sh.addEventListener('click', () => {
        s.rows.forEach((row, ri) => row.cells.forEach((c, ci) => { if (inputs[ri][ci]) { inputs[ri][ci].value = c.v; inputs[ri][ci].removeAttribute('aria-invalid'); inputs[ri][ci].dataset.state = ''; } }));
        result(host, true, L.stepAnswerShown, s.explain ? [el('p', { html: s.explain })] : null);
        sh.disabled = true;
        emit({ type: 'trace_shown', tries, finished: true });
      });
    }
  });
}

// ---- parsons: put the lines in order (buttons, or Alt+ArrowUp / Alt+ArrowDown on a focused line)
function parsons(host, s, L, msgs, emit) {
  host.dataset.kind = 'parsons';
  heading(host, s, L, 'stepParsons');
  const all = [...s.lines, ...s.distractors];
  const idx = shuffleIndexes(all.length, s.id.length * 31 + all.length);
  let order = idx.map((i) => all[i]);
  const list = el('ol', { class: 'step-parsons', 'aria-label': L.stepParsonsLabel });
  const live = el('p', { class: 'sr', role: 'status', 'aria-live': 'polite' });
  let tries = 0;
  const draw = (focus) => {
    list.textContent = '';
    order.forEach((line, i) => {
      const up = el('button', { type: 'button', class: 'btn mv', 'aria-label': fill(L.stepMoveUp, { line }), disabled: i === 0 }, '▲');
      const down = el('button', { type: 'button', class: 'btn mv', 'aria-label': fill(L.stepMoveDown, { line }), disabled: i === order.length - 1 }, '▼');
      const li = el('li', { class: 'step-pline', tabindex: '0', 'aria-label': fill(L.stepPlineLabel, { n: i + 1, m: order.length, line }) }, el('code', {}, line), el('span', { class: 'mvs' }, up, down));
      const move = (d) => { const j = i + d; if (j < 0 || j >= order.length) return; [order[i], order[j]] = [order[j], order[i]]; draw({ i: j, how: 'li' }); live.textContent = fill(L.stepMoved, { line, n: j + 1 }); };
      up.addEventListener('click', () => { move(-1); const t = list.children[i - 1]; if (t) t.querySelector('.mv:first-child').focus(); });
      down.addEventListener('click', () => { move(1); const t = list.children[i + 1]; if (t) t.querySelector('.mv:last-child').focus(); });
      li.addEventListener('keydown', (e) => { if (e.altKey && e.key === 'ArrowUp') { e.preventDefault(); move(-1); } else if (e.altKey && e.key === 'ArrowDown') { e.preventDefault(); move(1); } });
      list.append(li);
    });
    if (focus && focus.how === 'li') list.children[focus.i].focus();
  };
  draw();
  host.append(list, live, el('p', { class: 'note' }, L.stepParsonsHelp));
  const btn = el('button', { type: 'button', class: 'btn' }, L.stepCheck);
  const bar = el('p', { class: 'step-bar' }, btn);
  host.append(bar);
  btn.addEventListener('click', () => {
    tries++;
    const r = checkParsons(s, order);
    [...list.children].forEach((li, i) => { li.dataset.state = r.ok ? 'ok' : r.wrongAt.includes(i) ? 'bad' : ''; });
    result(host, r.ok, r.ok ? L.stepParsonsOk : fill(L.stepParsonsSome, { n: s.lines.length - r.wrongAt.length, m: s.lines.length }), r.ok ? (s.explain ? [el('p', { html: s.explain })] : null) : slipOf(s, L, msgs));
    if (r.ok) { emit({ type: 'parsons_done', tries, finished: true }); return; }
    if (tries >= SHOW_ANSWER_AFTER && !host.querySelector('.step-show')) {
      const sh = el('button', { type: 'button', class: 'btn step-show' }, L.stepShowAnswer);
      bar.append(' ', sh);
      sh.addEventListener('click', () => { order = [...s.lines, ...s.distractors]; draw(); result(host, true, L.stepAnswerShown, s.explain ? [el('p', { html: s.explain })] : null); sh.disabled = true; emit({ type: 'parsons_shown', tries, finished: true }); });
    }
  });
}

// ---- faded: a worked example with gaps to fill
function faded(host, s, L, msgs, emit) {
  host.dataset.kind = 'faded';
  heading(host, s, L, 'stepFaded');
  const parts = splitGaps(s.code);
  const pre = el('pre', { class: 'code step-faded', tabindex: '-1' });
  const code = el('code');
  const inputs = [];
  parts.forEach((p, i) => {
    code.append(document.createTextNode(p));
    if (i < parts.length - 1) {
      const inp = el('input', { type: 'text', class: 'step-gap', autocomplete: 'off', autocapitalize: 'off', spellcheck: 'false', size: String(Math.max(4, ...s.answers[i].map((a) => a.length)) + 1), 'aria-label': fill(L.stepGapLabel, { n: i + 1, m: parts.length - 1 }) });
      inputs.push(inp); code.append(inp);
    }
  });
  pre.append(code);
  host.append(pre);
  const btn = el('button', { type: 'button', class: 'btn' }, L.stepCheck);
  const bar = el('p', { class: 'step-bar' }, btn);
  host.append(bar);
  let tries = 0;
  btn.addEventListener('click', () => {
    tries++;
    const r = checkFaded(s, inputs.map((i) => i.value));
    inputs.forEach((i, k) => { if (r.wrong.includes(k)) { i.setAttribute('aria-invalid', 'true'); i.dataset.state = 'bad'; } else { i.removeAttribute('aria-invalid'); i.dataset.state = ''; } });
    result(host, r.ok, r.ok ? L.stepFadedOk : fill(L.stepFadedSome, { n: inputs.length - r.wrong.length, m: inputs.length }), r.ok ? (s.explain ? [el('p', { html: s.explain })] : null) : slipOf(s, L, msgs));
    if (r.ok) { emit({ type: 'faded_done', tries, finished: true }); return; }
    if (tries >= SHOW_ANSWER_AFTER && !host.querySelector('.step-show')) {
      const sh = el('button', { type: 'button', class: 'btn step-show' }, L.stepShowAnswer);
      bar.append(' ', sh);
      sh.addEventListener('click', () => { inputs.forEach((i, k) => { i.value = s.answers[k][0]; i.removeAttribute('aria-invalid'); i.dataset.state = ''; }); result(host, true, L.stepAnswerShown, s.explain ? [el('p', { html: s.explain })] : null); sh.disabled = true; emit({ type: 'faded_shown', tries, finished: true }); });
    }
  });
}
