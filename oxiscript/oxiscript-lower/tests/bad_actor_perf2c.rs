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
