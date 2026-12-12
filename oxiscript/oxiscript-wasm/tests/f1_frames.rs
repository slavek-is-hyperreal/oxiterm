//! F1: local reuse by liveness. The frame of a function (params + results + locals + deepest operand stack, the
//! quantity `OXS-E0434` bounds) follows the number of simultaneously live values, not the length of the function;
//! results and fuel are those of the one-local-per-value code; a function that is still above the cap is refused at
//! compile time with `OXS-E0434`, naming it.
#![allow(clippy::pedantic)]
mod common;

use common::gen::{edge_consts, gen_module, sig_of, Rng};
use common::*;
use oxiscript_abi::exports::MAX_FRAME_VALUES;
use oxiscript_ir::parse_module;
use oxiscript_runtime::{Host, Limits, Value};
use oxiscript_wasm::{compile, frame, CompileOptions};
use std::fmt::Write as _;

fn with(reuse: bool, opt: u8, meter: bool) -> CompileOptions {
    CompileOptions { reuse_locals: reuse, opt, instrument_fuel: meter, ..opts() }
}

fn compile_src(src: &str, o: &CompileOptions) -> Vec<u8> {
    compile(&parse_module(src).unwrap(), o).unwrap_or_else(|e| panic!("compile failed: {e}"))
}

fn max_locals(wasm: &[u8]) -> u32 {
    let mut m = 0;
    for p in wasmparser::Parser::new(0).parse_all(wasm) {
        if let wasmparser::Payload::CodeSectionEntry(b) = p.unwrap() {
            let mut n = 0;
            for l in b.get_locals_reader().unwrap() {
                n += l.unwrap().0;
            }
            m = m.max(n);
        }
    }
    m
}

fn run(wasm: &[u8], arg: i32) -> (Value, u64) {
    let h = Host::with_options(Limits { fuel_per_call: 400_000_000, ..Limits::default() }, test_host_options());
    let mut rt = h.instantiate(wasm, oxiscript_runtime::Grants::all()).unwrap_or_else(|e| panic!("load failed: {e}"));
    let r = rt.call_export("f", &[Value::I32(arg)]).unwrap();
    (r[0].clone(), rt.last_fuel_used())
}

/// The operators of every function with the local indices masked: reuse must change nothing else.
fn masked_ops(wasm: &[u8]) -> Vec<Vec<String>> {
    use wasmparser::{Operator, Parser, Payload};
    let mut out = Vec::new();
    for p in Parser::new(0).parse_all(wasm) {
        if let Payload::CodeSectionEntry(b) = p.unwrap() {
            let mut f = Vec::new();
            let mut r = b.get_operators_reader().unwrap();
            while !r.eof() {
                f.push(match r.read().unwrap() {
                    Operator::LocalGet { .. } => "local.get".to_string(),
                    Operator::LocalSet { .. } => "local.set".to_string(),
                    Operator::LocalTee { .. } => "local.tee".to_string(),
                    op => format!("{op:?}"),
                });
            }
            out.push(f);
        }
    }
    out
}

/// Same results, the same operators (so the same fuel except the entry charge `ceil(locals / 8)` for zeroing the
/// locals that are gone: never more).
fn assert_equivalent(src: &str, args: &[i32], what: &str) {
    for (opt, meter) in [(0u8, false), (1, false), (1, true)] {
        let off = compile_src(src, &with(false, opt, meter));
        let on = compile_src(src, &with(true, opt, meter));
        let (lo, ln) = (max_locals(&off), max_locals(&on));
        assert!(ln <= lo, "{what}: reuse must not add locals ({ln} vs {lo})");
        // (a metered module carries the entry charge for zeroing locals as a constant: it differs by design)
        assert!(meter || masked_ops(&off) == masked_ops(&on), "{what} opt={opt} meter={meter}: reuse changed more than local indices");
        for &a in args {
            let (r0, f0) = run(&off, a);
            let (r1, f1) = run(&on, a);
            assert_eq!(r0, r1, "{what} opt={opt} meter={meter} arg={a}");
            assert!(f1 <= f0, "{what} opt={opt} meter={meter}: fuel {f1} above {f0}");
        }
    }
}

fn straight(n: usize) -> String {
    // a chain that keeps two values live (the running sum and the input) plus a short-lived temporary per step
    let mut s = String::from("oxiir 1\nmodule \"st\"\nexport func @f(%a: i32) -> i32 {\ne:\n");
    let mut prev = "%a".to_string();
    for i in 0..n {
        let _ = writeln!(s, "  %c{i}: i32 = const {}\n  %t{i}: i32 = mul.wrap %a, %c{i}\n  %v{i}: i32 = add.wrap {prev}, %t{i}", i % 7 + 1);
        prev = format!("%v{i}");
    }
    let _ = write!(s, "  ret {prev}\n}}");
    s
}

fn switch(n: usize) -> String {
    let mut s = String::from("oxiir 1\nmodule \"sw\"\nexport func @f(%x: i32) -> i32 {\ne:\n  switch %x, [");
    for i in 0..n {
        if i > 0 {
            s.push_str(", ");
        }
        let _ = write!(s, "{i}: t{i}(%x)");
    }
    s.push_str("], default d(%x)\n");
    for i in 0..n {
        let _ = write!(s, "t{i}(%a{i}: i32):\n  %c{i}: i32 = const {}\n  %r{i}: i32 = add.wrap %a{i}, %c{i}\n  ret %r{i}\n", i * 3);
    }
    s.push_str("d(%z: i32):\n  %m: i32 = const -1\n  ret %m\n}\n");
    s
}

fn seq_loops(n: usize) -> String {
    let mut s = String::from("oxiir 1\nmodule \"sl\"\nexport func @f(%a: i32) -> i32 {\nentry:\n  %z: i32 = const 0\n  br h0(%z, %a)\n");
    for i in 0..n {
        let _ = write!(
            s,
            "h{i}(%i{i}: i32, %acc{i}: i32):\n  %lim{i}: i32 = const 3\n  %c{i}: bool = lt %i{i}, %lim{i}\n  br_if %c{i}, b{i}(), x{i}()\nb{i}:\n  %acc2_{i}: i32 = add.wrap %acc{i}, %i{i}\n  %one{i}: i32 = const 1\n  %n{i}: i32 = add.wrap %i{i}, %one{i}\n  br h{i}(%n{i}, %acc2_{i})\nx{i}:\n  %z{i}: i32 = const 0\n  br h{}(%z{i}, %acc{i})\n",
            i + 1
        );
    }
    let _ = write!(s, "h{n}(%iN: i32, %accN: i32):\n  ret %accN\n}}");
    s
}

/// Values defined before a loop and read inside it, a value carried around a back edge, a swap of two block
/// parameters on an edge, and a value defined in one arm and merged: the shapes a wrong live range breaks.
const TRICKY: &str = r#"oxiir 1
module "tricky"
export func @f(%a: i32) -> i32 {
e:
  %k1: i32 = const 11
  %k2: i32 = const 7
  %x: i32 = add.wrap %a, %k1
  %y: i32 = mul.wrap %a, %k2
  %z: i32 = const 0
  br h(%z, %x, %y, %z)
h(%i: i32, %p: i32, %q: i32, %acc: i32):
  %lim: i32 = const 5
  %c: bool = lt %i, %lim
  br_if %c, body(), done()
body:
  %t1: i32 = add.wrap %acc, %x
  %t2: i32 = mul.wrap %t1, %k2
  %t3: i32 = add.wrap %t2, %y
  %one: i32 = const 1
  %n: i32 = add.wrap %i, %one
  %two: i32 = const 2
  %m: i32 = rem %i, %two
  %zz: i32 = const 0
  %odd: bool = ne %m, %zz
  br_if %odd, arm1(), arm2()
arm1:
  %u1: i32 = add.wrap %t3, %p
  br join(%u1)
arm2:
  %u2: i32 = sub.wrap %t3, %q
  br join(%u2)
join(%u: i32):
  br h(%n, %q, %p, %u)
done:
  %r: i32 = add.wrap %acc, %p
  %r2: i32 = add.wrap %r, %q
  %r3: i32 = add.wrap %r2, %x
  ret %r3
}"#;

#[test]
fn tricky_shapes_agree_with_one_local_per_value() {
    assert_equivalent(TRICKY, &[0, 1, 5, -3, 100_000], "tricky");
}

#[test]
fn long_straight_line_functions_have_a_small_frame() {
    for n in [100usize, 400, 1000, 4000, 12_000] {
        let src = straight(n);
        let w = compile_src(&src, &with(true, 1, true));
        let fr = frame::max_frame_values(&w).unwrap();
        assert!(fr <= 64, "{n} statements: frame of {fr} values");
        let want = (0..n).fold(3i32, |acc, i| acc.wrapping_add(3i32.wrapping_mul(i as i32 % 7 + 1)));
        assert_eq!(run(&w, 3).0, Value::I32(want), "n={n}");
        if n <= 500 {
            assert_equivalent(&src, &[3, -7], &format!("straight {n}"));
        }
        // one local per value, the frame grows with the function: refused (E0434, or E0603 for more than 12000 locals)
        if n == 4000 {
            let e = compile(&parse_module(&src).unwrap(), &with(false, 1, true)).expect_err("12000 locals").0[0].code;
            assert!(e == "OXS-E0434" || e == oxiscript_wasm::E_LIMIT, "{e}");
        }
    }
}

#[test]
fn big_switches_have_a_small_frame() {
    for n in [3usize, 100, 1000, 1025, 3000] {
        let src = switch(n);
        let w = compile_src(&src, &with(true, 0, false));
        let fr = frame::max_frame_values(&w).unwrap();
        assert!(fr <= 64, "{n} cases: frame of {fr} values");
        for x in [0, 1, n as i32 / 2, n as i32 - 1] {
            assert_eq!(run(&w, x).0, Value::I32(x + x * 3), "n={n} x={x}");
        }
        assert_eq!(run(&w, -1).0, Value::I32(-1));
        assert_eq!(run(&w, n as i32).0, Value::I32(-1));
        if n <= 100 {
            assert_equivalent(&src, &[0, 1, 99, -1], &format!("switch {n}"));
        }
    }
}

#[test]
fn many_sequential_loops_have_a_small_frame() {
    for n in [10usize, 100, 250] {
        let src = seq_loops(n);
        let w = compile_src(&src, &with(true, 1, true));
        let fr = frame::max_frame_values(&w).unwrap();
        assert!(fr <= 64, "{n} loops: frame of {fr} values");
        assert_eq!(run(&w, 5).0, Value::I32(5 + 3 * n as i32), "n={n}");
        if n <= 100 {
            assert_equivalent(&src, &[5, -4], &format!("loops {n}"));
        }
    }
}

/// A function with thousands of values live at once keeps a big frame: refused at compile time, naming it.
#[test]
fn a_function_still_above_the_cap_is_refused_at_compile_time() {
    // `n` values, all read by one final sum chain
    let n = 3000usize;
    let mut s = String::from("oxiir 1\nmodule \"wide\"\nexport func @f(%a: i32) -> i32 {\ne:\n");
    for i in 0..n {
        let _ = writeln!(s, "  %k{i}: i32 = const {}\n  %v{i}: i32 = add.wrap %a, %k{i}", i + 1);
    }
    s.push_str("  %s0: i32 = const 0\n");
    for i in 0..n {
        let _ = writeln!(s, "  %s{}: i32 = add.wrap %s{i}, %v{i}", i + 1);
    }
    let _ = write!(s, "  ret %s{n}\n}}");
    let m = parse_module(&s).unwrap();
    for o in [with(true, 0, false), with(true, 1, true)] {
        let e = compile(&m, &o).expect_err("a frame of thousands of values must be refused");
        let d = &e.0[0];
        assert_eq!(d.code, oxiscript_wasm::E_FRAME, "{d}");
        assert_eq!(d.code, "OXS-E0434");
        assert!(d.message.contains("`f`"), "names the function: {d}");
        assert!(d.message.contains("Split"), "suggests splitting: {d}");
    }
}

#[test]
fn the_frame_measure_agrees_with_the_loader() {
    for src in [TRICKY.to_string(), straight(300), switch(200), seq_loops(20)] {
        for o in [with(true, 1, true), with(false, 0, false)] {
            let m = parse_module(&src).unwrap();
            let Ok(w) = compile(&m, &o) else { continue };
            assert_eq!(frame::frame_values(&w), oxiscript_runtime::frame::frame_values(&w));
        }
    }
}

fn to_value(c: &oxiscript_ir::Const, t: &oxiscript_ir::Ty) -> Value {
    use oxiscript_ir::{Const, Ty};
    match c {
        Const::Bool(b) => Value::I32(i32::from(*b)),
        Const::F32(b) => Value::F32(f32::from_bits(*b)),
        Const::F64(b) => Value::F64(f64::from_bits(*b)),
        Const::Int(v) => {
            if matches!(t, Ty::I64 | Ty::U64) {
                Value::I64(*v as i64)
            } else {
                Value::I32(*v as i64 as i32)
            }
        }
    }
}

/// The random modules of the differential suite (loops, switches, calls, every scalar type): with and without reuse the
/// results and traps are the same, and the interpreter's fuel (the cost of the same operators) is never higher with it.
#[test]
fn random_modules_agree_with_one_local_per_value_and_cost_no_more_fuel() {
    let n = fuzz_scale(1500, 30);
    let (mut cases, mut fewer_locals) = (0usize, 0usize);
    for seed in 0..n as u64 {
        let m = gen_module(seed + 1, 3);
        for opt in [0u8, 1] {
            let off = compile(&m, &with(false, opt, false)).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
            let on = compile(&m, &with(true, opt, false)).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
            fewer_locals += usize::from(max_locals(&on) < max_locals(&off));
            let h = Host::with_options(Limits { fuel_per_call: 2_000_000, ..Limits::default() }, test_host_options());
            let mut r_off = h.instantiate(&off, oxiscript_runtime::Grants::all()).unwrap();
            let mut r_on = h.instantiate(&on, oxiscript_runtime::Grants::all()).unwrap();
            let mut rng = Rng(seed * 7919 + 13 + u64::from(opt));
            for f in &m.funcs {
                let (ps, _) = sig_of(&m, &f.name);
                for _ in 0..4 {
                    let args: Vec<Value> = ps
                        .iter()
                        .map(|p| {
                            let cs = edge_consts(p);
                            to_value(&cs[rng.below(cs.len())], p)
                        })
                        .collect();
                    if r_off.is_poisoned() {
                        r_off = h.instantiate(&off, oxiscript_runtime::Grants::all()).unwrap();
                    }
                    if r_on.is_poisoned() {
                        r_on = h.instantiate(&on, oxiscript_runtime::Grants::all()).unwrap();
                    }
                    let a = r_off.call_export(&f.name, &args);
                    let b = r_on.call_export(&f.name, &args);
                    cases += 1;
                    match (a, b) {
                        (Ok(x), Ok(y)) => {
                            assert_eq!(format!("{x:?}"), format!("{y:?}"), "seed {seed} opt {opt} {} {args:?}", f.name);
                            let (fo, fn_) = (r_off.last_fuel_used(), r_on.last_fuel_used());
                            assert!(fn_ <= fo, "seed {seed} opt {opt} {} {args:?}: fuel {fn_} with reuse, {fo} without", f.name);
                        }
                        (Err(oxiscript_runtime::Error::Trap(x)), Err(oxiscript_runtime::Error::Trap(y))) => {
                            assert_eq!(x.guest_kind, y.guest_kind, "seed {seed} opt {opt} {} {args:?}", f.name);
                        }
                        (a, b) => panic!("seed {seed} opt {opt} {} {args:?}: {a:?} vs {b:?}", f.name),
                    }
                }
            }
        }
    }
    eprintln!("{n} modules, {cases} calls, {fewer_locals} builds with fewer locals");
    assert!(fewer_locals > n / 4, "reuse should shrink the locals of most random functions");
}

/// A function just under the cap as built is still under it once the native `fuel: on` build instruments the
/// artifact (the counters add locals and operand stack): compile success means load success on every path.
#[test]
fn a_frame_close_to_the_cap_is_measured_with_the_meter_counters_too() {
    let wide = |n: usize| {
        let mut s = String::from("oxiir 1\nmodule \"near\"\nexport func @f(%a: i32) -> i32 {\ne:\n");
        for i in 0..n {
            let _ = writeln!(s, "  %k{i}: i32 = const {}\n  %v{i}: i32 = add.wrap %a, %k{i}", i + 1);
        }
        s.push_str("  %s0: i32 = const 0\n");
        for i in 0..n {
            let _ = writeln!(s, "  %s{}: i32 = add.wrap %s{i}, %v{i}", i + 1);
        }
        let _ = write!(s, "  ret %s{n}\n}}");
        parse_module(&s).unwrap()
    };
    let (mut last_ok, mut first_err) = (0usize, 0usize);
    for n in 1900..2100usize {
        match compile(&wide(n), &with(true, 0, false)) {
            Ok(w) => {
                last_ok = n;
                let plain = frame::max_frame_values(&w).unwrap();
                let metered = frame::max_frame_values(&oxiscript_wasm::meter::instrument(&w).unwrap()).unwrap();
                assert!(plain <= MAX_FRAME_VALUES && metered <= MAX_FRAME_VALUES, "n={n}: accepted with frame {plain}, {metered} after metering");
            }
            Err(e) => {
                assert_eq!(e.0[0].code, "OXS-E0434", "{e}");
                first_err = n;
                break;
            }
        }
    }
    assert!(last_ok > 1900 && first_err == last_ok + 1, "the cap is crossed inside the sweep ({last_ok}, {first_err})");
}
