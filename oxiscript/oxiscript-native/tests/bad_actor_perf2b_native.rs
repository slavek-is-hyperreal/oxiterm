#![allow(clippy::needless_raw_string_hashes, clippy::format_push_string, clippy::doc_markdown, clippy::cast_possible_truncation, clippy::many_single_char_names, clippy::unreadable_literal, clippy::format_collect)]
//! BAD ACTOR 8.Perf.2b: class-graph programs compiled at opt 1 (rule R5 removed) run under wasmi and
//! as w2c2 native executables; transcripts (results, traps, leak count after deinit) must be identical.
//! Report: `docs/stages/8.Perf/bad-actor-perf2b.md`.
//!
//! Needs the w2c2 toolchain (`scripts/w2c2/fetch.sh`, `OXI_W2C2_SRC`); without it the test SKIPS
//! loudly (`OXI_REQUIRE_W2C2=1` makes that a failure). `OXI_BA_NATIVE_N` sets the number of programs.

use oxiscript_native::{build_exe, compare, run_native, run_reference, Arg, BuildOptions, Call, Script, Toolchain};

fn toolchain() -> Option<Toolchain> {
    if std::env::var("OXI_NATIVE_HOST_LIB").is_err() {
        let _ = std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())).args(["build", "-p", "oxiscript-native-host"]).status();
    }
    match Toolchain::discover() {
        Ok(t) => Some(t),
        Err(e) => {
            assert!(std::env::var("OXI_REQUIRE_W2C2").is_err(), "OXI_REQUIRE_W2C2 is set but the toolchain is missing: {e}");
            eprintln!("SKIPPED (not evidence): w2c2 toolchain unavailable: {e}");
            None
        }
    }
}

struct Lcg(u64);
impl Lcg {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % n
    }
}

const DECL: &str = r#"
class N {
  a: N | null; b: N | null; v: i32; arr: N[]; f: (() => i32) | null;
  constructor(v: i32) { this.a = null; this.b = null; this.v = v; this.arr = []; this.f = null; }
  bump(): i32 { this.v = this.v + 1; return this.v; }
  selfLink(): void { this.a = this; }
}
let gN: N | null = null;
function swapA(o: N, x: N): i32 {
  const old = o.a;
  o.a = x;
  if (old !== null) { return old.v; }
  return -1;
}
function dropG(): i32 {
  const g = gN;
  gN = null;
  if (g !== null) { return g.v; }
  return 0;
}
"#;

/// The statement shapes of `oxiscript-lower/tests/bad_actor_perf2b.rs` (generated class graphs).
fn stmt(r: &mut Lcg, k: usize) -> String {
    let i = r.below(4);
    let j = r.below(4);
    let c = k * 100 + r.below(100) as usize;
    let v = c % 1000;
    match r.below(20) {
        0 => format!("x{i}.a = x{j};"),
        1 => format!("x{i}.b = x{j}.a;"),
        2 => format!("x{i}.arr.push(x{j});"),
        3 => format!("x{i} = new N({v});"),
        4 => format!("x{i} = x{j};"),
        5 => format!("s = s + x{i}.v;"),
        6 => format!("const t{c} = x{i}.a; if (t{c} !== null) {{ s = s + t{c}.v; t{c}.v = t{c}.v + 1; }}"),
        7 => format!("if (x{i}.arr.length > 0) {{ const e{c} = x{i}.arr[0]; s = s + e{c}.v; x{i}.arr[0] = x{j}; s = s + e{c}.v; }}"),
        8 => format!("const o{c} = x{i}.a; x{i}.a = x{j}; if (o{c} !== null) {{ s = s + o{c}.v; }}"),
        9 => format!("x{i}.a = null; x{i}.b = null;"),
        10 => format!("const k{c} = x{i}; x{i}.f = (): i32 => k{c}.v + {c}; const h{c} = x{i}.f; if (h{c} !== null) {{ s = s + h{c}(); }}"),
        11 => format!("s = s + swapA(x{i}, x{j});"),
        12 => format!("gN = x{i}; s = s + dropG();"),
        13 => format!("gN = x{i}; x{i} = new N({v}); s = s + dropG();"),
        14 => format!("s = s + x{i}.bump();"),
        15 => format!("x{i}.selfLink();"),
        16 => format!("const p{c} = x{i}.arr.pop(); if (p{c} !== null) {{ s = s + p{c}.v; }}"),
        17 => format!("x{i}.a = x{j}; x{j}.a = x{i}; x{i} = new N({v});"),
        18 => format!("const q{c} = x{i}.b; x{i}.b = null; if (q{c} !== null) {{ s = s + q{c}.v; }}"),
        _ => format!("const m{c} = x{i}.a?.v ?? 0; s = s + m{c};"),
    }
}

fn prog(seed: u64) -> String {
    let mut r = Lcg(seed);
    let n = 3 + r.below(10) as usize;
    let body: String = (0..n).map(|k| format!("    {}\n", stmt(&mut r, k))).collect();
    format!(
        "{DECL}\n@host export function f(n: i32): i32 {{\n  let s = 0;\n  let x0 = new N(1); let x1 = new N(2); let x2 = new N(3); let x3 = new N(4);\n  for (let it = 0; it < n; it++) {{\n{body}  }}\n  return s;\n}}\n"
    )
}

/// Generated class graphs at opt 1: wasmi and native agree on every call and on leaks after deinit.
#[test]
fn probe_p2b_native_generated_class_graphs() {
    let Some(tc) = toolchain() else { return };
    let count: u64 = std::env::var("OXI_BA_NATIVE_N").ok().and_then(|v| v.parse().ok()).unwrap_or(12);
    let opts = oxiscript_lower::Options { opt_level: 1, instrument_fuel: true, ..oxiscript_lower::Options::default() };
    let script = Script { calls: [0, 1, 3, 20].iter().map(|&a| Call { name: "f".into(), args: vec![Arg::i32(a)] }).collect(), ..Script::default() };
    for seed in 0..count {
        let src = prog(seed * 7919 + 17);
        let wasm = oxiscript_lower::compile_source(&src, &oxiscript_native_host::provided_interfaces(), &opts).unwrap_or_else(|e| panic!("compile: {e}\n{src}"));
        let exe = build_exe(&tc, &wasm, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("native build: {e}"));
        let r = run_reference(&wasm, &script).unwrap_or_else(|e| panic!("reference: {e}"));
        let n = run_native(&exe.path, &script).unwrap_or_else(|e| panic!("native run: {e}"));
        assert_eq!(n.exit_code, Some(0), "seed {seed}: native exit {:?}: {}\n{src}", n.exit_code, n.stderr);
        compare(&r, &n.lines).unwrap_or_else(|e| panic!("seed {seed}: {e}\n wasmi {r:?}\n native {:?}\n{src}", n.lines));
    }
}
