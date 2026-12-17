#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation, clippy::pedantic)]
//! 8.IR2 slice S7: *generated* array/loop modules on native w2c2 with `fuel: on`, with and without the bounds facts
//! (`OXI_FACTS=nonnull` behaviour against the production producers), each against the wasmi reference: identical
//! results and traps (an out-of-bounds access traps the same way at the same call), fuel never higher on either engine,
//! the native transcript equal to the wasmi one (`compare`).
//!
//! The generator composes loop templates over two `[i32]` arrays: a sum with the counter step in a continue block, the
//! step written in the body, `dst[i] += src[i]` (the other array keeps its check and traps when it is shorter), an index
//! bound by the other array's length, a loop that pushes to an array of the same type (facts must be refused) and one
//! that pushes to an array of another type (facts stay), and a counter that starts below zero.
//! `OXI_S7_NATIVE_MODULES` sets the number of modules (default 30).
use oxiscript_ir::facts::{produce, FactOptions};
use oxiscript_ir::{parse_module, print_module};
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


fn template(kind: usize, i: usize, c: i32) -> String {
    let sig = format!("func @g{i}(%d: [i32], %s: [i32], %k: i32) -> i32 {{\nentry0:\n  %z: i32 = const 0\n  %n: i32 = array.len %d\n  %cc: i32 = const {c}\n");
    match kind {
        // the step in a continue block
        0 => format!("{sig}  br head(%z, %cc)\nhead(%j: i32, %acc: i32):\n  %c: bool = lt %j, %n\n  br_if %c, body(), out(%acc)\nout(%r: i32):\n  ret %r\nbody:\n  %x: i32 = array.get %d, %j\n  %a2: i32 = add.wrap %acc, %x\n  br step(%j, %a2)\nstep(%j2: i32, %a3: i32):\n  %one: i32 = const 1\n  %j3: i32 = add %j2, %one\n  br head(%j3, %a3)\n}}\n"),
        // the step written in the body
        1 => format!("{sig}  br head(%z, %cc)\nhead(%j: i32, %acc: i32):\n  %c: bool = lt %j, %n\n  br_if %c, body(), out(%acc)\nout(%r: i32):\n  ret %r\nbody:\n  %x: i32 = array.get %d, %j\n  %a2: i32 = add.wrap %acc, %x\n  %one: i32 = const 1\n  %j2: i32 = add %j, %one\n  br head(%j2, %a2)\n}}\n"),
        // d[i] = d[i] + s[i]: the access of `s` keeps its check
        2 => format!("{sig}  br head(%z)\nhead(%j: i32):\n  %c: bool = lt %j, %n\n  br_if %c, body(), out()\nout():\n  ret %n\nbody:\n  %x: i32 = array.get %d, %j\n  %y: i32 = array.get %s, %j\n  %w: i32 = add.wrap %x, %y\n  %w2: i32 = add.wrap %w, %cc\n  array.set %d, %j, %w2\n  %one: i32 = const 1\n  %j2: i32 = add %j, %one\n  br head(%j2)\n}}\n"),
        // an index bound by the length of the other array: `d` keeps its check
        3 => format!("{sig}  %m: i32 = array.len %s\n  br head(%z, %cc)\nhead(%j: i32, %acc: i32):\n  %c: bool = lt %j, %m\n  br_if %c, body(), out(%acc)\nout(%r: i32):\n  ret %r\nbody:\n  %x: i32 = array.get %d, %j\n  %a2: i32 = add.wrap %acc, %x\n  %one: i32 = const 1\n  %j2: i32 = add %j, %one\n  br head(%j2, %a2)\n}}\n"),
        // a push to an array of the same type inside the loop: no fact
        4 => format!("{sig}  br head(%z, %cc)\nhead(%j: i32, %acc: i32):\n  %c: bool = lt %j, %n\n  br_if %c, body(), out(%acc)\nout(%r: i32):\n  ret %r\nbody:\n  %x: i32 = array.get %d, %j\n  array.push %s, %x\n  %a2: i32 = add.wrap %acc, %x\n  %one: i32 = const 1\n  %j2: i32 = add %j, %one\n  br head(%j2, %a2)\n}}\n"),
        // a push to an array of another type: the facts stay
        5 => format!("{sig}  %u: [u8] = array.new %z\n  br head(%z, %cc)\nhead(%j: i32, %acc: i32):\n  %c: bool = lt %j, %n\n  br_if %c, body(), out(%acc)\nout(%r: i32):\n  release %u\n  ret %r\nbody:\n  %x: i32 = array.get %d, %j\n  %b: u8 = const 1\n  array.push %u, %b\n  %a2: i32 = add.wrap %acc, %x\n  %one: i32 = const 1\n  %j2: i32 = add %j, %one\n  br head(%j2, %a2)\n}}\n"),
        // a counter that starts at a parameter (may be negative): no fact, the access traps when it is
        _ => format!("{sig}  br head(%k, %cc)\nhead(%j: i32, %acc: i32):\n  %c: bool = lt %j, %n\n  br_if %c, body(), out(%acc)\nout(%r: i32):\n  ret %r\nbody:\n  %x: i32 = array.get %d, %j\n  %a2: i32 = add.wrap %acc, %x\n  %one: i32 = const 1\n  %j2: i32 = add %j, %one\n  br head(%j2, %a2)\n}}\n"),
    }
}

/// An export `@e<i>(%a, %b) -> i32`: two arrays of `a % 8` and `b % 8` elements, the templates in `calls`, both released.
fn export(i: usize, calls: &[usize]) -> String {
    let mut s = format!("export func @e{i}(%a: i32, %b: i32) -> i32 {{\nentry0:\n  %z: i32 = const 0\n  %m: i32 = const 8\n  %la: i32 = rem %a, %m\n  %d: [i32] = array.new %la\n  %lb: i32 = rem %b, %m\n  %s: [i32] = array.new %lb\n");
    let mut acc = "z".to_string();
    for (k, g) in calls.iter().enumerate() {
        s.push_str(&format!("  %t{k}: i32 = call @g{g}(%d, %s, %b)\n  %q{k}: i32 = add.wrap %{acc}, %t{k}\n"));
        acc = format!("q{k}");
    }
    s.push_str(&format!("  release %d\n  release %s\n  ret %{acc}\n}}\n"));
    s
}

fn array_module(seed: u64) -> String {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut text = String::from("oxiir 2\nmodule \"s7\"\n");
    let n = 2 + r.below(3);
    for i in 0..n {
        text.push_str(&template(r.below(7), i, (r.below(41) as i32) - 20));
    }
    for e in 0..2 {
        let calls: Vec<usize> = (0..1 + r.below(2)).map(|_| r.below(n)).collect();
        text.push_str(&export(e, &calls));
    }
    text
}

#[test]
fn generated_array_loop_modules_agree_with_and_without_bounds_facts() {
    let Some(tc) = toolchain() else { return };
    let n: u64 = std::env::var("OXI_S7_NATIVE_MODULES").ok().and_then(|v| v.parse().ok()).unwrap_or(30);
    let (mut calls, mut builds, mut dearer, mut traps, mut compared, mut cheaper, mut kept, mut rolled) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut fuel_off, mut fuel_on, mut changed, mut check_runs) = (0u64, 0u64, 0usize, 0usize);
    for seed in 0..n {
        let text = array_module(seed + 1);
        let base = parse_module(&text).unwrap_or_else(|e| panic!("seed {seed}: {e}\n{text}"));
        assert_eq!(oxiscript_ir::verify(&base), vec![], "seed {seed}\n{text}");
        // off: the facts of slice S5 only (OXI_FACTS=nonnull); on: production
        let mut off = base.clone();
        produce(&mut off, FactOptions::NONNULL_ONLY);
        let mut on = base.clone();
        let st = produce(&mut on, FactOptions::PRODUCTION);
        assert_eq!(oxiscript_ir::verify(&on), vec![], "seed {seed}: the producer's output must verify\n{}", print_module(&on));
        kept += st.bounds_kept;
        rolled += st.bounds_rolled_back;
        // the `#check_facts` build (every fact kind, an `assert.fact` at every refine and at every use of an `inbounds`
        // fact): the transcripts of the module without facts, no assert fires
        let mut chk = base.clone();
        produce(&mut chk, FactOptions::CHECK);
        assert_eq!(oxiscript_ir::verify(&chk), vec![], "seed {seed}: the check build must verify\n{}", print_module(&chk));
        for opt in [0u8, 1] {
            let co = CompileOptions { opt, instrument_fuel: true, ..CompileOptions::default() };
            let (w_off, w_on) = (compile(&off, &co).unwrap(), compile(&on, &co).unwrap());
            changed += usize::from(w_off != w_on);
            let w_chk = compile(&chk, &co).unwrap();
            let e_on = build_exe(&tc, &w_on, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("seed {seed}: build: {e}"));
            let e_off = build_exe(&tc, &w_off, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("seed {seed}: build: {e}"));
            let mut ss = Vec::new();
            for e in ["e0", "e1"] {
                for (a, b) in [(0i32, 0i32), (3, 3), (5, 2), (2, 5), (7, 7), (1, 0), (-1, 3), (4, -2), (6, 4), (i32::MIN, 1)] {
                    ss.push(Script { calls: vec![Call { name: e.to_string(), args: vec![Arg::i32(a), Arg::i32(b)] }], fuel: Some(50_000_000), report_fuel: true, ..Script::default() });
                }
            }
            for (ci, s) in ss.iter().enumerate() {
                let (r_off, r_on) = (run_reference(&w_off, s).unwrap(), run_reference(&w_on, s).unwrap());
                assert_eq!(without_fuel(&r_off), without_fuel(&r_on), "seed {seed} opt {opt} call {ci}: wasmi transcripts differ with facts\n{text}");
                let r_chk = run_reference(&w_chk, s).unwrap();
                assert_eq!(without_fuel(&r_off), without_fuel(&r_chk), "seed {seed} opt {opt} call {ci}: the #check_facts build behaves differently\n{}", print_module(&chk));
                check_runs += 1;
                let (n_off, n_on) = (run_native(&e_off.path, s).unwrap(), run_native(&e_on.path, s).unwrap());
                assert_eq!(without_fuel(&n_off.lines), without_fuel(&n_on.lines), "seed {seed} opt {opt} call {ci}: native transcripts differ with facts\n{text}");
                compare(&r_on, &n_on.lines).unwrap_or_else(|e| panic!("seed {seed} opt {opt} call {ci}: native against wasmi: {e}\n{r_on:?}\n{:?}", n_on.lines));
                compared += 1;
                traps += usize::from(r_on.iter().any(|l| l.starts_with("trap")));
                for (x, y) in fuel_lines(&n_off.lines).iter().zip(&fuel_lines(&n_on.lines)).chain(fuel_lines(&r_off).iter().zip(&fuel_lines(&r_on))) {
                    dearer += usize::from(y > x);
                    assert!(y <= x, "seed {seed} opt {opt} call {ci}: fuel {y} with the bounds facts, {x} without\n{text}");
                }
                for (x, y) in fuel_lines(&n_off.lines).iter().zip(&fuel_lines(&n_on.lines)) {
                    cheaper += usize::from(y < x);
                    fuel_off += x;
                    fuel_on += y;
                }
            }
            builds += 2;
            calls += ss.len();
        }
    }
    eprintln!("native array modules: {n} modules, {builds} native builds, {calls} calls, {compared} compared (S5 facts against production, wasmi and native, native against wasmi; {traps} trapping), {changed} compilations with different Wasm, loops kept {kept} rolled back {rolled}, {check_runs} #check_facts runs (no assert fired), {cheaper} native calls cheaper, native fuel {fuel_off} -> {fuel_on}, {dearer} dearer");
    assert!(kept > 0 && cheaper > 0, "the generator never produced a bounds fact");
}
