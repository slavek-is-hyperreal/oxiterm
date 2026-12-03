"use strict";
// OxiPerf lib_hex, JavaScript twin: the ORIGINAL hex-lite 1.5.0 browser build (std-preview/hex/upstream/hex-lite.mjs,
// vendored verbatim, ESM: loaded through `ready`, see drivers/node_runner.js). Same inputs and checksum as main.oxs.
const path = require("path");
let hex = null;
exports.ready = import(require("url").pathToFileURL(path.join(__dirname, "../../../../std-preview/hex/upstream/hex-lite.mjs")).href).then((m) => { hex = m; });
exports.run = function run(n) {
  let s = 2463534242;
  const next = () => { s = (s ^ (s << 13)) >>> 0; s = (s ^ (s >>> 17)) >>> 0; s = (s ^ (s << 5)) >>> 0; return s; };
  const data = new Uint8Array(8192);
  for (let i = 0; i < 8192; i++) data[i] = next() >>> 24;
  let h = 0;
  for (let c = 0; c < n; c++) {
    for (let j = 0; j < 8; j++) data[j] = (data[j] + c) & 255;
    const enc = hex.fromUint8Array(data);
    h = (Math.imul(h, 31) + enc.length) >>> 0;
    for (let k = 0; k < enc.length; k += 8) h = (Math.imul(h, 31) + enc.charCodeAt(k)) >>> 0;
    const dec = hex.toUint8Array(enc);
    h = (Math.imul(h, 31) + dec.length) >>> 0;
    for (let k = 0; k < dec.length; k += 16) h = (Math.imul(h, 31) + dec[k]) >>> 0;
  }
  return h;
};
