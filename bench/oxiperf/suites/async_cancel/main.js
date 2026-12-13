"use strict";
// OxiPerf async_cancel, JavaScript twin: promises cannot be cancelled from outside, so the cancellation is cooperative:
// a round's token is set, every yielding worker sees it, leaves its loop and `finally` is the `defer`.
const pause = async () => { await (async () => {})(); };
async function worker(a, tok, id) {
  try {
    a.started++;
    while (!tok.cancelled) await pause();
  } finally {
    a.cleaned++;
    a.idsum = (a.idsum + id) >>> 0;
  }
}
async function node(a, tok, depth, id) {
  if (depth === 0) {
    await worker(a, tok, id);
    return;
  }
  try {
    const t1 = node(a, tok, depth - 1, (id * 2) >>> 0);
    const t2 = node(a, tok, depth - 1, (id * 2 + 1) >>> 0);
    await t1;
    await t2;
  } finally {
    a.cleaned++;
    a.idsum = (a.idsum + id) >>> 0;
  }
}
exports.async = true;
exports.run = async function run(n) {
  const a = { started: 0, cleaned: 0, idsum: 0 };
  for (let i = 0; i < n; i++) {
    const target = (i + 1) * 128;
    const tok = { cancelled: false };
    const t = node(a, tok, 7, (1 + i) >>> 0);
    while (a.started < target) await pause();
    tok.cancelled = true;
    await t;
  }
  return (Math.imul((Math.imul(a.cleaned, 31) + a.started) >>> 0, 31) + a.idsum) >>> 0;
};
