// Regenerates test_main.oxs and tests/expected.txt from the original (upstream/index.cjs), run with
// TZ=UTC because the original uses the local zone. Run: node std-preview/duration/tests/gen.mjs
// (add --verbose for one line per case; see tools/oxs.mjs for why the default is a checksum per group)
process.env.TZ = "UTC";
import { createRequire } from "node:module";
import { str, rng, write, lineSum, ACC_OXS } from "../../tools/oxs.mjs";

if (new Date(0).getTimezoneOffset() !== 0) throw new Error("run with TZ=UTC");
const { parse, end, toSeconds } = createRequire(import.meta.url)("../upstream/index.cjs");
const VERBOSE = process.argv.includes("--verbose");
const r = rng(0x1501);

// ---------------------------------------------------------------- parse inputs
const parseIn = [
  "P1Y", "P1M", "P1W", "P1D", "PT1H", "PT1M", "PT1S", "P1Y2M3W4DT5H6M7S", "P3Y6M4DT12H30M5S", "PT0.5S", "PT1.5H", "PT1,5H", "PT1.5S", "PT0,001S",
  "P", "PT", "P1", "1Y", "", "P1Y2", "PT1.H", "PT.5H", "PT1.5H30M", "PT1H1.5M", "PT1.5M1S", "P1.5Y", "P1,5D", "P1DT", "P1YT1H", "p1y", "P1y",
  "P1D1Y", "P1M1Y", "PT1S1H", "P1Y1Y", "P01Y", "P007D", "PT00.50S", "xxP1Dyy", "xP", "P1D P2D", "P-1D", "P+1D", "P1W2D", "PT1H2M3S4", "P1YT", "P1MT1M",
  "P99999999999999Y", "PT123456789.123456789S", "P1Y\n", " P1Y", "P١D", "PT1 S", "P1D\u{1F600}", "\u{1F600}P1D",
];
const units = ["Y", "M", "W", "D"];
const tunits = ["H", "M", "S"];
for (let k = 0; k < 120; k++) {
  let s = "P";
  for (const u of units) if (r.int(2)) s += `${r.int(1000)}${u}`;
  if (r.int(2)) {
    s += "T";
    for (const u of tunits) if (r.int(2)) s += `${r.int(500)}${r.int(4) === 0 ? (r.int(2) ? "." : ",") + r.int(1000) : ""}${u}`;
  }
  parseIn.push(s);
}

// ---------------------------------------------------------------- end / toSeconds inputs
const D = (years = 0, months = 0, weeks = 0, days = 0, hours = 0, minutes = 0, seconds = 0) => ({ years, months, weeks, days, hours, minutes, seconds });
const durations = [
  D(), D(1), D(0, 1), D(0, 0, 1), D(0, 0, 0, 1), D(0, 0, 0, 0, 1), D(0, 0, 0, 0, 0, 1), D(0, 0, 0, 0, 0, 0, 1), D(1, 2, 3, 4, 5, 6, 7),
  D(0, 12), D(0, 13), D(0, 25), D(0, -1), D(-1), D(0, 0, -1), D(0, 0, 0, -1), D(0, 0, 0, 0, -1), D(0, 0, 0, 0, 0, 0, -1),
  D(0, 0, 0, 0, 1.5), D(0, 0, 0, 0, 0, 0.5), D(0, 0, 0, 0, 0, 0, 0.0005), D(0, 0, 0, 0, 0, 0, 1.2345), D(0, 0, 0, 0, 0, 0, -1.2345), D(1.5), D(0, 1.5), D(0, 0, 0, 1.5), D(0, 0, 1.5),
  D(10, -120), D(1, -12), D(0, 1, 0, -31), D(0, 0, 0, 366), D(4), D(100), D(400), D(0, 0, 0, 0, 24), D(0, 0, 0, 0, 0, 1440), D(0, 0, 0, 0, 0, 0, 86400), D(0, 0, 0, 0, 0, 0, 86400.999),
  D(0, 0, 0, 0, 1e6), D(1e6), D(1e9), D(1e15), D(0, 1e8), D(0, 0, 1e9), D(0, 0, 0, 1e10), D(0, 0, 0, 0, 1e12), D(0, 0, 0, 0, 0, 0, 1e15), D(0, 0, 0, 0, 0, 0, 1e18), D(-1e6),
  D(300000), D(-300000), D(270000), D(0, 0, 0, 1.1e8),
];
for (const s of parseIn) {
  try {
    durations.push(parse(s));
  } catch {
    /* invalid: no duration */
  }
}
const t = (iso) => Date.parse(iso);
const starts = [
  t("1970-01-01T00:00:00.000Z"), t("2021-01-31T00:00:00.000Z"), t("2020-02-29T12:34:56.789Z"), t("2019-12-31T23:59:59.999Z"), t("2021-03-31T10:00:00Z"),
  t("2000-02-29T00:00:00Z"), t("1900-02-28T23:00:00Z"), t("1600-01-31T00:00:00Z"), t("0001-01-01T00:00:00Z"), t("0000-03-01T00:00:00Z"), t("9999-12-31T23:59:59.999Z"),
  t("2024-01-31T00:00:00Z"), t("2023-08-31T22:15:00.5Z"), -1, -86400001, 1,
];
for (let k = 0; k < 14; k++) starts.push(Math.floor((r.next() / 4294967296) * 6.4e12) - 2.5e12 + r.int(1000));

const endCases = [];
for (const d of durations) for (let k = 0; k < 6; k++) endCases.push([d, starts[r.int(starts.length)]]);
for (const s of starts) endCases.push([durations[7], s], [durations[8], s], [durations[9], s]);

// ---------------------------------------------------------------- expected
const fnum = (x) => (Object.is(x, -0) ? "-0" : String(x));
const dur = (d) => [d.years, d.months, d.weeks, d.days, d.hours, d.minutes, d.seconds].map(fnum).join(",");
const iso = (d) => (Number.isNaN(d.getTime()) ? "invalid" : d.toISOString());
const groups = {
  parse: parseIn.map((s, i) => {
    try {
      return `P ${i} ${dur(parse(s))}`;
    } catch (e) {
      return `P ${i} ERR ${e.message}`;
    }
  }),
  end: endCases.map(([d, s], i) => `E ${i} ${iso(end(d, new Date(s)))}`),
  seconds: endCases.map(([d, s], i) => `T ${i} ${(x => (Number.isNaN(x) ? "invalid" : fnum(x)))(toSeconds(d, new Date(s)))}`),
  iso: starts.map((s, i) => `O ${i} ${iso(new Date(s))}`),
};
const out = [];
for (const [name, lines] of Object.entries(groups)) {
  if (VERBOSE) out.push(...lines);
  else out.push(`${name} ${lines.length} ${lineSum(lines)}`);
}
write(new URL("./expected.txt", import.meta.url), out.join("\n") + "\n");

// ---------------------------------------------------------------- driver
const f64 = (x) => (/^-?\d+$/.test(String(x)) ? `${x}.0` : String(x));
const fn = (name, type, body) => `function ${name}(): ${type} {\n  return ${body};\n}\n`;
const src = `// GENERATED by tests/gen.mjs from the original library; do not edit.
import { Log } from "host:log";
import { copysign } from "std/math";
import { Duration, parse, end, toSeconds, toISOString } from "./duration";

${fn("PARSE_IN", "string[]", "[" + parseIn.map(str).join(", ") + "]")}
${fn("DURS", "f64[]", "[" + endCases.flatMap(([d]) => [d.years, d.months, d.weeks, d.days, d.hours, d.minutes, d.seconds]).map(f64).join(", ") + "]")}
${fn("STARTS", "i64[]", "[" + endCases.map(([, s]) => s).join(", ") + "]")}
${fn("ISO_IN", "i64[]", "[" + starts.join(", ") + "]")}

${ACC_OXS}
function fnum(x: f64): string {
  return x === 0.0 && copysign(1.0, x) < 0.0 ? "-0" : x.toString();
}

@limits(fuel: 500000000)
export function main(log: Log): void {
  {
    const acc = new Acc(log, ${VERBOSE});
    const ins = PARSE_IN();
    for (let i = 0; i < ins.length; i++) {
      const r = parse(ins[i]);
      switch (r.kind) {
        case "ok":
          acc.add(\`P \${i} \${fnum(r.value.years)},\${fnum(r.value.months)},\${fnum(r.value.weeks)},\${fnum(r.value.days)},\${fnum(r.value.hours)},\${fnum(r.value.minutes)},\${fnum(r.value.seconds)}\`);
        case "err":
          acc.add(\`P \${i} ERR \${r.error}\`);
      }
    }
    acc.finish("parse");
  }
  const durs = DURS();
  const starts = STARTS();
  {
    const acc = new Acc(log, ${VERBOSE});
    for (let i = 0; i < starts.length; i++) {
      const d: Duration = { years: durs[7 * i], months: durs[7 * i + 1], weeks: durs[7 * i + 2], days: durs[7 * i + 3], hours: durs[7 * i + 4], minutes: durs[7 * i + 5], seconds: durs[7 * i + 6] };
      const e = end(d, starts[i]);
      switch (e.kind) {
        case "ok":
          acc.add(\`E \${i} \${toISOString(e.value)}\`);
        case "err":
          acc.add(\`E \${i} invalid\`);
      }
    }
    acc.finish("end");
  }
  {
    const acc = new Acc(log, ${VERBOSE});
    for (let i = 0; i < starts.length; i++) {
      const d: Duration = { years: durs[7 * i], months: durs[7 * i + 1], weeks: durs[7 * i + 2], days: durs[7 * i + 3], hours: durs[7 * i + 4], minutes: durs[7 * i + 5], seconds: durs[7 * i + 6] };
      const s = toSeconds(d, starts[i]);
      switch (s.kind) {
        case "ok":
          acc.add(\`T \${i} \${fnum(s.value)}\`);
        case "err":
          acc.add(\`T \${i} invalid\`);
      }
    }
    acc.finish("seconds");
  }
  {
    const acc = new Acc(log, ${VERBOSE});
    const ins = ISO_IN();
    for (let i = 0; i < ins.length; i++) {
      acc.add(\`O \${i} \${toISOString(ins[i])}\`);
    }
    acc.finish("iso");
  }
}
`;
write(new URL("../test_main.oxs", import.meta.url), src);
console.log(Object.entries(groups).map(([k, v]) => `${k}:${v.length}`).join(" "));
