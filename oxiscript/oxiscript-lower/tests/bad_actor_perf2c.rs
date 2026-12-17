#![allow(clippy::all, clippy::pedantic, clippy::nursery, dead_code)]
//! BAD ACTOR 8.Perf.2c (type-graph reachability for `dangerous` in R2 and `acyclic` type flags).
mod common;
use common::*;
use oxiscript_check::MapLoader;
use oxiscript_lower::{compile_program, Options};
use oxiscript_runtime::{Error, Grants, Limits, Value};
use oxiscript_wasm::RuntimeMode;

fn opts(opt: u8, debug: bool) -> Options {
    Options {
        runtime: RuntimeMode::Linked,
        lower_all: true,
        opt_level: opt,
        debug_runtime: debug,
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

fn obs(src: &str, opt: u8, debug: bool, calls_in: &[(&str, i32)]) -> Obs {
    let out = compile_program("main", src, &mut MapLoader::default(), &interfaces(), &opts(opt, debug))
        .unwrap_or_else(|e| panic!("compile opt{opt}: {e}\n{src}"));
    let env = env_with_limits(Limits::default());
    let mut rt = match env.host.instantiate(&out.wasm, Grants::all()) {
        Ok(r) => r,
        Err(e) => {
            return Obs {
                load: errstr(&e),
                calls: vec![],
                live_collected: -9,
                live: -9,
            };
        }
    };
    let mut calls = Vec::new();
    for &(name, a) in calls_in {
        match rt.call_export(name, &[Value::I32(a)]) {
            Ok(v) => calls.push(format!("{name}({a})={v:?}")),
            Err(e) => {
                calls.push(format!("{name}({a})->{:?}", errstr(&e)));
                break;
            }
        }
    }
    if rt.is_poisoned() {
        return Obs {
            load: String::new(),
            calls,
            live_collected: -1,
            live: -1,
        };
    }
    let _ = rt.collect_cycles();
    let live_collected = rt.live_objects().unwrap_or(-2);
    let live = rt.deinit().unwrap_or(-2);
    Obs {
        load: String::new(),
        calls,
        live_collected,
        live,
    }
}

const H: &str = "import { Log } from \"host:log\";\nexport function main(log: Log): void { log.write(2, \"up\"); }\n";

#[test]
fn probe_p2c_disjoint_store_and_call_elision_in_linked_and_debug() {
    let src = format!(
        r#"{H}
class Disk {{ size: i32; next: Disk | null; constructor(size: i32) {{ this.size = size; this.next = null; }} }}
class Towers {{
  piles: (Disk | null)[] = [null, null, null];
  popAt(pile: i32): Disk | null {{
    const top = this.piles[pile];
    if (top === null) {{ return null; }}
    this.piles[pile] = top.next;
    top.next = null;
    return top;
  }}
  pushAt(d: Disk, pile: i32): void {{
    d.next = this.piles[pile];
    this.piles[pile] = d;
  }}
}}
@host export function f(n: i32): i32 {{
  const t = new Towers();
  for (let i = n; i >= 0; i--) {{ t.pushAt(new Disk(i), 0); }}
  let sum = 0;
  for (let i = 0; i <= n; i++) {{
    const d = t.popAt(0);
    if (d !== null) {{ sum += d.size; }}
  }}
  return sum;
}}
"#
    );
    for debug in [false, true] {
        let o0 = obs(&src, 0, debug, &[("f", 0), ("f", 12)]);
        let o1 = obs(&src, 1, debug, &[("f", 0), ("f", 12)]);
        assert_eq!(o0, o1, "debug={debug}");
        assert_eq!(o1.live, 0, "debug={debug}");
    }
}

#[test]
fn probe_p2c_negative_aliasing_through_wrapper_and_closure_keeps_alive() {
    let src = format!(
        r#"{H}
class Item {{ v: i32; constructor(v: i32) {{ this.v = v; }} }}
class Wrapper {{ item: Item; constructor(it: Item) {{ this.item = it; }} }}
class Box {{ w: Wrapper; cb: (() => i32) | null; constructor(w: Wrapper) {{ this.w = w; this.cb = null; }} }}

let gWrap: Wrapper | null = null;
function dropWrapper(): i32 {{
  const w = gWrap;
  gWrap = null;
  if (w !== null) {{ return w.item.v; }}
  return 0;
}}

@host export function f(n: i32): i32 {{
  let acc = 0;
  for (let i = 0; i < n; i++) {{
    const bx = new Box(new Wrapper(new Item(i + 1)));
    gWrap = bx.w;
    bx.w = new Wrapper(new Item(99));
    // Alias borrow: `it` comes from gWrap.item, and dropWrapper() drops gWrap!
    const gw = gWrap;
    if (gw !== null) {{
      const it = gw.item;
      acc += dropWrapper();
      acc += it.v;
    }}
    // Closure capture alias: dropping closure drops captured Item
    const it2 = new Item(i + 5);
    bx.cb = (): i32 => it2.v + 2;
    const h = bx.cb;
    bx.cb = null;
    if (h !== null) {{ acc += h(); }}
  }}
  return acc;
}}
"#
    );
    for debug in [false, true] {
        let o0 = obs(&src, 0, debug, &[("f", 1), ("f", 20)]);
        let o1 = obs(&src, 1, debug, &[("f", 1), ("f", 20)]);
        assert!(!format!("{o1:?}").contains("Stale"), "debug={debug}: {o1:?}");
        assert_eq!(o0, o1, "debug={debug}");
        assert_eq!(o1.live, 0, "debug={debug}");
    }
}

#[test]
fn probe_p2c_cycles_closed_by_moves_are_still_collected() {
    let decl = "class N { kids: N[]; other: N | null; constructor() { this.kids = []; this.other = null; } }";
    let shapes = [
        "const a = new N(); const b = new N(); a.kids.push(b); a.kids[0].kids.push(a);",
        "const a = new N(); const b = new N(); a.kids.push(b); a.kids[0].other = a;",
        "const a = new N(); const b = new N(); a.kids.push(b); const z = new N(); z.other = null; a.kids[0].other = a;",
    ];
    for body in shapes {
        let src = format!(
            "{H}{decl}\n@host export function f(n: i32): i32 {{\n  for (let i = 0; i < n; i++) {{ {body} }}\n  return n;\n}}\n"
        );
        for debug in [false, true] {
            let o0 = obs(&src, 0, debug, &[("f", 100)]);
            let o1 = obs(&src, 1, debug, &[("f", 100)]);
            assert_eq!(o0, o1, "debug={debug}\n{body}");
            assert_eq!((o1.live_collected, o1.live), (0, 0), "debug={debug}\n{body}");
        }
    }
}

#[test]
fn probe_p2c_all_cycle_closing_mechanisms_collected() {
    let cases = [
        (
            "mutual_array_push",
            r#"
class M { n: N | null; constructor() { this.n = null; } }
class N { ms: M[]; constructor() { this.ms = []; } }
@host export function f(n: i32): i32 {
  for (let i = 0; i < n; i++) {
    const a = new N();
    const b = new M();
    a.ms.push(b);
    a.ms[0].n = a;
  }
  return n;
}
"#,
        ),
        (
            "array_set_optional",
            r#"
class N { slots: (N | null)[]; constructor() { this.slots = [null]; } }
@host export function f(n: i32): i32 {
  for (let i = 0; i < n; i++) {
    const a = new N();
    const b = new N();
    a.slots[0] = b;
    const b2 = a.slots[0];
    if (b2 !== null) { b2.slots[0] = a; }
  }
  return n;
}
"#,
        ),
        (
            "closure_push_and_field",
            r#"
class N { v: i32; cbs: (() => i32)[]; cb: (() => i32) | null; constructor(v: i32) { this.v = v; this.cbs = []; this.cb = null; } }
@host export function f(n: i32): i32 {
  let acc = 0;
  for (let i = 0; i < n; i++) {
    const a = new N(i);
    a.cbs.push((): i32 => a.v + 1);
    const b = new N(i + 1);
    b.cb = (): i32 => b.v + 2;
    acc += a.cbs[0]();
    const c = b.cb;
    if (c !== null) { acc += c(); }
  }
  return acc;
}
"#,
        ),
        (
            "union_array_cycle",
            r#"
type U = { kind: "node"; kids: U[] } | { kind: "leaf"; v: i32 };
@host export function f(n: i32): i32 {
  let acc = 0;
  for (let i = 0; i < n; i++) {
    const a: U = { kind: "node", kids: [] };
    const b: U = { kind: "node", kids: [] };
    switch (a.kind) {
      case "node":
        a.kids.push(b);
        const child = a.kids[0];
        switch (child.kind) {
          case "node":
            child.kids.push(a);
            acc += 1;
          case "leaf":
            acc += 0;
        }
      case "leaf":
        acc += 0;
    }
  }
  return acc;
}
"#,
        ),
        (
            "generic_box_array_cycle",
            r#"
class Box<T> { items: T[]; constructor() { this.items = []; } }
class N { bx: Box<N>; constructor() { this.bx = new Box<N>(); } }
@host export function f(n: i32): i32 {
  for (let i = 0; i < n; i++) {
    const a = new N();
    const b = new N();
    a.bx.items.push(b);
    a.bx.items[0].bx.items.push(a);
  }
  return n;
}
"#,
        ),
    ];
    for (name, body) in cases {
        let src = format!("{H}{body}");
        for debug in [false, true] {
            let o0 = obs(&src, 0, debug, &[("f", 40)]);
            let o1 = obs(&src, 1, debug, &[("f", 40)]);
            assert_eq!(o0, o1, "{name} debug={debug}");
            assert_eq!((o1.live_collected, o1.live), (0, 0), "{name} debug={debug}");
        }
    }
}

// ------------------------------------------------------------------ BAD ACTOR round (Claude)

fn ir_of(src: &str, opt: u8) -> String {
    let o = compile_program("main", src, &mut MapLoader::default(), &interfaces(), &opts(opt, false)).unwrap();
    oxiscript_ir::print_module(&o.module)
}

fn diff_case(name: &str, body: &str, calls: &[(&str, i32)]) {
    let src = format!("{H}{body}");
    if std::env::var_os("OXI_BA_IR").is_some() {
        eprintln!("==== {name} opt0\n{}\n==== opt1\n{}", ir_of(&src, 0), ir_of(&src, 1));
    }
    for debug in [false, true] {
        let o0 = obs(&src, 0, debug, calls);
        let o1 = obs(&src, 1, debug, calls);
        assert_eq!(o0, o1, "{name} debug={debug}\n{src}");
        assert_eq!((o1.live_collected, o1.live), (0, 0), "{name} debug={debug}");
    }
}

// ------------------------------------------------------------------ generated multi-type class graphs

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

/// Several disjoint and overlapping types: `L` leaf, `W` acyclic wrapper of `L`, `P` acyclic
/// holder of `W`s, `C` cyclic (self, array, closure, `W`), generic `Box<T>`, a union `U` over
/// `C`/`L`, globals of each, helpers that drop exactly one type (directly, through a global, through
/// a closure, through `pop`), helpers that drop nothing, and helpers that close cycles by `push`.
const GEN2C_DECL: &str = r#"
class L { v: i32; constructor(v: i32) { this.v = v; } }
class W { l: L; ls: L[]; constructor(l: L) { this.l = l; this.ls = []; } }
class P { w: W | null; ws: W[]; constructor() { this.w = null; this.ws = []; } }
class C {
  v: i32; c: C | null; cs: C[]; w: W | null; f: (() => i32) | null; u: U | null;
  constructor(v: i32) { this.v = v; this.c = null; this.cs = []; this.w = null; this.f = null; this.u = null; }
}
class Box<T> { items: T[]; constructor() { this.items = []; } }
type U = { kind: "c"; c: C } | { kind: "l"; l: L; us: U[] };
let gW: W | null = null;
let gL: L | null = null;
let gC: C | null = null;
let gP: P | null = null;
let gLs: L[] = [];
function dropGW(): i32 { const w = gW; gW = null; if (w !== null) { return w.l.v; } return 0; }
function dropGL(): i32 { const l = gL; gL = null; if (l !== null) { return l.v; } return 0; }
function dropGC(): i32 { const c = gC; gC = null; if (c !== null) { return c.v; } return 0; }
function dropGP(): i32 { const p = gP; gP = null; if (p !== null) { return p.ws.length; } return 0; }
function clearGLs(): i32 { const n = gLs.length; gLs = []; return n; }
function setWL(w: W, l: L): i32 { const o = w.l; w.l = l; return o.v; }
function setPW(p: P, w: W | null): i32 { const o = p.w; p.w = w; if (o !== null) { return o.l.v; } return 0; }
function popWs(p: P): i32 { const x = p.ws.pop(); if (x !== null) { return x.l.v; } return 0; }
function popLs(w: W): i32 { const x = w.ls.pop(); if (x !== null) { return x.v; } return 0; }
function clearCs(c: C): i32 { const n = c.cs.length; c.cs = []; return n; }
function noDrop(c: C, l: L): i32 { return c.v + l.v; }
function noDrop2(w: W): i32 { return w.l.v + w.ls.length; }
function deep(c: C, l: L): i32 { return noDrop(c, l) + noDrop2(new W(new L(l.v))); }
function viaF(c: C): i32 { const f = c.f; if (f !== null) { return f(); } return 0; }
function pushC(arr: C[], x: C): void { arr.push(x); }
function pushL(w: W, l: L): void { w.ls.push(l); }
function linkC(a: C, b: C): void { a.c = b; }
function wrapU(c: C): U { return { kind: "c", c: c }; }
function rec(c: C, k: i32): i32 { if (k <= 0) { return c.v; } const n = c.c; if (n !== null) { return rec(n, k - 1); } return k; }
class K { v: i32; k: K | null; ks: K[]; constructor(v: i32) { this.v = v; this.k = null; this.ks = []; } }
class G { c: K | null; cs: K[]; constructor() { this.c = null; this.cs = []; } }
class G2 { g: G | null; gs: G[]; constructor() { this.g = null; this.gs = []; } }
class D { d: D | null; g: G | null; constructor() { this.d = null; this.g = null; } }
let gG: G | null = null;
let gGs: G[] = [];
function dropGG(): i32 { const g = gG; gG = null; if (g !== null) { return g.cs.length; } return 0; }
function setGC(g: G, c: K | null): i32 { const o = g.c; g.c = c; if (o !== null) { return o.v; } return 0; }
function popGs(g2: G2): i32 { const x = g2.gs.pop(); if (x !== null) { return x.cs.length; } return 0; }
"#;

/// One statement over locals l0 l1 (L), w0 w1 (W), p0 (P), c0 c1 (C), bc (Box<C>), bl (Box<L>),
/// g0 g1 (G), g2 (G2), d0 d1 (D), q0 q1 (K), bk (Box<K>).
fn gen2c_stmt(r: &mut Lcg, k: usize) -> String {
    let i = r.below(2);
    let j = r.below(2);
    let c = k * 100 + r.below(100) as usize;
    let v = c % 1000;
    match r.below(69) {
        // plain links (acyclic and cyclic)
        0 => format!("w{i}.l = l{j};"),
        1 => format!("w{i}.ls.push(l{j});"),
        2 => format!("p0.ws.push(w{i});"),
        3 => format!("p0.w = w{i};"),
        4 => format!("c{i}.c = c{j};"),
        5 => format!("c{i}.cs.push(c{j});"),
        6 => format!("c{i}.w = w{j};"),
        7 => format!("bc.items.push(c{i});"),
        8 => format!("bl.items.push(l{i});"),
        // fresh values and local reassignment
        9 => format!("l{i} = new L({v});"),
        10 => format!("w{i} = new W(l{j});"),
        11 => format!("c{i} = new C({v});"),
        12 => format!("p0 = new P();"),
        13 => format!("w{i} = new W(new L({v}));"),
        // borrow of one type, then an op that drops (or does not drop) something, then the use
        14 => format!("const t{c} = w{i}.l; w{i}.l = new L({v}); s = s + t{c}.v;"),
        15 => format!("const t{c} = w{i}.l; gW = w{i}; w{i} = new W(new L({v})); s = s + dropGW() + t{c}.v;"),
        16 => format!("const t{c} = w{i}.l; s = s + setWL(w{j}, l{i}) + t{c}.v;"),
        17 => format!("if (w{i}.ls.length > 0) {{ const t{c} = w{i}.ls[w{i}.ls.length - 1]; s = s + popLs(w{j}) + t{c}.v; }}"),
        18 => format!("const t{c} = p0.w; if (t{c} !== null) {{ s = s + setPW(p0, null) + t{c}.l.v; }}"),
        19 => format!("if (p0.ws.length > 0) {{ const t{c} = p0.ws[p0.ws.length - 1].l; s = s + popWs(p0) + t{c}.v; }}"),
        20 => format!("if (p0.ws.length > 0) {{ const t{c} = p0.ws[0]; p0.ws = []; s = s + t{c}.l.v; }}"),
        21 => format!("const t{c} = c{i}.w; if (t{c} !== null) {{ c{j}.w = null; s = s + t{c}.l.v; }}"),
        22 => format!("const t{c} = c{i}.c; if (t{c} !== null) {{ c{j}.c = null; s = s + t{c}.v; }}"),
        23 => format!("const t{c} = w{i}.l; s = s + noDrop(c{j}, l{j}) + deep(c{i}, t{c}) + t{c}.v;"),
        24 => format!("const t{c} = c{i}.c; if (t{c} !== null) {{ s = s + dropGL() + dropGW() + dropGP() + t{c}.v; }}"),
        25 => format!("gL = w{i}.l; w{i}.l = new L({v}); const t{c} = gL; if (t{c} !== null) {{ s = s + dropGL() + t{c}.v; }}"),
        26 => format!("gC = c{i}; c{i} = new C({v}); const t{c} = gC; if (t{c} !== null) {{ s = s + dropGC() + t{c}.v; }}"),
        27 => format!("gP = p0; p0 = new P(); const t{c} = gP; if (t{c} !== null && t{c}.ws.length > 0) {{ const e{c} = t{c}.ws[0]; s = s + dropGP() + e{c}.l.v; }}"),
        28 => format!("gLs.push(new L({v})); const t{c} = gLs[gLs.length - 1]; s = s + clearGLs() + t{c}.v;"),
        29 => format!("if (c{i}.cs.length > 0) {{ const t{c} = c{i}.cs[0]; s = s + clearCs(c{j}) + t{c}.v; }}"),
        30 => format!("const t{c} = c{i}.w; if (t{c} !== null) {{ s = s + clearCs(c{j}) + noDrop2(t{c}) + t{c}.l.v; }}"),
        // closures (capture, self-capture, drop through the closure)
        31 => format!("const k{c} = w{j}; c{i}.f = (): i32 => k{c}.l.v + {v};"),
        32 => format!("const k{c} = c{i}; c{i}.f = (): i32 => k{c}.v + {v};"),
        33 => format!("s = s + viaF(c{i});"),
        34 => format!("const t{c} = c{i}.f; c{i}.f = null; if (t{c} !== null) {{ s = s + t{c}(); }}"),
        35 => format!("const k{c} = new W(new L({v})); c{i}.f = (): i32 => k{c}.l.v; const t{c} = k{c}.l; c{i}.f = null; s = s + t{c}.v;"),
        // cycles closed in callees and through generics and unions
        36 => format!("pushC(c{i}.cs, c{j});"),
        37 => format!("linkC(c{i}, c{j});"),
        38 => format!("pushC(bc.items, c{i}); c{i}.cs.push(c{j});"),
        39 => format!("c{i}.u = wrapU(c{j});"),
        40 => format!("const t{c} = c{i}.u; if (t{c} !== null) {{ switch (t{c}.kind) {{ case \"c\": s = s + t{c}.c.v; case \"l\": s = s + t{c}.l.v; }} }}"),
        41 => format!("c{i}.u = {{ kind: \"l\", l: l{j}, us: [] }};"),
        42 => format!("const t{c} = c{i}.u; if (t{c} !== null) {{ switch (t{c}.kind) {{ case \"c\": c{i}.u = null; s = s + t{c}.c.v; case \"l\": t{c}.us.push(t{c}); s = s + t{c}.l.v; }} }}"),
        43 => format!("s = s + rec(c{i}, 3);"),
        44 => format!("pushL(w{i}, l{j}); s = s + noDrop2(w{i});"),
        45 => format!("if (bc.items.length > 0) {{ const t{c} = bc.items[0]; bc.items = []; s = s + t{c}.v; }}"),
        46 => format!("if (bl.items.length > 0) {{ const t{c} = bl.items[0]; s = s + noDrop(c{i}, t{c}) + t{c}.v; bl.items.pop(); s = s + t{c}.v; }}"),
        47 => format!("c{i}.c = c{i}; c{i} = new C({v});"),
        // GREEN holders (G, G2: acyclic types with pointer slots) of cyclic C subgraphs
        48 => format!("g{i}.c = q{j};"),
        49 => format!("g{i}.cs.push(q{j});"),
        50 => format!("g{i} = new G();"),
        51 => format!("g2.g = g{i};"),
        52 => format!("g2.gs.push(g{i});"),
        53 => format!("g2.gs = [];"),
        54 => format!("s = s + popGs(g2);"),
        55 => format!("gG = g{i}; g{i} = new G(); s = s + dropGG();"),
        56 => format!("gGs.push(g{i}); g{i} = new G(); if (it % 2 === 0) {{ gGs = []; }}"),
        57 => format!("d{i}.d = d{j}; d{i}.g = g{j};"),
        58 => format!("d{i} = new D();"),
        59 => format!("const t{c} = g{i}.c; if (t{c} !== null) {{ s = s + setGC(g{j}, null) + t{c}.v; }}"),
        60 => format!("const t{c} = g{i}.c; if (t{c} !== null) {{ g{j} = new G(); g{i} = new G(); s = s + t{c}.v; }}"),
        61 => format!("const k{c} = g{i}; c{j}.f = (): i32 => k{c}.cs.length + {v};"),
        62 => format!("g2 = new G2();"),
        63 => format!("const t{c} = g2.g; if (t{c} !== null) {{ const u{c} = t{c}.c; g2.g = null; if (u{c} !== null) {{ s = s + u{c}.v; }} }}"),
        64 => format!("q{i}.k = q{j}; q{j}.k = q{i}; g{i}.c = q{i}; q{i} = new K({v}); q{j} = new K({v});"),
        65 => format!("q{i}.ks.push(q{j}); q{i} = new K({v});"),
        66 => format!("bk.items.push(q{i}); if (it % 3 === 2) {{ bk.items = []; }}"),
        67 => format!("const t{c} = bk.items; if (t{c}.length > 0) {{ const u{c} = t{c}[0]; bk.items = []; s = s + u{c}.v; }}"),
        _ => format!("c{i}.c = c{j}; c{j}.c = c{i}; c{i} = new C({v}); c{j} = new C({v});"),
    }
}

fn gen2c_prog(seed: u64) -> String {
    let mut r = Lcg(seed);
    let n = 3 + r.below(12);
    let mut body = String::new();
    for k in 0..n as usize {
        body.push_str("    ");
        body.push_str(&gen2c_stmt(&mut r, k));
        body.push('\n');
    }
    format!(
        "{H}{GEN2C_DECL}\n@host export function f(n: i32): i32 {{\n  let s = 0;\n  let l0 = new L(1); let l1 = new L(2); let w0 = new W(l0); let w1 = new W(l1); let p0 = new P();\n  let c0 = new C(3); let c1 = new C(4); const bc = new Box<C>(); const bl = new Box<L>();\n  let g0 = new G(); let g1 = new G(); let g2 = new G2(); let d0 = new D(); let d1 = new D(); let q0 = new K(5); let q1 = new K(6); const bk = new Box<K>();\n  for (let it = 0; it < n; it++) {{\n{body}  }}\n  return s;\n}}\n"
    )
}

/// Generated multi-type class graphs: opt 0 and opt 1 agree on results, traps and live objects after
/// `collect_cycles` and after deinit, in Linked and LinkedDebug (stale-object detection).
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_p2c_generated_multi_type_graphs() {
    let count: u64 = std::env::var("OXI_BA_GEN").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let base: u64 = std::env::var("OXI_BA_GEN_BASE").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut rejected = 0;
    for seed in base..base + count {
        let src = gen2c_prog(seed * 7919 + 23);
        if let Err(e) = compile_program("main", &src, &mut MapLoader::default(), &interfaces(), &opts(0, false)) {
            if rejected == 0 {
                eprintln!("first rejected program (seed {seed}): {e}\n{src}");
            }
            rejected += 1;
            continue;
        }
        for debug in [false, true] {
            let o0 = obs(&src, 0, debug, &[("f", 0), ("f", 1), ("f", 3), ("f", 17)]);
            let o1 = obs(&src, 1, debug, &[("f", 0), ("f", 1), ("f", 3), ("f", 17)]);
            assert!(!format!("{o1:?}").contains("Stale"), "stale object at opt 1 (seed {seed} debug={debug}):\n{src}\n{o1:?}");
            assert_eq!(o0, o1, "seed {seed} debug={debug}:\n{src}");
        }
    }
    eprintln!("generated multi-type graphs: {count} programs, {rejected} rejected");
    assert!(rejected * 10 < count, "generator produced {rejected} programs that do not compile");
}

/// The generator's types get the intended colours at opt 1: the GREEN holders with pointer slots
/// (`W`, `P`, `G`, `G2`, `Box<K>`, `Box<L>`; `G` and `Box<K>` hold the cyclic, closure-free `K`)
/// are `#acyclic`; the cyclic ones (`C`, `D`, `U`, `K`) and everything that reaches a closure field
/// (`Box<C>`: `C.f`) are not.
#[test]
fn probe_p2c_generator_colours() {
    let src = gen2c_prog(1);
    let ir = ir_of(&src, 1);
    let line = |name: &str| ir.lines().find(|l| l.starts_with(&format!("type {name}"))).unwrap_or_else(|| panic!("{name}:\n{ir}")).to_string();
    for t in ["W_", "P_", "G_", "G2_", "L_"] {
        assert!(line(t).contains("#acyclic"), "{}", line(t));
    }
    for t in ["C_", "D_", "U_", "K_"] {
        assert!(!line(t).contains("#acyclic"), "{}", line(t));
    }
    let boxes: Vec<&str> = ir.lines().filter(|l| l.starts_with("type Box")).collect();
    assert_eq!(boxes.len(), 3, "{ir}");
    for b in boxes {
        assert_eq!(b.contains("#acyclic"), !b.contains("ref C_"), "{b}");
    }
}

/// How much of the generator's elision is due to the type graph: every program's opt 0 module is
/// optimised as is, and once padded with 8,200 pointer-free types (which forces the conservative
/// graph: every managed type but `str` reaches everything, roughly the pre-2c strictness). Prints
/// the programs and pairs that only the type graph removes.
#[test]
#[ignore = "measurement: pairs elided only thanks to the type graph in generated programs"]
fn measure_p2c_generator_elisions_due_to_the_graph() {
    use oxiscript_ir::{opt, Field, TypeDecl, TypeKind, Ty};
    let n: u64 = std::env::var("OXI_BA_GEN").ok().and_then(|v| v.parse().ok()).unwrap_or(50);
    let (mut progs, mut pairs, mut total) = (0, 0usize, 0usize);
    let (mut helpers_full, mut helpers_cons) = (0usize, 0usize);
    for seed in 0..n {
        let src = gen2c_prog(seed * 7919 + 23);
        let Ok(o) = compile_program("main", &src, &mut MapLoader::default(), &interfaces(), &opts(0, false)) else { continue };
        let mut full = o.module.clone();
        opt::optimize(&mut full, 1);
        let mut cons = o.module.clone();
        for k in 0..8200 {
            cons.types.push(TypeDecl { name: format!("Pad{k}"), attrs: Vec::new(), kind: TypeKind::Struct { fields: vec![Field { name: "x".into(), ty: Ty::I32 }] } });
        }
        assert!(oxiscript_ir::type_graph::TypeGraph::build(&cons).is_conservative());
        opt::optimize(&mut cons, 1);
        // retains of the generated body only (the exported `f`), and of the whole module
        let body = |m: &oxiscript_ir::Module| {
            let mut only = m.clone();
            only.funcs.retain(|f| f.name.starts_with("f."));
            opt::count_rc(&only).0
        };
        let (a, b, r0) = (body(&full), body(&cons), body(&o.module));
        total += r0 - a;
        if b > a {
            progs += 1;
            pairs += b - a;
        }
        helpers_cons += opt::count_rc(&cons).0 - b;
        helpers_full += opt::count_rc(&full).0 - a;
    }
    eprintln!("{n} programs, generated body: {progs} have pairs elided only thanks to the type graph, {pairs} such pairs, {total} pairs elided in all; helpers' retains summed over programs: {helpers_full} with the graph, {helpers_cons} conservative");
}

/// Per-call fuel of `calls` for `src` (no host imports) compiled at `opt` for `target`.
fn fuel_on_target(src: &str, opt: u8, target: oxiscript_wasm::Target, calls: &[(&str, i32)]) -> Vec<u64> {
    let o = Options { target, opt_level: opt, ..Options::default() };
    let wasm = compile_program("main", src, &mut MapLoader::default(), &[], &o).unwrap_or_else(|e| panic!("{e}\n--- source ---\n{src}")).wasm;
    let host = oxiscript_runtime::Host::with_options(
        Limits { fuel_per_call: u64::MAX / 4, ..Limits::default() },
        oxiscript_runtime::HostOptions { max_target: oxiscript_wasm::Target::Server, ..Default::default() },
    );
    let mut rt = host.instantiate(&wasm, Grants::all()).unwrap();
    calls
        .iter()
        .map(|(name, a)| {
            rt.call_export(name, &[Value::I32(*a)]).unwrap();
            rt.last_fuel_used()
        })
        .collect()
}

/// D-48 with green holders: generated multi-type programs (pointer-carrying `#acyclic` types at opt
/// 1) cost the same fuel per call on the device, web and server targets at both levels, and the first
/// call at opt 1 never costs more than at opt 0.
#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn probe_p2c_fuel_same_on_every_target_and_first_call_not_dearer() {
    let calls = [("f", 1), ("f", 6), ("f", 17)];
    for seed in 0..24u64 {
        let src = gen2c_prog(seed * 7919 + 23).replacen(H, "export function main(): void {}\n", 1);
        let mut first = Vec::new();
        for opt in [0u8, 1] {
            let dev = fuel_on_target(&src, opt, oxiscript_wasm::Target::Device, &calls);
            for t in [oxiscript_wasm::Target::Web, oxiscript_wasm::Target::Server] {
                assert_eq!(fuel_on_target(&src, opt, t, &calls), dev, "seed {seed} opt {opt} target {t:?}\n{src}");
            }
            first.push(dev[0]);
        }
        assert!(first[1] <= first[0], "seed {seed}: first call opt1 {} > opt0 {}\n{src}", first[1], first[0]);
    }
}

fn chain_prog(n: usize) -> String {
    let mut s = String::from(H);
    s.push_str("class N { v: i32; next: N | null; constructor(v: i32) { this.v = v; this.next = null; } }\n");
    s.push_str("function g0(a: N): i32 { const b = a.next; if (b !== null) { return b.v; } return a.v; }\n");
    for k in 1..n {
        s.push_str(&format!(
            "function g{k}(a: N): i32 {{ const b = a.next; if (b !== null) {{ return g{}(b) + b.v; }} return a.v; }}\n",
            k - 1
        ));
    }
    s.push_str(&format!("@host export function f(n: i32): i32 {{ const a = new N(n); a.next = new N(1); return g{}(a); }}\n", n - 1));
    s
}

#[test]
#[ignore = "measurement: compile time of a call chain at opt 0 and opt 1"]
fn measure_p2c_compile_time_chain() {
    for n in [250usize, 500, 1000, 2000, 4000] {
        let src = chain_prog(n);
        let mut t = Vec::new();
        for opt in [0u8, 1] {
            let st = std::time::Instant::now();
            compile_program("main", &src, &mut MapLoader::default(), &interfaces(), &opts(opt, false)).unwrap();
            t.push(st.elapsed().as_secs_f64());
        }
        eprintln!("n={n:5} bytes={:7} opt0={:.3}s opt1={:.3}s", src.len(), t[0], t[1]);
    }
}

fn many_types_prog(n: usize) -> String {
    let mut s = String::from(H);
    for k in 0..n {
        s.push_str(&format!("class K{k} {{ v: i32; n: K{k} | null; constructor() {{ this.v = 0; this.n = null; }} }}\n"));
    }
    s.push_str("@host export function f(n: i32): i32 { const a = new K0(); a.n = new K0(); const b = a.n; if (b !== null) { return b.v + n; } return n; }\n");
    s
}

fn peak_rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmHWM:")).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()))
        .unwrap_or(0)
}

#[test]
#[ignore = "measurement: compile time and peak memory with many declared types"]
fn measure_p2c_compile_many_types() {
    let n: usize = std::env::var("OXI_BA_TYPES").ok().and_then(|v| v.parse().ok()).unwrap_or(8000);
    let src = many_types_prog(n);
    for opt in [0u8, 1] {
        let st = std::time::Instant::now();
        compile_program("main", &src, &mut MapLoader::default(), &interfaces(), &opts(opt, false)).unwrap();
        eprintln!("types={n} bytes={} opt{opt}={:.3}s peak_rss={} MiB", src.len(), st.elapsed().as_secs_f64(), peak_rss_kb() / 1024);
    }
}

/// Targeted shapes: std/collections maps that hold classes which hold the map, borrows across
/// `set`/`remove`/`clear`; a `mutating` struct method (the only `own` parameter the lowering emits)
/// that pushes `this` into a class it reaches; a closure that drops itself while it runs; a GREEN
/// generic box that is the only holder of a cycle and is dropped through a global and as a child of
/// a dead outer cycle.
#[test]
fn probe_p2c_targeted_shapes() {
    diff_case(
        "map_holding_its_owner",
        r#"import { Map } from "std/collections";
class C { v: i32; m: Map<string, C>; kids: C[]; constructor(v: i32, m: Map<string, C>) { this.v = v; this.m = m; this.kids = []; } }
class H { m: Map<string, C>; first: C | null; constructor() { this.m = new Map<string, C>(); this.first = null; } }
@host export function f(n: i32): i32 {
  let s = 0;
  for (let i = 0; i < n; i++) {
    const h = new H();
    h.m.set("a", new C(i, h.m));
    h.m.set("b", new C(i + 1, h.m));
    h.first = new C(i + 2, h.m);
    const fc = h.first;
    if (fc !== null) { fc.kids.push(new C(5, h.m)); h.m.set("c", fc); }
    const t = h.first;
    if (t !== null) {
      const z = t.kids[0];
      h.m.set("c", new C(7, h.m));
      s = s + z.v;
      h.first = null;
      h.m.remove("b");
      s = s + z.v + t.v;
      h.m.clear();
      s = s + z.v + t.v;
    }
  }
  return s;
}
"#,
        &[("f", 0), ("f", 1), ("f", 9)],
    );
    diff_case(
        "mutating_struct_pushes_this",
        r#"
class N { ss: S[]; v: i32; constructor(v: i32) { this.ss = []; this.v = v; } }
struct S {
  n: N;
  k: i32;
  mutating close(): void { this.k = this.k + 1; this.n.ss.push(this); }
}
class Hold { s: S; constructor(s: S) { this.s = s; } }
@host export function f(n: i32): i32 {
  let t = 0;
  for (let i = 0; i < n; i++) {
    let s: S = { n: new N(i), k: 0 };
    s.close();
    t = t + s.k + s.n.ss.length;
    const h = new Hold({ n: new N(i), k: 1 });
    h.s.close();
    h.s.close();
    t = t + h.s.n.ss.length;
  }
  return t;
}
"#,
        &[("f", 0), ("f", 1), ("f", 9)],
    );
    diff_case(
        "closure_drops_itself",
        r#"
class L { v: i32; constructor(v: i32) { this.v = v; } }
class W { l: L; constructor(l: L) { this.l = l; } }
class Holder { f: (() => i32) | null; constructor() { this.f = null; } }
function arm(h: Holder, v: i32): void {
  const w = new W(new L(v));
  h.f = (): i32 => { const t = w.l; h.f = null; return t.v + w.l.v; };
}
@host export function f(n: i32): i32 {
  let s = 0;
  for (let i = 0; i < n; i++) {
    const h = new Holder();
    arm(h, i);
    const g = h.f;
    if (g !== null) { s = s + g(); }
    arm(h, i + 1);
    const g2 = h.f;
    h.f = null;
    if (g2 !== null) { s = s + g2(); }
  }
  return s;
}
"#,
        &[("f", 0), ("f", 1), ("f", 9)],
    );
    diff_case(
        "green_box_sole_holder_of_cycle",
        r#"
class C { v: i32; c: C | null; constructor(v: i32) { this.v = v; this.c = null; } }
class Box<T> { items: T[]; constructor() { this.items = []; } }
class D { d: D | null; b: Box<C> | null; constructor() { this.d = null; this.b = null; } }
let gB: Box<C> | null = null;
function dropB(): i32 { const b = gB; gB = null; if (b !== null) { return b.items.length; } return 0; }
@host export function f(n: i32): i32 {
  let s = 0;
  for (let i = 0; i < n; i++) {
    const b = new Box<C>();
    const x = new C(i); const y = new C(i + 1);
    x.c = y; y.c = x;
    b.items.push(x);
    gB = b;
    const t = b.items[0];
    s = s + dropB() + t.v;
    const d1 = new D(); const d2 = new D();
    d1.d = d2; d2.d = d1;
    const b2 = new Box<C>();
    const z = new C(i); z.c = z;
    b2.items.push(z);
    d1.b = b2;
    const bs: Box<C>[] = [b2];
    s = s + bs.length;
    bs.pop();
  }
  return s;
}
"#,
        &[("f", 0), ("f", 1), ("f", 9)],
    );
}

/// A cycle closed by `push` inside a callee: the drop summaries do not count `array.push`, so the
/// caller's temporaries around the call are elided. Still collected, because a callee only ever
/// gets borrowed references (the lowering's only `own` parameter is a `mutating` struct `this`,
/// which is returned): the caller keeps and later releases its own reference to `a`, and that
/// release is the candidate.
#[test]
fn probe_p2c_cycle_closed_by_push_in_a_callee() {
    diff_case(
        "push_in_callee",
        r#"
class N { kids: N[]; constructor() { this.kids = []; } }
function link(arr: N[], q: N): void { arr.push(q); }
@host export function f(n: i32): i32 {
  for (let i = 0; i < n; i++) {
    const a = new N();
    const b = new N();
    a.kids.push(b);
    link(a.kids[0].kids, a);
  }
  return n;
}
"#,
        &[("f", 40)],
    );
}
