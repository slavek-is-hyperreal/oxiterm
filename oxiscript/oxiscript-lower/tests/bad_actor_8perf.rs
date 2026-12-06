#![allow(clippy::all, clippy::pedantic, clippy::nursery, dead_code)]
//! BAD ACTOR 8.Perf slice 1: opt level 1 against opt level 0.
//!
//! Convention: `r_perf_*` = a finding (fails today), `probe_perf_*` = an attack that held.
//! Every probe compiles the same source at opt 0 and opt 1, runs it in Linked and in
//! LinkedDebug (`stale_object` trap 65, 0xDD poisoning) and requires identical logs,
//! results, trap kinds and live-object counts after deinit.
//! Heavy tests are ignored in debug builds; run with `--release`.
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;
mod common;
use common::*;
use oxiscript_check::MapLoader;
use oxiscript_lower::{compile_program, Options};
use oxiscript_runtime::{Error, Grants, Limits, Value};
use oxiscript_wasm::RuntimeMode;

#[derive(Debug, Clone, PartialEq)]
struct Outcome {
    compiled: String,
    load: String,
    log: Vec<String>,
    calls: Vec<String>,
    live: i32,
}

fn vstr(v: &Value) -> String {
    match v {
        Value::F32(f) => format!("f32:{:08x}", f.to_bits()),
        Value::F64(f) => format!("f64:{:016x}", f.to_bits()),
        o => format!("{o:?}"),
    }
}

fn errstr(e: &Error) -> String {
    match e {
        Error::Trap(t) => format!("trap:{:?}/{}", t.guest_kind, t.guest_kind_raw),
        o => format!("err:{}", o.code()),
    }
}

fn opts(opt: u8, debug: bool) -> Options {
    Options { runtime: RuntimeMode::Linked, lower_all: true, opt_level: opt, debug_runtime: debug, ..Options::default() }
}

fn wasm_of(src: &str, opt: u8, debug: bool) -> Result<Vec<u8>, String> {
    compile_program("main", src, &mut MapLoader::default(), &interfaces(), &opts(opt, debug)).map(|o| o.wasm).map_err(|e| e.to_string())
}

/// Instantiate (runs `main`), then call every export `name(i32...)` with `seeds`, deinit.
fn run_with(src: &str, opt: u8, debug: bool, limits: Limits, seeds: &[i64]) -> Outcome {
    let wasm = match wasm_of(src, opt, debug) {
        Ok(w) => w,
        Err(e) => return Outcome { compiled: format!("REJECT {e}"), load: String::new(), log: vec![], calls: vec![], live: 0 },
    };
    let env = env_with_limits(limits);
    let mut rt = match env.host.instantiate(&wasm, Grants::all()) {
        Ok(r) => r,
        Err(e) => {
            let log = env.sink.lines().into_iter().map(|l| l.msg).collect();
            return Outcome { compiled: "ok".into(), load: errstr(&e), log, calls: vec![], live: 0 };
        }
    };
    let mut calls = Vec::new();
    let mut names = rt.user_exports();
    names.sort();
    for name in names {
        let Some((ps, _)) = rt.export_type(&name) else { continue };
        for &seed in seeds {
            let mut args = Vec::new();
            let mut ok = true;
            for p in &ps {
                match format!("{p:?}").as_str() {
                    "I32" => args.push(Value::I32(seed as i32)),
                    "I64" => args.push(Value::I64(seed)),
                    _ => ok = false,
                }
            }
            if !ok {
                break;
            }
            match rt.call_export(&name, &args) {
                Ok(r) => calls.push(format!("{name}({seed}) = {}", r.iter().map(vstr).collect::<Vec<_>>().join(","))),
                Err(e) => {
                    calls.push(format!("{name}({seed}) -> {}", errstr(&e)));
                    break;
                }
            }
        }
    }
    let log = env.sink.lines().into_iter().map(|l| l.msg).collect();
    let live = if rt.is_poisoned() { -1 } else { rt.deinit().unwrap_or(-2) };
    Outcome { compiled: "ok".into(), load: String::new(), log, calls, live }
}

fn run(src: &str, opt: u8, debug: bool) -> Outcome {
    run_with(src, opt, debug, Limits::default(), &[0, 1, 2, 3, 7, 30])
}

/// opt 0 and opt 1 agree in Linked and in LinkedDebug; nothing is stale; returns the opt-0 outcome.
#[track_caller]
fn same(src: &str) -> Outcome {
    let a = run(src, 0, false);
    assert_eq!(a.compiled, "ok", "{src}");
    let ((r0, l0), (r1, l1)) = static_rc(src);
    eprintln!("static retain/release opt0 {r0}/{l0} -> opt1 {r1}/{l1}");
    for debug in [false, true] {
        let o0 = run(src, 0, debug);
        let o1 = run(src, 1, debug);
        for c in o1.calls.iter().chain(o0.calls.iter()).chain(std::iter::once(&o1.load)) {
            assert!(!c.contains("/65") && !c.contains("Stale"), "stale_object (debug={debug}): {c}\n{src}");
        }
        assert_eq!(o0, o1, "opt0 vs opt1 differ (debug={debug})\n{src}");
    }
    a
}

fn static_rc(src: &str) -> ((usize, usize), (usize, usize)) {
    let o0 = compile_program("main", src, &mut MapLoader::default(), &interfaces(), &opts(0, false)).unwrap();
    let o1 = compile_program("main", src, &mut MapLoader::default(), &interfaces(), &opts(1, false)).unwrap();
    assert!(oxiscript_ir::opt::check_module(&o1.module).is_empty() || !oxiscript_ir::opt::check_module(&o0.module).is_empty());
    (oxiscript_ir::opt::count_rc(&o0.module), oxiscript_ir::opt::count_rc(&o1.module))
}

const H: &str = "import { Log } from \"host:log\";\n";
const MAIN: &str = "export function main(log: Log): void { log.write(2, \"up\"); }\n";

fn prog(body: &str) -> String {
    format!("{H}{body}\n{MAIN}")
}

// ------------------------------------------------------------------ 1. use-after-free

#[test]
fn probe_perf_borrowed_field_string_after_store_through_alias() {
    let p = prog(
        r#"class C { s: string; constructor(s: string) { this.s = s; } }
@host export function f(n: i32): i32 {
  const a = new C(`x${n}yz`);
  const b = a;
  const s = a.s;
  b.s = `q${n}`;
  const t = a.s;
  return s.byteLength * 100 + t.byteLength + (s.startsWith("x") ? 1000 : 0);
}"#,
    );
    let o = same(&p);
    assert!(o.calls[0].contains("I32(1402)"), "{o:?}");
    let ((r0, l0), (r1, l1)) = static_rc(&p);
    eprintln!("rc {r0}/{l0} -> {r1}/{l1}");
}

#[test]
fn probe_perf_borrowed_array_element_after_aliasing_set() {
    let p = prog(
        r#"@host export function f(n: i32): i32 {
  const xs: string[] = [`a${n}bc`, `d${n}`];
  const ys = xs;
  const e = xs[0];
  ys[0] = "z";
  const g = xs[1];
  xs.pop();
  xs.pop();
  return e.byteLength * 10 + g.byteLength + (e.endsWith("bc") ? 1000 : 0);
}
@host export function inner(n: i32): i32 {
  const g: i32[][] = [[1, 2, 3], [n, n, n, n]];
  const h = g;
  const last = g[1];
  h.pop();
  h[0] = [9];
  return last.length * 10 + last[3] + g[0][0];
}"#,
    );
    same(&p);
}

#[test]
fn probe_perf_global_string_replaced_by_callee() {
    let p = prog(
        r#"let G: string = "init";
let A: i32[] = [1, 2, 3];
function swap(n: i32): void { G = `n${n}`; A = [n]; }
@host export function f(n: i32): i32 {
  G = `start${n}`;
  const s = G;
  const a = A;
  swap(n);
  const t = G;
  return s.byteLength * 100 + t.byteLength * 10 + a.length + A.length;
}"#,
    );
    same(&p);
}

#[test]
fn probe_perf_closure_capture_mutated_by_the_closure() {
    let p = prog(
        r#"class Box { s: string; constructor() { this.s = "b0"; } }
@host export function f(n: i32): i32 {
  const b = new Box();
  b.s = `v${n}long`;
  const set = (k: i32): void => { b.s = `k${k}`; };
  const before = b.s;
  set(n);
  const after = b.s;
  set(n + 1);
  return before.byteLength * 100 + after.byteLength + (before.startsWith("v") ? 7000 : 0);
}"#,
    );
    same(&p);
}

#[test]
fn probe_perf_copy_on_write_with_mutating_receiver() {
    let p = prog(
        r#"struct P { x: i32; y: i32; mutating bump(d: i32): void { this.x += d; } }
struct Q { p: P; s: string; mutating rename(t: string): void { this.s = t; } }
@host export function f(n: i32): i32 {
  const a: P = { x: n, y: 1 };
  let b = a;
  b.bump(10);
  let c = b;
  c.x = 99;
  b.bump(1);
  const arr: P[] = [a, b, c];
  let d = arr[1];
  d.bump(100);
  arr[2].bump(1000);
  return a.x * 1 + b.x * 10 + c.x * 100 + d.x + arr[1].x + arr[2].x;
}
@host export function g(n: i32): i32 {
  const q: Q = { p: { x: n, y: 2 }, s: `s${n}` };
  let r = q;
  r.rename("other");
  r.p.bump(5);
  return q.s.byteLength * 1000 + r.s.byteLength * 100 + q.p.x * 10 + r.p.x;
}"#,
    );
    same(&p);
}

#[test]
fn probe_perf_collections_reentrant_callbacks() {
    let p = prog(
        r#"import { Map, Set } from "std/collections";
@host export function f(n: i32): i32 {
  const m = new Map<string, string>();
  for (const i of range(0, n + 3)) { m.set(`k${i}`, `v${i}x`); }
  let t = 0;
  m.forEach((k: string, v: string): void => {
    m.set(k, `${v}${v}`);
    t += v.byteLength + k.byteLength;
  });
  const v0 = m.getOr("k0", "none");
  m.remove("k0");
  m.set("k0", "short");
  const s = new Set<string>();
  for (const k of m.keys()) { s.add(k); s.add(`${k}`); }
  return t * 1000 + v0.byteLength * 10 + s.size();
}"#,
    );
    same(&p);
}

#[test]
fn probe_perf_custom_hash_eq_reentrant() {
    let p = prog(
        r#"import { Map } from "std/collections";
class K {
  name: string;
  log: string[];
  constructor(n: string, l: string[]) { this.name = n; this.log = l; }
  hash(): u64 { this.log.push(this.name); this.log[0] = `h${this.log.length}`; return this.name.hash(); }
  equals(o: K): bool { this.log.push(o.name); return this.name.equals(o.name); }
}
@host export function f(n: i32): i32 {
  const l: string[] = ["start"];
  const m = new Map<K, string>();
  for (const i of range(0, n + 2)) { m.set(new K(`k${i % 3}`, l), `v${i}`); }
  const first = l[0];
  m.set(new K("k1", l), "again");
  return m.size() * 1000 + l.length * 10 + first.byteLength;
}"#,
    );
    same(&p);
}

#[test]
fn probe_perf_try_early_return_and_trap_mid_window() {
    let p = prog(
        r#"class C { s: string; constructor(s: string) { this.s = s; } }
function g(n: i32, c: C): Result<string, string> {
  const s = c.s;
  if (n % 2 === 1) { c.s = "gone"; return Err(s); }
  return Ok(`${s}!`);
}
function h(n: i32, c: C): Result<i32, string> {
  const t = c.s;
  const r = g(n, c)?;
  return Ok(r.byteLength + t.byteLength);
}
@host export function f(n: i32): i32 {
  const c = new C(`abc${n}`);
  switch (h(n, c).kind) { case "ok": return 1; case "err": return 2; }
}
@host export function trapper(n: i32): i32 {
  const c = new C(`abc${n}`);
  const s = c.s;
  const xs: i32[] = [1, 2];
  c.s = "x";
  return s.byteLength + xs[n];
}"#,
    );
    same(&p);
}

#[test]
fn probe_perf_switch_loop_shapes() {
    let p = prog(
        r#"type U = { kind: "a"; s: string } | { kind: "b"; n: i32 } | { kind: "c"; xs: i32[] };
class Hold { u: U; constructor(u: U) { this.u = u; } }
@host export function f(n: i32): i32 {
  const h = new Hold({ kind: "a", s: `s${n}` });
  let acc = 0;
  for (let i = 0; i < n + 3; i++) {
    const u = h.u;
    switch (u.kind) {
      case "a": h.u = { kind: "b", n: u.s.byteLength }; acc += u.s.byteLength;
      case "b": h.u = { kind: "c", xs: [u.n, i] }; acc += u.n;
      case "c": if (i % 2 === 0) { h.u = { kind: "a", s: `t${u.xs.length}${i}` }; continue; } acc += u.xs[0];
    }
    if (acc > 1000) { break; }
  }
  return acc;
}
@host export function nested(n: i32): i32 {
  let s = "start";
  let t = 0;
  while (t < n * 3 + 2) {
    const prev = s;
    if (t % 3 === 0) { s = `${prev}a`; } else if (t % 3 === 1) { s = prev.slice(1, prev.byteLength); } else { s = `${t}`; }
    t += 1;
    t += prev.byteLength - prev.byteLength;
  }
  return s.byteLength * 100 + t;
}"#,
    );
    same(&p);
}

#[test]
fn probe_perf_pop_alias_and_reassigned_owner() {
    let p = prog(
        r#"class C { s: string; xs: i32[]; constructor(s: string) { this.s = s; this.xs = [1, 2, 3]; } }
struct S { s: string; a: i32[]; }
@host export function f(n: i32): i32 {
  const arr: string[] = [`p${n}`, `q${n}qq`];
  const s = arr[arr.length - 1];
  arr.pop();
  const popped = arr.pop();
  let o: C | null = n >= 0 ? new C(`own${n}`) : null;
  const os = o?.s ?? "none";
  const ox = o?.xs ?? [0];
  o = null;
  let st: S = { s: `st${n}`, a: [n] };
  const ss = st.s;
  const sa = st.a;
  st = { s: "new", a: [] };
  return s.byteLength * 10000 + os.byteLength * 1000 + ox.length * 100 + ss.byteLength * 10 + sa.length + (popped ?? "").byteLength;
}"#,
    );
    same(&p);
}

#[test]
fn probe_perf_strings_through_borrowed_params_and_container_mutation() {
    let p = prog(
        r#"class C { s: string; constructor(s: string) { this.s = s; } }
function use2(c: C, s: string): i32 { c.s = "replaced"; const t = c.s; return s.byteLength * 10 + t.byteLength; }
function deep(c: C, s: string): i32 { const k = s; c.s = `z`; return use2(c, k) + k.byteLength; }
@host export function f(n: i32): i32 {
  const c = new C(`orig${n}long`);
  return deep(c, c.s) + use2(c, c.s);
}"#,
    );
    same(&p);
}

// ------------------------------------------------------------------ 2. R5 / cycles at the memory limit

fn small_limits(pages: u32) -> Limits {
    Limits { fuel_per_call: u64::MAX / 4, max_memory_pages: pages, ..Limits::default() }
}

fn cyc_prog(body: &str, n: u32) -> String {
    format!(
        "{H}class P {{ other: P | null; pad: i64; s: string; f: (() => i32) | null; constructor() {{ this.other = null; this.pad = 0; this.s = \"\"; this.f = null; }} }}\nstruct Pt {{ x: i32; y: i32; }}\nexport function main(log: Log): void {{\n  let keep: P | null = null;\n  let kept = 0;\n  for (let i = 0; i < {n}; i++) {{ {body} }}\n  log.write(2, `done ${{kept}}`);\n}}\n"
    )
}

const CYCLE_SHAPES: &[(&str, &str)] = &[
    ("self", "const a = new P(); a.other = a;"),
    ("2-cycle", "const a = new P(); const b = new P(); a.other = b; b.other = a;"),
    ("ring5", "const a = new P(); let c = a; for (let k = 0; k < 4; k++) { const d = new P(); c.other = d; c = d; } c.other = a;"),
    ("self-closure", "const a = new P(); a.f = (): i32 => a.pad as i32; kept += 1;"),
    ("strings+cycle", "const a = new P(); a.s = `s${i}`; const t = a.s; a.other = a; kept += t.byteLength - t.byteLength;"),
    ("mixed-acyclic", "const p: Pt = { x: i, y: 1 }; const q = p; const xs: i32[] = [i, 1, 2]; const a = new P(); a.other = a; kept += q.x - p.x + xs.length - 3;"),
    ("long-list-kept", "const a = new P(); a.other = keep; if (i % 1000 === 999) { keep = null; } else { keep = a; }"),
];

fn cycle_diff(n: u32, pages: u32) -> Vec<String> {
    let mut bad = Vec::new();
    for (name, body) in CYCLE_SHAPES {
        let src = cyc_prog(body, n);
        let o0 = run_with(&src, 0, false, small_limits(pages), &[]);
        let o1 = run_with(&src, 1, false, small_limits(pages), &[]);
        eprintln!("{name:16} n {n} pages {pages}: opt0 {:?} {:?} | opt1 {:?} {:?}", o0.load, o0.log, o1.load, o1.log);
        assert_eq!(o0.compiled, "ok", "{name}: {}", o0.compiled);
        // opt 1 may survive where opt 0 did not (cheaper), never the other way round
        if o0.load.is_empty() && !o1.load.is_empty() {
            bad.push(format!("{name}: opt0 survives, opt1 {}", o1.load));
        } else if o0.load.is_empty() && o0 != o1 {
            bad.push(format!("{name}: outcome differs: {o0:?} vs {o1:?}"));
        }
    }
    bad
}

#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_perf_cycle_shapes_at_the_memory_limit() {
    let mut bad = Vec::new();
    for (n, pages) in [(20_000u32, 16u32), (100_000, 24), (300_000, 32)] {
        bad.extend(cycle_diff(n, pages));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn probe_perf_r5_relaxed_cycle_capable_pairs_are_elided() {
    // 8.Perf.2b: rule R5 is gone (the bounded out-of-memory collection no longer depends on the
    // candidate distribution): a function that only moves/borrows a cycle-capable class loses
    // its balanced pairs like any other type
    let p = prog(
        r#"class N { next: N | null; constructor() { this.next = null; } }
struct Pt { x: i32; y: i32; }
@host export function f(n: i32): i32 {
  const a = new N();
  const b = new N();
  a.next = b;
  const c = a.next;
  b.next = c;
  const p: Pt = { x: n, y: 1 };
  const q = p;
  return q.x;
}"#,
    );
    same(&p);
    let o0 = compile_program("main", &p, &mut MapLoader::default(), &interfaces(), &opts(0, false)).unwrap();
    let o1 = compile_program("main", &p, &mut MapLoader::default(), &interfaces(), &opts(1, false)).unwrap();
    eprintln!("{:?}", o0.module.funcs.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
    let f0 = o0.module.funcs.iter().find(|f| f.name.starts_with("f.")).unwrap();
    let f1 = o1.module.funcs.iter().find(|f| f.name == f0.name).unwrap();
    let rc_of = |f: &oxiscript_ir::Func, cyc: bool| {
        f.blocks
            .iter()
            .flat_map(|b| &b.insts)
            .filter(|i| match &i.op {
                oxiscript_ir::Op::Retain { val } | oxiscript_ir::Op::Release { val } => {
                    let t = format!("{:?}", f.ty(*val));
                    t.contains("N") == cyc
                }
                _ => false,
            })
            .count()
    };
    assert!(rc_of(f0, true) > 0);
    assert!(rc_of(f1, true) < rc_of(f0, true), "pairs on the cyclic class N must now be elided:\n{}", oxiscript_ir::print_module(&o1.module));
}

// ------------------------------------------------------------------ 3. peephole: generated programs

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Random integer/string/array program whose locals are written in branches, loops, switches
/// and block results (the peephole's SSA assumptions), compared opt 0 vs opt 1 (no model needed).
fn gen_prog(seed: u64) -> String {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut s = String::from(H);
    s.push_str("class C { v: i32; s: string; constructor(v: i32) { this.v = v; this.s = `c${v}`; } }\nstruct P { a: i32; b: i64; }\nfunction id(x: i32): i32 { return x; }\n");
    let nf = 3;
    for f in 0..nf {
        s.push_str(&format!("@host export function f{f}(n: i32): i64 {{\n"));
        s.push_str("  let a: i32 = n; let b: i32 = 1; let c: i64 = 0i64; let t: string = \"t\"; const xs: i32[] = [n, 2, 3]; let p: P = { a: n, b: 7i64 }; const o = new C(n);\n");
        let mut depth = 0usize;
        let k = 6 + r.below(8) as usize;
        gen_block(&mut r, &mut s, k, &mut depth);
        s.push_str("  return c +% (a as i64) +% ((b as i64) *% 31i64) +% (t.byteLength as i64) +% (xs.length as i64) +% p.b +% (o.v as i64) +% (o.s.byteLength as i64);\n}\n");
    }
    s.push_str(MAIN);
    s
}

fn iexpr(r: &mut Rng, d: u32) -> String {
    if d > 2 {
        return ["a", "b", "n", "3", "p.a", "o.v", "xs.length"][r.below(7) as usize].to_string();
    }
    match r.below(9) {
        0 => format!("({} +% {})", iexpr(r, d + 1), iexpr(r, d + 1)),
        1 => format!("({} *% {})", iexpr(r, d + 1), iexpr(r, d + 1)),
        2 => format!("({} > {} ? {} : {})", iexpr(r, d + 1), iexpr(r, d + 1), iexpr(r, d + 1), iexpr(r, d + 1)),
        3 => format!("id({})", iexpr(r, d + 1)),
        4 => format!("t.byteLength"),
        5 => format!("({} ^ {})", iexpr(r, d + 1), iexpr(r, d + 1)),
        6 => format!("xs[{} & 1]", iexpr(r, d + 1)),
        7 => format!("({} -% {})", iexpr(r, d + 1), iexpr(r, d + 1)),
        _ => ["a", "b", "n", "0", "-1", "2147483647"][r.below(6) as usize].to_string(),
    }
}

fn gen_block(r: &mut Rng, s: &mut String, n: usize, depth: &mut usize) {
    for _ in 0..n {
        let k = r.below(if *depth > 2 { 9 } else { 14 });
        match k {
            0 | 1 => s.push_str(&format!("  a = {};\n", iexpr(r, 0))),
            2 => s.push_str(&format!("  b = {};\n", iexpr(r, 0))),
            3 => s.push_str(&format!("  c = c +% ({} as i64);\n", iexpr(r, 0))),
            4 => s.push_str(&format!("  t = `${{t.byteLength > 40 ? 0 : {}}}${{a}}`;\n", iexpr(r, 0))),
            5 => s.push_str(&format!("  xs.push({}); if (xs.length > 20) {{ xs.pop(); xs.pop(); }}\n", iexpr(r, 0))),
            6 => s.push_str(&format!("  p.a = {}; p.b = p.b +% 1i64;\n", iexpr(r, 0))),
            7 => s.push_str(&format!("  o.v = {}; o.s = `${{o.v}}`;\n", iexpr(r, 0))),
            8 => s.push_str(&format!("  {{ const q = p; p.a = 5; c = c +% (q.a as i64); const e = o.s; o.s = \"r\"; c = c +% (e.byteLength as i64); }}\n")),
            9 | 10 => {
                *depth += 1;
                s.push_str(&format!("  if ({} > {}) {{\n", iexpr(r, 0), iexpr(r, 0)));
                { let k = 1 + r.below(3) as usize; gen_block(r, s, k, depth); }
                s.push_str("  } else {\n");
                { let k = r.below(3) as usize; gen_block(r, s, k, depth); }
                s.push_str("  }\n");
                *depth -= 1;
            }
            11 => {
                *depth += 1;
                let v = format!("i{}", r.below(1000));
                s.push_str(&format!("  for (let {v} = 0; {v} < {}; {v}++) {{\n", 1 + r.below(5)));
                s.push_str(&format!("    a = a +% {v};\n"));
                { let k = 1 + r.below(3) as usize; gen_block(r, s, k, depth); }
                if r.below(3) == 0 {
                    s.push_str(&format!("    if (a % 3 === 0) {{ continue; }}\n    if (b % 5 === 1) {{ break; }}\n"));
                }
                s.push_str("  }\n");
                *depth -= 1;
            }
            12 => {
                *depth += 1;
                s.push_str(&format!("  switch (({}) & 3) {{\n", iexpr(r, 0)));
                for cse in 0..3 {
                    s.push_str(&format!("    case {cse}:\n"));
                    { let k = 1 + r.below(2) as usize; gen_block(r, s, k, depth); }
                }
                s.push_str("    default:\n");
                gen_block(r, s, 1, depth);
                s.push_str("  }\n");
                *depth -= 1;
            }
            _ => s.push_str(&format!("  if ({} === 7) {{ return c; }}\n", iexpr(r, 0))),
        }
    }
}

fn gen_campaign(seeds: std::ops::Range<u64>, name: &str) -> (usize, usize, Vec<String>) {
    let mut fails = Vec::new();
    let (mut ran, mut rejected) = (0, 0);
    let off = fuzz_seed::offset(name);
    for seed in seeds {
        let seed = seed + off;
        let src = gen_prog(seed);
        let o0 = run(&src, 0, false);
        if o0.compiled != "ok" {
            rejected += 1;
            if rejected < 3 {
                eprintln!("seed {seed} rejected: {}", o0.compiled.chars().take(300).collect::<String>());
            }
            continue;
        }
        ran += 1;
        let o1 = run(&src, 1, false);
        if o0 != o1 {
            fails.push(format!("seed {seed}:\n opt0 {o0:?}\n opt1 {o1:?}\n{src}"));
        }
        if seed % 10 == 0 {
            // a tenth of the programs also under the debug runtime (stale_object, poisoning)
            let d0 = run(&src, 0, true);
            let d1 = run(&src, 1, true);
            if d0 != d1 || d1.calls.iter().any(|c| c.contains("/65")) {
                fails.push(format!("seed {seed} (debug runtime):\n opt0 {d0:?}\n opt1 {d1:?}\n{src}"));
            }
        }
    }
    (ran, rejected, fails)
}

#[test]
fn probe_perf_generated_programs_short() {
    let (ran, rej, fails) = gen_campaign(0..60, "probe_perf_generated_programs_short");
    eprintln!("generated: {ran} ran, {rej} rejected, {} differ", fails.len());
    assert!(ran >= 50, "generator broken: {rej} rejected");
    assert!(fails.is_empty(), "{}", fails[0]);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_perf_generated_programs_long() {
    let (ran, rej, fails) = gen_campaign(1000..3000, "probe_perf_generated_programs_long");
    eprintln!("generated: {ran} ran, {rej} rejected, {} differ", fails.len());
    assert!(ran >= 1900);
    assert!(fails.is_empty(), "{} differ; first:\n{}", fails.len(), fails[0]);
}

// ------------------------------------------------------------------ 4. itoa swap

const ITOA: &str = r#"import { Log } from "host:log";
function h(s: string): i64 {
  let x: i64 = 1469598103934665603i64;
  for (const b of s.bytes()) { x = (x ^ (b as i64)) *% 1099511628211i64; }
  return x +% (s.byteLength as i64);
}
@host export function t(v: i64, k: i32): i64 {
  switch (k) {
    case 0: return h(`${v.wrapping<i8>()}`);
    case 1: return h(`${v.wrapping<i16>()}`);
    case 2: return h(`${v.wrapping<i32>()}`);
    case 3: return h(`${v}`);
    case 4: return h(`${v.wrapping<u8>()}`);
    case 5: return h(`${v.wrapping<u16>()}`);
    case 6: return h(`${v.wrapping<u32>()}`);
    case 7: return h(`${v.wrapping<u64>()}`);
    case 8: return h(v.toString());
    case 9: return h(v.wrapping<i8>().toString() + v.wrapping<u32>().toString());
    default: return 0i64;
  }
}
export function main(log: Log): void { log.write(2, "up"); }
"#;

fn fnv(s: &str) -> i64 {
    let mut x: i64 = 1469598103934665603;
    for b in s.bytes() {
        x = (x ^ i64::from(b)).wrapping_mul(1099511628211);
    }
    x.wrapping_add(s.len() as i64)
}

fn want_text(v: i64, k: i32) -> String {
    match k {
        0 => (v as i8).to_string(),
        1 => (v as i16).to_string(),
        2 => (v as i32).to_string(),
        3 | 8 => v.to_string(),
        4 => (v as u8).to_string(),
        5 => (v as u16).to_string(),
        6 => (v as u32).to_string(),
        7 => (v as u64).to_string(),
        _ => format!("{}{}", v as i8, v as u32),
    }
}

fn itoa_values(n_random: usize) -> Vec<i64> {
    let mut v: Vec<i64> = vec![0, 1, -1, 9, 10, -9, -10, 99, 100, 127, 128, -128, -129, 255, 256, 32767, 32768, -32768, -32769, 65535, 65536];
    v.extend([i32::MAX as i64, i32::MIN as i64, u32::MAX as i64, u32::MAX as i64 + 1, i64::MAX, i64::MIN, i64::MIN + 1, i64::MAX - 1]);
    let mut p: i64 = 1;
    for _ in 0..19 {
        v.extend([p, p.wrapping_sub(1), p.wrapping_add(1), p.wrapping_neg(), p.wrapping_neg().wrapping_add(1), p.wrapping_neg().wrapping_sub(1)]);
        p = p.wrapping_mul(10);
    }
    for b in 0..64 {
        let x = 1i64 << b;
        v.extend([x, x.wrapping_sub(1), x.wrapping_neg(), !x]);
    }
    let mut r = Rng(fuzz_seed::seed("itoa_values", 0xDEAD_BEEF));
    for i in 0..n_random {
        let x = r.next() as i64;
        v.push(if i % 3 == 0 { x >> (r.below(63)) } else { x });
    }
    v
}

fn itoa_check(n_random: usize) {
    let vals = itoa_values(n_random);
    for opt in [0u8, 1] {
        let wasm = wasm_of(ITOA, opt, false).unwrap();
        let env = env_with_limits(Limits { fuel_per_call: u64::MAX / 4, ..Limits::default() });
        let mut rt = env.host.instantiate(&wasm, Grants::all()).unwrap();
        let mut bad = Vec::new();
        for &v in &vals {
            for k in 0..10 {
                let got = rt.call_export("t", &[Value::I64(v), Value::I32(k)]).unwrap();
                let w = fnv(&want_text(v, k));
                if got != vec![Value::I64(w)] {
                    bad.push(format!("opt{opt} v {v} kind {k}: want {:?}", want_text(v, k)));
                }
            }
        }
        assert!(bad.is_empty(), "{} wrong texts, first: {:?}", bad.len(), &bad[..bad.len().min(5)]);
        assert_eq!(rt.deinit().unwrap(), 0, "leak opt{opt}");
    }
}

#[test]
fn probe_perf_itoa_edges_every_integer_type() {
    itoa_check(200);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_perf_itoa_random_every_integer_type() {
    itoa_check(20_000);
}

#[test]
fn probe_perf_itoa_debug_runtime_and_oom() {
    // the swapped call allocates through the runtime: under the debug runtime and at the memory
    // limit it must behave like the helper (same trap kind, same live count)
    let p = prog(
        r#"@host export function f(n: i32): i32 {
  const keep: string[] = [];
  for (let i = 0; i < 200000 * (n + 1); i++) { keep.push(`${i -% 1000000000}`); }
  return keep.length;
}
@host export function g(n: i32): i32 { let t = 0; for (let i = 0; i < 2000; i++) { const s = `${i *% n}${(i as i64) *% -3i64}`; t += s.byteLength; } return t; }"#,
    );
    for debug in [false, true] {
        let a = run_with(&p, 0, debug, small_limits(48), &[0, 1, 2]);
        let b = run_with(&p, 1, debug, small_limits(48), &[0, 1, 2]);
        eprintln!("debug={debug}\n opt0 {a:?}\n opt1 {b:?}");
        // the g() results must agree; f traps out_of_memory in both or opt 1 gets further
        let gs = |o: &Outcome| o.calls.iter().filter(|c| c.starts_with("g(")).cloned().collect::<Vec<_>>();
        assert_eq!(gs(&a), gs(&b));
        let fa = a.calls.iter().filter(|c| c.starts_with("f(")).cloned().collect::<Vec<_>>();
        let fb = b.calls.iter().filter(|c| c.starts_with("f(")).cloned().collect::<Vec<_>>();
        assert!(fa.iter().zip(&fb).all(|(x, y)| x == y || x.contains("->")), "{fa:?} vs {fb:?}");
        assert!(!fb.iter().any(|c| c.contains("/65")));
    }
}

// ------------------------------------------------------------------ 5. array-literal rewrite

#[test]
fn probe_perf_array_literal_semantics() {
    let p = prog(
        r#"let K: i32 = 0;
function tick(v: i32): i32 { K = K * 10 + v; return v; }
@host export function f(n: i32): i32 {
  const a: i32[] = [n, n + 1, 3];
  a.push(4); a.push(5); a.push(6); a.push(7); a.push(8); a.push(9);
  const b: u8[] = [1u8, 255u8, 0u8];
  const c: bool[] = [true, false, n > 2];
  const d: f64[] = [1.5, -0.0, 2.0];
  const e: i64[] = [9223372036854775807i64, -1i64];
  const g: i32[][] = [[1, 2], [3], [], [n]];
  K = 0;
  const h: i32[] = [tick(1), tick(2), tick(3), tick(n)];
  const x = n; const y = n * 2;
  const i2: i32[] = [x, y, x, y, x];
  i2.pop(); i2.pop();
  const big: i32[] = [0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59,60,61,62,63,64];
  big.push(65);
  let sum = 0;
  for (const v of big) { sum += v; }
  for (const v of a) { sum += v * 3; }
  const one: i32[] = [n];
  one[0] = 77;
  return sum + (b[1] as i32) + (c[2] ? 1 : 0) + (d.length * 1000) + (e.length * 10000) + g.length * 100000 + g[3][0] + K * 7 + i2.length + i2[2] + one[0] + (b.length as i32);
}
@host export function oob(n: i32): i32 { const a: i32[] = [1, 2, 3]; return a[n]; }"#,
    );
    same(&p);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_perf_array_literal_at_the_memory_limit() {
    let p = prog(
        r#"@host export function f(n: i32): i32 {
  const keep: i32[][] = [];
  for (let i = 0; i < 400000; i++) { keep.push([i, n, 3]); }
  return keep.length;
}"#,
    );
    for pages in [16u32, 40, 64] {
        let a = run_with(&p, 0, false, small_limits(pages), &[1]);
        let b = run_with(&p, 1, false, small_limits(pages), &[1]);
        eprintln!("pages {pages}: opt0 {:?} live {} | opt1 {:?} live {}", a.calls, a.live, b.calls, b.live);
        // opt 1 allocates exactly 3 elements (opt 0 the growth capacity): it may survive where opt 0
        // traps out_of_memory, never the other way round
        let ok0 = a.calls.iter().all(|c| !c.contains("->"));
        let ok1 = b.calls.iter().all(|c| !c.contains("->"));
        assert!(!ok0 || ok1, "opt0 survives, opt1 not: {a:?} {b:?}");
        if ok0 {
            assert_eq!(a, b);
        }
    }
}

// ------------------------------------------------------------------ 6. fuel

fn fuel_calls(src: &str, opt: u8, export: &str, args: &[i32]) -> Vec<(u64, String)> {
    let wasm = wasm_of(src, opt, false).unwrap();
    let env = env_with_limits(Limits { fuel_per_call: u64::MAX / 4, ..Limits::default() });
    let mut rt = env.host.instantiate(&wasm, Grants::all()).unwrap();
    args.iter()
        .map(|a| {
            let r = rt.call_export(export, &[Value::I32(*a)]).map(|v| format!("{v:?}")).unwrap_or_else(|e| errstr(&e));
            (rt.last_fuel_used(), r)
        })
        .collect()
}

/// Opt 1 never needs more fuel than opt 0 in steady state (every call after the first).
#[test]
fn probe_perf_opt1_never_costs_more_fuel() {
    let progs = [
        ("small itoa", prog("@host export function f(n: i32): i32 { const s = `${n}`; return s.byteLength; }"), vec![0, 1, 9, -1]),
        ("i64 itoa", prog("@host export function f(n: i32): i32 { const s = `${(n as i64) *% 1000000007i64}`; return s.byteLength; }"), vec![0, 1, 2]),
        ("one push nolit", prog("@host export function f(n: i32): i32 { const a: i32[] = []; const z = n + 0; a.push(z); return a.length; }"), vec![0, 1]),
        ("two lits", prog("@host export function f(n: i32): i32 { const a: i32[] = [n]; const b: i32[] = [n, n, n, n, n]; return a.length + b.length; }"), vec![0, 1]),
        ("lit+2push x1000", prog("@host export function f(n: i32): i32 { let t = 0; for (let i = 0; i < 1000; i++) { const a: i32[] = [n, 1]; a.push(i); a.push(2); t += a.length; } return t; }"), vec![0, 1, 2]),
        ("lit3+1push x1000", prog("@host export function f(n: i32): i32 { let t = 0; for (let i = 0; i < 1000; i++) { const a: i32[] = [n, 1, 2]; a.push(i); t += a.length; } return t; }"), vec![0, 1, 2]),
        ("one lit", prog("@host export function f(n: i32): i32 { const a: i32[] = [n]; return a.length; }"), vec![0, 1]),
        ("lit then push", prog("@host export function f(n: i32): i32 { const a: i32[] = [n, 1]; for (let i = 0; i < 20; i++) { a.push(i); } return a.length; }"), vec![0, 3]),
        ("bool str", prog("@host export function f(n: i32): i32 { const s = `${n > 1}${n}`; return s.byteLength; }"), vec![0, 5]),
    ];
    let mut worse = Vec::new();
    for (name, src, args) in &progs {
        let a = fuel_calls(src, 0, "f", args);
        let b = fuel_calls(src, 1, "f", args);
        for (k, ((fa, ra), (fb, rb))) in a.iter().zip(&b).enumerate() {
            assert_eq!(ra, rb, "{name}");
            eprintln!("{name:14} opt0 {fa:7} opt1 {fb:7}");
            // the first call of an instance pays one-time slab set-up (see r_perf_array_literal_first_call_costs_more_fuel)
            if k > 0 && fb > fa {
                worse.push(format!("{name}: opt0 {fa} < opt1 {fb}"));
            }
        }
    }
    assert!(worse.is_empty(), "{}", worse.join("\n"));
}

/// The fuel limit is the only allowed difference: run a fuel-heavy program under a tight limit;
/// whatever opt 0 completes, opt 1 completes with the same result, and log lines written before
/// opt 0 ran out are a prefix of opt 1's.
#[test]
fn probe_perf_fuel_exhaustion_is_the_only_difference() {
    let p = format!(
        "{H}@host export function f(n: i32): i32 {{ let t = 0; for (let i = 0; i < n * 2000; i++) {{ const s = `${{i}}`; t += s.byteLength; }} return t; }}\nexport function main(log: Log): void {{ for (let i = 0; i < 50; i++) {{ log.write(2, `l${{i}}`); }} }}\n"
    );
    let lim = Limits { fuel_per_call: 3_000_000, ..Limits::default() };
    let a = run_with(&p, 0, false, lim.clone(), &[1, 2, 4, 8, 16, 32]);
    let b = run_with(&p, 1, false, lim, &[1, 2, 4, 8, 16, 32]);
    eprintln!("opt0 {:?}\nopt1 {:?}", a.calls, b.calls);
    assert_eq!(a.log, b.log);
    let k = a.calls.iter().position(|c| c.contains("->")).unwrap_or(a.calls.len());
    assert_eq!(a.calls[..k], b.calls[..k]);
    assert!(b.calls.len() >= k);
}

/// FINDING P-01 (LOW): the exact-size array literal costs MORE fuel than opt 0 on the first call
/// of an instance: `[n]` allocates a 1-element data block (a size class opt 0 never touches, since
/// its first push allocates the growth capacity), so the runtime sets up one more slab. The cost is
/// one-time per size class and instance (later calls are cheaper at opt 1), but it breaks the
/// claim "opt 1 only ever finishes where opt 0 ran out of fuel": a call that fits the fuel limit at
/// opt 0 by less than the difference runs out at opt 1.
#[test]
fn r_perf_array_literal_first_call_costs_more_fuel() {
    let src = prog("@host export function f(n: i32): i32 { const a: i32[] = [n, 1]; for (let i = 0; i < 20; i++) { a.push(i); } return a.length; }");
    let a = fuel_calls(&src, 0, "f", &[1]);
    let b = fuel_calls(&src, 1, "f", &[1]);
    eprintln!("first call: opt0 {} opt1 {}", a[0].0, b[0].0);
    // make it observable: a fuel limit between the two
    let lim = Limits { fuel_per_call: (a[0].0 + b[0].0) / 2, ..Limits::default() };
    let o0 = run_with(&src, 0, false, lim.clone(), &[1]);
    let o1 = run_with(&src, 1, false, lim, &[1]);
    // the allowed direction (opt 1 finishes where opt 0 runs out) is fine; the reverse is not
    let o1_failed = o1.calls.iter().any(|c| c.contains("trap"));
    let o0_failed = o0.calls.iter().any(|c| c.contains("trap"));
    assert!(!(o1_failed && !o0_failed), "opt 1 runs out of fuel where opt 0 finishes: {:?} vs {:?}", o0.calls, o1.calls);
    assert!(a[0].0 >= b[0].0, "first call costs more fuel at opt 1");
}

// ------------------------------------------------------------------ IR level: shapes the model accepts

/// Run a hand-written IR module (export `@f(i32) -> i32`) at opt `level` under the debug runtime.
fn ir_run(text: &str, level: u8) -> String {
    let mut m = oxiscript_ir::parse_module(text).unwrap_or_else(|e| panic!("{e}"));
    assert!(oxiscript_ir::opt::check_module(&m).is_empty(), "{:?}", oxiscript_ir::opt::check_module(&m));
    oxiscript_ir::opt::optimize(&mut m, level);
    let o = oxiscript_wasm::CompileOptions { runtime: RuntimeMode::Linked, debug_runtime: true, allow_raw_exports: true, opt: level, ..oxiscript_wasm::CompileOptions::default() };
    let wasm = oxiscript_wasm::compile(&m, &o).unwrap_or_else(|e| panic!("{e}"));
    let env = env();
    let mut rt = env.host.instantiate(&wasm, Grants::all()).unwrap();
    let r = rt.call_export("f", &[Value::I32(1)]).map(|v| format!("{v:?}")).unwrap_or_else(|e| errstr(&e));
    let live = if rt.is_poisoned() { -1 } else { rt.deinit().unwrap_or(-2) };
    format!("{r} live {live}")
}

/// FINDING P-02 (LOW, latent): `array.pop` moves the array's reference out as a NEW root, so an
/// element borrowed earlier by `array.get` and the popped value are the same object under two
/// roots. Neither `array.pop` nor the `release` of the (leaf) popped string counts as a dropping
/// operation for R2, so the pass deletes the borrow's protecting `retain`/`release` and the
/// following `str.len` reads a freed string (`stale_object` under the debug runtime). The model
/// accepts the function, so the pass's own precondition holds. Not reachable from source today
/// only because the lowering puts `array.pop` behind a branch (the pair window is one block).
/// Fix: treat `array.pop` (and any release of a value whose root is not the protected one, when it
/// can alias, i.e. same type) as dangerous in R2.
#[test]
fn r_perf_ir_pop_alias_use_after_free() {
    let text = r#"oxiir 1
module "t"
data @a = "ab"
data @b = "cd"
export func @f(%n: i32) -> i32 {
entry:
  %ca: str = str.const @a
  %cb: str = str.const @b
  %s: str = str.concat %ca, %cb
  %arr: [str] = array.empty
  array.push %arr, %s
  %z: i32 = const 0
  %e: str = array.get %arr, %z
  retain %e
  %p: str = array.pop %arr
  release %p
  %len: i32 = str.len %e
  release %e
  release %arr
  ret %len
}
"#;
    let a = ir_run(text, 0);
    let b = ir_run(text, 1);
    eprintln!("opt0 {a} | opt1 {b}");
    assert_eq!(a, b);
}

/// Side observation (not caused by 8.Perf, identical at opt 0 and opt 1; fixed in 8.Perf.2b, now a regression test): garbage cycles through a
/// self-capturing closure are not reclaimed by the in-call out-of-memory collection, while plain
/// self-cycles of the same class are. Reported for 8.M (P-04).
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn r_perf_side_self_capturing_closure_cycles_defeat_oom_collection() {
    let mut bad = Vec::new();
    for (n, pages) in [(5_000u32, 16u32), (20_000, 16), (20_000, 64), (200_000, 64)] {
        for (name, body) in [("self", "const a = new P(); a.other = a;"), ("self-closure", "const a = new P(); a.f = (): i32 => a.pad as i32; kept += 1;")] {
            let src = cyc_prog(body, n);
            for opt in [0u8, 1] {
                let o = run_with(&src, opt, false, small_limits(pages), &[]);
                eprintln!("{name:13} n {n:6} pages {pages}: opt{opt} load {:?} log {:?}", o.load, o.log);
                if !o.load.is_empty() {
                    bad.push(format!("{name} n {n} pages {pages} opt{opt}: {}", o.load));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// ------------------------------------------------------------------ 2b. 8.Perf.2b: R5 relaxed

/// One opt-0 / opt-1 pair per (shape, pages, n): opt 1 may survive where opt 0 traps out of memory,
/// never the other way round. The grid is the one that exposed the candidate-order dependence of
/// the bounded out-of-memory collection (43 of 144 runs trapped before the fix) and the slab
/// allocation that failed with free, aligned slabs available.
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_perf2b_oom_grid_opt1_survives_wherever_opt0_does() {
    let shapes = [
        ("self", "const a = new P(); a.other = a;"),
        (
            "2cyc",
            "const a = new P(); const b = new P(); a.other = b; b.other = a;",
        ),
        (
            "self-closure",
            "const a = new P(); a.f = (): i32 => a.pad as i32; kept += 1;",
        ),
    ];
    let mut bad = Vec::new();
    for (name, body) in shapes {
        for pages in [24u32, 40, 56, 64, 96] {
            for n in [20_000u32, 60_000, 200_000] {
                let src = cyc_prog(body, n);
                let o0 = run_with(&src, 0, false, small_limits(pages), &[]);
                let o1 = run_with(&src, 1, false, small_limits(pages), &[]);
                if o0.load.is_empty() && (o0 != o1) {
                    bad.push(format!(
                        "{name} pages {pages} n {n}: opt0 survives ({:?}), opt1 {:?} {:?}",
                        o0.log, o1.load, o1.log
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The first allocation failure with a large buffered candidate set must not depend on how many
/// candidates there are: 200k self-cycles at 64 pages traps at opt 0 and opt 1 on the old runtime.
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_perf2b_self_cycles_at_64_pages_survive_at_both_levels() {
    let src = cyc_prog("const a = new P(); a.other = a;", 200_000);
    for opt in [0u8, 1] {
        let o = run_with(&src, opt, false, small_limits(64), &[]);
        assert_eq!(o.load, "", "opt {opt}: {o:?}");
        assert_eq!(o.live, 0, "opt {opt} leaks after deinit");
    }
}

/// Class graphs through the relaxed rule: results, traps and leak counts (`live` after deinit)
/// agree with opt 0, and nothing is stale in the debug runtime (`same` checks all of it).
#[test]
fn probe_perf2b_class_graphs_agree_with_opt0() {
    let progs = [
        // ring built by moves, then dropped (cycle: needs the collector, `deinit` reclaims it)
        r#"class N { next: N | null; v: i32; constructor(v: i32) { this.next = null; this.v = v; } }
@host export function f(n: i32): i32 {
  const head = new N(0);
  let cur = head;
  for (const i of range(1, n % 40 + 2)) { const x = new N(i); cur.next = x; cur = x; }
  cur.next = head;
  let s = 0;
  let p: N | null = head;
  for (let k = 0; k < 7; k++) { if (p !== null) { s = s + p.v; p = p.next; } }
  return s;
}"#,
        // doubly linked pairs: back pointer + forward pointer, one side moved, the other used after
        r#"class D { a: D | null; b: D | null; v: i32; constructor(v: i32) { this.a = null; this.b = null; this.v = v; } }
@host export function f(n: i32): i32 {
  const x = new D(n);
  const y = new D(n + 1);
  x.a = y;
  y.b = x;
  y.a = x;
  const z = y.b;
  if (z !== null) { return z.v + y.v + x.v; }
  return -1;
}"#,
        // value escapes into an array and a field and is read after both
        r#"class E { v: i32; o: E | null; constructor(v: i32) { this.v = v; this.o = null; } }
@host export function f(n: i32): i32 {
  const arr: E[] = [];
  const holder = new E(0);
  const x = new E(n);
  arr.push(x);
  holder.o = x;
  x.o = holder;
  const y = arr[0];
  y.v = y.v + 1;
  const hv = holder.o;
  return x.v + (hv !== null ? hv.v : 0) + arr.length;
}"#,
        // overwrite the field that a borrowed local came from, then read the local
        r#"class F { c: F | null; v: i32; constructor(v: i32) { this.c = null; this.v = v; } }
function swap(o: F, other: F): i32 {
  const old = o.c;
  o.c = other;
  if (old !== null) { return old.v; }
  return -1;
}
@host export function f(n: i32): i32 {
  const o = new F(1);
  o.c = new F(n);
  const r = swap(o, new F(5));
  const c = o.c;
  return r + (c !== null ? c.v : 0);
}"#,
        // self-capturing closure: a cycle through the closure environment
        r#"class G { f: (() => i32) | null; v: i32; constructor(v: i32) { this.f = null; this.v = v; } }
@host export function f(n: i32): i32 {
  const g = new G(n);
  g.f = (): i32 => g.v + 1;
  const h = g.f;
  if (h !== null) { return h(); }
  return 0;
}"#,
    ];
    for p in progs {
        let o = same(&prog(p));
        assert_eq!(o.live, 0, "leak after deinit:\n{p}");
    }
}
