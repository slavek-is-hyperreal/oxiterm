#![allow(clippy::pedantic, clippy::nursery, dead_code)]
//! 8.S5 round R2, language fixes from R1: array index of any integer type (S5-R1-16), `x === T` on a null-narrowed
//! `x` (BA-4), `enum | null` / `bool | null` switch exhaustiveness (BA-5), IR placeholder (BA-3), big array
//! literals (S5-R1-06).
mod common;
use common::*;
use oxiscript_abi::trap::TrapKind;
use oxiscript_runtime::Value;

const IDX: &str = r#"
const T: i32[] = [10, 20, 30];
@host export function viaU8(i: u8): i32 { return T[i]; }
@host export function viaU16(i: u16): i32 { return T[i]; }
@host export function viaU32(i: u32): i32 { return T[i]; }
@host export function viaU64(i: u64): i32 { return T[i]; }
@host export function viaI8(i: i8): i32 { return T[i]; }
@host export function viaI16(i: i16): i32 { return T[i]; }
@host export function viaI64(i: i64): i32 { return T[i]; }
@host export function setU64(i: u64): i32 { const a: i32[] = [1, 2, 3]; a[i] = 9; a[i] += 1; return a[0] * 100 + a[1] * 10 + a[2]; }
function pick(a: i32[] | null, i: u32): i32 { return a?.[i] ?? -7; }
@host export function optU32(i: u32): i32 { return pick(T, i); }
"#;

fn bounds(wasm: &[u8], f: &str, v: Value) {
    let mut p = Prog::from_wasm(wasm.to_vec());
    let e = p.call_err(f, &[v]);
    assert_eq!(trap_kind(&e), Some(TrapKind::Bounds), "{f}");
}

fn ok(wasm: &[u8], f: &str, v: Value, want: i32) {
    let mut p = Prog::from_wasm(wasm.to_vec());
    assert_eq!(p.call(f, &[v]), vec![Value::I32(want)], "{f}");
    p.finish();
}

#[test]
fn index_of_any_integer_type() {
    let w = compile(IDX);
    for f in ["viaU8", "viaU16", "viaU32", "viaI8", "viaI16"] {
        ok(&w, f, Value::I32(2), 30);
        bounds(&w, f, Value::I32(3));
    }
    for f in ["viaU64", "viaI64"] {
        ok(&w, f, Value::I64(1), 20);
        bounds(&w, f, Value::I64(3));
        // beyond the i32 range: must not wrap to index 1
        bounds(&w, f, Value::I64(4_294_967_297));
        bounds(&w, f, Value::I64(i64::MAX));
        bounds(&w, f, Value::I64(i64::MIN));
        bounds(&w, f, Value::I64(-1));
    }
    bounds(&w, "viaI8", Value::I32(-1));
    bounds(&w, "viaI16", Value::I32(-1));
    // u32 above i32::MAX
    bounds(&w, "viaU32", Value::I32(-1));
    bounds(&w, "viaU32", Value::I32(i32::MIN));
    bounds(&w, "viaU32", Value::I32(i32::MIN + 1));
    ok(&w, "setU64", Value::I64(1), 203);
    bounds(&w, "setU64", Value::I64(-1));
    ok(&w, "optU32", Value::I32(1), 20);
    bounds(&w, "optU32", Value::I32(-1));
}
