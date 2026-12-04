// Regenerates test_main.oxs and tests/expected.txt from the original (upstream/core.mjs, duplex.mjs).
// Run: node std-preview/jsonpatch/tests/gen.mjs
import { getValueByPointer, applyPatch, validate } from "../upstream/core.mjs";
import { compare } from "../upstream/duplex.mjs";
import { str, strArray, rng, write, lineSum, ACC_OXS } from "../../tools/oxs.mjs";

const verbose = process.argv.includes("--verbose");
const r = rng(0x6902);

// RFC 6901 document + pointers
const rfcDoc = {
  foo: ["bar", "baz"],
  "": 0,
  "a/b": 1,
  "c%d": 2,
  "e^f": 3,
  "g|h": 4,
  "i\\j": 5,
  "k\"l": 6,
  " ": 7,
  "m~n": 8,
  nested: { arr: [true, false, null, "hi", { deep: 42 }] },
};
const pointerList = [
  "",
  "/foo",
  "/foo/0",
  "/foo/1",
  "/",
  "/a~1b",
  "/c%d",
  "/e^f",
  "/g|h",
  "/i\\j",
  "/k\"l",
  "/ ",
  "/m~0n",
  "/nested/arr/4/deep",
  "/nested/arr/2",
  "/missing",
  "/foo/5",
  "/foo/x",
  "no-slash",
  "/nested/arr/4/deep/x",
];

// Deterministic random JSON tree generator (non-integer object keys so insertion order === JS Object.keys order)
const keyPool = ["alpha", "beta", "gamma", "delta", "a/b", "m~n", "x_y", "k1", "empty", "uni_ąę"];
function genVal(depth) {
  const kind = depth === 0 ? 4 + r.int(2) : (depth >= 3 ? r.int(4) : r.int(6));
  if (kind === 0) return null;
  if (kind === 1) return r.int(2) === 0;
  if (kind === 2) return (r.int(200) - 50) / (r.int(4) === 0 ? 4 : 1);
  if (kind === 3) return r.pick(["", "hi", "a/b", "a~b", "zażółć", "🌍", "line\nbreak"]);
  if (kind === 4) {
    const len = r.int(4);
    const out = [];
    for (let i = 0; i < len; i++) out.push(genVal(depth + 1));
    return out;
  }
  const len = r.int(4);
  const obj = {};
  for (let i = 0; i < len; i++) {
    obj[r.pick(keyPool)] = genVal(depth + 1);
  }
  return obj;
}

const clone = (v) => JSON.parse(JSON.stringify(v));

// Patch test cases
const applyCases = [
  // RFC 6902 examples + edge cases
  { doc: { foo: "bar" }, patch: [{ op: "add", path: "/baz", value: "qux" }], val: true, mut: true },
  { doc: { foo: ["bar", "baz"] }, patch: [{ op: "add", path: "/foo/1", value: "qux" }], val: true, mut: true },
  { doc: { foo: ["bar", "baz"] }, patch: [{ op: "add", path: "/foo/-", value: "qux" }], val: true, mut: true },
  { doc: { baz: "qux", foo: "bar" }, patch: [{ op: "remove", path: "/baz" }], val: true, mut: true },
  { doc: { foo: ["bar", "qux", "baz"] }, patch: [{ op: "remove", path: "/foo/1" }], val: true, mut: true },
  { doc: { baz: "qux", foo: "bar" }, patch: [{ op: "replace", path: "/baz", value: "boo" }], val: true, mut: true },
  { doc: { foo: ["a", "b", "c"] }, patch: [{ op: "replace", path: "/foo/1", value: 99 }], val: true, mut: true },
  {
    doc: { foo: { bar: "baz", waldo: "fred" }, qux: { corge: "grault" } },
    patch: [{ op: "move", from: "/foo/waldo", path: "/qux/thud" }],
    val: true,
    mut: true,
  },
  {
    doc: { foo: ["all", "grass", "cows", "eat"] },
    patch: [{ op: "move", from: "/foo/1", path: "/foo/3" }],
    val: true,
    mut: true,
  },
  {
    doc: { foo: ["all", "grass", "cows", "eat"] },
    patch: [{ op: "move", from: "/foo/3", path: "/foo/1" }],
    val: true,
    mut: true,
  },
  {
    doc: { foo: { a: [1, 2] }, bar: {} },
    patch: [
      { op: "copy", from: "/foo/a", path: "/bar/b" },
      { op: "add", path: "/bar/b/-", value: 3 },
    ],
    val: true,
    mut: false,
  },
  {
    doc: { baz: "qux", foo: ["a", 2, "c"] },
    patch: [
      { op: "test", path: "/baz", value: "qux" },
      { op: "test", path: "/foo/1", value: 2 },
    ],
    val: true,
    mut: true,
  },
  {
    doc: { baz: "qux" },
    patch: [{ op: "test", path: "/baz", value: "nope" }],
    val: true,
    mut: true,
  },
  // Root operations
  { doc: { a: 1 }, patch: [{ op: "add", path: "", value: [1, 2] }], val: true, mut: true },
  { doc: { a: 1 }, patch: [{ op: "replace", path: "", value: "hello" }], val: true, mut: true },
  { doc: { a: 1 }, patch: [{ op: "remove", path: "" }], val: true, mut: true },
  { doc: { a: { b: 42 } }, patch: [{ op: "move", from: "/a/b", path: "" }], val: true, mut: true },
  { doc: { a: { b: [1] } }, patch: [{ op: "copy", from: "/a/b", path: "" }], val: true, mut: true },
  { doc: [1, 2], patch: [{ op: "test", path: "", value: [1, 2] }], val: true, mut: true },
  { doc: [1, 2], patch: [{ op: "test", path: "", value: [1, 3] }], val: true, mut: true },
  // Escaped keys
  {
    doc: { "a/b": 1, "m~n": [10, 20] },
    patch: [
      { op: "replace", path: "/a~1b", value: 2 },
      { op: "add", path: "/m~0n/1", value: 15 },
      { op: "copy", from: "/m~0n/1", path: "/x~1y~0z" },
    ],
    val: true,
    mut: false,
  },
  // Validation error cases
  { doc: { a: 1 }, patch: [{ op: "add", path: "bad", value: 1 }], val: true, mut: true },
  { doc: { a: 1 }, patch: [{ op: "add", path: "/missing/b", value: 1 }], val: true, mut: true },
  { doc: { a: 1 }, patch: [{ op: "replace", path: "/missing", value: 1 }], val: true, mut: true },
  { doc: { a: 1 }, patch: [{ op: "remove", path: "/missing" }], val: true, mut: true },
  { doc: { a: 1 }, patch: [{ op: "move", from: "/missing", path: "/b" }], val: true, mut: true },
  { doc: { a: 1 }, patch: [{ op: "copy", from: "/missing", path: "/b" }], val: true, mut: true },
  { doc: [1, 2], patch: [{ op: "add", path: "/5", value: 3 }], val: true, mut: true },
  { doc: [1, 2], patch: [{ op: "add", path: "/abc", value: 3 }], val: true, mut: true },
  { doc: [1, 2], patch: [{ op: "replace", path: "/5", value: 3 }], val: true, mut: true },
  // Non-validating mode
  { doc: [1, 2], patch: [{ op: "add", path: "/5", value: 3 }], val: false, mut: true },
  { doc: { a: 1 }, patch: [{ op: "remove", path: "/nonexistent" }], val: false, mut: true },
];

// Compare pairs (both fixed and random)
const comparePairs = [
  [{ a: 1, b: [1, 2, 3] }, { a: 1, b: [1, 4], c: true }],
  [{ x: { y: 1, z: 2 }, del: "bye" }, { x: { y: 1, z: 3, w: null } }],
  [[1, 2, 3, 4], [1, 3]],
  [[1, 2], [1, 2, 3, 4]],
  [{ "a/b": 1, "m~n": "x" }, { "a/b": 2, "m~n": "x", "c/d~e": [true] }],
  [{ container: [1, 2] }, { container: { k: 1 } }],
  [{ container: { k: 1 } }, { container: [1, 2] }],
  [{ same: [1, { a: "b" }] }, { same: [1, { a: "b" }] }],
];
for (let i = 0; i < 150; i++) {
  comparePairs.push([genVal(0), genVal(0)]);
}

// Generate patches via compare() on random docs and also add them to applyCases!
for (let i = 0; i < 60; i++) {
  const d1 = genVal(0);
  const d2 = genVal(0);
  const p = compare(d1, d2, i % 2 === 1);
  applyCases.push({ doc: d1, patch: p, val: true, mut: i % 3 === 0 });
}

const fmtPatch = (ops) =>
  ops
    .map((op) => {
      if (op.op === "add" || op.op === "replace" || op.op === "test") {
        return `${op.op}:${op.path}=${JSON.stringify(op.value)}`;
      }
      return `${op.op}:${op.from}->${op.path ?? ""}`;
    })
    .join(";");

const ptrLines = [];
pointerList.forEach((ptr, i) => {
  try {
    const v = getValueByPointer(rfcDoc, ptr);
    ptrLines.push(`ptr ${i} ${v === undefined ? "UNDEF" : JSON.stringify(v)}`);
  } catch (e) {
    ptrLines.push(`ptr ${i} ERR ${e.name}`);
  }
});

const applyLines = [];
applyCases.forEach((tc, i) => {
  const origStr = JSON.stringify(tc.doc);
  try {
    const res = applyPatch(clone(tc.doc), clone(tc.patch), tc.val, tc.mut);
    const valErr = validate(tc.patch, clone(tc.doc));
    applyLines.push(`ap ${i} OK ${JSON.stringify(res.newDocument)} val=${valErr ? valErr.name : "ok"} orig=${origStr}`);
  } catch (e) {
    applyLines.push(`ap ${i} ERR ${e.name}`);
  }
});

const cmpLines = [];
comparePairs.forEach(([a, b], i) => {
  const inv = i % 2 === 1;
  const ops = compare(a, b, inv);
  let patchedStr = "ERR";
  try {
    const res = applyPatch(clone(a), clone(ops), true, true);
    patchedStr = JSON.stringify(res.newDocument);
  } catch (e) {
    patchedStr = `ERR:${e.name}`;
  }
  cmpLines.push(`cmp ${i} inv=${inv} ops=[${fmtPatch(ops)}] res=${patchedStr}`);
});

const outLines = verbose
  ? [...ptrLines, ...applyLines, ...cmpLines]
  : [
      `pointer ${ptrLines.length} ${lineSum(ptrLines)}`,
      `apply ${applyLines.length} ${lineSum(applyLines)}`,
      `compare ${cmpLines.length} ${lineSum(cmpLines)}`,
    ];
write(new URL("./expected.txt", import.meta.url), outLines.join("\n") + "\n");

function emitOp(op) {
  if (op.op === "add" || op.op === "replace" || op.op === "test") {
    return `{ kind: ${str(op.op)}, path: ${str(op.path)}, value: mustJson(${str(JSON.stringify(op.value))}) }`;
  }
  if (op.op === "move" || op.op === "copy") {
    return `{ kind: ${str(op.op)}, from: ${str(op.from)}, path: ${str(op.path)} }`;
  }
  return `{ kind: "remove", path: ${str(op.path)} }`;
}

const applyCaseBlocks = applyCases.map((tc, i) => {
  const ops = tc.patch.map(emitOp).join(", ");
  return `  {
    const doc = mustJson(${str(JSON.stringify(tc.doc))});
    const orig = toJsonString(doc);
    const patch: PatchOp[] = [${ops}];
    const r = applyPatch(doc, patch, ${tc.val}, ${tc.mut});
    switch (r.kind) {
      case "ok":
        const ve = validate(patch, deepClone(mustJson(${str(JSON.stringify(tc.doc))})));
        const veStr = ve === null ? "ok" : ve.name;
        apAcc.add(\`ap ${i} OK \${toJsonString(r.value.newDocument)} val=\${veStr} orig=\${orig}\`);
      case "err":
        apAcc.add(\`ap ${i} ERR \${r.error.name}\`);
    }
  }`;
});

// Split applyCaseBlocks into helper functions of <= 25 cases each to keep Wasm local count low (S5-R1-06).
const applyChunks = [];
for (let k = 0; k < applyCaseBlocks.length; k += 25) {
  applyChunks.push(applyCaseBlocks.slice(k, k + 25));
}
const applyHelpers = applyChunks
  .map(
    (chunk, idx) => `function runApplyChunk${idx}(apAcc: Acc): void {\n${chunk.join("\n")}\n}`,
  )
  .join("\n\n");

const src = `// GENERATED by tests/gen.mjs from the original library; do not edit.
import { Log } from "host:log";
import { join } from "std/array";
import {
  JsonValue,
  PatchOp,
  applyPatch,
  compare,
  deepClone,
  getValueByPointer,
  jNull,
  parseJson,
  toJsonString,
  tryGetValueByPointer,
  validate,
} from "./jsonpatch";

function mustJson(s: string): JsonValue {
  const r = parseJson(s);
  switch (r.kind) {
    case "ok":
      return r.value;
    case "err":
      return jNull();
  }
}

function fmtPatch(ops: PatchOp[]): string {
  const parts: string[] = [];
  for (const op of ops) {
    switch (op.kind) {
      case "add":
        parts.push(\`add:\${op.path}=\${toJsonString(op.value)}\`);
      case "replace":
        parts.push(\`replace:\${op.path}=\${toJsonString(op.value)}\`);
      case "test":
        parts.push(\`test:\${op.path}=\${toJsonString(op.value)}\`);
      case "move":
        parts.push(\`move:\${op.from}->\${op.path}\`);
      case "copy":
        parts.push(\`copy:\${op.from}->\${op.path}\`);
      case "remove":
        parts.push(\`remove:undefined->\${op.path}\`);
    }
  }
  return join(parts, ";");
}

${ACC_OXS}
const PTR_DOC_JSON: string = ${str(JSON.stringify(rfcDoc))};
const PTRS: string[] = ${strArray(pointerList)};
const CMP_A: string[] = ${strArray(comparePairs.map(([a]) => JSON.stringify(a)))};
const CMP_B: string[] = ${strArray(comparePairs.map(([, b]) => JSON.stringify(b)))};

${applyHelpers}

@limits(fuel: 2000000000)
export function main(log: Log): void {
  const pDoc = mustJson(PTR_DOC_JSON);
  const pAcc = new Acc(log, ${verbose});
  for (let i = 0; i < PTRS.length; i++) {
    const v = tryGetValueByPointer(pDoc, PTRS[i]);
    if (v === null) {
      pAcc.add(\`ptr \${i} UNDEF\`);
    } else {
      pAcc.add(\`ptr \${i} \${toJsonString(v)}\`);
    }
  }
  pAcc.finish("pointer");

  const apAcc = new Acc(log, ${verbose});
${applyChunks.map((_, idx) => `  runApplyChunk${idx}(apAcc);`).join("\n")}
  apAcc.finish("apply");

  const cAcc = new Acc(log, ${verbose});
  for (let i = 0; i < CMP_A.length; i++) {
    const a = mustJson(CMP_A[i]);
    const b = mustJson(CMP_B[i]);
    const inv = i % 2 === 1;
    const ops = compare(a, b, inv);
    const opsStr = fmtPatch(ops);
    const pr = applyPatch(deepClone(a), ops, true, true);
    let patchedStr = "ERR";
    switch (pr.kind) {
      case "ok":
        patchedStr = toJsonString(pr.value.newDocument);
      case "err":
        patchedStr = \`ERR:\${pr.error.name}\`;
    }
    cAcc.add(\`cmp \${i} inv=\${inv} ops=[\${opsStr}] res=\${patchedStr}\`);
  }
  cAcc.finish("compare");
}
`;
write(new URL("../test_main.oxs", import.meta.url), src);
console.log(`${ptrLines.length} pointer, ${applyLines.length} apply, ${cmpLines.length} compare`);
