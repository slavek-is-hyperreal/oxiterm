// Regenerates test_main.oxs and tests/expected.txt from the original (upstream/esm/).
// Run: node std-preview/dayjs/tests/gen.mjs
import { register } from "node:module";
import { strArray, rng, write, lineSum, ACC_OXS } from "../../tools/oxs.mjs";

// upstream/esm/ uses extensionless ESM relative imports (`./constant`, `../../constant`).
// Register a tiny resolve hook so node loads upstream/esm/ unmodified.
const loaderCode = `
export async function resolve(specifier, context, nextResolve) {
  if (specifier.startsWith(".") && !specifier.endsWith(".js") && !specifier.endsWith(".mjs")) {
    return nextResolve(specifier + ".js", context);
  }
  return nextResolve(specifier, context);
}
`;
register("data:text/javascript;base64," + Buffer.from(loaderCode).toString("base64"), import.meta.url);

const { default: dayjs } = await import("../upstream/esm/index.js");
const { default: utcPlugin } = await import("../upstream/esm/plugin/utc/index.js");
dayjs.extend(utcPlugin);

const verbose = process.argv.includes("--verbose");
const onlyArg = process.argv.find((a) => a.startsWith("--only="));
const onlyGroup = onlyArg ? onlyArg.slice(7) : null;
const r = rng(0xd475);

const parseInputs = [
  "",
  "not-a-date",
  "2020-01-01",
  "2020-02-29",
  "2020-02-29T23:59:59.999Z",
  "2020-01-15T08:09:10.5Z",
  "2020-01-15T08:09:10.5",
  "2020-01-15T08:09:10.05",
  "2020-01-15T08:09:10.123456Z",
  "2020-01-15T08:09:10+02:00",
  "2020-01-15T08:09:10-05:30",
  "2020-01-15T08:09:10.250+00:00",
  "20200102",
  "2020/03/04 05:06:07",
  "2020-12-31t23:59:59",
  "1970-01-01T00:00:00.000Z",
  "1969-12-31T23:59:59.999Z",
  "1900-02-28T12:00:00Z",
  "2000-02-29T12:00:00Z",
  "2100-02-28T12:00:00Z",
  "2024-02-29T00:00:00",
  "2020-13-01",
  "2020-02-30",
  "2020-00-10",
  "2020-05-00",
  "0050-01-01",
  "0050-01-01T00:00:00Z",
  "9999-12-31T23:59:59.999Z",
  "0000-01-01T00:00:00.000Z",
  "+010000-01-01T00:00:00.000Z",
  "-000001-01-01T00:00:00.000Z",
  "2020-01-01T24:00:00.000Z",
  "2020-01-01T25:00:00.000Z",
  "2020-01-01T00:60:00.000Z",
  "2020-01-01T00:00:00Z",
  "2020-01-01T00:00:00z",
];

// Generate deterministic ISO strings
for (let i = 0; i < 100; i++) {
  const y = 1950 + r.int(120);
  const m = 1 + r.int(12);
  const d = 1 + r.int(28);
  const hh = r.int(24);
  const mm = r.int(60);
  const ss = r.int(60);
  const ms = r.int(1000);
  const pad2 = (x) => String(x).padStart(2, "0");
  const pad3 = (x) => String(x).padStart(3, "0");
  const kind = i % 5;
  if (kind === 0) parseInputs.push(`${y}-${pad2(m)}-${pad2(d)}T${pad2(hh)}:${pad2(mm)}:${pad2(ss)}.${pad3(ms)}Z`);
  else if (kind === 1) parseInputs.push(`${y}-${pad2(m)}-${pad2(d)} ${pad2(hh)}:${pad2(mm)}:${pad2(ss)}`);
  else if (kind === 2) parseInputs.push(`${y}-${pad2(m)}-${pad2(d)}`);
  else if (kind === 3) parseInputs.push(`${y}-${pad2(m)}-${pad2(d)}T${pad2(hh)}:${pad2(mm)}:${pad2(ss)}+03:30`);
  else parseInputs.push(`${y}-${pad2(m)}-${pad2(d)}T${pad2(hh)}:${pad2(mm)}:${pad2(ss)}-04:00`);
}

const formats = [
  "",
  "YYYY-MM-DD",
  "YYYY/MM/DD HH:mm:ss.SSS",
  "YY-M-D H:m:s d",
  "hh:mm:ss A a",
  "[UTC:] YYYY-MM-DD [at] HH:mm",
  "YYYY-MM-DDTHH:mm:ss.SSSZ",
  "YYYY-MM-DDTHH:mm:ssZZ",
];

const groups = {
  parse: [],
  format: [],
  add: [],
  startEnd: [],
  diffCmp: [],
};
const fmtStr = (d) =>
  `${d.isValid()}|${d.isValid() ? d.valueOf() : "NaN"}|${d.isValid() ? d.day() : -1}|${d.format()}|${d.format("YYYY-MM-DD HH:mm:ss.SSS")}`;

parseInputs.forEach((s, i) => {
  const d = dayjs.utc(s);
  groups.parse.push(`p ${i} ${fmtStr(d)}`);
});

// Format matrix
const fmtDates = [
  "2020-02-29T00:05:09.007Z",
  "1999-12-31T23:59:59.999Z",
  "2023-07-04T12:00:00.000Z",
  "2023-07-04T15:30:45.120Z",
  "invalid",
];
fmtDates.forEach((ds, i) => {
  const d = dayjs.utc(ds);
  formats.forEach((f, j) => {
    groups.format.push(`f ${i}:${j} ${d.format(f)}`);
  });
});

// add / subtract
const baseDates = [
  "2020-01-31T12:30:45.500Z",
  "2020-02-29T23:59:59.999Z",
  "2021-03-01T00:00:00.000Z",
  "1970-01-01T00:00:00.000Z",
  "2024-12-31T18:45:00.123Z",
];
const addUnits = ["day", "days", "d", "month", "months", "M", "year", "years", "y", "hour", "hours", "h", "minute", "minutes", "m", "second", "week"];
const addAmounts = [-40, -13, -1, 0, 1, 2, 12, 31, 400];
let addIdx = 0;
for (const ds of baseDates) {
  const d = dayjs.utc(ds);
  for (const u of addUnits) {
    for (const n of addAmounts) {
      const a = d.add(n, u);
      const s = d.subtract(n, u);
      groups.add.push(`a ${addIdx} ${a.format("YYYY-MM-DDTHH:mm:ss.SSS[Z]")} | ${s.format("YYYY-MM-DDTHH:mm:ss.SSS[Z]")}`);
      addIdx++;
    }
  }
}

// startOf / endOf
const soUnits = ["day", "month", "year", "hour", "minute", "second", "week", "invalid"];
let soIdx = 0;
for (const ds of baseDates) {
  const d = dayjs.utc(ds);
  for (const u of soUnits) {
    groups.startEnd.push(`se ${soIdx} ${d.startOf(u).format("YYYY-MM-DDTHH:mm:ss.SSS[Z]")} | ${d.endOf(u).format("YYYY-MM-DDTHH:mm:ss.SSS[Z]")}`);
    soIdx++;
  }
}

// diff & isBefore / isAfter / isSame
const pairDates = [
  "2020-01-31T10:00:00.000Z",
  "2020-02-29T10:00:00.000Z",
  "2020-03-01T09:59:59.999Z",
  "2021-01-31T10:00:00.000Z",
  "2021-02-28T10:00:00.000Z",
  "2019-12-31T23:59:59.999Z",
  "2020-01-01T00:00:00.000Z",
  "1969-07-20T20:17:40.000Z",
];
const diffUnits = ["millisecond", "second", "minute", "hour", "day", "week", "month", "quarter", "year"];
const cmpUnits = ["", "day", "month", "year"];
const fmtDiff = (v) => {
  if (Number.isNaN(v)) return "NaN";
  if (Math.abs(v) < 1e9) {
    const s = Math.trunc(v * 1e6);
    return Object.is(s, -0) ? "0" : String(s);
  }
  const s = Math.trunc(v);
  return Object.is(s, -0) ? "0" : String(s);
};
let pairIdx = 0;
for (const aStr of pairDates) {
  const a = dayjs.utc(aStr);
  for (const bStr of pairDates) {
    const b = dayjs.utc(bStr);
    for (const u of diffUnits) {
      groups.diffCmp.push(`df ${pairIdx} ${fmtDiff(a.diff(b, u, false))} ${fmtDiff(a.diff(b, u, true))}`);
      pairIdx++;
    }
    for (const cu of cmpUnits) {
      groups.diffCmp.push(`cmp ${pairIdx} ${a.isBefore(b, cu)} ${a.isAfter(b, cu)} ${a.isSame(b, cu)}`);
      pairIdx++;
    }
  }
}

const outLines = verbose
  ? (onlyGroup ? groups[onlyGroup] : [...groups.parse, ...groups.format, ...groups.add, ...groups.startEnd, ...groups.diffCmp])
  : Object.entries(groups).map(([name, ls]) => `${name} ${ls.length} ${lineSum(ls)}`);
write(new URL("./expected.txt", import.meta.url), outLines.join("\n") + "\n");

const src = `// GENERATED by tests/gen.mjs from the original library; do not edit.
import { Log } from "host:log";
import { isNaN, trunc, abs } from "std/math";
import { Dayjs, utc } from "./dayjs";

const PARSE_INPUTS: string[] = ${strArray(parseInputs)};
const FMT_DATES: string[] = ${strArray(fmtDates)};
const FORMATS: string[] = ${strArray(formats)};
const BASE_DATES: string[] = ${strArray(baseDates)};
const ADD_UNITS: string[] = ${strArray(addUnits)};
const ADD_AMOUNTS: i32[] = [${addAmounts.join(", ")}];
const SO_UNITS: string[] = ${strArray(soUnits)};
const PAIR_DATES: string[] = ${strArray(pairDates)};
const DIFF_UNITS: string[] = ${strArray(diffUnits)};
const CMP_UNITS: string[] = ${strArray(cmpUnits)};

function fmtD(d: Dayjs): string {
  const v = d.isValid() ? (d.ms as f64).toString() : "NaN";
  const w = d.isValid() ? d.day() : -1;
  return \`\${d.isValid()}|\${v}|\${w}|\${d.format()}|\${d.format("YYYY-MM-DD HH:mm:ss.SSS")}\`;
}

function fmtDiff(v: f64): string {
  if (isNaN(v)) {
    return "NaN";
  }
  if (abs(v) < 1000000000.0) {
    const s = trunc(v * 1000000.0) as i64;
    return s.toString();
  }
  const s = trunc(v) as i64;
  return s.toString();
}

${ACC_OXS}
@limits(fuel: 2000000000)
export function main(log: Log): void {
  const showAll = ${!onlyGroup};
  if (showAll || ${onlyGroup === "parse"}) {
    const pAcc = new Acc(log, ${verbose});
    for (let i = 0; i < PARSE_INPUTS.length; i++) {
      pAcc.add(\`p \${i} \${fmtD(utc(PARSE_INPUTS[i]))}\`);
    }
    pAcc.finish("parse");
  }

  if (showAll || ${onlyGroup === "format"}) {
    const fAcc = new Acc(log, ${verbose});
    for (let i = 0; i < FMT_DATES.length; i++) {
      const d = utc(FMT_DATES[i]);
      for (let j = 0; j < FORMATS.length; j++) {
        fAcc.add(\`f \${i}:\${j} \${d.format(FORMATS[j])}\`);
      }
    }
    fAcc.finish("format");
  }

  if (showAll || ${onlyGroup === "add"}) {
    const aAcc = new Acc(log, ${verbose});
    let addIdx = 0;
    for (const ds of BASE_DATES) {
      const d = utc(ds);
      for (const u of ADD_UNITS) {
        for (const n of ADD_AMOUNTS) {
          const a = d.add(n, u);
          const s = d.subtract(n, u);
          aAcc.add(\`a \${addIdx} \${a.format("YYYY-MM-DDTHH:mm:ss.SSS[Z]")} | \${s.format("YYYY-MM-DDTHH:mm:ss.SSS[Z]")}\`);
          addIdx++;
        }
      }
    }
    aAcc.finish("add");
  }

  if (showAll || ${onlyGroup === "startEnd"}) {
    const seAcc = new Acc(log, ${verbose});
    let soIdx = 0;
    for (const ds of BASE_DATES) {
      const d = utc(ds);
      for (const u of SO_UNITS) {
        seAcc.add(\`se \${soIdx} \${d.startOf(u).format("YYYY-MM-DDTHH:mm:ss.SSS[Z]")} | \${d.endOf(u).format("YYYY-MM-DDTHH:mm:ss.SSS[Z]")}\`);
        soIdx++;
      }
    }
    seAcc.finish("startEnd");
  }

  if (showAll || ${onlyGroup === "diffCmp"}) {
    const dAcc = new Acc(log, ${verbose});
    let pairIdx = 0;
    for (const aStr of PAIR_DATES) {
      const a = utc(aStr);
      for (const bStr of PAIR_DATES) {
        const b = utc(bStr);
        for (const u of DIFF_UNITS) {
          dAcc.add(\`df \${pairIdx} \${fmtDiff(a.diff(b, u, false))} \${fmtDiff(a.diff(b, u, true))}\`);
          pairIdx++;
        }
        for (const cu of CMP_UNITS) {
          dAcc.add(\`cmp \${pairIdx} \${a.isBefore(b, cu)} \${a.isAfter(b, cu)} \${a.isSame(b, cu)}\`);
          pairIdx++;
        }
      }
    }
    dAcc.finish("diffCmp");
  }
}
`;
write(new URL("../test_main.oxs", import.meta.url), src);
console.log(`${Object.values(groups).reduce((a, b) => a + b.length, 0)} cases`);
