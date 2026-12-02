"use strict";
// OxiPerf adapter around the UPSTREAM Are We Fast Yet JavaScript port (upstream/, verbatim).
// run(n) = AWFY's innerBenchmarkLoop(n): n times benchmark(), each verified; the checksum counts the true results.
const { newInstance } = require("./upstream/richards");
exports.run = function run(n) {
  const b = newInstance();
  let total = 0;
  for (let i = 0; i < n; i++) {
    const r = b.benchmark();
    if (!b.verifyResult(r)) throw new Error("AWFY verification failed");
    total += r ? 1 : 0;
  }
  return total >>> 0;
};
