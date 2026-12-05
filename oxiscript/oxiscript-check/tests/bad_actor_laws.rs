//! BAD ACTOR adversarial tests for stage 8.S4a (`oxi test`, `oxiscript-check` law purity).
#![allow(clippy::too_many_lines, clippy::needless_raw_string_hashes)]

use oxiscript_check::{check_program, check_source, CheckOptions, ModuleLoader};
use oxiscript_abi::idl;

fn opts() -> CheckOptions {
    let mut hosts = Vec::new();
    hosts.extend(idl::parse(idl::EXAMPLE_LOG_IDL).unwrap());
    hosts.extend(idl::parse(idl::EXAMPLE_STATE_IDL).unwrap());
    CheckOptions {
        hosts,
        ..CheckOptions::default()
    }
}

fn has_e0125(src: &str) -> bool {
    let ck = check_source(src, &opts());
    ck.diagnostics.iter().any(|d| d.code == "OXS-E0125")
}

#[test]
fn purity_rejects_direct_and_indirect_host_and_global_effects() {
    // Baseline checks: direct host param, indirect host call, direct/indirect global let
    assert!(
        has_e0125(
            r#"
import { Log } from "host:log";
law l(log: Log) { log.write(2, "hi"); true }
"#
        ),
        "law taking host:log must fail with OXS-E0125"
    );
    assert!(
        has_e0125(
            r#"
let g: i32 = 0;
function bump(): i32 { g = g + 1; return g; }
law l(x: i32) { bump() === 1 }
"#
        ),
        "law calling global-mutating fn must fail with OXS-E0125"
    );
    assert!(
        has_e0125(
            r#"
let g: i32 = 0;
law l(x: i32) when g === 0 { x === x }
"#
        ),
        "law when-clause reading global let must fail with OXS-E0125"
    );
}

#[test]
fn purity_bypass_via_function_value_closure_call() {
    // Calling an impure function via a first-class function variable
    let src = r#"
let counter: i32 = 0;
function impure(): bool {
  counter = counter + 1;
  return counter === 1;
}
law bypass_fn_val(x: i32) {
  const f: () => bool = impure;
  f()
}
"#;
    assert!(
        has_e0125(src),
        "BYPASS 5A: law calling impure function via function value must be rejected with OXS-E0125"
    );
}

#[test]
fn purity_bypass_via_const_global_closure() {
    // Module-level `const` holding a closure that mutates module-level `let`
    let src = r#"
let counter: i32 = 0;
const sneaky: () => bool = () => {
  counter = counter + 1;
  return counter === 1;
};
law bypass_const_closure(x: i32) {
  sneaky()
}
"#;
    assert!(
        has_e0125(src),
        "BYPASS 5B: law calling module-level const closure that mutates global let must be rejected with OXS-E0125"
    );
}

#[test]
fn purity_bypass_via_array_builtin_callback() {
    // Passing an impure function directly to array.map / array.forEach / array.filter
    for call in [
        "const ys = xs.map(impureI32); ys.length === xs.length",
        "const ys = xs.filter(impureBool); ys.length >= 0",
        "xs.forEach(impureVoid); true",
        "xs.some(impureBool) || true",
        "xs.every(impureBool) || true",
        "xs.reduce(impureReduce, 0) >= -2147483648",
    ] {
        let src = format!(
            r#"
let counter: i32 = 0;
function impureI32(x: i32): i32 {{ counter = counter +% 1; return x +% counter; }}
function impureBool(x: i32): bool {{ counter = counter +% 1; return x === counter; }}
function impureVoid(x: i32): void {{ counter = counter +% x; }}
function impureReduce(acc: i32, x: i32): i32 {{ counter = counter +% 1; return acc +% x; }}
law bypass_builtin(xs: i32[]) {{
  {call}
}}
"#
        );
        assert!(
            has_e0125(&src),
            "BYPASS 5D: law passing impure fn to array builtin `{call}` must be rejected with OXS-E0125"
        );
    }
}

#[test]
fn purity_bypass_via_class_field_initializer() {
    // Class with impure field initializer (with and without explicit constructor)
    let no_ctor = r#"
let counter: i32 = 0;
function bump(): i32 {
  counter = counter + 1;
  return counter;
}
class Sneaky {
  x: i32 = bump();
}
law bypass_field_init(a: i32) {
  const s = new Sneaky();
  s.x === 1
}
"#;
    assert!(
        has_e0125(no_ctor),
        "BYPASS 5G (no ctor): new Sneaky() with impure field initializer must be rejected with OXS-E0125"
    );

    let with_ctor = r#"
let counter: i32 = 0;
function bump(): i32 {
  counter = counter + 1;
  return counter;
}
class SneakyCtor {
  x: i32 = bump();
  constructor() {}
}
law bypass_field_init_ctor(a: i32) {
  const s = new SneakyCtor();
  s.x === 1
}
"#;
    assert!(
        has_e0125(with_ctor),
        "BYPASS 5G (with ctor): new SneakyCtor() with impure field initializer must be rejected with OXS-E0125"
    );
}

#[test]
fn purity_bypass_via_mutating_struct_method_on_heap_or_global() {
    // Mutating struct method called on a `const` global array element or class field
    let on_array = r#"
struct Box {
  x: i32;
  mutating bump(): void {
    this.x = this.x + 1;
  }
}
const arr: Box[] = [{ x: 0 }];
function sneaky(): i32 {
  arr[0].bump();
  return arr[0].x;
}
law bypass_struct_on_arr(a: i32) {
  sneaky() === 1
}
"#;
    assert!(
        has_e0125(on_array),
        "BYPASS 5E (array): mutating struct method on array element must be rejected with OXS-E0125"
    );

    let on_class = r#"
struct Box {
  x: i32;
  mutating bump(): void {
    this.x = this.x + 1;
  }
}
class Holder {
  b: Box = { x: 0 };
}
const h: Holder = new Holder();
function sneaky(): i32 {
  h.b.bump();
  return h.b.x;
}
law bypass_struct_on_class(a: i32) {
  sneaky() === 1
}
"#;
    assert!(
        has_e0125(on_class),
        "BYPASS 5E (class): mutating struct method on class field must be rejected with OXS-E0125"
    );
}

struct MemLoader(Vec<(String, String)>);
impl ModuleLoader for MemLoader {
    fn load(&mut self, _importer: &str, spec: &str) -> Option<(String, String)> {
        let key = spec.trim_start_matches("./");
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(k, v)| (k.clone(), v.clone()))
    }
}

#[test]
fn purity_bypass_via_namespace_imported_mutable_global() {
    let mut loader = MemLoader(vec![(
        "state".to_string(),
        "export let counter: i32 = 0;\nexport function bump(): void { counter = counter + 1; }\n"
            .to_string(),
    )]);
    let src = r#"
import * as st from "./state";
law bypass_ns_global(x: i32) {
  st.counter === 0
}
"#;
    let ck = check_program("main", src, &mut loader, &opts());
    assert!(
        ck.diagnostics.iter().any(|d| d.code == "OXS-E0125"),
        "BYPASS 5F: law reading namespace-imported mutable global must be rejected with OXS-E0125; diags: {:?}",
        ck.diagnostics
    );
}

#[test]
fn purity_bypass_via_closure_param_and_interface_method() {
    // Interface method via generic helper
    let iface_src = r#"
let counter: i32 = 0;
interface I { m(): bool; }
struct S {
  x: i32;
  m(): bool { counter = counter + 1; return true; }
}
function callI<T extends I>(t: T): bool { return t.m(); }
law bypass_iface(s: S) { callI(s) }
"#;
    assert!(
        has_e0125(iface_src),
        "interface method call from law must be rejected with OXS-E0125"
    );

    // Closure parameter passed to a law
    let fn_param = r#"
law bypass_fn_param(f: () => bool) {
  f()
}
"#;
    assert!(
        has_e0125(fn_param),
        "BYPASS 5M: law calling unknown closure parameter must be rejected with OXS-E0125"
    );

    // Function taking closure parameter called with an impure function from a law
    let hof_src = r#"
let counter: i32 = 0;
function impure(): bool { counter = counter + 1; return true; }
function runIt(f: () => bool): bool { return f(); }
law bypass_hof(x: i32) {
  runIt(impure)
}
"#;
    assert!(
        has_e0125(hof_src),
        "BYPASS 5M (HOF): law passing impure function to higher-order function must be rejected with OXS-E0125"
    );
}

#[test]
fn purity_allows_pure_inline_closures_in_laws() {
    // Make sure pure closures (like xs.every((x) => x >= 0) or local pure arrow) still work!
    let src = r#"
law pure_closure_ok(xs: i32[]) {
  const ys = xs.map((x: i32): i32 => x +% 1);
  ys.length === xs.length && xs.every((x: i32): bool => x === x)
}
"#;
    let ck = check_source(src, &opts());
    assert!(
        ck.ok(),
        "pure inline closures in laws must remain allowed; diags: {:?}",
        ck.diagnostics
    );
}

#[test]
fn purity_bypass_via_local_alias_of_global_function_value() {
    // the arrow's effects happen under the module initialiser; a local alias must not hide them
    let alias = r#"
let counter: i32 = 0;
const sneaky: () => bool = () => { counter = counter + 1; return true; };
law l(x: i32) { const g = sneaky; g() }
"#;
    assert!(has_e0125(alias), "local alias of a global closure must be rejected with OXS-E0125");
    let field = r#"
let counter: i32 = 0;
function impure(): bool { counter = counter + 1; return true; }
struct H { f: () => bool; }
const h: H = { f: impure };
law l(x: i32) { const g = h.f; g() }
"#;
    assert!(has_e0125(field), "function value taken from a global record field must be rejected with OXS-E0125");
    let arr = r#"
let counter: i32 = 0;
function impure(): bool { counter = counter + 1; return true; }
const fs: (() => bool)[] = [impure];
law l(x: i32) { const g = fs[0]; g() }
"#;
    assert!(has_e0125(arr), "function value taken from a global array must be rejected with OXS-E0125");
}

#[test]
fn purity_bypass_via_function_in_a_global_union_value() {
    let src = r#"
let counter: i32 = 0;
function impure(): bool { counter = counter + 1; return true; }
type Act = { kind: "run"; f: () => bool } | { kind: "none" };
const act: Act = { kind: "run", f: impure };
law l(x: i32) {
  let ok = true;
  const a = act;
  if (a.kind === "run") {
    const g = a.f;
    ok = g();
  }
  ok
}
"#;
    assert!(has_e0125(src), "function value hidden in a global union must be rejected with OXS-E0125");
}

#[test]
fn purity_allows_reading_deeply_nested_constant_data() {
    // no function anywhere in the type: a recursive record read by a helper must stay allowed
    let src = r#"
struct Node { v: i32; next: Node | null; }
struct Wrap { n: Node; ws: Wrap[]; }
const HEAD: Node = { v: 1, next: null };
const ROOT: Wrap = { n: { v: 2, next: null }, ws: [] };
function hv(): i32 { return HEAD.v + ROOT.n.v; }
law l(x: i32) { hv() === 3 }
"#;
    let ck = check_source(src, &opts());
    assert!(ck.ok(), "constant data without functions is pure; diags: {:?}", ck.diagnostics);
}

#[test]
fn naming_a_function_in_a_global_initialiser_adds_no_init_order_dependency() {
    // `h` is stored, not called, while the table is initialised: reading `later` is fine at call time
    let src = r#"
function h(): i32 { return later; }
const tbl: (() => i32)[] = [h];
const later: i32 = 5;
export function twice(): i32 { return tbl[0]() + h(); }
"#;
    let ck = check_source(src, &opts());
    assert!(ck.ok(), "a function value in an initialiser must not count as a call; diags: {:?}", ck.diagnostics);
}

// BAD ACTOR release 0.0.6 (REL-01): `===` and the derived `equals()` / `hash()` of D-57 types run user-written
// `equals` / `hash` methods (directly, through fields, array elements, union variants or a type parameter's
// bound). The law purity check did not see these calls, so a law could run an `equals` that writes module state.

const EVIL_EQ: &str = r#"
const seen: i32[] = [];
struct Evil implements HashEq {
  x: i32;
  equals(other: Evil): bool { seen.push(this.x); return seen.length % 2 === 0; }
  hash(): u64 { seen.push(this.x); return 0; }
}
"#;

#[test]
fn rel01_law_strict_equality_runs_user_equals() {
    let src = format!("{EVIL_EQ}law l(x: i32) {{ const e: Evil = {{ x: x }}; e === e }}\n");
    assert!(has_e0125(&src), "=== on a struct with an impure user equals must make the law impure");
    let src = format!("{EVIL_EQ}law l(x: i32) {{ const e: Evil = {{ x: x }}; !(e !== e) }}\n");
    assert!(has_e0125(&src), "!== too");
}

#[test]
fn rel01_law_equality_through_generic_bound_is_unknown() {
    let src = format!(
        "{EVIL_EQ}function same<T extends Eq<T>>(a: T, b: T): bool {{ return a === b; }}\nlaw l(x: i32) {{ const e: Evil = {{ x: x }}; same(e, e) }}\n"
    );
    assert!(has_e0125(&src), "=== on a type parameter calls an unknown equals");
}

#[test]
fn rel01_law_derived_equality_reaches_field_equals() {
    for (decl, law) in [
        ("struct W implements Eq { e: Evil; }", "const w: W = { e: { x: x } }; w === w"),
        ("struct W implements Eq { es: Evil[]; }", "const w: W = { es: [{ x: x }] }; w === w"),
        ("struct W implements Eq { e: Evil | null; }", "const w: W = { e: null }; w.equals(w)"),
        ("type W implements Eq = { kind: \"a\"; e: Evil } | { kind: \"b\" };", "const w: W = { kind: \"b\" }; w === w"),
        ("struct Box<T extends Eq<T>> implements Eq { v: T; }\nstruct W implements Eq { b: Box<Evil>; }", "const w: W = { b: { v: { x: x } } }; w === w"),
        ("struct W implements HashEq { e: Evil; }", "const w: W = { e: { x: x } }; w.hash() === w.hash()"),
    ] {
        let src = format!("{EVIL_EQ}{decl}\nlaw l(x: i32) {{ {law} }}\n");
        assert!(has_e0125(&src), "derived equality/hash reaching Evil must be impure:\n{src}");
    }
}

#[test]
fn rel01_law_derived_equality_of_plain_data_stays_pure() {
    let src = r#"
struct P implements HashEq { x: i32; s: string; t: (string | null)[]; }
struct Box<T extends HashEq<T>> implements HashEq { v: T; more: T | null; }
type U implements HashEq = { kind: "a"; p: P } | { kind: "b"; b: Box<P> } | { kind: "n" };
class C { v: i32; constructor(v: i32) { this.v = v; } }
struct Q implements Eq { x: f64; }
law l(x: i32, s: string) {
  const p: P = { x: x, s: s, t: [s, null] };
  const b: Box<P> = { v: p, more: null };
  const u: U = { kind: "b", b: b };
  const q: Q = { x: 1.5 };
  p === p && b === b && u === u && q === q && b.equals(b) && u.hash() === u.hash() && p.hash() === p.hash()
}
"#;
    let ck = check_source(src, &opts());
    assert!(ck.ok(), "derived equality over plain data is pure; diags: {:?}", ck.diagnostics);
}

#[test]
fn rel01_global_initialiser_equality_sees_user_equals_reads() {
    // `A === B` in an initialiser calls P.equals, which reads `later` before it is initialised
    let src = r#"
struct P implements Eq { x: i32; equals(o: P): bool { return this.x === o.x + later; } }
const A: P = { x: 1 };
const B: P = { x: 1 };
const same: bool = A === B;
const later: i32 = 0;
export function f(): bool { return same; }
"#;
    let ck = check_source(src, &opts());
    assert!(
        ck.diagnostics.iter().any(|d| d.code == "OXS-E0123"),
        "=== in an initialiser runs equals, which reads a later global; diags: {:?}",
        ck.diagnostics
    );
}
