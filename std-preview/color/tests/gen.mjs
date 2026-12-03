// Regenerates test_main.oxs and tests/expected.txt from the original (upstream/conversions.mjs).
// Run: node std-preview/color/tests/gen.mjs
import convert from "../upstream/conversions.mjs";
import { rng, str, write } from "../../tools/oxs.mjs";

const r = rng(0xc0102);
const f = (n) => (Object.is(n, -0) ? "-0" : String(n));
const fv = (v) => (v === undefined ? "undefined" : Array.isArray(v) ? v.map(f).join(",") : typeof v === "string" ? v : f(v));
const rounded = (v) => (Array.isArray(v) ? v.map(Math.round) : v);
const frac = (lo, hi) => lo + (hi - lo) * (r.int(1000001) / 1000000);
const ints = (n, lo, hi) => Array.from({ length: n }, () => [lo + r.int(hi - lo + 1)]);

function vecs(n, ranges, integer) {
  const out = [];
  for (let k = 0; k < n; k++) out.push(ranges.map(([lo, hi]) => (integer ? Math.round(frac(lo, hi)) : frac(lo, hi))));
  return out;
}

const rgbCorners = [[0, 0, 0], [255, 255, 255], [255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [0, 255, 255], [255, 0, 255], [128, 128, 128], [1, 2, 3]];
const rgbIn = [...rgbCorners, ...vecs(250, [[0, 255], [0, 255], [0, 255]], true), ...vecs(60, [[0, 255], [0, 255], [0, 255]], false)];
const hslIn = [[0, 0, 0], [0, 0, 100], [360, 100, 50], [120, 100, 50], [0, 100, 50], [180, 0, 40], ...vecs(150, [[0, 360], [0, 100], [0, 100]], true), ...vecs(60, [[0, 360], [0, 100], [0, 100]], false)];
const hsvIn = hslIn;
const hwbIn = [[0, 0, 0], [0, 100, 100], [360, 50, 50], [120, 20, 30], ...vecs(150, [[0, 360], [0, 100], [0, 100]], true), ...vecs(60, [[0, 360], [0, 100], [0, 100]], false)];
const cmykIn = [[0, 0, 0, 0], [0, 0, 0, 100], [100, 100, 100, 100], ...vecs(100, [[0, 100], [0, 100], [0, 100], [0, 100]], true), ...vecs(40, [[0, 100], [0, 100], [0, 100], [0, 100]], false)];
const xyzIn = [[0, 0, 0], [95.047, 100, 108.883], ...vecs(100, [[0, 95], [0, 100], [0, 109]], false)];
const labIn = [[0, 0, 0], [100, 0, 0], ...vecs(100, [[0, 100], [-100, 100], [-100, 100]], false)];
const lchIn = [[0, 0, 0], [50, 50, 0], ...vecs(60, [[0, 100], [0, 130], [0, 360]], false)];
const ansi16In = [30, 31, 32, 33, 34, 35, 36, 37, 90, 91, 92, 93, 94, 95, 96, 97, 40, 47, 100, 107, 0, 7];
const ansi256In = Array.from({ length: 256 }, (_, i) => i);
const hexIn = ["000000", "FFFFFF", "ff8800", "FA0", "fa0", "#123456", "#abc", "zzz123", "12", "", "xyzabcdefg", "0a1B2c", "12345", "123456789", "-fa0", "g", "ab", "abcde", "#ffffff00", "gg123gg456"];
for (let k = 0; k < 40; k++) hexIn.push(Array.from({ length: 1 + r.int(9) }, () => "0123456789abcdefABCDEFgz#"[r.int(25)]).join(""));
const rgbForHex = [[0, 0, 0], [255, 255, 255], [255.5, 0.4, 127.5], [254.6, 12.2, 3.5], ...vecs(60, [[0, 255], [0, 255], [0, 255]], false)];

// [name in the port, path in the original, inputs, kind]
// kind: "vec" (f64[] -> f64[]), "num" (f64[] -> f64), "int" (int -> f64[]), "str" (string -> f64[]), "tostr" (f64[] -> string)
const specs = [
  ["rgbToHsl", ["rgb", "hsl"], rgbIn, "vec"],
  ["rgbToHsv", ["rgb", "hsv"], rgbIn, "vec"],
  ["rgbToHwb", ["rgb", "hwb"], rgbIn, "vec"],
  ["rgbToCmyk", ["rgb", "cmyk"], rgbIn, "vec"],
  ["rgbToXyz", ["rgb", "xyz"], rgbIn, "vec"],
  ["rgbToLab", ["rgb", "lab"], rgbIn, "vec"],
  ["hslToRgb", ["hsl", "rgb"], hslIn, "vec"],
  ["hslToHsv", ["hsl", "hsv"], hslIn, "vec"],
  ["hsvToRgb", ["hsv", "rgb"], hsvIn, "vec"],
  ["hsvToHsl", ["hsv", "hsl"], hsvIn, "vec"],
  ["hwbToRgb", ["hwb", "rgb"], hwbIn, "vec"],
  ["cmykToRgb", ["cmyk", "rgb"], cmykIn, "vec"],
  ["xyzToRgb", ["xyz", "rgb"], xyzIn, "vec"],
  ["xyzToLab", ["xyz", "lab"], xyzIn, "vec"],
  ["labToXyz", ["lab", "xyz"], labIn, "vec"],
  ["labToLch", ["lab", "lch"], labIn, "vec"],
  ["lchToLab", ["lch", "lab"], lchIn, "vec"],
  ["rgbToAnsi16", ["rgb", "ansi16"], rgbIn, "num"],
  ["hsvToAnsi16", ["hsv", "ansi16"], hsvIn, "num"],
  ["rgbToAnsi256", ["rgb", "ansi256"], rgbIn, "num"],
  ["ansi16ToRgb", ["ansi16", "rgb"], ansi16In, "int"],
  ["ansi256ToRgb", ["ansi256", "rgb"], ansi256In, "int"],
  ["rgbToHex", ["rgb", "hex"], rgbForHex, "tostr"],
  ["hexToRgb", ["hex", "rgb"], hexIn, "str"],
];

// host:log keeps about 900 lines per run, so each function prints "name count checksum"
// (checksum of its case lines, FNV-style over UTF-8 bytes); `--verbose` prints every case line.
const VERBOSE = process.argv.includes("--verbose");
// `--only=a,b` (with --verbose) keeps just those functions: a debugging aid, never committed that way
const only = process.argv.find((a) => a.startsWith("--only="))?.slice(7).split(",");
if (only) specs.splice(0, specs.length, ...specs.filter((x) => only.includes(x[0])));
// These use pow/cos/sin/cbrt-class functions: std/math is deterministic but not bit-identical to V8
// (a last-place difference), so the driver compares them against the original's raw values with a
// relative tolerance of 1e-9 and requires the rounded (public API) results to be identical.
const TOL = new Set(["rgbToXyz", "rgbToLab", "xyzToRgb", "xyzToLab", "labToXyz", "lchToLab"]);
const lines = [];
const perSpec = [];
let driver = "";
let consts = "";
for (const [name, [from, to], inputs, kind] of specs) {
  const mine = [];
  const fn = convert[from][to];
  inputs.forEach((inp, i) => {
    const arg = kind === "int" ? inp : inp;
    // ansi16/ansi256 take the number itself wrapped in an array in the original
    const raw = kind === "int" ? fn([inp]) : fn(inp);
    mine.push(`${name} ${i} ${fv(raw)}${kind === "vec" || kind === "int" || kind === "str" ? ` | ${fv(rounded(raw))}` : ""}`);
  });
  perSpec.push([name, mine]);
  if (TOL.has(name)) {
    const expected = inputs.flatMap((inp) => convert[from][to](inp)).map((x) => (Number.isInteger(x) ? `${x}.0` : String(x)));
    consts += `function EX_${name}(): f64[] {\n  return [${expected.join(", ")}];\n}\n`;
  }
  if (kind === "vec" || kind === "num" || kind === "tostr") {
    consts += `function IN_${name}(): f64[] {\n  return [${inputs.flatMap((v) => v).map((x) => (Number.isInteger(x) ? `${x}.0` : String(x))).join(", ")}];\n}\n`;
  } else if (kind === "int") {
    consts += `function IN_${name}(): i32[] {\n  return [${inputs.join(", ")}];\n}\n`;
  } else {
    consts += `function IN_${name}(): string[] {\n  return [${inputs.map(str).join(", ")}];\n}\n`;
  }
  const width = kind === "vec" || kind === "num" || kind === "tostr" ? inputs[0].length : 1;
  const loop = (body) => `  {
  const acc = new Acc(log, ${VERBOSE});\n  const t${name} = IN_${name}();\n  for (let i = 0; i < ${inputs.length}; i++) {\n${body}\n  }\n  acc.finish("${name}");\n  }\n`;
  if (TOL.has(name)) {
    driver += `  {
    const tin = IN_${name}();
    const tex = EX_${name}();
    let bad = 0;
    let rbad = 0;
    for (let i = 0; i < ${inputs.length}; i++) {
      const v = ${name}(tin.slice(i * ${width}, i * ${width} + ${width}));
      const e = tex.slice(i * ${width}, i * ${width} + ${width});
      for (let k = 0; k < v.length; k++) {
        if (!close(v[k], e[k])) {
          bad++;
        }
      }
      if (fmt(roundAll(v)) !== fmt(roundAll(e))) {
        rbad++;
      }
    }
    log.write(2, \`${name} ${inputs.length} \${bad} \${rbad}\`);
  }
`;
  } else if (kind === "vec") {
    driver += loop(`    const v = ${name}(t${name}.slice(i * ${width}, i * ${width} + ${width}));\n    acc.add(\`${name} \${i} \${fmt(v)} | \${fmt(roundAll(v))}\`);`);
  } else if (kind === "num") {
    const call = name === "hsvToAnsi16" ? `${name}(t${name}.slice(i * ${width}, i * ${width} + ${width}))` : `${name === "rgbToAnsi16" ? name + "(t" + name + ".slice(i * " + width + ", i * " + width + " + " + width + "), null)" : name + "(t" + name + ".slice(i * " + width + ", i * " + width + " + " + width + "))"}`;
    driver += loop(`    acc.add(\`${name} \${i} \${fmtNum(${call})}\`);`);
  } else if (kind === "int") {
    driver += loop(`    const v = ${name}(t${name}[i]);\n    acc.add(\`${name} \${i} \${fmt(v)} | \${fmt(roundAll(v))}\`);`);
  } else if (kind === "str") {
    driver += loop(`    const v = ${name}(t${name}[i]);\n    acc.add(\`${name} \${i} \${fmt(v)} | \${fmt(roundAll(v))}\`);`);
  } else {
    driver += loop(`    acc.add(\`${name} \${i} \${${name}(t${name}.slice(i * ${width}, i * ${width} + ${width}))}\`);`);
  }
}
const sum = (text) => {
  let h = 0;
  for (const b of Buffer.from(text)) h = (Math.imul(h, 31) + b) >>> 0;
  return h;
};
for (const [name, mine] of perSpec) {
  if (TOL.has(name)) lines.push(`${name} ${mine.length} 0 0`);
  else if (VERBOSE) lines.push(...mine);
  else lines.push(`${name} ${mine.length} ${sum(mine.join("\n"))}`);
}
write(new URL("./expected.txt", import.meta.url), lines.join("\n") + "\n");

const src = `// GENERATED by tests/gen.mjs from the original library; do not edit.
import { Log } from "host:log";
import { join } from "std/array";
import { copysign, abs, max } from "std/math";
import { roundAll, ${specs.map((x) => x[0]).join(", ")} } from "./color";

${consts}
function close(a: f64, b: f64): bool {
  return abs(a - b) <= 1e-9 * max(1.0, abs(b));
}

class Acc {
  log: Log;
  verbose: bool;
  n: i32 = 0;
  h: u32 = 0u32;
  first: bool = true;

  constructor(log: Log, verbose: bool) {
    this.log = log;
    this.verbose = verbose;
  }

  add(line: string): void {
    if (this.verbose) {
      this.log.write(2, line);
    }
    if (!this.first) {
      this.h = (this.h *% 31u32) +% 10u32;
    }
    this.first = false;
    for (const b of line.bytes()) {
      this.h = (this.h *% 31u32) +% (b as u32);
    }
    this.n++;
  }

  finish(name: string): void {
    if (this.verbose) {
      return;
    }
    this.log.write(2, \`\${name} \${this.n} \${this.h}\`);
  }
}

function fmtNum(x: f64): string {
  return x === 0.0 && copysign(1.0, x) < 0.0 ? "-0" : x.toString();
}

function fmt(v: f64[]): string {
  if (v.length === 0) {
    return "undefined";
  }
  return join(v.map((x: f64): string => fmtNum(x)), ",");
}

@limits(fuel: 500000000)
export function main(log: Log): void {
${driver}}
`;
write(new URL("../test_main.oxs", import.meta.url), src);
console.log(lines.length + " cases");
