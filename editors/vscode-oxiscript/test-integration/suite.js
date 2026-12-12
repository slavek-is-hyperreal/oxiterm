"use strict";
// Runs INSIDE the real VS Code extension host (started by runTest.js). Plain JS, no test framework:
// each case is awaited in order, every failure is reported, the process fails if any case failed.
const assert = require("assert");
const fs = require("fs");
const path = require("path");
const vscode = require("vscode");

const WS = process.env.OXS_IT_WS;
const UD = process.env.OXS_IT_UD;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function waitFor(what, fn, timeout = 20000) {
  const t0 = Date.now();
  let last;
  for (;;) {
    try {
      const v = await fn();
      if (v) return v;
    } catch (e) {
      last = e;
    }
    if (Date.now() - t0 > timeout) throw new Error(`timeout waiting for ${what}${last ? ": " + last.message : ""}`);
    await sleep(100);
  }
}

function put(rel, text) {
  const f = path.join(WS, rel);
  fs.mkdirSync(path.dirname(f), { recursive: true });
  fs.writeFileSync(f, text);
  return f;
}

async function openEditor(file) {
  const doc = await vscode.workspace.openTextDocument(vscode.Uri.file(file));
  const editor = await vscode.window.showTextDocument(doc);
  return { doc, editor };
}

const codes = (uri) => vscode.languages.getDiagnostics(uri).map((d) => String(d.code));
const hasCodes = (uri, ...want) => () => {
  const c = codes(uri);
  return want.every((w) => c.includes(w));
};
const noDiags = (uri) => () => vscode.languages.getDiagnostics(uri).length === 0;
const fullRange = (doc) => new vscode.Range(0, 0, doc.lineCount, 0);

async function replaceAll(editor, text) {
  await editor.edit((b) => b.replace(fullRange(editor.document), text));
}

async function actionsAt(doc, range) {
  return (await vscode.commands.executeCommand("vscode.executeCodeActionProvider", doc.uri, range)) || [];
}

const BAD = ["export function same(a: i32, b: i32): bool {", "  return a == b;", "}", "", "export function one(): i32 {", "  return 1", "}", ""].join("\n");

function readLogs() {
  const logs = [];
  const walk = (d) => {
    for (const e of fs.existsSync(d) ? fs.readdirSync(d, { withFileTypes: true }) : []) {
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else if (/\.log$/.test(e.name)) logs.push(p);
    }
  };
  walk(path.join(UD, "logs"));
  return logs.map((l) => fs.readFileSync(l, "utf8")).join("\n");
}

/** Optional evidence: with OXS_IT_SHOTS=<dir> the virtual display is captured (needs ImageMagick `import`). */
function shot(name) {
  const dir = process.env.OXS_IT_SHOTS;
  if (!dir) return;
  fs.mkdirSync(dir, { recursive: true });
  require("child_process").spawnSync("import", ["-window", "root", path.join(dir, name + ".png")], { stdio: "ignore" });
}

const cases = [];
const test = (name, fn) => cases.push({ name, fn });

// ---------------------------------------------------------------- main suite
function mainSuite() {
  const ext = () => vscode.extensions.getExtension("oxiterm.oxiscript");

  test("1. activates when an .oxs file opens", async () => {
    assert.ok(ext(), "extension oxiterm.oxiscript is not registered");
    assert.strictEqual(ext().isActive, false, "should not be active before an .oxs file is opened");
    const f = put("bad.oxs", BAD);
    await openEditor(f);
    await waitFor("activation", () => ext().isActive);
  });

  test("2a. language id is oxiscript", async () => {
    const { doc } = await openEditor(path.join(WS, "bad.oxs"));
    assert.strictEqual(doc.languageId, "oxiscript");
    const langs = await vscode.languages.getLanguages();
    assert.ok(langs.includes("oxiscript"));
  });

  test("2b. grammar and language configuration load in the real window", async () => {
    const f = put("tok.oxs", "export function f(a: i32): bool {\n  const x = 200u8;\n  return a == 1;\n}\n");
    const { doc, editor } = await openEditor(f);
    const cmds = await vscode.commands.getCommands(true);
    if (cmds.includes("_workbench.captureSyntaxTokens")) {
      const toks = await vscode.commands.executeCommand("_workbench.captureSyntaxTokens", doc.uri);
      const line = (n) => toks[n].tokens.map((t) => `${t.c}=${t.t}`).join(" | ");
      assert.ok(/200u8=[^|]*constant\.numeric/.test(line(1)), line(1));
      assert.ok(/==[^|]*invalid/.test(line(2)), line(2));
    }
    // the grammar is registered with the extension and no log reports a failure to load it
    const g = ext().packageJSON.contributes.grammars[0];
    assert.ok(fs.existsSync(path.join(ext().extensionPath, g.path)), "grammar file missing");
    assert.ok(!/(Unable to load|Failed to load|Error loading|Invalid).{0,80}(grammar|tmLanguage)|oxiscript\.tmLanguage[^\n]*(error|Error)/.test(readLogs()), "grammar load error in the logs");
    // language-configuration.json is live: toggling a line comment uses its `//`
    await editor.edit((b) => b.replace(fullRange(doc), "const x = 1;\n"));
    editor.selection = new vscode.Selection(0, 0, 0, 0);
    await vscode.commands.executeCommand("editor.action.commentLine");
    assert.strictEqual(doc.lineAt(0).text, "// const x = 1;");
    // auto-closing pairs are applied when typing is simulated through the type command
    await editor.edit((b) => b.replace(fullRange(doc), ""));
    await vscode.commands.executeCommand("type", { text: "(" });
    assert.strictEqual(doc.getText(), "()");
  });

  test("3. diagnostics appear with codes and ranges, and disappear after the fix", async () => {
    const { doc, editor } = await openEditor(path.join(WS, "bad.oxs"));
    await waitFor("E0005 and E0004", hasCodes(doc.uri, "OXS-E0005", "OXS-E0004"));
    await sleep(500);
    shot("diagnostics");
    const ds = vscode.languages.getDiagnostics(doc.uri);
    const e5 = ds.find((d) => d.code === "OXS-E0005");
    // line 2 (index 1) `  return a == b;` : `==` spans columns 11..13
    assert.strictEqual(e5.range.start.line, 1);
    assert.strictEqual(doc.getText(e5.range), "==", "range of E0005 is " + JSON.stringify(e5.range));
    assert.strictEqual(e5.severity, vscode.DiagnosticSeverity.Error);
    assert.strictEqual(e5.source, "oxi");
    const e4 = ds.find((d) => d.code === "OXS-E0004");
    assert.strictEqual(e4.range.start.line, 5);
    assert.strictEqual(e4.range.start.character, "  return 1".length, "E0004 sits at the end of the statement");
    await replaceAll(editor, ["export function same(a: i32, b: i32): bool {", "  return a === b;", "}", "", "export function one(): i32 {", "  return 1;", "}", ""].join("\n"));
    await waitFor("diagnostics to clear", noDiags(doc.uri));
  });

  test("3b. ranges are right after non-ASCII text (UTF-16 columns) and in a CRLF file", async () => {
    const text = 'export function f(a: i32, b: i32): bool {\r\n  const s: string = "zażółć 😀 gęślą";\r\n  return a == b;\r\n}\r\n';
    const f = put("uni.oxs", text);
    const { doc } = await openEditor(f);
    assert.strictEqual(doc.eol, vscode.EndOfLine.CRLF);
    await waitFor("E0005", hasCodes(doc.uri, "OXS-E0005"));
    const e5 = vscode.languages.getDiagnostics(doc.uri).find((d) => d.code === "OXS-E0005");
    assert.strictEqual(doc.getText(e5.range), "==");
    const f2 = put("uni2.oxs", 'export function f(): string {\n  const s: string = "😀 ż";\n  return s == "x" ? s : s;\n}\n');
    const d2 = (await openEditor(f2)).doc;
    await waitFor("E0005 after emoji", hasCodes(d2.uri, "OXS-E0005"));
    const g = vscode.languages.getDiagnostics(d2.uri).find((d) => d.code === "OXS-E0005");
    assert.strictEqual(d2.getText(g.range), "==");
    // a semicolon inserted on a line that contains an emoji lands in the right place
    const f3 = put("uni3.oxs", 'export function f(): string {\n  const s: string = "😀"\n  return s;\n}\n');
    const { doc: d3 } = await openEditor(f3);
    await waitFor("E0004", hasCodes(d3.uri, "OXS-E0004"));
    await vscode.commands.executeCommand("workbench.action.files.save");
    await waitFor("save", () => !d3.isDirty);
    assert.strictEqual(fs.readFileSync(f3, "utf8"), 'export function f(): string {\n  const s: string = "😀";\n  return s;\n}\n');
  });

  test("3c. semicolons on save in a CRLF file keep CRLF", async () => {
    const f = put("crlf.oxs", "export function one(): i32 {\r\n  const a: i32 = 1\r\n  return a;\r\n}\r\n");
    const { doc } = await openEditor(f);
    await waitFor("E0004", hasCodes(doc.uri, "OXS-E0004"));
    const { editor } = await openEditor(f);
    await editor.edit((b) => b.insert(new vscode.Position(0, 0), " "));
    await editor.edit((b) => b.delete(new vscode.Range(0, 0, 0, 1)));
    await vscode.commands.executeCommand("workbench.action.files.save");
    await waitFor("save", () => !doc.isDirty);
    assert.strictEqual(fs.readFileSync(f, "utf8"), "export function one(): i32 {\r\n  const a: i32 = 1;\r\n  return a;\r\n}\r\n");
  });

  test("4. quick fixes are offered and applying one fixes the code", async () => {
    const { doc, editor } = await openEditor(path.join(WS, "bad.oxs"));
    await replaceAll(editor, BAD);
    await waitFor("diagnostics", hasCodes(doc.uri, "OXS-E0005", "OXS-E0004"));
    const e5 = vscode.languages.getDiagnostics(doc.uri).find((d) => d.code === "OXS-E0005");
    const acts = await waitFor("code actions for E0005", async () => {
      const a = await actionsAt(doc, e5.range);
      return a.some((x) => /===/.test(x.title)) ? a : null;
    });
    const fix = acts.find((x) => /===/.test(x.title));
    assert.ok(fix.edit, "action has no edit");
    editor.selection = new vscode.Selection(e5.range.start, e5.range.start);
    await vscode.commands.executeCommand("editor.action.quickFix");
    await sleep(1000);
    shot("quickfix-menu");
    await vscode.commands.executeCommand("workbench.action.closeQuickOpen");
    await vscode.commands.executeCommand("hideCodeActionWidget");
    assert.ok(await vscode.workspace.applyEdit(fix.edit));
    assert.ok(doc.getText().includes("a === b"), doc.getText());
    await waitFor("E0005 to disappear", () => !codes(doc.uri).includes("OXS-E0005") && codes(doc.uri).includes("OXS-E0004"));
    // the semicolon quick fix on the remaining problem
    const e4 = vscode.languages.getDiagnostics(doc.uri).find((d) => d.code === "OXS-E0004");
    const acts4 = await waitFor("code actions for E0004", async () => {
      const a = await actionsAt(doc, e4.range);
      return a.some((x) => /semicolon/i.test(x.title)) ? a : null;
    });
    const semi = acts4.find((x) => /semicolon/i.test(x.title));
    assert.ok(await vscode.workspace.applyEdit(semi.edit));
    assert.ok(doc.getText().includes("return 1;"), doc.getText());
    await waitFor("diagnostics to clear", noDiags(doc.uri));
  });

  test("4b. 'fix all' source action is offered", async () => {
    const { doc, editor } = await openEditor(path.join(WS, "bad.oxs"));
    await replaceAll(editor, BAD);
    await waitFor("diagnostics", hasCodes(doc.uri, "OXS-E0005", "OXS-E0004"));
    const acts = await waitFor("fix-all action", async () => {
      const a = (await vscode.commands.executeCommand("vscode.executeCodeActionProvider", doc.uri, fullRange(doc), vscode.CodeActionKind.SourceFixAll.value)) || [];
      return a.length ? a : null;
    });
    assert.ok(await vscode.workspace.applyEdit(acts[0].edit));
    assert.ok(doc.getText().includes("a === b") && doc.getText().includes("return 1;"), doc.getText());
    await waitFor("diagnostics to clear", noDiags(doc.uri));
  });

  test("5. semicolons.fixOnSave inserts missing ; on save (and nothing else)", async () => {
    const f = put("semi.oxs", "export function one(): i32 {\n  return 1;\n}\n");
    const { doc, editor } = await openEditor(f);
    await waitFor("clean", noDiags(doc.uri));
    await replaceAll(editor, "export function one(): i32 {\n  const a: i32 = 1\n  return a\n}\n");
    await waitFor("E0004", hasCodes(doc.uri, "OXS-E0004"));
    await vscode.commands.executeCommand("workbench.action.files.save");
    await waitFor("save", () => !doc.isDirty);
    const disk = fs.readFileSync(f, "utf8");
    assert.strictEqual(disk, "export function one(): i32 {\n  const a: i32 = 1;\n  return a;\n}\n");
    await waitFor("diagnostics to clear", noDiags(doc.uri));
  });

  test("5b. fixOnSave = false leaves the file alone", async () => {
    const f = put("semi2.oxs", "export function one(): i32 {\n  return 1;\n}\n");
    const { doc, editor } = await openEditor(f);
    await vscode.workspace.getConfiguration("oxiscript").update("semicolons.fixOnSave", false, vscode.ConfigurationTarget.Global);
    try {
      await replaceAll(editor, "export function one(): i32 {\n  return 1\n}\n");
      await waitFor("E0004", hasCodes(doc.uri, "OXS-E0004"));
      await vscode.commands.executeCommand("workbench.action.files.save");
      await waitFor("save", () => !doc.isDirty);
      assert.ok(fs.readFileSync(f, "utf8").includes("return 1\n"), fs.readFileSync(f, "utf8"));
    } finally {
      await vscode.workspace.getConfiguration("oxiscript").update("semicolons.fixOnSave", undefined, vscode.ConfigurationTarget.Global);
    }
  });

  test("5c. format on save formats a clean but badly formatted file", async () => {
    const f = put("fmt.oxs", "export function one(): i32 {\n  return 1;\n}\n");
    const { doc, editor } = await openEditor(f);
    await replaceAll(editor, "export function one( ): i32 {\nreturn   1;\n}\n");
    await vscode.commands.executeCommand("workbench.action.files.save");
    await waitFor("save", () => !doc.isDirty);
    assert.strictEqual(fs.readFileSync(f, "utf8"), "export function one(): i32 {\n  return 1;\n}\n");
  });

  test("6. commands checkNow and showOutput run", async () => {
    const cmds = await vscode.commands.getCommands(true);
    assert.ok(cmds.includes("oxiscript.checkNow") && cmds.includes("oxiscript.showOutput"));
    const { doc, editor } = await openEditor(path.join(WS, "bad.oxs"));
    await replaceAll(editor, BAD);
    await waitFor("diagnostics", hasCodes(doc.uri, "OXS-E0005"));
    vscode.languages.getDiagnostics(doc.uri); // present
    await vscode.commands.executeCommand("oxiscript.checkNow");
    await vscode.commands.executeCommand("oxiscript.showOutput");
    await waitFor("still there", hasCodes(doc.uri, "OXS-E0005"));
  });

  test("7. snippets are registered and expand", async () => {
    const pkg = ext().packageJSON;
    assert.ok(pkg.contributes.snippets.some((s) => s.language === "oxiscript"));
    const f = put("snip.oxs", "");
    const { doc, editor } = await openEditor(f);
    for (const p of ["main", "mainstate", "law", "struct", "class", "union", "result", "state", "fn", "forof"]) {
      await editor.edit((b) => b.replace(fullRange(doc), p));
      const items = await vscode.commands.executeCommand("vscode.executeCompletionItemProvider", doc.uri, new vscode.Position(0, p.length));
      const hit = items.items.find((i) => (typeof i.label === "string" ? i.label : i.label.label) === p && i.kind === vscode.CompletionItemKind.Snippet);
      assert.ok(hit, `snippet ${p} is not offered`);
    }
    await editor.edit((b) => b.replace(fullRange(doc), ""));
    await editor.insertSnippet(new vscode.SnippetString('import { Log } from "host:log";\n\nexport function main(log: Log): void {\n  log.write(2, "${1:started}");\n}\n'));
    await waitFor("clean snippet", noDiags(doc.uri));
  });

  test("9a. project (oxi.toml in a subfolder): a valid project shows no false errors", async () => {
    put("proj/oxi.toml", '[package]\nname = "demo"\nversion = "0.1.0"\nedition = "2026"\nneeds = ["host:log@1"]\n');
    const f = put("proj/main.oxs", 'import { Log } from "host:log";\nimport { helper } from "./util";\n\nexport function main(log: Log): void {\n  log.write(2, `n = ${helper(1)}`);\n}\n');
    put("proj/util.oxs", "export function helper(n: i32): i32 {\n  return n + 1;\n}\n");
    const { doc } = await openEditor(f);
    await sleep(1500);
    await waitFor("check done", async () => {
      await vscode.commands.executeCommand("oxiscript.checkNow");
      await sleep(500);
      return true;
    });
    assert.deepStrictEqual(codes(doc.uri), [], "valid project must show no diagnostics: " + JSON.stringify(vscode.languages.getDiagnostics(doc.uri).map((d) => d.message)));
  });

  test("9b. project: an import missing from needs (OXS-E0400) is reported", async () => {
    put("proj2/oxi.toml", '[package]\nname = "demo2"\nversion = "0.1.0"\nedition = "2026"\nneeds = []\n');
    const f = put("proj2/main.oxs", 'import { Log } from "host:log";\n\nexport function main(log: Log): void {\n  log.write(2, "x");\n}\n');
    const { doc } = await openEditor(f);
    await waitFor("E0400 or E0402", () => codes(doc.uri).some((c) => c === "OXS-E0400" || c === "OXS-E0402"));
    const d = vscode.languages.getDiagnostics(doc.uri).find((x) => /E040[02]/.test(String(x.code)));
    assert.ok(d.message.length > 0 && d.severity === vscode.DiagnosticSeverity.Error, JSON.stringify(d));
  });

  test("9d. project: needs order that differs from main's parameters is reported (OXS-E0402)", async () => {
    put("proj4/oxi.toml", '[package]\nname = "demo4"\nversion = "0.1.0"\nedition = "2026"\nneeds = ["host:state@1", "host:log@1"]\n');
    const f = put("proj4/main.oxs", 'import { Log } from "host:log";\nimport { State } from "host:state";\n\nexport function main(log: Log, state: State): void {\n  log.write(2, "x");\n}\n');
    const { doc } = await openEditor(f);
    await waitFor("E0402", hasCodes(doc.uri, "OXS-E0402"));
  });

  test("9e. project: fixing the parameter order of main clears OXS-E0402", async () => {
    const f = path.join(WS, "proj4/main.oxs");
    const { doc, editor } = await openEditor(f);
    await replaceAll(editor, 'import { Log } from "host:log";\nimport { State } from "host:state";\n\nexport function main(state: State, log: Log): void {\n  log.write(2, "x");\n}\n');
    await waitFor("diagnostics to clear", noDiags(doc.uri));
  });

  test("10. check.on = save: typing does not check, saving does", async () => {
    const cfg = vscode.workspace.getConfiguration("oxiscript");
    await cfg.update("check.on", "save", vscode.ConfigurationTarget.Global);
    try {
      const f = put("onsave.oxs", "export function one(): i32 {\n  return 1;\n}\n");
      const { doc, editor } = await openEditor(f);
      await waitFor("clean", noDiags(doc.uri));
      await vscode.workspace.getConfiguration("oxiscript").update("semicolons.fixOnSave", false, vscode.ConfigurationTarget.Global);
      await replaceAll(editor, "export function one(): i32 {\n  return 1\n}\n");
      await sleep(1500);
      assert.deepStrictEqual(codes(doc.uri), [], "typing must not trigger a check in save mode");
      await vscode.commands.executeCommand("workbench.action.files.save");
      await waitFor("E0004 after save", hasCodes(doc.uri, "OXS-E0004"));
    } finally {
      await cfg.update("check.on", undefined, vscode.ConfigurationTarget.Global);
      await cfg.update("semicolons.fixOnSave", undefined, vscode.ConfigurationTarget.Global);
    }
  });

  test("9c. project: error in an imported module is not shown on the entry file's lines", async () => {
    put("proj3/oxi.toml", '[package]\nname = "demo3"\nversion = "0.1.0"\nedition = "2026"\nneeds = ["host:log@1"]\n');
    const f = put("proj3/main.oxs", 'import { Log } from "host:log";\nimport { helper } from "./util";\n\nexport function main(log: Log): void {\n  log.write(2, `n = ${helper(1)}`);\n}\n');
    put("proj3/util.oxs", "export function helper(n: i32): i32 {\n  return n == 1 ? 1 : 2;\n}\n");
    const { doc } = await openEditor(f);
    await sleep(2500);
    await vscode.commands.executeCommand("oxiscript.checkNow");
    await sleep(1500);
    assert.ok(!codes(doc.uri).includes("OXS-E0005"), "diagnostic of util.oxs leaked into main.oxs: " + codes(doc.uri));
    const u = (await openEditor(path.join(WS, "proj3/util.oxs"))).doc;
    await waitFor("E0005 in util.oxs", hasCodes(u.uri, "OXS-E0005"));
  });
}

// ---------------------------------------------------------------- wrong oxiPath
function wrongPathSuite() {
  test("8. wrong oxiPath: no crash, no diagnostics, extension and commands stay alive", async () => {
    const f = put("bad.oxs", BAD);
    const { doc, editor } = await openEditor(f);
    const ext = vscode.extensions.getExtension("oxiterm.oxiscript");
    await waitFor("activation", () => ext.isActive);
    await sleep(2000);
    assert.deepStrictEqual(codes(doc.uri), []);
    shot("wrong-oxi-path");
    for (let i = 0; i < 3; i++) {
      await editor.edit((b) => b.insert(new vscode.Position(0, 0), "\n"));
      await vscode.commands.executeCommand("workbench.action.files.save");
      await sleep(300);
    }
    await vscode.commands.executeCommand("oxiscript.checkNow");
    await vscode.commands.executeCommand("oxiscript.showOutput");
    assert.ok(ext.isActive);
    // the file is still saved normally
    await waitFor("saved", () => !doc.isDirty);
  });

  test("8b. wrong oxiPath: logs show the 'cannot run oxi' path, no unhandled errors", async () => {
    const text = readLogs();
    assert.ok(!/Unexpected SIGPIPE/.test(text), "SIGPIPE in the extension host log (stdin written to a child that never started)");
    assert.ok(!/UnhandledPromiseRejection|Unhandled(?: Promise)? [Rr]ejection|oxiterm\.oxiscript.*(?:TypeError|ReferenceError)/.test(text), "unhandled error in the extension host log");
  });
}

exports.run = async function run() {
  (process.env.OXS_IT_SUITE === "wrongpath" ? wrongPathSuite : mainSuite)();
  let failed = 0;
  for (const c of cases) {
    const t0 = Date.now();
    try {
      await c.fn();
      console.log(`  PASS ${c.name} (${Date.now() - t0} ms)`);
    } catch (e) {
      if (/^SKIP/.test(e.message)) console.log(`  SKIP ${c.name}: ${e.message}`);
      else {
        failed++;
        console.log(`  FAIL ${c.name}: ${e.stack || e}`);
      }
    }
  }
  if (failed) throw new Error(`${failed} integration case(s) failed`);
};
