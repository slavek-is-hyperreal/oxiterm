"use strict";
// OxiPerf lib_stackblur, JavaScript twin: the ORIGINAL stackblur-canvas 3.0.1 imageDataRGBA (std-preview/stackblur/upstream/stackblur.mjs,
// vendored verbatim, ESM: loaded through `ready`, see drivers/node_runner.js). Same image and checksum as main.oxs.
const path = require("path");
let sb = null;
exports.ready = import(require("url").pathToFileURL(path.join(__dirname, "../../../../std-preview/stackblur/upstream/stackblur.mjs")).href).then((m) => { sb = m; });
exports.run = function run(n) {
  let s = 2463534242;
  const next = () => { s = (s ^ (s << 13)) >>> 0; s = (s ^ (s >>> 17)) >>> 0; s = (s ^ (s << 5)) >>> 0; return s; };
  const w = 512, hgt = 384;
  const px = new Uint8ClampedArray(w * hgt * 4);
  let i = 0;
  for (let y = 0; y < hgt; y++) {
    for (let x = 0; x < w; x++) {
      const r = next();
      px[i++] = r >>> 24;
      px[i++] = (r >>> 16) & 255;
      px[i++] = ((x * 255) / 511) | 0;
      px[i++] = 128 + ((r >>> 8) & 127);
    }
  }
  const img = { data: px };
  for (let p = 0; p < n; p++) sb.imageDataRGBA(img, 0, 0, w, hgt, 12);
  let h = 0;
  for (let k = 0; k < px.length; k += 13) h = (Math.imul(h, 31) + px[k]) >>> 0;
  return h;
};
