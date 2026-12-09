#![allow(clippy::all, clippy::pedantic, clippy::nursery, dead_code)]
//! BAD ACTOR 8.Perf.2d: cursors / borrowed block parameters.
//!
//! Covers:
//! * AWFY measurement target: `awfy_list::isShorterThan` has 0 `retain` and 0 `release`
//!   instructions at `opt 1`, and `awfy_havlak::BBDict.at` loses its loop RC; `awfy_towers`
//!   remains verified and consistent.
//! * Positive and negative OxiScript cursor programs (lists, binary trees, cyclic rings,
//!   nested loops, `break`/`continue`/early return, `struct` COW, escapes, mutations,
//!   dropping calls) under `opt 0` vs `opt 1` in both `Linked` and `LinkedDebug`.
//! * Peak memory / live-bytes check (cursors must not extend object lifetimes).
//! * Seeded random generator of programs with loops over recursive structures.

mod common;
use common::*;
use oxiscript_check::MapLoader;
use oxiscript_ir::{opt, verify_ok, Op};
use oxiscript_lower::{compile_program, compile_source_output, Options};
use oxiscript_runtime::{Error, Grants, Limits, Value};
use oxiscript_wasm::RuntimeMode;
use std::path::PathBuf;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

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

fn run_obs(src: &str, opt_level: u8, debug: bool, args: &[(&str, i32)]) -> (Obs, u64, u32) {
    let out = compile_program(
        "main",
        src,
        &mut MapLoader::default(),
        &interfaces(),
        &opts(opt_level, debug),
    )
    .unwrap_or_else(|e| panic!("compile opt{opt_level}: {e}\n{src}"));
    assert_eq!(verify_ok(&out.module), Ok(()), "verify opt{opt_level}");
    assert_eq!(
        opt::check_module(&out.module),
        Vec::<String>::new(),
        "check_module opt{opt_level}"
    );
    let env = env_with_limits(Limits {
        fuel_per_call: u64::MAX / 4,
        max_memory_pages: 4096,
        max_module_bytes: 16 << 20,
        ..Limits::default()
    });
    let mut rt = match env.host.instantiate(&out.wasm, Grants::all()) {
        Ok(r) => r,
        Err(e) => {
            return (
                Obs {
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
    let mut fuel = 0u64;
    for &(name, a) in args {
        match rt.call_export(name, &[Value::I32(a)]) {
            Ok(v) => {
                fuel += rt.last_fuel_used();
                calls.push(format!("{name}({a})={v:?}"));
            }
            Err(e) => {
                calls.push(format!("{name}({a})->{:?}", errstr(&e)));
                break;
            }
        }
    }
    if rt.is_poisoned() {
        return (
            Obs {
                load: String::new(),
                calls,
                live_collected: -1,
                live: -1,
            },
            fuel,
            0,
        );
    }
    let pages = rt.memory_pages();
    let _ = rt.collect_cycles();
    let live_collected = rt.live_objects().unwrap_or(-2);
    let live = rt.deinit().unwrap_or(-2);
    (
        Obs {
            load: String::new(),
            calls,
            live_collected,
            live,
        },
        fuel,
        pages as u32,
    )
}

fn func_rc(m: &oxiscript_ir::Module, needle: &str) -> (usize, usize, usize) {
    let f = m
        .funcs
        .iter()
        .find(|f| f.name.contains(needle))
        .unwrap_or_else(|| {
            let names: Vec<_> = m.funcs.iter().map(|f| f.name.as_str()).collect();
            panic!("function matching `{needle}` not found in {names:?}")
        });
    let mut ret = 0;
    let mut rel = 0;
    let mut bor = 0;
    for b in &f.blocks {
        bor += b.borrowed.iter().filter(|&&x| x).count();
        for inst in &b.insts {
            match inst.op {
                Op::Retain { .. } => ret += 1,
                Op::Release { .. } => rel += 1,
                _ => {}
            }
        }
    }
    (ret, rel, bor)
}

const H: &str =
    "import { Log } from \"host:log\";\nexport function main(log: Log): void { log.write(2, \"up\"); }\n";

#[test]
fn probe_p2d_awfy_list_is_shorter_than_has_zero_rc_and_havlak_towers_checked() {
    let list_src =
        std::fs::read_to_string(repo().join("bench/oxiperf/suites/awfy_list/main.oxs")).unwrap();
    let list_out = compile_source_output(
        &list_src,
        &[],
        &Options {
            opt_level: 1,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(list_out.opt_stats.funcs_skipped, 0);
    assert_eq!(opt::check_module(&list_out.module), Vec::<String>::new());
    let (ret, rel, bor) = func_rc(&list_out.module, "isShorterThan");
    assert_eq!(
        (ret, rel),
        (0, 0),
        "awfy_list::isShorterThan must have 0 retain/release at opt 1, got ({ret}, {rel})"
    );
    assert!(
        bor >= 4,
        "expected borrowed block parameters in isShorterThan, got {bor}"
    );

    // Havlak: BBDict.at must have 0 retain/release in its bucket chain walk,
    // while BBDict.atPut (which mutates DictEntry.next) stays conservative.
    let havlak_src =
        std::fs::read_to_string(repo().join("bench/oxiperf/suites/awfy_havlak/main.oxs")).unwrap();
    let havlak_out = compile_source_output(
        &havlak_src,
        &[],
        &Options {
            opt_level: 1,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(havlak_out.opt_stats.funcs_skipped, 0);
    assert_eq!(opt::check_module(&havlak_out.module), Vec::<String>::new());
    let (h_ret, h_rel, h_bor) = func_rc(&havlak_out.module, "BBDict_at.");
    assert_eq!(
        (h_ret, h_rel),
        (0, 0),
        "awfy_havlak::BBDict.at must have 0 retain/release at opt 1, got ({h_ret}, {h_rel})"
    );
    assert!(h_bor >= 2, "expected borrowed block params in BBDict.at");
    let (hp_ret, hp_rel, hp_bor) = func_rc(&havlak_out.module, "BBDict_atPut.");
    assert!(
        hp_ret > 0 && hp_rel > 0 && hp_bor == 0,
        "BBDict.atPut mutates DictEntry.next and must not borrow, got ({hp_ret}, {hp_rel}, {hp_bor})"
    );

    // Towers: has no pointer-walking loops, verify it stays clean and passes opt 1.
    let towers_src =
        std::fs::read_to_string(repo().join("bench/oxiperf/suites/awfy_towers/main.oxs")).unwrap();
    let towers_out = compile_source_output(
        &towers_src,
        &[],
        &Options {
            opt_level: 1,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(towers_out.opt_stats.funcs_skipped, 0);
    assert_eq!(opt::check_module(&towers_out.module), Vec::<String>::new());
}

#[test]
fn probe_p2d_lists_trees_cycles_and_negatives_differential_linked_and_debug() {
    let src = format!(
        r#"{H}
class Node {{
  v: i32;
  next: Node | null;
  constructor(v: i32, next: Node | null) {{ this.v = v; this.next = next; }}
}}
class Tree {{
  v: i32;
  left: Tree | null;
  right: Tree | null;
  constructor(v: i32, l: Tree | null, r: Tree | null) {{ this.v = v; this.left = l; this.right = r; }}
}}
class Box {{
  n: Node | null = null;
  cb: (() => i32) | null = null;
}}
struct Counter {{
  x: i32;
  y: i32;
}}
struct MutNode {{
  v: i32;
  next: MutNode | null;
}}

let gNode: Node | null = null;

function makeList(n: i32): Node | null {{
  let head: Node | null = null;
  for (let i = 0; i < n; i++) {{
    head = new Node(i + 1, head);
  }}
  return head;
}}

function makeTree(depth: i32, seed: i32): Tree | null {{
  if (depth <= 0) {{ return null; }}
  return new Tree(seed, makeTree(depth - 1, seed * 2 + 1), makeTree(depth - 1, seed * 2 + 2));
}}

function makeRing(n: i32): Node | null {{
  if (n <= 0) {{ return null; }}
  const first = new Node(1, null);
  let tail = first;
  for (let i = 1; i < n; i++) {{
    const nx = new Node(i + 1, null);
    tail.next = nx;
    tail = nx;
  }}
  tail.next = first;
  return first;
}}

// Positive 1: pure list walk (borrowed params, early return, continue, break)
function walkList(head: Node | null, stopAt: i32): i32 {{
  let cur = head;
  let sum = 0;
  while (cur !== null) {{
    if (cur.v === stopAt) {{ break; }}
    if (cur.v % 2 === 0) {{
      cur = cur.next;
      continue;
    }}
    sum += cur.v;
    cur = cur.next;
  }}
  return sum;
}}

// Positive 2: binary tree walk (if/else choosing left vs right)
function walkTree(root: Tree | null, mask: i32): i32 {{
  let cur = root;
  let acc = 0;
  let bit = mask;
  while (cur !== null) {{
    acc += cur.v;
    if ((bit & 1) === 0) {{
      cur = cur.left;
    }} else {{
      cur = cur.right;
    }}
    bit = bit >> 1;
  }}
  return acc;
}}

// Positive 3: walk a cyclic ring for k steps without mutation
function walkRing(start: Node | null, steps: i32): i32 {{
  let cur = start;
  let sum = 0;
  for (let i = 0; i < steps; i++) {{
    if (cur === null) {{ break; }}
    sum += cur.v;
    cur = cur.next;
  }}
  return sum;
}}

// Positive 4: walk with a disjoint struct COW update in the loop
function walkWithDisjointStruct(head: Node | null): i32 {{
  let c: Counter = {{ x: 0, y: 1 }};
  let cur = head;
  while (cur !== null) {{
    c.x += cur.v;
    cur = cur.next;
  }}
  return c.x + c.y;
}}

// Negative 1: mutating the walked list inside the loop
function walkAndMutate(head: Node | null): i32 {{
  let cur = head;
  let sum = 0;
  while (cur !== null) {{
    sum += cur.v;
    const nx = cur.next;
    if (nx !== null && nx.v % 3 === 0) {{
      cur.next = nx.next;
    }}
    cur = cur.next;
  }}
  return sum;
}}

// Negative 2: calling a dropper inside the loop
function dropBox(b: Box): void {{
  b.n = null;
}}
function walkWithDroppingCall(head: Node | null, b: Box): i32 {{
  let cur = head;
  let sum = 0;
  while (cur !== null) {{
    dropBox(b);
    sum += cur.v;
    cur = cur.next;
  }}
  return sum;
}}

// Negative 3: escaping cursor into array, field, global, closure, and return
function walkAndEscape(head: Node | null, arr: Node[], b: Box): Node | null {{
  let cur = head;
  while (cur !== null) {{
    arr.push(cur);
    b.n = cur;
    gNode = cur;
    const cap = cur;
    b.cb = (): i32 => cap.v;
    if (cur.v === 2) {{
      return cur;
    }}
    cur = cur.next;
  }}
  return null;
}}

// Negative 4: owned list consumed step-by-step without outer owner
function walkOwnedNoOuter(n: i32): i32 {{
  let cur = makeList(n);
  let sum = 0;
  while (cur !== null) {{
    sum += cur.v;
    cur = cur.next;
  }}
  return sum;
}}

// Negative 5: COW struct of the SAME type mutated inside loop (is_unique!)
function walkStructCow(n: MutNode): i32 {{
  let cur: MutNode | null = n;
  let prev = n;
  let sum = 0;
  while (cur !== null) {{
    sum += cur.v;
    prev.v += 1;
    cur = cur.next;
  }}
  return sum + prev.v;
}}

@host export function f(n: i32): i32 {{
  const list = makeList(n);
  const tree = makeTree(4, 1);
  const ring = makeRing(n > 0 ? n : 1);
  const b = new Box();
  b.n = makeList(3);
  const arr: Node[] = [];
  const mn: MutNode = {{ v: 10, next: {{ v: 20, next: null }} }};

  let acc = 0;
  acc += walkList(list, 3);
  acc += walkTree(tree, n);
  acc += walkRing(ring, n * 3 + 2);
  acc += walkWithDisjointStruct(list);
  acc += walkWithDroppingCall(list, b);
  const esc = walkAndEscape(list, arr, b);
  if (esc !== null) {{ acc += esc.v; }}
  const fnRef = b.cb;
  if (fnRef !== null) {{ acc += fnRef(); }}
  acc += walkAndMutate(list);
  acc += walkOwnedNoOuter(n);
  acc += walkStructCow(mn);

  // Break ring and globals so everything is reclaimed cleanly
  if (ring !== null) {{ ring.next = null; }}
  gNode = null;
  b.n = null;
  b.cb = null;
  return acc;
}}
"#
    );

    // Confirm positive functions actually got cursors and negative ones stayed owned!
    let out1 = compile_source_output(&src, &interfaces(), &opts(1, false)).unwrap();
    let (r_wl, l_wl, b_wl) = func_rc(&out1.module, "walkList");
    assert_eq!((r_wl, l_wl), (0, 0), "walkList should have 0 RC ops");
    assert!(b_wl > 0, "walkList should have borrowed block params");

    let (r_wt, l_wt, b_wt) = func_rc(&out1.module, "walkTree");
    assert_eq!((r_wt, l_wt), (0, 0), "walkTree should have 0 RC ops");
    assert!(b_wt > 0, "walkTree should have borrowed block params");

    let (r_wr, l_wr, b_wr) = func_rc(&out1.module, "walkRing");
    assert_eq!((r_wr, l_wr), (0, 0), "walkRing should have 0 RC ops");
    assert!(b_wr > 0, "walkRing should have borrowed block params");

    for neg in [
        "walkAndMutate",
        "walkWithDroppingCall",
        "walkAndEscape",
        "walkOwnedNoOuter",
        "walkStructCow",
    ] {
        let (_, _, b_neg) = func_rc(&out1.module, neg);
        assert_eq!(b_neg, 0, "{neg} must NOT infer borrowed block params");
    }

    for debug in [false, true] {
        let (o0, f0, p0) = run_obs(&src, 0, debug, &[("f", 0), ("f", 1), ("f", 9)]);
        let (o1, f1, p1) = run_obs(&src, 1, debug, &[("f", 0), ("f", 1), ("f", 9)]);
        assert!(!format!("{o1:?}").contains("Stale"), "debug={debug}: {o1:?}");
        assert_eq!(o0, o1, "debug={debug}");
        assert_eq!((o1.live_collected, o1.live), (0, 0), "debug={debug}");
        assert!(f1 <= f0, "debug={debug}: opt1 fuel {f1} > opt0 fuel {f0}");
        assert!(
            p1 <= p0,
            "debug={debug}: opt1 peak pages {p1} > opt0 pages {p0}"
        );
    }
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

const FUZZ_DECL: &str = r#"
class Node {
  v: i32;
  next: Node | null;
  alt: Node | null;
  arr: Node[];
  cb: (() => i32) | null;
  constructor(v: i32) {
    this.v = v;
    this.next = null;
    this.alt = null;
    this.arr = [];
    this.cb = null;
  }
}
class Tag {
  k: i32;
  constructor(k: i32) { this.k = k; }
}
let gCur: Node | null = null;
function touchTag(t: Tag): i32 {
  const x = new Tag(t.k + 1);
  return x.k;
}
function dropNodeField(n: Node): i32 {
  const old = n.alt;
  n.alt = null;
  return old !== null ? old.v : 0;
}
"#;

fn gen_cursor_prog(seed: u64) -> String {
    let mut r = Lcg(seed * 7919 + 101);
    let mut funcs = String::new();
    let n_helpers = 1 + r.below(3) as usize;
    for hi in 0..n_helpers {
        let mut body = String::new();
        let n_stmts = 1 + r.below(5) as usize;
        let has_mut = r.below(4) == 0;
        let has_drop_call = r.below(5) == 0;
        let has_escape = r.below(4) == 0;
        let use_alt = r.below(2) == 0;

        body.push_str("  let cur = head;\n");
        body.push_str("  let acc = 0;\n");
        body.push_str("  let step = 0;\n");
        body.push_str("  while (cur !== null && step < limit) {\n");
        body.push_str("    step += 1;\n");
        body.push_str("    acc = acc +% cur.v;\n");
        for k in 0..n_stmts {
            match r.below(8) {
                0 => body.push_str("    acc = acc +% touchTag(tag);\n"),
                1 => body.push_str("    if (cur.v % 5 === 0) { break; }\n"),
                2 => body.push_str("    if (cur.v % 4 === 0) { cur = cur.next; continue; }\n"),
                3 if has_mut => {
                    body.push_str(&format!(
                        "    const a3_{k} = cur.alt;\n    if (a3_{k} !== null) {{ cur.alt = a3_{k}.next; }}\n"
                    ));
                }
                4 if has_drop_call => {
                    body.push_str("    acc = acc +% dropNodeField(cur);\n");
                }
                5 if has_escape => {
                    body.push_str(&format!(
                        "    if (step === 1) {{ arr.push(cur); gCur = cur; const k{k} = cur; aux.cb = (): i32 => k{k}.v; }}\n"
                    ));
                }
                6 if has_escape => {
                    body.push_str("    if (cur.v === 3) { return cur.v +% acc; }\n");
                }
                _ => {
                    if use_alt {
                        body.push_str(&format!(
                            "    const a_{k} = cur.alt;\n    if (a_{k} !== null) {{ acc = acc +% a_{k}.v; }}\n"
                        ));
                    } else {
                        body.push_str(&format!(
                            "    const nx_{k} = cur.next;\n    if (nx_{k} !== null) {{ acc = acc +% nx_{k}.v; }}\n"
                        ));
                    }
                }
            }
        }
        if r.below(3) == 0 {
            body.push_str("    cur = (step % 2 === 0) ? cur.next : cur.alt;\n");
        } else {
            body.push_str("    cur = cur.next;\n");
        }
        body.push_str("  }\n");
        if r.below(4) == 0 {
            body.push_str("  if (cur !== null) { acc = acc +% cur.v; }\n");
        }
        body.push_str("  return acc;\n");

        funcs.push_str(&format!(
            "function walk{hi}(head: Node | null, aux: Node, tag: Tag, arr: Node[], limit: i32): i32 {{\n{body}}}\n"
        ));
    }

    let mut calls = String::new();
    for hi in 0..n_helpers {
        calls.push_str(&format!(
            "  total = total +% walk{hi}(nodes[0], aux, tag, bag, n + 4);\n"
        ));
    }
    format!(
        r#"{H}{FUZZ_DECL}
{funcs}
@host export function f(n: i32): i32 {{
  const count = n > 0 ? n : 1;
  const nodes: Node[] = [];
  for (let i = 0; i < count; i++) {{
    nodes.push(new Node(i + 1));
  }}
  for (let i = 0; i < count; i++) {{
    if (i + 1 < count) {{ nodes[i].next = nodes[i + 1]; }}
    nodes[i].alt = nodes[(i * 3 + 1) % count];
  }}
  // Occasionally make a cycle in the last node
  if (count >= 3 && n % 2 === 1) {{
    nodes[count - 1].next = nodes[0];
  }}
  const aux = new Node(99);
  const tag = new Tag(7);
  const bag: Node[] = [];
  let total = 0;
{calls}
  const cbRef = aux.cb;
  if (cbRef !== null) {{ total = total +% cbRef(); }}
  for (let i = 0; i < count; i++) {{
    nodes[i].next = null;
    nodes[i].alt = null;
  }}
  aux.cb = null;
  gCur = null;
  return total;
}}
"#
    )
}

#[test]
fn probe_p2d_generated_cursor_loops() {
    let count: u64 = std::env::var("OXI_BA_GEN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(150);
    for seed in 0..count {
        let src = gen_cursor_prog(seed);
        let debug = seed % 2 == 1;
        let (o0, f0, p0) = run_obs(&src, 0, debug, &[("f", 0), ("f", 1), ("f", 7)]);
        let (o1, f1, p1) = run_obs(&src, 1, debug, &[("f", 0), ("f", 1), ("f", 7)]);
        assert_eq!(o0, o1, "seed {seed} debug={debug}:\n{src}");
        assert_eq!(o1.load, "", "seed {seed}: load failed: {}", o1.load);
        assert_eq!(
            (o1.live_collected, o1.live),
            (0, 0),
            "seed {seed} debug={debug}: leak:\n{src}"
        );
        assert!(f1 <= f0, "seed {seed}: opt1 fuel {f1} > opt0 fuel {f0}");
        assert!(p1 <= p0, "seed {seed}: opt1 pages {p1} > opt0 pages {p0}");
    }
}
