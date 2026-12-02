"use strict";
// OxiPerf adapter around the UPSTREAM Are We Fast Yet JavaScript port (upstream/, verbatim).
// run(n) = AWFY's innerBenchmarkLoop(n): n times benchmark() (parse the RAP document), each verified; the checksum is
// the sum of the number of operations in the parsed documents (156 each).
const { newInstance } = require("./upstream/json");
exports.run = function run(n) {
  const b = newInstance();
  let total = 0;
  for (let i = 0; i < n; i++) {
    const r = b.benchmark();
    if (!b.verifyResult(r)) throw new Error("AWFY verification failed");
    total += r.asObject().get("operations").asArray().size();
  }
  return total >>> 0;
};
