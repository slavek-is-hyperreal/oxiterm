#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation, clippy::pedantic)]
//! 8.Perf.2e: *generated call-heavy* modules on native w2c2 with `fuel: on`, with the small-function inliner off and on
//! (every call-site policy, one block and several blocks), each against the wasmi reference: identical results and traps (a
//! trap in a callee is the same trap at the same call), no leak report difference, the native transcript equal to the wasmi
//! one (`compare`), and for the default policy fuel never higher than with the inliner off on either engine.
//!
//! The generator composes loops over `Node` objects and an `[i32]` array that call small callees of every ownership shape:
//! a getter (borrowed parameter), a setter, a constructor (owned result), a trapping add, a bounds-checked read, an
//! identity that returns its parameter (retained), a `link` that stores a borrowed parameter into another object (cycle
//! closing when both are the same), and an `abs` of several blocks. `OXI_P2E_NATIVE_MODULES` sets the number of modules
//! (default 12).
use oxiscript_ir::inline::{InlineOptions, SitePolicy};
use oxiscript_ir::{opt, parse_module, print_module};
use oxiscript_native::{build_exe, compare, run_native, run_reference, Arg, BuildOptions, Call, Script, Toolchain};
use oxiscript_wasm::{compile, CompileOptions};
use std::process::Command;

fn toolchain() -> Option<Toolchain> {
    if std::env::var("OXI_NATIVE_HOST_LIB").is_err() {
        let _ = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())).args(["build", "-p", "oxiscript-native-host"]).status();
    }
    match Toolchain::discover() {
        Ok(t) => Some(t),
        Err(e) => {
            assert!(std::env::var("OXI_REQUIRE_W2C2").is_err(), "OXI_REQUIRE_W2C2 is set but the toolchain is missing: {e}");
            eprintln!("SKIPPED (not gate evidence): w2c2 toolchain unavailable: {e}");
            None
        }
    }
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn fuel_lines(lines: &[String]) -> Vec<u64> {
    lines.iter().filter_map(|l| l.strip_prefix("fuel ").and_then(|r| r.split_whitespace().nth(1)).and_then(|n| n.parse().ok())).collect()
}

fn without_fuel(lines: &[String]) -> Vec<&String> {
    lines.iter().filter(|l| !l.starts_with("fuel ")).collect()
}

const CALLEES: &str = r#"oxiir 2
module "p2e"
type Node = struct { v: i32, next: ref Node? }
func @get(%n: ref Node) -> i32 {
entry:
  %v: i32 = getfield Node.v %n
  ret %v
}
func @set(%n: ref Node, %v: i32) -> void {
entry:
  setfield Node.v %n, %v
  ret
}
func @mk(%v: i32) -> ref Node {
entry:
  %n: ref Node = alloc Node
  setfield.init Node.v %n, %v
  ret %n
}
func @bump(%n: ref Node, %k: i32) -> i32 {
entry:
  %v: i32 = getfield Node.v %n
  %w: i32 = add %v, %k
  setfield Node.v %n, %w
  ret %w
}
func @pick(%a: [i32], %i: i32) -> i32 {
entry:
  %x: i32 = array.get %a, %i
  ret %x
}
func @ident(%n: ref Node) -> ref Node {
entry:
  retain %n
  ret %n
}
func @link(%a: ref Node, %b: ref Node) -> void {
entry:
  retain %b
  %o: ref Node? = opt %b
  setfield Node.next %a, %o
  ret
}
func @abs(%x: i32) -> i32 {
entry:
  %z: i32 = const 0
  %c: bool = lt %x, %z
  br_if %c, neg(), pos()
neg:
  %n: i32 = neg.wrap %x
  ret %n
pos:
  ret %x
}
"#;

/// One loop body fragment: the lines, and the name of the new accumulator.
fn fragment(kind: usize, k: usize, acc: &str) -> (String, String) {
    let q = format!("q{k}");
    let s = match kind {
        0 => format!("  %t{k}: i32 = call @get(%n)\n  %{q}: i32 = add.wrap %{acc}, %t{k}\n"),
        1 => format!("  %t{k}: i32 = call @bump(%m, %a)\n  %{q}: i32 = add.wrap %{acc}, %t{k}\n"),
        2 => format!("  call @set(%n, %j)\n  %{q}: i32 = add.wrap %{acc}, %j\n"),
        3 => format!("  %t{k}: i32 = call @pick(%arr, %j)\n  %{q}: i32 = add.wrap %{acc}, %t{k}\n"),
        4 => format!("  %i{k}: ref Node = call @ident(%n)\n  %t{k}: i32 = call @get(%i{k})\n  release %i{k}\n  %{q}: i32 = add.wrap %{acc}, %t{k}\n"),
        5 => format!("  %t{k}: i32 = call @abs(%b)\n  %{q}: i32 = add.wrap %{acc}, %t{k}\n"),
        _ => format!("  %t{k}: i32 = call @get(%m)\n  %u{k}: i32 = call @get(%n)\n  %v{k}: i32 = add.wrap %t{k}, %u{k}\n  %{q}: i32 = add.wrap %{acc}, %v{k}\n"),
    };
    (s, q)
}

fn export(e: usize, r: &mut Rng) -> String {
    let len = 1 + r.below(6);
    let trips = 1 + r.below(8);
    let mut s = format!(
        "export func @e{e}(%a: i32, %b: i32) -> i32 {{\nentry0:\n  %z: i32 = const 0\n  %ln: i32 = const {len}\n  %arr: [i32] = array.new %ln\n  %n: ref Node = call @mk(%a)\n  %m: ref Node = call @mk(%b)\n  %cnt: i32 = const {trips}\n  br head(%z, %z)\nhead(%j: i32, %acc: i32):\n  %c: bool = lt %j, %cnt\n  br_if %c, body(), out(%acc)\nout(%r: i32):\n"
    );
    // the tail: a cycle closed through a callee (both ways), a trap-free read, everything released
    match r.below(3) {
        0 => s.push_str("  call @link(%n, %n)\n"),
        1 => s.push_str("  call @link(%n, %m)\n  call @link(%m, %n)\n"),
        _ => {}
    }
    s.push_str("  %fin: i32 = call @get(%n)\n  %r2: i32 = add.wrap %r, %fin\n  release %n\n  release %m\n  release %arr\n  ret %r2\nbody:\n");
    let mut acc = "acc".to_string();
    for k in 0..1 + r.below(4) {
        let (f, q) = fragment(r.below(7), k, &acc);
        s.push_str(&f);
        acc = q;
    }
    s.push_str(&format!("  %one: i32 = const 1\n  %j2: i32 = add %j, %one\n  br head(%j2, %{acc})\n}}\n"));
    s
}

fn module(seed: u64) -> String {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut text = CALLEES.to_string();
    for e in 0..2 {
        text.push_str(&export(e, &mut r));
    }
    text
}

fn arms() -> Vec<(&'static str, InlineOptions, bool)> {
    vec![
        ("off", InlineOptions::OFF, false),
        ("head", InlineOptions::DEFAULT, true),
        ("any", InlineOptions { sites: SitePolicy::Any, ..InlineOptions::DEFAULT }, false),
        ("any-multi", InlineOptions { sites: SitePolicy::Any, multi_block: true, ..InlineOptions::DEFAULT }, false),
    ]
}

#[test]
fn generated_call_heavy_modules_agree_with_and_without_the_inliner() {
    let Some(tc) = toolchain() else { return };
    let n: u64 = std::env::var("OXI_P2E_NATIVE_MODULES").ok().and_then(|v| v.parse().ok()).unwrap_or(12);
    let (mut calls, mut builds, mut traps, mut compared, mut inlined, mut dearer) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut fuel_off, mut fuel_on) = (0u64, 0u64);
    for seed in 0..n {
        let text = module(seed + 1);
        let base = parse_module(&text).unwrap_or_else(|e| panic!("seed {seed}: {e}\n{text}"));
        assert_eq!(oxiscript_ir::verify(&base), vec![], "seed {seed}\n{text}");
        let mut scripts = Vec::new();
        for e in ["e0", "e1"] {
            for (a, b) in [(0i32, 0i32), (3, 3), (5, 2), (2, 5), (7, -7), (1, 0), (-1, 3), (i32::MAX, 1), (4, i32::MAX), (6, 4)] {
                scripts.push(Script { calls: vec![Call { name: e.to_string(), args: vec![Arg::i32(a), Arg::i32(b)] }], fuel: Some(50_000_000), report_fuel: true, ..Script::default() });
            }
        }
        for opt_level in [0u8, 1] {
            let co = CompileOptions { opt: opt_level, instrument_fuel: true, ..CompileOptions::default() };
            let mut reference: Option<Vec<Vec<String>>> = None;
            let mut off_fuel: Option<(Vec<u64>, Vec<u64>)> = None;
            for (name, inl, fuel_gate) in arms() {
                if opt_level == 0 && name != "off" {
                    continue;
                }
                let mut m = base.clone();
                let st = opt::optimize_with(&mut m, opt_level, &inl);
                inlined += st.inline.inlined;
                assert_eq!(opt::check_module(&m), Vec::<String>::new(), "seed {seed} arm {name}: the model must explain every function\n{}", print_module(&m));
                assert_eq!(oxiscript_ir::verify(&m), vec![], "seed {seed} arm {name}\n{}", print_module(&m));
                let wasm = compile(&m, &co).unwrap_or_else(|e| panic!("seed {seed} arm {name}: {e:?}\n{}", print_module(&m)));
                let exe = build_exe(&tc, &wasm, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("seed {seed} arm {name}: build: {e}"));
                builds += 1;
                let mut transcripts = Vec::new();
                let (mut ref_fuel, mut nat_fuel) = (Vec::new(), Vec::new());
                for (ci, s) in scripts.iter().enumerate() {
                    let r = run_reference(&wasm, s).unwrap();
                    let nat = run_native(&exe.path, s).unwrap();
                    compare(&r, &nat.lines).unwrap_or_else(|e| panic!("seed {seed} opt {opt_level} arm {name} call {ci}: native against wasmi: {e}\n{r:?}\n{:?}\n{text}", nat.lines));
                    traps += usize::from(r.iter().any(|l| l.starts_with("trap")));
                    compared += 1;
                    calls += 1;
                    ref_fuel.extend(fuel_lines(&r));
                    nat_fuel.extend(fuel_lines(&nat.lines));
                    transcripts.push(without_fuel(&r).into_iter().cloned().collect::<Vec<_>>());
                }
                match &reference {
                    None => reference = Some(transcripts),
                    Some(t) => assert_eq!(t, &transcripts, "seed {seed} opt {opt_level} arm {name}: transcripts differ from the first arm\n{text}"),
                }
                if name == "off" && opt_level == 1 {
                    off_fuel = Some((ref_fuel.clone(), nat_fuel.clone()));
                }
                if fuel_gate {
                    let (rf, nf) = off_fuel.as_ref().expect("off arm first");
                    for (x, y) in rf.iter().zip(&ref_fuel).chain(nf.iter().zip(&nat_fuel)) {
                        dearer += usize::from(y > x);
                        assert!(y <= x, "seed {seed} arm {name}: fuel {y} with the inliner, {x} without\n{text}");
                    }
                    fuel_off += nf.iter().sum::<u64>();
                    fuel_on += nat_fuel.iter().sum::<u64>();
                }
            }
        }
    }
    eprintln!("native call-heavy modules: {n} modules, {builds} native builds, {calls} calls ({compared} compared with wasmi, {traps} trapping), {inlined} sites inlined, native fuel off {fuel_off} -> on {fuel_on}, {dearer} calls dearer");
    assert!(inlined > 0, "the generator never produced an inlinable call");
}
