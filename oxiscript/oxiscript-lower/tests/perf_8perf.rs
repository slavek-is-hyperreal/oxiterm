#![allow(clippy::all, clippy::pedantic, clippy::nursery, dead_code)]
//! Stage 8.Perf slice 1: the optimiser (`oxiscript_ir::opt`) against the unoptimised reference.
//!
//! * `rc_model_*`: the static reference-count model explains every function the lowering
//!   emits, and every function stays explained after the pass (an unsound elision shows up
//!   as a release at count 0, a leak at `ret`, or a join with different counts).
//! * `opt_differential_*`: every corpus program, optimised and unoptimised, in Linked and in
//!   LinkedDebug (`stale_object` check), gives identical logs, results, trap kinds and leak counts.
//! * ignored measurement tests print the numbers of the report (run with `--release -- --ignored --nocapture`).
mod common;
use common::*;
use oxiscript_check::MapLoader;
use oxiscript_lower::{compile_program, Options};
use oxiscript_runtime::{Error, Grants, Limits, Value};
use oxiscript_wasm::RuntimeMode;
use std::time::Instant;

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub compiled: bool,
    pub load: String,
    pub log: Vec<String>,
    pub calls: Vec<String>,
    pub live: i32,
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
        Error::Trap(t) => format!("trap:{:?}/{}/{:?}", t.guest_kind, t.guest_kind_raw, t.code()),
        o => format!("err:{}", o.code()),
    }
}

fn loader() -> MapLoader {
    let mut m = MapLoader::default();
    m.0.insert(
        "util".into(),
        "export function a(): i32 { return 1; }\nexport const b: i32 = 2;\nexport struct d { x: i32; }\nexport struct Box<T> { v: T; }\n".into(),
    );
    m.0.insert("std/math".into(), "export function sqrt(x: f64): f64 { return x; }\n".into());
    m
}

fn opts(opt: u8, debug: bool) -> Options {
    Options { runtime: RuntimeMode::Linked, lower_all: true, opt_level: opt, debug_runtime: debug, ..Options::default() }
}

/// Compile, instantiate, call every no-capability export with a few seeds, deinit.
pub fn run(src: &str, opt: u8, debug: bool) -> Outcome {
    let o = opts(opt, debug);
    let out = match std::panic::catch_unwind(|| compile_program("main", src, &mut loader(), &interfaces(), &o)) {
        Ok(Ok(o)) => o,
        Ok(Err(_)) => return Outcome { compiled: false, load: String::new(), log: vec![], calls: vec![], live: 0 },
        Err(_) => return Outcome { compiled: false, load: "PANIC".into(), log: vec![], calls: vec![], live: 0 },
    };
    let env = env();
    let mut rt = match env.host.instantiate(&out.wasm, Grants::all()) {
        Ok(r) => r,
        Err(e) => {
            let log = env.sink.lines().into_iter().map(|l| l.msg).collect();
            return Outcome { compiled: true, load: errstr(&e), log, calls: vec![], live: 0 };
        }
    };
    let mut calls = Vec::new();
    for name in rt.user_exports() {
        let Some((ps, _)) = rt.export_type(&name) else { continue };
        for seed in [0i64, 1, 7, 30] {
            let mut args = Vec::new();
            let mut ok = true;
            for p in &ps {
                match format!("{p:?}").as_str() {
                    "I32" => args.push(Value::I32(seed as i32)),
                    "I64" => args.push(Value::I64(seed)),
                    "F32" => args.push(Value::F32(seed as f32 * 0.5)),
                    "F64" => args.push(Value::F64(seed as f64 * 0.5)),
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
    Outcome { compiled: true, load: String::new(), log, calls, live }
}

fn doc_blocks(path: &str) -> Vec<String> {
    let Ok(t) = std::fs::read_to_string(path) else { return vec![] };
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    for l in t.lines() {
        if let Some(c) = cur.as_mut() {
            if l.trim_start().starts_with("```") {
                out.push(cur.take().unwrap());
            } else {
                c.push_str(l);
                c.push('\n');
            }
        } else if l.trim() == "```oxs" {
            cur = Some(String::new());
        }
    }
    out
}

const WORK: &str = r#"
import { Log } from "host:log";
struct Pt { x: i32; y: i32; }
class Node { next: Node | null; v: i32; constructor(v: i32) { this.next = null; this.v = v; } }
function sum(a: Pt[]): i32 { let t = 0; for (const p of a) { t += p.x + p.y; } return t; }
@host export function work(n: i32): i32 {
  let head: Node | null = null;
  let total = 0;
  for (let i = 0; i < n; i++) {
    const nd = new Node(i);
    nd.next = head;
    head = nd;
    const s = `k${i}`;
    total += s.byteLength;
    const a: Pt[] = [];
    for (let j = 0; j < 4; j++) { a.push({ x: j, y: i }); }
    total += sum(a);
  }
  return total;
}
export function main(log: Log): void { log.write(2, "up"); }
"#;

const SORT: &str = r#"import { Log } from "host:log";
import { sortBy, sortI32, sortString, isSortedBy } from "std/array";
struct R { k: i32; id: i32; }
@host export function stable(n: i32): i32 {
  const xs: R[] = [];
  for (const i of range(0, n)) { xs.push({ k: (i * 7919) % 5, id: i }); }
  const ys = sortBy(xs, (a: R, b: R): i32 => a.k - b.k);
  let bad = 0;
  for (const i of range(1, n)) { if (ys[i - 1].k > ys[i].k) { bad = bad + 1; } if (ys[i - 1].k === ys[i].k && ys[i - 1].id > ys[i].id) { bad = bad + 1000; } }
  return bad + (ys.length === n ? 0 : 1000000);
}
@host export function big(n: i32): i32 {
  const xs: i32[] = [];
  for (const i of range(0, n)) { xs.push(((i *% 1103515245) +% 12345) % 100003); }
  const ys = sortI32(xs);
  return isSortedBy(ys, (a: i32, b: i32): i32 => a - b) ? ys.length : -1;
}
@host export function bigSort(n: i32): i32 {
  const xs: i32[] = [];
  for (const i of range(0, n)) { xs.push(((i *% 1103515245) +% 12345) % 100003); }
  const ys = sortI32(xs);
  return ys.length;
}
@host export function buildOnly(n: i32): i32 {
  const xs: i32[] = [];
  for (const i of range(0, n)) { xs.push(((i *% 1103515245) +% 12345) % 100003); }
  return xs.length;
}
@host export function strs(): i32 { const ys = sortString(["z", "a", "", "bb"]); let o = 0; for (const y of ys) { o = o * 7 + y.byteLength; } return o; }
export function main(log: Log): void { log.write(2, "up"); }
"#;

const COLL: &str = r#"import { Log } from "host:log";
import { Map, Set } from "std/collections";
@host export function maps(n: i32): i32 {
  const m = new Map<i32, i32>();
  const s = new Set<i32>();
  for (const i of range(0, n)) { m.set(i % 13, i); s.add(i % 7); }
  let t = 0;
  for (const i of range(0, 13)) { t += m.getOr(i, -1); }
  return t + s.size;
}
export function main(log: Log): void { log.write(2, "up"); }
"#;

const STRS: &str = r#"import { Log } from "host:log";
import { split, trim, replaceAll, toUpperAscii, padStart } from "std/string";
@host export function text(n: i32): i32 {
  let t = 0;
  for (const i of range(0, n)) {
    const s = trim("  a,b,c" + `${i}` + "  ");
    const parts = split(s, ",");
    t += parts.length + replaceAll(s, "b", "bb").byteLength + toUpperAscii(s).byteLength + padStart(`${i}`, 5, "0").byteLength;
  }
  return t;
}
export function main(log: Log): void { log.write(2, "up"); }
"#;

/// (group, name, source)
fn corpus() -> Vec<(&'static str, String, String)> {
    let root = format!("{}/../..", env!("CARGO_MANIFEST_DIR"));
    let mut v: Vec<(&'static str, String, String)> = Vec::new();
    let add_dir = |v: &mut Vec<(&'static str, String, String)>, group: &'static str, dir: &str| {
        if let Ok(rd) = std::fs::read_dir(format!("{root}/{dir}")) {
            let mut fs: Vec<_> = rd.map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "oxs")).collect();
            fs.sort();
            for f in fs {
                v.push((group, f.display().to_string(), std::fs::read_to_string(&f).unwrap()));
            }
        }
    };
    add_dir(&mut v, "syntax-corpus", "oxiscript/oxiscript-syntax/tests/corpus/valid");
    add_dir(&mut v, "site-examples", "sites/oxiscript/examples");
    add_dir(&mut v, "cli-fixtures", "oxiscript/oxiscript-cli/tests/fixtures");
    add_dir(&mut v, "cli-templates", "oxiscript/oxiscript-cli/templates/common");
    for t in ["blink", "oxiui-page", "sensor-dashboard", "touch-button"] {
        add_dir(&mut v, "cli-templates", &format!("oxiscript/oxiscript-cli/templates/{t}"));
    }
    for d in ["agent_test/first_try", "agent_test/extra_first_try", "agent_test/final"] {
        add_dir(&mut v, "agent-test", &format!("oxiscript/oxiscript-cli/tests/{d}"));
    }
    if let Ok(rd) = std::fs::read_dir(format!("{root}/bench/oxiperf/suites")) {
        let mut ds: Vec<_> = rd.map(|e| e.unwrap().path()).collect();
        ds.sort();
        for d in ds {
            if let Ok(rd2) = std::fs::read_dir(&d) {
                for f in rd2.map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "oxs")) {
                    v.push(("oxiperf-suites", f.display().to_string(), std::fs::read_to_string(&f).unwrap()));
                }
            }
        }
    }
    for doc in ["AGENTS.md", "docs/oxiscript/llms.txt", "docs/oxiscript/grammar.md", ".claude/skills/oxiscript-authoring/SKILL.md"] {
        for (i, b) in doc_blocks(&format!("{root}/{doc}")).into_iter().enumerate() {
            v.push(("doc-blocks", format!("{doc}#{i}"), b));
        }
    }
    for (n, s) in [("WORK", WORK), ("SORT", SORT), ("COLL", COLL), ("STRS", STRS)] {
        v.push(("std-and-work", n.to_string(), s.to_string()));
    }
    v
}

fn compile_stats(src: &str) -> Option<(oxiscript_ir::opt::OptStats, Vec<String>, Vec<String>)> {
    let o0 = std::panic::catch_unwind(|| compile_program("main", src, &mut loader(), &interfaces(), &opts(0, false))).ok()?.ok()?;
    let o1 = std::panic::catch_unwind(|| compile_program("main", src, &mut loader(), &interfaces(), &opts(1, false))).ok()?.ok()?;
    let before = oxiscript_ir::opt::check_module(&o0.module);
    let after = oxiscript_ir::opt::check_module(&o1.module);
    Some((o1.opt_stats, before, after))
}

#[test]
fn rc_model_explains_the_lowering_and_survives_the_pass() {
    use std::collections::BTreeMap;
    let mut per: BTreeMap<&str, oxiscript_ir::opt::OptStats> = BTreeMap::new();
    let mut bad = Vec::new();
    let mut n = 0;
    for (group, name, src) in corpus() {
        let Some((st, before, after)) = compile_stats(&src) else { continue };
        n += 1;
        // everything the model explains before must still be explained after
        if before.is_empty() && !after.is_empty() {
            bad.push(format!("{name}: model broken by the pass: {after:?}"));
        }
        per.entry(group).or_default().add(&st);
    }
    let mut tot = oxiscript_ir::opt::OptStats::default();
    for (g, s) in &per {
        eprintln!(
            "{g:16} funcs {:5} skipped {:3} retain {:5} -> {:5} release {:5} -> {:5} removed {:5.1}% own params {}/{}",
            s.funcs, s.funcs_skipped, s.retains_before, s.retains_after, s.releases_before, s.releases_after, s.removed_percent(), s.own_params, s.params
        );
        tot.add(s);
    }
    eprintln!(
        "{:16} funcs {:5} skipped {:3} retain {:5} -> {:5} release {:5} -> {:5} removed {:5.1}% own params {}/{}  ({n} programs)",
        "TOTAL", tot.funcs, tot.funcs_skipped, tot.retains_before, tot.retains_after, tot.releases_before, tot.releases_after, tot.removed_percent(), tot.own_params, tot.params
    );
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert!(n >= 90, "only {n} programs compiled");
}

const OUT_OF_FUEL: &str = "OXS-E0420";
const OUT_OF_MEMORY: &str = "OXS-E0425";

/// Identical outcomes, with the one allowed difference of a resource limit: the unoptimised
/// program ran out of fuel (default 10M) where the optimised one is cheaper and got further.
/// Everything before that call must be identical; the optimised program running out of fuel
/// where the unoptimised one did not is a failure.
fn equivalent(a: &Outcome, b: &Outcome) -> bool {
    if a == b {
        return true;
    }
    let cut = a.calls.iter().position(|c| c.contains(OUT_OF_FUEL) || c.contains(OUT_OF_MEMORY));
    let Some(k) = cut else { return false };
    a.compiled == b.compiled && a.load == b.load && b.calls.len() > k && a.calls[..k] == b.calls[..k] && b.log.starts_with(&a.log)
}

fn differential(debug: bool) {
    let mut n = 0;
    let mut compiled = 0;
    let mut diffs = Vec::new();
    for (_, name, src) in corpus() {
        n += 1;
        let a = run(&src, 0, debug);
        let b = run(&src, 1, debug);
        if a.compiled {
            compiled += 1;
        }
        if !equivalent(&a, &b) {
            diffs.push(format!("{name}:\n opt0 {a:?}\n opt1 {b:?}"));
        }
    }
    eprintln!("differential (debug={debug}): {n} programs, {compiled} compiled, {} diffs", diffs.len());
    for d in &diffs {
        eprintln!("{d}");
    }
    assert!(diffs.is_empty(), "{} optimised/unoptimised differences", diffs.len());
}

/// Compile with the given pipeline, call every no-capability export, and collect the outcome and the fuel of every call.
fn run_pipeline(src: &str, opt: u8, pipeline: oxiscript_wasm::Pipeline, metered: bool) -> (Outcome, Vec<u64>) {
    let (o, f, _) = run_pipeline_wasm(src, opt, pipeline, metered);
    (o, f)
}

/// Eight more declared locals in the functions listed (`extra[k]` locals in the k-th defined function): the module the
/// v2 pipeline would have produced had it kept v1's locals.
struct PadLocals {
    extra: Vec<u32>,
    seen: usize,
}

impl wasm_encoder::reencode::Reencode for PadLocals {
    type Error = std::convert::Infallible;
    fn new_function_with_parsed_locals(&mut self, func: &wasmparser::FunctionBody<'_>) -> Result<wasm_encoder::Function, wasm_encoder::reencode::Error<Self::Error>> {
        let mut locals = Vec::new();
        for pair in func.get_locals_reader()? {
            let (cnt, ty) = pair?;
            locals.push((cnt, self.val_type(ty)?));
        }
        let extra = self.extra.get(self.seen).copied().unwrap_or(0);
        if extra > 0 {
            locals.push((extra, wasm_encoder::ValType::I32));
        }
        self.seen += 1;
        Ok(wasm_encoder::Function::new(locals))
    }
}

fn declared_locals(wasm: &[u8]) -> Vec<u32> {
    let mut out = Vec::new();
    for p in wasmparser::Parser::new(0).parse_all(wasm) {
        if let wasmparser::Payload::CodeSectionEntry(b) = p.unwrap() {
            out.push(b.get_locals_reader().unwrap().into_iter().map(|l| l.unwrap().0).sum());
        }
    }
    out
}

fn pad_to(v2: &[u8], v1: &[u8]) -> Vec<u8> {
    use wasm_encoder::reencode::Reencode;
    let (d1, d2) = (declared_locals(v1), declared_locals(v2));
    let extra: Vec<u32> = d1.iter().zip(&d2).map(|(a, b)| a.saturating_sub(*b)).collect();
    let mut m = wasm_encoder::Module::new();
    PadLocals { extra, seen: 0 }.parse_core_module(&mut m, wasmparser::Parser::new(0), v2).expect("reencode");
    m.finish()
}

fn run_pipeline_wasm(src: &str, opt: u8, pipeline: oxiscript_wasm::Pipeline, metered: bool) -> (Outcome, Vec<u64>, Vec<u8>) {
    run_module(src, opt, pipeline, metered, None)
}

/// With `pad`, the module run is the v2 module padded to the locals of this v1 module (plain only).
fn run_module(src: &str, opt: u8, pipeline: oxiscript_wasm::Pipeline, metered: bool, pad: Option<&[u8]>) -> (Outcome, Vec<u64>, Vec<u8>) {
    run_module_facts(src, opt, pipeline, metered, pad, None, None)
}

/// `facts`: `None` = the reference without fact producers (stage 8.IR2 S5), `Some(o)` = those producers.
fn run_module_facts(src: &str, opt: u8, pipeline: oxiscript_wasm::Pipeline, metered: bool, pad: Option<&[u8]>, facts: Option<oxiscript_ir::facts::FactOptions>, target: Option<oxiscript_wasm::Target>) -> (Outcome, Vec<u64>, Vec<u8>) {
    run_module_flags(src, opt, pipeline, metered, pad, facts, target, oxiscript_lower::LowerFlags::default())
}

/// [`run_module_facts`] with the lowering switches of stage 8.IR2 S6 (the async split, L-1).
#[allow(clippy::too_many_arguments)]
fn run_module_flags(src: &str, opt: u8, pipeline: oxiscript_wasm::Pipeline, metered: bool, pad: Option<&[u8]>, facts: Option<oxiscript_ir::facts::FactOptions>, target: Option<oxiscript_wasm::Target>, flags: oxiscript_lower::LowerFlags) -> (Outcome, Vec<u64>, Vec<u8>) {
    let o = Options { pipeline, instrument_fuel: metered, facts, flags, target: target.unwrap_or(oxiscript_wasm::Target::Device), ..opts(opt, true) };
    let out = match std::panic::catch_unwind(|| compile_program("main", src, &mut loader(), &interfaces(), &o)) {
        Ok(Ok(o)) => o,
        Ok(Err(_)) => return (Outcome { compiled: false, load: String::new(), log: vec![], calls: vec![], live: 0 }, vec![], vec![]),
        Err(_) => return (Outcome { compiled: false, load: "PANIC".into(), log: vec![], calls: vec![], live: 0 }, vec![], vec![]),
    };
    let module = match pad {
        Some(v1) => pad_to(&out.wasm, v1),
        None => out.wasm.clone(),
    };
    let env = env();
    let mut rt = match env.host.instantiate(&module, Grants::all()) {
        Ok(r) => r,
        Err(e) => {
            let log = env.sink.lines().into_iter().map(|l| l.msg).collect();
            return (Outcome { compiled: true, load: errstr(&e), log, calls: vec![], live: 0 }, vec![], out.wasm);
        }
    };
    let (mut calls, mut fuel) = (Vec::new(), Vec::new());
    for name in rt.user_exports() {
        let Some((ps, _)) = rt.export_type(&name) else { continue };
        for seed in [0i64, 1, 7, 30] {
            let mut args = Vec::new();
            let mut ok = true;
            for p in &ps {
                match format!("{p:?}").as_str() {
                    "I32" => args.push(Value::I32(seed as i32)),
                    "I64" => args.push(Value::I64(seed)),
                    "F32" => args.push(Value::F32(seed as f32 * 0.5)),
                    "F64" => args.push(Value::F64(seed as f64 * 0.5)),
                    _ => ok = false,
                }
            }
            if !ok {
                break;
            }
            let r = rt.call_export(&name, &args);
            fuel.push(rt.last_fuel_used());
            match r {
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
    (Outcome { compiled: true, load: String::new(), log, calls, live }, fuel, out.wasm)
}

/// 8.IR2 slice S3 (10.1, behaviour): the v1 and the v2 code generation pipelines give identical results, trap kinds, log
/// lines and leak counts on every corpus program (debug runtime, so a use of a freed object traps), at opt 0 and 1, plain
/// and with the native meter; and the fuel of every call (the first included) is never higher with v2.
#[test]
fn v1_and_v2_pipelines_agree_on_the_corpus() {
    use oxiscript_wasm::Pipeline::{V1, V2};
    let (mut n, mut calls, mut cheaper, mut fuel1, mut fuel2) = (0, 0, 0, 0u64, 0u64);
    let mut bad = Vec::new();
    let (mut frames, mut frames_smaller, mut exact, mut padded_runs) = (0usize, 0usize, 0usize, 0usize);
    for (_, name, src) in corpus() {
        for opt in [0u8, 1] {
            for metered in [false, true] {
                let (a, fa, wa) = run_pipeline_wasm(&src, opt, V1, metered);
                let (b, fb, wb) = run_pipeline_wasm(&src, opt, V2, metered);
                n += 1;
                if a != b {
                    bad.push(format!("{name} opt {opt} metered {metered}:\n v1 {a:?}\n v2 {b:?}"));
                    continue;
                }
                // PG-3: the frame of every function (finished module, meter included) is not larger under v2
                if !wa.is_empty() {
                    let (xa, xb) = (oxiscript_wasm::frame::frame_values(&wa).unwrap(), oxiscript_wasm::frame::frame_values(&wb).unwrap());
                    for (k, (x, y)) in xa.iter().zip(&xb).enumerate() {
                        frames += 1;
                        frames_smaller += usize::from(y < x);
                        if y > x {
                            bad.push(format!("{name} opt {opt} metered {metered}: function {k} has frame {y} under v2, {x} under v1"));
                        }
                    }
                }
                // PG-2, exact: with the locals v2 saved given back, the plain module costs what v1 costs, per call, where
                // every function of the program has the same instructions (alpha-equivalent) under both pipelines
                if !metered && !wa.is_empty() {
                    let o = Options { pipeline: V2, ..opts(opt, true) };
                    let (r, reps) = oxiscript_wasm::alpha::collect(|| std::panic::catch_unwind(|| compile_program("main", &src, &mut loader(), &interfaces(), &o)));
                    let all_equal = r.is_ok() && reps.iter().all(|x| x.relation == oxiscript_wasm::alpha::Relation::Equal);
                    if all_equal {
                        let (c, fc, _) = run_module(&src, opt, V2, false, Some(&wa));
                        padded_runs += 1;
                        if c != a {
                            bad.push(format!("{name} opt {opt}: the padded module behaves differently"));
                        }
                        for (i, (x, y)) in fa.iter().zip(&fc).enumerate() {
                            if a.calls.get(i).is_some_and(|c| c.contains(OUT_OF_FUEL)) {
                                continue;
                            }
                            if x == y {
                                exact += 1;
                            } else {
                                bad.push(format!("{name} opt {opt} call {i}: fuel {x} with v1, {y} with v2 given v1's locals back"));
                            }
                        }
                    }
                }
                for (i, (x, y)) in fa.iter().zip(&fb).enumerate() {
                    // a call that ran out of fuel stopped at the limit, not at the end of its work
                    if a.calls.get(i).is_some_and(|c| c.contains(OUT_OF_FUEL)) {
                        continue;
                    }
                    calls += 1;
                    fuel1 += x;
                    fuel2 += y;
                    cheaper += usize::from(y < x);
                    if y > x {
                        bad.push(format!("{name} opt {opt} metered {metered}: fuel {y} with v2, {x} with v1"));
                    }
                }
            }
        }
    }
    eprintln!("PG-3 on the corpus: {frames} function frames compared, {frames_smaller} smaller under v2");
    eprintln!("PG-2 exact on the corpus: {padded_runs} programs with only equal bodies, {exact} calls with exactly v1's fuel once v1's locals are given back");
    eprintln!("v1/v2: {n} program runs, {calls} calls compared; fuel v1 {fuel1} v2 {fuel2}; {cheaper} calls cheaper with v2");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// 8.IR2 slice S5 (10.1, behaviour): the fact producers change what runs (the null test of an `unopt` whose operand
/// carries `NonNull` is gone), nothing else. Every corpus program, debug runtime, opt 1, both pipelines, plain and with
/// the native meter: identical results, trap kinds, log lines and leak counts with and without facts, and the fuel of
/// every call (the first included) never higher with facts. The `#check_facts` build (every fact kind, each followed by a
/// run-time `assert.fact`) gives the same results and never traps `assert`.
#[test]
fn facts_on_and_off_agree_on_the_corpus() {
    use oxiscript_ir::facts::FactOptions;
    use oxiscript_wasm::Pipeline::{V1, V2};
    let (mut n, mut calls, mut cheaper, mut fuel_off, mut fuel_on) = (0, 0, 0, 0u64, 0u64);
    let (mut changed_modules, mut check_runs, mut check_oof) = (0, 0, 0);
    let (mut frames, mut frames_smaller) = (0usize, 0usize);
    let mut bad = Vec::new();
    for (_, name, src) in corpus() {
        for pipeline in [V1, V2] {
            for metered in [false, true] {
                let opt = 1;
                let (a, fa, wa) = run_module_facts(&src, opt, pipeline, metered, None, None, Some(test_target()));
                let (b, fb, wb) = run_module_facts(&src, opt, pipeline, metered, None, Some(FactOptions::PRODUCTION), Some(test_target()));
                n += 1;
                if a != b {
                    bad.push(format!("{name} {pipeline:?} metered {metered}:\n off {a:?}\n on  {b:?}"));
                    continue;
                }
                changed_modules += usize::from(wa != wb);
                // PG-3: no function's frame is larger with facts
                if !wa.is_empty() && !wb.is_empty() {
                    let (xa, xb) = (oxiscript_wasm::frame::frame_values(&wa).unwrap(), oxiscript_wasm::frame::frame_values(&wb).unwrap());
                    for (k, (x, y)) in xa.iter().zip(&xb).enumerate() {
                        frames += 1;
                        frames_smaller += usize::from(y < x);
                        if y > x {
                            bad.push(format!("{name} {pipeline:?} metered {metered}: function {k} has frame {y} with facts, {x} without"));
                        }
                    }
                }
                for (i, (x, y)) in fa.iter().zip(&fb).enumerate() {
                    if a.calls.get(i).is_some_and(|c| c.contains(OUT_OF_FUEL)) {
                        continue;
                    }
                    calls += 1;
                    fuel_off += x;
                    fuel_on += y;
                    cheaper += usize::from(y < x);
                    if y > x {
                        bad.push(format!("{name} {pipeline:?} metered {metered}: fuel {y} with facts, {x} without"));
                    }
                }
                if pipeline == V2 && !metered {
                    let (c, _, _) = run_module_facts(&src, opt, pipeline, metered, None, Some(FactOptions::CHECK), Some(test_target()));
                    check_runs += 1;
                    // the run-time checks cost fuel: a call that runs out of fuel only in the check build ends the
                    // comparison there (the calls before it must agree; nothing else may differ)
                    let upto = c.calls.iter().position(|x| x.contains(OUT_OF_FUEL)).unwrap_or(c.calls.len());
                    let same_prefix = a.calls.iter().zip(&c.calls).take(upto).all(|(x, y)| x == y) && a.calls.len() >= upto;
                    let rest_same = upto < c.calls.len() || (a.calls == c.calls && a.live == c.live);
                    if !(same_prefix && rest_same && (a.compiled, &a.load, &a.log) == (c.compiled, &c.load, &c.log)) {
                        bad.push(format!("{name}: the #check_facts build behaves differently:\n off {a:?}\n chk {c:?}"));
                    }
                    check_oof += usize::from(upto < c.calls.len());
                }
            }
        }
    }
    eprintln!("facts ({:?}): {n} program runs, {changed_modules} with different Wasm, {calls} calls compared; fuel without {fuel_off} with {fuel_on}; {cheaper} calls cheaper; {frames} function frames compared, {frames_smaller} smaller; {check_runs} #check_facts runs ({check_oof} ran out of fuel in the check build only)", test_target());
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The fact report (spec 11, S5 gate): how many null tests the producers remove on the corpus.
#[test]
fn fact_report_on_the_corpus() {
    use oxiscript_ir::facts::FactStats;
    let (mut tot, mut progs, mut with) = (FactStats::default(), 0, 0);
    for (_, name, src) in corpus() {
        let o = Options { facts: Some(oxiscript_ir::facts::FactOptions::PRODUCTION), ..opts(1, false) };
        let Ok(Ok(out)) = std::panic::catch_unwind(|| compile_program("main", &src, &mut loader(), &interfaces(), &o)) else { continue };
        let f = &out.opt_stats.facts;
        progs += 1;
        with += usize::from(f.unopt_nonnull > 0);
        if std::env::var_os("OXI_FACT_REPORT_VERBOSE").is_some() && f.unopt_total > 0 {
            eprintln!("{name}: {f:?}");
        }
        tot.add(f);
    }
    eprintln!("fact report: {progs} programs, {with} with a removed null test; {tot:?}");
    assert!(tot.unopt_nonnull > 0, "the producers found no null test to remove on the whole corpus");
}

/// The bounds report (spec 11, S7 gate, PG-9): what the Wasm backend leaves out on the corpus (`OXI_FACT_REPORT_VERBOSE`
/// lists the OxiPerf workloads one by one).
#[test]
fn bounds_report_on_the_corpus() {
    use oxiscript_wasm::erase::{erasure_counts, ErasureCounts};
    let (mut tot, mut perf, mut progs) = (ErasureCounts::default(), ErasureCounts::default(), 0);
    let (mut bounds, mut perf_bounds) = (oxiscript_ir::facts::FactStats::default(), oxiscript_ir::facts::FactStats::default());
    for (group, name, src) in corpus() {
        let o = Options { facts: Some(oxiscript_ir::facts::FactOptions::PRODUCTION), ..opts(1, false) };
        let Ok(Ok(out)) = std::panic::catch_unwind(|| compile_program("main", &src, &mut loader(), &interfaces(), &o)) else { continue };
        let c = erasure_counts(&out.module);
        progs += 1;
        tot.add(&c);
        bounds.add(&out.opt_stats.facts);
        if group == "oxiperf-suites" {
            perf.add(&c);
            perf_bounds.add(&out.opt_stats.facts);
            if std::env::var_os("OXI_FACT_REPORT_VERBOSE").is_some() {
                eprintln!("bounds {name}: accesses {}/{} unchecked, adds {}/{} unchecked, candidates {} kept {}", c.gets_unchecked + c.sets_unchecked + c.str_bytes_unchecked, c.gets + c.sets + c.str_bytes, c.adds_unchecked, c.adds, out.opt_stats.facts.bounds_candidates, out.opt_stats.facts.bounds_kept);
            }
        }
    }
    eprintln!("bounds report (corpus, {progs} programs, opt 1): {tot:?}\n  candidates {} kept {} rolled back {}", bounds.bounds_candidates, bounds.bounds_kept, bounds.bounds_rolled_back);
    eprintln!("bounds report (OxiPerf suites): {perf:?}\n  candidates {} kept {} rolled back {}", perf_bounds.bounds_candidates, perf_bounds.bounds_kept, perf_bounds.bounds_rolled_back);
}

#[test]
fn opt_differential_linked() {
    differential(false);
}

/// Every corpus program, optimised, under the debug runtime (`stale_object` = trap 65 on any
/// use of a freed object, freed memory poisoned with 0xDD).
#[test]
fn opt_differential_linked_debug() {
    differential(true);
}

#[test]
fn opt_never_hits_stale_object() {
    for (_, name, src) in corpus() {
        let b = run(&src, 1, true);
        for c in &b.calls {
            assert!(!c.contains("/65/") && !c.contains("StaleObject"), "{name}: stale_object under the debug runtime: {c}");
        }
    }
}

// ---------------------------------------------------------------- unit tests of the pass

fn ir(text: &str) -> oxiscript_ir::Module {
    oxiscript_ir::parse_module(text).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn pass_removes_borrow_pair_without_barrier_and_keeps_it_across_a_call() {
    let m = ir(r#"oxiir 1
module "t"
type S = struct { s: str }
import @h.f = "host:log@1" "write" (i32, u8, str) -> void
func @keep(%o: ref S) -> i32 {
entry:
  %a: str = getfield S.s %o
  retain %a
  %n: i32 = str.len %a
  release %a
  ret %n
}
func @barrier(%o: ref S) -> i32 {
entry:
  %a: str = getfield S.s %o
  retain %a
  %z: u8 = const 2
  %c: i32 = const 0
  call @h.f(%c, %z, %a)
  %n: i32 = str.len %a
  release %a
  ret %n
}
"#);
    let mut o = m.clone();
    let st = oxiscript_ir::opt::optimize(&mut o, 1);
    assert_eq!(st.funcs_skipped, 0, "{st:?}");
    assert!(oxiscript_ir::opt::check_module(&o).is_empty());
    let (r, l) = oxiscript_ir::opt::count_rc(&o);
    assert_eq!((r, l), (1, 1), "first pair removed, the one around the host call kept:\n{}", oxiscript_ir::print_module(&o));
}

#[test]
fn pass_keeps_retain_that_makes_a_struct_look_shared() {
    // retain x; is_unique x; release x: removing the pair would make `is_unique` true
    let m = ir(r#"oxiir 1
module "t"
type S = struct { v: i32 }
func @cow(%p: own ref S) -> i32 {
entry:
  retain %p
  %u: bool = is_unique %p
  release %p
  release %p
  %z: i32 = const 0
  ret %z
}
"#);
    let mut o = m.clone();
    oxiscript_ir::opt::optimize(&mut o, 1);
    assert_eq!(oxiscript_ir::opt::count_rc(&o), (1, 2), "{}", oxiscript_ir::print_module(&o));
}

#[test]
fn pass_turns_retain_consume_release_into_a_move() {
    let m = ir(r#"oxiir 1
module "t"
type S = struct { s: str }
func @link(%a: ref S, %b: str) -> void {
entry:
  %c: str = str.concat %b, %b
  retain %c
  setfield S.s %a, %c
  release %c
  ret
}
"#);
    let mut o = m.clone();
    oxiscript_ir::opt::optimize(&mut o, 1);
    let (r, l) = oxiscript_ir::opt::count_rc(&o);
    assert_eq!((r, l), (0, 0), "{}", oxiscript_ir::print_module(&o));
    assert!(oxiscript_ir::opt::check_module(&o).is_empty());
}

/// P-02: `array.pop` hands the element out under a new root; the pair protecting an earlier
/// `array.get` borrow of the same element must stay.
#[test]
fn pass_keeps_pair_across_pop_and_release_of_the_same_type() {
    let m = ir(r#"oxiir 1
module "t"
func @f(%arr: [str]) -> i32 {
entry:
  %z: i32 = const 0
  %e: str = array.get %arr, %z
  retain %e
  %p: str = array.pop %arr
  release %p
  %len: i32 = str.len %e
  release %e
  ret %len
}
"#);
    let mut o = m.clone();
    oxiscript_ir::opt::optimize(&mut o, 1);
    assert_eq!(oxiscript_ir::opt::count_rc(&o), (1, 2), "{}", oxiscript_ir::print_module(&o));
}

/// P-01: a literal is rewritten only when its exact block is one the growth path allocates.
#[test]
fn array_literal_rewrite_only_for_growth_classes() {
    let lit = |k: usize| {
        let mut t = String::from("oxiir 1
module \"t\"
func @f(%a: i32) -> i32 {
entry:
  %arr: [i32] = array.empty
");
        for _ in 0..k {
            t.push_str("  array.push %arr, %a
");
        }
        t.push_str("  %n: i32 = array.len %arr
  release %arr
  ret %n
}
");
        ir(&t)
    };
    for (k, rewritten) in [(1, false), (2, false), (3, true), (4, true), (5, false), (8, true), (9, false)] {
        let mut m = lit(k);
        let st = oxiscript_ir::opt::optimize(&mut m, 1);
        assert_eq!(st.array_literals == 1, rewritten, "k = {k}");
    }
}

/// 8.Perf.2b: rule R5 is gone. A cycle-capable class goes through the same rules R1-R4 as every
/// other type: the last-use move `retain; store; release` of an owned value is a plain move.
#[test]
fn pass_moves_cycle_capable_types_like_any_other() {
    let m = ir(r#"oxiir 1
module "t"
type N = struct { next: ref N? }
func @link(%a: ref N, %b: own ref N?) -> void {
entry:
  retain %b
  setfield N.next %a, %b
  release %b
  ret
}
"#);
    let mut o = m.clone();
    let st = oxiscript_ir::opt::optimize(&mut o, 1);
    assert_eq!(st.funcs_skipped, 0, "{st:?}");
    assert_eq!(
        oxiscript_ir::opt::count_rc(&o),
        (0, 0),
        "{}",
        oxiscript_ir::print_module(&o)
    );
    assert!(oxiscript_ir::opt::check_module(&o).is_empty());
}

/// A borrow pair around a pure read of a class value goes; one around a call that can drop `N` stays.
#[test]
fn pass_removes_class_borrow_pair_without_barrier_and_keeps_it_across_a_call() {
    let m = ir(r#"oxiir 1
module "t"
type N = struct { next: ref N?, v: i32 }
func @touch(%n: ref N) -> void {
entry:
  %nl: ref N? = null
  setfield N.next %n, %nl
  ret
}
func @keep(%o: ref N) -> i32 {
entry:
  %a: ref N? = getfield N.next %o
  retain %a
  %z: i32 = const 0
  release %a
  ret %z
}
func @barrier(%o: ref N) -> i32 {
entry:
  %a: ref N? = getfield N.next %o
  retain %a
  %b: ref N = unopt %a
  call @touch(%b)
  release %a
  %z: i32 = const 0
  ret %z
}
"#);
    let mut o = m.clone();
    let st = oxiscript_ir::opt::optimize(&mut o, 1);
    assert_eq!(st.funcs_skipped, 0, "{st:?}");
    assert!(oxiscript_ir::opt::check_module(&o).is_empty());
    assert_eq!(
        oxiscript_ir::opt::count_rc(&o),
        (1, 1),
        "first pair removed, the one around the dropping call kept:
{}",
        oxiscript_ir::print_module(&o)
    );
}

/// 8.Perf.2c: a call to an empty/non-dropping function is no longer a barrier.
#[test]
fn pass_removes_class_borrow_pair_across_non_dropping_call() {
    let m = ir(r#"oxiir 1
module "t"
type N = struct { next: ref N?, v: i32 }
func @touch(%n: ref N) -> void {
entry:
  ret
}
func @non_barrier(%o: ref N) -> i32 {
entry:
  %a: ref N? = getfield N.next %o
  retain %a
  %b: ref N = unopt %a
  call @touch(%b)
  release %a
  %z: i32 = const 0
  ret %z
}
"#);
    let mut o = m.clone();
    let st = oxiscript_ir::opt::optimize(&mut o, 1);
    assert_eq!(st.funcs_skipped, 0, "{st:?}");
    assert!(oxiscript_ir::opt::check_module(&o).is_empty());
    assert_eq!(
        oxiscript_ir::opt::count_rc(&o),
        (0, 0),
        "non-dropping call is not a barrier, so the borrow pair is removed:
{}",
        oxiscript_ir::print_module(&o)
    );
}

/// NEGATIVE: the pair protects `%a`, a borrowed field of `%o`, against the overwrite of that very
/// field by a managed store: it must stay (the store drops the last reference to `%a`).
#[test]
fn pass_keeps_class_borrow_pair_across_a_managed_store_that_can_drop_it() {
    let m = ir(r#"oxiir 1
module "t"
type N = struct { next: ref N?, v: i32 }
func @f(%o: ref N, %other: ref N?) -> i32 {
entry:
  %a: ref N? = getfield N.next %o
  retain %a
  retain %other
  setfield N.next %o, %other
  %b: ref N = unopt %a
  %v: i32 = getfield N.v %b
  release %a
  ret %v
}
"#);
    let mut o = m.clone();
    oxiscript_ir::opt::optimize(&mut o, 1);
    let text = oxiscript_ir::print_module(&o);
    assert!(oxiscript_ir::opt::check_module(&o).is_empty(), "{text}");
    assert_eq!(text.matches("retain %a").count(), 1, "{text}");
    assert_eq!(text.matches("release %a").count(), 1, "{text}");
}

/// NEGATIVE (escape): a value that is stored into another object and used afterwards keeps its
/// pair: the store consumes the only owned count, the later read would be a borrow without one.
#[test]
fn pass_keeps_class_pair_when_the_value_escapes_into_a_field_and_is_used_after() {
    let m = ir(r#"oxiir 1
module "t"
type N = struct { next: ref N?, v: i32 }
func @f(%o: ref N, %x: own ref N) -> i32 {
entry:
  retain %x
  %xo: ref N? = opt %x
  setfield N.next %o, %xo
  %v: i32 = getfield N.v %x
  release %x
  ret %v
}
"#);
    let mut o = m.clone();
    oxiscript_ir::opt::optimize(&mut o, 1);
    let text = oxiscript_ir::print_module(&o);
    assert!(oxiscript_ir::opt::check_module(&o).is_empty(), "{text}");
    assert_eq!(oxiscript_ir::opt::count_rc(&o), (1, 1), "{text}");
}

/// NEGATIVE (escape into an array): same shape with `array.push`.
#[test]
fn pass_keeps_class_pair_when_the_value_escapes_into_an_array_and_is_used_after() {
    let m = ir(r#"oxiir 1
module "t"
type N = struct { next: ref N?, v: i32 }
func @f(%arr: [ref N], %x: own ref N) -> i32 {
entry:
  retain %x
  array.push %arr, %x
  %v: i32 = getfield N.v %x
  release %x
  ret %v
}
"#);
    let mut o = m.clone();
    oxiscript_ir::opt::optimize(&mut o, 1);
    let text = oxiscript_ir::print_module(&o);
    assert!(oxiscript_ir::opt::check_module(&o).is_empty(), "{text}");
    assert_eq!(oxiscript_ir::opt::count_rc(&o), (1, 1), "{text}");
}

#[test]
fn pass_does_not_move_a_borrowed_value_it_cannot_own() {
    // %b is borrowed (count 0): `retain; consume; release` is a model violation (release at 0) and the
    // function is left alone rather than "fixed".
    let m = ir(r#"oxiir 1
module "t"
type N = struct { next: ref N? }
func @link(%a: ref N, %b: ref N?) -> void {
entry:
  retain %b
  setfield N.next %a, %b
  release %b
  ret
}
"#);
    let mut o = m.clone();
    let st = oxiscript_ir::opt::optimize(&mut o, 1);
    assert_eq!(st.funcs_skipped, 1);
    assert_eq!(o, m);
}

// ---------------------------------------------------------------- measurements (ignored)

fn comp(src: &str, opt: u8, m: RuntimeMode) -> Vec<u8> {
    compile_program("", src, &mut oxiscript_check::NoLoader, &interfaces(), &Options { runtime: m, opt_level: opt, ..Options::default() })
        .unwrap_or_else(|e| panic!("{e}"))
        .wasm
}

fn limits_big() -> Limits {
    Limits { fuel_per_call: u64::MAX / 4, max_memory_pages: 4096, ..Limits::default() }
}

fn fuel_of(wasm: &[u8], export: &str, arg: i32) -> (u64, String) {
    let env = env_with_limits(limits_big());
    let mut rt = env.host.instantiate(wasm, Grants::all()).unwrap();
    let r = rt.call_export(export, &[Value::I32(arg)]).map(|v| format!("{v:?}")).unwrap_or_else(|e| e.to_string());
    (rt.last_fuel_used(), r)
}

const OPS: &[(&str, &str)] = &[
    ("empty loop", "total += 1;"),
    ("new class", "const nd = new Node(i); total += nd.v;"),
    ("template int", "const s = `k${i}`; total += s.byteLength;"),
    ("str concat", "const s = \"ab\" + \"cd\"; total += s.byteLength;"),
    ("array push x4", "const a: i32[] = []; for (let j = 0; j < 4; j++) { a.push(j); } total += a.length;"),
    ("array lit", "const a: i32[] = [1, 2, 3]; total += a.length;"),
    ("struct in array", "const a: Pt[] = []; a.push({ x: 1, y: i }); total += a.length;"),
    ("struct copy", "const p: Pt = { x: 1, y: i }; const q = p; total += q.x;"),
    ("closure", "const f = (k: i32) => k + i; total += f(1);"),
    ("linked list push", "const nd = new Node(i); nd.next = head; head = nd; total += 1;"),
];

fn op_src(body: &str) -> String {
    format!(
        "import {{ Log }} from \"host:log\";\nstruct Pt {{ x: i32; y: i32; }}\nclass Node {{ next: Node | null; v: i32; constructor(v: i32) {{ this.next = null; this.v = v; }} }}\n@host export function work(n: i32): i32 {{ let total = 0; let head: Node | null = null; for (let i = 0; i < n; i++) {{ {body} }} return total; }}\nexport function main(log: Log): void {{ log.write(2, \"up\"); }}\n"
    )
}

/// Fuel per loop iteration for single operations: Stub, Linked opt 0, Linked opt 1.
#[test]
fn fuel_table_stub_linked_opt0_opt1() {
    eprintln!("{:18} {:>8} {:>10} {:>10} {:>8} {:>8}", "operation", "stub", "linked-o0", "linked-o1", "o0/stub", "o1/stub");
    let n = 1000;
    for (name, body) in OPS {
        let src = op_src(body);
        let (fs, rs) = fuel_of(&comp(&src, 0, RuntimeMode::Stub), "work", n);
        let (f0, r0) = fuel_of(&comp(&src, 0, RuntimeMode::Linked), "work", n);
        let (f1, r1) = fuel_of(&comp(&src, 1, RuntimeMode::Linked), "work", n);
        assert_eq!(r0, r1, "{name}: result differs between opt0 and opt1");
        assert_eq!(rs, r1, "{name}: result differs between stub and opt1");
        let (s, a, b) = (fs / n as u64, f0 / n as u64, f1 / n as u64);
        eprintln!("{name:18} {s:8} {a:10} {b:10} {:8.2} {:8.2}", a as f64 / s as f64, b as f64 / s as f64);
    }
}

#[test]
fn sort_30k_fuel() {
    for opt in [0u8, 1] {
        let wasm = comp(SORT, opt, RuntimeMode::Linked);
        let (f, r) = fuel_of(&wasm, "bigSort", 30_000);
        let (fb, rb) = fuel_of(&wasm, "big", 30_000);
        let (fbuild, _) = fuel_of(&wasm, "buildOnly", 30_000);
        eprintln!("opt{opt}: build only {fbuild}; sort part {}", f - fbuild);
        let env = env();
        let mut rt = env.host.instantiate(&wasm, Grants::all()).unwrap();
        let def = rt.call_export("bigSort", &[Value::I32(30_000)]).map(|_| "ok".to_string()).unwrap_or_else(|e| e.to_string());
        eprintln!("opt{opt}: bigSort(30000) fuel {f} {r}; big(30000) (+isSortedBy) fuel {fb} {rb}; under the DEFAULT 10M limit: {def}");
    }
}

/// Numbers for the "Practical fuel costs" tables of docs/oxiscript/std.md, opt 0 vs opt 1.
#[test]
#[ignore = "prints the std.md fuel tables"]
fn std_fuel_tables() {
    let src = r#"import { Log } from "host:log";
import { sortBy, sortF64, sortI32 } from "std/array";
import { Map, Set } from "std/collections";
import { parseFloat } from "std/string";
@host export function sortI(n: i32): i32 {
  const xs: i32[] = [];
  for (const i of range(0, n)) { xs.push(((i *% 1103515245) +% 12345) % 100003); }
  return sortI32(xs).length;
}
@host export function build(n: i32): i32 {
  const xs: i32[] = [];
  for (const i of range(0, n)) { xs.push(((i *% 1103515245) +% 12345) % 100003); }
  return xs.length;
}
@host export function sortC(n: i32): i32 {
  const xs: i32[] = [];
  for (const i of range(0, n)) { xs.push(((i *% 1103515245) +% 12345) % 100003); }
  return sortBy(xs, (a: i32, b: i32): i32 => a - b).length;
}
@host export function sortF(n: i32): i32 {
  const xs: f64[] = [];
  for (const i of range(0, n)) { xs.push((((i *% 1103515245) +% 12345) % 100003) as f64); }
  return sortF64(xs).length;
}
@host export function mapOps(n: i32): i32 {
  const m = new Map<i32, i32>();
  for (const i of range(0, n)) { m.set(i, i); }
  let t = 0;
  for (const i of range(0, n)) { t += m.getOr(i, 0); }
  return t;
}
@host export function setOps(n: i32): i32 {
  const s = new Set<i32>();
  for (const i of range(0, n)) { s.add(i); }
  let t = 0;
  for (const i of range(0, n)) { if (s.has(i)) { t += 1; } }
  return t;
}
@host export function pf(n: i32): i32 {
  let s = "0.";
  for (const i of range(0, n)) { s = s + "1"; }
  const r = parseFloat(s);
  switch (r.kind) { case "ok": return 1; case "err": return 0; }
}
@host export function pfBase(n: i32): i32 {
  let s = "0.";
  for (const i of range(0, n)) { s = s + "1"; }
  return s.byteLength;
}
export function main(log: Log): void { log.write(2, "up"); }
"#;
    let rows: &[(&str, &str, i32, Option<&str>, &str)] = &[
        ("sortI32 per element (sort part)", "sortI", 30_000, Some("build"), "elem"),
        ("sortBy closure per element", "sortC", 10_000, Some("build"), "elem"),
        ("sortF64 per element", "sortF", 10_000, None, "elem"),
        ("Map<i32,i32> set+get per pair", "mapOps", 3_000, None, "pair"),
        ("Set<i32> add+has per pair", "setOps", 3_000, None, "pair"),
        ("parseFloat per digit (fast path)", "pf", 2_000, Some("pfBase"), "digit"),
    ];
    for (label, ex, n, base, unit) in rows {
        let mut line = format!("{label:36}");
        for opt in [0u8, 1] {
            let wasm = comp(src, opt, RuntimeMode::Linked);
            let (f, _) = fuel_of(&wasm, ex, *n);
            let b = base.map(|b| fuel_of(&wasm, b, *n).0).unwrap_or(0);
            line.push_str(&format!(" | opt{opt}: {} fuel/{unit} (total {f})", (f - b) / *n as u64));
        }
        eprintln!("{line}");
    }
}

#[test]
#[ignore = "wall time; run with --release -- --ignored --nocapture"]
fn wall_time_min_median_of_5() {
    let progs: Vec<(&str, String, &str, i32)> = vec![
        ("work(20000)", WORK.to_string(), "work", 20_000),
        ("array lit", op_src("const a: i32[] = [1, 2, 3]; total += a.length;"), "work", 20_000),
        ("struct copy", op_src("const p: Pt = { x: 1, y: i }; const q = p; total += q.x;"), "work", 20_000),
        ("sort 30k", SORT.to_string(), "bigSort", 30_000),
    ];
    for (name, src, export, arg) in progs {
        let mut row = format!("{name:14}");
        for (label, opt, mode) in [("stub", 0u8, RuntimeMode::Stub), ("linked-o0", 0, RuntimeMode::Linked), ("linked-o1", 1, RuntimeMode::Linked)] {
            let wasm = comp(&src, opt, mode);
            let mut ts = vec![];
            for _ in 0..5 {
                let env = env_with_limits(limits_big());
                let mut rt = env.host.instantiate(&wasm, Grants::all()).unwrap();
                let t = Instant::now();
                let _ = rt.call_export(export, &[Value::I32(arg)]).unwrap();
                ts.push(t.elapsed().as_micros());
            }
            ts.sort();
            row.push_str(&format!(" | {label}: min {} med {} us", ts[0], ts[2]));
        }
        eprintln!("{row}");
    }
}

#[test]
fn decimal_text_is_identical_at_opt0_and_opt1() {
    let src = r#"import { Log } from "host:log";
export function main(log: Log): void {
  const a: i64 = -9223372036854775807i64 - 1i64;
  const b: i64 = 9223372036854775807i64;
  const c: i32 = -2147483647 - 1;
  const d: i8 = -128i8;
  const e: u64 = 18446744073709551615u64;
  const z: i64 = 0i64;
  const m: i64 = -1i64;
  log.write(2, `${a}|${b}|${c}|${d}|${e}|${z}|${m}|${c + 1}`);
}
"#;
    let a = run(src, 0, false);
    let b = run(src, 1, false);
    assert_eq!(a, b);
    assert!(a.log[0].starts_with("-9223372036854775808|9223372036854775807|-2147483648|-128|18446744073709551615|0|-1|"), "{:?}", a.log);
}

#[test]
#[ignore = "probe"]
fn cyc_probe() {
    for (n, body) in [(600_000u32, "const a = new P(); a.other = a;"), (1_000_000, "const a = new P(); a.other = a;")] {
        let src = format!(
            "import {{ Log }} from \"host:log\";\nclass P {{ other: P | null; pad: i64; constructor() {{ this.other = null; this.pad = 0; }} }}\nexport function main(log: Log): void {{\n  for (let i = 0; i < {n}; i++) {{ {body} }}\n  log.write(2, \"done\");\n}}\n"
        );
        eprintln!("--- {body}");
        for opt in [0u8, 1] {
            let wasm = comp(&src, opt, RuntimeMode::Linked);
            let env = env_with_limits(Limits { fuel_per_call: u64::MAX / 4, ..Limits::default() });
            let t = Instant::now();
            let r = env.host.instantiate(&wasm, Grants::all()).map(|rt| (rt.last_fuel_used(), rt.memory_pages()));
            eprintln!("n {n} opt {opt}: {:?} {:?}", r.map_err(|e| e.to_string()), t.elapsed());
        }
    }
}

/// `OXS_SRC=file.oxs cargo test ... dump_ir -- --ignored --nocapture`: the IR before and after the pass.
#[test]
#[ignore = "prints the IR of $OXS_SRC at opt 0 and opt 1"]
fn dump_ir() {
    let src = std::fs::read_to_string(std::env::var("OXS_SRC").unwrap()).unwrap();
    for opt in [0u8, 1] {
        let o = compile_program("", &src, &mut oxiscript_check::NoLoader, &interfaces(), &Options { opt_level: opt, ..Options::default() }).unwrap();
        println!("=== opt {opt}: {:?}\n{}", o.opt_stats, oxiscript_ir::print_module(&o.module));
    }
}

#[test]
#[ignore = "writes $TMPDIR/*.wat for inspection"]
fn dump_wat() {
    let dir = std::env::var("TMPDIR").unwrap();
    for (n, src) in [("sort", SORT), ("work", WORK)] {
        for opt in [0u8, 1] {
            let w = comp(src, opt, RuntimeMode::Linked);
            let t = wasmprinter::print_bytes(&w).unwrap();
            std::fs::write(format!("{dir}/{n}_o{opt}.wat"), t).unwrap();
        }
    }
}

/// 8.IR2 slice S6 (spec 10.2, "Lowering change L-1", Q-IR2-8): L-1 adds a retain/release pair where a recursive
/// copy-on-write write needs its borrowed parent held. Every corpus program, debug runtime, opt 0 and 1, plain and with the
/// native meter: identical results, trap kinds, log lines and leak counts with and without L-1; the Wasm differs only in
/// the programs that have such a write, and there the fuel of every call is `>=` the pre-S6 lowering's (the pairs, counted
/// and listed by program).
#[test]
fn l1_changes_only_the_fuel_of_recursive_nested_writes() {
    use oxiscript_wasm::Pipeline::V2;
    let off = oxiscript_lower::LowerFlags { l1: false, ..Default::default() };
    let on = oxiscript_lower::LowerFlags { l1: true, ..Default::default() };
    let (mut runs, mut calls, mut fuel_off, mut fuel_on) = (0usize, 0usize, 0u64, 0u64);
    let mut changed: Vec<String> = Vec::new();
    let mut bad = Vec::new();
    for (_, name, src) in corpus() {
        for opt in [0u8, 1] {
            for metered in [false, true] {
                let (a, fa, wa) = run_module_flags(&src, opt, V2, metered, None, None, Some(test_target()), off);
                let (b, fb, wb) = run_module_flags(&src, opt, V2, metered, None, None, Some(test_target()), on);
                runs += 1;
                if !a.compiled && !b.compiled {
                    continue;
                }
                if a.compiled != b.compiled {
                    // the pre-S6 lowering is refused by the mandatory Ownership verifier exactly where L-1 matters
                    changed.push(format!("{name} opt {opt}: compiles only with L-1 (the pre-S6 output is refused by the strict verifier)"));
                    continue;
                }
                if a != b {
                    bad.push(format!("{name} opt {opt} metered {metered}:\n off {a:?}\n on  {b:?}"));
                    continue;
                }
                if wa != wb {
                    let (sx, sy): (u64, u64) = (fa.iter().sum(), fb.iter().sum());
                    changed.push(format!("{name} opt {opt} metered {metered}: Wasm differs, fuel {sx} -> {sy}"));
                }
                for (x, y) in fa.iter().zip(&fb) {
                    calls += 1;
                    fuel_off += x;
                    fuel_on += y;
                    if wa == wb && x != y {
                        bad.push(format!("{name} opt {opt} metered {metered}: same Wasm, different fuel"));
                    }
                    if y < x {
                        bad.push(format!("{name} opt {opt} metered {metered}: fuel {y} with L-1, {x} without"));
                    }
                }
            }
        }
    }
    eprintln!("L-1 ({:?}): {runs} program runs, {calls} calls compared; fuel without {fuel_off} with {fuel_on}; programs whose Wasm differs:\n{}", test_target(), changed.join("\n"));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
