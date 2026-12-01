// A course lesson page (8.W2, course v2 of D-46): editor, Run, "Check answers", the lesson steps and the hint ladders.
// The learner's program runs in the same Web Worker as the playground (runner-worker.js). "Check answers" runs every check
// of the lesson as its OWN program (grader.mjs), one `run` call each, with a fuel limit and a wall-clock timer per call: a
// trap or an endless loop in one check is reported for that check only. Two kinds of lesson:
//   mode "functions" (old course, S2 and later): the learner writes functions, the lesson file has check functions;
//   mode "output" (S0/S1): the learner writes statements, the page wraps them in a generated main (wrapS0), and each case
//   of tests.json says which lines the program must write (for a given value of the marked input line).
// Hints: the TASK ladder (H1..H3, H4b) and the per-diagnostic ladder (sentence, explanation, H4a the exact edit) live in
// shared/hints.mjs. The fix is rendered here, and only as the last rung of the diagnostic ladder.
// No server, no telemetry (that is slice 3), no browser storage.
import { compose, verdict, lineCount, wrapS0, composeOutput, outputVerdict, feedback, missingSignatures } from './grader.mjs';
import { TaskLadder, DiagLadder, applyFix, describeFix } from './shared/hints.mjs';
import { mountSteps } from './shared/steps.js';

const $ = (id) => document.getElementById(id);
const root = $('lesson');
const D = JSON.parse($('lesson-data').textContent);
const L = D.labels;
const M = D.msgs || { fmt: {}, tags: {}, diag: {}, cards: {} };
const src = $('pg-src'), gutter = $('pg-gutter'), diagsEl = $('pg-diags'), statusEl = $('pg-status');
const btnCheck = $('ls-check'), btnRun = $('ls-run'), btnStop = $('ls-stop'), btnReset = $('ls-reset');
const outputEl = $('pg-output'), outEl = $('pg-out'), outNote = $('pg-out-note'), summaryEl = $('ls-summary');
const FUEL = 0;                // 0 = the runner's default budget (10 M instructions)
const RUN_MS = 5000;           // wall clock per program (a check is one program)
const LOAD_MS = 20000;         // downloading + compiling the runner
const MAX_SHOWN_LINES = 200;
const FIXABLE = new Set(['OXS-E0004', 'OXS-E0005']);   // diagnostics whose fix is a plain syntax edit (H4a may show it)
const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const fmt = (s, o) => String(s).replace(/\{(\w+)\}/g, (_, k) => (k in o ? o[k] : `{${k}}`));
const md = (s) => esc(s).replace(/`([^`]+)`/g, '<code>$1</code>').replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
const isOutput = D.mode === 'output';

src.value = D.starter;
let busy = false;

// ---- the two ladders (only lessons with hints have them)
const ladder = D.hints ? new TaskLadder({ audience: D.audience || 'adults' }) : null;
const diagLadder = new DiagLadder();
// The hint state lives in memory only. The site's privacy wording says it uses no browser storage (sites/check.mjs enforces
// it), so keeping the ladder across page loads waits for the notice of the telemetry slice (course plan v2, G6).
const save = () => {};

// ---- small helpers
let sayToken = 0;
function say(text) {
  const mine = ++sayToken;
  statusEl.textContent = '';
  setTimeout(() => { if (mine === sayToken) statusEl.textContent = text; }, 60);
}
function paintGutter() {
  const n = Math.min(src.value.split('\n').length, 5000);
  let h = '';
  for (let i = 1; i <= n; i++) h += i + '\n';
  gutter.textContent = h;
}
src.addEventListener('input', () => { paintGutter(); if (ladder) ladder.touch(); });
src.addEventListener('scroll', () => { gutter.scrollTop = src.scrollTop; });
paintGutter();

// ---- the worker
let worker = null, ready = null;
function kill() { if (worker) { worker.onmessage = null; worker.onerror = null; worker.terminate(); } worker = null; ready = null; }
function start() {
  const w = new Worker(root.dataset.worker, { type: 'module' });
  worker = w;
  ready = new Promise((resolve, reject) => {
    const t = setTimeout(() => { kill(); reject(Object.assign(new Error('load'), { load: true })); }, LOAD_MS);
    w.onmessage = (e) => { if (e.data.type === 'ready') { clearTimeout(t); resolve(); } else if (e.data.type === 'error') { clearTimeout(t); kill(); reject(new Error(e.data.message)); } };
    w.onerror = (e) => { clearTimeout(t); kill(); reject(new Error(e && e.message ? e.message : 'worker')); };
    w.postMessage({ type: 'init', url: root.dataset.runner });
  });
  ready.catch(() => {});
}
/** One `run` call. Resolves with the runner's JSON; rejects with { timeout: true } when the wall clock ends it. */
async function runOnce(text) {
  if (!worker) start();
  await ready;
  const w = worker;
  return new Promise((resolve, reject) => {
    // the first program of a fresh worker also pays for the engine's first compile: it gets a longer clock (a slow phone, or a busy CI
    // machine, must not show a timeout trap on a correct first Check)
    const first = !w.warmed; w.warmed = true;
    const t = setTimeout(() => { kill(); reject(Object.assign(new Error('timeout'), { timeout: true })); }, first ? RUN_MS * 3 : RUN_MS);
    w.onmessage = (e) => {
      clearTimeout(t);
      if (e.data.type === 'result') resolve(e.data.json);
      else { kill(); reject(new Error(e.data.message || 'runner')); }
    };
    w.onerror = (e) => { clearTimeout(t); kill(); reject(new Error(e && e.message ? e.message : 'worker')); };
    w.postMessage({ type: 'run', src: text, fuel: FUEL });
  });
}

// ---- diagnostics: a learner sentence first, then the code; the exact edit only as the last rung (H4a)
function codeLink(code) {
  return /^OXS-[A-Z]\d{4}$/.test(code || '') ? `<a href="${D.codesBase}${code}/">${esc(code)}</a>` : esc(code || '');
}
let shownDiags = [];
function showDiagnostics(ds) {
  shownDiags = ds;
  diagsEl.textContent = '';
  for (const d of ds) {
    const li = document.createElement('li');
    li.className = d.severity === 'error' ? 'e' : 'w';
    const sentence = M.diag && M.diag[d.code];
    li.innerHTML = (sentence ? `<div class="learner-sentence">${md(sentence)}</div>` : '')
      + `<div><strong>${codeLink(d.code)}</strong> ${esc(d.title || '')}</div><div>${esc(d.message)}</div><div class="loc">${esc(L.line)} ${d.line}:${d.col}</div>`;
    if (ladder && FIXABLE.has(d.code) && d.fixes && d.fixes.length && d.fixes[0].edits && d.fixes[0].edits.length) li.append(fixRung(d));
    diagsEl.appendChild(li);
  }
}
function fixRung(d) {
  const box = document.createElement('div');
  box.className = 'fixrung';
  const card = M.cards && M.cards[d.code];
  let shown = false;   // the explanation is folded away again, but opening it once is what counts for H4a
  const draw = () => {
    box.textContent = '';
    if (card) {
      const b = document.createElement('button');
      b.type = 'button'; b.className = 'btn small'; b.textContent = shown ? L.fixCardClose : L.fixCardBtn;
      b.setAttribute('aria-expanded', String(shown));
      b.addEventListener('click', () => { shown = !shown; if (shown) diagLadder.openCard(d.code); save(); draw(); });
      box.append(b);
      if (shown) { const c = document.createElement('div'); c.className = 'card-explain'; c.innerHTML = md(card); box.append(c); }
    }
    if (diagLadder.fixUnlocked(d.code, true)) {
      const fix = d.fixes[0];
      const chg = describeFix(src.value, fix)[0];
      const w = document.createElement('div');
      w.className = 'fixbox';
      w.innerHTML = `<p><strong>${esc(L.fixTitle)}</strong></p><p class="note">${esc(L.fixBefore)}:</p><pre class="code"><code>${esc(chg.before)}</code></pre><p class="note">${esc(L.fixAfter)}:</p><pre class="code"><code>${esc(chg.after)}</code></pre><p class="note">${esc(L.fixNote)}</p>`;
      const a = document.createElement('button');
      a.type = 'button'; a.className = 'btn'; a.textContent = L.fixApply;
      a.addEventListener('click', () => {
        // the fix is applied to the learner's text and nothing more: it never runs a check and never marks anything passed
        src.value = applyFix(src.value, fix);
        paintGutter(); diagsEl.textContent = ''; say(L.fixApplied); src.focus();
      });
      w.append(a);
      box.append(w);
    } else if (card) {
      const n = document.createElement('p'); n.className = 'note'; n.textContent = L.fixLocked; box.append(n);
    }
  };
  draw();
  return box;
}
function clearAll() { diagsEl.textContent = ''; summaryEl.textContent = ''; }
function setCheck(name, state, text) {
  const li = root.querySelector(`[data-check="${name}"]`);
  if (!li) return;
  li.dataset.state = state;
  li.querySelector('.mark').textContent = state === 'pass' ? '✓' : state === 'fail' || state === 'trap' ? '✗' : '·';
  li.querySelector('.state').textContent = state === 'idle' ? '' : L['state_' + state] || '';
  li.querySelector('.msg').innerHTML = md(text || '');
}
const trapText = (v) => {
  if (v.reason === 'timeout') return L.timeout.replace('{s}', String(RUN_MS / 1000));
  return (L['trap_' + v.reason] || v.message || '') + (v.code ? ' [' + v.code + ']' : '');
};

/** A press of Run or Check produced these diagnostics: count their codes for the fix ladder. */
function seenDiagnostics(ds) { diagLadder.seen(ds.map((d) => d.code)); save(); }

// ---- Check answers
async function runCase(visitor, test) {
  const c = composeOutput(visitor, test, D.wrap);
  if (c.error) return { status: 'noinput' };
  return outputVerdict(await runOnce(c.src), test, c.lines, c.shift);
}
async function checkAll() {
  if (busy) return;
  busy = true; setBusy(true); clearAll(); outputEl.hidden = true;
  if (ladder) ladder.touch();
  const visitor = src.value;
  const total = lineCount(visitor);
  for (const c of D.checks) setCheck(c.name, 'checking', '');
  say(L.checking);
  let passed = 0, stopped = false, firstUnmet = null;
  const tests = isOutput ? Object.fromEntries(D.tests.map((t) => [t.id, t])) : null;
  for (const c of D.checks) {
    let v;
    try {
      v = isOutput ? await runCase(visitor, tests[c.name]) : verdict(await runOnce(compose(visitor, D.checksSrc, c.name, D.kit)), total);
    } catch (e) { v = e.timeout ? { status: 'trap', reason: 'timeout' } : { status: 'trap', reason: 'engine', message: L.runFailed }; }
    if (v.status === 'noinput') {
      const li = document.createElement('li'); li.className = 'e'; li.textContent = fmt(M.fmt.noInput, { marker: D.wrap.marker }); diagsEl.appendChild(li);
      for (const k of D.checks) setCheck(k.name, 'notrun', '');
      say(L.cannotRun); stopped = true; break;
    }
    if (v.status === 'nocompile') {
      // the program does not compile: say why once, and mark every check "not run"
      const own = v.diagnostics || [];
      if (own.some((d) => d.severity === 'error')) { seenDiagnostics(own); showDiagnostics(own); }
      else {
        const missing = missingSignatures(visitor, D.signatures);
        const li = document.createElement('li'); li.className = 'e';
        li.textContent = missing.length ? missing.map((s) => fmt(M.fmt.missingFn || '{sig}', { sig: s })).join(' ') : L.needsFn;
        diagsEl.appendChild(li);
      }
      for (const k of D.checks) setCheck(k.name, 'notrun', '');
      say(L.cannotRun); stopped = true;
      diagsEl.scrollIntoView({ block: 'nearest' });
      break;
    }
    if (v.status === 'pass') { passed++; setCheck(c.name, 'pass', ''); }
    else if (v.status === 'fail') { setCheck(c.name, 'fail', feedback(v, M)); if (!firstUnmet) firstUnmet = c.label; }
    else { setCheck(c.name, 'trap', trapText(v)); if (!firstUnmet) firstUnmet = c.label; }
  }
  if (!stopped) {
    const all = passed === D.checks.length;
    const shownSol = ladder && ladder.solutionRevealed;
    summaryEl.textContent = all ? (shownSol ? L.solutionShownV2 : L.allPass) : (ladder ? fmt(L.checksPassedOf, { n: passed, m: D.checks.length, label: firstUnmet || '' }) : L.somePass.replace('{n}', passed).replace('{m}', D.checks.length));
    summaryEl.className = 'ls-summary ' + (all && !shownSol ? 'ok' : 'todo');
    say(summaryEl.textContent);
    if (ladder) { if (all) ladder.checkPassed(); else ladder.checkFailed(visitor); save(); renderLadder(); }
  } else if (ladder) { renderLadder(); }
  busy = false; setBusy(false);
}

// ---- Run
async function runProgram() {
  if (busy) return;
  busy = true; setBusy(true); clearAll();
  if (ladder) ladder.touch();
  for (const c of D.checks) setCheck(c.name, 'idle', '');
  outputEl.hidden = false; outEl.textContent = ''; outNote.textContent = '';
  btnStop.hidden = false;
  say(L.running);
  let r;
  const t0 = performance.now();
  const visitor = src.value;
  const wrapped = D.wrap ? wrapS0(visitor, D.wrap.fn) : null;
  try { r = JSON.parse(await runOnce(wrapped ? wrapped.src : visitor)); }
  catch (e) {
    const msg = e.timeout ? L.timeout.replace('{s}', String(RUN_MS / 1000)) : e.load ? L.loadTimeout.replace('{s}', String(LOAD_MS / 1000)) : e.stopped ? L.stopped : L.runFailed;
    outNote.textContent = msg; say(msg); busy = false; setBusy(false); return;
  }
  btnStop.hidden = true;
  if (!r.ok) {
    outputEl.hidden = true;
    const ds = wrapped ? verdict(r, wrapped.lines, { shift: wrapped.shift, wrapped: true }).diagnostics : (r.diagnostics || []);
    seenDiagnostics(ds); showDiagnostics(ds); say(L.cannotRun); diagsEl.scrollIntoView({ block: 'nearest' });
    if (ladder) renderLadder();
    busy = false; setBusy(false); return;
  }
  const lines = r.lines || [];
  const prefix = (l) => (l.level === 3 ? L.warning + ': ' : l.level >= 4 ? L.error + ': ' : '');
  outEl.textContent = lines.length ? lines.slice(0, MAX_SHOWN_LINES).map((l) => prefix(l) + l.msg).join('\n')
    : r.noMain ? L.noMain.replace('{fns}', (r.exported || []).join(', ') || '-') : L.outputEmpty;
  const notes = [];
  if (lines.length > MAX_SHOWN_LINES) notes.push(L.moreLines.replace('{n}', lines.length - MAX_SHOWN_LINES));
  if (r.dropped > 0) notes.push(L.dropped.replace('{n}', r.dropped));
  if (r.stop) { const msg = L.stoppedBecause.replace('{why}', L['trap_' + r.stop.reason] || r.stop.detail) + ' [' + r.stop.code + ']'; notes.push(msg); say(msg); }
  else if (r.noMain) say(L.noMainStatus);
  else say(L.ran.replace('{ms}', Math.round(performance.now() - t0)).replace('{fuel}', r.fuelUsed));
  outNote.textContent = notes.join(' ');
  // a Run whose output differs from the expected output unlocks H1 (plan section 6)
  if (ladder && D.runExpect) {
    const got = lines.filter((l) => l.level === 2).map((l) => l.msg);
    if (JSON.stringify(got) !== JSON.stringify(D.runExpect)) ladder.runDiffers(visitor);
    save(); renderLadder();
  }
  busy = false; setBusy(false);
}

function setBusy(b) {
  btnCheck.disabled = b; btnRun.disabled = b; btnStop.hidden = !b;
}
btnStop.addEventListener('click', () => {
  if (!busy) return;
  kill();   // the pending call rejects through its timer: end it now instead
  busy = false; setBusy(false); outNote.textContent = L.stopped; say(L.stopped);
  start();
});
btnCheck.addEventListener('click', checkAll);
btnRun.addEventListener('click', runProgram);

// ---- the task hint ladder: H1 nudge, H2 idea, H3 a similar example, H4b the solution
const RUNG_TEXT = [['h1', 'hint1', 'why1'], ['h2', 'hint2', 'why2'], ['h3', 'hint3', 'why3'], ['h4b', 'hint4', 'why4']];
function rungContent(key) {
  const w = document.createElement('div');
  w.className = 'rung-body';
  if (key === 'h1' || key === 'h2') w.innerHTML = `<p>${md(D.hints[key].text)}</p>`;
  else if (key === 'h3') { w.innerHTML = `<p>${md(D.hints.h3.text)}</p>`; const pre = document.createElement('pre'); pre.className = 'code'; pre.tabIndex = 0; const c = document.createElement('code'); c.textContent = D.hints.h3.code; pre.append(c); w.append(pre); }
  else { w.innerHTML = `<p class="note">${esc(L.solutionShownV2)}</p>`; const pre = document.createElement('pre'); pre.className = 'code'; pre.tabIndex = 0; const c = document.createElement('code'); c.textContent = D.solution; pre.append(c); w.append(pre); }
  return w;
}
function renderLadder() {
  const host = $('ls-hints-body');
  if (!host || !ladder) return;
  const un = ladder.unlocked();
  const focused = document.activeElement && document.activeElement.dataset ? document.activeElement.dataset.rung : null;
  host.textContent = '';
  for (const [key, label, why] of RUNG_TEXT) {
    const open = ladder.opened[key];
    const item = document.createElement('div');
    item.className = 'rung'; item.dataset.state = open ? 'open' : un[key] ? 'ready' : 'locked';
    const b = document.createElement('button');
    b.type = 'button'; b.className = 'btn'; b.dataset.rung = key; b.textContent = L[label];
    b.setAttribute('aria-expanded', String(open));
    b.disabled = !open && !un[key];
    b.addEventListener('click', () => {
      if (ladder.opened[key]) return;   // a rung stays open once opened (the state counts for the next one)
      if (ladder.open(key)) { save(); renderLadder(); const nb = host.querySelector(`[data-rung="${key}"]`); if (nb) nb.focus(); }
    });
    item.append(b);
    if (!open && !un[key]) { const n = document.createElement('span'); n.className = 'note rung-why'; n.textContent = ' ' + fmt(L.hintLocked, { why: L[why] }); item.append(n); }
    if (open) item.append(rungContent(key));
    host.append(item);
  }
  if (focused) { const f = host.querySelector(`[data-rung="${focused}"]`); if (f && !f.disabled) f.focus(); }
}
if (ladder) { renderLadder(); setInterval(() => { if (!document.hidden && !ladder.opened.h4b) renderLadder(); }, 20000); }

// ---- the lesson steps (predict, trace, parsons, faded). onEvent is the hook for the counters of slice 3: nothing is sent here.
const stepsRoot = $('steps-root');
if (stepsRoot && D.steps && D.steps.length) mountSteps(stepsRoot, D.steps, L, M, () => {});

// ---- start over (asks once if the text was changed)
let resetTimer = 0, resetArmed = false;
btnReset.addEventListener('click', () => {
  const dirty = src.value !== D.starter;
  if (dirty && !resetArmed) {
    resetArmed = true; btnReset.textContent = L.resetConfirm; say(L.resetAsk);
    resetTimer = setTimeout(() => { resetArmed = false; btnReset.textContent = L.reset; }, 5000);
    return;
  }
  clearTimeout(resetTimer); resetArmed = false; btnReset.textContent = L.reset;
  src.focus(); src.select();
  let done = false;
  try { done = document.execCommand('insertText', false, D.starter); } catch (e) { done = false; }
  if (!done || src.value !== D.starter) src.value = D.starter;
  paintGutter(); clearAll(); outputEl.hidden = true;
  for (const c of D.checks) setCheck(c.name, 'idle', '');
  say(L.resetDone);
});

// ---- load the runner right away (it is the only thing the page needs), then enable the buttons
start();
// warm the engine up with an empty program BEFORE the buttons are enabled, so the first real Check does not pay for it
ready.then(() => runOnce('export function main(): void {\n}\n').catch(() => {}))
  .then(() => { btnCheck.disabled = false; btnRun.disabled = false; say(L.ready); })
  .catch((e) => { say(e && e.load ? L.loadTimeout.replace('{s}', String(LOAD_MS / 1000)) : L.runFailed); btnCheck.disabled = false; btnRun.disabled = false; });
