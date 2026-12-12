#![allow(
    clippy::needless_raw_string_hashes,
    clippy::format_push_string,
    clippy::doc_markdown,
    clippy::cast_possible_truncation,
    clippy::many_single_char_names,
    clippy::unreadable_literal,
    clippy::format_collect,
    clippy::too_many_lines
)]
//! BAD ACTOR 8.Perf.2d (native w2c2 differential): cursor-inferred programs compiled at opt 1
//! run under `wasmi` and as `w2c2` native executables; transcripts (results, traps, leak count after
//! `deinit`) must match identically.
//!
//! Needs the w2c2 toolchain (`OXI_W2C2_SRC`); `OXI_REQUIRE_W2C2=1` turns a missing toolchain into a
//! failure. `OXI_BA_NATIVE_N` overrides the generated program count (default 12).

#[path = "../../oxiscript-lower/tests/common/perf2d_gen.rs"]
mod perf2d_gen;

use oxiscript_native::{
    build_exe, compare, run_native, run_reference, Arg, BuildOptions, Call, Script, Toolchain,
};
use std::path::PathBuf;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn toolchain() -> Option<Toolchain> {
    if std::env::var("OXI_NATIVE_HOST_LIB").is_err() {
        let _ = std::process::Command::new(
            std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()),
        )
        .args(["build", "--release", "-p", "oxiscript-native-host"])
        .status();
    }
    match Toolchain::discover() {
        Ok(t) => Some(t),
        Err(e) => {
            assert!(
                std::env::var("OXI_REQUIRE_W2C2").is_err(),
                "OXI_REQUIRE_W2C2 is set but the toolchain is missing: {e}"
            );
            eprintln!("SKIPPED (not evidence): w2c2 toolchain unavailable: {e}");
            None
        }
    }
}

fn check_native_vs_ref(label: &str, src: &str, debug: bool, opt_level: u8, script: &Script) {
    let tc = toolchain();
    let Some(tc) = tc else { return };
    let opts = oxiscript_lower::Options {
        opt_level,
        debug_runtime: debug,
        instrument_fuel: true,
        ..oxiscript_lower::Options::default()
    };
    let wasm = oxiscript_lower::compile_source(
        src,
        &oxiscript_native_host::provided_interfaces(),
        &opts,
    )
    .unwrap_or_else(|e| panic!("{label}: compile opt{opt_level}: {e}\n{src}"));
    let exe = build_exe(&tc, &wasm, &BuildOptions { fuel: true, ..BuildOptions::default() })
        .unwrap_or_else(|e| panic!("{label}: native build: {e}"));
    let r = run_reference(&wasm, script).unwrap_or_else(|e| panic!("{label}: reference: {e}"));
    let n = run_native(&exe.path, script).unwrap_or_else(|e| panic!("{label}: native run: {e}"));
    assert_eq!(
        n.exit_code,
        Some(0),
        "{label}: native exit {:?}: {}\n{src}",
        n.exit_code,
        n.stderr
    );
    compare(&r, &n.lines).unwrap_or_else(|e| {
        panic!("{label}: {e}\n wasmi {r:?}\n native {:?}\n{src}", n.lines)
    });
}

#[test]
fn probe_p2d_native_awfy_list_towers_richards_deltablue() {
    if toolchain().is_none() {
        return;
    }
    let ports: &[(&str, i32)] = &[
        ("awfy_list", 3),
        ("awfy_towers", 3),
        ("awfy_richards", 1),
        ("awfy_deltablue", 5),
    ];
    for &(id, n) in ports {
        let src = std::fs::read_to_string(
            repo().join("bench/oxiperf/suites").join(id).join("main.oxs"),
        )
        .unwrap();
        let script = Script {
            calls: vec![Call {
                name: "run".into(),
                args: vec![Arg::i32(n)],
            }],
            ..Script::default()
        };
        check_native_vs_ref(id, &src, false, 1, &script);
    }
}

#[test]
fn probe_p2d_native_lists_trees_cycles() {
    if toolchain().is_none() {
        return;
    }
    let src = r#"
import { Log } from "host:log";
export function main(log: Log): void { log.write(2, "up"); }

class Node {
  v: i32;
  next: Node | null;
  constructor(v: i32, next: Node | null) { this.v = v; this.next = next; }
}
class Tree {
  v: i32;
  left: Tree | null;
  right: Tree | null;
  constructor(v: i32, l: Tree | null, r: Tree | null) { this.v = v; this.left = l; this.right = r; }
}
class Box {
  n: Node | null = null;
  cb: (() => i32) | null = null;
}
let gNode: Node | null = null;

function sumList(head: Node | null): i32 {
  let c = head;
  let acc = 0;
  while (c !== null) {
    acc += c.v;
    c = c.next;
  }
  return acc;
}

function isShorter(x: Node | null, y: Node | null): bool {
  let xt = x;
  let yt = y;
  while (xt !== null && yt !== null) {
    xt = xt.next;
    yt = yt.next;
  }
  return xt === null && yt !== null;
}

function walkTreeSpine(root: Tree | null): i32 {
  let t = root;
  let acc = 0;
  while (t !== null) {
    acc += t.v;
    const l = t.left;
    t = l !== null ? l : t.right;
  }
  return acc;
}

function walkCycleBounded(head: Node | null, steps: i32): i32 {
  let c = head;
  let acc = 0;
  for (let i = 0; i < steps; i++) {
    if (c === null) { break; }
    acc += c.v;
    c = c.next;
  }
  return acc;
}

function walkAndMutateList(head: Node | null): i32 {
  let c = head;
  let acc = 0;
  while (c !== null) {
    const nx = c.next;
    if (nx !== null) {
      c.next = nx.next;
    }
    acc += c.v;
    c = c.next;
  }
  return acc;
}

function walkAndEscape(head: Node | null, b: Box, arr: Node[]): i32 {
  let c = head;
  let acc = 0;
  while (c !== null) {
    if (c.v === 2) {
      b.n = c;
      arr.push(c);
      gNode = c;
      const cap = c;
      b.cb = (): i32 => cap.v + 1;
    }
    acc += c.v;
    c = c.next;
  }
  return acc;
}

@host export function f(n: i32): i32 {
  const a3 = new Node(3, null);
  const a2 = new Node(2, a3);
  const a1 = new Node(1, a2);
  const b2 = new Node(20, null);
  const b1 = new Node(10, b2);
  let total = sumList(a1);
  if (isShorter(b1, a1)) { total += 1000; }
  const t = new Tree(5, new Tree(3, new Tree(1, null, null), null), new Tree(8, null, null));
  total += walkTreeSpine(t);

  const c2 = new Node(7, null);
  const c1 = new Node(4, c2);
  c2.next = c1;
  total += walkCycleBounded(c1, n > 0 ? n : 4);
  c2.next = null;

  const bx = new Box();
  const arr: Node[] = [];
  total += walkAndEscape(a1, bx, arr);
  const cb = bx.cb;
  if (cb !== null) { total += cb(); }
  bx.n = null;
  bx.cb = null;
  gNode = null;
  total += walkAndMutateList(a1);
  return total;
}
"#;
    let script = Script {
        calls: [0, 1, 5]
            .iter()
            .map(|&a| Call {
                name: "f".into(),
                args: vec![Arg::i32(a)],
            })
            .collect(),
        ..Script::default()
    };
    check_native_vs_ref("lists_trees_cycles_rel", src, false, 1, &script);
    check_native_vs_ref("lists_trees_cycles_dbg", src, true, 1, &script);
}

struct Lcg(u64);
impl Lcg {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) % n
    }
}

const FUZZ_DECL: &str = r#"
import { Log } from "host:log";
export function main(log: Log): void { log.write(2, "up"); }

class Node {
  v: i32;
  next: Node | null;
  alt: Node | null;
  cb: (() => i32) | null;
  constructor(v: i32) {
    this.v = v;
    this.next = null;
    this.alt = null;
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
        r#"{FUZZ_DECL}
{funcs}
@host export function f(n: i32): i32 {{
  const count = n > 0 ? n : 1;
  const nodes: Node[] = [];
  for (let i = 0; i < count; i++) {{ nodes.push(new Node(i + 1)); }}
  for (let i = 0; i < count; i++) {{
    if (i + 1 < count) {{ nodes[i].next = nodes[i + 1]; }}
    nodes[i].alt = nodes[(i * 3 + 1) % count];
  }}
  if (count >= 3 && n % 2 === 1) {{ nodes[count - 1].next = nodes[0]; }}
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
fn probe_p2d_native_generated_cursor_loops() {
    if toolchain().is_none() {
        return;
    }
    let count: u64 = std::env::var("OXI_BA_NATIVE_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(12);
    let script = Script {
        calls: [0, 1, 7]
            .iter()
            .map(|&a| Call {
                name: "f".into(),
                args: vec![Arg::i32(a)],
            })
            .collect(),
        ..Script::default()
    };
    for seed in 0..count {
        let src = gen_cursor_prog(seed);
        check_native_vs_ref(
            &format!("seed_{seed}"),
            &src,
            seed % 2 == 1,
            1,
            &script,
        );
    }
}

/// BAD ACTOR round 1 (BA-P2d-01..03): the single-owner chain generator (chains freed while being
/// walked, freed slots reused, stale nodes retained) at opt 1 on wasmi and w2c2, release and debug
/// runtime. `OXI_BA2D_NATIVE_N` sets the program count (default 16).
#[test]
fn ba_p2d_native_single_owner_chain_walks() {
    if toolchain().is_none() {
        return;
    }
    let count: u64 = std::env::var("OXI_BA2D_NATIVE_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(16);
    let script = Script {
        calls: [0, 1, 2, 5]
            .iter()
            .map(|&a| Call {
                name: "f".into(),
                args: vec![Arg::i32(a)],
            })
            .collect(),
        ..Script::default()
    };
    for seed in 0..count {
        let src = perf2d_gen::gen_chain_prog(seed);
        check_native_vs_ref(&format!("chain_seed_{seed}"), &src, seed % 2 == 1, 1, &script);
    }
}
