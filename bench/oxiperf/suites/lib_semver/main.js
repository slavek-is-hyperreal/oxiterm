"use strict";
// OxiPerf lib_semver, JavaScript twin: the ORIGINAL semver 7.8.6 functions (std-preview/semver/upstream/, vendored verbatim,
// CommonJS). Same inputs and checksum as main.oxs.
const valid = require("../../../../std-preview/semver/upstream/functions/valid.js");
const compare = require("../../../../std-preview/semver/upstream/functions/compare.js");
const diff = require("../../../../std-preview/semver/upstream/functions/diff.js");
const inc = require("../../../../std-preview/semver/upstream/functions/inc.js");
const sort = require("../../../../std-preview/semver/upstream/functions/sort.js");
function hashStr(h, s) {
  h = (Math.imul(h, 31) + s.length) >>> 0;
  for (let k = 0; k < s.length; k++) h = (Math.imul(h, 31) + s.charCodeAt(k)) >>> 0;
  return h;
}
const PRE = ["alpha", "beta", "rc"];
const REL = ["patch", "minor", "prerelease"];
exports.run = function run(n) {
  let s = 2463534242;
  const next = () => { s = (s ^ (s << 13)) >>> 0; s = (s ^ (s >>> 17)) >>> 0; s = (s ^ (s << 5)) >>> 0; return s; };
  const vs = [];
  for (let i = 0; i < n; i++) {
    const a = next();
    const b = next();
    let v = `${a % 20}.${(a >>> 8) % 20}.${(a >>> 16) % 50}`;
    if (b % 3 === 0) v = `${v}-${PRE[(b >>> 4) % 3]}.${(b >>> 8) % 10}`;
    if (((b >>> 12) % 4) === 0) v = `${v}+build.${(b >>> 16) % 100}`;
    vs.push(v);
  }
  let h = 0;
  for (let i = 0; i < n; i++) {
    h = hashStr(h, valid(vs[i]) ?? "");
    h = hashStr(h, inc(vs[i], REL[i % 3], undefined, undefined, undefined) ?? "");
    if (i > 0) {
      h = (Math.imul(h, 31) + compare(vs[i - 1], vs[i])) >>> 0;
      h = hashStr(h, diff(vs[i - 1], vs[i]) ?? "");
    }
  }
  for (const v of sort(vs.slice(0, n))) h = hashStr(h, v);
  return h;
};
