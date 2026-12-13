"use strict";
// OxiPerf async_pingpong, JavaScript twin: two async functions, a one-slot mailbox, strict alternation.
const pause = async () => { await (async () => {})(); };
async function ping(m, n) {
  let h = 1;
  for (let i = 0; i < n; i++) {
    m.value = (Math.imul(h, 31) + i) >>> 0;
    m.turn = 1;
    while (m.turn !== 0) await pause();
    h = (Math.imul(h, 31) + m.value) >>> 0;
  }
  m.closed = true;
  m.turn = 1;
  return h;
}
async function pong(m) {
  let served = 0;
  for (;;) {
    while (m.turn !== 1) await pause();
    if (m.closed) return served;
    m.value = (Math.imul(m.value, 2654435761) + 12345) >>> 0;
    served++;
    m.turn = 0;
  }
}
exports.async = true;
exports.run = async function run(n) {
  const m = { turn: 0, value: 0, closed: false };
  const a = ping(m, n);
  const b = pong(m);
  const h = await a;
  const served = await b;
  return (h + served) >>> 0;
};
