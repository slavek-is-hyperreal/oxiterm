"use strict";
// OxiPerf adapter around the UPSTREAM Are We Fast Yet JavaScript port (upstream/, verbatim).
// run(n) = AWFY's innerBenchmarkLoop(n): LoopTesterApp.main(n, 50, 10, 10, 5), whose loop and node counts upstream
// verifies for n = 1, 15, 150, 1500 and 15000. The checksum is 1 when upstream verified the result.
const { newInstance } = require("./upstream/havlak");
exports.run = function run(n) {
  if (!newInstance().innerBenchmarkLoop(n)) throw new Error("AWFY verification failed");
  return 1;
};
