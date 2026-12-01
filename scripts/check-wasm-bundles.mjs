// Fails when a committed WebAssembly file is not a valid module (2026-12-01: a text replacement over
// the repository corrupted both web bundles and nothing noticed before CI's wasm-opt step).
// Usage: node scripts/check-wasm-bundles.mjs
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';

const files = execFileSync('git', ['ls-files', '*.wasm'], { encoding: 'utf8' }).split('\n').filter(Boolean);
let bad = 0;
for (const f of files) {
  if (!WebAssembly.validate(readFileSync(f))) { console.error(`invalid wasm: ${f}`); bad++; }
}
if (bad) process.exit(1);
console.log(`wasm bundles: ok (${files.length} files)`);
