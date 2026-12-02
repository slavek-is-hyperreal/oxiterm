"use strict";
// OxiPerf adapter around the UPSTREAM Are We Fast Yet JavaScript port (upstream/, verbatim).
// run(n) = AWFY's cd(n): 200 frames of n aircraft; the checksum is the number of collisions, which upstream
// verifies (verifyResult) for n = 2, 10, 100, 200, 250, 500 and 1000.
const { newInstance } = require("./upstream/cd");
exports.run = function run(n) {
  const b = newInstance();
  const collisions = b.cd(n);
  if (!b.verifyResult(collisions, n)) throw new Error("AWFY verification failed");
  return collisions >>> 0;
};
