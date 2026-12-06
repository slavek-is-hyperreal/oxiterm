//! Lowering and runtime execution tests for D-57 (`implements Eq` / `HashEq`):
//! - Structural `===` / `!==` on nested structs, unions, recursive trees, nullables, enums, arrays
//! - Float IEEE semantics (`NaN !== NaN`, `-0.0 === 0.0`)
//! - Class reference identity vs hand-written `equals`
//! - `Map` / `Set` with compiler-derived `HashEq` keys (zero leaks)
//! - `std/array` `equals(a, b)` and `clone()`
//! - Differential fuzzing against manual field-by-field equality & independent Rust reference
//! - Linear fuel scaling on array/tree structural comparison
#![allow(clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use common::{run_log, Prog};
use oxiscript_runtime::{Limits, Value};
use std::collections::HashMap;

#[test]
fn derived_eq_nested_structs_unions_floats_classes_and_arrays() {
    let src = r#"
import { Log } from "host:log";
import { NAN, F32_NAN, INF } from "std/math";
import { equals, clone } from "std/array";

enum Color { Red, Green, Blue }

struct Pt implements Eq {
  x: i32;
  y: i32;
}

struct FloatBox implements Eq {
  a: f64;
  b: f32;
}

type Shape implements Eq =
  | { kind: "dot" }
  | { kind: "circle"; center: Pt; r: f64 }
  | { kind: "poly"; pts: Pt[]; color: Color };

type Tree implements Eq =
  | { kind: "leaf"; val: i32 }
  | { kind: "node"; left: Tree; right: Tree };

struct GenericBox<T extends Eq> implements Eq {
  label: string;
  item: T | null;
}

class Counter implements Eq<Counter> {
  n: i32;
  constructor(n: i32) { this.n = n; }
  equals(other: Counter): bool { return this.n === other.n; }
}

struct CustomEq implements Eq {
  id: i32;
  tag: string;
  equals(other: CustomEq): bool {
    return this.id === other.id;
  }
}

export function main(log: Log): void {
  // Nested struct + union + array field + enum
  const s1: Shape = { kind: "poly", pts: [{ x: 1, y: 2 }, { x: 3, y: 4 }], color: Color.Green };
  const s2: Shape = { kind: "poly", pts: [{ x: 1, y: 2 }, { x: 3, y: 4 }], color: Color.Green };
  const s3: Shape = { kind: "poly", pts: [{ x: 1, y: 2 }, { x: 3, y: 5 }], color: Color.Green };
  const s4: Shape = { kind: "dot" };
  const s5: Shape = { kind: "dot" };
  log.write(2, `shapes=${s1 === s2},${s1 !== s3},${s4 === s5},${s1 === s4}`);

  // Narrowed union variant compared against union
  if (s4.kind === "dot") {
    log.write(2, `narrow=${s4 === s5},${s4 !== s1}`);
  }

  // Float fields: IEEE semantics (NaN !== NaN, -0.0 === 0.0)
  const f1: FloatBox = { a: -0.0, b: -0.0f32 };
  const f2: FloatBox = { a: 0.0, b: 0.0f32 };
  const fNan1: FloatBox = { a: NAN, b: 1.0f32 };
  const fNan2: FloatBox = { a: 1.0, b: F32_NAN };
  const fInf1: FloatBox = { a: INF, b: 2.0f32 };
  const fInf2: FloatBox = { a: INF, b: 2.0f32 };
  log.write(2, `floats=${f1 === f2},${f1 !== f2},${fNan1 === fNan1},${fNan1 !== fNan1},${fNan2 === fNan2},${fInf1 === fInf2}`);

  // Recursive Tree & GenericBox with nullable
  const t1: Tree = { kind: "node", left: { kind: "leaf", val: 1 }, right: { kind: "node", left: { kind: "leaf", val: 2 }, right: { kind: "leaf", val: 3 } } };
  const t2: Tree = { kind: "node", left: { kind: "leaf", val: 1 }, right: { kind: "node", left: { kind: "leaf", val: 2 }, right: { kind: "leaf", val: 3 } } };
  const t3: Tree = { kind: "node", left: { kind: "leaf", val: 1 }, right: { kind: "node", left: { kind: "leaf", val: 2 }, right: { kind: "leaf", val: 9 } } };
  const gb1: GenericBox<Tree> = { label: "t", item: t1 };
  const gb2: GenericBox<Tree> = { label: "t", item: t2 };
  const gb3: GenericBox<Tree> = { label: "t", item: null };
  log.write(2, `tree=${t1 === t2},${t1 !== t3},${gb1 === gb2},${gb1 !== gb3},${gb3 === gb3}`);

  // Class identity vs manual equals; struct custom equals override
  const c1 = new Counter(5);
  const c2 = new Counter(5);
  const c1Ref = c1;
  const ce1: CustomEq = { id: 7, tag: "a" };
  const ce2: CustomEq = { id: 7, tag: "b" };
  log.write(2, `class_custom=${c1 === c2},${c1 === c1Ref},${c1.equals(c2)},${ce1 === ce2}`);

  // std/array equals and clone
  const arr1: Pt[] = [{ x: 1, y: 2 }, { x: 3, y: 4 }];
  const arr2 = clone(arr1);
  const eqBefore = equals(arr1, arr2);
  arr2[0] = { x: 99, y: 99 };
  const eqAfter = equals(arr1, arr2);
  const nanArr1: f64[] = [NAN, -0.0];
  const nanArr2: f64[] = [NAN, 0.0];
  log.write(2, `arr=${eqBefore},${eqAfter},${arr1[0].x},${equals(nanArr1, nanArr2)}`);
}
"#;
    run_log(
        src,
        &[
            "shapes=true,true,true,false",
            "narrow=true,true",
            "floats=true,false,false,true,false,true",
            "tree=true,true,true,true,true",
            "class_custom=false,true,true,true",
            "arr=true,false,1,true",
        ],
    );
}

#[test]
fn derived_hasheq_in_map_and_set_differential_against_rust_model() {
    let src = r#"
import { Map, Set, HashEq } from "std/collections";

struct Key implements HashEq {
  a: i32;
  b: string;
  flag: bool;
}

type Tag implements HashEq =
  | { kind: "empty" }
  | { kind: "pair"; k: Key; n: u8 };

const gMap: Map<Key, i32> = new Map<Key, i32>();
const gSet: Set<Tag> = new Set<Tag>();

function mkKey(id: i32): Key {
  return { a: id, b: `k${id}`, flag: (id & 1) === 0 };
}

function mkTag(id: i32): Tag {
  if ((id & 3) === 0) {
    return { kind: "empty" };
  }
  return { kind: "pair", k: mkKey(id), n: (id & 255).wrapping<u8>() };
}

@host export function m_set(id: i32, v: i32): void { gMap.set(mkKey(id), v); }
@host export function m_get(id: i32): i32 { return gMap.getOr(mkKey(id), -999999); }
@host export function m_has(id: i32): bool { return gMap.has(mkKey(id)); }
@host export function m_del(id: i32): bool { return gMap.remove(mkKey(id)); }
@host export function m_size(): i32 { return gMap.size(); }
@host export function m_clear(): void { gMap.clear(); }

@host export function s_add(id: i32): bool { return gSet.add(mkTag(id)); }
@host export function s_has(id: i32): bool { return gSet.has(mkTag(id)); }
@host export function s_del(id: i32): bool { return gSet.remove(mkTag(id)); }
@host export function s_size(): i32 { return gSet.size(); }
@host export function s_clear(): void { gSet.clear(); }
"#;
    let wasm = common::compile(src);
    let mut p = Prog::from_wasm_limits(
        wasm,
        Limits {
            fuel_per_call: 50_000_000,
            ..Limits::default()
        },
    );

    let mut seed = fuzz_seed::seed("d57_derived_hasheq_map_set", 0x517c_a9e2_0042_8811);
    let mut next_u64 = || -> u64 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };

    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    struct RKey(i32, String, bool);
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    enum RTag {
        Empty,
        Pair(RKey, u8),
    }
    let mk_rkey = |id: i32| RKey(id, format!("k{id}"), (id & 1) == 0);
    let mk_rtag = |id: i32| {
        if (id & 3) == 0 {
            RTag::Empty
        } else {
            RTag::Pair(mk_rkey(id), (id & 255) as u8)
        }
    };

    let mut rmap: HashMap<RKey, i32> = HashMap::new();
    let mut rset: std::collections::HashSet<RTag> = std::collections::HashSet::new();

    for step in 0..800 {
        let op = next_u64() % 100;
        let id = (next_u64() % 90) as i32 - 20;
        let v = (next_u64() % 10_000) as i32;
        if op < 45 {
            p.call("m_set", &[Value::I32(id), Value::I32(v)]);
            rmap.insert(mk_rkey(id), v);
            let added = p.call("s_add", &[Value::I32(id)])[0] == Value::I32(1);
            assert_eq!(added, rset.insert(mk_rtag(id)), "step {step}: s_add({id})");
        } else if op < 70 {
            let del = p.call("m_del", &[Value::I32(id)])[0] == Value::I32(1);
            assert_eq!(del, rmap.remove(&mk_rkey(id)).is_some(), "step {step}: m_del({id})");
            let sdel = p.call("s_del", &[Value::I32(id)])[0] == Value::I32(1);
            assert_eq!(sdel, rset.remove(&mk_rtag(id)), "step {step}: s_del({id})");
        } else if op < 97 {
            let got = p.call("m_get", &[Value::I32(id)])[0].clone();
            let want = Value::I32(rmap.get(&mk_rkey(id)).copied().unwrap_or(-999999));
            assert_eq!(got, want, "step {step}: m_get({id})");
            let has = p.call("m_has", &[Value::I32(id)])[0] == Value::I32(1);
            assert_eq!(has, rmap.contains_key(&mk_rkey(id)), "step {step}: m_has({id})");
            let shas = p.call("s_has", &[Value::I32(id)])[0] == Value::I32(1);
            assert_eq!(shas, rset.contains(&mk_rtag(id)), "step {step}: s_has({id})");
        } else {
            p.call("m_clear", &[]);
            rmap.clear();
            p.call("s_clear", &[]);
            rset.clear();
        }
        assert_eq!(p.call("m_size", &[]), vec![Value::I32(rmap.len() as i32)]);
        assert_eq!(p.call("s_size", &[]), vec![Value::I32(rset.len() as i32)]);
    }

    p.call("m_clear", &[]);
    p.call("s_clear", &[]);
    p.finish();
}

#[test]
fn differential_fuzz_derived_eq_matches_manual_field_by_field_and_rust_ref() {
    let src = r#"
enum Mode { Fast, Exact }

struct Inner implements Eq {
  code: i32;
  label: string;
  opt: i32 | null;
}

type Payload implements Eq =
  | { kind: "none" }
  | { kind: "pair"; a: Inner; b: Inner }
  | { kind: "list"; items: i32[] };

struct Packet implements Eq {
  mode: Mode;
  payload: Payload;
  score: f64;
  tags: string[];
}

function manualInner(a: Inner, b: Inner): bool {
  if (a.code !== b.code || a.label !== b.label) {
    return false;
  }
  const ao = a.opt;
  const bo = b.opt;
  if (ao === null && bo === null) {
    return true;
  }
  if (ao === null || bo === null) {
    return false;
  }
  return ao === bo;
}

function manualPayload(a: Payload, b: Payload): bool {
  switch (a.kind) {
    case "none":
      return b.kind === "none";
    case "pair":
      if (b.kind !== "pair") { return false; }
      return manualInner(a.a, b.a) && manualInner(a.b, b.b);
    case "list":
      if (b.kind !== "list") { return false; }
      if (a.items.length !== b.items.length) { return false; }
      for (const i of range(0, a.items.length)) {
        if (a.items[i] !== b.items[i]) { return false; }
      }
      return true;
  }
}

function manualPacket(a: Packet, b: Packet): bool {
  if (a.mode !== b.mode) { return false; }
  if (!manualPayload(a.payload, b.payload)) { return false; }
  if (a.score !== b.score) { return false; }
  if (a.tags.length !== b.tags.length) { return false; }
  for (const i of range(0, a.tags.length)) {
    if (a.tags[i] !== b.tags[i]) { return false; }
  }
  return true;
}

function buildPacket(kind: i32, c1: i32, c2: i32, opt1: i32, optHas: bool, scoreMode: i32, nItems: i32, lastItem: i32, tagSuffix: i32): Packet {
  const mode = (kind & 1) === 0 ? Mode.Fast : Mode.Exact;
  const o1: i32 | null = optHas ? opt1 : null;
  const in1: Inner = { code: c1, label: `L${c1}`, opt: o1 };
  const in2: Inner = { code: c2, label: `L${c2}`, opt: null };
  let payload: Payload = { kind: "none" };
  const pk = kind % 3;
  if (pk === 1) {
    payload = { kind: "pair", a: in1, b: in2 };
  } else if (pk === 2) {
    const items: i32[] = [];
    for (const i of range(0, nItems)) {
      items.push(i === nItems - 1 ? lastItem : i);
    }
    payload = { kind: "list", items: items };
  }
  let score = 0.0;
  if (scoreMode === 1) { score = -0.0; }
  else if (scoreMode === 2) { score = 0.0 / 0.0; }
  else if (scoreMode === 3) { score = 42.5; }
  const tags: string[] = ["t0", `t${tagSuffix}`];
  return { mode: mode, payload: payload, score: score, tags: tags };
}

@host export function check_pair(
  kA: i32, c1A: i32, c2A: i32, o1A: i32, ohA: bool, smA: i32, nA: i32, lA: i32, tsA: i32,
  kB: i32, c1B: i32, c2B: i32, o1B: i32, ohB: bool, smB: i32, nB: i32, lB: i32, tsB: i32
): i32 {
  const a = buildPacket(kA, c1A, c2A, o1A, ohA, smA, nA, lA, tsA);
  const b = buildPacket(kB, c1B, c2B, o1B, ohB, smB, nB, lB, tsB);
  const dEq = a === b;
  const dNe = a !== b;
  const dMethod = a.equals(b);
  const mEq = manualPacket(a, b);
  if (dEq !== mEq || dMethod !== mEq || dNe === mEq) {
    return -1;
  }
  return dEq ? 1 : 0;
}
"#;
    let wasm = common::compile(src);
    let mut p = Prog::from_wasm_limits(
        wasm,
        Limits {
            fuel_per_call: 50_000_000,
            ..Limits::default()
        },
    );

    #[derive(Clone, PartialEq)]
    struct RInner(i32, String, Option<i32>);
    #[derive(Clone, PartialEq)]
    enum RPayload {
        None,
        Pair(RInner, RInner),
        List(Vec<i32>),
    }
    #[derive(Clone, PartialEq)]
    struct RPacket {
        mode: i32,
        payload: RPayload,
        score: f64,
        tags: Vec<String>,
    }
    fn build_ref(spec: (i32, i32, i32, i32, bool, i32, i32, i32, i32)) -> RPacket {
        let (kind, c1, c2, opt1, opt_has, score_mode, n_items, last_item, tag_suffix) = spec;
        let mode = kind & 1;
        let o1 = if opt_has { Some(opt1) } else { None };
        let in1 = RInner(c1, format!("L{c1}"), o1);
        let in2 = RInner(c2, format!("L{c2}"), None);
        let payload = match kind % 3 {
            1 => RPayload::Pair(in1, in2),
            2 => {
                let mut items = Vec::with_capacity(n_items as usize);
                for i in 0..n_items {
                    items.push(if i == n_items - 1 { last_item } else { i });
                }
                RPayload::List(items)
            }
            _ => RPayload::None,
        };
        let score = match score_mode {
            1 => -0.0,
            2 => f64::NAN,
            3 => 42.5,
            _ => 0.0,
        };
        RPacket {
            mode,
            payload,
            score,
            tags: vec!["t0".to_string(), format!("t{tag_suffix}")],
        }
    }

    let mut seed = fuzz_seed::seed("d57_diff_fuzz_eq", 0x1234_5678_9abc_def0);
    let mut next_u64 = || -> u64 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };

    for step in 0..250 {
        let mut gen = || {
            (
                (next_u64() % 6) as i32,
                (next_u64() % 3) as i32,
                (next_u64() % 3) as i32,
                (next_u64() % 3) as i32,
                (next_u64() % 2) == 0,
                (next_u64() % 4) as i32,
                (next_u64() % 5) as i32,
                (next_u64() % 4) as i32,
                (next_u64() % 2) as i32,
            )
        };
        let a = gen();
        // ~40% exact clone (to test matching complex structures & NaN reflexivity)
        let b = if step % 5 < 2 { a } else { gen() };
        let res = p.call(
            "check_pair",
            &[
                Value::I32(a.0),
                Value::I32(a.1),
                Value::I32(a.2),
                Value::I32(a.3),
                Value::I32(i32::from(a.4)),
                Value::I32(a.5),
                Value::I32(a.6),
                Value::I32(a.7),
                Value::I32(a.8),
                Value::I32(b.0),
                Value::I32(b.1),
                Value::I32(b.2),
                Value::I32(b.3),
                Value::I32(i32::from(b.4)),
                Value::I32(b.5),
                Value::I32(b.6),
                Value::I32(b.7),
                Value::I32(b.8),
            ],
        );
        let ra = build_ref(a);
        let rb = build_ref(b);
        let want = i32::from(ra == rb);
        assert_eq!(res, vec![Value::I32(want)], "step {step}: derived eq != manual or Rust ref");
    }
    p.finish();
}

#[test]
fn fuel_linearity_on_derived_struct_and_tree_equality() {
    let src = r#"
struct VecBox implements Eq {
  xs: i32[];
}

type Tree implements Eq =
  | { kind: "leaf"; v: i32 }
  | { kind: "node"; left: Tree; right: Tree };

let gA: VecBox = { xs: [] };
let gB: VecBox = { xs: [] };
let gT1: Tree = { kind: "leaf", v: 0 };
let gT2: Tree = { kind: "leaf", v: 0 };

@host export function prep_vecs(n: i32, mismatch_first: bool): void {
  const a: i32[] = [];
  const b: i32[] = [];
  for (const i of range(0, n)) {
    a.push(i);
    b.push((mismatch_first && i === 0) ? -1 : i);
  }
  gA = { xs: a };
  gB = { xs: b };
}

@host export function cmp_vecs(): bool {
  return gA === gB;
}

@host export function prep_trees(depth: i32): void {
  let t1: Tree = { kind: "leaf", v: 42 };
  let t2: Tree = { kind: "leaf", v: 42 };
  for (const i of range(0, depth)) {
    t1 = { kind: "node", left: { kind: "leaf", v: i }, right: t1 };
    t2 = { kind: "node", left: { kind: "leaf", v: i }, right: t2 };
  }
  gT1 = t1;
  gT2 = t2;
}

@host export function cmp_trees(): bool {
  return gT1 === gT2;
}
"#;
    let wasm = common::compile(src);
    let mut p = Prog::from_wasm_limits(
        wasm,
        Limits {
            fuel_per_call: 50_000_000,
            ..Limits::default()
        },
    );

    let mut vec_fuels = Vec::new();
    for &n in &[200i32, 400, 800, 1600] {
        p.call("prep_vecs", &[Value::I32(n), Value::I32(0)]);
        let res = p.call("cmp_vecs", &[]);
        assert_eq!(res, vec![Value::I32(1)]);
        vec_fuels.push((n, p.rt.last_fuel_used()));
    }
    // Fuel for equal array fields grows linearly: 8x size => <= 9x fuel
    assert!(
        vec_fuels[3].1 <= vec_fuels[0].1 * 9,
        "array eq fuel not linear: {vec_fuels:?}"
    );
    // Early exit on mismatch at index 0 stays O(1)
    p.call("prep_vecs", &[Value::I32(1600), Value::I32(1)]);
    let res_ne = p.call("cmp_vecs", &[]);
    assert_eq!(res_ne, vec![Value::I32(0)]);
    let early_fuel = p.rt.last_fuel_used();
    assert!(
        early_fuel * 10 < vec_fuels[3].1,
        "mismatch at index 0 did not short-circuit: early={early_fuel}, full={}",
        vec_fuels[3].1
    );

    let mut tree_fuels = Vec::new();
    for &depth in &[50i32, 100, 200, 400] {
        p.call("prep_trees", &[Value::I32(depth)]);
        // The first calls after `prep_trees` also pay a share of the deferred destruction of the
        // previous, smaller tree (the bounded drain of their `release` calls works through it): the
        // work is the same whatever the optimiser does, but its attribution to one call depends on
        // how many `release` calls that call makes. Measure the steady state: call until the fuel
        // of two consecutive calls is equal.
        let mut last = u64::MAX;
        for _ in 0..64 {
            let res = p.call("cmp_trees", &[]);
            assert_eq!(res, vec![Value::I32(1)]);
            let f = p.rt.last_fuel_used();
            if f == last {
                break;
            }
            last = f;
        }
        tree_fuels.push((depth, p.rt.last_fuel_used()));
    }
    // Fuel for recursive Tree equality grows linearly with depth (8x depth => <= 9x fuel)
    assert!(
        tree_fuels[3].1 <= tree_fuels[0].1 * 9,
        "tree eq fuel not linear: {tree_fuels:?}"
    );
    p.finish();
}
