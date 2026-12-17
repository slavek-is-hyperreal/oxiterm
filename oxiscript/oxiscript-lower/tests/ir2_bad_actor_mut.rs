#![allow(clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 BAD ACTOR round 1: mutation fuzzing of the compiler's own v2 IR (facts, capabilities, async poll and
//! cancel bodies, bridges). Real modules are compiled from OxiScript, printed, mutated as text (lines dropped,
//! duplicated or swapped, value names exchanged, constants changed, facts added) and handed to the verifier at every
//! level (`Core`, `Ownership`, `OwnershipStrict`) and, when it accepts one, to the fact producer and the Wasm code
//! generator. Nothing may panic (SG-2), and a module the producer changed must still verify (SG-1).
//!
//! `OXI_BA_MUT_N` = mutants per seed (default 300), `OXI_BA_MUT_SEED` = first seed (default 1).
mod common;
use common::*;
use oxiscript_ir as ir;
use std::panic::{catch_unwind, AssertUnwindSafe};

const SEEDS: &[&str] = &[
    r#"import { Log } from "host:log";

struct P {
  xs: i32[];
  name: string;
}

function sum(a: i32[]): i32 {
  let s: i32 = 0;
  for (let i = 0; i < a.length; i++) {
    s = s + a[i];
  }
  return s;
}

function bytes(t: string): i32 {
  let s: i32 = 0;
  const b = t.bytes();
  for (const x of b) {
    s = s + (x as i32);
  }
  return s;
}

function grow(p: P): void {
  p.xs.push(p.xs.length);
}

function maybe(p: P | null): i32 {
  if (p !== null) {
    return p.xs.length;
  }
  return 0;
}

export function main(log: Log): void {
  const p: P = { xs: [1, 2, 3], name: "n" };
  grow(p);
  const k = (x: i32): i32 => x + sum(p.xs);
  log.write(2, `${sum(p.xs)} ${bytes(p.name)} ${maybe(p)} ${k(2)}`);
}
"#,
    r#"import { Log } from "host:log";

async function leaf(n: i32): i32 {
  return n + 1;
}

async function tick(n: i32): i32 {
  let s: i32 = 0;
  const xs: i32[] = [1, 2, 3];
  defer {
    s = s + n;
  }
  for (let i = 0; i < xs.length; i++) {
    s = s + await leaf(xs[i]);
  }
  return s + n;
}

export async function main(log: Log): void {
  const r = await tick(4);
  log.write(2, `${r}`);
}
"#,
];

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mutate(text: &str, r: &mut Rng) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let n = lines.len();
    let names: Vec<String> = text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '%' || c == '_' || c == '.')).filter(|w| w.starts_with('%') && w.len() > 1).map(str::to_string).collect();
    // half of the mutations land on the lines the v2 rules are about
    let hot: Vec<usize> = (0..n)
        .filter(|&i| ["refine", "array.", "str.", " lt ", " add ", "cap", "await", "br_if", "!{", "unopt", "is_null", "call "].iter().any(|k| lines[i].contains(k)))
        .collect();
    for _ in 0..1 + r.below(3) {
        let i = if !hot.is_empty() && r.below(2) == 0 { hot[r.below(hot.len())] } else { r.below(n) };
        match r.below(8) {
            0 => {
                lines.remove(i.min(lines.len() - 1));
            }
            1 => {
                let l = lines[i.min(lines.len() - 1)].clone();
                lines.insert(r.below(lines.len()), l);
            }
            2 => {
                let j = r.below(lines.len());
                let k = i.min(lines.len() - 1);
                lines.swap(k, j);
            }
            3 | 4 if !names.is_empty() => {
                // exchange one value name for another in one line
                let k = i.min(lines.len() - 1);
                let a = &names[r.below(names.len())];
                let b = &names[r.below(names.len())];
                if lines[k].contains(a.as_str()) {
                    lines[k] = lines[k].replacen(a.as_str(), b, 1);
                }
            }
            5 => {
                let k = i.min(lines.len() - 1);
                for (from, to) in [("const 0", "const -1"), ("const 1", "const 2"), ("lt ", "le "), ("ge(0)", "ge(-1)"), ("add ", "sub ")] {
                    if lines[k].contains(from) {
                        lines[k] = lines[k].replacen(from, to, 1);
                        break;
                    }
                }
            }
            6 => {
                // a fact added to a refine or a block parameter
                let k = i.min(lines.len() - 1);
                for (from, to) in [("{ge(0)}", "{ge(0), lt(2147483647)}"), ("{nonnull}", "{nonnull}"), ("i32!{", "i32!{ne(0), "), ("lt(%", "le(%")] {
                    if lines[k].contains(from) {
                        lines[k] = lines[k].replace(from, to);
                        break;
                    }
                }
            }
            _ => {
                let k = i.min(lines.len() - 1);
                let l = lines[k].clone();
                if let Some(p) = l.find(" = ") {
                    // a refined type on an arbitrary result
                    if let Some(c) = l[..p].rfind(": i32") {
                        lines[k] = format!("{}: i32!{{ge(0)}}{}", &l[..c], &l[c + 5..]);
                    }
                }
            }
        }
        if lines.is_empty() {
            break;
        }
    }
    let mut s = lines.join("\n");
    s.push('\n');
    s
}

fn levels() -> [ir::VerifyOptions; 4] {
    [
        ir::VerifyOptions::default(),
        ir::VerifyOptions { level: ir::VerifyLevel::Ownership, ..ir::VerifyOptions::default() },
        ir::VerifyOptions { level: ir::VerifyLevel::OwnershipStrict, ..ir::VerifyOptions::default() },
        ir::VerifyOptions { allow_raw_memory: true, allow_user_bridge: true, level: ir::VerifyLevel::OwnershipStrict },
    ]
}

#[test]
fn mutated_v2_ir_never_panics_and_facts_stay_verified() {
    let n: usize = std::env::var("OXI_BA_MUT_N").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let seed0: u64 = std::env::var("OXI_BA_MUT_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let mut texts: Vec<String> = Vec::new();
    let (runtime, debug_runtime) = test_runtime();
    for src in SEEDS {
        // with the producers (facts for the verifier) and without (loops for the producer)
        for facts in [Some(ir::facts::FactOptions::PRODUCTION), None] {
            let o = oxiscript_lower::Options { target: test_target(), runtime, debug_runtime, facts, ..oxiscript_lower::Options::default() };
            let out = oxiscript_lower::compile_source_output(src, &interfaces(), &o).unwrap_or_else(|e| panic!("{e}"));
            texts.push(ir::print_module(&out.module));
        }
    }
    let (mut parsed, mut accepted, mut produced) = (0usize, 0usize, 0usize);
    let mut panics: Vec<String> = Vec::new();
    for (si, text) in texts.iter().enumerate() {
        let mut r = Rng(seed0.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (si as u64 + 1));
        for _ in 0..n {
            let m_text = mutate(text, &mut r);
            let Ok(m) = ir::parse_module(&m_text) else { continue };
            parsed += 1;
            let mut core_ok = false;
            for (li, o) in levels().into_iter().enumerate() {
                match catch_unwind(AssertUnwindSafe(|| ir::verify_with(&m, o))) {
                    Ok(e) => {
                        if li == 0 {
                            core_ok = e.is_empty();
                        }
                    }
                    Err(_) => panics.push(format!("verify level {li}:\n{m_text}")),
                }
            }
            if !core_ok {
                continue;
            }
            accepted += 1;
            // the producer on a module the verifier accepted: its output must verify (Core)
            let mut g = m.clone();
            match catch_unwind(AssertUnwindSafe(|| ir::facts::produce(&mut g, ir::facts::FactOptions::PRODUCTION))) {
                Ok(st) => {
                    if st.funcs_changed > 0 {
                        produced += 1;
                        let e = ir::verify(&g);
                        assert!(e.is_empty(), "the producer broke a verified module: {e:#?}\n{m_text}");
                    }
                }
                Err(_) => {
                    // a panic of the SG-3 assertion is a model check of the producer (debug builds), still a finding
                    panics.push(format!("produce:\n{m_text}"));
                }
            }
            let copts = oxiscript_wasm::CompileOptions { interfaces: interfaces(), ..oxiscript_wasm::CompileOptions::default() };
            if catch_unwind(AssertUnwindSafe(|| oxiscript_wasm::compile(&m, &copts))).is_err() {
                panics.push(format!("compile:\n{m_text}"));
            }
        }
    }
    eprintln!("ir2 BA mutation: parsed {parsed}, accepted {accepted}, producer changed {produced}, panics {}", panics.len());
    if let Some(dir) = std::env::var_os("OXI_BA_MUT_DUMP") {
        for (i, p) in panics.iter().enumerate() {
            let _ = std::fs::write(std::path::Path::new(&dir).join(format!("panic{i}.txt")), p);
        }
    }
    assert!(panics.is_empty(), "{} panics; first:\n{}", panics.len(), panics.first().map_or("", String::as_str));
}
