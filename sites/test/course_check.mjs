#!/usr/bin/env node
// CI gate of the course (8.W2, rewritten by D-46): runs every lesson through the SAME runner bundle the browser loads
// (sites/.build/pkg_run, or OXI_RUN_PKG) and the SAME grader (sites/course/grader.mjs).
// OLD course (levels.json):
//   - the starter compiles, and at least one check fails on it (unless the lesson says `starterComplete: yes`)
//   - every check passes on the solution; both languages list exactly the checks of checks.oxs
//   - the ```oxs blocks of a lesson text, joined in order, pass `check`
//   - wrong/*.oxs (deliberately wrong solutions) fail the named check with the expected misconception tag
// NEW courses (kids/, adults/):
//   - the glossary (ASCII ids/output, unique identifiers, no keywords, spoken forms) and its use (no undefined, no unused term)
//   - lesson.json limits (max 4 concepts, 3 symbols), no non-ASCII byte in any generated .oxs (all languages)
//   - starter / solution / wrong solutions / hint H3 through the S0 wrapper; steps (predict answers verified by running)
//   - drawing lessons (mode image, 8.W2d): every picture case of the solution has a golden hash (the canvas hash of the runner), the
//     same in every language; the starter fails, every wrong/*.oxs gives its tag, `pic:` choices and turtle traces are verified by running
//   - misconception tags have a message; hint nudges name a misconception of the lesson; H3 compiles and is not the solution
// Shared engines: grader (G1 dedupe, checkkit, tags, signatures, S0 wrapper, output checks), the hint ladders, the step logic.
// Exit code 1 on any problem.
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';
import { loadCourse, loadNewCourses, loadKit, COURSE_DIR } from '../course/lessons.mjs';
import { compose, verdict, lineCount, listChecks, splitTag, missingSignatures, wrapS0, applyInputs, composeOutput, outputVerdict, feedback, neededImports } from '../course/grader.mjs';
import { validateGlossary, refsOf, subst } from '../course/glossary.mjs';
import { extractSteps, parseBlock, buildStep } from '../course/shared/stepdsl.mjs';
import { score as surveyScore, typedAll, routeFromLocation, ROUTES } from '../course/shared/survey-core.mjs';
import { TaskLadder, DiagLadder, THRESHOLDS, applyFix, describeFix } from '../course/shared/hints.mjs';
import { checkPredict, checkTrace, checkParsons, checkFaded, shuffleIndexes } from '../course/shared/steps-core.mjs';
import { composeImage, imageVerdict, imageDiff, sourceVerdict, parsePicOption, closeness } from '../course/shared/draw.mjs';
import { simulateTrace } from './turtle_sim.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const PKG = process.env.OXI_RUN_PKG || path.join(HERE, '../.build/pkg_run');
const FUEL = 10_000_000;
const mod = await import(pathToFileURL(path.join(PKG, 'oxiscript_runner.js')).href);
mod.initSync({ module: fs.readFileSync(path.join(PKG, 'oxiscript_runner_bg.wasm')) });

const errors = [];
const err = (m) => errors.push(m);
const kit = loadKit();
const grade = (visitor, checks, name) => verdict(mod.run(compose(visitor, checks, name, kit), FUEL), lineCount(visitor));
const describe = (v) => v.status + (v.message ? `: ${v.message}` : '') + (v.diagnostics ? ` ${v.diagnostics.map((d) => `${d.code} line ${d.line}: ${d.message}`).join(' | ')}` : '') + (v.inChecks ? ' (error inside the lesson checks)' : '');
const eq = (a, b, what) => { if (JSON.stringify(a) !== JSON.stringify(b)) err(`${what}: expected ${JSON.stringify(b)} got ${JSON.stringify(a)}`); };
const ok = (c, what) => { if (!c) err(what); };

let lessons = 0, runs = 0;

// =====================================================================================================================
// OLD course
for (const lv of loadCourse()) {
  if (!lv.lessons.length) err(`level ${lv.id}: no lessons`);
  for (const L of lv.lessons) {
    lessons++;
    const tag = `${lv.id}/${L.id}`;
    if (!L.checkNames.length) err(`${tag}: no checks`);
    for (const lang of ['en', 'pl']) {
      const meta = L.text[lang].meta;
      if (!meta.title) err(`${tag} ${lang}: no title`);
      if (!meta.summary) err(`${tag} ${lang}: no summary`);
      const named = Object.keys(meta.checks);
      for (const n of L.checkNames) if (!named.includes(n)) err(`${tag} ${lang}: check ${n} has no label`);
      for (const n of named) if (!L.checkNames.includes(n)) err(`${tag} ${lang}: label for unknown check ${n}`);
      // all ```oxs blocks of a lesson text form ONE module, in order (later blocks may use earlier ones)
      const blocks = [...L.text[lang].body.matchAll(/^```oxs\n([\s\S]*?)^```/gm)].map((m) => m[1]);
      if (blocks.length) {
        const r = JSON.parse(mod.check(blocks.join('\n')));
        if (!r.ok) err(`${tag} ${lang}: the oxs blocks do not check: ${r.diagnostics.map((d) => `${d.code} ${d.message}`).join(' | ')}`);
      }
    }
    if (L.text.en.meta.starterComplete !== L.text.pl.meta.starterComplete) err(`${tag}: starterComplete differs between languages`);
    const complete = L.text.en.meta.starterComplete === 'yes';
    // solution passes everything
    for (const n of L.checkNames) {
      runs++;
      const v = grade(L.solution, L.checks, n);
      if (v.status !== 'pass') err(`${tag}: solution fails ${n} -> ${describe(v)}`);
    }
    // starter compiles and fails somewhere
    let failing = 0, compiled = true;
    for (const n of L.checkNames) {
      runs++;
      const v = grade(L.starter, L.checks, n);
      if (v.status === 'nocompile') { compiled = false; err(`${tag}: starter does not compile -> ${describe(v)}`); break; }
      if (v.status !== 'pass') failing++;
    }
    if (compiled && !complete && failing === 0) err(`${tag}: every check already passes on the starter (set starterComplete: yes if intended)`);
    if (compiled && complete && failing > 0) err(`${tag}: starterComplete but ${failing} check(s) fail on the starter`);
    // the solution must print something useful when run on its own
    const solved = JSON.parse(mod.run(L.solution, FUEL));
    if (!solved.ok) err(`${tag}: solution does not compile as a program`);
    // wrong solutions: the named check fails and the expected misconception tag fires (G10)
    for (const w of L.wrong) {
      runs++;
      if (!w.check) { err(`${tag}/wrong/${w.name}: first line must be "// expect: <check> <tag|->"`); continue; }
      const v = grade(w.src, L.checks, w.check);
      if (v.status !== 'fail') err(`${tag}/wrong/${w.name}: ${w.check} should fail, got ${describe(v)}`);
      else if ((v.tag || null) !== w.tag) err(`${tag}/wrong/${w.name}: expected tag ${w.tag}, got ${v.tag}`);
    }
  }
}

// =====================================================================================================================
// Grader: the pieces the lessons rely on
{
  // G1: an import the learner already has is not added again; one the checks need is added
  const visitor = 'import { Log } from "host:log";\nimport { toFixed } from "std/string";\nfunction half(x: f64): f64 {\n  return x / 2.0;\n}\n';
  const checks = 'import { toFixed } from "std/string";\nimport { repeat } from "std/string";\nfunction check_a(): string | null {\n  const t = toFixed(half(3.0), 1);\n  return t === "1.5" && repeat("a", 2) === "aa" ? null : "bad " + t;\n}\n';
  eq(grade(visitor, checks, 'check_a').status, 'pass', 'G1 dedupe: duplicate import');
  eq(neededImports(visitor, checks).split('\n').filter((l) => l.includes('std/string')), ['import { repeat } from "std/string";'], 'G1 dedupe: merged line');
  // a function the learner declares with the name of a checks import is also not imported again
  eq(neededImports('function repeat(): void {}\n', 'import { repeat } from "std/string";\n').includes('repeat'), false, 'G1: declared name not imported');
  // checkkit: f64 and arrays show their values
  const c2 = 'function check_k(): string | null {\n  return `${ck_showF64(2.5)} ${ck_showI32s([1, 2, 3])} ${ck_showF64s([0.5, 1.0])} ${ck_showStrings(["a"])} ${ck_showBool(true)}`;\n}\n';
  const v = verdict(mod.run(compose('', c2, 'check_k', kit), FUEL), 1);
  eq([v.status, v.message], ['fail', '2.500 [1, 2, 3] [0.500, 1.000] ["a"] true'], 'checkkit values');
  // G4: a renamed function in a legacy solution is reported with its signature
  { const sol = 'import { Log } from "host:log";\nfunction sumTo2(n: i32): i32 {\n  return n;\n}\n'; const ch = 'function check_s(): string | null {\n  return sumTo(1) === 1 ? null : "x";\n}\n'; const v0 = verdict(mod.run(compose(sol, ch, 'check_s', kit), FUEL), lineCount(sol)); eq([v0.status, v0.inChecks, missingSignatures(sol, ['sumTo(n: i32): i32']).length], ['nocompile', true, 1], 'G4 missing function'); }
  // tags
  eq(splitTag('[tag:off_by_one] it gave 3'), { tag: 'off_by_one', text: 'it gave 3' }, 'splitTag');
  eq(splitTag('plain'), { tag: null, text: 'plain' }, 'splitTag plain');
  // G4: missing function
  eq(missingSignatures('function sumuj(n: i32): i32 {\n  return n;\n}', ['sumuj(n: i32): i32', 'srednia(a: i32, b: i32): f64']), ['srednia(a: i32, b: i32): f64'], 'missingSignatures');
}
{
  // S0 wrapper: line numbers stay, columns of line 1 are moved back, the fix of a diagnostic applies to the learner's own text
  const fn = 'pokaz';
  const learner = 'pokaz("Czesc");\npokaz("Hej")\npokaz("Pa");';
  const w = wrapS0(learner, fn);
  const v = verdict(mod.run(w.src, FUEL), w.lines, { shift: w.shift, wrapped: true });
  eq([v.status, v.diagnostics[0].code, v.diagnostics[0].line], ['nocompile', 'OXS-E0004', 2], 'S0: missing ; reported on the learner line');
  const fix = v.diagnostics[0].fixes[0];
  const fixed = applyFix(learner, fix);
  eq(fixed, 'pokaz("Czesc");\npokaz("Hej");\npokaz("Pa");', 'S0: fix applies to the learner text (offsets moved back)');
  eq(describeFix(learner, fix)[0].after, 'pokaz("Hej");', 'describeFix');
  // line 1 column
  const w1 = wrapS0('pokaz("a")', fn);
  const v1 = verdict(mod.run(w1.src, FUEL), w1.lines, { shift: w1.shift, wrapped: true });
  eq([v1.diagnostics[0].line, v1.diagnostics[0].col], [1, 11], 'S0: column on line 1');
  // diacritics in a string: offsets are characters
  const w2 = wrapS0('pokaz("Cześć")', fn);
  const v2 = verdict(mod.run(w2.src, FUEL), w2.lines, { shift: w2.shift, wrapped: true });
  eq(applyFix('pokaz("Cześć")', v2.diagnostics[0].fixes[0]), 'pokaz("Cześć");', 'S0: fix with diacritics');
  // an extra } is reported past the learner's text: moved onto the last learner line, never dropped
  const w3 = wrapS0('pokaz("a");\n}', fn);
  const v3 = verdict(mod.run(w3.src, FUEL), w3.lines, { shift: w3.shift, wrapped: true });
  eq([v3.status, v3.diagnostics.length > 0, v3.diagnostics[0].line <= w3.lines], ['nocompile', true, true], 'S0: diagnostic past the end is clamped');
  // warnings are not shown at S0
  const w4 = wrapS0('let a = 1;\npokaz("a")', fn);
  const v4 = verdict(mod.run(w4.src, FUEL), w4.lines, { shift: w4.shift, wrapped: true });
  ok(v4.diagnostics.every((d) => d.severity === 'error'), 'S0: only errors shown');
  // a variable called log does not clash with the generated parameter
  const w5 = wrapS0('let log = "x";\npokaz(log);', fn);
  eq(JSON.parse(mod.run(w5.src, FUEL)).lines.map((l) => l.msg), ['x'], 'S0: learner variable log');
  // inputs: the marked line is rewritten
  const a = applyInputs('let name = "Ola"; // input\npokaz(name);', 'input', ['"Ala"']);
  eq(a.src, 'let name = "Ala"; // input\npokaz(name);', 'applyInputs');
  eq(applyInputs('let name = "Ola";\n', 'input', ['"Ala"']).ok, false, 'applyInputs without marker');
  const c = composeOutput('let name = "Ola"; // input\npokaz(name);', { inputs: ['"Ala"'], expect: ['Ala'] }, { fn, marker: 'input' });
  eq(outputVerdict(mod.run(c.src, FUEL), { inputs: ['"Ala"'], expect: ['Ala'] }, c.lines, c.shift).status, 'pass', 'output check pass');
  const f = outputVerdict(mod.run(c.src, FUEL), { inputs: ['"Ala"'], expect: ['Ala', 'x'] }, c.lines, c.shift);
  eq([f.status, f.tag], ['fail', 'missing_line'], 'output check: auto tag missing_line');
  eq(outputVerdict(mod.run(composeOutput('pokaz("b");\npokaz("a");', { expect: ['a', 'b'] }, { fn, marker: 'input' }).src, FUEL), { expect: ['a', 'b'] }, 2, wrapS0('', fn).shift).tag, 'all_at_once', 'output check: auto tag all_at_once');
}
{
  // the hint ladders (plan section 6): unlock rules
  let t = 0;
  const now = () => t;
  const L = new TaskLadder({ audience: 'adults', now });
  eq(L.unlocked(), { h1: false, h2: false, h3: false, h4b: false }, 'ladder: nothing at the start');
  L.checkFailed('a');
  eq(L.unlocked().h1, true, 'ladder: H1 after the first failed Check');
  eq(L.open('h2'), false, 'ladder: H2 is closed before H1 is opened');
  L.open('h1');
  L.checkFailed('a');   // the same source twice does not count
  eq(L.unlocked().h2, false, 'ladder: the same run twice does not count for H2');
  L.checkFailed('b');
  eq(L.unlocked().h2, true, 'ladder: H2 after H1 and a second failed Check');
  L.open('h2');
  eq(L.unlocked().h3, false, 'ladder: H3 needs a third failed Check');
  L.checkFailed('c');
  eq(L.unlocked().h3, true, 'ladder: H3 after the third failed Check');
  L.open('h3');
  eq(L.unlocked().h4b, false, 'ladder: H4b needs time');
  t += THRESHOLDS.H4B_MS_ADULT;
  eq(L.unlocked().h4b, false, 'ladder: H4b needs 4 failures');
  L.runDiffers('d');
  eq(L.unlocked().h4b, true, 'ladder: H4b after H3, 4 failures and 5 minutes');
  L.open('h4b');
  eq(L.solutionRevealed, true, 'ladder: solution revealed flag');
  // time unlocks H2 without a second failed Check (but only after H1)
  const T = new TaskLadder({ audience: 'kids', now }); T.checkFailed('x'); T.open('h1'); t += THRESHOLDS.H2_MS;
  eq(T.unlocked().h2, true, 'ladder: H2 by time');
  // snapshot round trip
  const R = new TaskLadder({ now }); R.restore(JSON.parse(JSON.stringify(L.snapshot())));
  eq([R.opened.h3, R.failedChecks], [true, 3], 'ladder: restore');
  // the fix ladder: only for a diagnostic that repeats, with its card opened; task failures never unlock it
  const D = new DiagLadder();
  D.seen(['OXS-E0004']);
  eq(D.fixUnlocked('OXS-E0004', true), false, 'fix: not after one appearance');
  D.seen(['OXS-E0004', 'OXS-E0004']);
  eq(D.fixUnlocked('OXS-E0004', true), false, 'fix: not without the card');
  D.openCard('OXS-E0004');
  eq([D.fixUnlocked('OXS-E0004', true), D.fixUnlocked('OXS-E0004', false), D.fixUnlocked('OXS-E0005', true)], [true, false, false], 'fix: repeated + card + a machine fix');
  const task = new TaskLadder({ now }); for (let i = 0; i < 9; i++) task.checkFailed('s' + i);
  eq(new DiagLadder().fixUnlocked('OXS-E0004', true), false, 'fix: logic failures do not unlock the fix');
}
{
  // steps: parsing and logic
  const s = buildStep('predict', 'id: p1\nq: Which?\noptions:\n- a\n- b\nanswer: 2\ntags:\n- all_at_once\n- -\n');
  eq([s.answer, s.tags], [1, ['all_at_once', null]], 'predict parse');
  eq(checkPredict(s, '0'), { correct: false, tag: 'all_at_once' }, 'predict wrong tag');
  eq(checkPredict(s, '1').correct, true, 'predict right');
  eq(checkPredict({ mode: 'value', value: '3' }, ' 3 ').correct, true, 'predict value');
  const t2 = buildStep('trace', 'id: t1\ncode:\n  let a = 1;\n  let b = 2;\nvars: a, b\nrows:\n- 1 | 1 | -\n- 2 | =1 | 2\n');
  eq(checkTrace(t2, [['1', ''], ['1', '2']]), { ok: true, wrong: [] }, 'trace ok');
  eq(checkTrace(t2, [['1', ''], ['1', '3']]).wrong, [[1, 1]], 'trace wrong cell');
  const p = buildStep('parsons', 'id: pp\nlines:\n  one\n  two\n  three\n');
  eq(checkParsons(p, ['one', 'two', 'three']).ok, true, 'parsons ok');
  eq(checkParsons(p, ['two', 'one', 'three']).wrongAt, [0, 1], 'parsons wrong');
  const sh = shuffleIndexes(4, 3);
  ok(sh.some((v, i) => v !== i), 'shuffle is never the identity');
  const f = buildStep('faded', 'id: ff\ncode:\n  a ___ b ___\nanswers:\n- x | y\n- z\n');
  { // free names: any valid identifier, the same in every *ident gap (owner 2026-12-02)
    const fi = buildStep('faded', 'id: fi\ncode:\n  let ___ = 1; show(___);\nanswers:\n- imie | *ident\n- imie | *ident\n');
    ok(checkFaded(fi, ['name', 'name']).ok, 'free ident: another name used twice is right');
    ok(checkFaded(fi, ['imie', 'imie']).ok, 'free ident: the suggested name is right');
    ok(!checkFaded(fi, ['name', 'imie']).ok, 'free ident: two different names are wrong');
    ok(!checkFaded(fi, ['let', 'let']).ok && !checkFaded(fi, ['"x"', '"x"']).ok && !checkFaded(fi, ['1a', '1a']).ok, 'free ident: keywords, strings and bad names are wrong');
  }
  eq(checkFaded(f, ['y', 'z']).ok, true, 'faded ok'); eq(checkFaded(f, ['q', 'z']).wrong, [0], 'faded wrong');
  let threw = false; try { buildStep('predict', 'id: x\noptions:\n- a\n- b\nanswer: 5\n'); } catch (e) { threw = true; }
  ok(threw, 'predict with an answer outside the options throws');
  ok(parseBlock('k: v\nl:\n  a\n  b\n').l === 'a\nb', 'literal block');
}

// =====================================================================================================================
// Drawing (8.W2d): run a program on the canvas, `frames` frames, and read the pixels
// FNV-1a 64 over (w le32, h le32, rgba): the function of oxiscript_canvas::Canvas::hash, applied to the picture AFTER the frames
function fnv(w, h, rgba) {
  let x = 0xcbf29ce484222325n; const P = 0x100000001b3n; const M = (1n << 64n) - 1n;
  const eat = (b) => { x ^= BigInt(b); x = (x * P) & M; };
  for (const v of [w, h]) for (let i = 0; i < 4; i++) eat((v >>> (8 * i)) & 255);
  for (const b of rgba) eat(b);
  return x.toString(16).padStart(16, '0');
}
function picture(src, size, frames = 0) {
  runs++;
  const j = JSON.parse(mod.canvas_start(src, FUEL, size.w, size.h));
  let px = null;
  if (j.ok) {
    let left = frames;
    while (left > 0 && j.canvas && j.canvas.animated && !j.stop) {
      const f = JSON.parse(mod.canvas_step(Math.min(left, 16)));
      if (f.stop) j.stop = f.stop;
      if (!f.ran) break;
      left -= f.ran;
    }
    px = Uint8Array.from(mod.canvas_pixels());
  }
  mod.canvas_stop();
  return { j, px, hash: px && fnv(size.w, size.h, px) };
}
const goldenSeen = {};

// =====================================================================================================================
// NEW courses
{
  const isIdent = (v) => JSON.parse(mod.check(`export function main(): void {\n  let ${v} = 1;\n}\n`)).ok;
  const { courses, gl, used, msgs } = loadNewCourses();
  for (const e of validateGlossary(gl, isIdent)) err(e);
  // the shared feedback texts address the learner without gender too (no -łeś / -łaś / -łem / -łam)
  { const g = /ł[ea][śm](?!\p{L})|\bmóg[łl]|\bmogła/u.exec(JSON.stringify(msgs.pl) + fs.readFileSync(path.join(COURSE_DIR, 'adults/survey.json'), 'utf8')); if (g) err(`shared/messages/pl.json: gendered Polish verb form near "${g[0]}"`); }
  for (const id of Object.keys(gl.terms)) if (!used.has(id)) err(`glossary: term "${id}" is defined but never used (remove it or use it)`);
  const asciiOnly = (s, what) => { const m = /[^\x09\x0a\x20-\x7e]/.exec(s); if (m) err(`${what}: non-ASCII character U+${m[0].codePointAt(0).toString(16).toUpperCase()} (identifiers, output and comments are ASCII)`); };
  // an undefined glossary id in raw files fails during loadNewCourses (subst throws); here: ids in lesson.json
  for (const c of courses) {
    if (!c.lessons.length) err(`course ${c.id}: no lessons`);
    for (const L of c.lessons) {
      lessons++;
      const tag = `${c.id}/${L.meta.id}`;
      const m = L.meta;
      for (const k of ['id', 'level', 'strictness', 'mode', 'goal']) if (!m[k]) err(`${tag}: lesson.json has no "${k}"`);
      if ((m.concepts || []).length > 4) err(`${tag}: ${m.concepts.length} concepts (max 4)`);
      if ((m.symbols || []).length > 3) err(`${tag}: ${m.symbols.length} symbols (max 3)`);
      for (const id of m.concepts || []) if (!id.startsWith('kw:') && !gl.terms[id]) err(`${tag}: concept "${id}" is not in the glossary`);
      for (const s of m.symbols || []) if (!gl.symbols[s]) err(`${tag}: symbol "${s}" is not in the glossary`);
      ok(Array.isArray(m.misconceptions) && m.misconceptions.length > 0, `${tag}: lesson.json lists no misconceptions`);
      const stepIds = {};
      for (const lang of ['en', 'pl']) {
        const T = L.text[lang], code = L.code[lang], S = L.steps[lang];
        const at = `${tag} ${lang}`;
        if (!T.meta.title) err(`${at}: no title`);
        if (!T.meta.summary) err(`${at}: no summary`);
        for (const [n, src] of [['starter', code.starter], ['solution', code.solution], ['hint3', code.hint3]]) asciiOnly(src, `${at} ${n}.oxs`);
        for (const w of code.wrong) asciiOnly(w.src, `${at} wrong/${w.name}`);
        asciiOnly(JSON.stringify(code.tests || ''), `${at} tests.json`);
        ok(S.some((s) => s.type === 'predict'), `${at}: no predict step (P1)`);
        ok(S.some((s) => s.type === 'trace'), `${at}: no trace step (P1)`);
        // elaborated feedback (Hattie and Timperley; Keuning): every answer, right or wrong, gets a reason, and a wrong answer names
        // the likely misconception. Applies to BOTH courses. The question must not point at the code by position (the code is
        // drawn after the question). The learner is addressed without gender in Polish (no -łeś / -łaś / -łem / -łam forms).
        const gendered = /ł[ea][śm](?!\p{L})/u;
        for (const s of S) {
          const sat = `${at} step ${s.id}`;
          // the rule (explain) is required everywhere; a choice predict whose every option already has a reason (why) may leave it out
          if (!(c.audience !== 'adults' && s.type === 'predict' && s.mode === 'choice' && !s.explain)) ok(s.explain && s.explain.length >= (c.audience === 'adults' ? 40 : 20), `${sat}: needs an explain (the rule, shown for right and wrong answers)`);
          if (s.type === 'predict' && s.mode === 'choice') {
            ok(s.why.length === s.options.length && s.why.every((w) => w && w.length >= 40), `${sat}: needs one "why" line (>= 40 characters) for each option: the reason it is right, or the misconception behind it`);
            s.options.forEach((_, i) => { if (i !== s.answer && !s.tags[i] && !(s.why[i] || '').length) err(`${sat}: wrong option ${i + 1} has no why`); });
          }
          if (s.type === 'predict' && s.mode === 'value') ok((s.whyWrong && s.whyWrong.length >= 40) || (s.why && s.why.length >= 40), `${sat}: a typed prediction needs whyWrong (the likely misconception) or why (the reason of the right value)`);
          if (['trace', 'parsons', 'faded'].includes(s.type)) ok(s.slip && s.slip.length >= 40, `${sat}: needs a slip (alias: hint; the likely mistake in plain words, shown after a failed Check)`);
          if (/\b(above|below|powyżej|poniżej|wyżej|niżej|powyższ\w*)\b/i.test(s.q)) err(`${sat}: the question says "above/below" but the code is drawn after the question: write "this program"`);
          if (/\bwrong\b|\bźle\b/i.test(s.explain)) err(`${sat}: explain must not say "wrong" (tone rule 5.3)`);
          if (lang === 'pl' && gendered.test([s.q, s.explain, s.slip, s.whyWrong, ...(Array.isArray(s.why) ? s.why : [s.why || ''])].join(' '))) err(`${sat}: gendered Polish verb form (use an impersonal or plural form)`);
        }
        if (lang === 'pl' && gendered.test(T.body + JSON.stringify(L.hints[lang]))) err(`${at}: gendered Polish verb form in the lesson text or hints`);
        stepIds[lang] = S.map((s) => `${s.type}:${s.id}`);
        if (new Set(S.map((s) => s.id)).size !== S.length) err(`${at}: duplicate step ids`);
        const bodyIds = [...T.body.matchAll(/^:::(?:predict|trace|parsons|faded)\s*$/gm)].length;
        eq(bodyIds, S.length, `${at}: step blocks parsed`);
        // misconception tags used anywhere have a sentence; the nudge names a misconception of the lesson
        const tags = new Set();
        for (const s of S) { for (const t of s.tags || []) if (t) tags.add(t); if (s.tag) tags.add(s.tag); }
        for (const t of code.tests || []) if (t.tag) tags.add(t.tag);
        for (const w of code.wrong) if (w.tag) tags.add(w.tag);
        const nud = L.hints[lang].h1.misconception;
        if (!(m.misconceptions || []).includes(nud)) err(`${at}: the H1 nudge names "${nud}", which is not in the lesson's misconceptions`);
        tags.add(nud);
        for (const t of tags) if (!msgs[lang].tags[t]) err(`${at}: misconception tag "${t}" has no sentence in shared/messages/${lang}.json`);
        for (const r of ['h1', 'h2', 'h3']) if (!L.hints[lang][r].text) err(`${at}: hint ${r} has no text`);
        if (!L.hints[lang].h3.code) err(`${at}: hint H3 has no example (hint3.oxs)`);
        if (L.hints[lang].h3.code.trim() === code.solution.trim()) err(`${at}: the H3 example is the solution`);

        if (L.mode === 'output') {
          const fn = L.fn[lang], marker = L.marker[lang];
          const names = code.tests.map((t) => t.id);
          eq(Object.keys(T.meta.checks), names, `${at}: check labels match tests.json`);
          const play = (src, test) => { const c = composeOutput(src, test, { fn, marker }); if (c.error) return { status: 'noinput' }; runs++; return outputVerdict(mod.run(c.src, FUEL), test, c.lines, c.shift); };
          let failing = 0;
          for (const t of code.tests) {
            const v = play(code.solution, t);
            if (v.status !== 'pass') err(`${at}: solution fails ${t.id} -> ${v.status} ${v.got ? `got ${JSON.stringify(v.got)} want ${JSON.stringify(v.want)}` : describe(v)}`);
            const s = play(code.starter, t);
            if (s.status === 'nocompile') err(`${at}: starter does not compile -> ${describe(s)}`);
            if (s.status !== 'pass') failing++;
          }
          if (!failing && T.meta.starterComplete !== 'yes') err(`${at}: every case already passes on the starter`);
          for (const w of code.wrong) {
            if (!w.check) { err(`${at} wrong/${w.name}: first line must be "// expect: <case> <tag|->"`); continue; }
            const t = code.tests.find((x) => x.id === w.check);
            if (!t) { err(`${at} wrong/${w.name}: unknown case ${w.check}`); continue; }
            const v = play(w.src, t);
            if (v.status !== 'fail') err(`${at} wrong/${w.name}: ${w.check} should fail, got ${describe(v)}`);
            else if ((v.tag || null) !== w.tag) err(`${at} wrong/${w.name}: expected tag ${w.tag}, got ${v.tag}`);
            else if (w.tag && !feedback(v, msgs[lang]).includes(msgs[lang].tags[w.tag])) err(`${at} wrong/${w.name}: the tag sentence does not appear in the feedback`);
          }
          // lineTags name the misconception of each output line: one per expected line
          for (const t of code.tests) if (t.lineTags && t.lineTags.length !== t.expect.length) err(`${at} ${t.id}: lineTags has ${t.lineTags.length} entries for ${t.expect.length} output lines`);
          // the H3 example compiles through the wrapper and runs
          { const w = wrapS0(code.hint3, fn); const r = JSON.parse(mod.run(w.src, FUEL)); if (!r.ok) err(`${at}: hint3.oxs does not compile -> ${(r.diagnostics || []).map((d) => `${d.code} ${d.message}`).join(' | ')}`); }
          // code in the prose and in the steps compiles through the same wrapper (the marked blocks are one module, in order)
          const blocks = [...T.body.matchAll(/^```oxs\n([\s\S]*?)^```/gm)].map((x) => x[1]);
          const chk = (src, what) => { const w = wrapS0(src, fn); const r = JSON.parse(mod.run(w.src, FUEL)); if (!r.ok) err(`${at}: ${what} does not compile -> ${(r.diagnostics || []).map((d) => `${d.code} line ${d.line} ${d.message}`).join(' | ')}`); return r; };
          blocks.forEach((b, i) => chk(b, `prose block ${i + 1}`));
          for (const s of S) {
            if (s.type === 'predict' && s.code) {
              const r = chk(s.code, `step ${s.id} code`);
              if (s.verify === 'output') {
                const got = (r.lines || []).map((l) => l.msg).join(' / ');
                if (got !== s.options[s.answer]) err(`${at}: step ${s.id}: the marked answer is "${s.options[s.answer]}" but the program writes "${got}"`);
              }
            }
            if (s.type === 'trace') { chk(s.code, `step ${s.id} code`); const n = s.code.split('\n').length; for (const r of s.rows) if (r.line > n) err(`${at}: step ${s.id}: row for line ${r.line} but the code has ${n}`); }
            if (s.type === 'parsons') chk([...s.lines].join('\n'), `step ${s.id} lines`);
            if (s.type === 'faded') { let k = 0; chk(s.code.replace(/___/g, () => s.answers[k++][0]), `step ${s.id} code with the answers filled in`); }
          }
        }
        else if (L.mode === 'image') {
          const wrap = L.wrap[lang], size = m.canvas || null;
          const names = code.tests.map((t) => t.id);
          eq(Object.keys(T.meta.checks), names, `${at}: check labels match tests.json`);
          const comp = (src, mark = false) => composeImage(src, wrap, { mark, size });
          // an adult fragment (statements only) is put into a main that has a canvas, a module-level text is run as it is
          const asProgram = (src) => (wrap || /^(import|struct|class|function|export|type|interface)\b/m.test(src) ? src : `import { Canvas } from "host:canvas";\nexport function main(__c: Canvas): void {\n${src}\n}\n`);
          const draw = (src, test, mark = false) => { const c = comp(asProgram(src), mark); const r = picture(c.src, c.size, test ? test.frames || 0 : 0); r.c = c; return r; };
          const dTxt = (r) => (r.j.ok ? (r.j.stop ? `stopped ${r.j.stop.reason}` : 'ok') : `does not compile: ${(r.j.diagnostics || []).map((d) => `${d.code} line ${d.line}: ${d.message}`).join(' | ')}`);
          const sol = {};
          let failing = 0;
          for (const t of code.tests) {
            if (t.kind === 'source') {
              if (sourceVerdict(code.solution, t).status !== 'pass') err(`${at}: solution fails the source case ${t.id}`);
              if (sourceVerdict(code.starter, t).status === 'pass') err(`${at}: the starter already satisfies the source case ${t.id}`); else failing++;
              continue;
            }
            const r = draw(code.solution, t);
            sol[t.id] = r;
            if (!r.j.ok || r.j.stop) { err(`${at}: solution of ${t.id} ${dTxt(r)}`); continue; }
            if (process.env.COURSE_GOLDEN) console.log(`golden ${tag} ${t.id}: ${r.hash}`);
            if (!t.golden) err(`${at}: ${t.id} has no "golden" (the canvas hash of the solution's picture: ${r.hash})`);
            else if (t.golden !== r.hash) err(`${at}: ${t.id}: the solution draws ${r.hash}, tests.json says ${t.golden}`);
            const key = `${tag} ${t.id}`;
            if (goldenSeen[key] && goldenSeen[key] !== r.hash) err(`${at}: ${t.id}: the picture differs between languages (${goldenSeen[key]} vs ${r.hash})`);
            goldenSeen[key] = r.hash;
            // the starter compiles and its picture is not the expected one
            const st = draw(code.starter, t);
            if (!st.j.ok) err(`${at}: starter ${dTxt(st)}`);
            else if (imageVerdict(st.px, r.px, t).status !== 'fail') err(`${at}: the starter already draws the picture of ${t.id}`); else failing++;
          }
          if (!failing && T.meta.starterComplete !== 'yes') err(`${at}: every case already passes on the starter`);
          for (const w of code.wrong) {
            if (!w.check) { err(`${at} wrong/${w.name}: first line must be "// expect: <case> <tag|->"`); continue; }
            const t = code.tests.find((x) => x.id === w.check);
            if (!t) { err(`${at} wrong/${w.name}: unknown case ${w.check}`); continue; }
            if (t.kind === 'source') {
              const v = sourceVerdict(w.src, t);
              if (v.status !== 'fail') err(`${at} wrong/${w.name}: ${w.check} should fail`);
              else if ((v.tag || null) !== w.tag) err(`${at} wrong/${w.name}: expected tag ${w.tag}, got ${v.tag}`);
              continue;
            }
            const r = draw(w.src, t);
            if (!r.j.ok || r.j.stop) { err(`${at} wrong/${w.name}: ${dTxt(r)}`); continue; }
            const v = imageVerdict(r.px, sol[t.id].px, t);
            if (v.status !== 'fail') err(`${at} wrong/${w.name}: ${w.check} should fail (the picture is the expected one)`);
            else if ((v.tag || null) !== w.tag) err(`${at} wrong/${w.name}: expected tag ${w.tag}, got ${v.tag} (picture kind ${v.diff.kind})`);
            else if (closeness(v.diff.unionPct) === 'near' && /^(nobounce|ignoredparam|twosquares)/.test(w.name)) err(`${at} wrong/${w.name}: a clearly wrong picture is called "near" (${v.diff.unionPct}% of the ink)`);
            else if (w.tag && !msgs[lang].tags[w.tag]) err(`${at} wrong/${w.name}: tag ${w.tag} has no sentence`);
          }
          // the H3 example, the code of the prose and of the steps draw (no compile error, no trap)
          const okRun = (src, what, mark = true) => { const r = draw(src, null, mark); if (!r.j.ok || r.j.stop) err(`${at}: ${what} ${dTxt(r)}`); return r; };
          okRun(code.hint3, 'hint3.oxs');
          const blocks = [...T.body.matchAll(/^```oxs\n([\s\S]*?)^```/gm)].map((x) => x[1]);
          blocks.forEach((b, i) => okRun(b, `prose block ${i + 1}`));
          for (const s of S) {
            if (s.type === 'predict' && s.code) {
              const r = okRun(s.code, `step ${s.id} code`);
              if (s.verify === 'picture') {
                const same = s.options.map((o, i) => {
                  const pic = parsePicOption(o);
                  if (!pic) { err(`${at}: step ${s.id}: option ${i + 1} is not a "pic: <program> || <text>" choice`); return false; }
                  const pr = okRun(pic.code, `step ${s.id} option ${i + 1}`);
                  return !!pr.px && !!r.px && !imageDiff(pr.px, r.px).differing;
                });
                same.forEach((eqv, i) => { if (eqv !== (i === s.answer)) err(`${at}: step ${s.id}: option ${i + 1} ${eqv ? 'draws the picture of the code but is not the marked answer' : 'is the marked answer but does not draw the picture of the code'}`); });
              } else if (s.options) for (const o of s.options) { const pic = parsePicOption(o); if (pic) okRun(pic.code, `step ${s.id} option`); }
            }
            if (s.type === 'trace') {
              okRun(s.code, `step ${s.id} code`);
              if (s.sim) { const bad = simulateTrace(s, wrap && wrap.names); for (const b of bad) err(`${at}: step ${s.id}: ${b}`); }
            }
            if (s.type === 'parsons') {
              // turtle lessons: the lines run as they are; adult lessons: they must be a stretch of the solution (they need its names)
              if (wrap) okRun([...s.lines].join('\n'), `step ${s.id} lines`);
              else { const nz = (t) => t.split('\n').map((l) => l.trim()).join('\n'); if (!nz(code.solution).includes(nz([...s.lines].join('\n')))) err(`${at}: step ${s.id}: the lines are not a stretch of solution.oxs`); }
            }
            if (s.type === 'faded') { let k = 0; okRun(s.code.replace(/___/g, () => s.answers[k++][0]), `step ${s.id} code with the answers filled in`); }
          }
        }
      }
      eq(stepIds.en, stepIds.pl, `${tag}: both languages have the same steps`);
    }
  }
}


// =====================================================================================================================
// Prerequisites, the diagnose tags of output checks, and the placement survey of the adult course
{
  const { courses, gl, survey } = loadNewCourses();
  for (const c of courses) {
    const seen = new Set();
    for (const L of c.lessons) {
      for (const r of L.meta.requires || []) {
        if (!seen.has(r)) err(`${c.id}/${L.meta.id}: requires "${r}", which is not an EARLIER lesson of the course`);
      }
      seen.add(L.meta.id);
    }
  }
  // diagnose / tagShort / tagLong: exact wrong outputs name a misconception BEFORE the automatic tags
  {
    const t = { id: 'c', expect: ['a', 'b', 'c'], tag: 'fallback', tagShort: 'short', diagnose: [{ got: ['x', 'x', 'x'], tag: 'exact' }] };
    const run = (lines) => outputVerdict(JSON.stringify({ ok: true, lines: lines.map((m) => ({ level: 2, msg: m })) }), t, 3, 0);
    eq(run(['x', 'x', 'x']).tag, 'exact', 'diagnose: exact wrong output');
    eq(run(['a', 'b']).tag, 'short', 'tagShort: a prefix of the expected lines (before the automatic missing_line)');
    eq(run(['a', 'b', 'd']).tag, 'fallback', 'case tag: same number of lines');
    eq(run(['a', 'b', 'c', 'd']).tag, 'extra_line', 'automatic tag: extra line');
  }
  // the survey
  const S = survey.adults;
  ok(!!S, 'the adult course has a survey');
  if (S) {
    const lessonIds = new Set(courses.find((c) => c.id === 'adults').lessons.map((L) => L.meta.id));
    const fn = (l) => gl.terms.show[l];
    for (const lang of ['en', 'pl']) {
      const s = S[lang], at = `survey ${lang}`;
      const self = s.items.filter((i) => i.type === 'self'), pred = s.items.filter((i) => i.type === 'predict');
      eq([s.items.length, self.length, pred.length], [12, 5, 7], `${at}: 12 items = 5 self-assessment + 7 predictions`);
      eq(s.items.map((i) => i.id), ['s1', 's2', 's3', 's4', 's5', 's6', 's7', 's8', 's9', 's10', 's11', 's12'], `${at}: item ids`);
      for (const it of s.items) {
        ok(it.q && it.q.length > 10, `${at} ${it.id}: no question`);
        if (it.type === 'predict') {
          ok(it.options.some((o) => o.v === it.answer), `${at} ${it.id}: the answer is not one of the options`);
          // the answer is VERIFIED by running the program of the question
          const prog = `${it.code || ''}\n${it.run || ''}`.trim();
          if (it.code) {
            const w = wrapS0(prog, fn(lang));
            const r = JSON.parse(mod.run(w.src, FUEL));
            if (!r.ok) err(`${at} ${it.id}: the program does not compile -> ${(r.diagnostics || []).map((d) => `${d.code} ${d.message}`).join(' | ')}`);
            else if (it.expectText !== undefined) {
              const got = r.lines.map((l) => l.msg).join(it.join || ' ');
              if (got !== it.expectText) err(`${at} ${it.id}: the program writes "${got}", the survey expects "${it.expectText}"`);
            }
          }
        }
      }
      for (const sym of s.items.find((i) => i.id === 's2').options.map((o) => o.v)) {
        const id = s.taughtIn[sym];
        ok(id && lessonIds.has(id), `${at}: symbol ${sym} is not mapped to an existing lesson`);
        const L = courses.find((c) => c.id === 'adults').lessons.find((x) => x.meta.id === id);
        if (L && !(L.meta.symbols || []).includes(sym)) err(`${at}: the survey says ${sym} is taught in ${id}, but that lesson does not list it as a symbol`);
      }
    }
    // routing table: every route is reachable, "not sure" counts as not right, a single answer never decides alone
    const right = { s3: '1', s4: '2', s5: 'false', s6: '123', s7: '31', s8: 'B', s9: 'returns' };
    const items = S.en.items;
    const all = (o = {}) => ({ s1: 'lang', s2: [], ...right, ...o });
    eq(surveyScore(items, all()).route, 'fast', 'route: programmer, everything right -> fast');
    eq(surveyScore(items, all({ s1: 'none' })).route, 'a0', 'route: never coded -> a0');
    eq(surveyScore(items, all({ s1: 'little' })).route, 'a1', 'route: a little, all right -> a1');
    eq(surveyScore(items, all({ s1: 'little', s6: '1234' })).route, 'a1', 'route: loop wrong only -> a1');
    eq(surveyScore(items, all({ s1: 'lang', s7: '' })).route, 'a1', 'route: programmer, one slip in s6-s9 -> a1, not fast');
    eq(surveyScore(items, all({ s1: 'little', s3: '5' })).route, 'a0', 'route: assignment wrong -> a0');
    eq(surveyScore(items, all({ s1: 'lang', s5: 'true' })).route, 'a0', 'route: boolean wrong -> a0 (a short warm-up)');
    eq(surveyScore(items, all({ s1: 'little', s4: '' })).route, 'a0', 'route: "not sure" counts as not right');
    eq(surveyScore(items, { s1: 'little' }).route, 'a0', 'route: nothing answered -> a0');
    eq(surveyScore(items, all({ s2: ['<', '>'] })).missing.includes('<='), true, 'unticked symbols are reported');
    eq(typedAll('`{}|&%', ' ` { } | & % '), true, 'typing check ignores spaces');
    eq(typedAll('`{}|&%', '`{}|&'), false, 'typing check: a missing sign');
    eq([routeFromLocation('#route=a1', ''), routeFromLocation('', '?x=1&route=fast'), routeFromLocation('#route=evil', ''), routeFromLocation('#a1', '')], ['a1', 'fast', null, null], 'only a known route name is read from an address');
    ok(ROUTES.length === 3, 'three routes');
  }
}

// isolation: check 2 traps, check 3 never ends, checks 1 and 4 still report
{
  const visitor = 'function one(): i32 {\n  return 1;\n}\n';
  const checks = [
    'function check_a(): string | null {\n  return one() === 1 ? null : "one is not 1";\n}',
    'function check_trap(): string | null {\n  const xs: i32[] = [1];\n  const i = one() + 4;\n  return `${xs[i]}`;\n}',
    'function check_loop(): string | null {\n  let n = 0;\n  while (true) {\n    n += 1;\n  }\n  return null;\n}',
    'function check_d(): string | null {\n  return one() === 2 ? null : "one is not 2";\n}',
  ].join('\n\n');
  const names = listChecks(checks);
  const got = names.map((n) => grade(visitor, checks, n).status);
  const want = ['pass', 'trap', 'trap', 'fail'];
  if (JSON.stringify(got) !== JSON.stringify(want)) err(`isolation: expected ${want} got ${got}`);
}
void refsOf; void subst; void COURSE_DIR; void extractSteps;

if (errors.length) {
  console.error(`course check: ${errors.length} problem(s):`);
  for (const e of errors) console.error('  ' + e);
  process.exit(1);
}
console.log(`course check: ok (${lessons} lessons, ${runs} runs, isolation ok)`);
