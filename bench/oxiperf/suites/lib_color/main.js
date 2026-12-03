"use strict";
// OxiPerf lib_color, JavaScript twin: the ORIGINAL color-convert 3.1.3 conversions (std-preview/color/upstream/conversions.mjs,
// vendored verbatim, ESM: loaded through `ready`, see drivers/node_runner.js). Same inputs and checksum as main.oxs.
const path = require("path");
let convert = null;
exports.ready = import(require("url").pathToFileURL(path.join(__dirname, "../../../../std-preview/color/upstream/conversions.mjs")).href).then((m) => { convert = m.default; });
function fold(h, v) {
  for (const c of v) h = (Math.imul(h, 31) + (Math.round(c) | 0)) >>> 0;
  return h;
}
exports.run = function run(n) {
  let s = 2463534242;
  const next = () => { s = (s ^ (s << 13)) >>> 0; s = (s ^ (s >>> 17)) >>> 0; s = (s ^ (s << 5)) >>> 0; return s; };
  let h = 0;
  for (let i = 0; i < n; i++) {
    const w = next();
    const rgb = [w >>> 24, (w >>> 16) & 255, (w >>> 8) & 255];
    const hsl = convert.rgb.hsl(rgb);
    h = fold(h, hsl);
    h = fold(h, convert.rgb.hsv(rgb));
    h = fold(h, convert.rgb.hwb(rgb));
    h = fold(h, convert.rgb.cmyk(rgb));
    const lab = convert.rgb.lab(rgb);
    h = fold(h, lab);
    h = fold(h, convert.lab.lch(lab));
    h = fold(h, convert.hsl.rgb(hsl));
    const hex = convert.rgb.hex(rgb);
    for (let k = 0; k < hex.length; k++) h = (Math.imul(h, 31) + hex.charCodeAt(k)) >>> 0;
    h = fold(h, convert.hex.rgb(hex));
    h = fold(h, [convert.rgb.ansi256(rgb)]);
  }
  return h;
};
