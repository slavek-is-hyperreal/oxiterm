//! A hand-written `OxiIR` module calls `host:fs@1` `read_begin` with a `Done` closure and the runtime delivers
//! the completion through `pump` (stage 8.4a step A4). Checks the closure reference balance (`deinit` reports
//! zero live objects), cancel before and after completion, and that nothing is delivered inside the begin call.
#![cfg(unix)]

use oxiscript_abi::{idl, target::Target};
use oxiscript_hostio::{parse_grant, FsProvider};
use oxiscript_runtime::{Grants, Host, HostOptions, Limits, Value};
use oxiscript_wasm::{compile, CompileOptions, RuntimeMode};
use std::sync::Arc;

const IR: &str = r#"oxiir 1
module "fs_async_e2e"

import @fs_root = "host:fs@1" "root" (i32, i32) -> (i32, i32)
import @fs_read = "host:fs@1" "read_begin" (i32, i32, str, i64, i32, fn(i32, i32, i32) -> void) -> (i32, i32)
import @fs_cancel = "host:fs@1" "op_cancel" (i32, i32) -> i32

type DoneEnv = closure { tag: i32 }

global @fs_cap: i32 = 0
global @op: i32 = 0
global @done_count: i32 = 0
global @last_status: i32 = -1
global @last_value: i32 = -1

data @path = "a.txt"
data @missing = "nope.txt"

func @on_done(%env: ref DoneEnv, %o: i32, %status: i32, %value: i32) -> void {
entry:
  %n: i32 = global.get @done_count
  %one: i32 = const 1
  %n1: i32 = add %n, %one
  global.set @done_count, %n1
  global.set @last_status, %status
  global.set @last_value, %value
  ret
}

export func @start() -> i32 {
entry:
  %fs: i32 = global.get @fs_cap
  %z: i32 = const 0
  %rs: i32, %dir: i32 = call @fs_root(%fs, %z)
  %p: str = str.const @path
  %off: i64 = const 0
  %len: i32 = const 100
  %cb: fn(i32, i32, i32) -> void = closure.new DoneEnv @on_done(%z)
  %bs: i32, %o: i32 = call @fs_read(%fs, %dir, %p, %off, %len, %cb)
  global.set @op, %o
  ret %bs
}

export func @start_missing() -> i32 {
entry:
  %fs: i32 = global.get @fs_cap
  %z: i32 = const 0
  %rs: i32, %dir: i32 = call @fs_root(%fs, %z)
  %p: str = str.const @missing
  %off: i64 = const 0
  %len: i32 = const 100
  %cb: fn(i32, i32, i32) -> void = closure.new DoneEnv @on_done(%z)
  %bs: i32, %o: i32 = call @fs_read(%fs, %dir, %p, %off, %len, %cb)
  ret %bs
}

export func @cancel() -> i32 {
entry:
  %fs: i32 = global.get @fs_cap
  %o: i32 = global.get @op
  %st: i32 = call @fs_cancel(%fs, %o)
  ret %st
}

export func @done_count() -> i32 {
entry:
  %n: i32 = global.get @done_count
  ret %n
}

export func @last_status() -> i32 {
entry:
  %n: i32 = global.get @last_status
  ret %n
}

export func @last_value() -> i32 {
entry:
  %n: i32 = global.get @last_value
  ret %n
}

func @main(%fs: i32) -> void {
entry:
  global.set @fs_cap, %fs
  ret
}
"#;

fn runtime() -> oxiscript_runtime::Runtime {
    runtime_with(false)
}

fn runtime_with(debug_runtime: bool) -> oxiscript_runtime::Runtime {
    let m = oxiscript_ir::parse::parse_module(IR).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(oxiscript_ir::verify::verify(&m), vec![]);
    let interfaces = idl::parse(idl::FS_IDL).unwrap();
    let opts = CompileOptions { interfaces, runtime: RuntimeMode::Linked, debug_runtime, target: Target::Device, ..CompileOptions::default() };
    let wasm = compile(&m, &opts).unwrap_or_else(|e| panic!("{e}"));
    let dir = std::env::temp_dir().join(format!("oxs-a4-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), b"hello").unwrap();
    let p = FsProvider::new(&[parse_grant(dir.to_str().unwrap()).unwrap()], 64).unwrap();
    let host = Host::with_options(Limits::default(), HostOptions { max_target: Target::Device, ..Default::default() });
    host.register(Arc::new(p)).unwrap();
    host.instantiate(&wasm, Grants::all()).expect("instantiate")
}

fn call(rt: &mut oxiscript_runtime::Runtime, f: &str) -> i32 {
    match rt.call_export(f, &[]).unwrap().as_slice() {
        [Value::I32(v)] => *v,
        o => panic!("{o:?}"),
    }
}

#[test]
fn completion_is_delivered_by_pump_not_by_the_begin_call_and_balance_is_zero() {
    let mut rt = runtime();
    assert_eq!(call(&mut rt, "start"), 0);
    assert_eq!(call(&mut rt, "done_count"), 0, "never inside the begin call");
    let mut delivered = 0;
    for _ in 0..4 {
        delivered += rt.pump().unwrap().delivered;
    }
    assert_eq!(delivered, 1);
    assert_eq!((call(&mut rt, "done_count"), call(&mut rt, "last_status"), call(&mut rt, "last_value")), (1, 0, 5));
    // more pumps change nothing (exactly once)
    assert_eq!(rt.pump().unwrap().delivered, 0);
    // the unread result is released by op_cancel; a second cancel is a no-op
    assert_eq!(call(&mut rt, "cancel"), 0);
    assert_eq!(call(&mut rt, "cancel"), 0);
    rt.pump().unwrap();
    assert_eq!(rt.deinit().unwrap(), 0, "no closure or object is left");
}

#[test]
fn cancel_before_the_pump_delivers_nothing_and_releases_the_closure() {
    let mut rt = runtime();
    assert_eq!(call(&mut rt, "start"), 0);
    assert_eq!(call(&mut rt, "cancel"), 0);
    for _ in 0..4 {
        assert_eq!(rt.pump().unwrap().delivered, 0);
    }
    assert_eq!(call(&mut rt, "done_count"), 0);
    assert_eq!(rt.deinit().unwrap(), 0);
}

#[test]
fn a_failed_begin_releases_its_closure() {
    let mut rt = runtime();
    assert_eq!(call(&mut rt, "start_missing"), 16, "not found is the status of the begin call");
    for _ in 0..4 {
        rt.pump().unwrap();
    }
    assert_eq!(call(&mut rt, "done_count"), 0);
    assert_eq!(rt.deinit().unwrap(), 0);
}

#[test]
fn deinit_after_the_guest_cancelled_its_operation_is_leak_free() {
    // Teardown with an operation in flight: the host cannot call into the guest to drop the closure it
    // holds, so the guest's scheduler cancels every live operation at its own teardown (`oxi_sched_deinit`
    // -> `op_cancel`, see `oxiscript-wasm/tests/async_a1.rs`); this hand-written module has no scheduler,
    // so it does that by hand, with no pump in between.
    let mut rt = runtime();
    assert_eq!(call(&mut rt, "start"), 0);
    assert_eq!(call(&mut rt, "cancel"), 0);
    assert_eq!(rt.deinit().unwrap(), 0);
}

/// The same scenarios with the debug build of the guest runtime (a stale or double-released closure traps).
#[cfg(feature = "debug-runtime")]
#[test]
fn closure_balance_holds_with_the_debug_runtime() {
    for scenario in 0..3 {
        let mut rt = runtime_with(true);
        assert_eq!(call(&mut rt, "start"), 0);
        match scenario {
            0 => {
                for _ in 0..3 {
                    rt.pump().unwrap();
                }
                assert_eq!(call(&mut rt, "done_count"), 1);
                call(&mut rt, "cancel");
                call(&mut rt, "cancel");
            }
            1 => {
                call(&mut rt, "cancel");
            }
            _ => {}
        }
        for _ in 0..3 {
            rt.pump().unwrap();
        }
        assert_eq!(rt.deinit().unwrap(), 0);
    }
    let mut rt = runtime_with(true);
    assert_eq!(call(&mut rt, "start_missing"), 16);
    rt.pump().unwrap();
    assert_eq!(rt.deinit().unwrap(), 0);
}
