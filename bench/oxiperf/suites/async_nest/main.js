"use strict";
// OxiPerf async_nest, JavaScript twin: 1000 nested awaited async calls (each await suspends once in V8).
async function descend(d, h) {
  if (d === 0) return h;
  const r = await descend(d - 1, (Math.imul(h, 31) + d) >>> 0);
  return (r + 1) >>> 0;
}
exports.async = true;
exports.run = async function run(n) {
  let acc = 0;
  for (let i = 0; i < n; i++) {
    const r = await descend(1000, (acc + i) >>> 0);
    acc = (Math.imul(acc, 31) + r) >>> 0;
  }
  return acc;
};
