"use strict";
// OxiPerf async_spawn, JavaScript twin: the same 511-task tree as promises; the yield is "start a trivial async task, await it".
const pause = async () => { await (async () => {})(); };
async function node(a, depth, id) {
  a.count++;
  if (depth === 0) {
    await pause();
    return Math.imul(id, 2654435761) >>> 0;
  }
  const t1 = node(a, depth - 1, (id * 2) >>> 0);
  const t2 = node(a, depth - 1, (id * 2 + 1) >>> 0);
  const l = await t1;
  const r = await t2;
  return (l + r + id) >>> 0;
}
exports.async = true;
exports.run = async function run(n) {
  const a = { count: 0 };
  let h = 0;
  for (let i = 0; i < n; i++) {
    const r = await node(a, 8, (1 + i) >>> 0);
    h = (Math.imul(h, 31) + r) >>> 0;
  }
  return (h + a.count) >>> 0;
};
