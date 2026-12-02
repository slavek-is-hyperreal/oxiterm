"use strict";
// OxiPerf adapter around the UPSTREAM Are We Fast Yet JavaScript port (upstream/, verbatim).
// run(n) = AWFY's innerBenchmarkLoop(n): n advances of the solar system, the energy is verified upstream-side
// (only for n = 1 and n = 250000). The checksum is 1 when upstream verified the result.
const { newInstance } = require("./upstream/nbody");
exports.run = function run(n) {
  if (!newInstance().innerBenchmarkLoop(n)) throw new Error("AWFY verification failed");
  return 1;
};
