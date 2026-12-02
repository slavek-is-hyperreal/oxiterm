// The logic of the lesson steps (predict, trace, parsons, faded), without the DOM, so the CI can test it. steps.js draws it.
// No step blocks the lesson and none is scored for a grade: the page says what matches and what does not.

const norm = (s) => String(s).trim().replace(/\s+/g, ' ');

/** predict: `answer` is the option index (choice) or the typed text (value). Returns { correct, tag }: the tag of the
 *  misconception the chosen wrong option exposes (messages.tags[tag] has its sentence). */
export function checkPredict(step, answer) {
  if (step.mode === 'choice') {
    const i = Number(answer);
    const correct = i === step.answer;
    return { correct, tag: correct ? null : (step.tags && step.tags[i]) || null };
  }
  const correct = norm(answer) === norm(step.value);
  return { correct, tag: correct ? null : step.tag || null };
}

/** trace: `cells` is one array of typed texts per row (given cells included). Returns the wrong cells as [row, col] pairs. */
export function checkTrace(step, cells) {
  const wrong = [];
  step.rows.forEach((r, ri) => r.cells.forEach((c, ci) => {
    if (c.given) return;
    if (norm((cells[ri] || [])[ci] ?? '').toLowerCase() !== norm(c.v).toLowerCase()) wrong.push([ri, ci]);
  }));
  return { ok: wrong.length === 0, wrong };
}

/** A fixed, readable shuffle (a seeded linear congruential generator): the same order on every load, never the right one. */
export function shuffleIndexes(n, seed = 7) {
  const idx = [...Array(n).keys()];
  let s = seed >>> 0;
  const rnd = () => { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; };
  for (let tries = 0; tries < 20; tries++) {
    for (let i = n - 1; i > 0; i--) { const j = Math.floor(rnd() * (i + 1)); [idx[i], idx[j]] = [idx[j], idx[i]]; }
    if (n < 2 || idx.some((v, i) => v !== i)) break;
  }
  return idx;
}

/** parsons: `order` is the learner's arrangement as the lines' texts. Correct when the needed lines are in the right order
 *  and every distractor is after them. */
export function checkParsons(step, order) {
  const need = step.lines;
  const ok = need.every((l, i) => order[i] === l) && order.length === need.length + step.distractors.length
    && order.slice(need.length).every((l) => step.distractors.includes(l));
  const wrongAt = need.map((l, i) => (order[i] === l ? -1 : i)).filter((i) => i >= 0);
  return { ok, wrongAt };
}

/** faded: `values` is one typed text per gap; each gap accepts the alternatives of the step. */
// A gap whose alternatives include `*ident` accepts ANY valid name the learner chooses (the first alternative
// is only the suggested word shown by "show answer"), provided every `*ident` gap of the step holds the SAME
// name: `let ___ = "Ala"; show(___);` is right with `imie`, `name` or `x` (owner 2026-12-02: a correct
// program must not be marked wrong because the learner picked another variable name).
export const FREE_IDENT = '*ident';
const IDENT = /^[A-Za-z_][A-Za-z0-9_]*$/;
const KEYWORDS = new Set(['let', 'const', 'function', 'return', 'if', 'else', 'for', 'of', 'while', 'switch', 'case',
  'break', 'continue', 'true', 'false', 'null', 'struct', 'class', 'interface', 'type', 'enum', 'new', 'this',
  'import', 'export', 'from', 'as', 'law', 'mutating', 'async', 'await', 'spawn', 'isolate', 'defer', 'var',
  'any', 'undefined', 'typeof', 'instanceof', 'in', 'delete', 'throw', 'try', 'catch', 'void']);

export function checkFaded(step, values) {
  const wrong = [];
  const free = [];
  step.answers.forEach((alts, i) => {
    const v = norm(values[i] ?? '');
    if (alts.includes(FREE_IDENT)) {
      if (IDENT.test(v) && !KEYWORDS.has(v)) free.push([i, v]);
      else wrong.push(i);
    } else if (!alts.map(norm).includes(v)) wrong.push(i);
  });
  if (new Set(free.map(([, v]) => v)).size > 1) for (const [i] of free) wrong.push(i);
  wrong.sort((a, b) => a - b);
  return { ok: wrong.length === 0, wrong };
}

/** The faded code split at its gaps: [text, gap, text, gap, text]. */
export function splitGaps(code) {
  return code.split('___');
}
