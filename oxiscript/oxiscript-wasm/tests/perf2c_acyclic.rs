#![allow(clippy::pedantic)]
//! Stage 8.Perf.2c: verify `TYPE_FLAG_ACYCLIC` emission in `modlayout` and runtime
//! candidate-skipping behaviour with `oxiscript-rc`.
mod common;
use common::*;
use oxiscript_abi::layout::{
    TypeDesc, FIRST_USER_TYPE_ID, TYPE_DESC_SIZE, TYPE_FLAG_ACYCLIC, TYPE_ID_STRING,
};
use oxiscript_ir::{opt, parse_module};
use oxiscript_runtime::Value;
use oxiscript_wasm::{compile, CompileOptions, RuntimeMode};
use wasmi::{Engine, Module, Store};

fn read_typedescs(wasm: &[u8]) -> Vec<TypeDesc> {
    let engine = Engine::default();
    let module = Module::new(&engine, wasm).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let base = instance
        .get_global(&store, "oxi_typedesc_base")
        .unwrap()
        .get(&store)
        .i32()
        .unwrap() as usize;
    let count = instance
        .get_global(&store, "oxi_typedesc_count")
        .unwrap()
        .get(&store)
        .i32()
        .unwrap() as usize;
    let mem = instance.get_memory(&store, "memory").unwrap();
    let data = mem.data(&store);
    let mut out = Vec::new();
    for id in 0..count {
        if id != TYPE_ID_STRING as usize && id < FIRST_USER_TYPE_ID as usize {
            continue;
        }
        let off = base + id * TYPE_DESC_SIZE as usize;
        let bytes: [u8; 16] = data[off..off + 16].try_into().unwrap();
        out.push(TypeDesc::decode(&bytes).unwrap());
    }
    out
}

#[test]
fn modlayout_sets_acyclic_flag_for_acyclic_records_unions_and_arrays_at_opt1() {
    let src = r#"oxiir 1
module "flags"

type Pt = struct { x: i32 }
type BoxStr = struct { s: str, p: ref Pt }
type Node = struct { next: ref Node? }
type ArrCyc = struct { kids: [ref ArrCyc] }
type Manual #cyclic = struct { v: i32 }
type EnvScalar = closure { k: i32 }
type EnvFn = closure { cb: fn() -> void }

export func @touch(%a: [str], %b: [ref Node?], %c: [ref ArrCyc]) -> i32 {
entry:
  %z: i32 = const 0
  ret %z
}
"#;
    let mut m = parse_module(src).unwrap();
    opt::optimize(&mut m, 1);
    let wasm = compile(
        &m,
        &CompileOptions {
            runtime: RuntimeMode::Linked,
            allow_raw_exports: true,
            opt: 1,
            ..opts()
        },
    )
    .unwrap();
    let descs = read_typedescs(&wasm);
    // `out[0]` is TYPE_ID_STRING; user types start at index 1.
    let u = |idx: usize| -> &TypeDesc { &descs[1 + idx] };
    assert_ne!(u(0).flags & TYPE_FLAG_ACYCLIC, 0, "Pt");
    assert_ne!(u(1).flags & TYPE_FLAG_ACYCLIC, 0, "BoxStr");
    assert_eq!(u(2).flags & TYPE_FLAG_ACYCLIC, 0, "Node");
    assert_eq!(u(3).flags & TYPE_FLAG_ACYCLIC, 0, "ArrCyc");
    // BA-P2c-02: a pointer-free type is green whatever its hints (as before 8.Perf.2c).
    assert_ne!(u(4).flags & TYPE_FLAG_ACYCLIC, 0, "Manual #cyclic (pointer-free)");
    assert_ne!(u(5).flags & TYPE_FLAG_ACYCLIC, 0, "EnvScalar");
    assert_eq!(u(6).flags & TYPE_FLAG_ACYCLIC, 0, "EnvFn");
    // Arrays (first-appearance order: m.types before m.funcs): [ref ArrCyc], [str], [ref Node?]
    assert_eq!(u(7).flags & TYPE_FLAG_ACYCLIC, 0, "[ref ArrCyc]");
    assert_ne!(u(8).flags & TYPE_FLAG_ACYCLIC, 0, "[str]");
    assert_ne!(u(9).flags & TYPE_FLAG_ACYCLIC, 0, "[ref Node?]");
}

/// BA-P2c-02: at opt 0 the descriptor flags are exactly the pre-8.Perf.2c rule (`#acyclic` or no
/// pointer slots), so a pointer-free `#cyclic` type stays green and nothing with pointers is green.
#[test]
fn r_p2c_02_opt0_colours_are_unchanged() {
    let src = r#"oxiir 1
module "flags0"

type Pt = struct { x: i32 }
type BoxStr = struct { s: str, p: ref Pt }
type Manual #cyclic = struct { v: i32 }
type Hinted #acyclic = struct { p: ref Pt }

export func @touch(%a: [str], %b: [i32]) -> i32 {
entry:
  %z: i32 = const 0
  ret %z
}
"#;
    let m = parse_module(src).unwrap();
    let wasm = compile(&m, &CompileOptions { runtime: RuntimeMode::Linked, allow_raw_exports: true, opt: 0, ..opts() }).unwrap();
    let descs = read_typedescs(&wasm);
    let u = |idx: usize| -> &TypeDesc { &descs[1 + idx] };
    assert_ne!(u(0).flags & TYPE_FLAG_ACYCLIC, 0, "Pt");
    assert_eq!(u(1).flags & TYPE_FLAG_ACYCLIC, 0, "BoxStr (pointers, opt 0)");
    assert_ne!(u(2).flags & TYPE_FLAG_ACYCLIC, 0, "Manual #cyclic (pointer-free)");
    assert_ne!(u(3).flags & TYPE_FLAG_ACYCLIC, 0, "Hinted #acyclic");
    // arrays: [str] has a pointer slot (not green at opt 0), [i32] none
    assert_eq!(u(4).flags & TYPE_FLAG_ACYCLIC, 0, "[str] at opt 0");
    assert_ne!(u(5).flags & TYPE_FLAG_ACYCLIC, 0, "[i32]");
}

#[test]
fn acyclic_arrays_and_wrappers_skip_collector_while_cycles_collect() {
    let src = r#"oxiir 1
module "rt_acyclic"
data @s = "hello"
type BoxStr = struct { s: str }
type Cyc = struct { next: ref Cyc? }
type Outer = struct { c: ref Cyc }

export func @run_acyclic() -> i32 {
entry:
  %arr: [str] = array.empty
  %s: str = str.const @s
  array.push %arr, %s
  %b: ref BoxStr = alloc BoxStr
  setfield.init BoxStr.s %b, %s
  retain %arr
  retain %b
  release %arr
  release %b
  release %b
  release %arr
  %z: i32 = const 1
  ret %z
}

export func @run_mixed_cycle() -> i32 {
entry:
  %a: ref Cyc = alloc Cyc
  %b: ref Cyc = alloc Cyc
  %nl: ref Cyc? = null
  setfield.init Cyc.next %b, %nl
  retain %a
  %sa: ref Cyc? = opt %a
  setfield Cyc.next %b, %sa
  retain %b
  %sb: ref Cyc? = opt %b
  setfield.init Cyc.next %a, %sb
  %o: ref Outer = alloc Outer
  setfield.init Outer.c %o, %a
  retain %o
  release %o
  release %o
  release %b
  %z: i32 = const 2
  ret %z
}
"#;
    let mut m = parse_module(src).unwrap();
    opt::optimize(&mut m, 1);
    let wasm = compile(
        &m,
        &CompileOptions {
            runtime: RuntimeMode::Linked,
            opt: 1,
            ..opts()
        },
    )
    .unwrap();
    let h = host();
    let mut rt = instantiate(&h, &wasm);
    assert_eq!(rt.call_export("run_acyclic", &[]).unwrap(), vec![Value::I32(1)]);
    assert_eq!(rt.collector_stat(1).unwrap(), Some(0), "acyclic types must not enter candidate buffer");
    assert_eq!(rt.call_export("run_mixed_cycle", &[]).unwrap(), vec![Value::I32(2)]);
    assert_eq!(rt.deinit().unwrap(), 0, "cycle under acyclic wrapper leaked");
}
