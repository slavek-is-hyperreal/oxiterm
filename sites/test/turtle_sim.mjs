// A tiny interpreter for the turtle programs of the kids drawing lessons (8.W2d): it re-computes the rows of a trace table so
// that the table in the lesson text is checked by a machine, not by eye. Supported: the four turtle commands, `let`/assignment
// with integer expressions, one or more nested `for (const i of range(a, b)) { ... }`, `function name(p: i32): void { ... }`
// and calls of it. Anything else is an error. Direction is the Scratch one (90 = right, 180 = down, 270 = left, 0 = up).
// A step says `sim: x, y, d` : for each column of its table, which value it shows (x, y, d, or a variable of the program).

const safeExpr = (e) => /^[A-Za-z0-9_+\-*()\s]+$/.test(e);

export function runTurtle(code, names) {
  const lines = code.split('\n');
  const snaps = [];     // { line (1-based), state }
  const st = { x: 40, y: 40, d: 90 };
  const scopes = [{}];
  const funcs = {};
  const val = (name) => { for (let k = scopes.length - 1; k >= 0; k--) if (name in scopes[k]) return scopes[k][name]; return undefined; };
  const setVar = (name, v) => { for (let k = scopes.length - 1; k >= 0; k--) if (name in scopes[k]) { scopes[k][name] = v; return; } scopes[scopes.length - 1][name] = v; };
  const ev = (e) => {
    if (!safeExpr(e)) throw new Error(`expression "${e}" is not supported by the simulator`);
    const env = {};
    for (const sc of scopes) Object.assign(env, sc);
    const keys = Object.keys(env);
    return Math.trunc(new Function(...keys, `return (${e});`)(...keys.map((k) => env[k])));
  };
  const snap = (line) => snaps.push({ line, state: { ...st, vars: Object.assign({}, ...scopes) } });
  const move = (n, ink) => {
    void ink;
    if (st.d === 90) st.x += n; else if (st.d === 180) st.y += n; else if (st.d === 270) st.x -= n; else st.y -= n;
  };
  const blockEnd = (from) => { let depth = 0; for (let i = from; i < lines.length; i++) { for (const ch of lines[i]) { if (ch === '{') depth++; if (ch === '}') depth--; } if (depth === 0) return i; } throw new Error('unbalanced braces'); };
  const exec = (from, to) => {
    for (let i = from; i < to; i++) {
      const raw = lines[i], t = raw.trim();
      if (!t || t.startsWith('//')) continue;
      let m;
      if ((m = /^function\s+([A-Za-z_]\w*)\s*\(([^)]*)\)\s*:\s*\w+\s*\{$/.exec(t))) {
        const end = blockEnd(i);
        funcs[m[1]] = { params: m[2].split(',').map((p) => p.trim().split(':')[0].trim()).filter(Boolean), from: i + 1, to: end };
        i = end; continue;
      }
      if ((m = /^for\s*\(\s*const\s+(\w+)\s+of\s+range\(([^,]+),([^)]+)\)\s*\)\s*\{$/.exec(t))) {
        const end = blockEnd(i), a = ev(m[2]), b = ev(m[3]);
        scopes.push({});
        for (let k = a; k < b; k++) { scopes[scopes.length - 1][m[1]] = k; snap(i + 1); exec(i + 1, end); }
        scopes.pop();
        i = end; continue;
      }
      if ((m = new RegExp(`^(${names.forward}|${names.jump})\\((.*)\\);$`).exec(t))) { move(ev(m[2]), m[1] === names.forward); snap(i + 1); continue; }
      if (t === `${names.right}();`) { st.d = (st.d + 90) % 360; snap(i + 1); continue; }
      if (t === `${names.left}();`) { st.d = (st.d + 270) % 360; snap(i + 1); continue; }
      if ((m = /^let\s+(\w+)\s*=\s*(.+);$/.exec(t))) { scopes[scopes.length - 1][m[1]] = ev(m[2]); snap(i + 1); continue; }
      if ((m = /^(\w+)\s*=\s*(.+);$/.exec(t)) && val(m[1]) !== undefined) { setVar(m[1], ev(m[2])); snap(i + 1); continue; }
      if ((m = /^(\w+)\((.*)\);$/.exec(t)) && funcs[m[1]]) {
        const f = funcs[m[1]];
        const args = m[2].trim() ? m[2].split(',').map((a) => ev(a)) : [];
        const local = {}; f.params.forEach((p, k) => { local[p] = args[k]; });
        const saved = scopes.splice(1);   // a function sees only its own parameters
        scopes.push(local);
        exec(f.from, f.to);
        scopes.pop(); scopes.push(...saved);
        snap(i + 1); continue;
      }
      throw new Error(`line ${i + 1}: "${t}" is not supported by the simulator`);
    }
  };
  exec(0, lines.length);
  return snaps;
}

/** Problems found in the rows of a `sim` trace step (empty when the table is right). */
export function simulateTrace(step, names) {
  const bad = [];
  let snaps;
  try { snaps = runTurtle(step.code, names); } catch (e) { return [`simulator: ${e.message}`]; }
  const cols = step.sim.split(',').map((c) => c.trim());
  if (cols.length !== step.vars.length) return [`sim lists ${cols.length} columns but the table has ${step.vars.length}`];
  const seen = {};
  step.rows.forEach((r, ri) => {
    const k = seen[r.line] = (seen[r.line] ?? -1) + 1;
    const hits = snaps.filter((s) => s.line === r.line);
    const s = hits[k];
    if (!s) { bad.push(`row ${ri + 1} (line ${r.line}, occurrence ${k + 1}): the program never gets there`); return; }
    r.cells.forEach((c, ci) => {
      const name = cols[ci];
      const v = name === 'x' || name === 'y' || name === 'd' ? s.state[name] : s.state.vars[name];
      const want = v === undefined ? '' : String(v);
      if (String(c.v) !== want) bad.push(`row ${ri + 1} (line ${r.line}), column ${step.vars[ci]}: the table says "${c.v}", the program has "${want}"`);
    });
  });
  return bad;
}
