"use strict";
// OxiPerf lib_base64, JavaScript twin: the ORIGINAL base64-js 1.5.1 (std-preview/base64/upstream/index.cjs, vendored
// verbatim). Same inputs and checksum as main.oxs.
const b64 = require("../../../../std-preview/base64/upstream/index.cjs");
exports.run = function run(n) {
  let s = 2463534242;
  const next = () => { s = (s ^ (s << 13)) >>> 0; s = (s ^ (s >>> 17)) >>> 0; s = (s ^ (s << 5)) >>> 0; return s; };
  const data = new Uint8Array(12288);
  for (let i = 0; i < 12288; i++) data[i] = next() >>> 24;
  let h = 0;
  for (let c = 0; c < n; c++) {
    for (let j = 0; j < 8; j++) data[j] = (data[j] + c) & 255;
    const enc = b64.fromByteArray(data);
    h = (Math.imul(h, 31) + enc.length) >>> 0;
    for (let k = 0; k < enc.length; k += 8) h = (Math.imul(h, 31) + enc.charCodeAt(k)) >>> 0;
    const dec = b64.toByteArray(enc);
    h = (Math.imul(h, 31) + dec.length) >>> 0;
    for (let k = 0; k < dec.length; k += 16) h = (Math.imul(h, 31) + dec[k]) >>> 0;
  }
  return h;
};
