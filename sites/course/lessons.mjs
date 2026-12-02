// Loads the courses from sites/course.
//  - the OLD course (14 lessons, levels.json: zero, apprentice, craftsman): one directory per lesson (starter.oxs, solution.oxs,
//    checks.oxs, en.md, pl.md). It keeps building until it is replaced (D-46).
//  - the NEW courses (kids/, adults/; D-46): course.json + one directory per lesson with lesson.json, <lang>.md, starter.oxs,
//    solution.oxs, tests.json (output checks) or checks.oxs, hints.json, hint3.oxs and wrong/*.oxs. Every text of a lesson goes
//    through the glossary (glossary.mjs) once per language, so the .oxs of the Polish course has Polish ASCII names and output.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseLesson } from './md.mjs';
import { listChecks } from './grader.mjs';
import { loadGlossary, subst, substDeep } from './glossary.mjs';
import { extractSteps } from './shared/stepdsl.mjs';

export const COURSE_DIR = path.dirname(fileURLToPath(import.meta.url));
export const NEW_COURSES = ['kids', 'adults'];

export function loadCourse(langs = ['en', 'pl']) {
  const levels = JSON.parse(fs.readFileSync(path.join(COURSE_DIR, 'levels.json'), 'utf8'));
  for (const lv of levels) {
    const dir = path.join(COURSE_DIR, lv.id);
    lv.lessons = fs.readdirSync(dir, { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => e.name).sort().map((name) => {
      const d = path.join(dir, name);
      const rd = (f) => fs.readFileSync(path.join(d, f), 'utf8');
      const L = { level: lv.id, id: name, slug: name.replace(/^\d+-/, ''), dir: d, starter: rd('starter.oxs'), solution: rd('solution.oxs'), checks: rd('checks.oxs'), text: {} };
      L.checkNames = listChecks(L.checks);
      L.wrong = readWrong(path.join(d, 'wrong'), (t) => t);
      for (const l of langs) L.text[l] = parseLesson(rd(`${l}.md`));
      return L;
    });
  }
  return levels;
}

/** The checkkit source (shared/checkkit.oxs): helpers that show the learner's values in a failing check. */
export const loadKit = () => fs.readFileSync(path.join(COURSE_DIR, 'shared', 'checkkit.oxs'), 'utf8');

/** wrong/*.oxs: deliberately wrong solutions. First line `// expect: <check or case id> <misconception tag, or - for none>`. */
function readWrong(dir, f) {
  if (!fs.existsSync(dir)) return [];
  return fs.readdirSync(dir).filter((n) => n.endsWith('.oxs')).sort().map((n) => {
    const src = f(fs.readFileSync(path.join(dir, n), 'utf8'));
    const m = /^\/\/ expect: (\S+) (\S+)\n/.exec(src);
    return { name: n, src, check: m ? m[1] : null, tag: m ? (m[2] === '-' ? null : m[2]) : null };
  });
}

/** The messages of one language (shared/messages/<lang>.json), glossary words substituted. */
export function loadMessages(lang, gl, used) {
  const raw = JSON.parse(fs.readFileSync(path.join(COURSE_DIR, 'shared', 'messages', `${lang}.json`), 'utf8'));
  return substDeep(raw, lang, gl, used);
}

/** The placement survey (adults/survey.json) in one language: every `{ en, pl }` object becomes its text for `lang`, and every
 *  string goes through the glossary, so the code of the questions uses the same identifiers as the lessons. */
export function resolveSurvey(o, lang, langs, gl, used) {
  const go = (x) => {
    if (typeof x === 'string') return subst(x, lang, gl, used);
    if (Array.isArray(x)) return x.map(go);
    if (x && typeof x === 'object') {
      const keys = Object.keys(x);
      if (keys.length && keys.every((k) => langs.includes(k)) && 'en' in x) return go(x[lang] ?? x.en);
      return Object.fromEntries(keys.map((k) => [k, go(x[k])]));
    }
    return x;
  };
  return go(o);
}

/** The new courses: [{ id, name, text, audience, lessons: [Lesson] }] plus the glossary and the set of glossary ids in use.
 *  A lesson: { course, id: 'K1.1', slug: 'k1-1', dir, meta (lesson.json), mode: 'output' | 'functions', text[lang] (front
 *  matter + body), steps[lang], code[lang] { starter, solution, tests, checks, hint3, wrong }, hints[lang], marker[lang], fn[lang] }. */
export function loadNewCourses(langs = ['en', 'pl']) {
  const gl = loadGlossary(COURSE_DIR);
  const used = new Set();
  const courses = NEW_COURSES.map((cid) => {
    const base = path.join(COURSE_DIR, cid);
    const c = JSON.parse(fs.readFileSync(path.join(base, 'course.json'), 'utf8'));
    c.lessons = c.lessons.map((rel) => {
      const d = path.join(base, rel);
      const meta = JSON.parse(fs.readFileSync(path.join(d, 'lesson.json'), 'utf8'));
      const L = { course: cid, id: meta.id, slug: meta.id.toLowerCase().replace(/\./g, '-'), dir: d, rel, meta, mode: meta.mode || 'output', text: {}, steps: {}, code: {}, hints: {}, marker: {}, fn: {}, wrap: {} };
      for (const l of langs) {
        const sub = (t) => subst(t, l, gl, used);
        const rd = (f) => sub(fs.readFileSync(path.join(d, f), 'utf8'));
        const has = (f) => fs.existsSync(path.join(d, f));
        L.text[l] = parseLesson(rd(`${l}.md`));
        L.steps[l] = extractSteps(L.text[l].body);
        const code = { starter: rd('starter.oxs'), solution: rd('solution.oxs'), wrong: readWrong(path.join(d, 'wrong'), sub), hint3: has('hint3.oxs') ? rd('hint3.oxs') : '' };
        if (L.mode === 'output' || L.mode === 'image') code.tests = JSON.parse(rd('tests.json')).cases;
        else { code.checks = rd('checks.oxs'); code.checkNames = listChecks(code.checks); }
        L.code[l] = code;
        const h = JSON.parse(fs.readFileSync(path.join(d, 'hints.json'), 'utf8'));
        L.hints[l] = {
          h1: { text: sub(h.h1.text[l]), misconception: h.h1.misconception },
          h2: { text: sub(h.h2.text[l]) },
          h3: { text: sub(h.h3.text[l]), code: code.hint3 },
        };
        L.marker[l] = subst('{{input}}', l, gl, used);
        L.fn[l] = subst('{{show}}', l, gl, used);
        // drawing lessons (mode image): the turtle kit of the kids course, named from the glossary
        L.wrap[l] = meta.wrap === 'turtle' ? { kind: 'turtle', names: Object.fromEntries([['forward', 'forward'], ['right', 'right'], ['left', 'turnLeft'], ['jump', 'jump']].map(([k, id]) => [k, subst(`{{${id}}}`, l, gl, used)])) } : null;
      }
      // glossary ids named by the lesson's own metadata count as used (concepts, symbols)
      for (const id of meta.concepts || []) if (!id.startsWith('kw:')) used.add(id);
      for (const s of meta.symbols || []) used.add('sym:' + s);
      return L;
    });
    return c;
  });
  const msgs = Object.fromEntries(langs.map((l) => [l, loadMessages(l, gl, used)]));
  const survey = {};
  for (const c of courses) if (c.survey) survey[c.id] = Object.fromEntries(langs.map((l) => [l, resolveSurvey(JSON.parse(fs.readFileSync(path.join(COURSE_DIR, c.id, c.survey), 'utf8')), l, langs, gl, used)]));
  return { courses, gl, used, msgs, survey };
}
