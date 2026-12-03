#![allow(clippy::pedantic, clippy::nursery, dead_code)]
//! 8.S5 round R2, S5-R1-06: an array literal of many constants is a template in the data segment (`array.const`),
//! not one Wasm local per element. Semantics are those of the element-by-element literal.
mod common;
use common::*;

fn list<T: ToString>(xs: impl IntoIterator<Item = T>) -> String {
    xs.into_iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")
}

/// Every element type, negative values, float edge cases: the literal must equal an array built by pushes.
#[test]
fn constant_literals_of_every_scalar_type_equal_pushed_arrays() {
    let n = 70usize;
    let i8s = list((0..n).map(|i| (i as i32 * 7 - 128).clamp(-128, 127)).map(|v| if v < 0 { format!("-{}", -v) } else { v.to_string() }));
    let u8s = list((0..n).map(|i| (i * 5 % 256) as u32));
    let i16s = list((0..n).map(|i| i as i32 * 900 - 32768));
    let u16s = list((0..n).map(|i| (i * 1009 % 65536) as u32));
    let i32s = list((0..n).map(|i| (i as i64 * 61_000_000 - 2_147_483_648)));
    let u32s = list((0..n).map(|i| (i as u64 * 61_000_000)));
    let i64s = list((0..n).map(|i| (i as i128 * 131_000_000_000_000_000 - 9_223_372_036_854_775_808)));
    let u64s = list((0..n).map(|i| (i as u128 * 262_000_000_000_000_000)));
    let bools = list((0..n).map(|i| i % 3 == 0));
    let mut f64s: Vec<String> = (0..n).map(|i| format!("{}.25", i)).collect();
    f64s[3] = "-0.0".into();
    f64s[4] = "1.7976931348623157e308".into();
    f64s[5] = "5e-324".into();
    f64s[6] = "-12345.678".into();
    let f64s = f64s.join(", ");
    let mut f32s: Vec<String> = (0..n).map(|i| format!("{}.5f32", i)).collect();
    f32s[3] = "-0.0f32".into();
    f32s[4] = "3.4028235e38f32".into();
    f32s[5] = "1e-45f32".into();
    let f32s = f32s.join(", ");
    // integer literals in float arrays take the element type
    let ints_as_f64 = list((0..n).map(|i| i as i32 - 30));
    let src = format!(
        r#"
import {{ Log }} from "host:log";
const I8: i8[] = [{i8s}];
const U8: u8[] = [{u8s}];
const I16: i16[] = [{i16s}];
const U16: u16[] = [{u16s}];
const I32: i32[] = [{i32s}];
const U32: u32[] = [{u32s}];
const I64: i64[] = [{i64s}];
const U64: u64[] = [{u64s}];
const B: bool[] = [{bools}];
const F64: f64[] = [{f64s}];
const F32: f32[] = [{f32s}];
const IF: f64[] = [{ints_as_f64}];
function same(name: string, a: string[], b: string[]): void {{}}
function sumI(a: i64[], n: i32): i64 {{ let s: i64 = 0; for (let i = 0; i < n; i++) {{ s = s *% 31 +% a[i]; }} return s; }}
export function main(log: Log): void {{
  let h8: i64 = 0; for (const x of I8) {{ h8 = h8 *% 31 +% (x as i64); }}
  let hu8: i64 = 0; for (const x of U8) {{ hu8 = hu8 *% 31 +% (x as i64); }}
  let h16: i64 = 0; for (const x of I16) {{ h16 = h16 *% 31 +% (x as i64); }}
  let hu16: i64 = 0; for (const x of U16) {{ hu16 = hu16 *% 31 +% (x as i64); }}
  let h32: i64 = 0; for (const x of I32) {{ h32 = h32 *% 31 +% (x as i64); }}
  let hu32: i64 = 0; for (const x of U32) {{ hu32 = hu32 *% 31 +% (x as i64); }}
  let h64: i64 = 0; for (const x of I64) {{ h64 = h64 *% 31 +% x; }}
  let hu64: i64 = 0; for (const x of U64) {{ hu64 = hu64 *% 31 +% x.wrapping<i64>(); }}
  let hb: i64 = 0; for (const x of B) {{ hb = hb *% 31 +% (x ? 1 : 0); }}
  log.write(2, `${{I8.length}} ${{U8.length}} ${{I16.length}} ${{U16.length}} ${{I32.length}} ${{U32.length}} ${{I64.length}} ${{U64.length}} ${{B.length}} ${{F64.length}} ${{F32.length}} ${{IF.length}}`);
  log.write(2, `${{h8}} ${{hu8}} ${{h16}} ${{hu16}} ${{h32}} ${{hu32}} ${{h64}} ${{hu64}} ${{hb}}`);
  log.write(2, `${{I8[0]}} ${{I8[69]}} ${{I16[0]}} ${{I32[0]}} ${{I64[0]}} ${{U64[69]}} ${{U32[69]}}`);
  log.write(2, `${{F64[3]}} ${{1.0 / F64[3]}} ${{F64[4]}} ${{F64[5]}} ${{F64[6]}} ${{F64[69]}}`);
  log.write(2, `${{F32[3]}} ${{1.0f32 / F32[3]}} ${{F32[4]}} ${{F32[5]}} ${{F32[69]}}`);
  log.write(2, `${{IF[0]}} ${{IF[30]}} ${{IF[69]}} ${{B[0]}} ${{B[1]}} ${{B[3]}}`);
}}
"#
    );
    // the expected text comes from the same program with the literals built by pushes (below the threshold's path)
    let pushed = src
        .lines()
        .map(|l| {
            if let Some(rest) = l.strip_prefix("const ") {
                let (name, rest) = rest.split_once(": ").unwrap();
                let (ty, vals) = rest.split_once(" = [").unwrap();
                let vals = vals.trim_end_matches("];");
                let pushes: String = vals.split(", ").map(|v| format!("a.push({v});")).collect::<Vec<_>>().join(" ");
                let elem = ty.trim_end_matches("[]");
                return format!("function mk_{name}(): {ty} {{ const a: {ty} = []; {pushes} return a; }}\nconst {name}: {ty} = mk_{name}();").replace("const a: ", "const a: ").replace(&format!("{elem}[] = []"), &format!("{elem}[] = []"));
            }
            l.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut p = Prog::new(&src);
    let got = p.log();
    p.finish();
    let q = Prog::new(&pushed);
    assert_eq!(got, q.log(), "constant literals differ from pushed arrays");
    assert_eq!(got.len(), 6);
    assert!(got[0].starts_with("70 70 70"), "{got:?}");
}

/// A literal is a fresh array on every evaluation; mutating one must not show in the next (also after `push`).
#[test]
fn every_evaluation_is_a_fresh_array() {
    let vals = list(0..64);
    let src = format!(
        r#"
import {{ Log }} from "host:log";
function mk(): i32[] {{ return [{vals}]; }}
export function main(log: Log): void {{
  const a = mk();
  a[0] = 100;
  a.push(7);
  a[63] += 5;
  const b = mk();
  const c = b;
  c[1] = 55;
  log.write(2, `${{a.length}} ${{a[0]}} ${{a[1]}} ${{a[63]}} ${{a[64]}}`);
  log.write(2, `${{b.length}} ${{b[0]}} ${{b[1]}} ${{b[63]}} ${{mk()[1]}}`);
  let s = 0;
  for (let i = 0; i < 200; i++) {{
    const t = mk();
    t[i % 64] = 0;
    s += t[3] + t.length;
  }}
  log.write(2, `${{s}}`);
}}
"#
    );
    // s: 200 iterations of t[3] (0 when i % 64 == 3: i = 3, 67, 131, 195) + 64
    let s = 200 * 64 + (200 * 3 - 4 * 3);
    run_log(&src, &["65 100 1 68 7", "64 0 55 63 1", &s.to_string()]);
}

/// The limit of S5-R1-06: 13 000 elements in one global, two globals of 9 000, and an ordinary function.
#[test]
fn big_tables_compile() {
    let a = list((0..13000).map(|i| i % 1000));
    let src = format!(
        r#"
import {{ Log }} from "host:log";
const T: i32[] = [{a}];
export function main(log: Log): void {{
  log.write(2, `${{T.length}} ${{T[12999]}} ${{T[1000]}}`);
}}
"#
    );
    run_log(&src, &["13000 999 0"]);
    let b = list((0..9000).map(|i| i as f64 + 0.5));
    let c = list((0..9000).map(|i| -(i as i64)));
    let src = format!(
        r#"
import {{ Log }} from "host:log";
const A: f64[] = [{b}];
const B: i64[] = [{c}];
function big(): u8[] {{ return [{}]; }}
export function main(log: Log): void {{
  log.write(2, `${{A.length}} ${{A[8999]}} ${{B.length}} ${{B[8999]}} ${{big().length}}`);
}}
"#,
        list((0..40000).map(|i| i % 256))
    );
    run_log(&src, &["9000 8999.5 9000 -8999 40000"]);
}

/// Literals with a non-constant element, strings, or below the threshold keep the element-by-element path.
#[test]
fn other_literals_are_unchanged() {
    let vals = list(0..40);
    let src = format!(
        r#"
import {{ Log }} from "host:log";
function f(x: i32): i32[] {{ return [{vals}, x]; }}
const S: string[] = ["a", "b"];
export function main(log: Log): void {{
  const a = f(9);
  log.write(2, `${{a.length}} ${{a[40]}} ${{S[1]}} ${{[1, 2, 3].length}}`);
}}
"#
    );
    run_log(&src, &["41 9 b 3"]);
}
