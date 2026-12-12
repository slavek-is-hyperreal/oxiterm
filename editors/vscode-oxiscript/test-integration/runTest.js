"use strict";
// Launches a REAL VS Code (Electron) with this extension loaded and runs test-integration/suite.js inside it.
// Must run under a virtual display: `xvfb-run -a npm run test:integration`.
// Env: OXI_BIN (required, path to the `oxi` executable), VSCODE_ELECTRON (Electron binary of the installed VS Code,
// default: the `code` binary next to the `code` command on PATH), OXS_IT_ROOT (scratch directory, default: a new dir in the temp dir).
const fs = require("fs");
const os = require("os");
const path = require("path");
const { runTests } = require("@vscode/test-electron");

function findElectron() {
  if (process.env.VSCODE_ELECTRON) return process.env.VSCODE_ELECTRON;
  for (const d of (process.env.PATH || "").split(path.delimiter)) {
    const c = path.join(d, "code");
    try {
      const real = fs.realpathSync(c); // .../bin/code -> the install dir
      const electron = path.join(path.dirname(path.dirname(real)), "code");
      if (fs.existsSync(electron)) return electron;
    } catch {
      // next
    }
  }
  throw new Error("set VSCODE_ELECTRON to the VS Code Electron binary");
}

function write(file, text) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
}

async function one(name, root, settings) {
  const ud = path.join(root, name, "ud");
  const ext = path.join(root, name, "ext");
  const ws = path.join(root, name, "ws");
  fs.mkdirSync(ext, { recursive: true });
  write(
    path.join(ud, "User", "settings.json"),
    JSON.stringify({
      "update.mode": "none",
      "telemetry.telemetryLevel": "off",
      "extensions.autoUpdate": false,
      "workbench.startupEditor": "none",
      "security.workspace.trust.enabled": false,
      "files.autoSave": "off",
      ...settings,
    }),
  );
  fs.mkdirSync(ws, { recursive: true });
  const env = { ...process.env, OXS_IT_SUITE: name, OXS_IT_WS: ws, OXS_IT_UD: ud };
  delete env.ELECTRON_RUN_AS_NODE;
  await runTests({
    vscodeExecutablePath: findElectron(),
    extensionDevelopmentPath: path.resolve(__dirname, ".."),
    extensionTestsPath: path.resolve(__dirname, "suite.js"),
    extensionTestsEnv: env,
    launchArgs: [
      ws,
      "--user-data-dir", ud,
      "--extensions-dir", ext,
      "--disable-extensions",
      "--disable-gpu",
      "--no-sandbox",
      "--disable-workspace-trust",
      "--skip-welcome",
      "--skip-release-notes",
    ],
  });
}

async function main() {
  const oxi = process.env.OXI_BIN;
  if (!oxi || !path.isAbsolute(oxi)) throw new Error("set OXI_BIN to the absolute path of the oxi executable");
  const root = process.env.OXS_IT_ROOT || fs.mkdtempSync(path.join(os.tmpdir(), "oxs-it-"));
  console.log("integration scratch:", root);
  let failed = 0;
  for (const [name, settings] of [["main", { "oxiscript.oxiPath": oxi }], ["wrongpath", { "oxiscript.oxiPath": path.join(root, "no-such-oxi") }]]) {
    try {
      await one(name, root, settings);
    } catch (e) {
      failed++;
      console.error(`suite ${name} failed: ${e.message}`);
    }
  }
  if (failed) throw new Error(`${failed} suite(s) failed`);
}

main().then(
  () => process.exit(0),
  (e) => {
    console.error(e);
    process.exit(1);
  },
);
