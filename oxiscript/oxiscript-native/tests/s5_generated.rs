#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation, clippy::pedantic)]
//! 8.IR2 slice S5 (lead decision after S3): *generated* modules on native w2c2 with `fuel: on`, with and without the fact
//! producers, each against the wasmi reference: identical results and traps, fuel never higher on either engine, the native
//! transcript equal to the wasmi one (`compare`).
//!
//! Two generators. (1) Pointer modules: small OxiIR modules made of null-guard templates (a guarded `unopt`, nested guards,
//! a join block parameter, a loop with a guard in its body, an `unopt` on the null edge and an unguarded `unopt`, both of
//! which trap on a null operand) composed at random, behind exports that take only integers (the native driver exposes
//! scalar signatures): the module the lowering would make, with and without `facts::produce`. (2) The scalar modules of the
//! differential suite of `oxiscript-wasm`, run through the `#check_facts` producer (integer refines, each followed by an
//! `assert.fact`): the checks never fire, the results are those of the module without facts.
//! `OXI_S5_NATIVE_MODULES` sets the number of modules of each kind (default 30).
use oxiscript_ir::facts::{produce, FactOptions};
use oxiscript_ir::{parse_module, print_module, Const, Module, Ty};
use oxiscript_native::{build_exe, compare, run_native, run_reference, Arg, BuildOptions, Call, Script, Toolchain};
use oxiscript_wasm::{compile, CompileOptions};
use std::process::Command;

#[path = "../../oxiscript-wasm/tests/common/gen.rs"]
mod gen;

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
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn arg(c: &Const, t: &Ty) -> Arg {
    match c {
        Const::Bool(b) => Arg::i32(i32::from(*b)),
        Const::F32(b) => Arg::f32(f32::from_bits(*b)),
        Const::F64(b) => Arg::f64(f64::from_bits(*b)),
        Const::Int(v) => {
            if matches!(t, Ty::I64 | Ty::U64) {
                Arg::i64(*v as i64)
            } else {
                Arg::i32(*v as i64 as i32)
            }
        }
    }
}

fn fuel_lines(lines: &[String]) -> Vec<u64> {
    lines.iter().filter_map(|l| l.strip_prefix("fuel ").and_then(|r| r.split_whitespace().nth(1)).and_then(|n| n.parse().ok())).collect()
}

fn without_fuel(lines: &[String]) -> Vec<&String> {
    lines.iter().filter(|l| !l.starts_with("fuel ")).collect()
}

/// One script per call: a trap ends a native run (the wasmi runner goes on), so each call is its own run.
fn scripts(m: &Module) -> Vec<Script> {
    let mut v = Vec::new();
    for f in &m.funcs {
        let (params, _) = gen::sig_of(m, &f.name);
        if !f.export {
            continue;
        }
        let edges: Vec<Vec<Const>> = params.iter().map(gen::edge_consts).collect();
        for k in 0..4usize {
            let args = params.iter().zip(&edges).enumerate().map(|(i, (t, e))| arg(&e[(k + i) % e.len()], t)).collect();
            v.push(Script { calls: vec![Call { name: f.name.clone(), args }], fuel: Some(50_000_000), report_fuel: true, ..Script::default() });
        }
    }
    v
}

// ---- pointer modules ----------------------------------------------------------------------------------

/// A guard template: `@g<i>(%o: ref N?, %p: ref N?, %k: i32) -> i32`.
fn template(kind: usize, i: usize, c: i32) -> String {
    match kind {
        // guarded unopt
        0 => format!(
            "func @g{i}(%o: ref N?, %p: ref N?, %k: i32) -> i32 {{\nentry:\n  %c: bool = is_null %o\n  br_if %c, none(), some()\nsome:\n  %x: ref N = unopt %o\n  %v: i32 = getfield N.v %x\n  %c1: i32 = const {c}\n  %w: i32 = add.wrap %v, %c1\n  %r: i32 = add.wrap %w, %k\n  ret %r\nnone:\n  ret %k\n}}\n"
        ),
        // nested guards on two values, the inner one on the other edge
        1 => format!(
            "func @g{i}(%o: ref N?, %p: ref N?, %k: i32) -> i32 {{\nentry:\n  %c: bool = is_null %o\n  br_if %c, none(), some()\nsome:\n  %x: ref N = unopt %o\n  %v: i32 = getfield N.v %x\n  %d: bool = is_null %p\n  br_if %d, pn(%v), pv(%v)\npn(%a: i32):\n  %c1: i32 = const {c}\n  %r: i32 = sub.wrap %a, %c1\n  ret %r\npv(%b: i32):\n  %y: ref N = unopt %p\n  %u: i32 = getfield N.v %y\n  %r2: i32 = add.wrap %b, %u\n  ret %r2\nnone:\n  ret %k\n}}\n"
        ),
        // the guarded value flows through a join parameter that is unwrapped after the join
        2 => format!(
            "func @g{i}(%o: ref N?, %p: ref N?, %k: i32) -> i32 {{\nentry:\n  %c: bool = is_null %o\n  br_if %c, none(), some()\nsome:\n  br join(%o)\nnone:\n  %c1: i32 = const {c}\n  %r: i32 = add.wrap %k, %c1\n  ret %r\njoin(%j: ref N?):\n  %x: ref N = unopt %j\n  %v: i32 = getfield N.v %x\n  ret %v\n}}\n"
        ),
        // a loop with the guard in its body
        3 => format!(
            "func @g{i}(%o: ref N?, %p: ref N?, %k: i32) -> i32 {{\nentry:\n  %z: i32 = const 0\n  %m: i32 = const 8\n  %kk: i32 = rem %k, %m\n  br loop(%z, %z)\nloop(%i: i32, %acc: i32):\n  %cond: bool = lt %i, %kk\n  br_if %cond, body(), done()\nbody:\n  %c: bool = is_null %o\n  br_if %c, skip(), take()\ntake:\n  %x: ref N = unopt %o\n  %v: i32 = getfield N.v %x\n  %c1: i32 = const {c}\n  %a2: i32 = add.wrap %acc, %v\n  %a3: i32 = add.wrap %a2, %c1\n  br next(%a3)\nskip:\n  br next(%acc)\nnext(%acc2: i32):\n  %one: i32 = const 1\n  %i2: i32 = add.wrap %i, %one\n  br loop(%i2, %acc2)\ndone:\n  ret %acc\n}}\n"
        ),
        // unopt on the null edge: traps on a null operand, no fact
        4 => format!(
            "func @g{i}(%o: ref N?, %p: ref N?, %k: i32) -> i32 {{\nentry:\n  %c: bool = is_null %o\n  br_if %c, none(), some()\nsome:\n  %c1: i32 = const {c}\n  %r: i32 = add.wrap %k, %c1\n  ret %r\nnone:\n  %x: ref N = unopt %o\n  %v: i32 = getfield N.v %x\n  ret %v\n}}\n"
        ),
        // unguarded unopt of the second value after a guard on the first (the fact is about %o only)
        _ => format!(
            "func @g{i}(%o: ref N?, %p: ref N?, %k: i32) -> i32 {{\nentry:\n  %c: bool = is_null %o\n  br_if %c, none(), some()\nsome:\n  %x: ref N = unopt %o\n  %y: ref N = unopt %p\n  %v: i32 = getfield N.v %x\n  %u: i32 = getfield N.v %y\n  %c1: i32 = const {c}\n  %w: i32 = add.wrap %v, %u\n  %r: i32 = add.wrap %w, %c1\n  ret %r\nnone:\n  ret %k\n}}\n"
        ),
    }
}

/// An export `@e<i>(%a, %b) -> i32`: builds `o` (null when `a < 0`) and `p` (null when `b < 0`), calls the templates in
/// `calls` and releases both.
fn export(i: usize, calls: &[usize]) -> String {
    let mut s = format!(
        "export func @e{i}(%a: i32, %b: i32) -> i32 {{\nentry:\n  %z: i32 = const 0\n  %na: bool = lt %a, %z\n  br_if %na, mo(), so()\nmo:\n  %n1: ref N? = null\n  br ja(%n1)\nso:\n  %o1: ref N = alloc N\n  setfield N.v %o1, %a\n  %o2: ref N? = opt %o1\n  br ja(%o2)\nja(%o: ref N?):\n  %nb: bool = lt %b, %z\n  br_if %nb, mp(), sp()\nmp:\n  %m1: ref N? = null\n  br jb(%m1)\nsp:\n  %p1: ref N = alloc N\n  setfield N.v %p1, %b\n  %p2: ref N? = opt %p1\n  br jb(%p2)\njb(%p: ref N?):\n"
    );
    let mut acc = "z".to_string();
    for (k, g) in calls.iter().enumerate() {
        s.push_str(&format!("  %t{k}: i32 = call @g{g}(%o, %p, %b)\n  %s{k}: i32 = add.wrap %{acc}, %t{k}\n"));
        acc = format!("s{k}");
    }
    s.push_str(&format!("  release %o\n  release %p\n  ret %{acc}\n}}\n"));
    s
}

fn pointer_module(seed: u64) -> String {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut text = String::from("oxiir 2\nmodule \"s5\"\ntype N = struct { v: i32 }\n");
    let n = 2 + r.below(3);
    for i in 0..n {
        text.push_str(&template(r.below(6), i, (r.below(41) as i32) - 20));
    }
    for e in 0..2 {
        let calls: Vec<usize> = (0..1 + r.below(2)).map(|_| r.below(n)).collect();
        text.push_str(&export(e, &calls));
    }
    text
}

#[test]
fn generated_pointer_modules_agree_with_and_without_facts() {
    let Some(tc) = toolchain() else { return };
    let n: u64 = std::env::var("OXI_S5_NATIVE_MODULES").ok().and_then(|v| v.parse().ok()).unwrap_or(30);
    let (mut calls, mut builds, mut dearer_native, mut dearer_wasmi, mut traps, mut compared, mut cheaper, mut removed) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut fuel_off, mut fuel_on, mut wasmi_pairs) = (0u64, 0u64, 0usize);
    for seed in 0..n {
        let text = pointer_module(seed + 1);
        let off = parse_module(&text).unwrap_or_else(|e| panic!("seed {seed}: {e}\n{text}"));
        assert_eq!(oxiscript_ir::verify(&off), vec![], "seed {seed}\n{text}");
        let mut on = off.clone();
        let st = produce(&mut on, FactOptions::PRODUCTION);
        assert_eq!(oxiscript_ir::verify(&on), vec![], "seed {seed}: the producer's output must verify\n{}", print_module(&on));
        removed += st.unopt_nonnull;
        for opt in [0u8, 1] {
            let co = CompileOptions { opt, instrument_fuel: true, ..CompileOptions::default() };
            let (w_off, w_on) = (compile(&off, &co).unwrap(), compile(&on, &co).unwrap());
            let e_on = build_exe(&tc, &w_on, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("seed {seed}: build: {e}"));
            let e_off = build_exe(&tc, &w_off, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("seed {seed}: build: {e}"));
            // the argument sets of this generator: the signs decide null or not
            let ss: Vec<Script> = {
                let mut v = Vec::new();
                for e in ["e0", "e1"] {
                    for (a, b) in [(-1i32, -1i32), (-1, 3), (3, -1), (3, 5), (0, 0), (7, 2), (i32::MAX, 1), (i32::MIN, 4), (6, i32::MAX)] {
                        v.push(Script { calls: vec![Call { name: e.to_string(), args: vec![Arg::i32(a), Arg::i32(b)] }], fuel: Some(50_000_000), report_fuel: true, ..Script::default() });
                    }
                }
                v
            };
            for (ci, s) in ss.iter().enumerate() {
                let (r_off, r_on) = (run_reference(&w_off, s).unwrap(), run_reference(&w_on, s).unwrap());
                assert_eq!(without_fuel(&r_off), without_fuel(&r_on), "seed {seed} opt {opt} call {ci}: wasmi transcripts differ with facts\n{text}");
                let (n_off, n_on) = (run_native(&e_off.path, s).unwrap(), run_native(&e_on.path, s).unwrap());
                assert_eq!(without_fuel(&n_off.lines), without_fuel(&n_on.lines), "seed {seed} opt {opt} call {ci}: native transcripts differ with facts");
                compare(&r_on, &n_on.lines).unwrap_or_else(|e| panic!("seed {seed} opt {opt} call {ci}: native against wasmi: {e}\n{r_on:?}\n{:?}", n_on.lines));
                compared += 1;
                if r_on.iter().any(|l| l.starts_with("trap")) {
                    traps += 1;
                }
                let (a, b) = (fuel_lines(&n_off.lines), fuel_lines(&n_on.lines));
                assert_eq!(a.len(), b.len());
                for (x, y) in a.iter().zip(&b) {
                    dearer_native += usize::from(y > x);
                    cheaper += usize::from(y < x);
                    fuel_off += x;
                    fuel_on += y;
                }
                let (a, b) = (fuel_lines(&r_off), fuel_lines(&r_on));
                for (x, y) in a.iter().zip(&b) {
                    dearer_wasmi += usize::from(y > x);
                    wasmi_pairs += 1;
                }
                assert_eq!((dearer_native, dearer_wasmi), (0, 0), "seed {seed} opt {opt} call {ci}: facts cost more fuel\n{text}");
            }
            builds += 2;
            calls += ss.len();
        }
    }
    eprintln!("native pointer modules: {n} modules, {builds} native builds, {calls} calls, {compared} compared (facts off and on, wasmi and native, native against wasmi; {traps} trapping, trap lines included), {removed} null tests removed in the modules, {cheaper} native calls cheaper, native fuel {fuel_off} -> {fuel_on}, {dearer_native} dearer native, {dearer_wasmi} dearer wasmi ({wasmi_pairs} wasmi fuel readings compared)");
    assert!(wasmi_pairs > 0 && removed > 0 && cheaper > 0, "the generator never produced a fact");
}

#[test]
fn generated_scalar_modules_pass_the_check_facts_build() {
    let Some(tc) = toolchain() else { return };
    let n: u64 = std::env::var("OXI_S5_NATIVE_MODULES").ok().and_then(|v| v.parse().ok()).unwrap_or(30);
    let (mut compared, mut refines, mut traps) = (0usize, 0usize, 0usize);
    for seed in 0..n {
        let off = gen::gen_module(seed * 11 + 3, 3);
        let mut chk = off.clone();
        let st = produce(&mut chk, FactOptions::CHECK);
        refines += st.int_refines;
        assert_eq!(oxiscript_ir::verify(&chk), vec![], "seed {seed}: the check build must verify");
        for opt in [0u8, 1] {
            let co = CompileOptions { opt, instrument_fuel: true, ..CompileOptions::default() };
            let (w_off, w_chk) = (compile(&off, &co).unwrap(), compile(&chk, &co).unwrap());
            let e_chk = build_exe(&tc, &w_chk, &BuildOptions { fuel: true, ..BuildOptions::default() }).unwrap_or_else(|e| panic!("seed {seed}: build: {e}"));
            for (ci, s) in scripts(&off).iter().enumerate() {
                let (r_off, r_chk) = (run_reference(&w_off, s).unwrap(), run_reference(&w_chk, s).unwrap());
                assert_eq!(without_fuel(&r_off), without_fuel(&r_chk), "seed {seed} opt {opt} call {ci}: the #check_facts build behaves differently (an assert fired?)");
                let n_chk = run_native(&e_chk.path, s).unwrap();
                if n_chk.stderr.contains("no such export") {
                    continue;
                }
                compare(&r_chk, &n_chk.lines).unwrap_or_else(|e| panic!("seed {seed} opt {opt} call {ci}: native against wasmi: {e}"));
                compared += 1;
                traps += usize::from(r_chk.iter().any(|l| l.starts_with("trap")));
            }
        }
    }
    eprintln!("native #check_facts: {n} scalar modules, {refines} integer refines each followed by assert.fact, {compared} calls compared on wasmi and native ({traps} trapping), no assert fired");
    assert!(refines > 0, "the producer found no integer guard in the generated modules");
}
