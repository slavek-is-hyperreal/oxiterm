#!/usr/bin/env node
// CI gate of the course (8.W2): runs every lesson through the SAME runner bundle the browser loads (sites/.build/pkg_run,
// or OXI_RUN_PKG) and the SAME grader (sites/course/grader.mjs).
//   - the starter compiles, and at least one check fails on it (unless the lesson says `starterComplete: yes`)
//   - every check passes on the solution
//   - both languages list exactly the checks of checks.oxs
//   - the ```oxs blocks of a lesson text, joined in order, pass `check`
//   - isolation: a trap and an endless loop in one check do not hide the others
// Exit code 1 on any problem.
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';
import { loadCourse } from '../course/lessons.mjs';
import { compose, verdict, lineCount, listChecks } from '../course/grader.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const PKG = process.env.OXI_RUN_PKG || path.join(HERE, '../.build/pkg_run');
const FUEL = 10_000_000;
const mod = await import(pathToFileURL(path.join(PKG, 'oxiscript_runner.js')).href);
mod.initSync({ module: fs.readFileSync(path.join(PKG, 'oxiscript_runner_bg.wasm')) });

const errors = [];
const err = (m) => errors.push(m);
const grade = (visitor, checks, name) => verdict(mod.run(compose(visitor, checks, name), FUEL), lineCount(visitor));
const describe = (v) => v.status + (v.message ? `: ${v.message}` : '') + (v.diagnostics ? ` ${v.diagnostics.map((d) => `${d.code} line ${d.line}: ${d.message}`).join(' | ')}` : '') + (v.inChecks ? ' (error inside the lesson checks)' : '');

let lessons = 0, runs = 0;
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

if (errors.length) {
  console.error(`course check: ${errors.length} problem(s):`);
  for (const e of errors) console.error('  ' + e);
  process.exit(1);
}
console.log(`course check: ok (${lessons} lessons, ${runs} runs, isolation ok)`);
