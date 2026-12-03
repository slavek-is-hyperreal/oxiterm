// Regenerates test_main.oxs and tests/expected.txt from the original (upstream/).
// Run: node std-preview/semver/tests/gen.mjs   (add --verbose for one line per case)
// host:log keeps about 900 lines per run, so each group prints "name count checksum" (checksum of
// its case lines over UTF-8 bytes); --verbose prints every case line instead.
import { createRequire } from "node:module";
import { str, rng, write } from "../../tools/oxs.mjs";

const require = createRequire(import.meta.url);
const SemVer = require("../upstream/classes/semver.js");
const semver = {
  valid: require("../upstream/functions/valid.js"),
  compare: require("../upstream/functions/compare.js"),
  compareBuild: require("../upstream/functions/compare-build.js"),
  inc: require("../upstream/functions/inc.js"),
  diff: require("../upstream/functions/diff.js"),
  sort: require("../upstream/functions/sort.js"),
  rsort: require("../upstream/functions/rsort.js"),
  gt: require("../upstream/functions/gt.js"),
  lt: require("../upstream/functions/lt.js"),
  gte: require("../upstream/functions/gte.js"),
  lte: require("../upstream/functions/lte.js"),
  eq: require("../upstream/functions/eq.js"),
  neq: require("../upstream/functions/neq.js"),
  major: require("../upstream/functions/major.js"),
  minor: require("../upstream/functions/minor.js"),
  patch: require("../upstream/functions/patch.js"),
};
const { compareIdentifiers } = require("../upstream/internal/identifiers.js");
const VERBOSE = process.argv.includes("--verbose");
const r = rng(0x5e17e4);

// ---------------------------------------------------------------- inputs
const pres = ["alpha", "beta", "rc", "0", "1", "2", "10", "x-y", "-", "--", "a-1", "1e3", "0x1f", "9007199254740991", "9007199254740992", "9007199254740993", "Infinity", "-5", "00", "01", "1a", "a.b", "alpha.1", "beta.2", "beta.11", "rc.1.2", "x.7.z.92", "0.3.7", "a..b", "", "a$", "é"];
const builds = ["build", "001", "20130313144700", "exp.sha.5114f85", "a-b", "", "a..b", "a+b", "é", "0"];
const nums = ["0", "1", "2", "9", "10", "99", "123", "1000000", "9007199254740991", "9007199254740992", "99999999999999999999", "01", "00", "1a", "", "-1"];
const versions = [
  "0.0.0", "1.2.3", "v1.2.3", "1.2.3-alpha", "1.2.3-alpha.1", "1.2.3+build", "1.2.3-rc.1+build.5", "  1.2.3  ", "\t1.2.3\n", "\u00a01.2.3\u00a0",
  "=1.2.3", "vv1.2.3", "V1.2.3", "1.2", "1", "1.2.3.4", "1.2.3-", "1.2.3+", "1.2.3-+x", "1.0.0-0", "1.0.0-1", "1.0.0-01", "1.0.0-a.01", "1.0.0--",
  "1.2.3-beta.1e3", "1.2.3-beta.0x1f", "1.2.3-beta.Infinity", "1.2.3-beta.-5", "1.2.3-beta.-1e3", "1.2.3-beta.9007199254740991", "1.2.3-beta.9007199254740992",
  "9007199254740991.0.0", "0.9007199254740991.0", "0.0.9007199254740991", "9007199254740992.0.0", "0.9007199254740992.0", "0.0.9007199254740992", "99999999999999999999.0.0",
  "1.2.3-9007199254740991", "1.2.3-9007199254740990", "1.2.3-9007199254740993", "1.2.03", "1.02.3", "01.2.3", "1.2.3 ", "1.2.3\u2003", "1.2.3\u200b", "",
  "1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta", "1.0.0-beta.2", "1.0.0-beta.11", "1.0.0-rc.1", "1.0.0", "1.0.0+20130313144700", "2.0.0", "2.1.0", "2.1.1",
  "a".repeat(250) && "1.0.0-" + "a".repeat(250), "1.0.0-" + "a".repeat(251), "1.0.0-" + "\u{1F600}".repeat(125), "1.0.0-" + "\u{1F600}".repeat(126),
];
for (let k = 0; k < 160; k++) {
  const parts = [r.pick(nums), r.pick(nums), r.pick(nums)];
  let v = parts.join(".");
  if (r.int(3) === 0) v = "v" + v;
  if (r.int(2) === 0) v += "-" + Array.from({ length: 1 + r.int(3) }, () => r.pick(pres)).join(".");
  if (r.int(4) === 0) v += "+" + Array.from({ length: 1 + r.int(2) }, () => r.pick(builds)).join(".");
  if (r.int(8) === 0) v = " " + v + "\n";
  versions.push(v);
}
const good = versions.filter((v) => semver.valid(v) !== null);
const pick = () => good[r.int(good.length)];
const pairs = [];
for (let k = 0; k < 400; k++) pairs.push([pick(), pick()]);
for (let k = 0; k < 20; k++) pairs.push([r.pick(versions), r.pick(versions)]);
for (const v of good.slice(0, 12)) pairs.push([v, v]);
const idPairs = [];
const idPool = ["0", "1", "2", "10", "9007199254740992", "9007199254740993", "alpha", "beta", "Alpha", "a", "ab", "-", "--", "1a", "1e3", "00", "x-y", "z", "", "99999999999999999999", "999999999999999999990"];
for (const a of idPool) for (const b of idPool) idPairs.push([a, b]);
const releases = ["major", "minor", "patch", "premajor", "preminor", "prepatch", "prerelease", "release", "pre", "bogus", ""];
// identifier, base: [identifier | undefined, base | undefined | false | "1"]
const idCombos = [[undefined, undefined], ["alpha", undefined], ["alpha", 1], ["alpha", false], ["beta.1", 0], ["1", undefined], ["", 1], [undefined, false], ["a$", undefined], ["01", undefined], ["beta", "1"], ["alpha.beta", 1]];
const incVersions = [...good.filter((v, i) => i % 3 === 0).slice(0, 36), "1.2.3-alpha", "1.2.3-alpha.1", "1.2.3-beta.5", "1.2.3-1", "1.2.3-alpha.beta", "1.2.3-beta.1e3.x", "1.2.3-beta.0x1f", "1.2.3-beta.Infinity", "1.2.3-beta.-5", "1.2.3-beta.-1e3", "1.2.3-beta.9007199254740991", "1.2.3-beta.zz", "1.2.3-alpha.beta.1", "0.0.0", "1.0.0", "1.2.3+build", "1.2.3-rc.1+build"];
const lists = [];
for (let k = 0; k < 40; k++) lists.push(Array.from({ length: r.int(9) }, pick));
lists.push([], [good[0]], ["1.0.0+b", "1.0.0+a", "1.0.0+a.1", "1.0.0", "v1.0.0", "1.0.0-a"]);

// ---------------------------------------------------------------- the original, case by case
const showPre = (p) => p.map((x) => (typeof x === "number" ? `n:${x}` : `s:${x}`)).join("|");
const attempt = (fn) => {
  try {
    return fn();
  } catch (e) {
    return `ERR ${e.message}`;
  }
};
const groups = {
  parse: versions.map((v, i) =>
    `P ${i} ` + attempt(() => {
      const s = new SemVer(v);
      return `${s.major}.${s.minor}.${s.patch} [${showPre(s.prerelease)}] [${s.build.join("|")}] ${s.version}`;
    })),
  valid: versions.map((v, i) => `V ${i} ${semver.valid(v)}`),
  compare: pairs.map(([a, b], i) => `C ${i} ` + attempt(() => `${semver.compare(a, b)} ${semver.compareBuild(a, b)} ${semver.gt(a, b)} ${semver.lt(a, b)} ${semver.gte(a, b)} ${semver.lte(a, b)} ${semver.eq(a, b)} ${semver.neq(a, b)}`)),
  parts: good.map((v, i) => `M ${i} ${semver.major(v)} ${semver.minor(v)} ${semver.patch(v)}`),
  ident: idPairs.map(([a, b], i) => `K ${i} ${compareIdentifiers(a, b)}`),
  diff: pairs.map(([a, b], i) => `D ${i} ` + attempt(() => String(semver.diff(a, b)))),
  inc: [],
  sort: lists.flatMap((l, i) => [
    `S ${i} ` + attempt(() => semver.sort([...l], false).join(",")),
    `R ${i} ` + attempt(() => semver.rsort([...l], false).join(",")),
  ]),
};
incVersions.forEach((v, vi) => {
  releases.forEach((rel) => {
    idCombos.forEach(([id, base], ci) => {
      groups.inc.push(`I ${vi} ${rel} ${ci} ${semver.inc(v, rel, undefined, id, base)}`);
    });
  });
});
// Number(identifierBase) ? 1 : 0, and identifierBase === false, for the driver
const baseOf = (b) => ({ noBase: b === false, base: Number(b) ? 1 : 0 });

const sum = (text) => {
  let h = 0;
  for (const b of Buffer.from(text)) h = (Math.imul(h, 31) + b) >>> 0;
  return h;
};
const out = [];
for (const [name, lines] of Object.entries(groups)) {
  if (VERBOSE) out.push(...lines);
  else out.push(`${name} ${lines.length} ${sum(lines.join("\n"))}`);
}
write(new URL("./expected.txt", import.meta.url), out.join("\n") + "\n");

// ---------------------------------------------------------------- the driver
const strs = (a) => "[" + a.map(str).join(", ") + "]";
const fn = (name, type, items) => `function ${name}(): ${type} {\n  return ${items};\n}\n`;
const flat = (ps) => strs(ps.flat());
const src = `// GENERATED by tests/gen.mjs from the original library; do not edit.
import { Log } from "host:log";
import { join } from "std/array";
import {
  SemVer, parse, valid, compare, compareBuild, gt, lt, gte, lte, eq, neq, major, minor, patch,
  compareIdentifiers, inc, diff, sort, rsort,
} from "./semver";

${fn("VERSIONS", "string[]", strs(versions))}
${fn("GOOD", "string[]", strs(good))}
${fn("PAIRS", "string[]", flat(pairs))}
${fn("IDPAIRS", "string[]", flat(idPairs))}
${fn("INCV", "string[]", strs(incVersions))}
${fn("RELEASES", "string[]", strs(releases))}
${fn("IDS", "string[]", strs(idCombos.map((c) => c[0] ?? "")))}
${fn("IDNULL", "bool[]", "[" + idCombos.map((c) => c[0] === undefined).join(", ") + "]")}
${fn("NOBASE", "bool[]", "[" + idCombos.map((c) => baseOf(c[1]).noBase).join(", ") + "]")}
${fn("BASE", "i32[]", "[" + idCombos.map((c) => baseOf(c[1]).base).join(", ") + "]")}
${fn("LISTS", "string[]", strs(lists.flatMap((l) => [String(l.length), ...l])))}

class Acc {
  log: Log;
  verbose: bool;
  n: i32 = 0;
  h: u32 = 0u32;

  constructor(log: Log, verbose: bool) {
    this.log = log;
    this.verbose = verbose;
  }

  add(line: string): void {
    if (this.verbose) {
      this.log.write(2, line);
    }
    if (this.n > 0) {
      this.h = (this.h *% 31u32) +% 10u32;
    }
    for (const b of line.bytes()) {
      this.h = (this.h *% 31u32) +% (b as u32);
    }
    this.n++;
  }

  finish(name: string): void {
    if (!this.verbose) {
      this.log.write(2, \`\${name} \${this.n} \${this.h}\`);
    }
  }
}

function showPre(v: SemVer): string {
  return join(v.prerelease.map((x): string => {
    switch (x.kind) {
      case "num":
        return \`n:\${x.n}\`;
      case "str":
        return \`s:\${x.s}\`;
    }
  }), "|");
}

function errText<T>(r: Result<T, string>, f: (v: T) => string): string {
  switch (r.kind) {
    case "ok":
      return f(r.value);
    case "err":
      return \`ERR \${r.error}\`;
  }
}

function boolText(b: bool): string {
  return b ? "true" : "false";
}

function cmpAll(a: string, b: string): string {
  const c = compare(a, b);
  switch (c.kind) {
    case "err":
      return \`ERR \${c.error}\`;
    case "ok": {
      const cb = compareBuild(a, b);
      const g = gt(a, b);
      const l = lt(a, b);
      const ge = gte(a, b);
      const le = lte(a, b);
      const e = eq(a, b);
      const ne = neq(a, b);
      if (cb.kind === "ok" && g.kind === "ok" && l.kind === "ok" && ge.kind === "ok" && le.kind === "ok" && e.kind === "ok" && ne.kind === "ok") {
        return \`\${c.value} \${cb.value} \${boolText(g.value)} \${boolText(l.value)} \${boolText(ge.value)} \${boolText(le.value)} \${boolText(e.value)} \${boolText(ne.value)}\`;
      }
      return "ERR inconsistent";
    }
  }
}

@limits(fuel: 2000000000)
export function main(log: Log): void {
  const versions = VERSIONS();
  const good = GOOD();
  const pairs = PAIRS();
  const idpairs = IDPAIRS();
  const lists = LISTS();
  {
    const acc = new Acc(log, ${VERBOSE});
    for (let i = 0; i < versions.length; i++) {
      const p = parse(versions[i]);
      acc.add(\`P \${i} \` + errText(p, (s: SemVer): string => \`\${s.major}.\${s.minor}.\${s.patch} [\${showPre(s)}] [\${join(s.build, "|")}] \${s.version}\`));
    }
    acc.finish("parse");
  }
  {
    const acc = new Acc(log, ${VERBOSE});
    for (let i = 0; i < versions.length; i++) {
      acc.add(\`V \${i} \${valid(versions[i]) ?? "null"}\`);
    }
    acc.finish("valid");
  }
  {
    const acc = new Acc(log, ${VERBOSE});
    for (let i = 0; i < pairs.length / 2; i++) {
      acc.add(\`C \${i} \` + cmpAll(pairs[2 * i], pairs[2 * i + 1]));
    }
    acc.finish("compare");
  }
  {
    const acc = new Acc(log, ${VERBOSE});
    for (let i = 0; i < good.length; i++) {
      acc.add(\`M \${i} \${errText(major(good[i]), (n: i64): string => n.toString())} \${errText(minor(good[i]), (n: i64): string => n.toString())} \${errText(patch(good[i]), (n: i64): string => n.toString())}\`);
    }
    acc.finish("parts");
  }
  {
    const acc = new Acc(log, ${VERBOSE});
    for (let i = 0; i < idpairs.length / 2; i++) {
      acc.add(\`K \${i} \${compareIdentifiers(idpairs[2 * i], idpairs[2 * i + 1])}\`);
    }
    acc.finish("ident");
  }
  {
    const acc = new Acc(log, ${VERBOSE});
    for (let i = 0; i < pairs.length / 2; i++) {
      acc.add(\`D \${i} \` + errText(diff(pairs[2 * i], pairs[2 * i + 1]), (d: string | null): string => d ?? "null"));
    }
    acc.finish("diff");
  }
  {
    const acc = new Acc(log, ${VERBOSE});
    const incv = INCV();
    const releases = RELEASES();
    const ids = IDS();
    const idnull = IDNULL();
    const nobase = NOBASE();
    const base = BASE();
    for (let vi = 0; vi < incv.length; vi++) {
      for (let ri = 0; ri < releases.length; ri++) {
        for (let ci = 0; ci < ids.length; ci++) {
          const id: string | null = idnull[ci] ? null : ids[ci];
          const res = inc(incv[vi], releases[ri], id, nobase[ci], base[ci]);
          acc.add(\`I \${vi} \${releases[ri]} \${ci} \${res ?? "null"}\`);
        }
      }
    }
    acc.finish("inc");
  }
  {
    const acc = new Acc(log, ${VERBOSE});
    let at = 0;
    let li = 0;
    while (at < lists.length) {
      const n = parseCount(lists[at]);
      const l = lists.slice(at + 1, at + 1 + n);
      at += 1 + n;
      acc.add(\`S \${li} \` + errText(sort(l), (xs: string[]): string => join(xs, ",")));
      acc.add(\`R \${li} \` + errText(rsort(l), (xs: string[]): string => join(xs, ",")));
      li++;
    }
    acc.finish("sort");
  }
}

function parseCount(s: string): i32 {
  let n = 0;
  for (const b of s.bytes()) {
    n = n * 10 + ((b - 48u8) as i32);
  }
  return n;
}
`;
write(new URL("../test_main.oxs", import.meta.url), src);
console.log(Object.entries(groups).map(([k, v]) => `${k}:${v.length}`).join(" "));
