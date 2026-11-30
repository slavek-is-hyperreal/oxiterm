// A course lesson page (8.W2): editor, Run, and "Check answers".
// The visitor's program runs in the same Web Worker as the playground (runner-worker.js). "Check answers" runs every
// check of the lesson as its OWN program (grader.mjs: the visitor's code + the check + a generated main), one `run`
// call each, with a fuel limit and a wall-clock timer per call: a trap or an endless loop in one check is reported for
// that check only and the others still run. No server, no storage.
import { compose, verdict, lineCount } from './grader.mjs';

const $ = (id) => document.getElementById(id);
const root = $('lesson');
const D = JSON.parse($('lesson-data').textContent);
const L = D.labels;
const src = $('pg-src'), gutter = $('pg-gutter'), diagsEl = $('pg-diags'), statusEl = $('pg-status');
const btnCheck = $('ls-check'), btnRun = $('ls-run'), btnStop = $('ls-stop'), btnReset = $('ls-reset');
const outputEl = $('pg-output'), outEl = $('pg-out'), outNote = $('pg-out-note'), summaryEl = $('ls-summary');
const FUEL = 0;                // 0 = the runner's default budget (10 M instructions)
const RUN_MS = 5000;           // wall clock per program (a check is one program)
const LOAD_MS = 20000;         // downloading + compiling the runner
const MAX_SHOWN_LINES = 200;
const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

src.value = D.starter;
let busy = false;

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
src.addEventListener('input', paintGutter);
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
    const t = setTimeout(() => { kill(); reject(Object.assign(new Error('timeout'), { timeout: true })); }, RUN_MS);
    w.onmessage = (e) => {
      clearTimeout(t);
      if (e.data.type === 'result') resolve(e.data.json);
      else { kill(); reject(new Error(e.data.message || 'runner')); }
    };
    w.onerror = (e) => { clearTimeout(t); kill(); reject(new Error(e && e.message ? e.message : 'worker')); };
    w.postMessage({ type: 'run', src: text, fuel: FUEL });
  });
}

// ---- diagnostics
function codeLink(code) {
  return /^OXS-[A-Z]\d{4}$/.test(code || '') ? `<a href="${D.codesBase}${code}/">${esc(code)}</a>` : esc(code || '');
}
function showDiagnostics(ds) {
  diagsEl.textContent = '';
  for (const d of ds) {
    const li = document.createElement('li');
    li.className = d.severity === 'error' ? 'e' : 'w';
    li.innerHTML = `<div><strong>${codeLink(d.code)}</strong> ${esc(d.title || '')}</div><div>${esc(d.message)}</div><div class="loc">${esc(L.line)} ${d.line}:${d.col}</div>`;
    diagsEl.appendChild(li);
  }
}
function clearAll() { diagsEl.textContent = ''; summaryEl.textContent = ''; }
function setCheck(name, state, text) {
  const li = root.querySelector(`[data-check="${name}"]`);
  if (!li) return;
  li.dataset.state = state;
  li.querySelector('.mark').textContent = state === 'pass' ? '✓' : state === 'fail' || state === 'trap' ? '✗' : '·';
  li.querySelector('.state').textContent = state === 'idle' ? '' : L['state_' + state] || '';
  li.querySelector('.msg').textContent = text || '';
}
const trapText = (v) => {
  if (v.reason === 'timeout') return L.timeout.replace('{s}', String(RUN_MS / 1000));
  return (L['trap_' + v.reason] || v.message || '') + (v.code ? ' [' + v.code + ']' : '');
};

// ---- Check answers
async function checkAll() {
  if (busy) return;
  busy = true; setBusy(true); clearAll(); outputEl.hidden = true;
  const visitor = src.value;
  const total = lineCount(visitor);
  for (const c of D.checks) setCheck(c.name, 'checking', '');
  say(L.checking);
  let passed = 0, stopped = false;
  for (const c of D.checks) {
    let v;
    try { v = verdict(await runOnce(compose(visitor, D.checksSrc, c.name)), total); }
    catch (e) { v = e.timeout ? { status: 'trap', reason: 'timeout' } : { status: 'trap', reason: 'engine', message: L.runFailed }; }
    if (v.status === 'nocompile') {
      // the program does not compile: say why once, and mark every check "not run"
      if (v.diagnostics.length) showDiagnostics(v.diagnostics.map((d) => d));
      else { const li = document.createElement('li'); li.className = 'e'; li.textContent = L.needsFn; diagsEl.appendChild(li); }
      for (const k of D.checks) setCheck(k.name, 'notrun', '');
      say(L.cannotRun); stopped = true;
      diagsEl.scrollIntoView({ block: 'nearest' });
      break;
    }
    if (v.status === 'pass') { passed++; setCheck(c.name, 'pass', ''); }
    else if (v.status === 'fail') setCheck(c.name, 'fail', v.message);
    else setCheck(c.name, 'trap', trapText(v));
  }
  if (!stopped) {
    summaryEl.textContent = passed === D.checks.length ? L.allPass : L.somePass.replace('{n}', passed).replace('{m}', D.checks.length);
    summaryEl.className = 'ls-summary ' + (passed === D.checks.length ? 'ok' : 'todo');
    say(summaryEl.textContent);
  }
  busy = false; setBusy(false);
}

// ---- Run
async function runProgram() {
  if (busy) return;
  busy = true; setBusy(true); clearAll();
  for (const c of D.checks) setCheck(c.name, 'idle', '');
  outputEl.hidden = false; outEl.textContent = ''; outNote.textContent = '';
  btnStop.hidden = false;
  say(L.running);
  let r;
  const t0 = performance.now();
  try { r = JSON.parse(await runOnce(src.value)); }
  catch (e) {
    const msg = e.timeout ? L.timeout.replace('{s}', String(RUN_MS / 1000)) : e.load ? L.loadTimeout.replace('{s}', String(LOAD_MS / 1000)) : e.stopped ? L.stopped : L.runFailed;
    outNote.textContent = msg; say(msg); busy = false; setBusy(false); return;
  }
  btnStop.hidden = true;
  if (!r.ok) { outputEl.hidden = true; showDiagnostics(r.diagnostics || []); say(L.cannotRun); diagsEl.scrollIntoView({ block: 'nearest' }); busy = false; setBusy(false); return; }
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
ready.then(() => { btnCheck.disabled = false; btnRun.disabled = false; say(L.ready); })
  .catch((e) => { say(e && e.load ? L.loadTimeout.replace('{s}', String(LOAD_MS / 1000)) : L.runFailed); btnCheck.disabled = false; btnRun.disabled = false; });
