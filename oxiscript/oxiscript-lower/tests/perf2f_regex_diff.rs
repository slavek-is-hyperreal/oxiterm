#![allow(clippy::pedantic)]
//! 8.Perf.2f differential: the parser and compiler of `std/regex` were rewritten to cost less fuel
//! (no `Result` or fragment object per node, one node per literal run). The compiled NFA must be
//! identical to the one of the version before the change (a copy in `fixtures/perf2f`), and so must
//! the error message and offset of a pattern that does not compile. Because the Pike VM reads only
//! that program, matching (results and fuel) is unchanged by construction.
mod common;
use common::*;
use oxiscript_check::MapLoader;
use oxiscript_lower::{compile_program, Options};
use oxiscript_runtime::{Grants, Limits, Value};

const OLD: &str = include_str!("fixtures/perf2f/regex_before_2f.oxs");
const NEW: &str = include_str!("../../std/regex.oxs");
/// Appended to both versions of the module: the compiled program of a pattern as text (the module's
/// private fields are not reachable from outside, so this repeats the pipeline of `Regex.compileWith`).
/// `spec` = one flag character (`'0' + bits`: 1 i, 2 m, 4 s, 8 U) followed by the pattern.
const DUMP: &str = r#"
// Test-only appendix (8.Perf.2f differential): the compiled program of `spec` as text.
// `spec` = one flag character (`'0' + bits`: 1 i, 2 m, 4 s, 8 U) followed by the pattern.
function joinInts(xs: i32[]): string {
  let s = "";
  let i: i32 = 0;
  while (i < xs.length) {
    s = `${s},${xs[i]}`;
    i++;
  }
  return s;
}

function errText(e: RegexError): string {
  return `E:${e.message}@${e.offset}`;
}

export function dumpNfa(spec: string): string {
  const fl = (byteAt(spec, 0) as i32) - 48;
  const pat = spec.slice(1, spec.byteLength);
  const opts = regexOptions((fl & 1) !== 0, (fl & 2) !== 0, (fl & 4) !== 0, (fl & 8) !== 0);
  // The pipeline of `Regex.compileWith`, with the parts it keeps in private fields shown.
  if (pat.byteLength > MAX_PATTERN_BYTES) {
    return "E:too long";
  }
  const parser = new Parser(pat, opts);
  const pr = parser.parse();
  switch (pr.kind) {
    case "err":
      return errText(pr.error);
    case "ok": {
      const rootId = pr.value;
      if (astNfaSize(parser.ast, rootId) >= (MAX_NFA_STATES as i64)) {
        return "E:nfa too big";
      }
      const compiler = new Compiler(parser.ast);
      const cr = compiler.compile(rootId);
      switch (cr.kind) {
        case "err":
          return errText(cr.error);
        case "ok": {
          const startId = cr.value;
          const sa = computeStartAnchored(compiler.ops, compiler.args, compiler.out1, compiler.out2, startId);
          const pb = sa ? -1 : computePrefixByte(compiler.ops, compiler.args, compiler.out1, compiler.out2, startId);
          let s = `S${startId} A${sa} P${pb} H${compiler.hasAsserts}`;
          s = `${s} ops${joinInts(compiler.ops)} args${joinInts(compiler.args)} o1${joinInts(compiler.out1)} o2${joinInts(compiler.out2)}`;
          let i: i32 = 0;
          while (i < parser.ast.classes.length) {
            const c = parser.ast.classes[i];
            s = `${s} C${c.negated}[${joinInts(c.los)}|${joinInts(c.his)}]`;
            i++;
          }
          i = 0;
          while (i < parser.captureNames.length) {
            const nm = parser.captureNames[i];
            s = `${s} N${nm === null ? "-" : nm}`;
            i++;
          }
          return s;
        }
      }
    }
  }
}
"#;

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
        (self.next() % n as u64) as usize
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len())]
    }
}

const LITS: &[&str] = &[
    "a", "b", "c", "x", "y", "Z", "0", "7", " ", "_", "-", "}", "]", "é", "日", "foo", "bar", "hello", "ab", "abc", "the quick",
    "#", ",", "=", ";", ":", "/",
];
const ATOMS: &[&str] = &[
    ".", "^", "$", "\\d", "\\w", "\\s", "\\D", "\\W", "\\S", "\\b", "\\B", "\\A", "\\z", "\\.", "\\\\", "\\n", "\\t", "\\x41",
    "\\u{e9}", "\\(", "\\[", "\\|", "\\*", "[a-z]", "[^abc]", "[a-c\\d]", "[]a]", "[a-]", "[0-9a-fA-F]", "[\\w.-]", "[^\\s,]", "[é-ü]",
    "[x]", "[a-zA-Z0-9._%+-]",
];
const QUANTS: &[&str] = &["*", "+", "?", "{2}", "{2,}", "{1,3}", "{0,2}", "*?", "+?", "??", "{2,3}?", "{0}"];
const FLAGS: &[&str] = &["(?i)", "(?m)", "(?s)", "(?U)", "(?i:", "(?-i)", "(?is)", "(?i-s:"];

fn gen(rng: &mut Rng, depth: usize) -> String {
    let mut s = String::new();
    let alts = if rng.below(4) == 0 { 2 + rng.below(3) } else { 1 };
    for a in 0..alts {
        if a > 0 {
            s.push('|');
        }
        let items = 1 + rng.below(6);
        for _ in 0..items {
            let mut atom = match rng.below(10) {
                0..=3 => rng.pick(LITS).to_string(),
                4..=6 => rng.pick(ATOMS).to_string(),
                7 if depth < 3 => {
                    let inner = gen(rng, depth + 1);
                    match rng.below(4) {
                        0 => format!("({inner})"),
                        1 => format!("(?:{inner})"),
                        2 => format!("(?P<n{}>{inner})", rng.below(3)),
                        _ => format!("(?<m{}>{inner})", rng.below(3)),
                    }
                }
                8 => {
                    let f = rng.pick(FLAGS);
                    if f.ends_with(':') {
                        format!("{f}{})", rng.pick(LITS))
                    } else {
                        f.to_string()
                    }
                }
                _ => rng.pick(LITS).to_string(),
            };
            if rng.below(3) == 0 {
                atom.push_str(rng.pick(QUANTS));
            }
            s.push_str(&atom);
        }
    }
    s
}

fn mutate(rng: &mut Rng, s: &str) -> String {
    let junk = ["(", ")", "[", "]", "*", "+", "?", "{", "}", "|", "\\", "^", "$", ".", "-", "&&", "~~", "--", "(?", "(?P<", "(?=", "\\p", "\\1", "{2,1}", "é"];
    let mut cs: Vec<char> = s.chars().collect();
    for _ in 0..1 + rng.below(2) {
        let at = if cs.is_empty() { 0 } else { rng.below(cs.len() + 1) };
        match rng.below(3) {
            0 if !cs.is_empty() && at < cs.len() => {
                cs.remove(at);
            }
            _ => {
                let j: Vec<char> = rng.pick(&junk).chars().collect();
                for (k, c) in j.into_iter().enumerate() {
                    cs.insert((at + k).min(cs.len()), c);
                }
            }
        }
    }
    cs.into_iter().collect()
}

fn build() -> (Vec<u8>, ()) {
    let mut m = std::collections::HashMap::new();
    m.insert("regex_old".to_string(), format!("{OLD}\n{DUMP}"));
    m.insert("regex_new".to_string(), format!("{NEW}\n{DUMP}"));
    let src = r#"
import { dumpNfa as dumpOld } from "./regex_old";
import { dumpNfa as dumpNew } from "./regex_new";
@host export function isErr(spec: string): i32 {
  return dumpNew(spec).startsWith("E:") ? 1 : 0;
}
@host export function same(spec: string): i32 {
  return dumpOld(spec) === dumpNew(spec) ? 1 : 0;
}
"#;
    let o = compile_program("main", src, &mut MapLoader(m), &interfaces(), &Options::default())
        .unwrap_or_else(|e| panic!("compile: {e}"));
    (o.wasm, ())
}

#[test]
fn compiled_program_equals_the_one_before_2f() {
    let (wasm, ()) = build();
    let env = env_with_limits(Limits { fuel_per_call: 200_000_000, ..Limits::default() });
    let mut rt = env.host.instantiate(&wasm, Grants::all()).unwrap();
    let cases: usize = std::env::var("OXI_P2F_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(3000);
    let mut rng = Rng(0x2f_5eed_0000_0001);
    let mut errs = 0usize;
    let mut total = 0usize;
    let fixed: Vec<String> = vec![
        "a".into(), "".into(), "abc".into(), "a*".into(), "a{2}b".into(), "(a)|b".into(), "a|".into(), "(?i)abc".into(),
        "(?i)ab(?-i)cd".into(), "\\d{4}-\\d{2}-\\d{2}".into(), "x{".into(), "ab{".into(), "ab}".into(), "a]".into(), "abé".into(),
        "éa".into(), "aé+".into(), "ab+c".into(), "ab*".into(), "ab?c".into(), "ab{2,3}".into(), "a\\|b".into(), "(?:ab)+".into(),
        "(".into(), ")".into(), "a)".into(), "*a".into(), "a**".into(), "a{2}{3}".into(), "(?i".into(), "(?=a)".into(), "[a".into(),
        "a".repeat(300), format!("{}b", "a".repeat(300)), format!("{}+", "ab".repeat(100)),
    ];
    let mut list: Vec<String> = fixed;
    for _ in 0..cases {
        let p = gen(&mut rng, 0);
        list.push(p.clone());
        if rng.below(2) == 0 {
            list.push(mutate(&mut rng, &p));
        }
    }
    for (i, p) in list.iter().enumerate() {
        for flags in [0u8, 1, 6, 8, 15].iter().take(if i % 4 == 0 { 5 } else { 1 }) {
            let spec = format!("{}{}", (b'0' + flags) as char, p);
            let r = rt.call_export("same", &[Value::Str(spec.clone())]).unwrap_or_else(|e| panic!("{spec:?}: {e}"));
            if r != vec![Value::I32(1)] {
                panic!("compiled program differs for flags {flags} pattern {p:?}");
            }
            if rt.call_export("isErr", &[Value::Str(spec)]).unwrap() == vec![Value::I32(1)] {
                errs += 1;
            }
            total += 1;
        }
    }
    // The corpus must exercise both outcomes, or the comparison would prove little.
    assert!(errs * 20 > total && errs * 10 < total * 9, "{errs} of {total} patterns are errors");
}
