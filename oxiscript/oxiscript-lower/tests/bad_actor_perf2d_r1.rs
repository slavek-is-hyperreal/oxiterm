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
