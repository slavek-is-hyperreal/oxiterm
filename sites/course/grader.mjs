// Course grader: shared by the lesson page (browser, in sites/course/lesson.js) and by sites/test/course_check.mjs (node CI).
// Pure functions only: no DOM, no wasm. A lesson has a visitor program and a checks file; every check is a function
// `function check_<name>(): string | null` (null = pass, a string = what went wrong). Each check runs as its own program,
// with its own `run` call, so a trap or an endless loop in one check cannot hide the result of the others.

const MAIN_RE = /export\s+function\s+main\s*\(/;

/** Names of the checks, in file order. */
export function listChecks(checksSrc) {
  return [...checksSrc.matchAll(/^\s*(?:export\s+)?function\s+(check_[A-Za-z0-9_]+)\s*\(/gm)].map((m) => m[1]);
}

/** The program for one check: the visitor's code unchanged (so line numbers stay valid), then the lesson's checks,
 *  then a generated `main` that runs this one check and writes PASS (info) or the failure text (error).
 *  A `main` of the visitor is renamed (it still has to compile, but is never run by the grader). */
export function compose(visitor, checksSrc, name) {
  const v = visitor.replace(MAIN_RE, 'function __visitorMain(');
  const imp = /host:log/.test(v) ? '' : 'import { Log } from "host:log";\n';
  return `${v}\n\n// ---- lesson checks (not part of your code) ----\n${imp}${checksSrc}\n\nexport function main(log: Log): void {\n  const __r = ${name}();\n  if (__r !== null) {\n    log.write(4, __r);\n  } else {\n    log.write(2, "PASS");\n  }\n}\n`;
}

/** Number of lines the visitor's text has: a diagnostic below it is in the lesson's own code. */
export const lineCount = (t) => t.split('\n').length;

/** Read one `run` result (the JSON the runner returns) as a check verdict.
 *  { status: 'pass' | 'fail' | 'trap' | 'nocompile', message, diagnostics } */
export function verdict(json, visitorLines) {
  let r;
  try { r = typeof json === 'string' ? JSON.parse(json) : json; } catch (e) { return { status: 'trap', message: 'bad runner output' }; }
  if (!r.ok) {
    const ds = r.diagnostics || [];
    const own = ds.filter((d) => d.line <= visitorLines);
    return { status: 'nocompile', diagnostics: own, inChecks: ds.length > own.length };
  }
  if (r.stop) return { status: 'trap', reason: r.stop.reason, code: r.stop.code, message: r.stop.detail };
  const lines = r.lines || [];
  const bad = lines.find((l) => l.level >= 4);
  if (bad) return { status: 'fail', message: bad.msg };
  if (lines.some((l) => l.level === 2 && l.msg === 'PASS')) return { status: 'pass' };
  return { status: 'trap', reason: 'nomain', message: 'the check did not finish' };
}
