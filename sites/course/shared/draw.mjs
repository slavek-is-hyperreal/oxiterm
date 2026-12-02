// Drawing lessons (8.W2d, lesson mode "image"): the learner's program draws on `host:canvas@1`; the grader runs it and the
// lesson's own solution on the same deterministic canvas (the same pixels on every host, 8.Draw) and compares the two
// RGBA buffers. Pure functions only (no DOM, no wasm): used by lesson.js in the browser and by sites/test/course_check.mjs.
import { lineCount } from '../grader.mjs';

/** Canvas of the turtle lessons (kids): small, shown three times larger. */
export const TURTLE_SIZE = { w: 160, h: 120 };
/** Canvas of the adult lessons: the page default of `host:canvas@1`, unless a lesson says otherwise. */
export const DEFAULT_SIZE = { w: 160, h: 100 };

/** The turtle kit of the kids course (S0 style): the page supplies the canvas, the turtle and its commands; the learner
 *  writes statements (and, from the lesson about functions, nested `function` declarations: a nested function cannot capture
 *  the learner's variables, but it may call the kit, which is top-level). `names` are the glossary identifiers
 *  { forward, right, left, jump }. Direction is the Scratch one: 90 = right, 180 = down, 270 = left, 0 = up; the turtle starts
 *  at (40, 40) facing right. The kit only collects segments; `__end` paints them (thickness 2, one ink colour) and, when
 *  `mark` is set, the turtle itself (a marker is shown in predict pictures and in Run, never in a graded picture).
 *  The head sits on ONE line (like wrapS0), so the line numbers of the learner's text do not move. */
export function wrapTurtle(learner, names, { mark = false } = {}) {
  const head = [
    'import { Canvas } from "host:canvas";',
    'class __Tur { x: i32 = 40; y: i32 = 40; d: i32 = 90; n: i32 = 0; s: i32[] = []; }',
    'const __t = new __Tur();',
    'function __go(n: i32, ink: bool): void {',
    'const x0 = __t.x; const y0 = __t.y;',
    'if (__t.d === 90) { __t.x = __t.x + n; } else if (__t.d === 180) { __t.y = __t.y + n; } else if (__t.d === 270) { __t.x = __t.x - n; } else { __t.y = __t.y - n; }',
    'if (ink && __t.n < 1000) { __t.n = __t.n + 1; __t.s.push(x0); __t.s.push(y0); __t.s.push(__t.x); __t.s.push(__t.y); }',
    '}',
    `function ${names.forward}(n: i32): void { __go(n, true); }`,
    `function ${names.jump}(n: i32): void { __go(n, false); }`,
    `function ${names.right}(): void { __t.d = (__t.d + 90) % 360; }`,
    `function ${names.left}(): void { __t.d = (__t.d + 270) % 360; }`,
    'function __end(c: Canvas, mark: bool): void {',
    'const ink = c.rgb(27, 79, 156);',
    'c.clear(c.rgb(255, 255, 255));',
    'for (const i of range(0, __t.n)) {',
    'const a = __t.s[i * 4] as f64; const b = __t.s[i * 4 + 1] as f64; const e = __t.s[i * 4 + 2] as f64; const f = __t.s[i * 4 + 3] as f64;',
    'c.line(a, b, e, f, ink); c.line(a + 1.0, b + 1.0, e + 1.0, f + 1.0, ink);',
    '}',
    'if (mark) {',
    'const px = __t.x as f64; const py = __t.y as f64; const orn = c.rgb(255, 140, 0);',
    'c.circle(px, py, 4.0, orn, true);',
    'if (__t.d === 90) { c.line(px, py, px + 9.0, py, orn); } else if (__t.d === 180) { c.line(px, py, px, py + 9.0, orn); } else if (__t.d === 270) { c.line(px, py, px - 9.0, py, orn); } else { c.line(px, py, px, py - 9.0, orn); }',
    '}',
    '}',
    'export function main(__cv: Canvas): void { ',
  ].join(' ');
  return { src: `${head}${learner}\n__end(__cv, ${mark ? 'true' : 'false'});\n}\n`, shift: head.length, lines: lineCount(learner), size: TURTLE_SIZE };
}

/** Program and canvas size for one image run. `wrap` is `{ kind: 'turtle', names }` for the kids course and null for a lesson in
 *  which the learner writes the whole program (adults); `size` ({ w, h }) overrides the default canvas. */
export function composeImage(learner, wrap, { mark = false, size = null } = {}) {
  if (wrap && wrap.kind === 'turtle') return wrapTurtle(learner, wrap.names, { mark });
  return { src: learner, shift: 0, lines: lineCount(learner), size: size || DEFAULT_SIZE };
}

/** The ink of a buffer: the pixels that differ from the corner pixel (a lesson canvas is cleared to one background).
 *  0/1 per pixel. */
function inkOf(px) {
  const n = px.length / 4, out = new Uint8Array(n);
  const r = px[0], g = px[1], b = px[2];
  for (let i = 0; i < n; i++) out[i] = px[i * 4] !== r || px[i * 4 + 1] !== g || px[i * 4 + 2] !== b ? 1 : 0;
  return out;
}

/** Compare two RGBA buffers of the same canvas: { same, total, differing, pct, kind, mask }.
 *  `kind` says what is wrong, for the sentence of the lesson: 'blank' (nothing drawn), 'missing_part' (all the learner drew is
 *  in the expected picture, but the expected one has more), 'extra_part' (the learner drew all of it and more), 'different'.
 *  The mask marks the differing pixels (1) for the "differences" picture. */
export function imageDiff(got, want) {
  if (got.length !== want.length || got.length === 0) return { same: false, total: 0, differing: 0, pct: 100, kind: 'different', mask: null };
  const total = got.length / 4;
  const mask = new Uint8Array(total);
  let differing = 0;
  for (let i = 0; i < total; i++) {
    const j = i * 4;
    if (got[j] !== want[j] || got[j + 1] !== want[j + 1] || got[j + 2] !== want[j + 2]) { mask[i] = 1; differing++; }
  }
  if (!differing) return { same: true, total, differing: 0, pct: 0, unionPct: 0, union: 0, kind: null, mask };
  const gi = inkOf(got), wi = inkOf(want);
  let gInk = 0, gOut = 0, wOut = 0;
  for (let i = 0; i < total; i++) { if (gi[i]) { gInk++; if (!wi[i]) gOut++; } if (wi[i] && !gi[i]) wOut++; }
  let union = 0;
  for (let i = 0; i < total; i++) if (gi[i] || wi[i]) union++;
  const unionPct = union ? Math.round((differing * 10000) / union) / 100 : 100;   // share of the INK that differs: a thin line on a big canvas is not 'almost the same'
  const kind = gInk === 0 ? 'blank' : gOut === 0 && wOut > 0 ? 'missing_part' : wOut === 0 && gOut > 0 ? 'extra_part' : 'different';
  return { same: false, total, differing, pct: Math.round((differing * 10000) / total) / 100, unionPct, union, kind, mask };
}

/** Verdict of one picture case. `got` and `want` are RGBA buffers (the learner's and the solution's); `test` is a case of
 *  tests.json: { tolerance (percent of the pixels, default 0), tag (misconception when nothing more specific is known),
 *  tags: { missing_part, extra_part, blank, different } -> a misconception id of the lesson }. A generic sentence exists for
 *  blank, missing and extra parts (messages tags image_blank, image_missing_part, image_extra_part). */
export function imageVerdict(got, want, test) {
  const d = imageDiff(got, want);
  const tol = typeof test.tolerance === 'number' ? test.tolerance : 0;
  if (d.same || d.pct <= tol) return { status: 'pass', diff: d };
  const map = test.tags || {};
  const tag = map[d.kind] || (d.kind === 'different' ? test.tag || null : 'image_' + d.kind);
  return { status: 'fail', diff: d, tag, message: '' };
}

/** How far a picture is from the expected one, in words (an 11-year-old does not read "12.4%"): key into messages.fmt. */
export const closeness = (unionPct) => (unionPct < 8 ? 'near' : unionPct < 40 ? 'part' : 'far');

/** Comments and string literals removed, so that a comment which says "use for" does not count. */
export const stripCommentsAndStrings = (src) => src.replace(/\/\*[\s\S]*?\*\//g, ' ').replace(/\/\/[^\n]*/g, ' ').replace(/"(?:[^"\\\n]|\\.)*"/g, '""').replace(/`(?:[^`\\]|\\.)*`/g, '``');

/** A source-level case ({ kind: "source", mustContain: ["for", "function kwadrat"], tag }): each entry is a word or a few
 *  words in a row; the name must be followed by `(` or `{`. */
export function sourceVerdict(learner, test) {
  const s = stripCommentsAndStrings(learner);
  const has = (w) => new RegExp(`(^|[^A-Za-z0-9_])${w.trim().split(/\s+/).map((x) => x.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('\\s+')}(\\s*[({]|\\s+[A-Za-z_])`).test(s);
  const miss = (test.mustContain || []).filter((w) => !has(w));
  return miss.length ? { status: 'fail', tag: test.tag || null, miss, message: '' } : { status: 'pass' };
}

/** One picture of a `pic:` choice of a predict step: `pic: <turtle program> || <text alternative>`. */
export function parsePicOption(opt) {
  const m = /^pic:\s*([\s\S]*?)\s*\|\|\s*([\s\S]*)$/.exec(opt);
  return m ? { code: m[1].trim(), alt: m[2].trim() } : null;
}
