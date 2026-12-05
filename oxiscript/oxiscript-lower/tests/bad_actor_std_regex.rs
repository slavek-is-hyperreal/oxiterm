//! BAD ACTOR audit and differential fuzzing suite for `std/regex`.
//!
//! Reference oracle: the `regex` crate (dev-dependency).
//! Findings, fixes, and fuel measurements are recorded in
//! `docs/stages/8.Std2/bad-actor-std-regex.md`.
#![allow(clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use common::Prog;
use oxiscript_runtime::{Limits, Value};
use regex::Regex as RustRegex;

fn ox_str(s: &str) -> Value {
    Value::Str(s.to_string())
}

fn int(v: &[Value]) -> i64 {
    match v {
        [Value::I32(x)] => i64::from(*x),
        [Value::I64(x)] => *x,
        other => panic!("expected one integer, got {other:?}"),
    }
}

fn out_bytes(p: &mut Prog) -> Vec<u8> {
    let n = int(&p.call("out_len", &[]));
    (0..n)
        .map(|i| int(&p.call("out_byte", &[Value::I32(i as i32)])) as u8)
        .collect()
}

fn out_str(p: &mut Prog) -> String {
    String::from_utf8(out_bytes(p)).expect("gOut must be valid UTF-8")
}

fn encode_pair(a: &str, b: &str) -> String {
    format!("{}:{}{}", a.len(), a, b)
}

fn encode_triple(a: &str, b: &str, c: &str) -> String {
    format!("{}:{}{}:{}{}", a.len(), a, b.len(), b, c)
}

const REGEX_HARNESS: &str = r#"
import { Log } from "host:log";
import { Regex, RegexOptions, regexOptions, escape } from "std/regex";
import { byteAt, parseInt32, repeat } from "std/string";
import { join } from "std/array";
import { I32_MAX, I32_MIN } from "std/math";

let gOut: string = "";

@host export function out_len(): i32 { return gOut.byteLength; }
@host export function out_byte(i: i32): u8 { return byteAt(gOut, i); }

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

export function main(_log: Log): void {}

@host export function compile_status(pat: string): i32 {
  const r = Regex.compile(pat);
  switch (r.kind) {
    case "ok": {
      gOut = `OK:${r.value.capturesLen()}`;
      return 0;
    }
    case "err": {
      gOut = `ERR:${r.error.offset}:${r.error.message}`;
      return 1;
    }
  }
}

@host export function eval_full(payload: string): i32 {
  const parts = decodeTwo(payload);
  const pat = parts[0];
  const text = parts[1];
  const r = Regex.compile(pat);
  switch (r.kind) {
    case "err": {
      gOut = `ERR:${r.error.offset}:${r.error.message}`;
      return 1;
    }
    case "ok": {
      const re = r.value;
      const im = re.isMatch(text) ? "1" : "0";
      const f = re.find(text);
      const fStr = f === null ? "NONE" : `${f.start}-${f.end}`;
      const all = re.findAll(text);
      const spans: string[] = [];
      let i: i32 = 0;
      while (i < all.length) {
        // Also touch slice to verify UTF-8 boundary invariant (would trap on bad boundary).
        const _sl = all[i].slice(text);
        spans.push(`${all[i].start}-${all[i].end}`);
        i++;
      }
      const capIter = re.capturesIter(text).collect();
      const capAll: string[] = [];
      let ci: i32 = 0;
      while (ci < capIter.length) {
        const c = capIter[ci];
        const cparts: string[] = [];
        let g: i32 = 0;
        while (g < c.len()) {
          const sp = c.span(g);
          if (sp === null) {
            cparts.push("_");
          } else {
            const _sl = c.get(g);
            cparts.push(`${sp.start}-${sp.end}`);
          }
          g++;
        }
        capAll.push(join(cparts, ","));
        ci++;
      }
      const spParts = re.split(text);
      const sp0 = re.splitN(text, 0);
      const sp1 = re.splitN(text, 1);
      const sp2 = re.splitN(text, 2);
      const sp3 = re.splitN(text, 3);
      gOut = `OK:${im}|F:${fStr}|ALL:${join(spans, ",")}|CAPS:${join(capAll, ";")}|SP:${spParts.length}:${join(spParts, "\x1f")}|SP0:${sp0.length}|SP1:${sp1.length}:${join(sp1, "\x1f")}|SP2:${sp2.length}:${join(sp2, "\x1f")}|SP3:${sp3.length}:${join(sp3, "\x1f")}`;
      return 0;
    }
  }
}

@host export function eval_replace_all(payload: string): i32 {
  const parts = decodeThree(payload);
  const pat = parts[0];
  const text = parts[1];
  const rep = parts[2];
  const r = Regex.compile(pat);
  switch (r.kind) {
    case "err": {
      gOut = `ERR:${r.error.offset}:${r.error.message}`;
      return 1;
    }
    case "ok": {
      const re = r.value;
      const r1 = re.replace(text, rep);
      const rAll = re.replaceAll(text, rep);
      gOut = `${r1}\x1e${rAll}`;
      return 0;
    }
  }
}

@host export function eval_find_at_sweep(payload: string): i32 {
  const parts = decodeTwo(payload);
  const pat = parts[0];
  const text = parts[1];
  const r = Regex.compile(pat);
  switch (r.kind) {
    case "err": {
      gOut = `ERR:${r.error.offset}:${r.error.message}`;
      return 1;
    }
    case "ok": {
      const re = r.value;
      const out: string[] = [];
      let pos: i32 = -2;
      const lim = text.byteLength + 2;
      while (pos <= lim) {
        const im = re.isMatchAt(text, pos) ? "1" : "0";
        const m = re.findAt(text, pos);
        const c = re.capturesAt(text, pos);
        const ms = m === null ? "_" : `${m.start}-${m.end}`;
        const cs = c === null ? "_" : (c.span(0) !== null ? "C" : "X");
        out.push(`${pos}:${im}:${ms}:${cs}`);
        pos++;
      }
      gOut = join(out, "|");
      return 0;
    }
  }
}

@host export function eval_escape_roundtrip(text: string): i32 {
  const esc = escape(text);
  const r = Regex.compile(`\\A${esc}\\z`);
  switch (r.kind) {
    case "err": {
      gOut = `ERR:${r.error.offset}:${r.error.message}`;
      return 1;
    }
    case "ok": {
      const re = r.value;
      const ok1 = re.isMatch(text);
      const ok2 = re.isMatch(`${text}x`);
      gOut = `${ok1 ? "1" : "0"},${ok2 ? "1" : "0"}:${esc}`;
      return 0;
    }
  }
}

// Two live iterators over one Regex, advanced alternately: the compiled program owns one set
// of VM work buffers (BA-STD-RE-09), so interleaving must not leak state between searches.
@host export function eval_interleave(payload: string): i32 {
  const parts = decodeThree(payload);
  const r = Regex.compile(parts[0]);
  switch (r.kind) {
    case "err": {
      gOut = `ERR:${r.error.offset}:${r.error.message}`;
      return 1;
    }
    case "ok": {
      const re = r.value;
      const a = re.findIter(parts[1]);
      const b = re.capturesIter(parts[2]);
      const out: string[] = [];
      while (true) {
        const m = a.next();
        const c = b.next();
        if (m === null && c === null) {
          break;
        }
        const ms = m === null ? "_" : `${m.start}-${m.end}`;
        let cs = "_";
        if (c !== null) {
          const cp: string[] = [];
          let g: i32 = 0;
          while (g < c.len()) {
            const sp = c.span(g);
            cp.push(sp === null ? "_" : `${sp.start}-${sp.end}`);
            g++;
          }
          cs = join(cp, ",");
        }
        out.push(`${ms}/${cs}`);
      }
      gOut = join(out, ";");
      return 0;
    }
  }
}

// A callback that searches with the same Regex while replaceAllWith is iterating.
@host export function eval_reentrant(payload: string): i32 {
  const parts = decodeTwo(payload);
  const r = Regex.compile(parts[0]);
  switch (r.kind) {
    case "err": {
      gOut = `ERR:${r.error.offset}:${r.error.message}`;
      return 1;
    }
    case "ok": {
      const re = r.value;
      gOut = re.replaceAllWith(parts[1], (c): string => {
        const inner = re.captures(c.get(0) ?? "");
        return inner === null ? "n" : `y${inner.len()}`;
      });
      return 0;
    }
  }
}

// Compile `a` repeated n times, built inside the guest (a host payload is capped at 4 KiB).
@host export function compile_repeat(n: i32): i32 {
  const r = Regex.compile(repeat("a", n));
  switch (r.kind) {
    case "ok": {
      gOut = `OK:${r.value.capturesLen()}`;
      return 0;
    }
    case "err": {
      gOut = `ERR:${r.error.offset}:${r.error.message}`;
      return 1;
    }
  }
}

@host export function eval_span_overflow(): i32 {
  const r = Regex.compile("(a)");
  switch (r.kind) {
    case "err": return -1;
    case "ok": {
      const c = r.value.captures("a");
      if (c === null) {
        return -2;
      }
      const a = c.span(I32_MAX) === null ? 1 : 0;
      const b = c.span(1073741824) === null ? 1 : 0;
      const d = c.span(I32_MIN) === null ? 1 : 0;
      const e = c.get(I32_MAX) === null ? 1 : 0;
      return a + b + d + e;
    }
  }
}

@host export function eval_big_callback(count: i32, chunkSize: i32): i32 {
  const text = repeat("x", count);
  const big = repeat("Z", chunkSize);
  const r = Regex.compile("x");
  switch (r.kind) {
    case "err": return -1;
    case "ok": {
      const out = r.value.replaceAllWith(text, (_c): string => big);
      return out.byteLength;
    }
  }
}

@host export function eval_options(payload: string): i32 {
  // payload: flags_4chars + pat_len:pat + text
  const fi = byteAt(payload, 0) === 49u8;
  const fm = byteAt(payload, 1) === 49u8;
  const fs = byteAt(payload, 2) === 49u8;
  const fu = byteAt(payload, 3) === 49u8;
  const rest = payload.slice(4, payload.byteLength);
  const parts = decodeTwo(rest);
  const pat = parts[0];
  const text = parts[1];
  const r = Regex.compileWith(pat, regexOptions(fi, fm, fs, fu));
  switch (r.kind) {
    case "err": {
      gOut = `ERR:${r.error.offset}:${r.error.message}`;
      return 1;
    }
    case "ok": {
      const all = r.value.findAll(text);
      const spans: string[] = [];
      let i: i32 = 0;
      while (i < all.length) {
        spans.push(`${all[i].start}-${all[i].end}`);
        i++;
      }
      gOut = `OK:${join(spans, ",")}`;
      return 0;
    }
  }
}

@host export function bench_compile(pat: string): i32 {
  const r = Regex.compile(pat);
  switch (r.kind) {
    case "ok": return 0;
    case "err": return 1;
  }
}

let gCached: Regex | null = null;

@host export function bench_prepare(pat: string): i32 {
  const r = Regex.compile(pat);
  switch (r.kind) {
    case "ok": {
      gCached = r.value;
      return 0;
    }
    case "err": {
      gCached = null;
      return 1;
    }
  }
}

@host export function bench_run_find(text: string): i32 {
  const re = gCached;
  if (re === null) { return -1; }
  const m = re.find(text);
  return m === null ? 0 : 1;
}

@host export function bench_run_captures(text: string): i32 {
  const re = gCached;
  if (re === null) { return -1; }
  const c = re.captures(text);
  return c === null ? 0 : 1;
}

@host export function bench_run_find_rep(chunk: string, reps: i32): i32 {
  const re = gCached;
  if (re === null) { return -1; }
  const text = repeat(chunk, reps);
  const m = re.find(text);
  return m === null ? 0 : 1;
}

@host export function bench_run_findall_rep(chunk: string, reps: i32): i32 {
  const re = gCached;
  if (re === null) { return -1; }
  const text = repeat(chunk, reps);
  return re.findAll(text).length;
}

@host export function bench_run_find_redos(n: i32): i32 {
  const re = gCached;
  if (re === null) { return -1; }
  const text = `${repeat("a", n)}b`;
  const m = re.find(text);
  return m === null ? 0 : 1;
}

@host export function bench_run_findall_redos(n: i32): i32 {
  const re = gCached;
  if (re === null) { return -1; }
  const text = `${repeat("a", n)}b`;
  return re.findAll(text).length;
}
"#;

fn make_prog(fuel: u64) -> Prog {
    Prog::from_wasm_limits(
        common::compile(REGEX_HARNESS),
        Limits {
            fuel_per_call: fuel,
            ..Limits::default()
        },
    )
}

fn rust_eval_full(rust_re: &RustRegex, text: &str) -> String {
    // `is_match` is derived from `find`: the crate's own `is_match` can disagree with its
    // `find` for `(?-u:\B)` on non-ASCII text (seed 21: `[0-9]? .{1,3}|..|(?-u:\B)` on
    // "B😀0€b" is_match=false but find=0..5), a crate quirk, not a std/regex finding.
    let im = if rust_re.find(text).is_some() { "1" } else { "0" };
    let f = match rust_re.find(text) {
        None => "NONE".to_string(),
        Some(m) => format!("{}-{}", m.start(), m.end()),
    };
    let all: Vec<String> = rust_re
        .find_iter(text)
        .map(|m| format!("{}-{}", m.start(), m.end()))
        .collect();
    let cap_all: Vec<String> = rust_re
        .captures_iter(text)
        .map(|c| {
            (0..c.len())
                .map(|g| match c.get(g) {
                    None => "_".to_string(),
                    Some(m) => format!("{}-{}", m.start(), m.end()),
                })
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect();
    let sp: Vec<&str> = rust_re.split(text).collect();
    let sp0: Vec<&str> = rust_re.splitn(text, 0).collect();
    let sp1: Vec<&str> = rust_re.splitn(text, 1).collect();
    let sp2: Vec<&str> = rust_re.splitn(text, 2).collect();
    let sp3: Vec<&str> = rust_re.splitn(text, 3).collect();
    format!(
        "OK:{im}|F:{f}|ALL:{}|CAPS:{}|SP:{}:{}|SP0:{}|SP1:{}:{}|SP2:{}:{}|SP3:{}:{}",
        all.join(","),
        cap_all.join(";"),
        sp.len(),
        sp.join("\x1f"),
        sp0.len(),
        sp1.len(),
        sp1.join("\x1f"),
        sp2.len(),
        sp2.join("\x1f"),
        sp3.len(),
        sp3.join("\x1f"),
    )
}

fn check_full(p: &mut Prog, oxi_pat: &str, rust_pat: &str, text: &str) {
    let rust_re = RustRegex::new(rust_pat)
        .unwrap_or_else(|e| panic!("rust regex failed on {rust_pat:?}: {e}"));
    let rc = int(&p.call("eval_full", &[ox_str(&encode_pair(oxi_pat, text))]));
    let got = out_str(p);
    assert_eq!(rc, 0, "oxi compile failed for {oxi_pat:?}: {got}");
    let want = rust_eval_full(&rust_re, text);
    assert_eq!(
        got, want,
        "SEMANTIC MISMATCH for oxi={oxi_pat:?} rust={rust_pat:?} text={text:?}"
    );
}

#[test]
fn ba_attack_1_redos_limits_and_linearity() {
    let mut p = make_prog(100_000_000);

    // 1a. Classic ReDoS patterns must scale linearly with input length.
    type MakeText = fn(usize) -> String;
    let redos_cases: &[(&str, MakeText)] = &[
        ("(a+)+$", |n| format!("{}b", "a".repeat(n))),
        ("(a|aa)*c", |n| format!("{}b", "a".repeat(n))),
        ("(.*a){20}", |n| "b".repeat(n)),
        ("(x+x+)+y", |n| format!("{}z", "x".repeat(n))),
        ("((a?)*)*b", |n| "a".repeat(n)),
    ];
    for &(pat, mk) in redos_cases {
        assert_eq!(int(&p.call("bench_prepare", &[ox_str(pat)])), 0, "compile {pat}");
        let t1 = mk(100);
        let t2 = mk(400);
        assert_eq!(int(&p.call("bench_run_find", &[ox_str(&t1)])), 0);
        let f1 = p.rt.last_fuel_used();
        assert_eq!(int(&p.call("bench_run_find", &[ox_str(&t2)])), 0);
        let f2 = p.rt.last_fuel_used();
        let ratio = (f2 as f64) / (f1 as f64);
        eprintln!("[redos find] pat={pat:<14} f100={f1:<10} f400={f2:<10} ratio={ratio:.2}");
        assert!(
            ratio < 5.5,
            "ReDoS / superlinear find on {pat:?}: f100={f1}, f400={f2}, ratio={ratio:.2}"
        );

        assert_eq!(int(&p.call("bench_run_captures", &[ox_str(&t1)])), 0);
        let c1 = p.rt.last_fuel_used();
        assert_eq!(int(&p.call("bench_run_captures", &[ox_str(&t2)])), 0);
        let c2 = p.rt.last_fuel_used();
        let cratio = (c2 as f64) / (c1 as f64);
        eprintln!("[redos caps] pat={pat:<14} c100={c1:<10} c400={c2:<10} ratio={cratio:.2}");
        assert!(
            cratio < 5.5,
            "ReDoS / superlinear captures on {pat:?}: c100={c1}, c400={c2}, ratio={cratio:.2}"
        );
    }

    // 1b. Classic Russ Cox a?^n a^n (n = 30)
    let pat_rc = format!("{}{}", "a?".repeat(30), "a".repeat(30));
    assert_eq!(int(&p.call("bench_prepare", &[ox_str(&pat_rc)])), 0);
    assert_eq!(int(&p.call("bench_run_find", &[ox_str(&"a".repeat(30))])), 1);
    let frc = p.rt.last_fuel_used();
    eprintln!("[russ-cox a?^30 a^30] fuel={frc}");
    assert!(frc < 5_000_000, "a?^30 a^30 burned too much fuel: {frc}");

    // 1c. Compilation bombs: limits must trigger BEFORE blowing fuel!
    let bombs = [
        ("a{1000}{1000}".to_string(), "nested quantifier"),
        ("(a{1000}){1000}".to_string(), "NFA state limit"),
        ("((a{100}){100}){100}".to_string(), "NFA state limit"),
        ("(a{0,100}){100}".to_string(), "NFA state limit"),
        ("a{999999999999999999999}".to_string(), "exceeds limit"),
        (format!("{}{}", "(".repeat(65), ")".repeat(65)), "nesting depth"),
        (format!("{}{}", "(?:".repeat(65), ")".repeat(65)), "nesting depth"),
        (format!("[{}]", "a-b".repeat(513)), "range count"),
        (format!("[{}]", "\\W".repeat(110)), "range count"),
    ];
    for (pat, needle) in &bombs {
        let rc = int(&p.call("compile_status", &[ox_str(pat)]));
        let fuel = p.rt.last_fuel_used();
        let msg = out_str(&mut p);
        eprintln!("[bomb] len={} rc={rc} fuel={fuel} msg={msg}", pat.len());
        assert_eq!(rc, 1, "bomb should be rejected: {pat}");
        assert!(msg.contains(needle), "expected {needle:?} in {msg:?}");
        assert!(fuel < 20_000_000, "bomb burned too much fuel ({fuel}) before rejecting: {pat}");
    }

    // 1d. Compile cost is linear in the pattern size (it used to be quadratic for `a|a|...`
    // because every branch re-copied the exit list). 4.3K fuel per byte of `aaaa...` and 8.6K
    // per `a|` branch is the measured price (see the report), so the check is the slope.
    let mut prev = 0u64;
    for k in [500usize, 1000, 2000] {
        let alt = vec!["a"; k].join("|");
        let rc_alt = int(&p.call("compile_status", &[ox_str(&alt)]));
        let fuel_alt = p.rt.last_fuel_used();
        assert_eq!(rc_alt, 0, "{k}-branch alternation must compile");
        eprintln!("[alt-{k}] fuel={fuel_alt}");
        if prev > 0 {
            assert!(
                fuel_alt < prev * 5 / 2,
                "alternation compile cost is superlinear: {k} branches burned {fuel_alt}, half as many {prev}"
            );
        }
        prev = fuel_alt;
    }
    assert!(prev < 25_000_000, "2000-branch alternation compile too expensive: {prev}");

    p.finish();
}


#[test]
fn ba_attack_2_semantics_vs_rust_regex() {
    let mut p = make_prog(50_000_000);

    let cases: &[(&str, &str, &str)] = &[
        // Leftmost-first alternation
        ("a|ab", "a|ab", "ab"),
        ("ab|a", "ab|a", "ab"),
        ("foo|foobar", "foo|foobar", "xfoobar"),
        ("(a|ab)(c|bc)", "(a|ab)(c|bc)", "abc"),
        ("(ab|a)(bc|c)", "(ab|a)(bc|c)", "abc"),
        ("(|a)", "(|a)", "aa"),
        ("(a|)", "(a|)", "aa"),
        ("a|b|ab", "a|b|ab", "ab"),
        ("a|(?:|b)", "a|(?:|b)", "ab"),
        // Lazy quantifiers & U flag
        ("a*?", "a*?", "aaa"),
        ("a+?", "a+?", "aaa"),
        ("a??", "a??", "aaa"),
        ("a{1,3}?", "a{1,3}?", "aaaa"),
        ("a{2,}?", "a{2,}?", "aaaa"),
        ("(a+?)(a+?)", "(a+?)(a+?)", "aaa"),
        ("(a*?)(a+?)", "(a*?)(a+?)", "aaa"),
        ("\".*?\"", "\".*?\"", "\"a\" \"b\""),
        ("(?U)a*", "(?U)a*", "aaa"),
        ("(?U)a*?", "(?U)a*?", "aaa"),
        ("(?U)a{1,3}", "(?U)a{1,3}", "aaaa"),
        ("(?U)a{1,3}?", "(?U)a{1,3}?", "aaaa"),
        ("(?U)(?-U)a+", "(?U)(?-U)a+", "aaa"),
        // Nullable loops + captures
        ("(a?)*", "(a?)*", ""),
        ("(a?)*", "(a?)*", "a"),
        ("(a?)*", "(a?)*", "aa"),
        ("(a*?)*", "(a*?)*", "aaa"),
        ("(a*?)+", "(a*?)+", "aaa"),
        ("((a?)*)b", "((a?)*)b", "ab"),
        ("(?:a|(b?))*", "(?:a|(b?))*", "a"),
        ("((?:|(a)))*", "((?:|(a)))*", "a"),
        ("((a)?){2}", "((a)?){2}", "a"),
        ("(a?){2,3}", "(a?){2,3}", "a"),
        ("((a)|b)+", "((a)|b)+", "ab"),
        ("((a)|b)+", "((a)|b)+", "ba"),
        // Empty matches on UTF-8 (must advance by code point, not byte!)
        ("", "", ""),
        ("", "", "ą€😀"),
        ("a*", "a*", "ąa€😀a"),
        ("x?", "x?", "ą€😀"),
        ("(?:|a)", "(?:|a)", "€a😀"),
        // Anchors ^ $ in multiline mode with \n and \r\n
        ("^a$", "^a$", "a"),
        ("^a$", "^a$", "a\n"),
        ("^a$", "^a$", "a\r\n"),
        ("(?m)^a$", "(?m)^a$", "a\nb\na"),
        ("(?m)^a$", "(?m)^a$", "a\r\nb\r\na"),
        ("(?m)^a\\r?$", "(?m)^a\\r?$", "a\r\nb\r\na\r\n"),
        ("(?m)^", "(?m)^", ""),
        ("(?m)^", "(?m)^", "\n"),
        ("(?m)^", "(?m)^", "a\n"),
        ("(?m)^", "(?m)^", "a\nb\n"),
        ("(?m)^", "(?m)^", "a\r\nb\r\n"),
        ("(?m)$", "(?m)$", ""),
        ("(?m)$", "(?m)$", "\n"),
        ("(?m)$", "(?m)$", "a\n"),
        ("(?m)$", "(?m)$", "a\nb\n"),
        ("(?m)$", "(?m)$", "a\r\nb\r\n"),
        ("(?m)^$", "(?m)^$", "\n\n"),
        ("(?m)^$", "(?m)^$", "\r\n\r\n"),
        ("(?m)\\Aa\\z", "(?m)\\Aa\\z", "x\na\ny"),
        // Word boundaries \b \B on ASCII and UTF-8
        ("\\b", "(?-u:\\b)", ""),
        ("\\b", "(?-u:\\b)", "a"),
        ("\\b", "(?-u:\\b)", "abc def_1!"),
        ("\\b", "(?-u:\\b)", "a€b😀c_1"),
        ("\\b", "(?-u:\\b)", "ąęć word żółć"),
        ("\\B", "(?-u:\\B)", "abc def_1!"),
        ("\\B", "(?-u:\\B)", "a€b😀c"),
        // Character classes & negated classes on multi-byte UTF-8
        ("[^a]", "[^a]", "a€😀\nb"),
        ("[^a-z]+", "[^a-z]+", "abcą€😀xyz"),
        ("[^α-ω]", "[^α-ω]", "αβγa€😀"),
        ("[a-a]", "[a-a]", "bab"),
        ("[]a]", "[]a]", "]a"),
        ("[^]a]", "[^]a]", "]a€"),
        ("[]-a]", "[]-a]", "]^_`ab"),
        ("[-a]", "[-a]", "-ab"),
        ("[a-]", "[a-]", "-ab"),
        ("[-]", "[-]", "-a"),
        ("[^-]", "[^-]", "-a€"),
        ("[a-c-e]", "[a-c-e]", "abcde-"),
        ("[\\D]+", "[^0-9]+", "12€😀34"),
        ("[\\W]+", "[^0-9A-Za-z_]+", "ab_€😀cd"),
        ("[\\S]+", "[^ \\t\\n\\r\\x0b\\x0c]+", " \t\n€😀 "),
        // Dot vs \n and \r and UTF-8 in default and (?s) modes
        (".", ".", "\n\r\0€😀"),
        ("(?s).", "(?s).", "\n\r\0€😀"),
        ("(?s)(?-s).", "(?s)(?-s).", "\n\r€"),
        // Inline flag scoping across alternation!
        ("(?i)a|b", "(?i-u)a|b", "A B"),
        ("(?i)a|b", "(?i-u)a|b", "B"),
        ("a|(?i)b|c", "a|(?i-u)b|c", "A C"),
        ("((?i)a|b)|c", "((?i-u)a|b)|c", "B C"),
        ("((?i)a|b)|c", "((?i-u)a|b)|c", "C"),
        ("(?i)[^a]", "(?i:[^a])", "aA€😀"),
        ("(?i)[^A-`]", "[^A-Za-z\\[\\\\\\]^_`]", "AaZz[\\]^_`bB€"),
        ("(?m)^a|^b", "(?m)^a|^b", "x\nb"),
        ("(?s).|.", "(?s).|.", "\n"),
    ];

    let mut failures = Vec::new();
    for &(op, rp, text) in cases {
        let rust_re = RustRegex::new(rp)
            .unwrap_or_else(|e| panic!("rust regex failed on {rp:?}: {e}"));
        let rc = int(&p.call("eval_full", &[ox_str(&encode_pair(op, text))]));
        let got = out_str(&mut p);
        let want = rust_eval_full(&rust_re, text);
        if rc != 0 || got != want {
            failures.push(format!(
                "pat={op:?} rust={rp:?} text={text:?}\n  got : (rc={rc}) {got}\n  want: {want}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "Semantic mismatches ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
    p.finish();
}


#[test]
fn ba_attack_3_groups_and_span_overflow() {
    let mut p = make_prog(50_000_000);

    // Captures.span(I32_MAX) / Captures.span(1 << 30) must NOT trap on i32 overflow!
    let rc = int(&p.call("eval_span_overflow", &[]));
    assert_eq!(rc, 4, "Captures.span/get overflow check failed");

    // 64 capture groups allowed, 65 rejected
    let ok64 = "(a)".repeat(64);
    assert_eq!(int(&p.call("compile_status", &[ox_str(&ok64)])), 0);
    assert_eq!(out_str(&mut p), "OK:65");
    let err65 = "(a)".repeat(65);
    assert_eq!(int(&p.call("compile_status", &[ox_str(&err65)])), 1);

    // Duplicate group names (all syntax combinations) must fail
    for pat in [
        "(?<x>a)(?<x>b)",
        "(?P<x>a)(?P<x>b)",
        "(?<x>a)(?P<x>b)",
        "(?P<x>a)(?<x>b)",
        "(?<x>(?<x>a))",
    ] {
        let rc = int(&p.call("compile_status", &[ox_str(pat)]));
        let msg = out_str(&mut p);
        assert_eq!(rc, 1, "duplicate group name should fail: {pat} -> {msg}");
        assert!(msg.contains("duplicate"), "expected duplicate error: {msg}");
    }

    // Nested, optional, non-capturing, flag-group numbering
    check_full(&mut p, "((a)(?:b)(?i:c)(?<d>d)?)", "((a)(?:b)(?i-u:c)(?<d>d)?)", "abC");
    check_full(&mut p, "((a)(?:b)(?i:c)(?<d>d)?)", "((a)(?:b)(?i-u:c)(?<d>d)?)", "abCd");
    check_full(&mut p, "(a)|(b)|(c)", "(a)|(b)|(c)", "b");
    check_full(&mut p, "(a){0}(b)(c){0}(d)", "(a){0}(b)(c){0}(d)", "bd");

    p.finish();
}


#[test]
fn ba_attack_4_replace_templates_and_big_callback() {
    let mut p = make_prog(100_000_000);

    // 10 capture groups to test $10 vs ${1}0!
    let pat10 = "(a)(b)(c)(d)(e)(f)(g)(h)(i)(?<ten>j)";
    let text10 = "abcdefghij";
    let templates = [
        "$0",
        "$1",
        "$10",
        "${1}0",
        "${10}",
        "$ten",
        "${ten}",
        "$$",
        "$$$",
        "$$$$",
        "$$1",
        "$$10",
        "$${1}0",
        "$01",
        "${01}",
        "$1a",
        "${1}a",
        "$11",
        "${11}",
        "$nope",
        "${nope}",
        "$",
        "$ ",
        "$!",
        "$€",
        "${}",
        "${1",
        "${a-b}",
        "${a$1}",
        "${1a}",
        "$_",
        "$0_",
        "${0}_",
    ];
    let rust_re10 = RustRegex::new(pat10).unwrap();
    let mut failures = Vec::new();
    for &rep in &templates {
        let rc = int(&p.call("eval_replace_all", &[ox_str(&encode_triple(pat10, text10, rep))]));
        let got = out_str(&mut p);
        let want = format!(
            "{}\x1e{}",
            rust_re10.replace(text10, rep),
            rust_re10.replace_all(text10, rep)
        );
        if rc != 0 || got != want {
            failures.push(format!("rep={rep:?}\n  got : {got:?}\n  want: {want:?}"));
        }
    }

    // Optional unmatched group in replacement + empty matches in UTF-8
    let extra = [
        ("(a)|(b)", "ab", "[$1][$2][$0]"),
        ("", "ą€😀", "[$0]"),
        ("a*", "ąa€", "-"),
    ];
    for &(pat, text, rep) in &extra {
        let rr = RustRegex::new(pat).unwrap();
        let rc = int(&p.call("eval_replace_all", &[ox_str(&encode_triple(pat, text, rep))]));
        let got = out_str(&mut p);
        let want = format!("{}\x1e{}", rr.replace(text, rep), rr.replace_all(text, rep));
        if rc != 0 || got != want {
            failures.push(format!("pat={pat:?} text={text:?} rep={rep:?}\n  got : {got:?}\n  want: {want:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "Replace mismatches ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );

    // Callback returning lots of data (64 matches * 4096 bytes = 262144 bytes)
    let big_len = int(&p.call("eval_big_callback", &[Value::I32(64), Value::I32(4096)]));
    assert_eq!(big_len, 64 * 4096, "big callback output length");

    p.finish();
}


#[test]
fn ba_attack_5_utf8_boundaries_and_find_at_sweep() {
    let mut p = make_prog(50_000_000);

    let cases: &[(&str, &str, &str)] = &[
        ("€", "€", "a€😀b"),
        (".", ".", "a€😀b"),
        ("[^a]", "[^a]", "a€😀b"),
        ("^.", "^.", "a€😀b"),
        ("(?m)^.", "(?m)^.", "a€\n😀b"),
        ("\\b\\w+", "(?-u:\\b\\w+)", "hi€world😀ok"),
        ("", "", "a€😀"),
        ("a*", "a*", "a€😀a"),
    ];

    for &(op, rp, text) in cases {
        let rr = RustRegex::new(rp).unwrap();
        let rc = int(&p.call("eval_find_at_sweep", &[ox_str(&encode_pair(op, text))]));
        assert_eq!(rc, 0, "compile failed for {op:?}");
        let got = out_str(&mut p);

        let mut want_parts = Vec::new();
        for pos in -2..=(text.len() as i32 + 2) {
            if pos < 0 || pos as usize > text.len() || !text.is_char_boundary(pos as usize) {
                want_parts.push(format!("{pos}:0:_:_"));
            } else {
                let idx = pos as usize;
                let im = if rr.is_match_at(text, idx) { "1" } else { "0" };
                let ms = match rr.find_at(text, idx) {
                    None => "_".to_string(),
                    Some(m) => {
                        assert!(text.is_char_boundary(m.start()));
                        assert!(text.is_char_boundary(m.end()));
                        format!("{}-{}", m.start(), m.end())
                    }
                };
                let cs = match rr.captures_at(text, idx) {
                    None => "_",
                    Some(_) => "C",
                };
                want_parts.push(format!("{pos}:{im}:{ms}:{cs}"));
            }
        }
        let want = want_parts.join("|");
        assert_eq!(got, want, "findAt sweep mismatch for {op:?} on {text:?}");
    }

    // escape() round-trip on every ASCII printable + punctuation + UTF-8
    let all_special = r#"\.+*?()|[]{}^$#&-~aZ09 _:/@!%,;='"<>"#;
    let utf8_special = "a+b*(€)[😀]?^$|\\#&-~";
    for s in ["", all_special, utf8_special] {
        let rc = int(&p.call("eval_escape_roundtrip", &[ox_str(s)]));
        let got = out_str(&mut p);
        assert_eq!(rc, 0, "escape roundtrip failed for {s:?}: {got}");
        assert!(
            got.starts_with("1,0:"),
            "escape roundtrip match check failed for {s:?}: {got}"
        );
    }

    p.finish();
}


#[test]
fn ba_attack_6_syntax_errors_and_edge_cases() {
    let mut p = make_prog(50_000_000);

    // Cases that MUST be rejected with readable message and exact/valid offset
    let must_reject: &[(&str, &str, Option<i32>)] = &[
        // Backreferences
        ("(a)\\1", "backreference", Some(3)),
        ("\\0", "backreference", Some(0)),
        ("\\9", "backreference", Some(0)),
        ("[\\1]", "backreference", Some(1)),
        ("(?P=x)", "<", Some(3)),
        ("\\k<x>", "unrecognized", Some(0)),
        // Lookaround
        ("a(?=b)", "look-around", Some(1)),
        ("a(?!b)", "look-around", Some(1)),
        ("a(?<=b)", "look-around", Some(1)),
        ("a(?<!b)", "look-around", Some(1)),
        // Empty / reversed / invalid character classes
        ("[]", "unclosed", Some(0)),
        ("[^]", "unclosed", Some(0)),
        ("[z-a]", "range", Some(2)),
        ("[a-\\d]", "range", Some(2)),
        ("[\\d-a]", "range", None), // <-- check whether std/regex rejects [\d-a]!
        ("[\\w-z]", "range", None),
        // Trailing '-' in flag directives / duplicate flags
        ("(?i-)a", "", None),
        ("(?i-:a)", "", None),
        ("(?-)a", "", Some(0)),
        ("(?-:a)", "", Some(0)),
        ("(?ii)a", "", None),
        ("(?i-i)a", "", None),
        // Unclosed / unmatched / missing expression / bad escapes
        ("abc(", "unclosed", Some(3)),
        ("abc)", "unexpected", Some(3)),
        ("abc[a-z", "unclosed", Some(3)),
        ("abc\\", "incomplete", Some(3)),
        ("a{5,2}", "min > max", Some(1)),
        ("a{,2}", "decimal", Some(1)),
        ("a{}", "decimal", Some(1)),
        ("a**", "nested", Some(2)),
        ("a+?", "", None), // skip? wait a+? IS valid! Don't put a+? here!
        ("*a", "missing", Some(0)),
        ("(?<1a>x)", "digit", Some(3)),
        ("(?<>x)", "empty", Some(3)),
        ("\\uD800", "scalar", Some(0)),
        ("\\uDFFF", "scalar", Some(0)),
        ("\\U00110000", "scalar", Some(0)),
        ("\\UFFFFFFFF", "scalar", Some(0)),
        ("\\U80000000", "scalar", Some(0)),
        ("\\u{}", "hex", Some(0)),
        ("\\x1", "hex", Some(0)),
        // Unrecognized escapes (non-ASCII / space?)
        ("\\€", "", None),
    ];

    let mut problems = Vec::new();
    for &(pat, needle, expected_off) in must_reject {
        if pat == "a+?" {
            continue;
        }
        let rust_err = RustRegex::new(pat).is_err();
        let rc = int(&p.call("compile_status", &[ox_str(pat)]));
        let msg = out_str(&mut p);
        if rc != 1 {
            problems.push(format!(
                "ACCEPTED {pat:?} (rust_is_err={rust_err}) -> {msg}"
            ));
            continue;
        }
        if !needle.is_empty() && !msg.contains(needle) {
            problems.push(format!(
                "MSG for {pat:?}: expected {needle:?} in {msg:?}"
            ));
        }
        if let Some(off) = expected_off {
            let prefix = format!("ERR:{off}:");
            if !msg.starts_with(&prefix) {
                problems.push(format!(
                    "OFFSET for {pat:?}: expected {prefix:?}, got {msg:?}"
                ));
            }
        }
    }

    // Valid escapes that Rust regex accepts: check parity!
    let valid_escapes: &[(&str, &str, &str)] = &[
        ("\\u{0000041}", "\\u{0000041}", "A"),
        ("\\x{41}", "\\x{41}", "A"),
        ("\\U00000041", "\\U00000041", "A"),
        ("}", "}", "}"),
        ("a{b}", "a{b}", "a{b}"),
    ];
    for &(op, rp, text) in valid_escapes {
        let rust_ok = RustRegex::new(rp).is_ok();
        let rc = int(&p.call("eval_full", &[ox_str(&encode_pair(op, text))]));
        let got = out_str(&mut p);
        if rust_ok && rc != 0 {
            problems.push(format!("REJECTED valid rust pattern {op:?}: {got}"));
        }
    }

    // Also check case-insensitivity on non-ASCII (probe behavior!)
    let rc_i = int(&p.call("eval_full", &[ox_str(&encode_pair("(?i)ą", "Ą"))]));
    let got_i = out_str(&mut p);
    eprintln!("[probe (?i)ą on Ą] rc={rc_i} got={got_i}");

    assert!(
        problems.is_empty(),
        "Syntax / error probe findings ({}):\n{}",
        problems.len(),
        problems.join("\n")
    );
    p.finish();
}


// -----------------------------------------------------------------------------
// Deep seeded differential fuzzer (testsupport/fuzz_seed.rs)
// -----------------------------------------------------------------------------

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % (n as u64)) as usize
    }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

fn gen_atom_ba(rng: &mut Rng) -> (String, String) {
    let lits = ['a', 'b', 'c', 'A', '0', '_', ' ', '\n', '\r', '€', 'ą', '😀'];
    let perls = [
        ("\\d", "[0-9]"),
        ("\\D", "[^0-9]"),
        ("\\w", "[0-9A-Za-z_]"),
        ("\\W", "[^0-9A-Za-z_]"),
        ("\\s", "[ \\t\\n\\r\\x0b\\x0c]"),
        ("\\S", "[^ \\t\\n\\r\\x0b\\x0c]"),
    ];
    let classes = [
        ("[a-c]", "[a-c]"),
        ("[^a]", "[^a]"),
        ("[^a-c]", "[^a-c]"),
        ("[\\d_]", "[0-9_]"),
        ("[\\W]", "[^0-9A-Za-z_]"),
        ("[]a]", "[]a]"),
        ("[-a]", "[-a]"),
        ("[a-]", "[a-]"),
        ("[^-]", "[^-]"),
        ("[α-ω]", "[α-ω]"),
        ("[^α-ω]", "[^α-ω]"),
    ];
    let anchors = [
        ("^", "^"),
        ("$", "$"),
        ("\\b", "(?-u:\\b)"),
        ("\\B", "(?-u:\\B)"),
        ("\\A", "\\A"),
        ("\\z", "\\z"),
    ];
    match rng.below(6) {
        0 | 1 => {
            let c = *rng.pick(&lits);
            let s = match c {
                '\n' => "\\n".to_string(),
                '\r' => "\\r".to_string(),
                _ => c.to_string(),
            };
            (s.clone(), s)
        }
        2 => (".".to_string(), ".".to_string()),
        3 => {
            let (o, r) = *rng.pick(&perls);
            (o.to_string(), r.to_string())
        }
        4 => {
            let (o, r) = *rng.pick(&classes);
            (o.to_string(), r.to_string())
        }
        _ => {
            let (o, r) = *rng.pick(&anchors);
            (o.to_string(), r.to_string())
        }
    }
}

// `{0}` is deliberately absent: the `regex` crate drops a `(g){0}` group from its numbering
// when no later group follows (`captures_len()` of `(a){0}` is 1), while std/regex keeps every
// group written in the pattern (documented in std.md; pinned by `ba_zero_repeat_keeps_group`).
fn gen_quant_ba(rng: &mut Rng) -> &'static str {
    let qs = [
        "", "", "", "*", "+", "?", "*?", "+?", "??", "{0,2}", "{1,3}", "{2}", "{1,}",
        "{0,2}?", "{1,}?",
    ];
    rng.pick(&qs)
}

fn gen_pattern_ba(rng: &mut Rng, depth: usize, group_id: &mut usize) -> (String, String) {
    let branches = 1 + rng.below(3);
    let mut oxi_branches = Vec::new();
    let mut rust_branches = Vec::new();
    for b_idx in 0..branches {
        let len = rng.below(4);
        let mut ob = String::new();
        let mut rb = String::new();
        // Occasionally emit standalone inline flags at start of branch
        if b_idx == 0 && rng.below(6) == 0 {
            let flags = [
                ("(?i)", "(?i-u)"),
                ("(?m)", "(?m)"),
                ("(?s)", "(?s)"),
                ("(?U)", "(?U)"),
                ("(?im)", "(?im-u)"),
                ("(?msU)", "(?msU)"),
            ];
            let (of, rf) = *rng.pick(&flags);
            ob.push_str(of);
            rb.push_str(rf);
        }
        for _ in 0..len {
            let (mut oa, mut ra) = if depth < 2 && rng.below(3) == 0 {
                let (oi, ri) = gen_pattern_ba(rng, depth + 1, group_id);
                match rng.below(6) {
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
                    4 => (format!("(?U:{oi})"), format!("(?U:{ri})")),
                    _ => (format!("(?ms:{oi})"), format!("(?ms:{ri})")),
                }
            } else {
                gen_atom_ba(rng)
            };
            let is_assert = matches!(oa.as_str(), "^" | "$" | "\\b" | "\\B" | "\\A" | "\\z");
            let q = if is_assert { "" } else { gen_quant_ba(rng) };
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

fn gen_haystack_ba(rng: &mut Rng) -> String {
    let chars = [
        'a', 'b', 'c', 'A', 'B', '0', '_', ' ', '\n', '\r', '€', 'ą', '😀', 'β',
    ];
    let n = rng.below(20);
    let mut s = String::new();
    for _ in 0..n {
        s.push(*rng.pick(&chars));
    }
    s
}

fn gen_replacement_ba(rng: &mut Rng, max_gid: usize) -> String {
    let pieces = [
        "X", "$0", "$1", "$2", "${1}0", "${0}", "$$", "$g1", "${g1}", "$99", "$bad", "$1a", "$",
        "€",
    ];
    let n = 1 + rng.below(4);
    let mut s = String::new();
    for _ in 0..n {
        if max_gid > 0 && rng.below(4) == 0 {
            let g = 1 + rng.below(max_gid);
            s.push_str(&format!("${{{g}}}"));
        } else {
            s.push_str(rng.pick(&pieces));
        }
    }
    s
}

/// `find`, `findAll` and `capturesIter` are three entry points into one engine: group 0 of
/// every captures item must be the span the plain search reports.
fn self_inconsistency(got: &str) -> Option<String> {
    let field = |name: &str| -> Option<&str> {
        got.split('|').find_map(|f| f.strip_prefix(name))
    };
    let f = field("F:")?;
    let all = field("ALL:")?;
    let caps = field("CAPS:")?;
    let first_all = all.split(',').next().unwrap_or("");
    let want_first = if f == "NONE" { "" } else { f };
    if first_all != want_first {
        return Some(format!("find={f} but findAll starts with {first_all:?}"));
    }
    let g0: Vec<&str> = if caps.is_empty() {
        vec![]
    } else {
        caps.split(';').map(|c| c.split(',').next().unwrap_or("")).collect()
    };
    let all_v: Vec<&str> = if all.is_empty() { vec![] } else { all.split(',').collect() };
    if g0 != all_v {
        return Some(format!("findAll={all_v:?} but capturesIter group 0 = {g0:?}"));
    }
    None
}

#[test]
fn ba_differential_fuzz_against_rust_regex() {
    let mut p = make_prog(50_000_000);
    let mut rng = Rng(fuzz_seed::seed("ba_std_regex_diff", 0xBA57_D2E6_0000_0001) | 1);

    let mut tested = 0usize;
    let mut failures = Vec::new();
    for _ in 0..400 {
        let mut gid = 0usize;
        let (oxi_pat, rust_pat) = gen_pattern_ba(&mut rng, 0, &mut gid);
        // Wrap rust_pat in `(?-u:...)`? No, individual ASCII constructs already use (?-u:...),
        // except standalone `(?i)` which uses `(?i-u)`.
        // Wait: if `(?i)` is active and a non-ASCII char like `ą` is in rust_pat, (?-u) prevents
        // Unicode case folding in Rust too!
        let Ok(rust_re) = RustRegex::new(&rust_pat) else {
            continue;
        };
        tested += 1;
        for _ in 0..2 {
            let text = gen_haystack_ba(&mut rng);
            let rc = int(&p.call("eval_full", &[ox_str(&encode_pair(&oxi_pat, &text))]));
            let got = out_str(&mut p);
            let want = rust_eval_full(&rust_re, &text);
            if let Some(why) = self_inconsistency(&got) {
                failures.push(format!(
                    "SELF-INCONSISTENT oxi={oxi_pat:?} text={text:?}: {why}\n  got : {got}"
                ));
            }
            if rc != 0 || got != want {
                failures.push(format!(
                    "FULL oxi={oxi_pat:?} rust={rust_pat:?} text={text:?}\n  got : (rc={rc}) {got}\n  want: {want}"
                ));
                if failures.len() >= 15 {
                    break;
                }
            }
            let rep = gen_replacement_ba(&mut rng, gid);
            let rrc = int(&p.call(
                "eval_replace_all",
                &[ox_str(&encode_triple(&oxi_pat, &text, &rep))],
            ));
            let rgot = out_str(&mut p);
            let rwant = format!(
                "{}\x1e{}",
                rust_re.replace(&text, rep.as_str()),
                rust_re.replace_all(&text, rep.as_str())
            );
            if rrc != 0 || rgot != rwant {
                failures.push(format!(
                    "REP oxi={oxi_pat:?} rust={rust_pat:?} text={text:?} rep={rep:?}\n  got : (rc={rrc}) {rgot:?}\n  want: {rwant:?}"
                ));
                if failures.len() >= 15 {
                    break;
                }
            }
        }
        if failures.len() >= 15 {
            break;
        }
    }
    eprintln!("[ba_diff_fuzz] tested {tested} patterns, failures={}", failures.len());
    assert!(
        failures.is_empty(),
        "Differential fuzz mismatches ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
    p.finish();
}


#[test]
fn ba_fuel_per_byte_profile() {
    let mut p = make_prog(500_000_000);

    // (label, pattern, chunk, is_redos)
    let patterns: &[(&str, &str, &str, bool)] = &[
        ("literal_miss", "needle", "aaaaaaaaaaaaaaaa", false),
        ("literal_ci_miss", "(?i)needle", "aaaaaaaaaaaaaaaa", false),
        ("iso_date_scan", "\\d{4}-\\d{2}-\\d{2}", "log entry 2026-12-05 ok! ", false),
        ("word_boundary", "\\b[a-zA-Z_]\\w*\\b", "foo_1 bar2 baz_3 123 !@# ", false),
        ("kv_captures", "(?P<k>[a-z]+)=(?P<v>\\d+)", "alpha=123 beta=456 gamma=789 ", false),
        ("redos_nested", "(a+)+$", "", true),
        ("utf8_dot_scan", "[^\\n]+", "zażółć gęślą jaźń €😀\n", false),
    ];

    eprintln!("\n=== FUEL PER BYTE PROFILE ===");
    for &(label, pat, chunk, is_redos) in patterns {
        assert_eq!(int(&p.call("bench_prepare", &[ox_str(pat)])), 0, "prepare {label}");
        let mut prev_fpb = 0.0f64;
        for &sz in &[256usize, 1024, 4096] {
            let (bytes, f_find, f_all) = if is_redos {
                let _ = p.call("bench_run_find_redos", &[Value::I32(sz as i32)]);
                let ff = p.rt.last_fuel_used();
                let _ = p.call("bench_run_findall_redos", &[Value::I32(sz as i32)]);
                let fa = p.rt.last_fuel_used();
                (sz + 1, ff, fa)
            } else {
                let reps = (sz / chunk.len()).max(1);
                let _ = p.call("bench_run_find_rep", &[ox_str(chunk), Value::I32(reps as i32)]);
                let ff = p.rt.last_fuel_used();
                let _ = p.call("bench_run_findall_rep", &[ox_str(chunk), Value::I32(reps as i32)]);
                let fa = p.rt.last_fuel_used();
                (chunk.len() * reps, ff, fa)
            };
            let fpb_find = (f_find as f64) / (bytes as f64);
            let fpb_all = (f_all as f64) / (bytes as f64);
            eprintln!(
                "  {label:<16} bytes={bytes:<5} find={f_find:<10} ({fpb_find:>6.1} f/B)  findAll={f_all:<10} ({fpb_all:>6.1} f/B)"
            );
            if sz == 4096 && prev_fpb > 0.0 {
                assert!(
                    fpb_find < prev_fpb * 1.5 + 50.0,
                    "{label}: find fuel/byte grew from {prev_fpb:.1} to {fpb_find:.1}"
                );
            }
            prev_fpb = fpb_find;
        }
    }
    p.finish();
}




fn check_same(p: &mut Prog, id: &str, pat: &str, rust_pat: &str, text: &str) {
    let rust_re = RustRegex::new(rust_pat).unwrap_or_else(|e| panic!("{id}: rust: {e}"));
    let rc = int(&p.call("eval_full", &[ox_str(&encode_pair(pat, text))]));
    let got = out_str(p);
    assert_eq!(rc, 0, "{id}: oxi compile failed for {pat:?}: {got}");
    assert_eq!(got, rust_eval_full(&rust_re, text), "{id}: {pat:?} on {text:?}");
    assert_eq!(self_inconsistency(&got), None, "{id}: find / findAll / captures disagree");
}

/// Regression tests for the findings fixed in this round; the expected value always comes
/// from the `regex` crate (patterns with `(?i)` are `(?i-u)` there: std/regex folds ASCII only).
#[test]
fn ba_regressions_after_fixes() {
    let mut p = make_prog(50_000_000);

    // BA-STD-RE-02: an inline flag lasts to the end of the enclosing group, across `|`.
    for (o, r, t) in [
        ("(?i)a|b", "(?i-u)a|b", "A B"),
        ("a|(?i)b|c", "a|(?i-u)b|c", "A B C"),
        ("(?s)a|.", "(?s)a|.", "\n"),
        ("(?U)a+|b+", "(?U)a+|b+", "aabb"),
        ("(?m)^a|b$", "(?m)^a|b$", "a\nb\nb"),
        ("(?:(?i)a|b)c|B", "(?:(?i-u)a|b)c|B", "Bc B"),
        ("x(?i:a|b)|c", "x(?i-u:a|b)|c", "xB C"),
    ] {
        check_same(&mut p, "RE-02", o, r, t);
    }

    // BA-STD-RE-03: `x*` over an expression that can be empty is `(x+)?`; and
    // BA-STD-RE-04: `x{n,m}` is `x^n (x (x ...)?)?`, so a skipped copy skips the later ones.
    for (pat, t) in [
        ("(a*?)*", "aaa"),
        ("(?:a|(b?))*", "a"),
        ("((?:|(a)))*", "a"),
        ("(a|)*", "aab"),
        ("(a*)*b", "aab"),
        ("(a*)+", "aa"),
        ("(a*){2,}", "aa"),
        ("(?:(a|)*|[^-]{0,2}){0,2}?b{2}", "AbbAbb"),
        ("(?:(a|)*|[^-]{0,2}|\\r+){0,2}?b{2}", "AbbAbb"),
        ("(a?){0,3}b", "aab"),
        ("(a|b){0,3}?c", "abc"),
        ("(\\b|a)*", "a a"),
        ("(?:$|a)*", "aa"),
    ] {
        check_same(&mut p, "RE-03/04", pat, pat, t);
    }

    // BA-STD-RE-06: class and escape parsing like regex-syntax.
    for (o, t) in [
        ("[]-a]", "]^_`ab-"),
        ("[^]-a]", "]^_`ab-"),
        ("[a-]", "a-b"),
        ("[-a]", "a-b"),
        ("[a-c-e]", "a-bde"),
        ("[\\d-]", "5-a"),
        ("}", "a}b"),
        ("a}", "a}}"),
        ("\\u{0000041}", "A"),
        ("\\x{41}", "A"),
        ("\\-\\_\\/\\!", "-_/!"),
    ] {
        check_same(&mut p, "RE-06", o, o, t);
    }

    // BA-STD-RE-06e: set operations and nested classes of `regex-syntax` are refused, not
    // read as literals (`[a-z&&[^aeiou]]` used to match "a", "&" and "[" ... plus a stray `]`).
    for pat in ["[a-z&&[^aeiou]]", "[a-z--[aeiou]]", "[a~~b]", "[a--]", "[--a]", "[[a-c]d]", "[[:alpha:]]", "[a[]"] {
        let rc = int(&p.call("compile_status", &[ox_str(pat)]));
        let msg = out_str(&mut p);
        assert_eq!(rc, 1, "{pat:?} must be refused, got {msg}");
        assert!(msg.contains("not supported"), "{pat:?}: {msg}");
    }

    // BA-STD-RE-10 (documented difference): `(a){0}` keeps its group, the crate drops it.
    assert_eq!(int(&p.call("compile_status", &[ox_str("(a){0}")])), 0);
    assert_eq!(out_str(&mut p), "OK:2");
    assert_eq!(RustRegex::new("(a){0}").unwrap().captures_len(), 1);

    // BA-STD-RE-11 (documented): case folding of `(?i)` is ASCII-only, like `\w` and `\b`.
    check_same(&mut p, "RE-11", "(?i)ab", "(?i-u)ab", "aB Ab");
    let rc = int(&p.call("eval_full", &[ox_str(&encode_pair("(?i)ą", "Ą"))]));
    assert_eq!(rc, 0);
    assert!(out_str(&mut p).starts_with("OK:0|F:NONE"), "(?i) must not fold non-ASCII in v0");

    // BA-STD-RE-09: the work buffers are shared by every search of one Regex.
    let cases = [
        ("(a)|b*", "aabaab", "bba"),
        ("\\w+|(\\d)", "ab 12 c", "9 9"),
        ("(?m)^(\\w*)$", "ab\n\ncd", "x\ny"),
    ];
    for (pat, t1, t2) in cases {
        let rr = RustRegex::new(pat).unwrap();
        let rc = int(&p.call("eval_interleave", &[ox_str(&encode_triple(pat, t1, t2))]));
        assert_eq!(rc, 0);
        let got = out_str(&mut p);
        let mut a = rr.find_iter(t1);
        let mut b = rr.captures_iter(t2);
        let mut want = Vec::new();
        loop {
            let (m, c) = (a.next(), b.next());
            if m.is_none() && c.is_none() {
                break;
            }
            let ms = m.map_or("_".to_string(), |m| format!("{}-{}", m.start(), m.end()));
            let cs = c.map_or("_".to_string(), |c| {
                (0..c.len())
                    .map(|g| c.get(g).map_or("_".to_string(), |m| format!("{}-{}", m.start(), m.end())))
                    .collect::<Vec<_>>()
                    .join(",")
            });
            want.push(format!("{ms}/{cs}"));
        }
        assert_eq!(got, want.join(";"), "interleaved iterators on {pat:?}");
    }
    for (pat, text) in [("(a)(b)?", "ab a ab"), ("\\d+|(x)", "1 22 x 333")] {
        let rr = RustRegex::new(pat).unwrap();
        let rc = int(&p.call("eval_reentrant", &[ox_str(&encode_pair(pat, text))]));
        assert_eq!(rc, 0);
        let got = out_str(&mut p);
        let want = rr.replace_all(text, |c: &regex::Captures| {
            match rr.captures(c.get(0).map_or("", |m| m.as_str())) {
                None => "n".to_string(),
                Some(i) => format!("y{}", i.len()),
            }
        });
        assert_eq!(got, want, "re-entrant callback on {pat:?}");
    }

    // BA-STD-RE-05: a pattern bomb is refused from the AST, not after building 4096 states.
    for pat in ["(a{1000}){1000}", "((a{100}){100}){100}", "(a{0,100}){100}", "(((a{30}){30}){30}){30}"] {
        assert_eq!(int(&p.call("compile_status", &[ox_str(pat)])), 1, "{pat}");
        let fuel = p.rt.last_fuel_used();
        assert!(fuel < 200_000, "bomb {pat:?} burned {fuel} fuel before it was refused");
    }
    // ... and a pattern just under the limit still compiles.
    let big = "a".repeat(4000);
    assert_eq!(int(&p.call("compile_status", &[ox_str(&big)])), 0);
    let big = "a".repeat(4096);
    assert_eq!(int(&p.call("compile_status", &[ox_str(&big)])), 1);

    p.finish();
}

/// Do the documented limits hold under the DEFAULT fuel budget (10M), not the generous budgets
/// the other tests use? Bombs and mid-size patterns do. A pattern of more than about 2300 bytes
/// runs out of fuel while it is still being parsed and compiled (RE-13 in the report, open:
/// the 16384-byte cap of `MAX_PATTERN_BYTES` is not reachable with the default budget).
#[test]
fn ba_limits_under_default_fuel() {
    let default_fuel = Limits::default().fuel_per_call;
    let mut p = make_prog(default_fuel);
    for n in [1000, 2000] {
        assert_eq!(int(&p.call("compile_repeat", &[Value::I32(n)])), 0, "a x {n}");
        let fuel = p.rt.last_fuel_used();
        eprintln!("[default-fuel] a x {n:<6} fuel={fuel}");
        assert!(fuel < default_fuel, "a x {n}");
    }
    for pat in ["(a{1000}){1000}", "((a{100}){100}){100}", "(a{0,100}){100}", "a{1000}{1000}"] {
        assert_eq!(int(&p.call("compile_status", &[ox_str(pat)])), 1, "{pat}");
        eprintln!("[default-fuel] {pat:<22} refused, fuel={}", p.rt.last_fuel_used());
    }
    let cases = [
        ("class x 100", format!("[{}]", "a-b".repeat(100))),
        ("(a) x 64", "(a)".repeat(64)),
        ("(?:a){1000}", "(?:a){1000}".to_string()),
    ];
    for (label, pat) in &cases {
        assert_eq!(int(&p.call("compile_status", &[ox_str(pat)])), 0, "{label}");
        eprintln!("[default-fuel] {label:<22} ok, fuel={}", p.rt.last_fuel_used());
    }
    p.finish();

    // The open finding, recorded and not asserted: where the default budget runs out.
    let mut q = make_prog(default_fuel);
    for n in [2500, 3000] {
        let outcome = q.rt.call_export("compile_repeat", &[Value::I32(n)]);
        eprintln!("[default-fuel] a x {n:<6} -> {}", if outcome.is_ok() { "compiled" } else { "OutOfFuel trap" });
        if outcome.is_err() {
            break;
        }
    }
}
