#![allow(clippy::all, clippy::pedantic, clippy::nursery, dead_code)]
//! BAD ACTOR 8.Perf.2b (RC elision in class code, rule R5 removed; OOM collection and slab fixes).
//!
//! Convention: `r_p2b_*` = a finding (the reproducer; passes once fixed), `probe_p2b_*` = an attack
//! that held. Heavy tests are ignored in debug builds; run with `--release`.
mod common;
use common::*;
use oxiscript_check::MapLoader;
use oxiscript_lower::{compile_program, Options};
use oxiscript_runtime::{Error, Grants, Limits, Value};
use oxiscript_wasm::RuntimeMode;

fn opts(opt: u8, debug: bool) -> Options {
    Options { runtime: RuntimeMode::Linked, lower_all: true, opt_level: opt, debug_runtime: debug, ..Options::default() }
}

fn wasm_of(src: &str, opt: u8, debug: bool) -> Vec<u8> {
    compile_program("main", src, &mut MapLoader::default(), &interfaces(), &opts(opt, debug)).map(|o| o.wasm).unwrap_or_else(|e| panic!("compile: {e}\n{src}"))
}

fn ir_of(src: &str, opt: u8) -> String {
    let o = compile_program("main", src, &mut MapLoader::default(), &interfaces(), &opts(opt, false)).unwrap();
    oxiscript_ir::print_module(&o.module)
}

fn errstr(e: &Error) -> String {
    match e {
        Error::Trap(t) => format!("trap:{:?}", t.guest_kind),
        o => format!("err:{}", o.code()),
    }
}

fn limits(pages: u32) -> Limits {
    Limits { fuel_per_call: u64::MAX / 4, max_memory_pages: pages, ..Limits::default() }
}

/// What one run observed.
#[derive(Debug, Clone, PartialEq)]
struct Obs {
    /// "" or the error of instantiation (`main`)
    load: String,
    /// results / errors of the calls
    calls: Vec<String>,
    /// live objects after the calls and one `collect_cycles` (before deinit)
    live_collected: i32,
    /// live objects after deinit (deinit + collect_cycles)
    live: i32,
}

/// Instantiate (runs `main`), call `f(arg)` for every arg, collect, deinit.
fn obs(src: &str, opt: u8, debug: bool, l: Limits, args: &[i32]) -> Obs {
    let wasm = wasm_of(src, opt, debug);
    let env = env_with_limits(l);
    let mut rt = match env.host.instantiate(&wasm, Grants::all()) {
        Ok(r) => r,
        Err(e) => return Obs { load: errstr(&e), calls: vec![], live_collected: -9, live: -9 },
    };
    let mut calls = Vec::new();
    for &a in args {
        match rt.call_export("f", &[Value::I32(a)]) {
            Ok(r) => calls.push(format!("{r:?}")),
            Err(e) => {
                calls.push(errstr(&e));
                break;
            }
        }
    }
    if rt.is_poisoned() {
        return Obs { load: String::new(), calls, live_collected: -1, live: -1 };
    }
    let _ = rt.collect_cycles();
    let live_collected = rt.live_objects().unwrap_or(-2);
    let live = rt.deinit().unwrap_or(-2);
    Obs { load: String::new(), calls, live_collected, live }
}

const H: &str = "import { Log } from \"host:log\";\nexport function main(log: Log): void { log.write(2, \"up\"); }\n";

/// Cycles closed by a *moved* value (the last-use `retain; store; release` collapses to the store,
/// so that value no longer becomes a collection candidate). The object of the closing store always
/// gets a later release (its kept temp retain, or the local's own final release), so a candidate
/// exists after the cycle is closed: opt 1 reclaims everything opt 0 does, also when an allocation
/// sits between the first candidate and the closing store.
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_p2b_cycles_closed_by_moves_are_still_collected() {
    let decl = "class N { kids: N[]; other: N | null; constructor() { this.kids = []; this.other = null; } }";
    let shapes = [
        "const a = new N(); const b = new N(); a.kids.push(b); a.kids[0].kids.push(a);",
        "const a = new N(); const b = new N(); a.kids.push(b); a.kids[0].other = a;",
        "const a = new N(); const b = new N(); a.kids.push(b); const z = new N(); z.other = null; a.kids[0].other = a;",
    ];
    for body in shapes {
        let src = format!("{H}{decl}\n@host export function f(n: i32): i32 {{\n  for (let i = 0; i < n; i++) {{ {body} }}\n  return n;\n}}\n");
        for (pages, n) in [(1000u32, 100i32), (24, 200_000)] {
            let o0 = obs(&src, 0, false, limits(pages), &[n]);
            let o1 = obs(&src, 1, false, limits(pages), &[n]);
            assert_eq!(o0, o1, "pages {pages} n {n}:\n{body}");
            assert_eq!((o1.live_collected, o1.live), (0, 0), "{body}");
        }
    }
}

// ------------------------------------------------------------------ deferred destruction moves to a later call

/// `drop` lets go of a big array of class objects (its destruction is deferred: every `release`
/// and every allocation drains a bounded share of the queue), then reads class objects out of a
/// small array; `work` allocates and computes. At opt 0 the reads' retain/release pairs drain the
/// queue inside `drop`; at opt 1 they are elided (rule R5 is gone), so the queue is still full when
/// `drop` returns and the next guest call (`work`) pays for the destruction.
const SHIFT_PROG: &str = r#"
class Node { next: Node | null; v: i32; constructor(v: i32, next: Node | null) { this.next = next; this.v = v; } }
let gBig: Node[] = [];
let gArr: Node[] = [];
@host export function build(n: i32): i32 {
  for (let i = 0; i < n; i++) { gBig.push(new Node(i, null)); }
  if (gArr.length === 0) { for (let i = 0; i < 64; i++) { gArr.push(new Node(i, null)); } }
  return n;
}
@host export function drop(k: i32): i32 {
  gBig = [];
  let s = 0;
  for (let i = 0; i < k; i++) { const a = gArr[i % gArr.length]; s = s + a.v; }
  return s;
}
@host export function work(k: i32): i32 {
  let s = 0;
  for (let i = 0; i < k; i++) {
    const t = new Node(i, null);
    s = s + t.v;
    for (let j = 0; j < 40; j++) { s = (s +% j) % 1000003; }
  }
  return s;
}
"#;

/// build x4 (15,000 objects each), three small `work` calls (housekeeping settles), `drop`, `work`.
/// Returns the fuel of every call, or the error of the first failing call.
fn shift_run(opt: u8, fuel: u64) -> Vec<Result<u64, String>> {
    let src = format!("{H}{SHIFT_PROG}");
    let wasm = wasm_of(&src, opt, false);
    let env = env_with_limits(Limits { fuel_per_call: fuel, ..Limits::default() });
    let mut rt = env.host.instantiate(&wasm, Grants::all()).unwrap();
    let mut out = Vec::new();
    let seq = [("build", 15_000), ("build", 15_000), ("build", 15_000), ("build", 15_000), ("work", 1), ("work", 1), ("work", 1), ("drop", 4000), ("work", 4000)];
    for (name, arg) in seq {
        match rt.call_export(name, &[Value::I32(arg)]) {
            Ok(_) => {
                out.push(Ok(rt.last_fuel_used()));
                if std::env::var_os("OXI_BA_TRACE").is_some() {
                    eprintln!("  opt{opt} after {name}: pending {:?} gc {:?}", rt.collector_stat(0), rt.collector_stats());
                }
            }
            Err(e) => {
                out.push(Err(format!("{name}: {}", errstr(&e))));
                break;
            }
        }
    }
    out
}

#[test]
#[ignore = "measurement: prints the per-call fuel"]
fn measure_p2b_shift() {
    for opt in [0u8, 1] {
        eprintln!("SHIFT opt{opt}: {:?}", shift_run(opt, u64::MAX / 4));
    }
}

/// BA-P2b-01: with the fuel limit between the largest opt-0 call and the opt-1 `work` call, opt 0
/// completes every call and opt 1 must too (`ir.md`: opt 1 may complete where opt 0 runs out of
/// fuel, never the other way round).
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn r_p2b_01_deferred_destruction_shifts_fuel_into_a_later_call() {
    let free0 = shift_run(0, u64::MAX / 4);
    let free1 = shift_run(1, u64::MAX / 4);
    for (k, (a, b)) in free0.iter().zip(&free1).enumerate() {
        assert!(b.as_ref().unwrap() <= a.as_ref().unwrap(), "call {k} costs more at opt 1: opt0 {free0:?} opt1 {free1:?}");
    }
    let max0 = free0.iter().map(|r| *r.as_ref().unwrap()).max().unwrap();
    let limit = max0 + max0 / 50;
    let o0 = shift_run(0, limit);
    assert!(o0.iter().all(|r| r.is_ok()), "opt 0 at limit {limit}: {o0:?}");
    let o1 = shift_run(1, limit);
    assert!(o1.iter().all(|r| r.is_ok()), "opt 1 runs out of fuel where opt 0 completes (limit {limit}): opt0 {o0:?} opt1 {o1:?}");
}

// ------------------------------------------------------------------ d57 fuel attribution

const D57_TREES: &str = r#"
type Tree implements Eq =
  | { kind: "leaf"; v: i32 }
  | { kind: "node"; left: Tree; right: Tree };
let gT1: Tree = { kind: "leaf", v: 0 };
let gT2: Tree = { kind: "leaf", v: 0 };
@host export function prep_trees(depth: i32): void {
  let t1: Tree = { kind: "leaf", v: 42 };
  let t2: Tree = { kind: "leaf", v: 42 };
  for (const i of range(0, depth)) {
    t1 = { kind: "node", left: { kind: "leaf", v: i }, right: t1 };
    t2 = { kind: "node", left: { kind: "leaf", v: i }, right: t2 };
  }
  gT1 = t1;
  gT2 = t2;
}
@host export function cmp_trees(): bool {
  return gT1 === gT2;
}
"#;

/// The per-call fuel sequence of `cmp_trees` after every `prep_trees`, with the pending queue.
fn d57_sequences(opt: u8, calls: usize) -> Vec<(i32, Vec<(u64, u32)>, u64)> {
    let src = format!("{H}{D57_TREES}");
    let wasm = wasm_of(&src, opt, false);
    let env = env_with_limits(Limits { fuel_per_call: 50_000_000, ..Limits::default() });
    let mut rt = env.host.instantiate(&wasm, Grants::all()).unwrap();
    let mut out = Vec::new();
    for depth in [50i32, 100, 200, 400] {
        rt.call_export("prep_trees", &[Value::I32(depth)]).unwrap();
        let prep = rt.last_fuel_used();
        if std::env::var_os("OXI_BA_TRACE").is_some() { eprintln!("  prep {depth}: pending {:?} cands {:?} internal {:?}", rt.collector_stat(0), rt.collector_stat(1), rt.collector_stat(4)); }
        let mut seq = Vec::new();
        for _ in 0..calls {
            assert_eq!(rt.call_export("cmp_trees", &[]).unwrap(), vec![Value::I32(1)]);
            let pend = rt.collector_stat(0).unwrap().unwrap_or(0);
            seq.push((rt.last_fuel_used(), pend));
        }
        out.push((depth, seq, prep));
    }
    out
}

#[test]
#[ignore = "measurement: prints the sequences"]
fn measure_p2b_d57_sequences() {
    for opt in [0u8, 1] {
        for (depth, seq, prep) in d57_sequences(opt, 8) {
            eprintln!("D57 opt{opt} depth {depth} prep {prep}: {seq:?}");
        }
    }
}

/// BA-P2b-01 on the d57 program: after the housekeeping fix no `cmp_trees` call carries a share of
/// the previous tree's destruction (pending is 0 after every call), and every call at opt 1 costs at
/// most what it costs at opt 0, except the one-time allocation of the collector's candidate buffer
/// (BA-P2b-02: opt 1 buffers the first candidate one call later than opt 0).
#[test]
fn probe_p2b_d57_every_call_at_most_opt0() {
    let s0 = d57_sequences(0, 4);
    let s1 = d57_sequences(1, 4);
    let mut extra_once = 0u64;
    for ((d, q0, p0), (_, q1, p1)) in s0.iter().zip(&s1) {
        assert!(p1 <= p0, "prep_trees({d}) costs more at opt 1: {p1} > {p0}");
        for (k, ((f0, n0), (f1, n1))) in q0.iter().zip(q1).enumerate() {
            assert_eq!((*n0, *n1), (0, 0), "destruction left pending after cmp_trees (depth {d}, call {k})");
            if f1 > f0 {
                extra_once += f1 - f0;
            }
        }
    }
    assert!(extra_once <= 4096, "opt 1 costs more than the one-time candidate-buffer allocation: {extra_once}\n{s0:?}\n{s1:?}");
}

// ------------------------------------------------------------------ speedup attribution (measurement)

const WORKLOADS: &[(&str, i32)] = &[
    ("awfy_bounce", 3), ("awfy_list", 3), ("awfy_nbody", 1), ("awfy_permute", 3), ("awfy_queens", 3), ("awfy_storage", 3),
    ("awfy_towers", 3), ("awfy_richards", 1), ("awfy_deltablue", 5), ("awfy_havlak", 1), ("awfy_json", 1), ("awfy_cd", 2),
    ("awfy_mandelbrot", 50), ("awfy_sieve", 10), ("sort", 500), ("map_set", 200), ("string_template", 100), ("json_tokenize", 50),
    ("tree", 6), ("matmul", 12), ("lib_levenshtein", 4), ("lib_base64", 2), ("lib_hex", 2), ("lib_color", 40), ("lib_semver", 20),
    ("lib_duration", 30), ("lib_stackblur", 1),
];

fn repo() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn workload_compile(id: &str, opt: u8) -> oxiscript_lower::CompileOutput {
    let src = std::fs::read_to_string(repo().join("bench/oxiperf/suites").join(id).join("main.oxs")).unwrap();
    let o = Options { opt_level: opt, ..Options::default() };
    if let Some(port) = id.strip_prefix("lib_") {
        let psrc = std::fs::read_to_string(repo().join("std-preview").join(port).join(format!("{port}.oxs"))).unwrap();
        let mut loader = MapLoader([(port.to_string(), psrc)].into_iter().collect());
        compile_program("main", &src, &mut loader, &[], &o).unwrap()
    } else {
        compile_program("main", &src, &mut MapLoader::default(), &[], &o).unwrap()
    }
}

/// Per workload: static retain/release, fuel of `run(n_quick)` (first and third call), pages,
/// and the collector's counters after the calls. The R5 column of the report came from a scratch
/// build with the old rule restored (not committed).
#[test]
#[ignore = "measurement: prints a table"]
fn measure_p2b_workloads() {
    let only = std::env::var("OXI_BA_ONLY").ok();
    for &(id, n) in WORKLOADS {
        if only.as_deref().is_some_and(|o| !o.split(',').any(|x| x == id)) {
            continue;
        }
        for opt in [0u8, 1] {
            let out = workload_compile(id, opt);
            let (r, l) = oxiscript_ir::opt::count_rc(&out.module);
            let host = oxiscript_runtime::Host::new(Limits { fuel_per_call: u64::MAX / 4, max_memory_pages: 8192, max_module_bytes: 16 << 20, ..Limits::default() });
            let mut rt = host.instantiate(&out.wasm, Grants::all()).unwrap();
            let mut fuels = Vec::new();
            let mut res = String::new();
            let calls: usize = std::env::var("OXI_BA_CALLS").ok().and_then(|v| v.parse().ok()).unwrap_or(3);
            for _ in 0..calls {
                let v = rt.call_export("run", &[Value::I32(n)]).unwrap();
                res = format!("{v:?}");
                fuels.push(rt.last_fuel_used());
                if std::env::var_os("OXI_BA_TRACE").is_some() {
                    let p = rt.collector_stat(0).unwrap().unwrap_or(0);
                    let g = rt.collector_stats();
                    eprintln!("TRACE {id} opt{opt} fuel {} pending {p} pages {} hk_steps {} hk_fuel {}", rt.last_fuel_used(), rt.memory_pages(), g.steps, g.fuel_total);
                }
            }
            let st = |rt: &mut oxiscript_runtime::Runtime, k: u32| rt.collector_stat(k).unwrap().unwrap_or(9999);
            let (pend, cand, coll, freed, aborts) = (st(&mut rt, 0), st(&mut rt, 1), st(&mut rt, 2), st(&mut rt, 3), st(&mut rt, 6));
            eprintln!(
                "MEASURE {id:16} opt{opt} rc {r:4}/{l:4} fuel1 {:>12} fuel3 {:>12} pages {:5} pending {pend} cand {cand} oom_coll {coll} cycle_freed {freed} aborts {aborts} res {res}",
                fuels[0], fuels[2], rt.memory_pages()
            );
            let cc = rt.collect_cycles().unwrap();
            let live = rt.live_objects().unwrap();
            let after = rt.deinit().unwrap();
            eprintln!("LEAK {id:16} opt{opt} collect_cycles freed {cc} live {live} after_deinit {after}");
        }
    }
}

// ------------------------------------------------------------------ OOM_FIRST_BATCH and a shared live subgraph

/// Many dead self-cycles, each holding a reference into one big live list (the candidates share a
/// live subgraph: a big batch marks it once, small batches mark it again and again).
fn shared_prog(live: u32, n: u32) -> String {
    format!(
        r#"import {{ Log }} from "host:log";
class L {{ next: L | null; v: i32; constructor(v: i32, next: L | null) {{ this.next = next; this.v = v; }} }}
class P {{ other: P | null; l: L | null; pad: i64; constructor() {{ this.other = null; this.l = null; this.pad = 0; }} }}
export function main(log: Log): void {{
  let head: L | null = null;
  for (let i = 0; i < {live}; i++) {{ head = new L(i, head); }}
  for (let i = 0; i < {n}; i++) {{ const a = new P(); a.other = a; a.l = head; }}
  log.write(2, "done");
}}
"#
    )
}

fn shared_grid() -> Vec<(u32, u32, u8, String)> {
    let mut out = Vec::new();
    for live in [500u32, 1500, 3000, 6000] {
        for pages in [24u32, 40, 64] {
            let src = shared_prog(live, 60_000);
            for opt in [0u8, 1] {
                let wasm = wasm_of(&src, opt, false);
                let env = env_with_limits(limits(pages));
                let r = match env.host.instantiate(&wasm, Grants::all()) {
                    Ok(mut rt) => format!("ok live-after-deinit {}", rt.deinit().unwrap_or(-2)),
                    Err(e) => errstr(&e),
                };
                out.push((live, pages, opt, r));
            }
        }
    }
    out
}

/// Opt 1 survives wherever opt 0 does, and nothing leaks. Measured with and without
/// `OOM_FIRST_BATCH` (scratch): the same 8 traps (all at 24 pages, both levels) either way, so the
/// smaller first batch costs nothing on this shape.
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_p2b_shared_live_subgraph_at_the_memory_limit() {
    let g = shared_grid();
    for pair in g.chunks(2) {
        let (live, pages, _, r0) = &pair[0];
        let r1 = &pair[1].3;
        if r0.starts_with("ok") {
            assert_eq!(r0, r1, "live {live} pages {pages}: opt 0 {r0}, opt 1 {r1}");
        }
        for (_, _, opt, r) in pair {
            assert!(r.starts_with("ok live-after-deinit 0") || r == "trap:Some(OutOfMemory)", "opt {opt}: {r}");
        }
    }
}

// ------------------------------------------------------------------ generated class-graph programs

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

/// One statement over locals x0..x3 (all `N`), accumulating into `s`.
fn gen_stmt(r: &mut Lcg, k: usize) -> String {
    let i = r.below(4);
    let j = r.below(4);
    let c = k * 100 + r.below(100) as usize;
    match r.below(20) {
        0 => format!("x{i}.a = x{j};"),
        1 => format!("x{i}.b = x{j}.a;"),
        2 => format!("x{i}.arr.push(x{j});"),
        3 => format!("x{i} = new N({});", c % 1000),
        4 => format!("x{i} = x{j};"),
        5 => format!("s = s + x{i}.v;"),
        6 => format!("const t{c} = x{i}.a; if (t{c} !== null) {{ s = s + t{c}.v; t{c}.v = t{c}.v + 1; }}"),
        7 => format!("if (x{i}.arr.length > 0) {{ const e{c} = x{i}.arr[0]; s = s + e{c}.v; x{i}.arr[0] = x{j}; s = s + e{c}.v; }}"),
        8 => format!("const o{c} = x{i}.a; x{i}.a = x{j}; if (o{c} !== null) {{ s = s + o{c}.v; }}"),
        9 => format!("x{i}.a = null; x{i}.b = null;"),
        10 => format!("const k{c} = x{i}; x{i}.f = (): i32 => k{c}.v + {c}; const h{c} = x{i}.f; if (h{c} !== null) {{ s = s + h{c}(); }}"),
        11 => format!("s = s + swapA(x{i}, x{j});"),
        12 => format!("gN = x{i}; s = s + dropG();"),
        13 => format!("gN = x{i}; x{i} = new N({}); s = s + dropG();", c % 1000),
        14 => format!("s = s + x{i}.bump();"),
        15 => format!("x{i}.selfLink();"),
        16 => format!("const p{c} = x{i}.arr.pop(); if (p{c} !== null) {{ s = s + p{c}.v; }}"),
        17 => format!("x{i}.a = x{j}; x{j}.a = x{i}; x{i} = new N({});", c % 1000),
        18 => format!("const q{c} = x{i}.b; x{i}.b = null; if (q{c} !== null) {{ s = s + q{c}.v; }}"),
        _ => format!("const m{c} = x{i}.a?.v ?? 0; s = s + m{c};"),
    }
}

fn gen_prog(seed: u64) -> String {
    let mut r = Lcg(seed);
    let n = 3 + r.below(10);
    let mut body = String::new();
    for k in 0..n as usize {
        body.push_str("    ");
        body.push_str(&gen_stmt(&mut r, k));
        body.push('\n');
    }
    format!(
        "{H}{GEN_DECL}\n@host export function f(n: i32): i32 {{\n  let s = 0;\n  let x0 = new N(1); let x1 = new N(2); let x2 = new N(3); let x3 = new N(4);\n  for (let it = 0; it < n; it++) {{\n{body}  }}\n  return s;\n}}\n"
    )
}

/// Generated class graphs (aliasing through fields, arrays, closures, method receivers, `this`
/// stored in itself, the only owner overwritten inside a window, global hand-off): opt 0 and opt 1
/// agree on results, traps and live objects after `collect_cycles` and after deinit, in Linked and
/// LinkedDebug (stale-object detection and 0xDD poisoning).
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_p2b_generated_class_graphs() {
    let count: u64 = std::env::var("OXI_BA_GEN").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let mut rejected = 0;
    for seed in 0..count {
        let src = gen_prog(seed * 7919 + 17);
        if let Err(e) = compile_program("main", &src, &mut MapLoader::default(), &interfaces(), &opts(0, false)) {
            if rejected == 0 {
                eprintln!("first rejected program (seed {seed}): {e}\n{src}");
            }
            rejected += 1;
            continue;
        }
        for debug in [false, true] {
            let o0 = obs(&src, 0, debug, Limits::default(), &[0, 1, 3, 20]);
            let o1 = obs(&src, 1, debug, Limits::default(), &[0, 1, 3, 20]);
            assert!(!format!("{o1:?}").contains("Stale"), "stale object at opt 1 (debug={debug}):\n{src}\n{o1:?}");
            assert_eq!(o0, o1, "seed {seed} debug={debug}:\n{src}");
        }
    }
    assert!(rejected * 10 < count, "generator produced {rejected} programs that do not compile");
}

/// The same programs at a tight memory limit: opt 1 may survive where opt 0 traps out of memory,
/// never the other way round. Fails on seed 56 (BA-P2b-03), so it is ignored until that is decided.
#[test]
#[ignore = "BA-P2b-03: survival at the memory limit is best effort (ir.md, owner 2026-12-08); enable with the 8.M recovery follow-up"]
fn probe_p2b_generated_class_graphs_at_the_memory_limit() {
    let count: u64 = std::env::var("OXI_BA_GEN_OOM").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
    for seed in 0..count {
        let src = gen_prog(seed * 104729 + 3);
        if compile_program("main", &src, &mut MapLoader::default(), &interfaces(), &opts(0, false)).is_err() {
            continue;
        }
        let o0 = obs(&src, 0, false, limits(20), &[20_000]);
        let o1 = obs(&src, 1, false, limits(20), &[20_000]);
        if o0.calls.iter().all(|c| !c.starts_with("trap")) {
            assert_eq!(o0, o1, "seed {seed}: opt 0 survives, opt 1 differs:\n{src}");
        } else {
            assert!(o1.calls.iter().all(|c| !c.starts_with("trap") || c.contains("OutOfMemory")), "seed {seed}: {o1:?}");
        }
    }
}

fn gen_src(body: &str) -> String {
    format!(
        "{H}{GEN_DECL}\n@host export function f(n: i32): i32 {{\n  let s = 0;\n  let x0 = new N(1); let x1 = new N(2); let x2 = new N(3); let x3 = new N(4);\n  for (let it = 0; it < n; it++) {{\n{body}\n  }}\n  return s;\n}}\n"
    )
}

/// (opt0 ok, opt1 ok) at `pages`, `n`.
fn gen_ok(body: &str, pages: u32, n: i32) -> (bool, bool) {
    let src = gen_src(body);
    if compile_program("main", &src, &mut MapLoader::default(), &interfaces(), &opts(0, false)).is_err() {
        return (false, false);
    }
    let r = |opt| {
        let o = obs(&src, opt, false, limits(pages), &[n]);
        o.calls.iter().all(|c| !c.starts_with("trap"))
    };
    (r(0), r(1))
}

/// The minimised generated program (seed 56 of the out-of-memory generator): two self-capturing
/// closures per iteration, a borrowed swap, and a no-op `x2 = x2`.
const P2B_03_BODY: &str = "const k15 = x3; x3.f = (): i32 => k15.v + 15; const h15 = x3.f; if (h15 !== null) { s = s + h15(); }
const k50 = x1; x1.f = (): i32 => k50.v + 50; const h50 = x1.f; if (h50 !== null) { s = s + h50(); }
s = s + swapA(x1, x0);
x2 = x2;";

/// BA-P2b-03 (residual, see bad-actor-perf2b.md): at 18 and 20 pages opt 0 completes and opt 1 traps
/// out_of_memory. The only IR difference is the elided `retain/release` of `x2 = x2`, i.e. one
/// collection candidate. Opt 0 itself flips on that source no-op (without `x2 = x2;` it traps at
/// 18 and 20 pages too): the bounded in-call recovery (`push_root`: the candidate buffer is full,
/// cannot grow, and one bounded collection frees no slot) depends on incidental candidates, and
/// without rule R5 opt 0 and opt 1 no longer buffer the same ones.
#[test]
#[ignore = "BA-P2b-03: survival at the memory limit is best effort (ir.md, owner 2026-12-08); enable with the 8.M recovery follow-up"]
fn r_p2b_03_one_elided_candidate_flips_oom_survival() {
    for pages in [16u32, 18, 20, 22, 24] {
        let (ok0, ok1) = gen_ok(P2B_03_BODY, pages, 20_000);
        assert!(!ok0 || ok1, "pages {pages}: opt 0 survives, opt 1 traps out_of_memory");
    }
}

// ------------------------------------------------------------------ D-48: same fuel on every target

/// Per-call fuel of `calls` for `src` (no host imports) compiled at `opt` for `target`.
fn fuel_on_target(src: &str, opt: u8, target: oxiscript_wasm::Target, calls: &[(&str, i32)]) -> Vec<u64> {
    let o = Options { target, opt_level: opt, ..Options::default() };
    let wasm = compile_program("main", src, &mut MapLoader::default(), &[], &o).unwrap_or_else(|e| panic!("{e}")).wasm;
    let host = oxiscript_runtime::Host::with_options(
        Limits { fuel_per_call: u64::MAX / 4, ..Limits::default() },
        oxiscript_runtime::HostOptions { max_target: oxiscript_wasm::Target::Server, ..Default::default() },
    );
    let mut rt = host.instantiate(&wasm, Grants::all()).unwrap();
    calls
        .iter()
        .map(|(name, a)| {
            let args: Vec<Value> = if name.starts_with("cmp") { vec![] } else { vec![Value::I32(*a)] };
            rt.call_export(name, &args).unwrap();
            rt.last_fuel_used()
        })
        .collect()
}

/// The programs of BA-P2b-01 (with the housekeeping fix) give the same per-call fuel for the
/// device, web and server targets at both opt levels.
#[test]
fn probe_p2b_fuel_is_the_same_on_every_target() {
    let d57 = format!("{D57_TREES}\nexport function main(): void {{}}\n");
    let shift = format!("{SHIFT_PROG}\nexport function main(): void {{}}\n");
    let d57_calls: Vec<(&str, i32)> = [50, 400].iter().flat_map(|&d| [("prep_trees", d), ("cmp_trees", 0), ("cmp_trees", 0)]).collect();
    let shift_calls = [("build", 15_000), ("build", 15_000), ("work", 1), ("drop", 4000), ("work", 4000)];
    for (src, calls) in [(&d57, &d57_calls[..]), (&shift, &shift_calls[..])] {
        for opt in [0u8, 1] {
            let dev = fuel_on_target(src, opt, oxiscript_wasm::Target::Device, calls);
            eprintln!("D48 opt {opt}: {dev:?}");
            for t in [oxiscript_wasm::Target::Web, oxiscript_wasm::Target::Server] {
                assert_eq!(fuel_on_target(src, opt, t, calls), dev, "opt {opt} target {t:?}");
            }
        }
    }
}
