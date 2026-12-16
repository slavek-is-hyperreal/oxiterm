// The last release tag is the most recent one by creation date, not the highest by version sort:
// the owner chose 0.0.8 after 0.0.76 (VERSIONING.md), which `--sort=-v:refname` would order below it.
// Run: node --test scripts/test/version_tag_order.mjs
import test from "node:test";
import assert from "node:assert";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const SCRIPT = path.join(here, "..", "oxiscript-version.sh");

test("tags 0.0.76 then 0.0.8: the script counts from 0.0.8", () => {
  const d = fs.mkdtempSync(path.join(process.env.TMPDIR || os.tmpdir(), "oxi-ver-"));
  const git = (env, ...a) => execFileSync("git", a, { cwd: d, stdio: "pipe", env: { ...process.env, ...env } });
  fs.mkdirSync(path.join(d, "scripts"));
  fs.copyFileSync(SCRIPT, path.join(d, "scripts", "oxiscript-version.sh"));
  fs.mkdirSync(path.join(d, "oxiscript", "oxiscript-x", "src"), { recursive: true });
  git({}, "init", "-q");
  git({}, "config", "user.email", "t@example.invalid");
  git({}, "config", "user.name", "t");
  const src = path.join(d, "oxiscript", "oxiscript-x", "src", "a.rs");
  fs.writeFileSync(src, "a\n");
  git({}, "add", "-A");
  git({}, "commit", "-qm", "init");
  git({ GIT_COMMITTER_DATE: "2026-12-12T12:00:00Z" }, "tag", "-a", "oxiscript-v0.0.76", "-m", "carry=0");
  fs.writeFileSync(src, Array.from({ length: 10 }, (_, i) => String(i)).join("\n") + "\n");
  git({}, "commit", "-qam", "release 0.0.8");
  git({ GIT_COMMITTER_DATE: "2026-12-15T12:00:00Z" }, "tag", "-a", "oxiscript-v0.0.8", "-m", "carry=0\nowner-release=test");
  fs.writeFileSync(src, "b\n");
  git({}, "commit", "-qam", "after");
  const r = spawnSync("bash", ["scripts/oxiscript-version.sh", "--owner-release", "x"], { cwd: d, encoding: "utf8" });
  assert.strictEqual(r.status, 0, r.stderr);
  assert.match(r.stderr, /since oxiscript-v0\.0\.8:/, r.stderr);
  assert.strictEqual(r.stdout.trim(), "0.0.9");
});
