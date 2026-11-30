// Loads the course from sites/course: levels.json, one directory per lesson (starter.oxs, solution.oxs, checks.oxs, en.md, pl.md).
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseLesson } from './md.mjs';
import { listChecks } from './grader.mjs';

export const COURSE_DIR = path.dirname(fileURLToPath(import.meta.url));

export function loadCourse(langs = ['en', 'pl']) {
  const levels = JSON.parse(fs.readFileSync(path.join(COURSE_DIR, 'levels.json'), 'utf8'));
  for (const lv of levels) {
    const dir = path.join(COURSE_DIR, lv.id);
    lv.lessons = fs.readdirSync(dir, { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => e.name).sort().map((name) => {
      const d = path.join(dir, name);
      const rd = (f) => fs.readFileSync(path.join(d, f), 'utf8');
      const L = { level: lv.id, id: name, slug: name.replace(/^\d+-/, ''), dir: d, starter: rd('starter.oxs'), solution: rd('solution.oxs'), checks: rd('checks.oxs'), text: {} };
      L.checkNames = listChecks(L.checks);
      for (const l of langs) L.text[l] = parseLesson(rd(`${l}.md`));
      return L;
    });
  }
  return levels;
}
