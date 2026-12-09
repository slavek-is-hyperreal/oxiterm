#![allow(clippy::all, clippy::pedantic, clippy::nursery, dead_code)]
//! BAD ACTOR round 1 on 8.Perf.2d (cursors / borrowed block parameters): reproducers for the
//! findings BA-P2d-NN of `docs/stages/8.Perf/bad-actor-perf2d.md`. Every program runs at opt 0
//! and opt 1 under `Linked` and `LinkedDebug` (the debug runtime traps on a stale object) and
//! must give the same transcript, zero live objects after `deinit`, and `check_module` clean.

mod common;
use common::*;
use oxiscript_check::MapLoader;
use oxiscript_ir::{opt, verify_ok, Op};
use oxiscript_lower::{compile_program, Options};
use oxiscript_runtime::{Error, Grants, Limits, Value};
use oxiscript_wasm::RuntimeMode;

fn opts(opt_level: u8, debug_runtime: bool) -> Options {
    Options {
        runtime: RuntimeMode::Linked,
        lower_all: true,
        opt_level,
        debug_runtime,
        ..Options::default()
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Obs {
    calls: Vec<String>,
    live: i32,
}

fn errstr(e: &Error) -> String {
    match e {
        Error::Trap(t) => format!("trap:{:?}", t.guest_kind),
        o => format!("err:{}", o.code()),
    }
}

fn compile_module(src: &str, opt_level: u8, debug: bool) -> (oxiscript_ir::Module, Vec<u8>) {
    let out = compile_program("main", src, &mut MapLoader::default(), &interfaces(), &opts(opt_level, debug))
        .unwrap_or_else(|e| panic!("compile opt{opt_level}: {e}\n{src}"));
    assert_eq!(verify_ok(&out.module), Ok(()), "verify opt{opt_level}");
    assert_eq!(opt::check_module(&out.module), Vec::<String>::new(), "check_module opt{opt_level}");
    (out.module, out.wasm)
}

fn run(src: &str, opt_level: u8, debug: bool, args: &[(&str, i32)]) -> (Obs, u64) {
    let (_, wasm) = compile_module(src, opt_level, debug);
    let env = env_with_limits(Limits {
        fuel_per_call: u64::MAX / 4,
        max_memory_pages: 4096,
        max_module_bytes: 16 << 20,
        ..Limits::default()
    });
    let mut rt = env.host.instantiate(&wasm, Grants::all()).expect("instantiate");
    let mut calls = Vec::new();
    let mut fuel = 0u64;
    for &(name, a) in args {
        match rt.call_export(name, &[Value::I32(a)]) {
            Ok(v) => {
                fuel += rt.last_fuel_used();
                calls.push(format!("{name}({a})={v:?}"));
            }
            Err(e) => {
                calls.push(format!("{name}({a})->{}", errstr(&e)));
                break;
            }
        }
    }
    if rt.is_poisoned() {
        return (Obs { calls, live: -1 }, fuel);
    }
    let _ = rt.collect_cycles();
    let live = rt.deinit().unwrap_or(-2);
    (Obs { calls, live }, fuel)
}

/// opt 0 == opt 1 under Linked and LinkedDebug, no leaks, opt 1 never costs more fuel.
fn differential(src: &str, args: &[(&str, i32)]) {
    for debug in [false, true] {
        let (o0, f0) = run(src, 0, debug, args);
        let (o1, f1) = run(src, 1, debug, args);
        assert_eq!(o0, o1, "debug={debug}\n{src}");
        assert_eq!(o1.live, 0, "debug={debug}: leak");
        assert!(f1 <= f0, "debug={debug}: opt1 fuel {f1} > opt0 fuel {f0}");
    }
}

fn borrowed_params(m: &oxiscript_ir::Module, needle: &str) -> usize {
    let f = m.funcs.iter().find(|f| f.name.contains(needle)).expect("function");
    f.blocks.iter().map(|b| b.borrowed.iter().filter(|&&x| x).count()).sum()
}

fn rc_ops(m: &oxiscript_ir::Module, needle: &str) -> (usize, usize) {
    let f = m.funcs.iter().find(|f| f.name.contains(needle)).expect("function");
    let mut r = (0, 0);
    for b in &f.blocks {
        for i in &b.insts {
            match i.op {
                Op::Retain { .. } => r.0 += 1,
                Op::Release { .. } => r.1 += 1,
                _ => {}
            }
        }
    }
    r
}

const H: &str = "import { Log } from \"host:log\";\nexport function main(log: Log): void { log.write(2, \"up\"); }\n";

const NODES: &str = r#"
class Node {
  v: i32;
  next: Node | null;
  constructor(v: i32, next: Node | null) { this.v = v; this.next = next; }
}
class Holder {
  head: Node | null = null;
}
function build(h: Holder, n: i32): void {
  let head: Node | null = null;
  for (let i = 0; i < n; i++) { head = new Node(n - i, head); }
  h.head = head;
}
"#;

/// BA-P2d-01: a cursor passed as a *borrowed call argument* to a callee that drops the walked
/// structure. The callee relies on its borrowed parameter staying alive for the whole call; the
/// cursor has no count of its own, so the callee's `h.head = null` frees the node it then reads.
#[test]
fn ba_p2d_01_cursor_as_borrowed_arg_to_dropping_call() {
    let src = format!(
        r#"{H}{NODES}
function clearAndRead(h: Holder, n: Node): i32 {{
  h.head = null;
  const pad = new Node(77, null);
  return n.v + pad.v;
}}
function walk(h: Holder, stop: i32): i32 {{
  let cur = h.head;
  let s = 0;
  while (cur !== null) {{
    if (cur.v === stop) {{
      return s + clearAndRead(h, cur);
    }}
    s += cur.v;
    cur = cur.next;
  }}
  return s;
}}
@host export function f(n: i32): i32 {{
  const h = new Holder();
  build(h, 5);
  return walk(h, n);
}}
"#
    );
    differential(&src, &[("f", 1), ("f", 3), ("f", 9)]);
}

/// BA-P2d-01 (variants): a value *derived* from the cursor (`cur.next`) passed to the dropping
/// call, and the plain non-cursor shape (`h.head` straight from the holder) as the opt 0 baseline.
#[test]
fn ba_p2d_01b_derived_borrow_to_dropping_call() {
    let src = format!(
        r#"{H}{NODES}
function clearAndRead(h: Holder, n: Node): i32 {{
  h.head = null;
  const pad = new Node(77, null);
  return n.v + pad.v;
}}
function walk(h: Holder, stop: i32): i32 {{
  let cur = h.head;
  let s = 0;
  while (cur !== null) {{
    const nx = cur.next;
    if (cur.v === stop && nx !== null) {{
      return s + clearAndRead(h, nx);
    }}
    s += cur.v;
    cur = cur.next;
  }}
  return s;
}}
function direct(h: Holder): i32 {{
  const hd = h.head;
  if (hd !== null) {{
    return clearAndRead(h, hd);
  }}
  return 0;
}}
@host export function f(n: i32): i32 {{
  const h = new Holder();
  build(h, 5);
  return walk(h, n);
}}
@host export function g(n: i32): i32 {{
  const h = new Holder();
  build(h, n);
  return direct(h);
}}
"#
    );
    differential(&src, &[("f", 1), ("f", 3), ("f", 9), ("g", 1), ("g", 4)]);
}

// ------------------------------------------------------------------ speed-up accounting

use oxiscript_ir::{BinOp, Const, Global, Inst, Ovf, Ty, ValueId, ValueInfo};
use std::path::PathBuf;

fn suite(name: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/oxiperf/suites").join(name).join("main.oxs");
    std::fs::read_to_string(p).unwrap()
}

/// The lowering output (opt 0) of a suite and its needs.
fn lowered(src: &str) -> (oxiscript_ir::Module, Vec<oxiscript_abi::manifest::Need>) {
    let out = oxiscript_lower::compile_source_output(
        src,
        &interfaces(),
        &Options { runtime: RuntimeMode::Linked, opt_level: 0, ..Options::default() },
    )
    .unwrap();
    (out.module, out.needs)
}

/// Count every executed `retain`/`release` in the global `@ba_rcn`, read by the export `rcn`
/// (inserted after optimisation, so it never influences it).
fn instrument(m: &mut oxiscript_ir::Module) {
    m.globals.push(Global { name: "ba_rcn".into(), ty: Ty::I64, init: None });
    for f in &mut m.funcs {
        for bi in 0..f.blocks.len() {
            let old = std::mem::take(&mut f.blocks[bi].insts);
            let mut out = Vec::with_capacity(old.len());
            for inst in old {
                let is_rc = matches!(inst.op, Op::Retain { .. } | Op::Release { .. });
                let loc = inst.loc;
                out.push(inst);
                if is_rc {
                    let mk = |f: &mut oxiscript_ir::Func| {
                        let id = ValueId(f.values.len() as u32);
                        f.values.push(ValueInfo { name: format!("ba{}", id.0), ty: Ty::I64 });
                        id
                    };
                    let a = mk(f);
                    let one = mk(f);
                    let s = mk(f);
                    out.push(Inst { results: vec![a], op: Op::GlobalGet { name: "ba_rcn".into() }, loc });
                    out.push(Inst { results: vec![one], op: Op::Const(Const::Int(1)), loc });
                    out.push(Inst {
                        results: vec![s],
                        op: Op::Bin { op: BinOp::Add, ovf: Ovf::Wrap, a, b: one },
                        loc,
                    });
                    out.push(Inst { results: vec![], op: Op::GlobalSet { name: "ba_rcn".into(), val: s }, loc });
                }
            }
            f.blocks[bi].insts = out;
        }
        oxiscript_ir::build::renumber(f);
    }
    let src = "oxiir 1\nmodule \"x\"\nglobal @ba_rcn: i64\nexport func @rcn() -> i64 {\nentry:\n  %v: i64 = global.get @ba_rcn\n  ret %v\n}\n";
    let g = oxiscript_ir::parse_module(src).unwrap();
    m.funcs.push(g.funcs[0].clone());
}

fn to_wasm(m: &oxiscript_ir::Module, needs: &[oxiscript_abi::manifest::Need], opt_level: u8, debug: bool) -> Vec<u8> {
    assert_eq!(verify_ok(m), Ok(()));
    oxiscript_wasm::compile(
        m,
        &oxiscript_wasm::CompileOptions {
            runtime: RuntimeMode::Linked,
            needs: Some(needs.to_vec()),
            debug_runtime: debug,
            opt: opt_level,
            ..oxiscript_wasm::CompileOptions::default()
        },
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

/// (result transcript, fuel per call, executed rc ops (if instrumented), live objects after deinit)
fn run_suite(wasm: &[u8], calls: &[i32], counted: bool) -> (Vec<String>, Vec<u64>, Vec<i64>, i32) {
    let env = env_with_limits(Limits {
        fuel_per_call: u64::MAX / 4,
        max_memory_pages: 4096,
        max_module_bytes: 16 << 20,
        ..Limits::default()
    });
    let mut rt = env.host.instantiate(wasm, Grants::all()).expect("instantiate");
    let (mut res, mut fuel, mut rc) = (vec![], vec![], vec![]);
    for &n in calls {
        let r = rt.call_export("run", &[Value::I32(n)]);
        res.push(format!("{r:?}").replace("Err", "ERR"));
        fuel.push(rt.last_fuel_used());
        if counted {
            let c = rt.call_export("rcn", &[]).unwrap();
            let Value::I64(c) = c[0] else { panic!() };
            rc.push(c);
        }
    }
    let _ = rt.collect_cycles();
    (res, fuel, rc, rt.deinit().unwrap_or(-2))
}

fn func_rc_map(m: &oxiscript_ir::Module) -> std::collections::BTreeMap<String, (usize, usize, usize)> {
    m.funcs
        .iter()
        .map(|f| {
            let n = f.name.clone();
            (n.clone(), (rc_ops(m, &n).0, rc_ops(m, &n).1, borrowed_params(m, &n)))
        })
        .collect()
}

/// The 8.Perf.2d speed-up is RC elision, and nothing required is skipped: for every OxiPerf suite,
/// cursors off (8.Perf.2c parity, same build) vs cursors on, list every function whose static
/// retain/release counts changed and check that it gained borrowed block parameters; for
/// `awfy_list` and `awfy_richards` count the executed retain/release instructions dynamically and
/// check identical results, zero live objects, and the stale-object debug runtime.
#[test]
fn ba_p2d_speedup_is_rc_elision_static_and_dynamic() {
    let suites = [
        "awfy_bounce", "awfy_cd", "awfy_deltablue", "awfy_havlak", "awfy_json", "awfy_list", "awfy_mandelbrot",
        "awfy_nbody", "awfy_permute", "awfy_queens", "awfy_richards", "awfy_sieve", "awfy_storage", "awfy_towers",
        "json_tokenize", "lib_base64", "lib_color", "lib_duration", "lib_hex", "lib_levenshtein", "lib_semver",
        "lib_stackblur", "map_set", "matmul", "sort", "string_template", "tree",
    ];
    for s in suites {
        let src = suite(s);
        if src.contains("from \"./") {
            continue; // multi-file suites (lib_*): not reachable through compile_source_output
        }
        let (m0, _) = lowered(&src);
        let mut off = m0.clone();
        let mut on = m0.clone();
        let so = opt::optimize_with_cursors(&mut off, 1, false);
        let sn = opt::optimize_with_cursors(&mut on, 1, true);
        assert_eq!(opt::check_module(&on), Vec::<String>::new(), "{s}");
        assert_eq!(so.funcs_skipped, sn.funcs_skipped, "{s}");
        eprintln!(
            "{s}: ret/rel opt0 {}/{} off {}/{} on {}/{} borrowed {} skipped {}",
            so.retains_before, so.releases_before, so.retains_after, so.releases_after, sn.retains_after,
            sn.releases_after, sn.borrowed_block_params, sn.funcs_skipped
        );
        let (mo, mn) = (func_rc_map(&off), func_rc_map(&on));
        // functions with cursors, and (transitively) their callers
        let mut cursor_funcs: Vec<&String> = mn.iter().filter(|(_, v)| v.2 > 0).map(|(k, _)| k).collect();
        loop {
            let n = cursor_funcs.len();
            for f in &on.funcs {
                if !cursor_funcs.contains(&&f.name)
                    && f.blocks.iter().flat_map(|b| &b.insts).any(
                        |i| matches!(&i.op, Op::Call { callee, .. } if cursor_funcs.contains(&callee)),
                    )
                {
                    cursor_funcs.push(&f.name);
                }
            }
            if cursor_funcs.len() == n {
                break;
            }
        }
        for (name, (r1, l1, b1)) in &mn {
            let (r0, l0, _) = mo[name];
            if (r0, l0) != (*r1, *l1) {
                eprintln!("    {name}: {r0}/{l0} -> {r1}/{l1}, borrowed params {b1}");
                assert!(*r1 <= r0 && *l1 <= l0, "{s}::{name} gained RC instructions");
                if *b1 == 0 {
                    // indirect: a callee lost its releases (its cursor no longer owns), so its drop
                    // summary shrank and a pair around the call became removable (8.Perf.2c rules)
                    let f = on.funcs.iter().find(|f| &f.name == name).unwrap();
                    let calls_cursor_fn = f.blocks.iter().flat_map(|b| &b.insts).any(|i| {
                        matches!(&i.op, Op::Call { callee, .. } if cursor_funcs.contains(&callee))
                    });
                    if std::env::var("BA_PRINT").is_ok() {
                        let fo = off.funcs.iter().find(|f| &f.name == name).unwrap();
                        let mut a = off.clone();
                        a.funcs = vec![fo.clone()];
                        let mut b = on.clone();
                        b.funcs = vec![f.clone()];
                        eprintln!("--- off\n{}\n--- on\n{}", oxiscript_ir::print_module(&a), oxiscript_ir::print_module(&b));
                    }
                    assert!(calls_cursor_fn, "{s}::{name} changed its RC without a cursor or a cursor callee");
                }
            }
        }
    }

    for (s, calls) in [("awfy_list", &[1, 2][..]), ("awfy_richards", &[1][..]), ("awfy_deltablue", &[5][..])] {
        let (m0, needs) = lowered(&suite(s));
        let mut off = m0.clone();
        let mut on = m0.clone();
        opt::optimize_with_cursors(&mut off, 1, false);
        opt::optimize_with_cursors(&mut on, 1, true);
        // fuel and results without instrumentation
        let r0 = run_suite(&to_wasm(&m0, &needs, 0, false), calls, false);
        let roff = run_suite(&to_wasm(&off, &needs, 1, false), calls, false);
        let ron = run_suite(&to_wasm(&on, &needs, 1, false), calls, false);
        let rdbg = run_suite(&to_wasm(&on, &needs, 1, true), calls, false);
        assert_eq!(r0.0, ron.0, "{s}");
        assert_eq!(roff.0, ron.0, "{s}");
        assert_eq!(rdbg.0, ron.0, "{s}: debug runtime (stale objects)");
        assert_eq!((r0.3, roff.3, ron.3, rdbg.3), (0, 0, 0, 0), "{s}: live objects after deinit");
        // executed retain + release instructions
        let count = |m: &oxiscript_ir::Module, lvl: u8| {
            let mut m = m.clone();
            instrument(&mut m);
            run_suite(&to_wasm(&m, &needs, lvl, false), calls, true)
        };
        let (c0, coff, con) = (count(&m0, 0), count(&off, 1), count(&on, 1));
        assert_eq!(con.0, ron.0, "{s}: instrumented run");
        eprintln!(
            "{s} run{calls:?}: result {:?}\n    fuel opt0 {:?} off {:?} on {:?}\n    executed rc ops (cumulative) opt0 {:?} off {:?} on {:?}",
            ron.0, r0.1, roff.1, ron.1, c0.2, coff.2, con.2
        );
        assert!(ron.1.iter().zip(&roff.1).all(|(a, b)| a <= b), "{s}: cursors cost fuel");
        assert!(con.2.iter().zip(&coff.2).all(|(a, b)| a <= b), "{s}: cursors added rc ops");
    }
}

// ------------------------------------------------------------------ generator: single-owner chains that get freed

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const GEN_DECL: &str = r#"
class Node {
  v: i32;
  next: Node | null;
  constructor(v: i32, next: Node | null) { this.v = v; this.next = next; }
  zapHolder(h: Holder): i32 {
    h.head = null;
    return touch(this, 55);
  }
}
class Holder {
  head: Node | null = null;
  arr: Node[] = [];
  cb: ((n: Node) => i32) | null = null;
}
type Tag = { kind: "a"; x: i32 } | { kind: "b"; y: i32 };
let gHead: Node | null = null;

function build(h: Holder, n: i32, base: i32): void {
  let head: Node | null = null;
  for (let i = 0; i < n; i++) { head = new Node(base + n - i, head); }
  h.head = head;
}
// after a drop: reuse freed slots with pads, then retain the node (a stale one traps
// `stale_object` under the debug runtime) and read it
function touch(n: Node, pad: i32): i32 {
  const pads: Node[] = [];
  for (let i = 0; i < 8; i++) { pads.push(new Node(pad + i, null)); }
  const keep: Node[] = [];
  keep.push(n);
  return n.v +% keep[0].v +% pads.length;
}
function clearRead(h: Holder, n: Node): i32 {
  h.head = null;
  return touch(n, 77);
}
function clearGlobalRead(n: Node): i32 {
  gHead = null;
  return touch(n, 78);
}
function readOnly(n: Node): i32 {
  return n.v +% 1;
}
function recDrop(n: Node | null, d: i32, h: Holder): i32 {
  if (n === null) { return 0; }
  if (d <= 0) {
    h.head = null;
    return touch(n, 66);
  }
  return n.v +% recDrop(n.next, d - 1, h);
}
function chk(v: i32, bad: i32): Result<i32, string> {
  if (v === bad) { return Err("bad"); }
  return Ok(v);
}
function tagOf(v: i32): Tag {
  if (v % 2 === 0) { return { kind: "a", x: v }; }
  return { kind: "b", y: v };
}
"#;

fn gen_stmt(r: &mut Lcg, k: usize, src: usize) -> String {
    let t = 1 + r.below(7);
    let holder = if src == 0 { "h" } else { "h2" };
    if r.below(3) != 0 {
        // benign statements: the walk can stay a cursor
        return match r.below(7) {
            0 => "    acc = acc +% readOnly(cur);\n".to_string(),
            1 => format!("    if (cur.v === {t}) {{ break; }}\n"),
            2 => format!("    if (cur.v === {t}) {{ cur = cur.next; continue; }}\n"),
            3 => format!("    if (cur.v === {t}) {{ return Ok(acc +% cur.v); }}\n"),
            4 => format!("    acc = acc +% chk(cur.v, {t})?;\n"),
            5 => format!(
                "    const t{k} = tagOf(cur.v);\n    switch (t{k}.kind) {{\n      case \"a\":\n        acc = acc +% t{k}.x;\n      case \"b\":\n        acc = acc +% t{k}.y;\n    }}\n"
            ),
            _ => format!(
                "    let c{k} = h2.head;\n    while (c{k} !== null) {{\n      acc = acc +% c{k}.v;\n      c{k} = c{k}.next;\n    }}\n"
            ),
        };
    }
    match r.below(22) {
        18 => format!("    if (cur.v === {t}) {{ return Ok(acc +% clearRead(h, cur)); }}\n"),
        19 => format!("    if (cur.v === {t}) {{ acc = acc +% cur.zapHolder(h); return Ok(acc); }}\n"),
        20 => format!("    const cr{k} = h.cb;\n    if (cr{k} !== null && cur.v === {t}) {{ return Ok(acc +% cr{k}(cur)); }}\n"),
        21 => format!("    if (cur.v === {t}) {{ return Ok(acc +% recDrop(cur, 1, h) +% clearGlobalRead(cur)); }}\n"),
        0 => format!("    if (cur.v === {t}) {{ acc = acc +% clearRead(h, cur); }}\n"),
        1 => format!("    if (cur.v === {t}) {{ acc = acc +% cur.zapHolder(h); }}\n"),
        2 => format!("    if (cur.v === {t}) {{ {holder}.head = null; const pad{k} = new Node(88, null); acc = acc +% pad{k}.v; }}\n"),
        3 => "    acc = acc +% readOnly(cur);\n".to_string(),
        4 => format!("    const cb{k} = h.cb;\n    if (cb{k} !== null && cur.v === {t}) {{ acc = acc +% cb{k}(cur); }}\n"),
        5 => format!("    if (cur.v === {t}) {{ break; }}\n"),
        6 => format!("    if (cur.v === {t}) {{ cur = cur.next; continue; }}\n"),
        7 => format!("    if (cur.v === {t}) {{ return Ok(acc +% cur.v); }}\n"),
        8 => format!("    acc = acc +% chk(cur.v, {t})?;\n"),
        9 => format!(
            "    const t{k} = tagOf(cur.v);\n    switch (t{k}.kind) {{\n      case \"a\":\n        acc = acc +% t{k}.x;\n      case \"b\":\n        if (t{k}.y === {t}) {{ h.head = null; }}\n        acc = acc +% t{k}.y;\n    }}\n"
        ),
        10 => format!(
            "    let c{k} = {holder}.head;\n    while (c{k} !== null) {{\n      acc = acc +% c{k}.v;\n      if (c{k}.v === {t}) {{ {holder}.head = null; const q{k} = new Node(99, null); acc = acc +% q{k}.v; }}\n      c{k} = c{k}.next;\n    }}\n"
        ),
        11 => format!("    if (cur.v === {t}) {{ acc = acc +% recDrop(cur, 1, h); }}\n"),
        12 => format!("    if (cur.v === {t}) {{ gHead = null; const g{k} = new Node(44, null); acc = acc +% g{k}.v; }}\n"),
        13 => format!(
            "    if (cur.v === {t} && h.arr.length > 0) {{ h.arr[0] = new Node(5, null); const z{k} = new Node(33, null); acc = acc +% z{k}.v; }}\n"
        ),
        14 => format!("    if (cur.v === {t}) {{ cur = new Node(100, cur.next); }}\n"),
        15 => format!("    const nx{k} = cur.next;\n    if (nx{k} !== null && cur.v === {t}) {{ cur.next = nx{k}.next; const w{k} = new Node(22, null); acc = acc +% w{k}.v; }}\n"),
        16 => format!("    if (cur.v === {t}) {{ acc = acc +% clearGlobalRead(cur); }}\n"),
        _ => format!("    if (cur.v === {t} && h.arr.length > 0) {{ const pp{k} = h.arr.pop(); if (pp{k} !== null) {{ acc = acc +% pp{k}.v; }} }}\n"),
    }
}

fn gen_chain_prog(seed: u64) -> String {
    let mut r = Lcg(seed.wrapping_mul(0x9E37_79B9) ^ 0x5DEECE66D);
    let n_walks = 1 + r.below(3) as usize;
    let mut funcs = String::new();
    for w in 0..n_walks {
        let src = r.below(4) as usize;
        let init = match src {
            0 => "  let cur = h.head;\n".to_string(),
            1 => "  let cur = h2.head;\n".to_string(),
            2 => "  let cur = gHead;\n".to_string(),
            _ => "  let cur: Node | null = null;\n  if (h.arr.length > 0) { cur = h.arr[0]; }\n".to_string(),
        };
        let mut body = String::new();
        for k in 0..(1 + r.below(4) as usize) {
            body.push_str(&gen_stmt(&mut r, k, src));
        }
        let adv = match r.below(3) {
            0 => "    cur = (step % 2 === 0) ? cur.next : new Node(200 + step, cur.next);\n",
            _ => "    cur = cur.next;\n",
        };
        let after = if r.below(3) == 0 { "  if (cur !== null) { acc = acc +% cur.v; }\n" } else { "" };
        funcs.push_str(&format!(
            "function walk{w}(h: Holder, h2: Holder, lim: i32): Result<i32, string> {{\n{init}  let acc = 0;\n  let step = 0;\n  while (cur !== null && step < lim) {{\n    step += 1;\n    acc = acc +% cur.v;\n{body}{adv}  }}\n{after}  return Ok(acc);\n}}\n"
        ));
    }
    let mut calls = String::new();
    for w in 0..n_walks {
        calls.push_str(&format!(
            "  const r{w} = walk{w}(h, h2, n + 4);\n  switch (r{w}.kind) {{\n    case \"ok\":\n      total = total +% r{w}.value;\n    case \"err\":\n      total = total +% 1000;\n  }}\n"
        ));
    }
    format!(
        r#"{H}{GEN_DECL}
{funcs}
@host export function f(n: i32): i32 {{
  const h = new Holder();
  build(h, 5 + n % 3, 0);
  const h2 = new Holder();
  build(h2, 4, 0);
  const a = new Holder();
  build(a, 5, 0);
  const ah = a.head;
  if (ah !== null) {{ h.arr.push(ah); }}
  a.head = null;
  const g = new Holder();
  build(g, 6, 0);
  gHead = g.head;
  g.head = null;
  const hh = h;
  h.cb = (x: Node): i32 => clearRead(hh, x);
  let total = 0;
{calls}
  h.cb = null;
  gHead = null;
  return total;
}}
"#
    )
}

/// Generated walks over single-owner chains (each node held only by its predecessor, the head by a
/// holder field, a global or an array slot) with dropping calls, closures, recursion, stores into
/// the walked list, `?`, `switch`, nested walks, allocation on one edge, break/continue/return.
/// Freed nodes are reused by a pad allocation so a stale read shows up in the result, and the
/// debug runtime traps on it. `OXI_BA2D_GEN` sets the number of programs (default 200).
#[test]
fn ba_p2d_generated_single_owner_chain_walks() {
    let count: u64 = std::env::var("OXI_BA2D_GEN").ok().and_then(|v| v.parse().ok()).unwrap_or(200);
    let mut with_cursor = 0;
    for seed in 0..count {
        let src = gen_chain_prog(seed);
        let (m1, _) = compile_module(&src, 1, false);
        if m1.funcs.iter().filter(|f| f.name.starts_with("walk")).any(|f| f.blocks.iter().any(|b| b.borrowed.contains(&true))) {
            with_cursor += 1;
        }
        let calls = [("f", 0), ("f", 1), ("f", 2), ("f", 5)];
        for debug in [false, true] {
            let (o0, f0) = run(&src, 0, debug, &calls);
            let (o1, f1) = run(&src, 1, debug, &calls);
            assert_eq!(o0, o1, "seed {seed} debug={debug}\n{src}");
            assert_eq!(o1.live, 0, "seed {seed} debug={debug}: leak\n{src}");
            assert!(f1 <= f0, "seed {seed} debug={debug}: opt1 fuel {f1} > opt0 fuel {f0}\n{src}");
        }
    }
    eprintln!("{with_cursor} of {count} generated programs have a cursor in a walk");
    assert!(with_cursor * 5 >= count, "generator too hostile: only {with_cursor} programs with cursors");
}

fn many_loops_src(k: usize, hostile: bool) -> String {
    let mut body = String::new();
    for i in 0..k {
        let hz = if hostile {
            format!("    if (c{i}.v === 99) {{ return s +% clearRead(h, c{i}); }}\n")
        } else {
            String::new()
        };
        body.push_str(&format!(
            "  let c{i} = h.head;\n  while (c{i} !== null) {{\n    s = s +% c{i}.v;\n{hz}    c{i} = c{i}.next;\n  }}\n"
        ));
    }
    format!(
        "{H}{GEN_DECL}\nfunction big(h: Holder): i32 {{\n  let s = 0;\n{body}  return s;\n}}\n@host export function f(n: i32): i32 {{\n  const h = new Holder();\n  build(h, n, 0);\n  return big(h);\n}}\n"
    )
}

/// BA-P2d-03: cursor inference dropped one rejected web per validation round, and every round
/// re-ran the model over the whole function: cubic in the number of loops (200 hostile loops in
/// one function: 5.9 s against 27 ms with cursors off). Now every blamed web goes in one round.
#[test]
fn ba_p2d_03_cursor_inference_is_not_cubic_in_rejected_loops() {
    let src = many_loops_src(150, true);
    let (m0, _) = lowered(&src);
    let t = std::time::Instant::now();
    let mut off = m0.clone();
    opt::optimize_with_cursors(&mut off, 1, false);
    let t_off = t.elapsed();
    let t = std::time::Instant::now();
    let mut on = m0.clone();
    let st = opt::optimize_with_cursors(&mut on, 1, true);
    let t_on = t.elapsed();
    assert_eq!(st.borrowed_block_params, 0);
    assert_eq!(opt::check_module(&on), Vec::<String>::new());
    assert!(
        t_on < t_off * 60 + std::time::Duration::from_millis(200),
        "cursor inference {t_on:?} vs {t_off:?} without it"
    );
}

/// Timing table for the report (`--ignored --nocapture`).
#[test]
#[ignore]
fn probe_compile_time_many_loops() {
    for k in [50usize, 100, 200, 400] {
        for hostile in [false, true] {
            let src = many_loops_src(k, hostile);
            let (m0, _) = lowered(&src);
            let t = std::time::Instant::now();
            let mut off = m0.clone();
            opt::optimize_with_cursors(&mut off, 1, false);
            let t_off = t.elapsed();
            let t = std::time::Instant::now();
            let mut on = m0.clone();
            let st = opt::optimize_with_cursors(&mut on, 1, true);
            let t_on = t.elapsed();
            eprintln!(
                "k={k} hostile={hostile}: optimize off {t_off:?} on {t_on:?} borrowed {}",
                st.borrowed_block_params
            );
        }
    }
}

/// BA-P2d-01 in the generator's shape: `Result` walk, the cursor goes to a dropping call in a
/// `return` (the helper reuses the freed slots and retains the node: `stale_object` in debug).
#[test]
fn ba_p2d_01c_cursor_to_dropping_call_in_result_return() {
    let src = format!(
        r#"{H}{GEN_DECL}
function walk0(h: Holder, h2: Holder, lim: i32): Result<i32, string> {{
  let cur = h.head;
  let acc = 0;
  let step = 0;
  while (cur !== null && step < lim) {{
    step += 1;
    acc = acc +% cur.v;
    if (cur.v === 3) {{ return Ok(acc +% clearRead(h, cur)); }}
    cur = cur.next;
  }}
  return Ok(acc);
}}
@host export function f(n: i32): i32 {{
  const h = new Holder();
  build(h, 5, 0);
  const h2 = new Holder();
  const r = walk0(h, h2, n + 4);
  switch (r.kind) {{
    case "ok":
      return r.value;
    case "err":
      return 1000;
  }}
}}
"#
    );
    differential(&src, &[("f", 1), ("f", 3)]);
}
