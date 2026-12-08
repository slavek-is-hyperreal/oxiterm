#![allow(clippy::all, clippy::pedantic, clippy::nursery, dead_code)]
//! Stage 8.Perf.2c: type-graph reachability for `dangerous` (R2) and `acyclic`.
//!
//! Covers:
//! * Static retain/release counts across all AWFY ports and control workloads (opt 0 vs opt 1).
//! * Opt 0 vs Opt 1 differential equivalence on multi-class graphs, generic containers,
//!   unions, arrays, closures, aliasing stores/calls, and Towers/List patterns.
//! * Acyclic candidate-skipping verification (`STAT_CANDIDATES == 0` when all managed
//!   types are acyclic, while genuine cycles are still collected and leaks still reported).

use oxiscript_lower::{compile_source_output, Options};
use oxiscript_runtime::{Error, Grants, Host, Limits, Value};
use std::path::PathBuf;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn interfaces() -> Vec<oxiscript_abi::idl::Interface> {
    oxiscript_native_host::provided_interfaces()
}

fn opts(opt: u8) -> Options {
    Options {
        opt_level: opt,
        lower_all: true,
        ..Options::default()
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Outcome {
    load: String,
    calls: Vec<String>,
    live_collected: i32,
    live: i32,
}

fn errstr(e: &Error) -> String {
    match e {
        Error::Trap(t) => format!("trap:{:?}", t.guest_kind),
        o => format!("err:{}", o.code()),
    }
}

fn run_prog(src: &str, opt: u8, args: &[(&str, Vec<Value>)]) -> (Outcome, u64, u32) {
    let out = compile_source_output(src, &interfaces(), &opts(opt))
        .unwrap_or_else(|e| panic!("compile opt{opt}: {e}\n{src}"));
    let host = Host::new(Limits {
        fuel_per_call: u64::MAX / 4,
        max_memory_pages: 4096,
        max_module_bytes: 16 << 20,
        ..Limits::default()
    });
    let mut rt = match host.instantiate(&out.wasm, Grants::all()) {
        Ok(r) => r,
        Err(e) => {
            return (
                Outcome {
                    load: errstr(&e),
                    calls: vec![],
                    live_collected: -9,
                    live: -9,
                },
                0,
                0,
            );
        }
    };
    let mut calls = Vec::new();
    let mut total_fuel = 0u64;
    for (name, a) in args {
        match rt.call_export(name, a) {
            Ok(v) => {
                total_fuel += rt.last_fuel_used();
                calls.push(format!("{name}={v:?}"));
            }
            Err(e) => {
                calls.push(format!("{name}->{:?}", errstr(&e)));
                break;
            }
        }
    }
    if rt.is_poisoned() {
        return (
            Outcome {
                load: String::new(),
                calls,
                live_collected: -1,
                live: -1,
            },
            total_fuel,
            0,
        );
    }
    let cands = rt.collector_stat(1).unwrap().unwrap_or(0);
    let _ = rt.collect_cycles();
    let live_collected = rt.live_objects().unwrap_or(-2);
    let live = rt.deinit().unwrap_or(-2);
    (
        Outcome {
            load: String::new(),
            calls,
            live_collected,
            live,
        },
        total_fuel,
        cands,
    )
}

const H: &str = "export function main(): void {}\n";

#[test]
fn awfy_static_rc_counts_and_differential() {
    let ports: &[(&str, i32)] = &[
        ("awfy_cd", 2),
        ("awfy_havlak", 1),
        ("awfy_deltablue", 5),
        ("awfy_richards", 1),
        ("awfy_json", 1),
        ("awfy_nbody", 1),
        ("awfy_list", 3),
        ("awfy_towers", 3),
        ("awfy_storage", 3),
        ("awfy_bounce", 3),
        ("awfy_permute", 3),
        ("awfy_queens", 3),
        ("awfy_mandelbrot", 50),
        ("awfy_sieve", 10),
        ("map_set", 200),
        ("tree", 6),
        ("sort", 500),
    ];
    for &(id, n) in ports {
        let src = std::fs::read_to_string(
            repo().join("bench/oxiperf/suites").join(id).join("main.oxs"),
        )
        .unwrap();
        let o1 = compile_source_output(
            &src,
            &[],
            &Options {
                opt_level: 1,
                ..Options::default()
            },
        )
        .unwrap();
        assert_eq!(
            o1.opt_stats.funcs_skipped, 0,
            "{id}: skipped functions in opt"
        );
        let st = &o1.opt_stats;
        eprintln!(
            "STATIC {id:16} opt0 {:3}/{:3} -> opt1 {:3}/{:3}",
            st.retains_before, st.releases_before, st.retains_after, st.releases_after
        );
        // Verify opt 0 vs opt 1 runtime equivalence on all ports (havlak only if fast enough, 1 is ~10G fuel so skip run for havlak in debug)
        if id != "awfy_havlak" {
            let (out0, fuel0, cand0) = run_prog(&src, 0, &[("run", vec![Value::I32(n)])]);
            let (out1, fuel1, cand1) = run_prog(&src, 1, &[("run", vec![Value::I32(n)])]);
            assert_eq!(out0, out1, "{id}: opt 0 vs opt 1 mismatch");
            assert_eq!(out1.live, 0, "{id}: live after deinit = {}", out1.live);
            assert!(
                fuel1 <= fuel0,
                "{id}: opt 1 fuel {fuel1} > opt 0 fuel {fuel0}"
            );
            assert!(
                cand1 <= cand0,
                "{id}: opt 1 candidates {cand1} > opt 0 candidates {cand0}"
            );
            eprintln!("  RUN {id:14} fuel {fuel0} -> {fuel1} cands {cand0} -> {cand1}");
        }
    }
}

#[test]
fn acyclic_types_skip_candidate_buffer_while_cycles_still_collect() {
    // Disjoint acyclic structs, classes, arrays, and unions: STAT_CANDIDATES stays 0 at opt 1
    // (because all types are GREEN), whereas opt 0 buffers shared non-leaf objects.
    let src_acyclic = format!(
        r#"{H}
class Leaf {{ s: string; v: i32; constructor(s: string, v: i32) {{ this.s = s; this.v = v; }} }}
class Box<T> {{ item: T; arr: Leaf[]; constructor(item: T) {{ this.item = item; this.arr = []; }} }}
type Tag = | {{ kind: "a"; x: Leaf }} | {{ kind: "b"; y: string }};
function makeTag(i: i32, l: Leaf): Tag {{
  if (i % 2 === 0) {{ return {{ kind: "a", x: l }}; }}
  return {{ kind: "b", y: l.s }};
}}
@host export function f(n: i32): i32 {{
  let total = 0;
  for (let i = 0; i < n; i++) {{
    const l = new Leaf(`x${{i}}`, i);
    const b = new Box<Leaf>(l);
    b.arr.push(l);
    const b2 = b;
    const t2 = makeTag(i, l);
    total += b2.item.v + b2.arr.length;
    switch (t2.kind) {{
      case "a": total += t2.x.v;
      case "b": total += t2.y.byteLength;
    }}
  }}
  return total;
}}
"#
    );
    let (o0, f0, c0) = run_prog(&src_acyclic, 0, &[("f", vec![Value::I32(200)])]);
    let (o1, f1, c1) = run_prog(&src_acyclic, 1, &[("f", vec![Value::I32(200)])]);
    assert_eq!(o0, o1);
    assert_eq!(o1.load, "");
    assert_eq!(o1.live, 0);
    assert!(c0 > 0, "expected opt 0 to buffer candidates, got {c0}");
    assert_eq!(c1, 0, "expected acyclic types at opt 1 to skip candidate buffer, got {c1}");
    assert!(f1 <= f0, "opt 1 fuel {f1} > opt 0 fuel {f0}");

    // Mixed acyclic wrapper pointing to a real cycle: cycle MUST still be collected (live == 0).
    let src_mixed = format!(
        r#"{H}
class Cyc {{ next: Cyc | null; v: i32; constructor(v: i32) {{ this.next = null; this.v = v; }} }}
class Outer {{ c: Cyc; arr: Cyc[]; constructor(c: Cyc) {{ this.c = c; this.arr = [c]; }} }}
@host export function f(n: i32): i32 {{
  let sum = 0;
  for (let i = 0; i < n; i++) {{
    const a = new Cyc(i);
    const b = new Cyc(i + 1);
    a.next = b;
    b.next = a;
    const o = new Outer(a);
    const o2 = o;
    sum += o2.c.v + o2.arr.length;
  }}
  return sum;
}}
"#
    );
    let (m0, _, _) = run_prog(&src_mixed, 0, &[("f", vec![Value::I32(100)])]);
    let (m1, _, _) = run_prog(&src_mixed, 1, &[("f", vec![Value::I32(100)])]);
    assert_eq!(m0, m1);
    assert_eq!(m1.load, "");
    assert_eq!(m1.live, 0, "mixed acyclic wrapper over cyclic objects leaked: {m1:?}");
}

#[test]
fn class_graph_differential_with_disjoint_classes_generics_closures_unions() {
    let src = format!(
        r#"{H}
interface HasV {{ value(): i32; }}
class Item {{ v: i32; s: string; constructor(v: i32) {{ this.v = v; this.s = `i${{v}}`; }} value(): i32 {{ return this.v; }} }}
class Box<T> {{ inner: T; constructor(inner: T) {{ this.inner = inner; }} }}
class MutNode {{ next: MutNode | null; box: Box<Item>; cb: (() => i32) | null; constructor(b: Box<Item>) {{ this.next = null; this.box = b; this.cb = null; }} }}

function readItem<T extends HasV>(x: T): i32 {{ return x.value(); }}
function dropNode(n: MutNode): i32 {{
  const old = n.next;
  n.next = null;
  if (old !== null) {{ return old.box.inner.v; }}
  return 0;
}}
function swapBoxItem(b: Box<Item>, it: Item): i32 {{
  const old = b.inner;
  b.inner = it;
  return old.v;
}}

@host export function f(n: i32): i32 {{
  let acc = 0;
  let head = new MutNode(new Box<Item>(new Item(0)));
  for (let i = 0; i < n; i++) {{
    const it = new Item(i);
    const bx = new Box<Item>(it);
    const nd = new MutNode(bx);
    nd.next = head;
    head = nd;

    // Borrow Item across MutNode mutation (disjoint from Item if MutNode doesn't drop Item? Wait: MutNode reaches Box<Item> reaches Item!)
    const curItem = head.box.inner;
    acc += dropNode(head);
    acc += curItem.v + readItem(curItem);

    // Borrow Item across swapBoxItem (MUST keep retain on old!)
    const bAlias = head.box;
    const borrowed = bAlias.inner;
    acc += swapBoxItem(head.box, new Item(i + 10));
    acc += borrowed.v + borrowed.s.byteLength;

    // Self-capturing closure through MutNode
    const captured = head;
    head.cb = (): i32 => captured.box.inner.v + 1;
    const fnRef = head.cb;
    if (fnRef !== null) {{ acc += fnRef(); }}
  }}
  return acc;
}}
"#
    );
    let (o0, _, _) = run_prog(
        &src,
        0,
        &[("f", vec![Value::I32(1)]), ("f", vec![Value::I32(15)])],
    );
    let (o1, _, _) = run_prog(
        &src,
        1,
        &[("f", vec![Value::I32(1)]), ("f", vec![Value::I32(15)])],
    );
    assert_eq!(o0, o1);
    assert_eq!(o1.load, "");
    assert_eq!(o1.live, 0);
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const MULTI_DECL: &str = r#"
class Leaf {
  v: i32;
  s: string;
  constructor(v: i32) { this.v = v; this.s = `l${v}`; }
}
class Pair {
  a: Leaf;
  b: Leaf | null;
  arr: Leaf[];
  constructor(a: Leaf) { this.a = a; this.b = null; this.arr = [a]; }
}
class Outer {
  next: Outer | null;
  pair: Pair;
  cb: (() => i32) | null;
  constructor(p: Pair) { this.next = null; this.pair = p; this.cb = null; }
}
let gLeaf: Leaf | null = null;
let gOuter: Outer | null = null;

function swapLeaf(p: Pair, l: Leaf): i32 {
  const old = p.a;
  p.a = l;
  return old.v;
}
function dropOuter(o: Outer): i32 {
  const old = o.next;
  o.next = null;
  if (old !== null) { return old.pair.a.v; }
  return 0;
}
function readLeaf(l: Leaf): i32 { return l.v + l.s.byteLength; }
"#;

fn gen_multi_stmt(r: &mut Lcg, k: usize) -> String {
    let i = r.below(3);
    let j = r.below(3);
    let c = k * 100 + r.below(100) as usize;
    match r.below(16) {
        0 => format!("const l{c} = p{i}.a; acc += swapLeaf(p{i}, new Leaf({c})); acc += readLeaf(l{c});"),
        1 => format!("const l{c} = p{i}.a; if (p{i}.arr.length > 0) {{ p{i}.arr[0] = new Leaf({c}); }} acc += l{c}.v;"),
        2 => format!("const a{c} = p{i}.arr; if (p{i}.arr.length > 0) {{ p{i}.arr[0] = l{j}; }} acc += a{c}.length;"),
        3 => format!("p{i}.b = l{j}; const b{c} = p{i}.b; p{i}.b = null; if (b{c} !== null) {{ acc += b{c}.v; }}"),
        4 => format!("o{i}.next = o{j}; acc += dropOuter(o{i});"),
        5 => format!("const p{c}_ref = o{i}.pair; o{i}.next = o{j}; acc += dropOuter(o{i}); acc += p{c}_ref.a.v;"),
        6 => format!("const arr{c} = o{i}.pair.arr; arr{c}.push(new Leaf({c})); acc += arr{c}.length;"),
        7 => format!("const pop{c} = o{i}.pair.arr.pop(); if (pop{c} !== null) {{ acc += pop{c}.v; }}"),
        8 => format!("gLeaf = l{i}; const gl{c} = gLeaf; gLeaf = null; if (gl{c} !== null) {{ acc += gl{c}.v; }}"),
        9 => format!("gOuter = o{i}; const go{c} = gOuter; gOuter = o{j}; if (go{c} !== null) {{ acc += go{c}.pair.a.v; }}"),
        10 => format!("const cap{c} = o{i}; o{i}.cb = (): i32 => cap{c}.pair.a.v + {c}; const h{c} = o{i}.cb; if (h{c} !== null) {{ acc += h{c}(); }}"),
        11 => format!("const k{c} = l{i}; o{j}.cb = (): i32 => k{c}.v; const f{c} = o{j}.cb; if (f{c} !== null) {{ acc += f{c}(); }}"),
        12 => format!("l{i} = new Leaf({c});"),
        13 => format!("p{i} = new Pair(l{j});"),
        14 => format!("o{i} = new Outer(p{j});"),
        _ => format!("if (p{i}.arr.length > 0) {{ const x{c} = p{i}.arr[0]; acc += readLeaf(x{c}); }}"),
    }
}

#[test]
fn probe_p2c_generated_multi_class_graphs() {
    let count: u64 = std::env::var("OXI_BA_GEN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200);
    for seed in 0..count {
        let mut r = Lcg(seed * 7919 + 42);
        let n = 4 + r.below(8) as usize;
        let body: String = (0..n)
            .map(|k| format!("    {}\n", gen_multi_stmt(&mut r, k)))
            .collect();
        let src = format!(
            "{H}{MULTI_DECL}\n@host export function f(n: i32): i32 {{\n  let acc = 0;\n  let l0 = new Leaf(1); let l1 = new Leaf(2); let l2 = new Leaf(3);\n  let p0 = new Pair(l0); let p1 = new Pair(l1); let p2 = new Pair(l2);\n  let o0 = new Outer(p0); let o1 = new Outer(p1); let o2 = new Outer(p2);\n  for (let it = 0; it < n; it++) {{\n{body}  }}\n  return acc;\n}}\n"
        );
        let (o0, _, _) = run_prog(&src, 0, &[("f", vec![Value::I32(0)]), ("f", vec![Value::I32(1)]), ("f", vec![Value::I32(10)])]);
        let (o1, f1, _) = run_prog(&src, 1, &[("f", vec![Value::I32(0)]), ("f", vec![Value::I32(1)]), ("f", vec![Value::I32(10)])]);
        assert_eq!(o0, o1, "seed {seed}:\n{src}");
        assert_eq!(o1.load, "", "seed {seed}: load failed: {}", o1.load);
        assert_eq!(o1.live, 0, "seed {seed}: leak after deinit:\n{src}");
        assert!(f1 > 0);
    }
}
