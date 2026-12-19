//! BAD ACTOR, 8.S5 round R2 (language fixes from R1): attacks on `array.const`, any-integer array indexes, the
//! BA-4 null-narrowed comparison, BA-5 and the `uninit` placeholder. Every program here passes `oxi check` and must
//! lower and run with the checked meaning, without leaks (`run_log` also compares the Stub runtime).
#![allow(clippy::pedantic, clippy::nursery, dead_code)]
mod common;
use common::*;

#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

fn zeros(n: usize, z: &str) -> String {
    vec![z; n].join(", ")
}

/// `array.const` gives a fresh array on every evaluation (no aliasing between calls, loop iterations, two equal
/// literals in one function sharing one blob, or two element types sharing one blob), and edge values of every
/// width survive the data segment.
#[test]
fn array_const_fresh_and_edge_values() {
    let z = zeros(31, "0");
    let src = format!(
        r#"
import {{ Log }} from "host:log";
import {{ bitsOf, bitsOfF32 }} from "std/math";
function mk(): i32[] {{ return [1, {z}]; }}
function mkb(): bool[] {{ return [true, {fz}]; }}
function mk64(): i64[] {{ return [-9223372036854775808, 9223372036854775807, {z}]; }}
function mku(): u64[] {{ return [18446744073709551615, 9223372036854775808, {z}]; }}
function mkf(): f64[] {{ return [-0.0, 5e-324, -5e-324, 1e308, -1, 0, {pt}]; }}
function mkf32(): f32[] {{ return [-0.0f32, 1e-45f32, 0.1f32, 16777216, -16777216, {z30}]; }}
function mk8(): i8[] {{ return [-128, 127, -1, {z}]; }}
function mk16(): u16[] {{ return [65535, 0, {z}]; }}
export function main(log: Log): void {{
  const a = mk();
  const b = mk();
  a[0] = 42;
  a.push(5);
  log.write(2, `${{a[0]}} ${{b[0]}} ${{a.length}} ${{b.length}} ${{mk()[0]}}`);
  for (let i = 0; i < 3; i++) {{ const c = mk(); c[0] = c[0] + i; log.write(2, `${{c[0]}}`); }}
  const x1: i32[] = [1, {z}];
  const x2: i32[] = [1, {z}];
  const x3: u32[] = [1, {z}];
  x1[0] = 9;
  x3[0] = 3;
  log.write(2, `${{x1[0]}} ${{x2[0]}} ${{x3[0]}}`);
  const bb = mkb(); log.write(2, `${{bb[0]}} ${{bb[1]}} ${{bb.length}}`);
  const x = mk64(); log.write(2, `${{x[0]}} ${{x[1]}}`);
  const u = mku(); log.write(2, `${{u[0]}} ${{u[1]}}`);
  const f = mkf(); log.write(2, `${{bitsOf(f[0])}} ${{bitsOf(f[1])}} ${{bitsOf(f[2])}} ${{bitsOf(f[3])}} ${{bitsOf(f[4])}} ${{bitsOf(f[6])}}`);
  const g = mkf32(); log.write(2, `${{bitsOfF32(g[0])}} ${{bitsOfF32(g[1])}} ${{bitsOfF32(g[2])}} ${{bitsOfF32(g[3])}} ${{bitsOfF32(g[4])}}`);
  const h = mk8(); log.write(2, `${{h[0]}} ${{h[1]}} ${{h[2]}}`);
  const k = mk16(); log.write(2, `${{k[0]}}`);
}}
"#,
        fz = zeros(31, "false"),
        pt = zeros(30, "0.1"),
        z30 = zeros(30, "0"),
    );
    let f64b = |v: f64| v.to_bits().to_string();
    let f32b = |v: f32| v.to_bits().to_string();
    run_log(
        &src,
        &[
            "42 1 33 32 1",
            "1",
            "2",
            "3",
            "9 1 3",
            "true false 32",
            "-9223372036854775808 9223372036854775807",
            "18446744073709551615 9223372036854775808",
            &format!("{} {} {} {} {} {}", f64b(-0.0), f64b(5e-324), f64b(-5e-324), f64b(1e308), f64b(-1.0), f64b(0.1)),
            &format!("{} {} {} {} {}", f32b(-0.0), f32b(1e-45), f32b(0.1), f32b(16777216.0), f32b(-16777216.0)),
            "-128 127 -1",
            "65535",
        ],
    );
}

#[derive(Clone, Copy)]
enum El {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    Bool,
}

impl El {
    fn name(self) -> &'static str {
        match self {
            El::I8 => "i8",
            El::U8 => "u8",
            El::I16 => "i16",
            El::U16 => "u16",
            El::I32 => "i32",
            El::U32 => "u32",
            El::I64 => "i64",
            El::U64 => "u64",
            El::F32 => "f32",
            El::F64 => "f64",
            El::Bool => "bool",
        }
    }
    /// The element in source form and its expected text in the log (floats as their bits).
    fn gen(self, r: &mut u64) -> (String, String) {
        let mut next = || {
            *r ^= *r << 13;
            *r ^= *r >> 7;
            *r ^= *r << 17;
            *r
        };
        let x = next();
        let pick = next() % 8;
        let int = |lo: i128, hi: i128| -> i128 {
            match pick {
                0 => lo,
                1 => hi,
                2 => 0,
                3 => (-1i128).max(lo),
                _ => lo + (x as i128).rem_euclid(hi - lo + 1),
            }
        };
        let show_int = |v: i128| (v.to_string(), v.to_string());
        match self {
            El::I8 => show_int(int(-128, 127)),
            El::U8 => show_int(int(0, 255)),
            El::I16 => show_int(int(-32768, 32767)),
            El::U16 => show_int(int(0, 65535)),
            El::I32 => show_int(int(i32::MIN as i128, i32::MAX as i128)),
            El::U32 => show_int(int(0, u32::MAX as i128)),
            El::I64 => show_int(int(i64::MIN as i128, i64::MAX as i128)),
            El::U64 => show_int(int(0, u64::MAX as i128)),
            El::Bool => {
                let b = x & 1 == 1;
                (b.to_string(), b.to_string())
            }
            El::F64 => {
                let v = match pick {
                    0 => -0.0,
                    1 => f64::MIN_POSITIVE / 8.0,
                    2 => f64::MAX,
                    3 => -((x % 1000) as f64),
                    _ => f64::from_bits(x) % 1e10,
                };
                let v = if v.is_finite() { v } else { 1.5 };
                if pick == 3 {
                    // a negated integer literal in a float array (`-0` is -0.0, as in the element path)
                    (format!("-{}", x % 1000), v.to_bits().to_string())
                } else {
                    (format!("{v:e}"), v.to_bits().to_string())
                }
            }
            El::F32 => {
                let v = match pick {
                    0 => -0.0f32,
                    1 => f32::from_bits(1),
                    2 => f32::MAX,
                    3 => -((x % 1000) as f32),
                    _ => f32::from_bits(x as u32) % 1e10,
                };
                let v = if v.is_finite() { v } else { 2.5 };
                if pick == 3 {
                    (format!("-{}", x % 1000), v.to_bits().to_string())
                } else {
                    (format!("{v:e}f32"), v.to_bits().to_string())
                }
            }
        }
    }
}

/// Differential: a literal of >= 32 constants (`array.const`) against the same elements written as two literals
/// below the threshold and joined with `concat` (the element-by-element path), per element, floats by their bits.
#[test]
fn fuzz_array_const_against_element_path() {
    let mut r = fuzz_seed::seed("fuzz_array_const_against_element_path", 0xA77A_C0B5) | 1;
    let kinds = [El::I8, El::U8, El::I16, El::U16, El::I32, El::U32, El::I64, El::U64, El::F32, El::F64, El::Bool];
    let mut src = String::from("import { Log } from \"host:log\";\nimport { bitsOf, bitsOfF32 } from \"std/math\";\n");
    let mut body = String::new();
    let mut want: Vec<String> = Vec::new();
    for (k, el) in kinds.iter().enumerate() {
        r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) | 1;
        let n = 32 + (r % 40) as usize;
        let els: Vec<(String, String)> = (0..n).map(|_| el.gen(&mut r)).collect();
        let all = els.iter().map(|e| e.0.clone()).collect::<Vec<_>>().join(", ");
        let half = n / 2;
        let a = els[..half].iter().map(|e| e.0.clone()).collect::<Vec<_>>().join(", ");
        let b = els[half..].iter().map(|e| e.0.clone()).collect::<Vec<_>>().join(", ");
        let t = el.name();
        let show = match el {
            El::F64 => "bitsOf(x[i])",
            El::F32 => "bitsOfF32(x[i])",
            _ => "x[i]",
        };
        let same = match el {
            El::F64 => "bitsOf(x[i]) === bitsOf(y[i])",
            El::F32 => "bitsOfF32(x[i]) === bitsOfF32(y[i])",
            _ => "x[i] === y[i]",
        };
        src.push_str(&format!(
            "function big{k}(): {t}[] {{ return [{all}]; }}\nfunction small{k}(): {t}[] {{ const p: {t}[] = [{a}]; const q: {t}[] = [{b}]; return p.concat(q); }}\n"
        ));
        body.push_str(&format!(
            "  {{ const x = big{k}(); const y = small{k}(); let same = x.length === y.length; for (let i = 0; i < x.length; i++) {{ log.write(2, `{t} ${{{show}}}`); if (!({same})) {{ same = false; }} }} log.write(2, `{t} ${{same}}`); }}\n"
        ));
        // one line per element (a log line has a length limit), then the element-wise comparison
        for e in &els {
            want.push(format!("{t} {}", e.1));
        }
        want.push(format!("{t} true"));
    }
    src.push_str(&format!("export function main(log: Log): void {{\n{body}}}\n"));
    let out = compile_full(&src);
    let ir = oxiscript_ir::print_module(&out.module);
    assert!(ir.matches("array.const").count() >= kinds.len(), "every big literal must take array.const:\n{ir}");
    let w: Vec<&str> = want.iter().map(String::as_str).collect();
    run_log(&src, &w);
}

/// A literal of managed elements or with one non-constant element never takes
/// `array.const`; negated and parenthesised literals do. All produce the right array.
#[test]
fn array_const_only_for_all_constant_scalars() {
    let z = zeros(40, "1");
    let src = format!(
        r#"
import {{ Log }} from "host:log";
function strs(): string[] {{ return [{s}]; }}
function mixed(n: i32): i32[] {{ return [n, {z}]; }}
function neg(): i32[] {{ return [-(1), - 2, {z}]; }}
export function main(log: Log): void {{
  log.write(2, `${{strs().length}} ${{strs()[39]}} ${{mixed(7)[0]}} ${{mixed(8)[0]}} ${{neg()[0]}} ${{neg()[1]}}`);
}}
"#,
        s = zeros(40, "\"q\"")
    );
    let out = compile_full_noinline(&src);
    let ir = oxiscript_ir::print_module(&out.module);
    // only `neg` is all constants (a parenthesised literal and `- 2` are negated literals)
    assert_eq!(ir.matches("= array.const").count(), 1, "{ir}");
    run_log(&src, &["40 q 7 8 -1 -2"]);
}

/// An index with side effects: array, index and value are evaluated once each, left to right, also for compound
/// assignment and `?.[]`; 64-bit indexes around the i32 boundary trap instead of wrapping.
#[test]
fn index_evaluation_order_and_boundaries() {
    let src = r#"
import { Log } from "host:log";
class Tr { s: string = ""; }
function ix(t: Tr, tag: string, v: i64): i64 { t.s = t.s + tag; return v; }
function ux(t: Tr, tag: string, v: u8): u8 { t.s = t.s + tag; return v; }
function ar(t: Tr, a: i32[]): i32[] { t.s = t.s + "A"; return a; }
function opt(t: Tr, a: i32[]): i32[] | null { t.s = t.s + "O"; return a; }
function val(t: Tr, v: i32): i32 { t.s = t.s + "V"; return v; }
export function main(log: Log): void {
  const t = new Tr();
  const a: i32[] = [10, 20, 30];
  ar(t, a)[ix(t, "i", 1)] = val(t, 7);
  ar(t, a)[ux(t, "u", 2)] += val(t, 5);
  const r = opt(t, a)?.[ix(t, "j", 0)] ?? -1;
  log.write(2, `${t.s} ${a[0]} ${a[1]} ${a[2]} ${r}`);
}
"#;
    run_log(src, &["AiVAuVOj 10 7 35 10"]);
    use oxiscript_abi::trap::TrapKind;
    use oxiscript_runtime::Value;
    let w = compile(
        r#"
const T: i32[] = [1, 2, 3];
@host export function g64(i: i64): i32 { return T[i]; }
@host export function gu64(i: u64): i32 { return T[i]; }
@host export function inc64(i: i64): i32 { const a: i32[] = [1, 2, 3]; a[i]++; return a[1]; }
"#,
    );
    for v in [2_147_483_648i64, 2_147_483_649, -2_147_483_648, -2_147_483_649, 4_294_967_296 + 1, 4_294_967_296 + 2, u32::MAX as i64] {
        for f in ["g64", "gu64", "inc64"] {
            let mut p = Prog::from_wasm(w.clone());
            let e = p.call_err(f, &[Value::I64(v)]);
            assert_eq!(trap_kind(&e), Some(TrapKind::Bounds), "{f}({v})");
        }
    }
    let mut p = Prog::from_wasm(w.clone());
    assert_eq!(p.call("inc64", &[Value::I64(1)]), vec![Value::I32(3)]);
    p.finish();
}

/// BA-R2-01: a field path narrowed to `null` (`s.f === null`) was accepted by `oxi check` and failed in the
/// lowering (`OXS-E0700: a bare null value without a nullable context`) wherever it was read: as an initialiser,
/// with `??`, as a struct field, an argument. Pre-existing on main.
#[test]
fn field_narrowed_to_null_lowers() {
    let src = r#"
import { Log } from "host:log";
class B { n: i32 = 1; }
struct S { f: i32 | null; b: B | null; }
class C {
  f: string | null = null;
  show(): string {
    if (this.f === null) {
      const z: string | null = this.f;
      return `${z ?? "none"} ${this.f ?? "dflt"}`;
    }
    return this.f ?? "?";
  }
}
function arg(x: i32 | null): i32 { return x ?? -5; }
export function main(log: Log): void {
  const s: S = { f: null, b: null };
  if (s.f === null) {
    const z: i32 | null = s.f;
    const t: S = { f: s.f, b: s.b };
    log.write(2, `${z ?? 3} ${s.f ?? 4} ${t.f ?? 6} ${arg(s.f)}`);
  }
  if (s.b === null) {
    const w: B | null = s.b;
    log.write(2, `${w === null} ${(s.b ?? new B()).n}`);
  }
  log.write(2, new C().show());
}
"#;
    run_log(src, &["3 4 6 -5", "true 1", "none dflt"]);
}

/// BA-R2-02: an operand of type `never` (a call that does not return, or a variable or field narrowed to `never`
/// in unreachable code) next to a value of another type: `oxi check` accepted it and the lowering failed
/// (`OXS-E0702` mismatched comparison or `Add`, `OXS-E0700` converting to text) or the compiler panicked
/// (`value expected`, for `fail() === 5`). Pre-existing on main; BA-4 made `h === 5` on a null-narrowed `h`
/// reachable from more code.
#[test]
fn never_operands_lower() {
    let src = r#"
import { Log } from "host:log";
class B { n: i32 = 1; }
struct S { f: i32 | null; }
function fail(): never { while (true) {} }
function five(): i32 | null { return 5; }
export function main(log: Log): void {
  const k = 1;
  if (k > 5) {
    log.write(2, `${fail() === 5} ${fail() + 1} ${5 === fail()} ${fail() < 2}`);
    const u: i64 | null = fail() + 1;
  }
  let h: i32 | null = null;
  if (h !== null) {
    log.write(2, `${h + 1} ${1 + h} ${h} ${h < 1} ${h === 5} ${-h} ${(h as i64) + 1}`);
    const q: i32[] = [1];
    log.write(2, `${q[h]}`);
    const w: i32 | null = h + 1;
    h = h + 1;
  }
  let st: string | null = null;
  if (st !== null) { log.write(2, `${st === "a"}`); }
  let ob: B | null = null;
  if (ob !== null) { log.write(2, `${ob === new B()}`); }
  let bo: bool | null = null;
  if (bo !== null) { log.write(2, `${bo ? 1 : 2} ${!bo} ${bo && true}`); }
  log.write(2, `${h === null || h === 5} ${h !== null && h === 5}`);
  const s: S = { f: five() };
  if (s.f === null) {
    if (s.f !== null) { log.write(2, `${s.f + 1}`); }
  }
  log.write(2, "end");
}
"#;
    run_log(src, &["true false", "end"]);
}

/// BA-5: a nullable `switch` expression over an enum and over `bool` without `default`, every value.
#[test]
fn nullable_switch_expression_runs() {
    let src = r#"
import { Log } from "host:log";
enum Color { Red, Green }
function f(c: Color | null): i32 {
  return switch (c) { case Color.Red: 1, case Color.Green: 2, case null: 0, };
}
function g(b: bool | null): string {
  return switch (b) { case true, false: "b", case null: "n", };
}
function h(b: bool | null): string {
  let r = "";
  switch (b) {
    case null: r = "n";
    case false: r = "f";
    case true: r = "t";
  }
  return r;
}
export function main(log: Log): void {
  log.write(2, `${f(Color.Red)} ${f(Color.Green)} ${f(null)} ${g(true)} ${g(false)} ${g(null)} ${h(null)} ${h(false)} ${h(true)}`);
}
"#;
    run_log(src, &["1 2 0 b b n n f t"]);
}

/// The `uninit` placeholder through the paths that could read it: assigned in every arm, in a loop before
/// `break`, captured after the assignment, released on an early return. The verifier now rejects any direct
/// read of it, so these compile only if the lowering never reads it.
#[test]
fn uninit_placeholder_paths() {
    let src = r#"
import { Log } from "host:log";
class B { n: i32 = 3; }
enum K { A, B, C }
function arms(k: K): i32 {
  let x: B;
  switch (k) {
    case K.A: x = new B();
    case K.B: x = new B(); x.n = 4;
    case K.C: { const y = new B(); y.n = 5; x = y; }
  }
  return x.n;
}
function loop(n: i32): i32 {
  let x: B;
  let i = 0;
  while (true) { i++; if (i >= n) { x = new B(); x.n = i; break; } }
  const f = (): i32 => x.n * 2;
  return f();
}
function early(c: bool): i32 {
  let x: B;
  if (c) { return -1; }
  x = new B();
  return x.n;
}
function closure(): i32 {
  let g: () => i32;
  g = (): i32 => 11;
  return g();
}
export function main(log: Log): void {
  log.write(2, `${arms(K.A)} ${arms(K.B)} ${arms(K.C)} ${loop(4)} ${early(true)} ${early(false)} ${closure()}`);
}
"#;
    run_log(src, &["3 4 5 8 -1 3 11"]);
}

/// The flow facts BA-R2-01 and BA-R2-02 now trust (a path narrowed to `null` is not read, one narrowed to `never`
/// traps): writes through aliases, calls, closures and `mutating` methods invalidate them; a loop assigning after an
/// `x !== null` test reaches the non-null branch on later iterations.
#[test]
fn narrowed_paths_invalidated_by_writes() {
    let src = r#"
import { Log } from "host:log";
class C { f: string | null = null; }
struct S { f: i32 | null; mutating set(): void { this.f = 8; } }
function g(c: C): void { c.f = "g"; }
export function main(log: Log): void {
  const a = new C();
  const b = a;
  if (a.f === null) { b.f = "x"; const z: string | null = a.f; log.write(2, z ?? "null"); }
  const a2 = new C();
  if (a2.f === null) { g(a2); const z: string | null = a2.f; log.write(2, z ?? "null"); }
  let s: S = { f: null };
  const t = (): void => { s.f = 4; };
  if (s.f === null) { t(); const z: i32 | null = s.f; log.write(2, `${z ?? -1}`); }
  let s2: S = { f: null };
  if (s2.f === null) { s2.set(); const z: i32 | null = s2.f; log.write(2, `${z ?? -1}`); }
  let x: i32 | null = null;
  for (const i of range(0, 3)) { if (x !== null) { log.write(2, `${x + 1}`); } x = i; }
}
"#;
    run_log(src, &["x", "g", "4", "8", "1", "2"]);
}
