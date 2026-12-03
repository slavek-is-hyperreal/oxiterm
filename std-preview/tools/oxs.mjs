// Helpers shared by the generators of the std-preview differential tests.
// Each generator runs the ORIGINAL library under node on generated inputs, and writes
// (1) test_main.oxs: the inputs as literals plus a driver that prints one line per case, and
// (2) tests/expected.txt: the lines the original produced. Output is deterministic (seeded PRNG).

import { writeFileSync } from "node:fs";

// OxiScript string literal for any JS string (code points above U+FFFF allowed).
export function str(s) {
  let out = '"';
  for (const ch of s) {
    const cp = ch.codePointAt(0);
    if (ch === '"' || ch === "\\" || ch === "$" || ch === "`") out += "\\" + ch;
    else if (cp >= 0x20 && cp < 0x7f) out += ch;
    else out += "\\u{" + cp.toString(16) + "}";
  }
  return out + '"';
}

export function strArray(a) {
  return "[" + a.map(str).join(", ") + "]";
}

// xorshift32, deterministic
export function rng(seed) {
  let s = seed >>> 0 || 1;
  const next = () => {
    s ^= s << 13; s >>>= 0;
    s ^= s >>> 17;
    s ^= s << 5; s >>>= 0;
    return s;
  };
  return {
    next,
    int: (n) => next() % n,
    pick: (a) => a[next() % a.length],
  };
}

export function write(path, text) {
  writeFileSync(path, text);
}

// host:log keeps about 900 lines per run, so large generated tests print "name count checksum"
// per group instead of every case. The checksum runs over the UTF-8 bytes of the group's lines
// joined with "\n"; `--verbose` on a generator prints every line (a debugging aid).
export function lineSum(lines) {
  let h = 0;
  for (const b of Buffer.from(lines.join("\n"))) h = (Math.imul(h, 31) + b) >>> 0;
  return h;
}

// OxiScript source of the accumulator used by the generated drivers (needs `import { Log } ...`).
export const ACC_OXS = `class Acc {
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
`;
