// Generated pages of oxiscript.slavekm.pl (8.W2): the course (index + one page per lesson) and the reference
// (changelog, standard library, differences from TypeScript, one page per reason code, /llms.txt).
// Everything is generated from files of the repository, never hand-copied.
import fs from 'node:fs';
import path from 'node:path';
import { loadCourse, loadNewCourses, loadKit, COURSE_DIR } from './lessons.mjs';
import { buildStep } from './shared/stepdsl.mjs';
import { mdToHtml, esc, inlineMd } from './md.mjs';

const GRADER = path.join(COURSE_DIR, 'grader.mjs');
const LESSON_JS = path.join(COURSE_DIR, 'lesson.js');
/** Browser modules next to lesson.js (published under assets/<hash>/shared/, so './shared/x' resolves the same in the repo and on the site). */
const SHARED_JS = ['hints.mjs', 'steps-core.mjs', 'steps.js', 'draw.mjs'];
/** The placement survey page (adults): its script and the pure routing module it imports. */
const SURVEY_JS = ['survey.js', 'survey-core.mjs'];

/** docs/oxiscript/... files used by the reference pages (relative to the repository root). */
const SRC = {
  changelog: 'CHANGELOG.md',
  std: 'docs/oxiscript/std.md',
  template: 'oxiscript/oxiscript-cli/templates/common/AGENTS.md',
  codes: 'oxiscript/oxiscript-abi/registry/codes.txt',
  examples: 'oxiscript/oxiscript-cli/src/examples.rs',
  llms: 'docs/oxiscript/llms.txt',
  // the human version of "What differs from TypeScript" (the dense AGENTS.md text is for models and is not shown)
  differences: { en: 'docs/oxiscript/differences-from-ts.md', pl: 'docs/oxiscript/pl/differences-from-ts.md' },
};

/** The registry: blocks of `key value` lines separated by blank lines. */
export function parseCodes(text) {
  const out = [];
  for (const blk of text.split(/\n\s*\n/)) {
    const d = {};
    for (const line of blk.split('\n')) {
      if (!line.trim() || line.startsWith('#')) continue;
      const i = line.indexOf(' ');
      if (i > 0) d[line.slice(0, i)] = line.slice(i + 1).trim();
    }
    if (d.code) out.push(d);
  }
  return out;
}

/** `oxi explain` examples: (code, failing module, fixed module) triples of examples.rs. A literal that does not parse is skipped. */
export function parseExamples(rs) {
  const body = rs.slice(rs.indexOf('EXAMPLES'));
  const lits = [...body.matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((m) => m[1]);
  const map = new Map();
  for (let i = 0; i + 2 < lits.length; i++) {
    if (!/^OXS-[A-Z]\d{4}$/.test(lits[i])) continue;
    try { map.set(lits[i], [JSON.parse(`"${lits[i + 1]}"`), JSON.parse(`"${lits[i + 2]}"`)]); i += 2; } catch (e) { /* skipped */ }
  }
  return map;
}

const sevKey = (s) => (s === 'error' ? 'severityError' : s === 'warning' ? 'severityWarning' : s === 'note' ? 'severityNote' : 'severityInternal');

export function buildCourse(env) {
  const { site, LANGS, T, layout, pagePath, pre, write, out, ctx, REPO, hashOf, labelsFor } = env;
  const pages = []; // { lang, id }
  const levels = loadCourse(['en', 'pl']);
  const textOf = (L, lang) => L.text[lang] || L.text.en;
  const pick = (o, lang) => o[lang] || o.en;

  // ---- hashed lesson assets (lesson.js + grader.mjs + shared/*: the script imports './grader.mjs' and './shared/...')
  const lessonJs = fs.readFileSync(LESSON_JS, 'utf8');
  const graderJs = fs.readFileSync(GRADER, 'utf8');
  const shared = SHARED_JS.map((f) => [f, fs.readFileSync(path.join(COURSE_DIR, 'shared', f), 'utf8')]);
  const lh = hashOf(lessonJs + graderJs + shared.map((x) => x[1]).join(''));
  write(path.join(out, 'assets', lh, 'lesson.js'), lessonJs);
  write(path.join(out, 'assets', lh, 'grader.mjs'), graderJs);
  for (const [f, c] of shared) write(path.join(out, 'assets', lh, 'shared', f), c);
  const lessonScript = `<script type="module" src="/assets/${lh}/lesson.js"></script>`;
  const kit = loadKit();
  const v2 = loadNewCourses(['en', 'pl']);

  const emit = (lang, id, page, extraScript = '') => {
    write(path.join(out, pagePath(lang, id), 'index.html'), layout(site, lang, id, page, { ...ctx, extraScript, noView: true }));
    pages.push({ lang, id });
  };
  const html = (h) => ({ t: 'html', html: h });
  const L_ = (lang, k) => T(lang, `oxiscript.lesson.${k}`);
  const R_ = (lang, k) => T(lang, `oxiscript.reference.${k}`);
  const fence = (lang, code) => pre(code, lang === 'oxs-err' ? 'oxs' : lang);

  // ---- lessons
  for (const lang of LANGS) {
    for (const lv of levels) {
      lv.lessons.forEach((L, idx) => {
        const tx = textOf(L, lang);
        const id = `course/${lv.id}/${L.id}`;
        const lvName = pick(lv.name, lang);
        const prev = idx > 0 ? lv.lessons[idx - 1] : null;
        const next = idx < lv.lessons.length - 1 ? lv.lessons[idx + 1] : null;
        const link = (L2, label) => `<a class="btn${label === 'next' ? ' primary' : ''}" href="${pagePath(lang, `course/${lv.id}/${L2.id}`)}">${esc(label === 'next' ? L_(lang, 'next') : L_(lang, 'prev'))}: ${esc(textOf(L2, lang).meta.title)}</a>`;
        const crumbs = `<p class="crumbs"><a href="${pagePath(lang, 'course')}">${esc(L_(lang, 'course'))}</a> &rsaquo; ${esc(L_(lang, 'level').replace('{n}', lv.n).replace('{name}', lvName))} &rsaquo; ${esc(L_(lang, 'count').replace('{i}', idx + 1).replace('{n}', lv.lessons.length))}</p>`;
        const labels = labelsFor(lang);
        const data = {
          starter: L.starter,
          mode: 'functions',
          id: `${lv.id}/${L.id}`,
          kit: /\bck_[A-Za-z0-9]+\s*\(/.test(L.checks) ? kit : '',
          msgs: v2.msgs[lang],
          signatures: [...L.solution.matchAll(/^function\s+(?!main\b)([A-Za-z_]\w*)\s*\(([^)]*)\)\s*:\s*([^\n{]+?)\s*\{/gm)].map((m) => `${m[1]}(${m[2]}): ${m[3]}`),
          checksSrc: L.checks,
          checks: L.checkNames.map((n) => ({ name: n, label: tx.meta.checks[n] || n })),
          labels,
          codesBase: pagePath(lang, 'reference/codes'),
        };
        const json = JSON.stringify(data).replace(/</g, '\\u003c');
        const editor = `<section class="pg lesson" id="lesson" data-runner="${ctx.runnerJs}" data-worker="${ctx.workerJs}" aria-labelledby="ls-h">
<h2 id="ls-h">${esc(L_(lang, 'editor'))}</h2>
<div class="pg-bar">
<button type="button" class="btn primary" id="ls-check" disabled>${esc(L_(lang, 'check'))}</button>
<button type="button" class="btn" id="ls-run" disabled>${esc(L_(lang, 'run'))}</button>
<button type="button" class="btn" id="ls-stop" hidden>${esc(T(lang, 'oxiscript.playground.stop'))}</button>
<button type="button" class="btn" id="ls-reset">${esc(L_(lang, 'reset'))}</button>
<span class="pg-status" id="pg-status" role="status" aria-live="polite">${esc(T(lang, 'oxiscript.playground.loadingRunner'))}</span>
</div>
<div class="pg-editor">
<pre class="pg-gutter" id="pg-gutter" aria-hidden="true">1</pre>
<div class="pg-pane"><textarea id="pg-src" spellcheck="false" autocapitalize="off" autocomplete="off" wrap="off" maxlength="50000" aria-label="${esc(T(lang, 'oxiscript.playground.sourceLabel'))}"></textarea></div>
</div>
${T(lang, 'oxiscript.playground.compilerEnglish') ? `<p class="note">${esc(T(lang, 'oxiscript.playground.compilerEnglish'))}</p>` : ''}
<ul class="pg-diags" id="pg-diags"></ul>
<div class="pg-output" id="pg-output" hidden>
<h3>${esc(T(lang, 'oxiscript.playground.outputTitle'))}</h3>
<pre class="code" id="pg-out" tabindex="0"></pre>
<p class="note" id="pg-out-note"></p>
</div>
<h3>${esc(L_(lang, 'checksTitle'))}</h3>
<ul class="checks" id="ls-checks">${L.checkNames.map((n) => `<li data-check="${esc(n)}" data-state="idle"><span class="mark" aria-hidden="true">&middot;</span><span class="lbl">${esc(tx.meta.checks[n] || n)}</span><span class="state"></span><span class="msg"></span></li>`).join('')}</ul>
<p class="ls-summary" id="ls-summary" role="status" aria-live="polite"></p>
<details class="hint solution"><summary>${esc(L_(lang, 'solution'))}</summary><p class="note">${esc(L_(lang, 'solutionNote'))}</p>${pre(L.solution, 'oxs')}</details>
<script type="application/json" id="lesson-data">${json}</script>
</section>`;
        const nav = `<p class="links lesson-nav">${prev ? link(prev, 'prev') : ''} ${next ? link(next, 'next') : `<a class="btn primary" href="${pagePath(lang, 'course')}">${esc(L_(lang, 'toCourse'))}</a>`}</p>`;
        const lead = tx.meta.summary;
        emit(lang, id, {
          title: tx.meta.title, h1: tx.meta.title, lead, desc: lead,
          blocks: [html(`<p class="oldcourse" role="note"><strong>${esc(L_(lang, 'oldCourse'))}.</strong> ${esc(L_(lang, 'oldCourseNote'))}</p>`), html(crumbs), html(`<div class="lesson-text">${mdToHtml(tx.body, { shift: 0, fence })}</div>`), html(editor), html(nav)],
        }, lessonScript);
      });
    }
  }

  // ---- the new courses (D-46): kids and adults
  const stepHtml = (s) => {
    const h = (t) => inlineMd(t || '');
    const o = { ...s, q: h(s.q), explain: h(s.explain), slip: h(s.slip), whyWrong: h(s.whyWrong) };
    if (s.options) o.options = s.options.map((x) => (/^pic:/.test(x) ? x : h(x)));
    if (s.why) o.why = Array.isArray(s.why) ? s.why.map(h) : h(s.why);
    return o;
  };
  for (const lang of LANGS) {
    const L2 = (k) => L_(lang, k);
    for (const c of v2.courses) {
      c.lessons.forEach((L, idx) => {
        const tx = L.text[lang] || L.text.en, code = L.code[lang] || L.code.en;
        const steps = (L.steps[lang] || L.steps.en).map(stepHtml);
        const id = `course/${c.id}/${L.slug}`;
        const lvl = c.levels[L.meta.level];
        const prev = idx > 0 ? c.lessons[idx - 1] : null;
        const next = idx < c.lessons.length - 1 ? c.lessons[idx + 1] : null;
        const nav1 = (L3, label) => `<a class="btn${label === 'next' ? ' primary' : ''}" href="${pagePath(lang, `course/${c.id}/${L3.slug}`)}">${esc(label === 'next' ? L2('next') : L2('prev'))}: ${esc((L3.text[lang] || L3.text.en).meta.title)}</a>`;
        const crumbs = `<p class="crumbs"><a href="${pagePath(lang, 'course')}">${esc(L2('course'))}</a> &rsaquo; ${esc(pick(c.name, lang))} &rsaquo; ${esc(pick(lvl.name, lang))} &rsaquo; ${esc(L2('count').replace('{i}', idx + 1).replace('{n}', c.lessons.length))}</p>`;
        const reqs = (L.meta.requires || []).map((rid) => c.lessons.find((x) => x.meta.id === rid)).filter(Boolean);
        const prereq = `<p class="prereq"><strong>${esc(L2('requires'))}</strong> ${reqs.length ? reqs.map((r) => `<a href="${pagePath(lang, `course/${c.id}/${r.slug}`)}">${esc(r.meta.id)} ${esc((r.text[lang] || r.text.en).meta.title)}</a>`).join(', ') : esc(L2('requiresNone'))}</p>`;
        const checks = L.mode === 'output' || L.mode === 'image' ? code.tests.map((t) => t.id) : code.checkNames;
        const runCase = L.mode === 'output' ? (code.tests.find((t) => t.run) || code.tests[0]) : null;
        const drawing = L.mode === 'image';
        const data = {
          mode: L.mode, id: L.meta.id, audience: c.audience, strictness: L.meta.strictness,
          starter: code.starter, solution: code.solution,
          wrap: L.mode === 'output' ? { fn: L.fn[lang], marker: L.marker[lang] } : null,
          draw: drawing ? { wrap: L.wrap[lang], size: L.meta.canvas || null } : null,
          tests: code.tests || null, runExpect: runCase ? runCase.expect : null,
          checksSrc: code.checks || '', kit: '', signatures: L.meta.signatures || [],
          hints: L.hints[lang], steps, msgs: v2.msgs[lang],
          checks: checks.map((n) => ({ name: n, label: tx.meta.checks[n] || n })),
          labels: labelsFor(lang), codesBase: pagePath(lang, 'reference/codes'),
        };
        const json = JSON.stringify(data).replace(/</g, '\\u003c');
        const editor = `<section class="pg lesson" id="lesson" data-runner="${ctx.runnerJs}" data-worker="${ctx.workerJs}" aria-labelledby="ls-h">
<h2 id="ls-h">${esc(L2('editor'))}</h2>
<p class="note">${esc(L2('makeHelp'))}</p>
<div class="pg-bar">
<button type="button" class="btn primary" id="ls-check" disabled>${esc(L2('check'))}</button>
<button type="button" class="btn" id="ls-run" disabled>${esc(L2('run'))}</button>
<button type="button" class="btn" id="ls-stop" hidden>${esc(T(lang, 'oxiscript.playground.stop'))}</button>
<button type="button" class="btn" id="ls-reset">${esc(L2('reset'))}</button>
<span class="pg-status" id="pg-status" role="status" aria-live="polite">${esc(T(lang, 'oxiscript.playground.loadingRunner'))}</span>
</div>
<div class="pg-editor">
<pre class="pg-gutter" id="pg-gutter" aria-hidden="true">1</pre>
<div class="pg-pane"><textarea id="pg-src" spellcheck="false" autocapitalize="off" autocomplete="off" wrap="off" maxlength="50000" aria-label="${esc(T(lang, 'oxiscript.playground.sourceLabel'))}"></textarea></div>
</div>
${T(lang, 'oxiscript.playground.compilerEnglish') ? `<p class="note">${esc(T(lang, 'oxiscript.playground.compilerEnglish'))}</p>` : ''}
<ul class="pg-diags" id="pg-diags"></ul>
${drawing ? `<div class="pg-pic" id="ls-pic" hidden><h3>${esc(L2('imgRunTitle'))}</h3><canvas class="pic-canvas run-canvas" id="ls-canvas" width="160" height="100" role="img" aria-label="${esc(L2('imgCanvasLabel'))}"></canvas></div>` : ''}
<div class="pg-output" id="pg-output" hidden>
<h3>${esc(T(lang, 'oxiscript.playground.outputTitle'))}</h3>
<pre class="code" id="pg-out" tabindex="0"></pre>
<p class="note" id="pg-out-note"></p>
</div>
<h3>${esc(L2('checksTitle'))}</h3>
<ul class="checks" id="ls-checks">${checks.map((n) => `<li data-check="${esc(n)}" data-state="idle"><span class="mark" aria-hidden="true">&middot;</span><span class="lbl">${esc(tx.meta.checks[n] || n)}</span><span class="state"></span><span class="msg"></span></li>`).join('')}</ul>
<p class="ls-summary" id="ls-summary" role="status" aria-live="polite"></p>
<section class="ladder" id="ls-hints" aria-labelledby="hints-h"><h3 id="hints-h">${esc(L2('hintsTitle'))}</h3><p class="note">${esc(L2('hintsNote'))}</p><div id="ls-hints-body"></div></section>
<script type="application/json" id="lesson-data">${json}</script>
</section>`;
        const nav = `<p class="links lesson-nav">${prev ? nav1(prev, 'prev') : ''} ${next ? nav1(next, 'next') : `<a class="btn primary" href="${pagePath(lang, 'course')}">${esc(L2('toCourse'))}</a>`}</p>`;
        const body = mdToHtml(tx.body, { shift: 0, fence, step: (kind, bodyText) => { const st = buildStep(kind, bodyText); return `<div class="step" data-step-id="${esc(st.id)}"></div>`; } });
        emit(lang, id, {
          title: tx.meta.title, h1: tx.meta.title, lead: tx.meta.summary, desc: tx.meta.summary,
          blocks: [html(crumbs), html(prereq), html(`<div class="lesson-text" id="steps-root"><p class="steps-progress" data-steps-progress role="status"></p>${body}</div>`), html(editor), html(nav)],
        }, lessonScript);
      });
    }
  }


  // ---- the placement survey of the adult course (course plan v2, section 3): routes, never rates
  {
    const sh = hashOf(SURVEY_JS.map((f) => fs.readFileSync(path.join(COURSE_DIR, 'shared', f), 'utf8')).join(''));
    for (const f of SURVEY_JS) write(path.join(out, 'assets', sh, f), fs.readFileSync(path.join(COURSE_DIR, 'shared', f), 'utf8'));
    const surveyScript = `<script type="module" src="/assets/${sh}/survey.js"></script>`;
    const ac = v2.courses.find((c) => c.survey);
    for (const lang of LANGS) {
      const S = v2.survey[ac.id][lang];
      const lessonOf = (id) => ac.lessons.find((x) => x.meta.id === id);
      const href = (id) => pagePath(lang, `course/${ac.id}/${lessonOf(id).slug}`);
      const label = (id) => `${id} ${(lessonOf(id).text[lang] || lessonOf(id).text.en).meta.title}`;
      const diffTitle = T(lang, 'oxiscript.reference.items.differences.title');
      const target = { a0: { href: href('A0.1'), label: label('A0.1') }, a1: { href: href('A1.1'), label: label('A1.1') }, fast: { href: pagePath(lang, 'reference/differences'), label: diffTitle } };
      const alts = { a0: ['a1'], a1: ['a0'], fast: ['a1', 'a0'] };
      const routes = Object.fromEntries(Object.keys(target).map((r) => [r, { ...S.ui.routes[r], ...target[r], alt: alts[r].map((a) => target[a]) }]));
      const taught = Object.fromEntries(Object.entries(S.taughtIn).map(([sym, id]) => [sym, { lesson: id, href: href(id) }]));
      const order = [...S.items.filter((i) => i.type === 'self'), ...S.items.filter((i) => i.type === 'predict')];
      const field = (it, n) => {
        const legend = `<legend><span class="survey-n">${n}/${order.length}</span> ${inlineMd(it.q)}</legend>`;
        const code = it.code ? pre(it.code, 'oxs') : '';
        let ctl = '';
        if (it.input === 'text') ctl = `<label class="step-lbl sr" for="${it.id}-in">${esc(it.q.replace(/`/g, ''))}</label><input type="text" class="step-in" id="${it.id}-in" name="${it.id}" autocomplete="off" autocapitalize="off" spellcheck="false" inputmode="text">${it.hint ? `<p class="note">${esc(it.hint)}</p>` : ''}`;
        else {
          const kind = it.input === 'checkbox' ? 'checkbox' : 'radio';
          const opts = [...it.options];
          if (it.type === 'predict') opts.push({ v: '', t: S.ui.notSure });
          ctl = opts.map((o, k) => `<div class="step-opt"><input type="${kind}" name="${it.id}" id="${it.id}-${k}" value="${esc(o.v)}"><label for="${it.id}-${k}">${inlineMd(o.t)}</label></div>`).join('');
        }
        return `<fieldset class="survey-q" data-item="${it.id}">${legend}${code}${ctl}</fieldset>`;
      };
      let n = 0;
      const self = order.filter((i) => i.type === 'self').map((i) => field(i, ++n)).join('');
      const pred = order.filter((i) => i.type === 'predict').map((i) => field(i, ++n)).join('');
      const data = {
        items: S.items.map((i) => ({ id: i.id, type: i.type, input: i.input || 'radio', options: (i.options || []).map((o) => ({ v: o.v })), answer: i.answer ?? null })),
        ui: S.ui, routes, taught, typing: S.typing, mapHref: `${pagePath(lang, 'course')}#course-${ac.id}`,
      };
      const json = JSON.stringify(data).replace(/</g, '\\u003c');
      const form = `<form id="survey-form" class="survey" novalidate>
<h2>${esc(S.ui.selfTitle)}</h2>${self}
<h2>${esc(S.ui.predictTitle)}</h2><p class="note">${esc(S.ui.predictNote)}</p>${pred}
<p class="links"><button type="submit" class="btn primary" id="survey-go">${esc(S.ui.submit)}</button> <a class="btn" href="${href('A0.1')}">${esc(S.ui.skip)}</a></p>
</form>
<section id="survey-result" class="survey-result" aria-labelledby="survey-result-h" aria-live="polite" hidden></section>
<noscript><p class="note">${esc(S.ui.skip)}: <a href="${href('A0.1')}">${esc(label('A0.1'))}</a></p></noscript>
<script type="application/json" id="survey-data">${json}</script>`;
      const crumbs = `<p class="crumbs"><a href="${pagePath(lang, 'course')}">${esc(L_(lang, 'course'))}</a> &rsaquo; ${esc(pick(ac.name, lang))} &rsaquo; ${esc(S.title)}</p>`;
      emit(lang, `course/${ac.id}/${S.id}`, { title: S.title, h1: S.title, lead: S.lead, desc: S.summary, blocks: [html(crumbs), html(`<p class="note">${esc(S.privacy)}</p>`), html(form)] }, surveyScript);
    }
  }

  // ---- reference sources
  const read = (f, lang) => fs.readFileSync(path.join(REPO, lang ? SRC[f][lang] : SRC[f]), 'utf8');
  const codes = parseCodes(read('codes'));
  const examples = parseExamples(read('examples'));
  const codeHref = (lang, c) => pagePath(lang, `reference/codes/${c}`);

  const note = (lang) => `<p class="note">${esc(R_(lang, 'englishNote'))}</p>`;
  const changelog = (() => {
    const md = read('changelog');
    const parts = md.split(/^(?=## )/m).filter((p) => /^## OxiScript /.test(p));
    return parts.join('\n');
  })();
  const stdMd = read('std').replace(/^# .*\n/, '');
  // the differences page exists in English and Polish; any other language shows the English one
  const diffMd = (lang) => read('differences', lang === 'pl' ? 'pl' : 'en').replace(/^# .*\n/, '');
  // links to reason codes are written site-absolute for English; other languages live under /<lang>/
  const langLinks = (lang, h) => (lang === 'en' ? h : h.replace(/href="\/reference\//g, `href="/${lang}/reference/`));

  for (const lang of LANGS) {
    const listing = [
      ['changelog', 'reference/changelog'], ['std', 'reference/std'], ['differences', 'reference/differences'], ['codes', 'reference/codes'], ['llms', null],
    ];
    emit(lang, 'reference/changelog', { title: R_(lang, 'items.changelog.title'), h1: R_(lang, 'items.changelog.title'), lead: R_(lang, 'items.changelog.desc'), desc: R_(lang, 'items.changelog.desc'), blocks: [html(note(lang)), html(`<div class="doc">${mdToHtml(changelog, { shift: 0, fence })}</div>`)] });
    emit(lang, 'reference/std', { title: R_(lang, 'items.std.title'), h1: R_(lang, 'items.std.title'), lead: R_(lang, 'items.std.desc'), desc: R_(lang, 'items.std.desc'), blocks: [html(note(lang)), html(`<div class="doc">${mdToHtml(stdMd, { shift: 0, fence })}</div>`)] });
    emit(lang, 'reference/differences', { title: R_(lang, 'items.differences.title'), h1: R_(lang, 'items.differences.title'), lead: R_(lang, 'items.differences.desc'), desc: R_(lang, 'items.differences.desc'), blocks: [...(lang === 'pl' ? [] : [html(note(lang))]), html(`<div class="doc differences">${langLinks(lang, mdToHtml(diffMd(lang), { shift: 0, fence, rejected: R_(lang, 'rejected') }))}</div>`)] });
    // the codes index
    const rows = codes.map((c) => `<tr><td><a href="${codeHref(lang, c.code)}"><code>${esc(c.code)}</code></a></td><td>${esc(R_(lang, sevKey(c.severity)))}</td><td>${esc(c.title)}</td></tr>`).join('');
    emit(lang, 'reference/codes', {
      title: R_(lang, 'items.codes.title'), h1: R_(lang, 'items.codes.title'), lead: R_(lang, 'items.codes.desc'), desc: R_(lang, 'items.codes.desc'),
      blocks: [html(note(lang)), html(`<div class="tablewrap"><table><thead><tr><th scope="col">${esc(R_(lang, 'colCode'))}</th><th scope="col">${esc(R_(lang, 'colSeverity'))}</th><th scope="col">${esc(R_(lang, 'colTitle'))}</th></tr></thead><tbody>${rows}</tbody></table></div>`)],
    });
    for (const c of codes) {
      const ex = examples.get(c.code);
      const bits = [];
      bits.push(`<p><strong>${esc(R_(lang, sevKey(c.severity)))}</strong> &middot; ${esc(R_(lang, 'phase'))}: <code>${esc(c.phase)}</code></p>`);
      bits.push(`<h2>${esc(R_(lang, 'message'))}</h2>${pre(c.message, 'text')}`);
      if (c.fix) bits.push(`<h2>${esc(R_(lang, 'howToFix'))}</h2><p>${inlineMd(c.fix)}</p>`);
      if (ex) bits.push(`<h2>${esc(R_(lang, 'exampleBad'))}</h2>${pre(ex[0], 'oxs')}<h2>${esc(R_(lang, 'exampleGood'))}</h2>${pre(ex[1], 'oxs')}`);
      bits.push(`<p class="note">${esc(R_(lang, 'explainCli').replace('{code}', c.code))}</p>`);
      bits.push(`<p class="links"><a class="btn" href="${pagePath(lang, 'reference/codes')}">${esc(R_(lang, 'allCodes'))}</a></p>`);
      emit(lang, `reference/codes/${c.code}`, { title: `${c.code}: ${c.title}`, h1: `${c.code}: ${c.title}`, lead: '', desc: `${c.code}: ${c.title}. ${c.fix || ''}`.slice(0, 200), blocks: [html(note(lang)), html(bits.join('\n'))] });
    }
    void listing;
  }
  write(path.join(out, 'llms.txt'), read('llms'));
  return { pages, levels, codes };
}

/** The course index (widget `course`): the two new courses (in preparation), then the old course with its levels, then the outline of what is not written yet. */
export function courseIndexHtml(env, lang) {
  const { T, pagePath } = env;
  const levels = loadCourse(['en', 'pl']);
  const v2 = loadNewCourses(['en', 'pl']);
  const textOf = (L) => L.text[lang] || L.text.en;
  const pick = (o) => o[lang] || o.en;
  const lessonLi = (c, L) => `<li><a href="${pagePath(lang, `course/${c.id}/${L.slug}`)}"><strong>${esc(L.meta.id)} ${esc((L.text[lang] || L.text.en).meta.title)}</strong></a> <span class="dim">${esc((L.text[lang] || L.text.en).meta.summary)}</span></li>`;
  const fresh = v2.courses.map((c) => {
    const survey = c.survey ? `<p class="survey-link"><a class="btn primary" href="${pagePath(lang, `course/${c.id}/${v2.survey[c.id].en.id}`)}">${esc(T(lang, 'oxiscript.lesson.surveyLink'))}</a> <span class="dim">${esc(T(lang, 'oxiscript.lesson.surveyNote'))}</span></p>` : '';
    const lv = Object.keys(c.levels).map((k) => { const ls = c.lessons.filter((L) => L.meta.level === k); return ls.length ? `<h3 id="level-${c.id}-${k}">${esc(pick(c.levels[k].name))}</h3>${c.levels[k].note ? `<p class="prereq">${esc(pick(c.levels[k].note))}</p>` : ''}<ol class="lessons">${ls.map((L) => lessonLi(c, L)).join('')}</ol>` : ''; }).join('');
    return `<section class="level course-new" id="course-${c.id}"><h2>${esc(pick(c.name))} <span class="badge">${esc(T(lang, 'oxiscript.lesson.newBadge'))}</span></h2><p>${esc(pick(c.text))}</p>${survey}${lv}</section>`;
  }).join('');
  const old = levels.map((lv) => {
    const name = (lv.name[lang] || lv.name.en);
    return `<section class="level"><h3 id="level-${lv.id}">${esc(T(lang, 'oxiscript.lesson.level').replace('{n}', lv.n).replace('{name}', name))}</h3><p>${esc(lv.text[lang] || lv.text.en)}</p><ol class="lessons">${lv.lessons.map((L) => `<li><a href="${pagePath(lang, `course/${lv.id}/${L.id}`)}"><strong>${esc(textOf(L).meta.title)}</strong></a> <span class="dim">${esc(textOf(L).meta.summary)}</span></li>`).join('')}</ol></section>`;
  }).join('');
  const later = T(lang, 'oxiscript.course.levels').slice(levels.length);
  return fresh + `<h2 id="old-course">${esc(T(lang, 'oxiscript.lesson.oldCourse'))}</h2><p class="note">${esc(T(lang, 'oxiscript.lesson.oldCourseNote'))}</p>` + old + `<h2>${esc(T(lang, 'oxiscript.lesson.later'))}</h2><ol class="levels" start="${levels.length}">${later.map((l) => `<li><strong>${esc(l.name)}</strong> ${esc(l.text)}</li>`).join('')}</ol>`;
}

export function referenceIndexHtml(env, lang) {
  const { T, pagePath } = env;
  const items = [['changelog', 'reference/changelog'], ['std', 'reference/std'], ['differences', 'reference/differences'], ['codes', 'reference/codes']];
  return `<ul class="reflist">${items.map(([k, id]) => `<li><a href="${pagePath(lang, id)}"><strong>${esc(T(lang, `oxiscript.reference.items.${k}.title`))}</strong></a> <span class="dim">${esc(T(lang, `oxiscript.reference.items.${k}.desc`))}</span></li>`).join('')}<li><a href="/llms.txt"><strong>llms.txt</strong></a> <span class="dim">${esc(T(lang, 'oxiscript.reference.items.llms.desc'))}</span></li></ul><p class="note">${esc(T(lang, 'oxiscript.reference.englishNote'))}</p>`;
}
