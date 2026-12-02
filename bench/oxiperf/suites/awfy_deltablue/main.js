"use strict";
// OxiPerf adapter around the UPSTREAM Are We Fast Yet JavaScript port (upstream/, fetched at run time, see
// upstream/PIN). run(n) = AWFY's innerBenchmarkLoop(n): chainTest(n) then projectionTest(n); upstream throws
// when one of its checks fails. The checksum is 1 when all checks passed.
const { newInstance } = require("./upstream/deltablue");
exports.run = function run(n) {
  if (!newInstance().innerBenchmarkLoop(n)) throw new Error("AWFY verification failed");
  return 1;
};
