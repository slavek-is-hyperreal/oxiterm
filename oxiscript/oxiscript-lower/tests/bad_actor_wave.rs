#![allow(clippy::all, clippy::pedantic, clippy::nursery)]
//! BAD ACTOR round over the async/isolates wave (stage 8.4 + 8.2b follow-ups),
//! lowering findings. See `docs/stages/8.4/bad-actor-wave.md`.
mod common;
use common::*;
use oxiscript_runtime::Grants;
use oxiscript_wasm::RuntimeMode;

const HDR: &str = "import { Log } from \"host:log\";\n";

/// Run `main` in Linked release and Linked debug runtime (stale-object trap,
/// freed-memory poisoning); both must log `want` and end with 0 live objects.
fn run_both(body: &str, want: &[&str]) {
    let src = format!("{HDR}{body}");
    for debug in [false, true] {
        let wasm = compile_with_mode(&src, RuntimeMode::Linked, debug);
        let env = env();
        let mut rt = env
            .host
            .instantiate(&wasm, Grants::all())
            .unwrap_or_else(|e| panic!("debug={debug}: instantiate/main: {e}"));
        let got: Vec<String> = env.sink.lines().into_iter().map(|l| l.msg).collect();
        assert_eq!(got, want, "debug={debug}");
        let live = rt.deinit().unwrap_or_else(|e| panic!("debug={debug}: deinit: {e}"));
        assert_eq!(live, 0, "debug={debug}: leaked {live}");
    }
}

/// BA-W-02a: a simple index (`arr.length - 1`) evaluated its own borrowed member
/// read whose `flush_pending` released the OWNED base of the outer chain
/// (`make()`) before the outer `ArrayGet`.
#[test]
fn ba_w02a_index_member_does_not_release_outer_owned_base() {
    run_both(
        r#"
class Box { xs: string[]; constructor() { this.xs = ["first-element", "last-element"]; } }
function make(): Box { return new Box(); }
export function main(log: Log): void {
  const arr: i32[] = [1, 2];
  const s = make().xs[arr.length - 1];
  log.write(2, s);
  const t = make().xs[arr[0] - 1];
  log.write(2, t);
  const n = make().xs[make().xs.length - 1].byteLength;
  log.write(2, `${n}`);
}
"#,
        &["last-element", "first-element", "12"],
    );
}

/// BA-W-02b: derived `equals` passed an unretained `ArrayGet` load to a user
/// `equals` that can drop the element (here: it pops itself off the shared array).
#[test]
fn ba_w02b_derived_eq_retains_loads_passed_to_user_equals() {
    run_both(
        r#"
class Holder { xs: C[]; constructor() { this.xs = []; } }
class C implements Eq<C> {
  n: i32;
  h: Holder;
  tag: string;
  constructor(n: i32, h: Holder) { this.n = n; this.h = h; this.tag = `tag-${n}`; }
  equals(other: C): bool {
    this.h.xs.pop();
    return this.tag.equals(other.tag);
  }
}
struct S implements Eq { xs: C[]; }
export function main(log: Log): void {
  const h = new Holder();
  const a = new C(1, h);
  const b = new C(1, h);
  h.xs.push(a);
  const s1: S = { xs: h.xs };
  const s2: S = { xs: [b] };
  const a2 = h.xs;
  log.write(2, `${a2.length}`);
  log.write(2, `${s1 === s2}`);
}
"#,
        &["1", "true"],
    );
}

/// BA-W-02a, the spec reviewer's repro (`i32[]` field, constructor argument).
#[test]
fn ba_w02a_reviewer_repro() {
    run_both(
        r#"
class Box {
  xs: i32[];
  constructor(xs: i32[]) {
    this.xs = xs;
  }
}
function make(): Box {
  return new Box([10, 20, 30]);
}
export function main(log: Log): void {
  const arr: i32[] = [0, 0];
  const v = make().xs[arr.length - 1];
  log.write(2, `${v}`);
}
"#,
        &["20"],
    );
}

/// BA-W-02b, the spec reviewer's repro: user `equals` replaces the global that holds
/// the compared struct, freeing its array and the element in use.
#[test]
fn ba_w02b_reviewer_repro_global_reset() {
    run_both(
        r#"
class Evil {
  v: i32;
  constructor(v: i32) {
    this.v = v;
  }
  equals(o: Evil): bool {
    reset();
    return this.v === o.v;
  }
}
struct W implements Eq {
  es: Evil[];
}
let G: W = { es: [new Evil(1)] };
let H: W = { es: [new Evil(1)] };
function reset(): void {
  G = { es: [] };
}
export function main(log: Log): void {
  log.write(2, `${G === H}`);
}
"#,
        &["true"],
    );
}

/// BA-W-02b, hash side: a user `hash` that pops itself off the array the derived
/// hash is walking (the element's only owner).
#[test]
fn ba_w02b_derived_hash_retains_loads_passed_to_user_hash() {
    run_both(
        r#"
class Holder { xs: C[]; constructor() { this.xs = []; } }
class C {
  h: Holder;
  tag: string;
  constructor(n: i32, h: Holder) { this.h = h; this.tag = `tag-${n}`; }
  hash(): u64 {
    this.h.xs.pop();
    return this.tag.hash();
  }
}
struct S implements Hash { xs: C[]; }
export function main(log: Log): void {
  const h = new Holder();
  h.xs.push(new C(7, h));
  const s1: S = { xs: h.xs };
  const v = s1.hash();
  log.write(2, `${h.xs.length}:${v !== 0u64}`);
}
"#,
        &["0:true"],
    );
}

/// BA-W-02a variants: struct-value bases, method-call bases, longer chains, nested indices,
/// string length in the index.
#[test]
fn ba_w02a_variants() {
    run_both(
        r#"
struct Inner { xs: string[]; }
struct Outer { inner: Inner; tag: string; }
class K { a: Outer; constructor() { this.a = { inner: { xs: ["k0", "k1", "k2"] }, tag: "abc" }; } me(): K { return this; } }
function mk(): Outer { return { inner: { xs: ["s0", "s1", "s2"] }, tag: "xy" }; }
function mkK(): K { return new K(); }
export function main(log: Log): void {
  const o = mk();
  const arr: i32[] = [1, 1];
  log.write(2, mk().inner.xs[o.inner.xs.length - 1]);
  log.write(2, mkK().a.inner.xs[arr.length + arr[0] - 2]);
  log.write(2, mkK().me().a.inner.xs[mkK().a.tag.byteLength - 1]);
  log.write(2, mk().inner.xs[mk().inner.xs.length - mk().tag.byteLength]);
  const n = mkK().a.inner.xs[arr[arr.length - 1]].byteLength;
  log.write(2, `${n}`);
}
"#,
        &["s2", "k1", "k2", "s1", "2"],
    );
}

/// BA-W-02b, base variant: user `equals` replaces the global holding the left operand, and the
/// derived helper reads further fields of that operand afterwards.
#[test]
fn ba_w02b_operand_replaced_during_user_equals() {
    run_both(
        r#"
class Evil {
  v: i32;
  constructor(v: i32) { this.v = v; }
  equals(o: Evil): bool { reset(); return this.v === o.v; }
  hash(): u64 { reset(); return 7u64; }
}
struct W implements HashEq { es: Evil[]; tag: string; n: i32; }
let G: W = { es: [new Evil(1)], tag: `tag-${1}`, n: 5 };
let H: W = { es: [new Evil(1)], tag: `tag-${1}`, n: 5 };
function reset(): void {
  G = { es: [], tag: `other-${2}`, n: 0 };
}
export function main(log: Log): void {
  log.write(2, `${G === H}`);
  G = { es: [new Evil(1)], tag: `tag-${1}`, n: 5 };
  const h1 = G.hash();
  log.write(2, `${h1 === H.hash()}`);
}
"#,
        &["true", "true"],
    );
}

/// BA-W-02b, nested arrays: an `Evil[][]` field; the user `equals` pops the inner array off the
/// outer one (the inner array's only owner) while the derived loop walks it.
#[test]
fn ba_w02b_nested_array_field() {
    run_both(
        r#"
class Holder { xss: Evil[][]; constructor() { this.xss = []; } }
class Evil {
  v: i32;
  h: Holder;
  tag: string;
  constructor(v: i32, h: Holder) { this.v = v; this.h = h; this.tag = `evil-${v}`; }
  equals(o: Evil): bool {
    this.h.xss.pop();
    return this.tag.equals(o.tag);
  }
  hash(): u64 {
    this.h.xss.pop();
    return this.tag.hash();
  }
}
struct W implements HashEq { xss: Evil[][]; }
export function main(log: Log): void {
  const h = new Holder();
  h.xss.push([new Evil(1, h), new Evil(2, h)]);
  const w1: W = { xss: h.xss };
  const k = new Holder();
  const w2: W = { xss: [[new Evil(1, k), new Evil(2, k)]] };
  log.write(2, `${w1 === w2}:${h.xss.length}`);
  h.xss.push([new Evil(3, h), new Evil(4, h)]);
  const x = w1.hash();
  log.write(2, `${h.xss.length}:${x !== 0u64}`);
}
"#,
        &["true:0", "0:true"],
    );
}

/// F2 open point 6: a labelled `break` out of two nested blocks that both have a `defer` runs the inner
/// defer first, then the outer one, once each, and nothing leaks (managed values captured by the defers).
#[test]
fn f2_labelled_break_out_of_two_blocks_with_defers() {
    run_both(
        r#"
export function main(log: Log): void {
  const names: string[] = ["a", "b"];
  outer: for (const i of range(0, 3)) {
    const tagO = `outer-${i}`;
    defer {
      log.write(2, `${tagO} done`);
    }
    for (const j of range(0, 3)) {
      const tagI = `inner-${i}-${j}-${names[j % 2]}`;
      defer {
        log.write(2, `${tagI} done`);
      }
      if (i === 1 && j === 1) {
        break outer;
      }
      if (j === 1) {
        continue outer;
      }
    }
  }
  log.write(2, "after");
}
"#,
        &[
            "inner-0-0-a done",
            "inner-0-1-b done",
            "outer-0 done",
            "inner-1-0-a done",
            "inner-1-1-b done",
            "outer-1 done",
            "after",
        ],
    );
}

/// BA-W-02a, the shapes named by the spec reviewer for the alternative fix (drop `Member` from `is_simple`):
/// a simple index that creates and releases a temporary (`(s + t).byteLength`), a local's field, an owned
/// temporary's length, and a borrowed base (`o.xs`) with owned temporaries in the index.
#[test]
fn ba_w02a_reviewer_shapes_with_temporaries_in_the_index() {
    run_both(
        r#"
class Box { xs: string[]; idx: i32; constructor() { this.xs = ["b0", "b1", "b2", "b3"]; this.idx = 2; } }
struct Other { idx: i32; tag: string; }
function make(): Box { return new Box(); }
function mkArr(): i32[] { return [7, 8, 9, 10, 11]; }
export function main(log: Log): void {
  const s = "ab";
  const t = "c";
  const other: Other = { idx: 1, tag: `t${s}` };
  const o = make();
  log.write(2, make().xs[(s + t).byteLength - 1]);
  log.write(2, make().xs[other.idx]);
  log.write(2, o.xs[mkArr().length - 2]);
  log.write(2, o.xs[make().idx]);
  log.write(2, make().xs[make().xs.length - mkArr()[0] + 4]);
  log.write(2, make().xs[(other.tag + t).byteLength - 3]);
}
"#,
        &["b2", "b1", "b3", "b2", "b1", "b1"],
    );
}
