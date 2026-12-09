//! BAD ACTOR 8.Perf.2d: generator of OxiScript programs that walk single-owner chains and free
//! them while walking (shared by `oxiscript-lower/tests/bad_actor_perf2d_r1.rs` and
//! `oxiscript-native/tests/bad_actor_perf2d.rs`). Self-contained: no imports.
#![allow(dead_code)]

pub const H: &str = "import { Log } from \"host:log\";\nexport function main(log: Log): void { log.write(2, \"up\"); }\n";

pub struct Lcg(pub u64);
impl Lcg {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

pub const GEN_DECL: &str = r#"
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

pub fn gen_stmt(r: &mut Lcg, k: usize, src: usize) -> String {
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

pub fn gen_chain_prog(seed: u64) -> String {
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
        for k in 0..=(r.below(4) as usize) {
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
