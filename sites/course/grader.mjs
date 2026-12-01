// Course grader: shared by the lesson page (browser, in sites/course/lesson.js) and by sites/test/course_check.mjs (node CI).
// Pure functions only: no DOM, no wasm. Two kinds of lesson:
//  - function lessons (all of the old course, S2 and later): the visitor writes functions and the lesson file has checks,
//    every check a function `function check_<name>(): string | null` (null = pass, a string = what went wrong). Each check
//    runs as its own program, with its own `run` call, so a trap or an endless loop in one check cannot hide the others.
//  - output lessons (S0/S1, G14): the visitor writes statements; the page wraps them in a generated `main` (wrapS0), runs
//    the program, and compares the lines it wrote with the expected lines of each case in tests.json.
// A failing check may start its text with `[tag:misconception_id] `: the tag is stripped and the page shows the sentence
// that shared/messages/<lang>.json has for it (misconception tags, G3).

const MAIN_RE = /export\s+function\s+main\s*\(/;
const IMPORT_RE = /^[ \t]*import\s*\{([^}]*)\}\s*from\s*"([^"]+)"\s*;?[ \t]*$/gm;
const TAG_RE = /^\[tag:([a-z][a-z0-9_]*)\]\s*/;

/** Names of the checks, in file order. */
export function listChecks(checksSrc) {
  return [...checksSrc.matchAll(/^\s*(?:export\s+)?function\s+(check_[A-Za-z0-9_]+)\s*\(/gm)].map((m) => m[1]);
}

/** `import { a, b } from "m";` lines of a source: [{ mod, names, text }]. */
export function parseImports(src) {
  return [...src.matchAll(IMPORT_RE)].map((m) => ({ mod: m[2], names: m[1].split(',').map((s) => s.trim()).filter(Boolean), text: m[0] }));
}

/** Names the source declares itself: imported names (the local name after `as`) and top-level function names. */
export function declaredNames(src) {
  const out = new Set();
  for (const i of parseImports(src)) for (const n of i.names) out.add(n.split(/\s+as\s+/).pop().trim());
  for (const m of src.matchAll(/^\s*(?:export\s+)?function\s+([A-Za-z_][A-Za-z0-9_]*)/gm)) out.add(m[1]);
  return out;
}

/** Remove the import lines of `src` (the line stays, empty: line numbers do not move). */
const stripImports = (src) => src.replace(IMPORT_RE, '');

/** Imports of the lesson side (checks, kit) that the visitor does not already have, merged per module (G1).
 *  A name the visitor already imports or declares is skipped: importing it again is OXS-E0301. */
export function neededImports(visitor, ...lessonSrcs) {
  const have = declaredNames(visitor);
  const byMod = new Map();
  const add = (mod, name) => {
    const local = name.split(/\s+as\s+/).pop().trim();
    if (have.has(local)) return;
    have.add(local);
    if (!byMod.has(mod)) byMod.set(mod, []);
    byMod.get(mod).push(name);
  };
  add('host:log', 'Log');
  for (const s of lessonSrcs) for (const i of parseImports(s)) for (const n of i.names) add(i.mod, n);
  return [...byMod].map(([mod, names]) => `import { ${names.join(', ')} } from "${mod}";`).join('\n');
}

/** The program for one check: the visitor's code unchanged (so line numbers stay valid), then the lesson's imports that
 *  are still missing, the checks, the kit helpers they use, and a generated `main` that runs this one check and writes
 *  PASS (info) or the failure text (error). A `main` of the visitor is renamed (it still has to compile, but is never
 *  run by the grader). `kit` is the source of shared/checkkit.oxs; it is added only when the checks call `ck_...`. */
export function compose(visitor, checksSrc, name, kit = '') {
  const v = visitor.replace(MAIN_RE, 'function __visitorMain(');
  const useKit = kit && /\bck_[A-Za-z0-9]+\s*\(/.test(checksSrc);
  const imp = neededImports(v, checksSrc, useKit ? kit : '');
  const body = stripImports(checksSrc);
  const kitBody = useKit ? `\n${stripImports(kit)}\n` : '';
  return `${v}\n\n// ---- lesson checks (not part of your code) ----\n${imp}\n${kitBody}${body}\n\nexport function main(__log: Log): void {\n  const __r = ${name}();\n  if (__r !== null) {\n    __log.write(4, __r);\n  } else {\n    __log.write(2, "PASS");\n  }\n}\n`;
}

/** Number of lines the visitor's text has: a diagnostic below it is in the lesson's own code. */
export const lineCount = (t) => t.split('\n').length;

/** Split the optional `[tag:id] ` prefix off a failure text. */
export function splitTag(msg) {
  const m = TAG_RE.exec(msg || '');
  return m ? { tag: m[1], text: msg.slice(m[0].length) } : { tag: null, text: msg || '' };
}

/** Read one `run` result (the JSON the runner returns) as a check verdict.
 *  { status: 'pass' | 'fail' | 'trap' | 'nocompile', message, tag, diagnostics }
 *  `opts.shift` is the length of a generated prefix on line 1 (S0): positions on line 1 and the offsets of fixes move back by it.
 *  `opts.wrapped`: everything the checker says belongs to the learner (an unfinished `{` or `(` is reported on the generated
 *  closing line): such a diagnostic is moved onto the learner's last line, and warnings are not shown (S0). */
export function verdict(json, visitorLines, opts = {}) {
  let r;
  try { r = typeof json === 'string' ? JSON.parse(json) : json; } catch (e) { return { status: 'trap', message: 'bad runner output' }; }
  if (!r.ok) {
    const ds = (r.diagnostics || []).map((d) => unshiftDiagnostic(d, opts.shift || 0, visitorLines, !!opts.wrapped));
    const own = opts.wrapped ? ds.filter((d) => d.severity === 'error') : ds.filter((d) => d.line <= visitorLines);
    return { status: 'nocompile', diagnostics: own, inChecks: ds.length > own.length };
  }
  if (r.stop) return { status: 'trap', reason: r.stop.reason, code: r.stop.code, message: r.stop.detail };
  const lines = r.lines || [];
  const bad = lines.find((l) => l.level >= 4);
  if (bad) return { status: 'fail', ...splitTag(bad.msg), message: splitTag(bad.msg).text };
  if (lines.some((l) => l.level === 2 && l.msg === 'PASS')) return { status: 'pass' };
  return { status: 'trap', reason: 'nomain', message: 'the check did not finish' };
}

/** Move a diagnostic of a wrapped program back onto the learner's text (columns, offsets, fixes). The runner counts
 *  positions in characters (checked with "Cześć": offsets equal the character index), so no byte conversion is needed. */
export function unshiftDiagnostic(d, shift, visitorLines, clamp) {
  const out = { ...d };
  const moveLine1 = (key, lineKey) => { if (shift && out[lineKey] === 1 && typeof out[key] === 'number') out[key] = Math.max(1, out[key] - shift); };
  moveLine1('col', 'line');
  moveLine1('endCol', 'endLine');
  if (shift) {
    for (const k of ['start', 'end']) if (typeof out[k] === 'number') out[k] = Math.max(0, out[k] - shift);
    if (out.fixes) out.fixes = out.fixes.map((f) => ({ ...f, edits: (f.edits || []).map((e) => ({ ...e, start: Math.max(0, e.start - shift), end: Math.max(0, e.end - shift) })) }));
  }
  if (clamp && out.line > visitorLines) { out.line = visitorLines; out.col = 1; out.moved = true; out.fixes = []; }
  return out;
}

// ---------------------------------------------------------------------------------------------------------------------
// S0: the page writes the stage the program plays on (import, export, main, the log), the learner writes statements.

/** Wrap the learner's lines (S0). The generated head sits on the SAME first line as the learner's first line, so line
 *  numbers do not move; only columns on line 1 shift, by `shift`. `fn` is the name of the learner's print function
 *  (glossary id `show`: `pokaz` in Polish, `show` in English): a closure that writes one info line. The generated
 *  parameter is `__log`, so a learner variable called `log` cannot clash. */
export function wrapS0(learner, fn) {
  const head = `import { Log } from "host:log"; export function main(__log: Log): void { const ${fn} = (__s: string): void => { __log.write(2, __s); }; `;
  return { src: `${head}${learner}\n}\n`, shift: head.length, lines: lineCount(learner) };
}

/** Marked input lines (G14): a line that ends with `// <marker>` is an input: `let liczba = 7; // wejscie`.
 *  The grader replaces the right-hand side of the n-th marked line with the n-th value of a case and runs again. */
export function applyInputs(learner, marker, values) {
  if (!values || !values.length) return { src: learner, ok: true };
  const lines = learner.split('\n');
  const tail = new RegExp(`;[ \\t]*//[ \\t]*${marker.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}[ \\t]*$`);
  const idx = lines.map((l, i) => (tail.test(l) ? i : -1)).filter((i) => i >= 0);
  if (idx.length < values.length) return { src: learner, ok: false, found: idx.length };
  values.forEach((v, k) => {
    const l = lines[idx[k]];
    const m = /^(\s*(?:let|const)\s+[A-Za-z_][A-Za-z0-9_]*(?:\s*:\s*[A-Za-z0-9_<>|\[\] ]+?)?\s*=\s*)(.*?)(\s*;[ \t]*\/\/.*)$/.exec(l);
    if (m) lines[idx[k]] = m[1] + v + m[3];
  });
  return { src: lines.join('\n'), ok: true, found: idx.length };
}

/** Program for one output case: { src, shift, lines } or { error: 'noinput', found }. */
export function composeOutput(learner, test, { fn, marker }) {
  const a = applyInputs(learner, marker, test.inputs);
  if (!a.ok) return { error: 'noinput', found: a.found };
  return wrapS0(a.src, fn);
}

/** Verdict of one output case. `json` is the runner's result of the wrapped program. */
export function outputVerdict(json, test, learnerLines, shift) {
  const v = verdict(json, learnerLines, { shift, wrapped: true });
  if (v.status === 'nocompile' || (v.status === 'trap' && v.reason !== 'nomain')) return v;
  let r; try { r = typeof json === 'string' ? JSON.parse(json) : json; } catch (e) { return { status: 'trap', message: 'bad runner output' }; }
  const got = (r.lines || []).filter((l) => l.level === 2).map((l) => l.msg);
  const want = test.expect;
  const same = got.length === want.length && got.every((g, i) => g === want[i]);
  if (same) return { status: 'pass', got };
  let first = 0; while (first < got.length && first < want.length && got[first] === want[first]) first++;
  return { status: 'fail', tag: diagnoseTag(got, want, test) || autoTag(got, want) || (got.length === want.length ? test.tag || null : null), got, want, first, input: test.inputs || [], message: '' };
}

/** A case may name the exact wrong outputs of known misconceptions: `"diagnose": [{ "got": ["Suma: 6"], "tag": "range_end_excluded" }]`.
 *  It is looked at BEFORE the automatic tags (so an off-by-one loop that writes one line too few can get its own sentence
 *  instead of the general "a line is missing"). `tagShort` / `tagLong` name the cause when the output is a prefix of the
 *  expected lines / the expected lines are a prefix of it. */
function diagnoseTag(got, want, test) {
  for (const d of test.diagnose || []) if (d.got.length === got.length && d.got.every((x, i) => x === got[i])) return d.tag;
  const prefix = (a, b) => a.length < b.length && a.every((x, i) => x === b[i]);
  // lineTags: the misconception of each OUTPUT LINE, used when the line counts match and the first differing line is known
  const perm = got.length === want.length && [...got].sort().join('\n') === [...want].sort().join('\n');
  if (test.lineTags && got.length === want.length && !perm) { const k = got.findIndex((g, i) => g !== want[i]); if (k >= 0 && test.lineTags[k]) return test.lineTags[k]; }
  if (test.tagShort && prefix(got, want)) return test.tagShort;
  if (test.tagLong && prefix(want, got)) return test.tagLong;
  return null;
}

/** The misconception an output difference points at, when the case names none: lines missing at the end, lines added at
 *  the end, or the right lines in the wrong order (the learner thinks the order of lines does not matter). */
function autoTag(got, want) {
  const prefix = (a, b) => a.length < b.length && a.every((x, i) => x === b[i]);
  if (prefix(got, want)) return 'missing_line';
  if (prefix(want, got)) return 'extra_line';
  if (got.length === want.length && [...got].sort().join('\n') === [...want].sort().join('\n')) return 'all_at_once';
  return null;
}

/** Local names of the expected functions that the visitor's source does not define (G4): signatures look like
 *  `sumuj_do(n: i32): i32`. Returns the missing signatures, for the "I looked for ..." message. */
export function missingSignatures(visitor, signatures) {
  const have = declaredNames(visitor);
  return (signatures || []).filter((sig) => !have.has((/^\s*([A-Za-z_][A-Za-z0-9_]*)/.exec(sig) || [])[1]));
}

/** The sentence a failing verdict shows: the tag's sentence (if the page has one), the plain text of the check otherwise.
 *  `msgs` is the merged messages object of the language (shared/messages/<lang>.json). */
export function feedback(v, msgs = {}) {
  const fmt = (s, o) => String(s).replace(/\{(\w+)\}/g, (_, k) => (k in o ? o[k] : `{${k}}`));
  if (v.status === 'fail' && v.got) {
    const show = (xs) => (xs.length ? xs.map((x) => `"${x}"`).join(' / ') : (msgs.fmt?.nothing || '(nothing)'));
    const base = fmt((v.input.length ? msgs.fmt?.outDiff : msgs.fmt?.outDiffNoInput) || 'Expected {want}, got {got}.', { input: v.input.join(', ') || '-', got: show(v.got), want: show(v.want), n: v.first + 1 });
    const tagged = v.tag && msgs.tags?.[v.tag] ? ` ${msgs.tags[v.tag]}` : '';
    return base + tagged;
  }
  const tagged = v.tag && msgs.tags?.[v.tag] ? ` ${msgs.tags[v.tag]}` : '';
  return (v.message || '') + tagged;
}

/** Sentence for a diagnostic: the learner sentence first (messages.diag[code]), then the compiler's own text (G9). */
export function diagnosticSentence(d, msgs = {}) {
  return msgs.diag?.[d.code] || null;
}
