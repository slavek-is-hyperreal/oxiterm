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
    let out = compile_program("main", src, &mut loader(), &interfaces(), &opts(opt, inl)).unwrap_or_else(|e| panic!("compile opt{opt}: {e}"));
    let env = env_with_limits(Limits { fuel_per_call: u64::MAX / 4, max_memory_pages: 4096, ..Limits::default() });
    let rc = (out.opt_stats.retains_after, out.opt_stats.releases_after);
    let st = out.opt_stats.inline.clone();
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
    (Obs { calls, live }, fuel, rc, st)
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
    let mut on = InlineOptions::from_env();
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
        let (off, f_off, rc_off, _) = run(&src, 1, InlineOptions::OFF, n);
        let (onr, f_on, rc_on, st) = run(&src, 1, on, n);
        assert_eq!(o0, off, "{id}: opt 0 vs opt 1 (inliner off)");
        assert_eq!(off, onr, "{id}: inliner off vs on");
        assert_eq!(onr.live, 0, "{id}: leak");
        if f_on > f_off {
            eprintln!("VIOLATION {id}: fuel {f_on} > {f_off}");
            violations += 1;
        }
        assert!(f_off <= f0, "{id}: fuel {f_off} > opt 0 {f0}");
        sum_off = (sum_off.0 + rc_off.0, sum_off.1 + rc_off.1, sum_off.2 + f_off);
        sum_on = (sum_on.0 + rc_on.0, sum_on.1 + rc_on.1, sum_on.2 + f_on);
        eprintln!(
            "PERF2E {id:16} RC off {:3}/{:3} on {:3}/{:3} | sites {:4} inlined {:4} (+{:4} ops, retried {}, refused {}, site-refused {}) | fuel opt0 {f0} off {f_off} on {f_on} ({:+.1}%)",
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
            100.0 * (f_on as f64 - f_off as f64) / f_off.max(1) as f64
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

#[test]
fn micro_fuel() {
    if std::env::var("OXI_MICRO").is_err() {
        return;
    }
    let src = r#"
function big(m: u64, neg: bool): i32 {
  let k: i32 = 0;
  let x = m;
  while (x > 0u64) { k = k + 1; x = x / 10u64; }
  if (neg) { k = k + 1; }
  return k + 7 * 3 + 2 * 11 + 5 - 4 + 1 + 9 + 8 + 2 * 3;
}
function w(x: i64): i32 {
  const neg = x < 0;
  const ax = neg ? -x : x;
  return big(ax as u64, neg);
}
@host export function run(n: i32): i32 {
  let t = 0;
  for (let i = 0; i < n; i++) {
    t = t + w(i as i64) + w(-(i as i64)) + w(1);
  }
  return t;
}
"#;
    for pol in [InlineOptions::OFF, InlineOptions::from_env()] {
        let (o, f, rc, st) = run(src, 1, pol, 1000);
        eprintln!("MICRO {:?} fuel {f} inlined {} {:?}", pol.max_ops, st.inlined, o);
    }
}
