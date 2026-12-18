#![allow(clippy::all, clippy::pedantic, clippy::nursery, dead_code)]
//! Stage 8.Perf.2e: the small-function IR inliner. Static retain/release counts, results, leaks and fuel of every
//! OxiPerf workload with the inliner off and on, at opt 1, against opt 0 (`OXI_PERF2E_ONLY=<substring>` limits the set).
mod common;
use common::*;
use oxiscript_check::MapLoader;
use oxiscript_ir::inline::InlineOptions;
use oxiscript_lower::{compile_program, Options};
use oxiscript_runtime::{Error, Grants, Limits, Value};
use oxiscript_wasm::RuntimeMode;

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn loader() -> MapLoader {
    let mut m = MapLoader::default();
    if let Ok(rd) = std::fs::read_dir(root().join("std-preview")) {
        for e in rd.filter_map(|e| e.ok()) {
            let port = e.file_name().to_string_lossy().to_string();
            if let Ok(src) = std::fs::read_to_string(e.path().join(format!("{port}.oxs"))) {
                m.0.insert(port.clone(), src);
            }
        }
    }
    m
}

fn opts(opt: u8, inl: InlineOptions) -> Options {
    Options { runtime: RuntimeMode::Linked, lower_all: false, opt_level: opt, inline: inl, ..Options::default() }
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

fn run(src: &str, opt: u8, inl: InlineOptions, n: i32) -> (Obs, u64, (usize, usize), oxiscript_ir::inline::InlineStats) {
    let (o, f, rc, st, _, _) = run_full(src, opt, inl, n);
    (o, f, rc, st)
}

/// Also: the wasm bytes and the largest frame (values) of any function.
fn run_full(src: &str, opt: u8, inl: InlineOptions, n: i32) -> (Obs, u64, (usize, usize), oxiscript_ir::inline::InlineStats, Vec<u8>, Vec<u32>) {
    let out = compile_program("main", src, &mut loader(), &interfaces(), &opts(opt, inl)).unwrap_or_else(|e| panic!("compile opt{opt}: {e}"));
    let env = env_with_limits(Limits { fuel_per_call: u64::MAX / 4, max_memory_pages: 4096, ..Limits::default() });
    let rc = (out.opt_stats.retains_after, out.opt_stats.releases_after);
    let st = out.opt_stats.inline.clone();
    let frame = oxiscript_wasm::frame::frame_values(&out.wasm).unwrap_or_default();
    let wasm = out.wasm.clone();
    let mut rt = env.host.instantiate(&out.wasm, Grants::all()).unwrap_or_else(|e| panic!("instantiate: {e}"));
    let mut calls = Vec::new();
    let mut fuel = 0u64;
    match rt.call_export("run", &[Value::I32(n)]) {
        Ok(v) => {
            fuel += rt.last_fuel_used();
            calls.push(format!("run={v:?}"));
        }
        Err(e) => calls.push(format!("run->{}", errstr(&e))),
    }
    let _ = rt.collect_cycles();
    let live = rt.deinit().unwrap_or(-2);
    (Obs { calls, live }, fuel, rc, st, wasm, frame)
}

const PORTS: &[(&str, i32)] = &[
    ("awfy_bounce", 3),
    ("awfy_cd", 2),
    ("awfy_deltablue", 5),
    ("awfy_json", 1),
    ("awfy_list", 3),
    ("awfy_mandelbrot", 50),
    ("awfy_nbody", 1),
    ("awfy_permute", 3),
    ("awfy_queens", 3),
    ("awfy_richards", 1),
    ("awfy_sieve", 10),
    ("awfy_storage", 3),
    ("awfy_towers", 3),
    ("json_tokenize", 50),
    ("lib_base64", 2),
    ("lib_color", 40),
    ("lib_duration", 30),
    ("lib_hex", 2),
    ("lib_levenshtein", 4),
    ("lib_semver", 20),
    ("map_set", 200),
    ("matmul", 12),
    ("sort", 500),
    ("string_template", 100),
    ("tree", 6),
];

#[test]
fn inliner_on_the_oxiperf_workloads() {
    let only = std::env::var("OXI_PERF2E_ONLY").ok();
    let threshold = std::env::var("OXI_PERF2E_MAX_OPS").ok().and_then(|v| v.parse::<usize>().ok());
    // the inliner is off by default in the compiler; this test always runs its tuned configuration (or what `OXI_INLINE` says)
    let mut on = if std::env::var("OXI_INLINE").is_ok() { InlineOptions::from_env() } else { InlineOptions::DEFAULT };
    if let Some(n) = threshold {
        on.max_ops = n;
    }
    let (mut sum_off, mut sum_on) = ((0usize, 0usize, 0u64), (0usize, 0usize, 0u64));
    let mut violations = 0;
    for &(id, n) in PORTS {
        if only.as_ref().is_some_and(|o| !id.contains(o.as_str())) {
            continue;
        }
        let src = std::fs::read_to_string(root().join("bench/oxiperf/suites").join(id).join("main.oxs")).unwrap();
        let (o0, f0, _, _) = run(&src, 0, InlineOptions::OFF, n);
        let (off, f_off, rc_off, _, w_off, fr_off) = run_full(&src, 1, InlineOptions::OFF, n);
        let (onr, f_on, rc_on, st, w_on, fr_on) = run_full(&src, 1, on, n);
        assert_eq!(o0, off, "{id}: opt 0 vs opt 1 (inliner off)");
        assert_eq!(off, onr, "{id}: inliner off vs on");
        assert_eq!(onr.live, 0, "{id}: leak");
        if f_on > f_off {
            eprintln!("VIOLATION {id}: fuel {f_on} > {f_off}");
            violations += 1;
        }
        assert!(f_off <= f0, "{id}: fuel {f_off} > opt 0 {f0}");
        let grown: Vec<(i64, i64)> = fr_off.iter().zip(&fr_on).filter(|(a, b)| a != b).map(|(a, b)| (i64::from(*a), i64::from(*b))).collect();
        let _ = (&w_off, &w_on);
        sum_off = (sum_off.0 + rc_off.0, sum_off.1 + rc_off.1, sum_off.2 + f_off);
        sum_on = (sum_on.0 + rc_on.0, sum_on.1 + rc_on.1, sum_on.2 + f_on);
        eprintln!(
            "PERF2E {id:16} RC off {:3}/{:3} on {:3}/{:3} | sites {:4} inlined {:4} (+{:4} ops, retried {}, refused {}, site-refused {}) | fuel opt0 {f0} off {f_off} on {f_on} ({:+.1}%) | frames: grown functions {} (largest growth {}, largest grown frame {}) of {}",
            rc_off.0,
            rc_off.1,
            rc_on.0,
            rc_on.1,
            st.call_sites,
            st.inlined,
            st.ops_added,
            st.retried,
            st.refused,
            st.site_refused,
            100.0 * (f_on as f64 - f_off as f64) / f_off.max(1) as f64,
            grown.len(),
            grown.iter().map(|(a, b)| b - a).max().unwrap_or(0),
            grown.iter().map(|(_, b)| *b).max().unwrap_or(0),
            fr_on.len()
        );
    }
    assert_eq!(violations, 0, "fuel above the inliner-off arm");
    eprintln!("PERF2E total RC off {}/{} on {}/{}; fuel off {} on {}", sum_off.0, sum_off.1, sum_on.0, sum_on.1, sum_off.2, sum_on.2);
}

#[test]
fn dump_ir() {
    let Ok(id) = std::env::var("OXI_PERF2E_DUMP") else { return };
    let opt: u8 = std::env::var("OXI_PERF2E_DUMP_OPT").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let src = std::fs::read_to_string(root().join("bench/oxiperf/suites").join(&id).join("main.oxs")).unwrap();
    let out = compile_program("main", &src, &mut loader(), &interfaces(), &opts(opt, if std::env::var("OXI_PERF2E_DUMP_INL").is_ok() { InlineOptions::from_env() } else { InlineOptions::OFF })).unwrap();
    let o = std::env::var("OXI_PERF2E_DUMP_OUT").unwrap();
    std::fs::write(&o, oxiscript_ir::print_module(&out.module)).unwrap();
    std::fs::write(format!("{o}.wat"), wasmprinter::print_bytes(&out.wasm).unwrap()).unwrap();
    std::fs::write(format!("{o}.wasm"), &out.wasm).unwrap();
}

fn region_costs(body: &wasmparser::FunctionBody) -> Vec<(usize, u32)> {
    // (depth, cost) per region in order of creation; wasmi rule of fuel-calibration.md 5a
    use wasmparser::Operator::*;
    let mut regs: Vec<(usize, u32)> = vec![(0, 1)];
    let mut locals = 0u32;
    for l in body.get_locals_reader().unwrap() {
        locals += l.unwrap().0;
    }
    regs[0].1 += locals.div_ceil(8);
    let mut cur: Vec<usize> = vec![0];
    let mut kinds: Vec<bool> = vec![false]; // true = this control frame made a region
    let mut rd = body.get_operators_reader().unwrap();
    while !rd.eof() {
        let op = rd.read().unwrap();
        let c = !matches!(op, Nop | Drop | Block { .. } | Loop { .. } | Unreachable | Return | Else | End);
        match &op {
            Loop { .. } => {
                regs.push((cur.len(), 1));
                cur.push(regs.len() - 1);
                kinds.push(true);
            }
            If { .. } => {
                // the `if` itself belongs to the enclosing region
                let top = *cur.last().unwrap();
                regs[top].1 += 1;
                regs.push((cur.len(), 1));
                cur.push(regs.len() - 1);
                kinds.push(true);
                continue;
            }
            Else => {
                // else makes a new site replacing the then site
                let k = cur.len() - 1;
                regs.push((k, 1));
                cur[k] = regs.len() - 1;
            }
            Block { .. } => kinds.push(false),
            End => {
                if kinds.len() > 1 {
                    if kinds.pop().unwrap() {
                        cur.pop();
                    }
                }
            }
            _ => {}
        }
        if c {
            let top = *cur.last().unwrap();
            regs[top].1 += 1;
        }
    }
    regs
}

#[test]
fn region_diff() {
    let (Ok(a), Ok(b)) = (std::env::var("OXI_RD_A"), std::env::var("OXI_RD_B")) else { return };
    let load = |p: &str| -> Vec<Vec<(usize, u32)>> {
        let wasm = std::fs::read(p).unwrap();
        let mut v = Vec::new();
        for pl in wasmparser::Parser::new(0).parse_all(&wasm) {
            if let Ok(wasmparser::Payload::CodeSectionEntry(body)) = pl {
                v.push(region_costs(&body));
            }
        }
        v
    };
    let (ra, rb) = (load(&a), load(&b));
    for (i, (x, y)) in ra.iter().zip(rb.iter()).enumerate() {
        if x != y {
            eprintln!("FUNC {i}: A {:?}\n        B {:?}", x, y);
        }
    }
}


// ---- semantics of the inliner on small programs: results, traps, leaks and fuel against opt 0 and the inliner off

fn exec(src: &str, opt: u8, inl: InlineOptions, debug: bool, calls: &[(&str, i32)]) -> (Obs, u64, oxiscript_ir::inline::InlineStats) {
    let o = Options { runtime: RuntimeMode::Linked, lower_all: true, opt_level: opt, inline: inl, debug_runtime: debug, ..Options::default() };
    let out = compile_program("main", src, &mut MapLoader::default(), &interfaces(), &o).unwrap_or_else(|e| panic!("compile opt{opt}: {e}\n{src}"));
    let st = out.opt_stats.inline.clone();
    let env = env_with_limits(Limits { fuel_per_call: u64::MAX / 4, max_memory_pages: 4096, ..Limits::default() });
    let mut rt = match env.host.instantiate(&out.wasm, Grants::all()) {
        Ok(r) => r,
        Err(e) => return (Obs { calls: vec![errstr(&e)], live: -9 }, 0, st),
    };
    let mut res = Vec::new();
    let mut fuel = 0u64;
    for &(name, a) in calls {
        match rt.call_export(name, &[Value::I32(a)]) {
            Ok(v) => {
                fuel += rt.last_fuel_used();
                res.push(format!("{name}({a})={v:?}"));
            }
            Err(e) => {
                res.push(format!("{name}({a})->{}", errstr(&e)));
                break;
            }
        }
    }
    if rt.is_poisoned() {
        return (Obs { calls: res, live: -1 }, fuel, st);
    }
    let _ = rt.collect_cycles();
    let live = rt.deinit().unwrap_or(-2);
    (Obs { calls: res, live }, fuel, st)
}

/// opt 0, opt 1 without the inliner and with it (every site policy, one block and several blocks), in the release and the
/// debug runtime (`stale_object`): the same observations, no leak, fuel never above the inliner-off arm for the default.
fn agree(name: &str, src: &str, calls: &[(&str, i32)]) -> oxiscript_ir::inline::InlineStats {
    let mut stats = oxiscript_ir::inline::InlineStats::default();
    for debug in [false, true] {
        let (o0, _, _) = exec(src, 0, InlineOptions::OFF, debug, calls);
        let (off, f_off, _) = exec(src, 1, InlineOptions::OFF, debug, calls);
        assert_eq!(o0, off, "{name}: opt 0 against opt 1 without the inliner");
        for sites in [oxiscript_ir::inline::SitePolicy::Head, oxiscript_ir::inline::SitePolicy::Any] {
            for multi in [false, true] {
                let inl = InlineOptions { sites, multi_block: multi, ..InlineOptions::DEFAULT };
                let (on, f_on, st) = exec(src, 1, inl, debug, calls);
                assert_eq!(off, on, "{name}: inliner off against on (sites {sites:?}, multi {multi}, debug {debug})");
                assert!(on.live == 0 || off.live != 0, "{name}: leak with the inliner (sites {sites:?}, multi {multi})");
                if sites == oxiscript_ir::inline::SitePolicy::Head && !multi {
                    assert!(f_on <= f_off, "{name}: fuel {f_on} above {f_off} (debug {debug})");
                    stats.add(&st);
                }
            }
        }
    }
    stats
}

const HEAD: &str = "import { Log } from \"host:log\";\nexport function main(log: Log): void { log.write(2, \"up\"); }\n";

#[test]
fn p2e_accessors_setters_and_chains() {
    let src = format!(
        r#"{HEAD}
class Node {{ v: i32; next: Node | null; constructor(v: i32) {{ this.v = v; this.next = null; }} }}
function val(n: Node): i32 {{ return n.v; }}
function setv(n: Node, v: i32): void {{ n.v = v; }}
function twice(n: Node): i32 {{ return val(n) + val(n); }}
function mk(v: i32): Node {{ return new Node(v); }}
function ident(n: Node): Node {{ return n; }}
struct P {{ x: i32; y: i32; mutating bump(): void {{ this.x += 1; }} }}
function px(p: P): i32 {{ return p.x; }}
@host export function f(n: i32): i32 {{
  const a = mk(n);
  setv(a, twice(a) + 1);
  const b = ident(a);
  let p: P = {{ x: n, y: 2 }};
  p.bump();
  p.bump();
  return val(b) + px(p);
}}
"#
    );
    let st = agree("accessors", &src, &[("f", 0), ("f", 7), ("f", -3)]);
    assert!(st.inlined > 0, "nothing was inlined: {st:?}");
}

#[test]
fn p2e_cycle_closing_stores_in_small_callees() {
    // the 8.Perf.2c note: a push or setfield of a value that reaches the receiver, moved into a small callee, must keep
    // the cycle collectable (no leak after the collection) with the inliner on
    let src = format!(
        r#"{HEAD}
class H {{ items: H[]; next: H | null; tag: i32; constructor(t: i32) {{ this.items = []; this.next = null; this.tag = t; }} }}
function add(h: H, x: H): void {{ h.items.push(x); }}
function link(a: H, b: H): void {{ a.next = b; }}
@host export function f(n: i32): i32 {{
  const h = new H(n);
  add(h, h);
  const a = new H(1);
  const b = new H(2);
  link(a, b);
  link(b, a);
  let k = 0;
  for (let i = 0; i < n; i++) {{
    const c = new H(i);
    add(c, c);
    link(c, c);
    k += c.items.length;
  }}
  return h.items.length + k + a.tag;
}}
"#
    );
    let st = agree("cycles", &src, &[("f", 0), ("f", 5)]);
    assert!(st.inlined > 0, "nothing was inlined: {st:?}");
}

#[test]
fn p2e_borrowed_load_passed_to_a_small_callee_that_drops_it() {
    // a count-less load (`a[0]`) passed as a borrowed argument to a callee that overwrites the element and then reads the
    // parameter: the spliced body must keep the value alive (the debug runtime's `stale_object` check would trap)
    let src = format!(
        r#"{HEAD}
class Box {{ v: i32; constructor(v: i32) {{ this.v = v; }} }}
function clobber(a: Box[], b: Box): i32 {{ a[0] = new Box(9); return b.v; }}
function readfirst(a: Box[]): i32 {{ return a[0].v; }}
@host export function f(n: i32): i32 {{
  const a: Box[] = [new Box(n)];
  const r = clobber(a, a[0]);
  return r * 100 + readfirst(a);
}}
"#
    );
    agree("borrowed_load", &src, &[("f", 5), ("f", -1)]);
}

#[test]
fn p2e_traps_in_callees_keep_kind_and_call() {
    let src = format!(
        r#"{HEAD}
function at(a: i32[], i: i32): i32 {{ return a[i]; }}
function addo(a: i32, b: i32): i32 {{ return a + b; }}
function div(a: i32, b: i32): i32 {{ return a / b; }}
@host export function g(n: i32): i32 {{
  const a: i32[] = [1, 2, 3];
  return at(a, n);
}}
@host export function h(n: i32): i32 {{ return addo(2147483647, n); }}
@host export function d(n: i32): i32 {{ return div(100, n); }}
"#
    );
    let st = agree("traps", &src, &[("g", 1), ("g", 3), ("h", 0), ("h", 1), ("d", 5), ("d", 0)]);
    assert!(st.inlined > 0, "nothing was inlined: {st:?}");
}

#[test]
fn p2e_exports_closures_and_recursion_stay() {
    let src = format!(
        r#"{HEAD}
function sq(n: i32): i32 {{ return n * n; }}
@host export function pub(n: i32): i32 {{ return sq(n) + 1; }}
function fact(n: i32): i32 {{ if (n <= 1) {{ return 1; }} return n * fact(n - 1); }}
function viaclosure(k: i32): i32 {{ const f = (x: i32): i32 => sq(x) + k; return f(3); }}
@host export function g(n: i32): i32 {{ return pub(n) + fact(5) + viaclosure(n); }}
"#
    );
    let (_, _, st) = exec(&src, 1, InlineOptions::DEFAULT, false, &[("pub", 4), ("g", 2)]);
    assert!(st.inlined > 0);
    agree("exports", &src, &[("pub", 4), ("g", 2)]);
}

#[test]
fn p2e_determinism_and_off_switch() {
    let src = std::fs::read_to_string(root().join("bench/oxiperf/suites/awfy_deltablue/main.oxs")).unwrap();
    let o = |inl| Options { opt_level: 1, inline: inl, ..Options::default() };
    let a = compile_program("main", &src, &mut loader(), &interfaces(), &o(InlineOptions::DEFAULT)).unwrap();
    let b = compile_program("main", &src, &mut loader(), &interfaces(), &o(InlineOptions::DEFAULT)).unwrap();
    assert_eq!(a.wasm, b.wasm, "the inliner must be deterministic");
    let off = compile_program("main", &src, &mut loader(), &interfaces(), &o(InlineOptions::OFF)).unwrap();
    assert_eq!(off.opt_stats.inline.inlined, 0);
    assert!(a.opt_stats.inline.inlined > 0);
    // opt 0 never inlines
    let z = compile_program("main", &src, &mut loader(), &interfaces(), &Options { opt_level: 0, inline: InlineOptions::DEFAULT, ..Options::default() }).unwrap();
    assert_eq!(z.opt_stats.inline.inlined, 0);
}
