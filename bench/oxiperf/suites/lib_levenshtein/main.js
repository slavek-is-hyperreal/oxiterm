"use strict";
// OxiPerf lib_levenshtein, JavaScript twin: the ORIGINAL fastest-levenshtein (std-preview/levenshtein/upstream/mod.mjs,
// vendored verbatim, ESM: loaded through `ready`, see drivers/node_runner.js). Same inputs and checksum as main.oxs.
const path = require("path");
let lev = null;
exports.ready = import(require("url").pathToFileURL(path.join(__dirname, "../../../../std-preview/levenshtein/upstream/mod.mjs")).href).then((m) => { lev = m; });
function text(a) { return String.fromCharCode.apply(null, a); }
exports.run = function run(n) {
  let s = 2463534242;
  const next = () => { s = (s ^ (s << 13)) >>> 0; s = (s ^ (s >>> 17)) >>> 0; s = (s ^ (s << 5)) >>> 0; return s; };
  let h = 0;
  for (let i = 0; i < n; i++) {
    const la = 100 + (next() % 900);
    const a = [];
    for (let j = 0; j < la; j++) a.push(97 + (next() % 8));
    const b = [];
    const lb = la - (next() % 20);
    for (let j = 0; j < lb; j++) {
      const r = next();
      b.push(r % 8 === 0 ? 97 + ((r >>> 8) % 8) : a[j]);
    }
    h = (Math.imul(h, 31) + lev.distance(text(a), text(b))) >>> 0;
    if (i % 8 === 0) {
      const cands = [];
      for (let k = 0; k < 8; k++) {
        const lc = 30 + (next() % 20);
        const c = [];
        for (let j = 0; j < lc; j++) c.push(97 + (next() % 4));
        cands.push(text(c));
      }
      const q = text(a.slice(0, 40));
      h = (Math.imul(h, 31) + cands.indexOf(lev.closest(q, cands))) >>> 0;
    }
  }
  return h;
};
