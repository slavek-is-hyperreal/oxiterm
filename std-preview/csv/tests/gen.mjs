// Regenerates test_main.oxs and tests/expected.txt from the original (upstream/papaparse.js).
// Run: node std-preview/csv/tests/gen.mjs
import { createRequire } from "node:module";
import { str, strArray, rng, write, lineSum, ACC_OXS } from "../../tools/oxs.mjs";

const Papa = createRequire(import.meta.url)("../upstream/papaparse.js");
const verbose = process.argv.includes("--verbose");
const r = rng(0xc5b1);

const parseCases = [
  // Basic
  { input: "", cfg: {} },
  { input: "a,b,c", cfg: {} },
  { input: "a,b,c\n1,2,3", cfg: {} },
  { input: "a,b,c\r\n1,2,3\r\n4,5,6", cfg: {} },
  { input: "a,b,c\r1,2,3\r4,5,6", cfg: {} },
  { input: "\ufeffa,b,c\n1,2,3", cfg: {} },
  // Delimiters & auto-detect
  { input: "a;b;c\n1;2;3\n4;5;6", cfg: {} },
  { input: "a\tb\tc\n1\t2\t3", cfg: {} },
  { input: "a|b|c\n1|2|3", cfg: {} },
  { input: "single_col\nrow2", cfg: {} },
  { input: "a,b;c\n1,2;3", cfg: { delimiter: ";" } },
  // Quotes & escapes
  { input: '"hello, world",b,"c""d"\n1,"line1\nline2",3', cfg: {} },
  { input: '"a\r\nb","c""d",e\r\n"f","g","h"', cfg: {} },
  { input: "'a,b','c\\'d','e'\n'1','2','3'", cfg: { quoteChar: "'", escapeChar: "\\" } },
  { input: 'a,"b\\"c",d\n1,"2\\\\",3', cfg: { escapeChar: "\\" } },
  { input: '"a"  ,  "b"\n"c" , "d"  ', cfg: {} },
  { input: '"unterminated,field\n1,2', cfg: {} },
  { input: '"malformed"x,b\n1,2', cfg: {} },
  { input: '"a","b"', cfg: { fastMode: false } },
  { input: 'a,b,c\n1,2,3', cfg: { fastMode: true } },
  { input: '"a",b', cfg: { quoteChar: "" } },
  // Headers & mismatch & duplicate headers
  { input: "name,age,city\nAlice,30,NY\nBob,25,LA", cfg: { header: true } },
  { input: "a,b,c\n1,2\n1,2,3,4,5\n1,2,3", cfg: { header: true } },
  { input: "a,a,a,a_1\n1,2,3,4", cfg: { header: true } },
  { input: "", cfg: { header: true } },
  { input: "only_header,col2", cfg: { header: true } },
  // Comments, skipEmptyLines, preview
  { input: "# comment\na,b\n# another\n1,2\n\n3,4\n   \n", cfg: { comments: "#", skipEmptyLines: false } },
  { input: "# c1\na,b\n\n1,2\n   \n3,4", cfg: { comments: true, skipEmptyLines: true } },
  { input: "// c1\na,b\n\n   \n1,2\n  \t \n3,4", cfg: { comments: "//", skipEmptyLines: "greedy" } },
  { input: "a,b\n1,2\n3,4\n5,6", cfg: { preview: 2 } },
  { input: "h1,h2\n1,2\n3,4\n5,6", cfg: { header: true, preview: 2 } },
  { input: "a,b\n1,2", cfg: { comments: "," } },
  // Mixed quoted newlines with CRLF detection
  { input: '"a\nb",c\r\n"d\ne",f', cfg: {} },
  // UTF-8
  { input: "imię,opis\n\"Zażółć, gęślą\",\"🚀 \"\"ok\"\"\"\nJan,test", cfg: { header: true } },
  { input: "col1;col2\n\"ąę\";\"źż\ncd\"", cfg: { delimiter: ";", header: false } },
];

// Deterministic random CSV parse cases
const cellPool = ["plain", "123", "true", "false", "", " ", " a ", "a,b", "a;b", "a\"b", "a\\b", "x\ny", "x\r\ny", "zażółć", "🌍", "=SUM(A1)"];
const delims = ["", ",", ";", "\t", "|"];
const nls = ["", "\n", "\r\n", "\r"];
const skips = [false, true, "greedy"];
for (let i = 0; i < 160; i++) {
  const d = delims[i % delims.length] || ",";
  const nl = nls[i % nls.length] || "\n";
  const rows = 1 + r.int(6);
  const cols = 1 + r.int(5);
  const rawRows = [];
  for (let rr = 0; rr < rows; rr++) {
    const rowCells = [];
    for (let cc = 0; cc < cols; cc++) {
      let val = r.pick(cellPool);
      if (val.includes(d) || val.includes('"') || val.includes("\n") || val.includes("\r") || val.startsWith(" ") || val.endsWith(" ")) {
        val = '"' + val.replace(/"/g, '""') + '"';
      }
      rowCells.push(val);
    }
    rawRows.push(rowCells.join(d));
    const lastRow = rawRows[rawRows.length - 1];
    const hasDupHeader = i % 3 === 0 && new Set(rawRows[0].split(d)).size < rawRows[0].split(d).length;
    if (r.int(5) === 0) rawRows.push("");
    if (rr === rows - 1 && hasDupHeader && lastRow.endsWith('"')) rawRows.push("tail");
  }
  const fullInput = rawRows.join(nl);
  parseCases.push({
    input: fullInput,
    cfg: {
      delimiter: delims[i % delims.length],
      newline: nls[i % nls.length],
      header: i % 3 === 0,
      skipEmptyLines: skips[i % skips.length],
      comments: i % 7 === 0 ? "#" : false,
    },
  });
}

const unparseCases = [
  { data: [], fields: null, cfg: {} },
  { data: [["a", "b", "c"], ["1", "2", "3"]], fields: null, cfg: {} },
  { data: [["a,b", 'c"d', "e\nf"], [" 1", "2 ", "  "]], fields: null, cfg: {} },
  { data: [["=1+1", "+cmd", "-1", "@at", "\ttab", "normal"]], fields: null, cfg: { escapeFormulae: true } },
  { data: [["a", "b"], ["", ""], [" ", " "], ["c", "d"]], fields: null, cfg: { skipEmptyLines: false } },
  { data: [["a", "b"], [""], [" ", " "], ["c", "d"]], fields: null, cfg: { skipEmptyLines: true } },
  { data: [["a", "b"], [""], [" ", " "], ["c", "d"]], fields: null, cfg: { skipEmptyLines: "greedy" } },
  { data: [["1", "2"], ["3", "4"]], fields: null, cfg: { quotes: true, delimiter: ";", newline: "\n" } },
  { data: [["1", "2", "3"]], fields: null, cfg: { quotes: [true, false, true], quoteChar: "'", escapeChar: "\\" } },
  { data: [["1", "2"], ["3", "4"]], fields: ["col1", "col,2"], cfg: { header: true } },
  { data: [["1", "2"], ["3", "4"]], fields: ["col1", "col2"], cfg: { header: false } },
  { data: [], fields: ["h1", "h2"], cfg: { header: true } },
];

for (let i = 0; i < 60; i++) {
  const rows = r.int(5);
  const cols = 1 + r.int(4);
  const data = [];
  for (let rr = 0; rr < rows; rr++) {
    const row = [];
    for (let cc = 0; cc < cols; cc++) row.push(r.pick(cellPool));
    data.push(row);
  }
  const fields = i % 2 === 0 ? Array.from({ length: cols }, (_, k) => `f${k}`) : null;
  unparseCases.push({
    data,
    fields,
    cfg: {
      quotes: i % 4 === 0,
      delimiter: [",", ";", "\t", "|"][i % 4],
      newline: ["\r\n", "\n", "\r"][i % 3],
      header: i % 3 !== 0,
      skipEmptyLines: skips[i % skips.length],
      ...(i % 5 === 0 ? { escapeFormulae: true } : {}),
    },
  });
}

function fmtParsed(res, ignoreCur) {
  const errs = res.errors.map((e) => `${e.type}:${e.code}:${e.row ?? -1}:${e.index ?? -1}`).join(";");
  const fields = (res.meta.fields || []).map((f) => JSON.stringify(f)).join(",");
  let body;
  if (res.meta.fields) {
    body = res.data.map((row) => {
      const entries = [];
      const seen = new Set();
      for (const k of res.meta.fields) {
        if (!seen.has(k) && Object.prototype.hasOwnProperty.call(row, k)) {
          seen.add(k);
          entries.push(`${JSON.stringify(k)}=${JSON.stringify(row[k])}`);
        }
      }
      const extra = row.__parsed_extra ? `|extra=${row.__parsed_extra.map((x) => JSON.stringify(x)).join(",")}` : "";
      return `{${entries.join(",")}${extra}}`;
    }).join("|");
  } else {
    body = res.data.map((row) => `[${row.map((c) => JSON.stringify(c)).join(",")}]`).join("|");
  }
  const curStr = ignoreCur ? "dup" : String(res.meta.cursor);
  return `delim=${JSON.stringify(res.meta.delimiter)}|nl=${JSON.stringify(res.meta.linebreak)}|trunc=${res.meta.truncated}|cur=${curStr}|fields=${fields}|errs=${errs}|data=${body}`;
}

function hasSlowDupHeaderBug(tc, res) {
  if (!tc.cfg.header || !tc.input.includes('"')) return false;
  const nl = res.meta.linebreak || "\n";
  const first = tc.input.split(nl)[0];
  const d = res.meta.delimiter || ",";
  const hs = first.split(d);
  return new Set(hs).size < hs.length;
}

const parseResults = [];
const parseLines = [];
parseCases.forEach((tc, i) => {
  try {
    const res = Papa.parse(tc.input, { ...tc.cfg, dynamicTyping: false });
    parseResults.push(hasSlowDupHeaderBug(tc, res));
    parseLines.push(`p ${i} OK ${fmtParsed(res, hasSlowDupHeaderBug(tc, res))}`);
  } catch (e) {
    parseResults.push(false);
    parseLines.push(`p ${i} ERR ${e.message}`);
  }
});

const unparseLines = [];
unparseCases.forEach((tc, i) => {
  const input = tc.fields ? { fields: tc.fields, data: tc.data } : tc.data;
  const out = Papa.unparse(input, tc.cfg);
  unparseLines.push(`u ${i} ${JSON.stringify(out)}`);
});

const outLines = verbose
  ? [...parseLines, ...unparseLines]
  : [
      ...Array.from({ length: Math.ceil(parseLines.length / 20) }, (_, b) => {
        const slice = parseLines.slice(b * 20, (b + 1) * 20);
        return `p${b} ${slice.length} ${lineSum(slice)}`;
      }),
      `unparse ${unparseLines.length} ${lineSum(unparseLines)}`,
    ];
write(new URL("./expected.txt", import.meta.url), outLines.join("\n") + "\n");

const skipExpr = (v) =>
  v === "greedy" ? "SkipEmptyLines.Greedy" : v === true ? "SkipEmptyLines.Simple" : "SkipEmptyLines.None";
const optBool = (v) => (v === true ? "true" : v === false ? "false" : "null");
const optStr = (v) => (v === undefined || v === null ? "null" : str(v));

const parseDecls = parseCases.map((tc, i) => {
  const c = tc.cfg;
  const comments = c.comments === true ? '"#"' : (typeof c.comments === "string" ? str(c.comments) : '""');
  return `{ delimiter: ${str(c.delimiter || "")}, newline: ${str(c.newline || "")}, quoteChar: ${str(c.quoteChar !== undefined ? c.quoteChar : '"')}, escapeChar: ${optStr(c.escapeChar)}, header: ${!!c.header}, comments: ${comments}, skipEmptyLines: ${skipExpr(c.skipEmptyLines)}, preview: ${c.preview || 0}, fastMode: ${optBool(c.fastMode)} }`;
});

const unparseDataDecls = unparseCases.map((tc) => "[" + tc.data.map(strArray).join(", ") + "]");
const unparseFieldDecls = unparseCases.map((tc) => (tc.fields ? strArray(tc.fields) : "[]"));
const unparseHasFields = unparseCases.map((tc) => (tc.fields ? "true" : "false"));
const unparseCfgDecls = unparseCases.map((tc) => {
  const c = tc.cfg;
  const qBool = typeof c.quotes === "boolean" ? c.quotes : false;
  const qCols = Array.isArray(c.quotes) ? `[${c.quotes.join(", ")}]` : "[]";
  return `{ quotes: ${qBool}, quoteCols: ${qCols}, header: ${c.header !== undefined ? c.header : true}, delimiter: ${str(c.delimiter || ",")}, newline: ${str(c.newline || "\r\n")}, quoteChar: ${str(c.quoteChar || '"')}, escapeChar: ${optStr(c.escapeChar)}, skipEmptyLines: ${skipExpr(c.skipEmptyLines)}, escapeFormulae: ${!!c.escapeFormulae} }`;
});

const src = `// GENERATED by tests/gen.mjs from the original library; do not edit.
import { Log } from "host:log";
import { join } from "std/array";
import { byteAt } from "std/string";
import { parse, unparse, unparseWithFields, ParseConfig, ParseResult, UnparseConfig, SkipEmptyLines } from "./csv";

const PARSE_INPUTS: string[] = ${strArray(parseCases.map((tc) => tc.input))};
const PARSE_IGNORE_CUR: bool[] = [${parseResults.join(", ")}];
function parseConfigs(): ParseConfig[] {
  return [${parseDecls.join(", ")}];
}
function unparseData(): string[][][] {
  return [${unparseDataDecls.join(", ")}];
}
function unparseFields(): string[][] {
  return [${unparseFieldDecls.join(", ")}];
}
const UNPARSE_HAS_FIELDS: bool[] = [${unparseHasFields.join(", ")}];
function unparseConfigs(): UnparseConfig[] {
  return [${unparseCfgDecls.join(", ")}];
}

function quoteJsStr(s: string): string {
  let out = "\\"";
  let i = 0;
  const n = s.byteLength;
  const hex = "0123456789abcdef";
  while (i < n) {
    let chunkStart = i;
    while (i < n) {
      const b = byteAt(s, i);
      if (b < 32u8 || b === 34u8 || b === 92u8) {
        break;
      }
      i++;
    }
    if (i > chunkStart) {
      out = out + s.slice(chunkStart, i);
    }
    if (i < n) {
      const b = byteAt(s, i);
      if (b === 34u8) {
        out = out + "\\\\\\"";
      } else if (b === 92u8) {
        out = out + "\\\\\\\\";
      } else if (b === 10u8) {
        out = out + "\\\\n";
      } else if (b === 13u8) {
        out = out + "\\\\r";
      } else if (b === 9u8) {
        out = out + "\\\\t";
      } else if (b === 8u8) {
        out = out + "\\\\b";
      } else if (b === 12u8) {
        out = out + "\\\\f";
      } else {
        const hi = ((b >> 4u8) & 15u8) as i32;
        const lo = (b & 15u8) as i32;
        out = out + "\\\\u00" + hex.slice(hi, hi + 1) + hex.slice(lo, lo + 1);
      }
      i++;
    }
  }
  return out + "\\"";
}

function utf16Off(rawS: string, byteOff: i32): i32 {
  if (byteOff < 0) {
    return byteOff;
  }
  const s = rawS.startsWith("\\u{feff}") ? rawS.slice(3, rawS.byteLength) : rawS;
  let pos = 0;
  let u16 = 0;
  for (const cp of s.chars()) {
    if (pos >= byteOff) {
      break;
    }
    const step = cp < 0x80u32 ? 1 : (cp < 0x800u32 ? 2 : (cp < 0x10000u32 ? 3 : 4));
    pos += step;
    u16 += cp >= 0x10000u32 ? 2 : 1;
  }
  return u16 + (byteOff > pos ? byteOff - pos : 0);
}

function fmtParsed(input: string, res: ParseResult, isHeader: bool, ignoreCur: bool): string {
  const errParts: string[] = [];
  for (const e of res.errors) {
    const idx = e.index >= 0 ? utf16Off(input, e.index) : -1;
    errParts.push(\`\${e.errorType}:\${e.code}:\${e.row}:\${idx}\`);
  }
  const quotedFields: string[] = [];
  for (const f of res.meta.fields) {
    quotedFields.push(quoteJsStr(f));
  }
  const fields = join(quotedFields, ",");
  let body = "";
  if (isHeader) {
    const rowParts: string[] = [];
    for (const r of res.rows) {
      const kvParts: string[] = [];
      for (const e of r.values.entries()) {
        kvParts.push(\`\${quoteJsStr(e.key)}=\${quoteJsStr(e.value)}\`);
      }
      let extra = "";
      if (r.extra.length > 0) {
        const qExtra: string[] = [];
        for (const x of r.extra) {
          qExtra.push(quoteJsStr(x));
        }
        extra = \`|extra=\${join(qExtra, ",")}\`;
      }
      rowParts.push(\`{\${join(kvParts, ",")}\${extra}}\`);
    }
    body = join(rowParts, "|");
  } else {
    const rowParts: string[] = [];
    for (const r of res.data) {
      const qCells: string[] = [];
      for (const c of r) {
        qCells.push(quoteJsStr(c));
      }
      rowParts.push(\`[\${join(qCells, ",")}]\`);
    }
    body = join(rowParts, "|");
  }
  const curStr = ignoreCur ? "dup" : utf16Off(input, res.meta.cursor).toString();
  return \`delim=\${quoteJsStr(res.meta.delimiter)}|nl=\${quoteJsStr(res.meta.linebreak)}|trunc=\${res.meta.truncated}|cur=\${curStr}|fields=\${fields}|errs=\${join(errParts, ";")}|data=\${body}\`;
}

${ACC_OXS}
@limits(fuel: 2000000000)
export function main(log: Log): void {
  const pCfgs = parseConfigs();
  let pAcc = new Acc(log, ${verbose});
  for (let i = 0; i < PARSE_INPUTS.length; i++) {
    const r = parse(PARSE_INPUTS[i], pCfgs[i]);
    switch (r.kind) {
      case "ok":
        pAcc.add(\`p \${i} OK \${fmtParsed(PARSE_INPUTS[i], r.value, pCfgs[i].header, PARSE_IGNORE_CUR[i])}\`);
      case "err":
        pAcc.add(\`p \${i} ERR \${r.error}\`);
    }
    if ((i + 1) % 20 === 0 || i + 1 === PARSE_INPUTS.length) {
      pAcc.finish(\`p\${i / 20}\`);
      pAcc = new Acc(log, ${verbose});
    }
  }

  const uData = unparseData();
  const uFields = unparseFields();
  const uCfgs = unparseConfigs();
  const uAcc = new Acc(log, ${verbose});
  for (let i = 0; i < uCfgs.length; i++) {
    const out = UNPARSE_HAS_FIELDS[i]
      ? unparseWithFields(uFields[i], uData[i], uCfgs[i])
      : unparse(uData[i], uCfgs[i]);
    uAcc.add(\`u \${i} \${quoteJsStr(out)}\`);
  }
  uAcc.finish("unparse");
}
`;
write(new URL("../test_main.oxs", import.meta.url), src);
console.log(`${parseLines.length} parse, ${unparseLines.length} unparse`);
