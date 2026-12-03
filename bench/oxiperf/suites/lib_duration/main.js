"use strict";
// OxiPerf lib_duration, JavaScript twin: the ORIGINAL iso8601-duration 2.2.0 (std-preview/duration/upstream/index.cjs, vendored
// verbatim). It works in the local time zone, so the zone is pinned to UTC before any Date is made (the port is UTC only).
// Same inputs and checksum as main.oxs.
process.env.TZ = "UTC";
if (new Date(0).getTimezoneOffset() !== 0) throw new Error("lib_duration needs TZ=UTC");
const { parse, end, toSeconds } = require("../../../../std-preview/duration/upstream/index.cjs");
exports.run = function run(n) {
  let s = 2463534242;
  const next = () => { s = (s ^ (s << 13)) >>> 0; s = (s ^ (s >>> 17)) >>> 0; s = (s ^ (s << 5)) >>> 0; return s; };
  let h = 0;
  for (let i = 0; i < n; i++) {
    const a = next();
    const b = next();
    const c = next();
    let date = "";
    if (a & 1) date += `${(a >>> 4) % 30}Y`;
    if (a & 2) date += `${(a >>> 9) % 12}M`;
    if (a & 4) date += `${(a >>> 14) % 8}W`;
    if (a & 8) date += `${(a >>> 19) % 28}D`;
    let time = "";
    if (b & 2) time += `${(b >>> 4) % 24}H`;
    if (b & 4) time += `${(b >>> 9) % 60}M`;
    if (b & 8) time += `${(b >>> 14) % 60}${b & 16 ? `.${((b >>> 18) % 1000) + 1}` : ""}S`;
    let str = `P${date}`;
    if (time.length > 0) str += `T${time}`;
    if (str.length === 1) str = "P0D";
    const start = 1600000000000 + (c % 100000000) * 7;
    const d = parse(str);
    h = (Math.imul(h, 31) + (end(d, new Date(start)).getTime() % 4294967296)) >>> 0;
    h = (Math.imul(h, 31) + (Math.trunc(toSeconds(d, new Date(start))) % 4294967296)) >>> 0;
  }
  return h;
};
