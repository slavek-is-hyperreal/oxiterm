"use strict";
// OxiPerf async_chain, JavaScript twin: native async/await on Node. run(n) returns a Promise of the checksum.
async function leaf(x) {
  return (Math.imul(x, 1664525) + 1013904223) >>> 0;
}
exports.async = true;
exports.run = async function run(n) {
  let h = 7;
  for (let i = 0; i < n; i++) {
    const v = await leaf(h);
    h = (Math.imul(h, 31) + v) >>> 0;
  }
  return h;
};
