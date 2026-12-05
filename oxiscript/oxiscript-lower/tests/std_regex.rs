//! End-to-end tests, hostile-input tests, linearity checks, and differential
//! verification against the `regex` crate for `std/regex`.
#![allow(clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use common::{run_log, Prog};
use oxiscript_runtime::{Limits, Value};
use regex::Regex as RustRegex;

fn ox_str(s: &str) -> Value {
    Value::Str(s.to_string())
}

fn last_line(p: &Prog) -> String {
    p.env
        .sink
        .lines()
        .last()
        .map(|l| l.msg.clone())
        .unwrap_or_default()
}

#[test]
fn regex_core_api_and_syntax() {
    let src = r#"
import { Log } from "host:log";
import { Map, Set } from "std/collections";
import { Regex, Match, compile, compileWith, regexOptions, escape } from "std/regex";

export function main(log: Log): void {
  // Basic compile, isMatch, find, findAt
  const r1 = Regex.compile("\\d{4}-\\d{2}-\\d{2}");
  switch (r1.kind) {
    case "ok": {
      const re = r1.value;
      log.write(2, `match1=${re.isMatch("date: 2026-12-04!")}`);
      log.write(2, `match2=${re.isMatch("no date")}`);
      const m = re.find("a 2025-01-02 b 2026-03-04");
      if (m !== null) {
        log.write(2, `find=${m.start}..${m.end}:${m.slice("a 2025-01-02 b 2026-03-04")}`);
      }
      const m2 = re.findAt("a 2025-01-02 b 2026-03-04", 12);
      if (m2 !== null) {
        log.write(2, `findAt=${m2.start}..${m2.end}`);
      }
      const all = re.findAll("2025-01-02 and 2026-03-04");
      log.write(2, `all=${all.length}:${all[0].start}-${all[0].end},${all[1].start}-${all[1].end}`);
    }
    case "err":
      log.write(2, `err=${r1.error.toString()}`);
  }

  // Named and numbered captures, replace, replaceAll, replaceAllWith
  const r2 = compile("(?P<year>\\d{4})-(?<month>\\d{2})-(\\d{2})");
  switch (r2.kind) {
    case "ok": {
      const re = r2.value;
      const text = "start 2026-12-04 mid 2027-01-05 end";
      const caps = re.captures(text);
      if (caps !== null) {
        log.write(
          2,
          `caps=${caps.len()}|0=${caps.get(0) ?? ""}|y=${caps.named("year") ?? ""}|m=${caps.named("month") ?? ""}|d=${caps.get(3) ?? ""}`
        );
      }
      log.write(2, `rep1=${re.replace("on 2026-12-04 and 2027-01-05", "$3/$month/$year")}`);
      log.write(2, `repAll=${re.replaceAll("on 2026-12-04 and 2027-01-05", "[$0->${month}]$$")}`);
      const cbOut = re.replaceAllWith("2026-12-04 & 2027-01-05", (c): string => {
        return `${c.named("year") ?? ""}_${c.get(3) ?? ""}`;
      });
      log.write(2, `repCb=${cbOut}`);
      const names = re.captureNames();
      log.write(2, `names=${names.length},${names[0] ?? "null"},${names[1] ?? ""},${names[2] ?? ""},${names[3] ?? "anon"}`);
    }
    case "err":
      log.write(2, `err2=${r2.error.toString()}`);
  }

  // Flags (i, m, s, U) and inline flags
  const rFlags = compileWith("^hello.world$", regexOptions(true, true, true, false));
  switch (rFlags.kind) {
    case "ok": {
      const re = rFlags.value;
      log.write(2, `flags=${re.isMatch("foo\nHELLO\nWORLD\nbar")}`);
    }
    case "err":
      log.write(2, "errFlags");
  }

  // Split & splitN
  const rSep = compile("[,;]\\s*");
  switch (rSep.kind) {
    case "ok": {
      const re = rSep.value;
      const parts = re.split("a, b;  c,");
      log.write(2, `split=${parts.length}|${parts[0]}|${parts[1]}|${parts[2]}|${parts[3]}`);
      const parts2 = re.splitN("a, b; c, d", 2);
      log.write(2, `splitN=${parts2.length}|${parts2[0]}|${parts2[1]}`);
    }
    case "err":
      log.write(2, "errSep");
  }

  // UTF-8 code points, multi-byte boundaries, and mid-codepoint safety
  const rUtf8 = compile("([^a])(.)");
  switch (rUtf8.kind) {
    case "ok": {
      const re = rUtf8.value;
      const u = "a€😀b";
      const c = re.captures(u);
      if (c !== null) {
        const s0 = c.span(0);
        const s1 = c.span(1);
        const s2 = c.span(2);
        if (s0 !== null && s1 !== null && s2 !== null) {
          log.write(2, `utf8=${s0.start}..${s0.end}|${s1.start}..${s1.end}=${c.get(1) ?? ""}|${s2.start}..${s2.end}=${c.get(2) ?? ""}`);
        }
      }
      // Byte offsets 2 and 3 are inside '€' (bytes 1..4): must safely return null/false, never trap.
      log.write(2, `mid=${re.isMatchAt(u, 2)},${re.findAt(u, 3) === null},${re.capturesAt(u, -1) === null},${re.findAt(u, 99) === null}`);
    }
    case "err":
      log.write(2, "errUtf8");
  }

  // Match HashEq in Map/Set + escape() + {0} group numbering + findAt at byteLength
  const m1: Match = { start: 1, end: 4 };
  const m2: Match = { start: 1, end: 4 };
  const set = new Set<Match>();
  set.add(m1);
  set.add(m2);
  const map = new Map<Match, string>();
  map.set(m1, "ok");
  log.write(2, `coll=${set.size()},${map.get(m2) ?? ""},${escape("(a+b)*[1]?")}`);

  const rZero = compile("(a){0}(b)");
  switch (rZero.kind) {
    case "ok": {
      const cZero = rZero.value.captures("b");
      if (cZero !== null) {
        log.write(2, `zero=${cZero.len()}|${cZero.get(1) ?? "_"}|${cZero.get(2) ?? "_"}`);
      }
    }
    case "err":
      log.write(2, "errZero");
  }

  const rEnd = compile("(?m)^|$");
  switch (rEnd.kind) {
    case "ok": {
      const mEnd = rEnd.value.findAt("abc", 3);
      const mLine = rEnd.value.findAt("a\nb", 2);
      log.write(
        2,
        `edgeAt=${mEnd !== null ? `${mEnd.start}..${mEnd.end}` : "null"},${mLine !== null ? `${mLine.start}..${mLine.end}` : "null"}`
      );
    }
    case "err":
      log.write(2, "errEnd");
  }
}
"#;
    run_log(
        src,
        &[
            "match1=true",
            "match2=false",
            "find=2..12:2025-01-02",
            "findAt=15..25",
            "all=2:0-10,15-25",
            "caps=4|0=2026-12-04|y=2026|m=12|d=04",
            "rep1=on 04/12/2026 and 2027-01-05",
            "repAll=on [2026-12-04->12]$ and [2027-01-05->01]$",
            "repCb=2026_04 & 2027_05",
            "names=4,null,year,month,anon",
            "flags=true",
            "split=4|a|b|c|",
            "splitN=2|a|b; c, d",
            "utf8=1..8|1..4=€|4..8=😀",
            "mid=false,true,true,true",
            "coll=1,ok,\\(a\\+b\\)\\*\\[1\\]\\?",
            "zero=3|_|b",
            "edgeAt=3..3,2..2",
        ],
    );
}

#[test]
fn regex_errors_unsupported_and_syntax() {
    let src = r#"
import { Log } from "host:log";
import { Regex } from "std/regex";

function checkErr(pat: string, needle: string): bool {
  const r = Regex.compile(pat);
  switch (r.kind) {
    case "ok":
      return false;
    case "err":
      return r.error.message.includes(needle);
  }
}

export function main(log: Log): void {
  // Unsupported features: backreferences, lookaround, \p{...}
  log.write(2, `backref=${checkErr("(a)\\1", "backreference")},${checkErr("\\2", "backreference")},${checkErr("\\0", "backreference")}`);
  log.write(2, `look=${checkErr("a(?=b)", "look-around")},${checkErr("a(?!b)", "look-around")},${checkErr("(?<=a)b", "look-around")},${checkErr("(?<!a)b", "look-around")}`);
  log.write(2, `unicode_prop=${checkErr("\\p{L}", "Unicode")},${checkErr("[\\P{Nd}]", "Unicode")}`);

  // Syntax errors
  log.write(2, `syntax=${checkErr("(", "unclosed")},${checkErr(")", "unexpected")},${checkErr("[a-z", "unclosed")},${checkErr("[z-a]", "range")},${checkErr("[a-\\d]", "range")},${checkErr("a{5,2}", "min > max")},${checkErr("a**", "nested quantifier")},${checkErr("*a", "missing expression")},${checkErr("(?<x>a)(?<x>b)", "duplicate")},${checkErr("(?<>a)", "empty")},${checkErr("(?z)a", "flag")},${checkErr("\\", "incomplete")},${checkErr("\\xZZ", "hex")},${checkErr("\\uD800", "scalar")}`);
}
"#;
    run_log(
        src,
        &[
            "backref=true,true,true",
            "look=true,true,true,true",
            "unicode_prop=true,true",
            "syntax=true,true,true,true,true,true,true,true,true,true,true,true,true,true",
        ],
    );
}

#[test]
fn regex_limits_and_hostile_bounds() {
    let src = r#"
import { Log } from "host:log";
import { repeat } from "std/string";
import { Regex, MAX_PATTERN_BYTES, MAX_REPEAT_COUNT, MAX_NESTING_DEPTH, MAX_CAPTURE_GROUPS } from "std/regex";

function checkErr(pat: string, needle: string): bool {
  const r = Regex.compile(pat);
  switch (r.kind) {
    case "ok":
      return false;
    case "err":
      return r.error.message.includes(needle);
  }
}

export function main(log: Log): void {
  // Pattern byte length limit
  const longPat = repeat("a", MAX_PATTERN_BYTES + 1);
  log.write(2, `limit_bytes=${checkErr(longPat, "exceeds limit")}`);

  // Repeat count & NFA state bomb limits
  log.write(2, `limit_rep=${checkErr(`a{${MAX_REPEAT_COUNT + 1}}`, "exceeds limit")}`);
  log.write(2, `limit_nfa=${checkErr("(a{50}){100}", "NFA state limit")}`);

  // Nesting depth limit
  let nested = "a";
  let d: i32 = 0;
  while (d <= MAX_NESTING_DEPTH) {
    nested = `(${nested})`;
    d++;
  }
  log.write(2, `limit_depth=${checkErr(nested, "nesting depth")}`);

  // Capture group count limit
  let manyCaps = "";
  let g: i32 = 0;
  while (g <= MAX_CAPTURE_GROUPS) {
    manyCaps += "(a)";
    g++;
  }
  log.write(2, `limit_caps=${checkErr(manyCaps, "too many capture groups")}`);
}
"#;
    run_log(
        src,
        &[
            "limit_bytes=true",
            "limit_rep=true",
            "limit_nfa=true",
            "limit_depth=true",
            "limit_caps=true",
        ],
    );
}

#[test]
fn regex_linearity_and_no_redos() {
    let src = r#"
import { Regex } from "std/regex";

function repeatA(n: i32): string {
  let s = "";
  let i: i32 = 0;
  let chunk = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"; // 50 a's
  while (i + 50 <= n) {
    s += chunk;
    i += 50;
  }
  while (i < n) {
    s += "a";
    i++;
  }
  return s;
}

@host export function bench_evil(n: i32): i32 {
  const hay = repeatA(n);
  const patterns = ["(a*)*b", "(a+)+b", "(a|a)+b", "(a|ab)*c", "([a-zA-Z]+)*!"];
  let matched: i32 = 0;
  let i: i32 = 0;
  while (i < patterns.length) {
    const r = Regex.compile(patterns[i]);
    switch (r.kind) {
      case "ok": {
        if (r.value.isMatch(hay)) {
          matched++;
        }
        if (r.value.find(hay) !== null) {
          matched++;
        }
      }
      case "err":
        return -1;
    }
    i++;
  }
  return matched;
}

@host export function bench_evil_captures(n: i32): i32 {
  const hay = repeatA(n);
  const patterns = ["(a*)*b", "(a+)+b", "(a|a)+b", "(a|ab)*c", "([a-zA-Z]+)*!"];
  let matched: i32 = 0;
  let i: i32 = 0;
  while (i < patterns.length) {
    const r = Regex.compile(patterns[i]);
    switch (r.kind) {
      case "ok": {
        if (r.value.captures(hay) !== null) {
          matched++;
        }
      }
      case "err":
        return -1;
    }
    i++;
  }
  return matched;
}
@host export function bench_single_evil(n: i32): i32 {
  const hay = repeatA(n);
  const r = Regex.compile("(a*)*b");
  switch (r.kind) {
    case "ok":
      return r.value.isMatch(hay) ? 1 : 0;
    case "err":
      return -1;
  }
}
"#;
    let mut p = Prog::from_wasm_limits(
        common::compile(src),
        Limits {
            fuel_per_call: 50_000_000,
            ..Limits::default()
        },
    );
    let measure = |p: &mut Prog, func: &str, n: i32| -> u64 {
        let res = p.call(func, &[Value::I32(n)]);
        assert_eq!(res, vec![Value::I32(0)], "evil patterns should not match");
        p.rt.last_fuel_used()
    };

    let f50 = measure(&mut p, "bench_evil", 50);
    let f100 = measure(&mut p, "bench_evil", 100);
    let f200 = measure(&mut p, "bench_evil", 200);
    assert!(
        f200 < f100 * 3,
        "fuel scaling from 100 ({f100}) to 200 ({f200}) is superlinear"
    );
    assert!(
        f200 < f50 * 6,
        "fuel scaling from 50 ({f50}) to 200 ({f200}) is superlinear"
    );

    let c50 = measure(&mut p, "bench_evil_captures", 50);
    let c100 = measure(&mut p, "bench_evil_captures", 100);
    let c200 = measure(&mut p, "bench_evil_captures", 200);
    assert!(
        c200 < c100 * 3,
        "captures fuel scaling from 100 ({c100}) to 200 ({c200}) is superlinear"
    );
    assert!(
        c200 < c50 * 6,
        "captures fuel scaling from 50 ({c50}) to 200 ({c200}) is superlinear"
    );

    // Single pathological pattern `(a*)*b` across up to 2000 'a's must scale linearly.
    let s200 = measure(&mut p, "bench_single_evil", 200);
    let s1000 = measure(&mut p, "bench_single_evil", 1000);
    let s2000 = measure(&mut p, "bench_single_evil", 2000);
    assert!(
        s2000 < s1000 * 3,
        "single-pattern fuel scaling from 1000 ({s1000}) to 2000 ({s2000}) is superlinear"
    );
    assert!(
        s2000 < s200 * 13,
        "single-pattern fuel scaling from 200 ({s200}) to 2000 ({s2000}) is superlinear"
    );
    p.finish();
}

// -----------------------------------------------------------------------------
// Differential test harness against Rust `regex::Regex`
// -----------------------------------------------------------------------------

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % (n as u64)) as usize
    }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

fn gen_atom(rng: &mut Rng) -> (String, String) {
    let lits = ['a', 'b', 'c', '0', '1', '_', ' ', '\n', '€', 'ż', '😀'];
    let perls = [
        ("\\d", "(?-u:\\d)"),
        ("\\D", "(?-u:\\D)"),
        ("\\w", "(?-u:\\w)"),
        ("\\W", "(?-u:\\W)"),
        ("\\s", "(?-u:\\s)"),
        ("\\S", "(?-u:\\S)"),
    ];
    let classes = [
        ("[a-c]", "[a-c]"),
        ("[^a]", "[^a]"),
        ("[0-9a-f]", "[0-9a-f]"),
        ("[\\d_]", "[0-9_]"),
        ("[]a]", "[]a]"),
        ("[-a]", "[-a]"),
        ("[a-]", "[a-]"),
        ("[α-ω]", "[α-ω]"),
    ];
    match rng.below(5) {
        0 => {
            let c = *rng.pick(&lits);
            let s = match c {
                '\n' => "\\n".to_string(),
                _ => c.to_string(),
            };
            (s.clone(), s)
        }
        1 => (".".to_string(), ".".to_string()),
        2 => {
            let (o, r) = *rng.pick(&perls);
            (o.to_string(), r.to_string())
        }
        3 => {
            let (o, r) = *rng.pick(&classes);
            (o.to_string(), r.to_string())
        }
        _ => {
            let anchors = [
                ("^", "^"),
                ("$", "$"),
                ("\\b", "(?-u:\\b)"),
                ("\\B", "(?-u:\\B)"),
                ("\\A", "\\A"),
                ("\\z", "\\z"),
            ];
            let (o, r) = *rng.pick(&anchors);
            (o.to_string(), r.to_string())
        }
    }
}

fn gen_quant(rng: &mut Rng) -> &'static str {
    let qs = ["", "", "", "*", "+", "?", "*?", "+?", "??", "{0,2}", "{1,3}", "{2}", "{1,}", "{0,2}?"];
    rng.pick(&qs)
}

fn gen_pattern(rng: &mut Rng, depth: usize, group_id: &mut usize) -> (String, String) {
    let branches = 1 + rng.below(3);
    let mut oxi_branches = Vec::new();
    let mut rust_branches = Vec::new();
    for _ in 0..branches {
        let len = rng.below(4);
        let mut ob = String::new();
        let mut rb = String::new();
        for _ in 0..len {
            let (mut oa, mut ra) = if depth < 2 && rng.below(4) == 0 {
                let (oi, ri) = gen_pattern(rng, depth + 1, group_id);
                match rng.below(5) {
                    0 => {
                        *group_id += 1;
                        (format!("({oi})"), format!("({ri})"))
                    }
                    1 => {
                        *group_id += 1;
                        let name = format!("g{}", *group_id);
                        (format!("(?<{name}>{oi})"), format!("(?<{name}>{ri})"))
                    }
                    2 => (format!("(?:{oi})"), format!("(?:{ri})")),
                    3 => (format!("(?i:{oi})"), format!("(?i-u:{ri})")),
                    _ => (format!("(?ms:{oi})"), format!("(?ms:{ri})")),
                }
            } else {
                gen_atom(rng)
            };
            // Avoid quantifiers on assertions for rust regex parity on all versions,
            // though our engine supports them too.
            let is_assert = matches!(oa.as_str(), "^" | "$" | "\\b" | "\\B" | "\\A" | "\\z");
            let q = if is_assert { "" } else { gen_quant(rng) };
            oa.push_str(q);
            ra.push_str(q);
            ob.push_str(&oa);
            rb.push_str(&ra);
        }
        oxi_branches.push(ob);
        rust_branches.push(rb);
    }
    (oxi_branches.join("|"), rust_branches.join("|"))
}

fn gen_haystack(rng: &mut Rng) -> String {
    let chars = ['a', 'b', 'c', 'A', 'B', '0', '1', '_', ' ', '\n', ',', ';', '€', 'ż', '😀', 'β'];
    let n = rng.below(24);
    let mut s = String::new();
    for _ in 0..n {
        s.push(*rng.pick(&chars));
    }
    s
}

fn encode_pair(a: &str, b: &str) -> String {
    format!("{}:{}{}", a.len(), a, b)
}

fn encode_triple(a: &str, b: &str, c: &str) -> String {
    format!("{}:{}{}:{}{}", a.len(), a, b.len(), b, c)
}

#[test]
fn regex_differential_against_rust_regex_crate() {
    let src = r#"
import { Log } from "host:log";
import { Regex } from "std/regex";
import { byteAt, parseInt32 } from "std/string";
import { join } from "std/array";

function decodeTwo(payload: string): string[] {
  let colon: i32 = 0;
  while (colon < payload.byteLength && byteAt(payload, colon) !== 58u8) {
    colon++;
  }
  const rLenA = parseInt32(payload.slice(0, colon));
  let lenA: i32 = 0;
  switch (rLenA.kind) {
    case "ok": lenA = rLenA.value;
    case "err": {}
  }
  const a = payload.slice(colon + 1, colon + 1 + lenA);
  const b = payload.slice(colon + 1 + lenA, payload.byteLength);
  return [a, b];
}

function decodeThree(payload: string): string[] {
  let c1: i32 = 0;
  while (c1 < payload.byteLength && byteAt(payload, c1) !== 58u8) {
    c1++;
  }
  const rLenA = parseInt32(payload.slice(0, c1));
  let lenA: i32 = 0;
  switch (rLenA.kind) {
    case "ok": lenA = rLenA.value;
    case "err": {}
  }
  const aStart = c1 + 1;
  const a = payload.slice(aStart, aStart + lenA);
  let c2 = aStart + lenA;
  while (c2 < payload.byteLength && byteAt(payload, c2) !== 58u8) {
    c2++;
  }
  const rLenB = parseInt32(payload.slice(aStart + lenA, c2));
  let lenB: i32 = 0;
  switch (rLenB.kind) {
    case "ok": lenB = rLenB.value;
    case "err": {}
  }
  const bStart = c2 + 1;
  const b = payload.slice(bStart, bStart + lenB);
  const c = payload.slice(bStart + lenB, payload.byteLength);
  return [a, b, c];
}

let gLog: Log | null = null;

export function main(log: Log): void {
  gLog = log;
}

@host export function diff_eval(payload: string): i32 {
  const parts = decodeTwo(payload);
  const pat = parts[0];
  const text = parts[1];
  const r = Regex.compile(pat);
  switch (r.kind) {
    case "err": {
      const log = gLog;
      if (log !== null) {
        log.write(2, `ERR:${r.error.message}`);
      }
      return 1;
    }
    case "ok": {
      const re = r.value;
      const im = re.isMatch(text) ? "1" : "0";
      const all = re.findAll(text);
      const spans: string[] = [];
      let i: i32 = 0;
      while (i < all.length) {
        spans.push(`${all[i].start}-${all[i].end}`);
        i++;
      }
      const caps = re.captures(text);
      const cparts: string[] = [];
      if (caps !== null) {
        let g: i32 = 0;
        while (g < caps.len()) {
          const sp = caps.span(g);
          if (sp === null) {
            cparts.push("_");
          } else {
            cparts.push(`${sp.start}-${sp.end}`);
          }
          g++;
        }
      }
      const spParts = re.split(text);
      const sp2 = re.splitN(text, 2);
      const log = gLog;
      if (log !== null) {
        log.write(
          2,
          `OK:${im}|ALL:${join(spans, ",")}|CAP:${join(cparts, ",")}|SP:${spParts.length}:${join(spParts, "~")}|SP2:${sp2.length}:${join(sp2, "~")}`
        );
      }
      return 0;
    }
  }
}

@host export function diff_replace(payload: string): i32 {
  const parts = decodeThree(payload);
  const pat = parts[0];
  const text = parts[1];
  const rep = parts[2];
  const r = Regex.compile(pat);
  switch (r.kind) {
    case "err":
      return 1;
    case "ok": {
      const log = gLog;
      if (log !== null) {
        log.write(2, r.value.replaceAll(text, rep));
      }
      return 0;
    }
  }
}

@host export function try_compile(pat: string): i32 {
  const r = Regex.compile(pat);
  switch (r.kind) {
    case "ok": return 0;
    case "err": return 1;
  }
}
"#;

    let wasm = common::compile(src);
    let mut p = Prog::from_wasm_limits(
        wasm,
        Limits {
            fuel_per_call: 20_000_000,
            ..Limits::default()
        },
    );

    let compare_one = |p: &mut Prog, oxi_pat: &str, rust_pat: &str, text: &str| {
        let rust_re = RustRegex::new(rust_pat)
            .unwrap_or_else(|e| panic!("reference regex failed on {rust_pat:?}: {e}"));
        let rc = p.call("diff_eval", &[ox_str(&encode_pair(oxi_pat, text))]);
        let got = last_line(p);
        assert_eq!(rc, vec![Value::I32(0)], "oxi compile failed on {oxi_pat:?}: {got}");

        let ref_im = if rust_re.is_match(text) { "1" } else { "0" };
        let ref_all: Vec<String> = rust_re
            .find_iter(text)
            .map(|m| format!("{}-{}", m.start(), m.end()))
            .collect();
        let ref_cap: Vec<String> = match rust_re.captures(text) {
            None => Vec::new(),
            Some(c) => (0..c.len())
                .map(|i| match c.get(i) {
                    Some(m) => format!("{}-{}", m.start(), m.end()),
                    None => "_".to_string(),
                })
                .collect(),
        };
        let ref_sp: Vec<&str> = rust_re.split(text).collect();
        let ref_sp2: Vec<&str> = rust_re.splitn(text, 2).collect();
        let want = oxiscript_abi::sanitize::sanitize_log_bounded(
            &format!(
                "OK:{ref_im}|ALL:{}|CAP:{}|SP:{}:{}|SP2:{}:{}",
                ref_all.join(","),
                ref_cap.join(","),
                ref_sp.len(),
                ref_sp.join("~"),
                ref_sp2.len(),
                ref_sp2.join("~")
            ),
            1024,
        );
        assert_eq!(
            got, want,
            "mismatch for oxi={oxi_pat:?} rust={rust_pat:?} text={text:?}"
        );
    };

    // 1. Curated tricky cases (leftmost-first, nullable loops, nested captures, UTF-8, anchors)
    let curated = [
        ("", "", ""),
        ("", "", "ab€"),
        ("a*", "a*", ""),
        ("a*", "a*", "aba"),
        ("a*", "a*", "b"),
        ("(a*)*", "(a*)*", ""),
        ("(a*)*", "(a*)*", "aa"),
        ("(a|ab)*", "(a|ab)*", "aba"),
        ("(a*?)(a*)", "(a*?)(a*)", "aaa"),
        ("((a)|b)*", "((a)|b)*", "ab"),
        ("(?:a|(b))c", "(?:a|(b))c", "ac"),
        ("(?:a|(b))c", "(?:a|(b))c", "bc"),
        ("(a){2,3}", "(a){2,3}", "aa"),
        ("(a){2,3}", "(a){2,3}", "aaa"),
        ("(?:a){0}", "(?:a){0}", "a"),
        ("(a?){2}", "(a?){2}", "a"),
        ("^a$", "^a$", "a\n"),
        ("(?m)^a$", "(?m)^a$", "b\na\nc"),
        ("(?m)^", "(?m)^", "a\nb\n"),
        ("(?s).", "(?s).", "\n"),
        (".", ".", "\n€"),
        ("[^a]+", "[^a]+", "a€😀a"),
        ("\\b\\w+\\b", "(?-u:\\b\\w+\\b)", "hi, world_2!"),
        ("(?i)AbC", "(?i-u:AbC)", "xabCy"),
        ("(?i)[^a]", "(?i:[^a])", "aA€"),
        ("(?U)a+", "(?U)a+", "aaa"),
        ("(?U)a+?", "(?U)a+?", "aaa"),
        ("a|(?i)b", "a|(?i-u:b)", "A B"),
    ];
    for &(op, rp, text) in &curated {
        compare_one(&mut p, op, rp, text);
    }

    // 2. Replacement template differential check
    let rep_cases = [
        ("(?P<a>\\w+)-(\\d+)", "(?P<a>(?-u:\\w)+)-((?-u:\\d)+)", "foo-12 bar-3", "$a:$2:$0:$$:$12:${a}!$"),
        ("a*", "a*", "aba", "-"),
        ("(\\d)", "((?-u:\\d))", "123", "${1}_$99_$x"),
    ];
    for &(op, rp, text, rep) in &rep_cases {
        let rust_re = RustRegex::new(rp).unwrap();
        let want = oxiscript_abi::sanitize::sanitize_log_bounded(
            &rust_re.replace_all(text, rep),
            1024,
        );
        let rc = p.call("diff_replace", &[ox_str(&encode_triple(op, text, rep))]);
        assert_eq!(rc, vec![Value::I32(0)]);
        assert_eq!(last_line(&p), want, "replaceAll mismatch for {op:?} on {text:?} with {rep:?}");
    }

    // 3. Seeded random differential fuzzing (320 generated patterns x haystacks)
    let mut rng = Rng(fuzz_seed::seed("std_regex_diff", 0x57d_2e6e_0000_0001) | 1);
    for _ in 0..320 {
        let mut gid = 0usize;
        let (oxi_pat, rust_pat) = gen_pattern(&mut rng, 0, &mut gid);
        if RustRegex::new(&rust_pat).is_err() {
            continue;
        }
        for _ in 0..2 {
            let text = gen_haystack(&mut rng);
            compare_one(&mut p, &oxi_pat, &rust_pat, &text);
        }
    }

    // 4. Hostile pattern mutation fuzzing: must never trap or panic.
    let mut hrng = Rng(fuzz_seed::seed("std_regex_hostile_pat", 0x57d_2e6e_0000_0002) | 1);
    let mut mut_tokens = [
        '(', ')', '[', ']', '{', '}', '*', '+', '?', '|', '^', '$', '\\', '-', ':', '<', '>',
        '1', '0', 'a', 'P', '=', '!', 'p', 'i', 'm', 's', 'U', 'x', '€',
    ];
    let _ = &mut mut_tokens;
    for _ in 0..400 {
        let len = hrng.below(32);
        let mut s = String::new();
        for _ in 0..len {
            s.push(*hrng.pick(&mut_tokens));
        }
        let rc = p.call("try_compile", &[ox_str(&s)]);
        assert!(rc == vec![Value::I32(0)] || rc == vec![Value::I32(1)]);
    }

    p.finish();
}
