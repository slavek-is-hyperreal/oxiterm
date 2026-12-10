#![allow(clippy::pedantic)]
//! Stage 8.4a step A1 end-to-end tests:
//! Hand-written OxiIR modules (no async syntax) compiled via `oxiscript-wasm`
//! (linked `oxiscript-rc`) and run on `oxiscript-runtime` (`wasmi`) with `host:timer@1`
//! and `VirtualClock`.

#[path = "common/mod.rs"]
mod common;

use oxiscript_abi::idl;
use oxiscript_abi::trap::TrapKind;
use oxiscript_ir::parse::parse_module;
use oxiscript_runtime::caps::log::{LogLimits, LogProvider, LogSink};
use oxiscript_runtime::caps::timer::{drive_virtual_clock, TimerProvider, VirtualClock};
use oxiscript_runtime::{Error, Grants, Host, Limits, Runtime, Value};
use oxiscript_wasm::{compile, CompileOptions, RuntimeMode, E_CONFIG};
use std::sync::Arc;

fn compile_ir(ir_src: &str, debug_runtime: bool) -> Vec<u8> {
    let m = parse_module(ir_src).unwrap_or_else(|e| panic!("IR parse failed:\n{e}"));
    let errs = oxiscript_ir::verify::verify(&m);
    assert_eq!(errs, vec![], "IR verify failed: {errs:#?}");
    let mut interfaces = idl::parse(idl::EXAMPLE_LOG_IDL).unwrap();
    interfaces.extend(idl::parse(idl::TIMER_IDL).unwrap());
    let opts = CompileOptions {
        interfaces,
        runtime: RuntimeMode::Linked,
        debug_runtime,
        target: common::test_target(),
        ..CompileOptions::default()
    };
    compile(&m, &opts).unwrap_or_else(|e| panic!("wasm compile failed:\n{e}"))
}

fn runtime_with_timer(
    wasm: &[u8],
    clock: VirtualClock,
) -> (Runtime, Arc<LogSink>, oxiscript_runtime::caps::timer::TimerControl) {
    let host = Host::with_options(Limits::default(), common::test_host_options());
    let sink = LogSink::new(512);
    let timer = Arc::new(TimerProvider::virtual_clock(clock));
    let ctrl = timer.control();
    host.register(Arc::new(LogProvider::new(
        Arc::clone(&sink),
        LogLimits::default(),
    )))
    .unwrap();
    host.register(timer).unwrap();
    let rt = host.instantiate(wasm, Grants::all()).expect("instantiate");
    (rt, sink, ctrl)
}

#[test]
fn scheduler_fifo_wake_and_stale_gen_rejected() {
    let ir = r#"oxiir 1
module "sched_fifo_stale"

import @log_write = "host:log@1" "write" (i32, u8, str) -> void
import @oxi_sched_spawn = "oxi:rt" "oxi_sched_spawn" (fn() -> i32, fn() -> void) -> u64
import @oxi_sched_wake = "oxi:rt" "oxi_sched_wake" (u32, u32) -> void
import @oxi_sched_cur_id = "oxi:rt" "oxi_sched_cur_id" () -> u32
import @oxi_sched_cur_gen = "oxi:rt" "oxi_sched_cur_gen" () -> u32
import @oxi_sched_live_tasks = "oxi:rt" "oxi_sched_live_tasks" () -> u32

type TaskEnv = closure { step: i32, tag: str }
type NoopEnv = closure {}

global @log_cap: i32 = 0
global @parked_id: u32 = 0
global @parked_gen: u32 = 0
global @done_id: u32 = 0
global @done_old_gen: u32 = 0

data @t1 = "t1:poll"
data @t1_wake = "t1:done"
data @t2 = "t2:done"
data @t3 = "t3:done"

func @noop(%env: ref NoopEnv) -> void {
entry:
  ret
}

func @task1_poll(%env: ref TaskEnv) -> i32 #async_poll #uncharged("entry") {
entry:
  %st: i32 = getfield TaskEnv.step %env
  %z: i32 = const 0
  %first: bool = eq %st, %z
  br_if %first, park(), finish()
park:
  %id: u32 = call @oxi_sched_cur_id()
  %gen: u32 = call @oxi_sched_cur_gen()
  global.set @parked_id, %id
  global.set @parked_gen, %gen
  %one: i32 = const 1
  setfield TaskEnv.step %env, %one
  %lg: i32 = global.get @log_cap
  %lvl: u8 = const 2
  %msg: str = str.const @t1
  call @log_write(%lg, %lvl, %msg)
  %ret0: i32 = const 0
  ret %ret0
finish:
  %lg2: i32 = global.get @log_cap
  %lvl2: u8 = const 2
  %msg2: str = str.const @t1_wake
  call @log_write(%lg2, %lvl2, %msg2)
  %ret1: i32 = const 1
  ret %ret1
}

func @task2_poll(%env: ref TaskEnv) -> i32 #async_poll {
entry:
  %id: u32 = call @oxi_sched_cur_id()
  %gen: u32 = call @oxi_sched_cur_gen()
  global.set @done_id, %id
  global.set @done_old_gen, %gen
  %lg: i32 = global.get @log_cap
  %lvl: u8 = const 2
  %msg: str = getfield TaskEnv.tag %env
  call @log_write(%lg, %lvl, %msg)
  %ret1: i32 = const 1
  ret %ret1
}

func @main(%log: i32) -> void {
entry:
  global.set @log_cap, %log
  %z1: i32 = const 0
  %z2: i32 = const 0
  %z3: i32 = const 0
  %s1: str = str.const @t1_wake
  %p1: fn() -> i32 = closure.new TaskEnv @task1_poll(%z1, %s1)
  %c1: fn() -> void = closure.new NoopEnv @noop()
  %s2: str = str.const @t2
  %p2: fn() -> i32 = closure.new TaskEnv @task2_poll(%z2, %s2)
  %c2: fn() -> void = closure.new NoopEnv @noop()
  %s3: str = str.const @t3
  %p3: fn() -> i32 = closure.new TaskEnv @task2_poll(%z3, %s3)
  %c3: fn() -> void = closure.new NoopEnv @noop()
  %u1: u64 = call @oxi_sched_spawn(%p1, %c1)
  %u2: u64 = call @oxi_sched_spawn(%p2, %c2)
  %u3: u64 = call @oxi_sched_spawn(%p3, %c3)
  ret
}

export func @trigger_wakes() -> i32 {
entry:
  ; Stale wake against finished task2 slot should be ignored cleanly.
  %did: u32 = global.get @done_id
  %dgen: u32 = global.get @done_old_gen
  call @oxi_sched_wake(%did, %dgen)
  ; Out-of-range task id should be ignored cleanly.
  %bad_id: u32 = const 99999
  %bad_gen: u32 = const 1
  call @oxi_sched_wake(%bad_id, %bad_gen)
  ; Valid wake for parked task1 resumes it.
  %pid: u32 = global.get @parked_id
  %pgen: u32 = global.get @parked_gen
  call @oxi_sched_wake(%pid, %pgen)
  %r: i32 = const 0
  ret %r
}

export func @live() -> u32 {
entry:
  %n: u32 = call @oxi_sched_live_tasks()
  ret %n
}
"#;

    let run = |debug_rt: bool| {
        let wasm = compile_ir(ir, debug_rt);
        let clock = VirtualClock::new(0);
        let (mut rt, sink, _) = runtime_with_timer(&wasm, clock);
        // `oxi_init` drains FIFO: task1 polls & parks, task2 finishes, task3 finishes.
        let lines: Vec<_> = sink.lines().into_iter().map(|l| l.msg).collect();
        assert_eq!(lines, vec!["t1:poll", "t2:done", "t3:done"]);
        assert_eq!(rt.call_export("live", &[]).unwrap(), vec![Value::I32(1)]);

        rt.call_export("trigger_wakes", &[]).unwrap();
        let lines2: Vec<_> = sink.lines().into_iter().map(|l| l.msg).collect();
        assert_eq!(lines2, vec!["t1:poll", "t2:done", "t3:done", "t1:done"]);
        assert_eq!(rt.call_export("live", &[]).unwrap(), vec![Value::I32(0)]);
        assert_eq!(rt.deinit().unwrap(), 0);
    };

    run(false);
    #[cfg(feature = "debug-runtime")]
    run(true);
}

#[test]
fn scheduler_task_limit_1024_traps_oom() {
    let ir = r#"oxiir 1
module "sched_limit"

import @oxi_sched_spawn = "oxi:rt" "oxi_sched_spawn" (fn() -> i32, fn() -> void) -> u64
import @oxi_sched_live_tasks = "oxi:rt" "oxi_sched_live_tasks" () -> u32

type Env = closure {}

func @park_poll(%e: ref Env) -> i32 {
entry:
  %z: i32 = const 0
  ret %z
}

func @noop(%e: ref Env) -> void {
entry:
  ret
}

export func @spawn_n(%n: i32) -> u32 {
entry:
  %z: i32 = const 0
  br loop(%z)
loop(%i: i32):
  %more: bool = lt %i, %n
  br_if %more, body(%i), done()
body(%bi: i32):
  %p: fn() -> i32 = closure.new Env @park_poll()
  %c: fn() -> void = closure.new Env @noop()
  %pk: u64 = call @oxi_sched_spawn(%p, %c)
  %one: i32 = const 1
  %ni: i32 = add %bi, %one
  br loop(%ni)
done:
  %live: u32 = call @oxi_sched_live_tasks()
  ret %live
}
"#;
    let wasm = compile_ir(ir, false);
    let clock = VirtualClock::new(0);
    let (mut rt, _, _) = runtime_with_timer(&wasm, clock);
    assert_eq!(
        rt.call_export("spawn_n", &[Value::I32(1024)]).unwrap(),
        vec![Value::I32(1024)]
    );
    let err = rt.call_export("spawn_n", &[Value::I32(1)]).unwrap_err();
    match err {
        Error::Trap(info) => assert_eq!(info.guest_kind, Some(TrapKind::OutOfMemory)),
        other => panic!("expected OutOfMemory trap, got {other:?}"),
    }
}

#[test]
fn lazy_spawn_oom_under_tight_memory_traps_out_of_memory() {
    let ir = r#"oxiir 1
module "sched_tight_oom"

import @oxi_sched_spawn = "oxi:rt" "oxi_sched_spawn" (fn() -> i32, fn() -> void) -> u64

type Env = closure {}

func @park_poll(%e: ref Env) -> i32 {
entry:
  %z: i32 = const 0
  ret %z
}

func @noop(%e: ref Env) -> void {
entry:
  ret
}

export func @spawn_n(%n: i32) -> i32 {
entry:
  %z: i32 = const 0
  br loop(%z)
loop(%i: i32):
  %more: bool = lt %i, %n
  br_if %more, body(%i), done()
body(%bi: i32):
  %p: fn() -> i32 = closure.new Env @park_poll()
  %c: fn() -> void = closure.new Env @noop()
  %pk: u64 = call @oxi_sched_spawn(%p, %c)
  %one: i32 = const 1
  %ni: i32 = add %bi, %one
  br loop(%ni)
done:
  ret %n
}
"#;
    let wasm = compile_ir(ir, false);
    let host = Host::with_options(
        Limits {
            max_memory_pages: 2,
            ..Limits::default()
        },
        common::test_host_options(),
    );
    let mut rt = host.instantiate(&wasm, Grants::all()).expect("instantiate in 2 pages");
    let err = rt.call_export("spawn_n", &[Value::I32(1024)]).unwrap_err();
    match err {
        Error::Trap(info) => assert_eq!(info.guest_kind, Some(TrapKind::OutOfMemory)),
        other => panic!("expected OutOfMemory trap, got {other:?}"),
    }
}

#[test]
fn timer_virtual_clock_and_cancel_closure_balance_zero() {
    let ir = r#"oxiir 1
module "async_timer_e2e"

import @log_write = "host:log@1" "write" (i32, u8, str) -> void
import @timer_sleep = "host:timer@1" "sleep_begin" (i32, u32, fn(i32, i32, i32) -> void) -> (i32, i32)
import @timer_cancel = "host:timer@1" "op_cancel" (i32, i32) -> i32
import @oxi_sched_spawn = "oxi:rt" "oxi_sched_spawn" (fn() -> i32, fn() -> void) -> u64
import @oxi_sched_wake = "oxi:rt" "oxi_sched_wake" (u32, u32) -> void
import @oxi_sched_cancel = "oxi:rt" "oxi_sched_cancel" (u32, u32) -> void
import @oxi_sched_cur_id = "oxi:rt" "oxi_sched_cur_id" () -> u32
import @oxi_sched_cur_gen = "oxi:rt" "oxi_sched_cur_gen" () -> u32
import @oxi_sched_live_tasks = "oxi:rt" "oxi_sched_live_tasks" () -> u32

type OpCell #acyclic = struct { done: bool, status: i32, value: i32, wid: u32, wgen: u32 }
type DoneEnv #acyclic = closure { cell: ref OpCell }
type Frame = struct { state: i32, op: i32, cell: ref OpCell?, tag: str, ms1: u32, ms2: u32 }
type PollEnv = closure { f: ref Frame }

global @log_cap: i32 = 0
global @timer_cap: i32 = 0
global @cancel_tid: u32 = 0
global @cancel_tgen: u32 = 0
global @fired_op: i32 = 0

data @d_a = "A"
data @d_b1 = "B1"
data @d_b2 = "B2"
data @d_c = "C"

func @op_done(%env: ref DoneEnv, %op: i32, %status: i32, %value: i32) -> void {
entry:
  %c: ref OpCell = getfield DoneEnv.cell %env
  setfield OpCell.status %c, %status
  setfield OpCell.value %c, %value
  %t: bool = const true
  setfield OpCell.done %c, %t
  %id: u32 = getfield OpCell.wid %c
  %gen: u32 = getfield OpCell.wgen %c
  call @oxi_sched_wake(%id, %gen)
  ret
}

func @task_cancel(%env: ref PollEnv) -> void {
entry:
  %f: ref Frame = getfield PollEnv.f %env
  %cc: ref OpCell? = getfield Frame.cell %f
  %is_n: bool = is_null %cc
  br_if %is_n, done(), cancel_op()
cancel_op:
  %op: i32 = getfield Frame.op %f
  %tc: i32 = global.get @timer_cap
  %st: i32 = call @timer_cancel(%tc, %op)
  %nul: ref OpCell? = null
  setfield Frame.cell %f, %nul
  br done()
done:
  ret
}

func @arm_sleep(%f: ref Frame, %dur: u32, %next_state: i32) -> i32 {
entry:
  %cell: ref OpCell = alloc OpCell
  retain %cell
  %cb: fn(i32, i32, i32) -> void = closure.new DoneEnv @op_done(%cell)
  %tc: i32 = global.get @timer_cap
  %bs: i32, %op: i32 = call @timer_sleep(%tc, %dur, %cb)
  %cz: i32 = const 0
  %ok0: bool = eq %bs, %cz
  br_if %ok0, save_arm(), arm_err()
arm_err:
  release %cell
  %rerr: i32 = const 1
  ret %rerr
save_arm:
  setfield Frame.op %f, %op
  %optc: ref OpCell? = opt %cell
  setfield Frame.cell %f, %optc
  setfield Frame.state %f, %next_state
  %wid: u32 = call @oxi_sched_cur_id()
  %wgen: u32 = call @oxi_sched_cur_gen()
  setfield OpCell.wid %cell, %wid
  setfield OpCell.wgen %cell, %wgen
  %rp: i32 = const 0
  ret %rp
}

func @task_poll(%env: ref PollEnv) -> i32 #async_poll #uncharged("entry", "check_wait", "park") {
entry:
  %f: ref Frame = getfield PollEnv.f %env
  %st: i32 = getfield Frame.state %f
  %z: i32 = const 0
  %is0: bool = eq %st, %z
  br_if %is0, start_first(), check_wait()
start_first:
  %ms: u32 = getfield Frame.ms1 %f
  %one: i32 = const 1
  %r0: i32 = call @arm_sleep(%f, %ms, %one)
  ret %r0
check_wait:
  %oc: ref OpCell? = getfield Frame.cell %f
  %c: ref OpCell = unopt %oc
  %done: bool = getfield OpCell.done %c
  br_if %done, resumed(), park()
park:
  %rp: i32 = const 0
  ret %rp
resumed:
  %opv: i32 = getfield Frame.op %f
  global.set @fired_op, %opv
  %nul: ref OpCell? = null
  setfield Frame.cell %f, %nul
  %cur_st: i32 = getfield Frame.state %f
  %one2: i32 = const 1
  %is1: bool = eq %cur_st, %one2
  br_if %is1, after_first(), finish()
after_first:
  %ms2: u32 = getfield Frame.ms2 %f
  %none_sentinel: u32 = const 4294967295
  %has2: bool = ne %ms2, %none_sentinel
  br_if %has2, log_mid_and_arm2(%ms2), finish()
log_mid_and_arm2(%d2: u32):
  %lgm: i32 = global.get @log_cap
  %lvlm: u8 = const 2
  %m1: str = str.const @d_b1
  call @log_write(%lgm, %lvlm, %m1)
  %two: i32 = const 2
  %r1: i32 = call @arm_sleep(%f, %d2, %two)
  ret %r1
finish:
  %lg: i32 = global.get @log_cap
  %lvl: u8 = const 2
  %tag: str = getfield Frame.tag %f
  call @log_write(%lg, %lvl, %tag)
  %rdone: i32 = const 1
  ret %rdone
}

func @spawn_timer_task(%tag: str, %ms1: u32, %ms2: u32) -> u64 {
entry:
  %nul: ref OpCell? = null
  %f: ref Frame = alloc Frame
  %z0: i32 = const 0
  %z1: i32 = const 0
  setfield.init Frame.state %f, %z0
  setfield.init Frame.op %f, %z1
  setfield.init Frame.cell %f, %nul
  setfield.init Frame.tag %f, %tag
  setfield.init Frame.ms1 %f, %ms1
  setfield.init Frame.ms2 %f, %ms2
  retain %f
  %p: fn() -> i32 = closure.new PollEnv @task_poll(%f)
  %c: fn() -> void = closure.new PollEnv @task_cancel(%f)
  %pk: u64 = call @oxi_sched_spawn(%p, %c)
  ret %pk
}

export func @setup(%cancel_c: bool) -> void {
entry:
  %ta: str = str.const @d_a
  %d100: u32 = const 100
  %none_a: u32 = const 4294967295
  %pa: u64 = call @spawn_timer_task(%ta, %d100, %none_a)
  %tb: str = str.const @d_b2
  ; Task B sleeps 50ms, logs "B1", then sleeps 0ms (same 50ms timestamp!), logs "B2".
  %d50: u32 = const 50
  %d0: u32 = const 0
  %pb: u64 = call @spawn_timer_task(%tb, %d50, %d0)
  %tc_str: str = str.const @d_c
  %d80: u32 = const 80
  %none_c: u32 = const 4294967295
  %pc: u64 = call @spawn_timer_task(%tc_str, %d80, %none_c)
  %cid: u32 = conv.wrap %pc
  %sh: u64 = const 32
  %cgen_u64: u64 = shr %pc, %sh
  %cgen: u32 = conv.wrap %cgen_u64
  global.set @cancel_tid, %cid
  global.set @cancel_tgen, %cgen
  br_if %cancel_c, do_cancel(), done()
do_cancel:
  call @oxi_sched_cancel(%cid, %cgen)
  br done()
done:
  ret
}

export func @check_cancel_edge_cases() -> i32 {
entry:
  %tc: i32 = global.get @timer_cap
  %fop: i32 = global.get @fired_op
  ; Cancelling an already-delivered op is an idempotent no-op (status 0).
  %st1: i32 = call @timer_cancel(%tc, %fop)
  ; Cancelling a bogus handle returns Denied (status 2).
  %bogus: i32 = const 999999
  %st2: i32 = call @timer_cancel(%tc, %bogus)
  %z0: i32 = const 0
  %two: i32 = const 2
  %ok1: bool = eq %st1, %z0
  %ok2: bool = eq %st2, %two
  %both: bool = and %ok1, %ok2
  %one: i32 = const 1
  %z1: i32 = const 0
  %r: i32 = select %both, %one, %z1
  ret %r
}

export func @live() -> u32 {
entry:
  %n: u32 = call @oxi_sched_live_tasks()
  ret %n
}

func @main(%log: i32, %timer: i32) -> void {
entry:
  global.set @log_cap, %log
  global.set @timer_cap, %timer
  ret
}
"#;

    let verify_case = |debug_rt: bool| {
        let wasm = compile_ir(ir, debug_rt);
        // Case 1: cancel C explicitly before timer matures; B runs two stages at t=50, A runs at t=100.
        let clock = VirtualClock::new(0);
        let (mut rt, sink, ctrl) = runtime_with_timer(&wasm, clock.clone());
        rt.call_export("setup", &[Value::I32(1)]).unwrap();
        // C was cancelled synchronously, leaving 2 sleeping timers (A@100, B@50).
        assert_eq!(ctrl.pending_count(), 2);
        assert_eq!(rt.call_export("live", &[]).unwrap(), vec![Value::I32(2)]);

        drive_virtual_clock(&mut rt, &ctrl, &clock, 64).unwrap();
        assert_eq!(clock.now_ms(), 100);
        assert_eq!(ctrl.pending_count(), 0);
        assert_eq!(rt.call_export("live", &[]).unwrap(), vec![Value::I32(0)]);
        let msgs: Vec<_> = sink.lines().into_iter().map(|l| l.msg).collect();
        // C must never have completed; B2 finished at t=50 (sleep(0)) before A at t=100.
        assert_eq!(msgs, vec!["B1", "B2", "A"]);
        assert_eq!(
            rt.call_export("check_cancel_edge_cases", &[]).unwrap(),
            vec![Value::I32(1)]
        );
        assert_eq!(rt.deinit().unwrap(), 0);

        // Case 2: teardown (`deinit`) while ALL 3 timers are still parked ->
        // `oxi_sched_deinit` cancels every live task -> `op_cancel` queues every closure ->
        // `Runtime::deinit` releases all of them -> 0 live objects under debug runtime!
        let clock2 = VirtualClock::new(0);
        let (mut rt2, _, ctrl2) = runtime_with_timer(&wasm, clock2);
        rt2.call_export("setup", &[Value::I32(0)]).unwrap();
        assert_eq!(ctrl2.pending_count(), 3);
        assert_eq!(rt2.deinit().unwrap(), 0);
        assert_eq!(ctrl2.pending_count(), 0);
    };

    verify_case(false);
    #[cfg(feature = "debug-runtime")]
    verify_case(true);
}

#[test]
fn fuel_waiting_is_free_and_wake_order_independent() {
    let ir = r#"oxiir 1
module "fuel_async"

import @timer_sleep = "host:timer@1" "sleep_begin" (i32, u32, fn(i32, i32, i32) -> void) -> (i32, i32)
import @oxi_sched_spawn = "oxi:rt" "oxi_sched_spawn" (fn() -> i32, fn() -> void) -> u64
import @oxi_sched_wake = "oxi:rt" "oxi_sched_wake" (u32, u32) -> void
import @oxi_sched_cur_id = "oxi:rt" "oxi_sched_cur_id" () -> u32
import @oxi_sched_cur_gen = "oxi:rt" "oxi_sched_cur_gen" () -> u32

type OpCell #acyclic = struct { done: bool, status: i32, value: i32, wid: u32, wgen: u32 }
type DoneEnv #acyclic = closure { cell: ref OpCell }
type Frame = struct { armed: bool, op: i32, cell: ref OpCell?, delay: u32, work_iters: i32 }
type PollEnv = closure { f: ref Frame }

global @timer_cap: i32 = 0
global @acc: i32 = 0

func @op_done(%env: ref DoneEnv, %op: i32, %status: i32, %value: i32) -> void {
entry:
  %c: ref OpCell = getfield DoneEnv.cell %env
  setfield OpCell.status %c, %status
  setfield OpCell.value %c, %value
  %t: bool = const true
  setfield OpCell.done %c, %t
  %id: u32 = getfield OpCell.wid %c
  %gen: u32 = getfield OpCell.wgen %c
  call @oxi_sched_wake(%id, %gen)
  ret
}

func @noop_cancel(%env: ref PollEnv) -> void {
entry:
  ret
}

func @worker_poll(%env: ref PollEnv) -> i32 #async_poll #uncharged("entry", "arm", "park") {
entry:
  %f: ref Frame = getfield PollEnv.f %env
  %a: bool = getfield Frame.armed %f
  br_if %a, check(), arm()
arm:
  %cell: ref OpCell = alloc OpCell
  retain %cell
  %cb: fn(i32, i32, i32) -> void = closure.new DoneEnv @op_done(%cell)
  %tc: i32 = global.get @timer_cap
  %d: u32 = getfield Frame.delay %f
  %bs: i32, %op: i32 = call @timer_sleep(%tc, %d, %cb)
  %oc: ref OpCell? = opt %cell
  setfield Frame.cell %f, %oc
  setfield Frame.op %f, %op
  %tr: bool = const true
  setfield Frame.armed %f, %tr
  br check()
check:
  %cc: ref OpCell? = getfield Frame.cell %f
  %c: ref OpCell = unopt %cc
  %done: bool = getfield OpCell.done %c
  br_if %done, work(), park()
park:
  %wid: u32 = call @oxi_sched_cur_id()
  %wgen: u32 = call @oxi_sched_cur_gen()
  setfield OpCell.wid %c, %wid
  setfield OpCell.wgen %c, %wgen
  %rp: i32 = const 0
  ret %rp
work:
  %n: i32 = getfield Frame.work_iters %f
  %zi: i32 = const 0
  %zs: i32 = const 0
  br loop(%zi, %zs)
loop(%i: i32, %s: i32):
  %more: bool = lt %i, %n
  br_if %more, body(%i, %s), fin(%s)
body(%bi: i32, %bacc: i32):
  %ns: i32 = add %bacc, %bi
  %one: i32 = const 1
  %ni: i32 = add %bi, %one
  br loop(%ni, %ns)
fin(%fs: i32):
  %cur: i32 = global.get @acc
  %nxt: i32 = add %cur, %fs
  global.set @acc, %nxt
  %nul: ref OpCell? = null
  setfield Frame.cell %f, %nul
  %rd: i32 = const 1
  ret %rd
}

export func @run_pair(%d1: u32, %d2: u32) -> void {
entry:
  %nul1: ref OpCell? = null
  %f1: ref Frame = alloc Frame
  %fls1: bool = const false
  %z1: i32 = const 0
  %w1: i32 = const 10
  setfield.init Frame.armed %f1, %fls1
  setfield.init Frame.op %f1, %z1
  setfield.init Frame.cell %f1, %nul1
  setfield.init Frame.delay %f1, %d1
  setfield.init Frame.work_iters %f1, %w1
  retain %f1
  %p1: fn() -> i32 = closure.new PollEnv @worker_poll(%f1)
  %c1: fn() -> void = closure.new PollEnv @noop_cancel(%f1)
  %pk1: u64 = call @oxi_sched_spawn(%p1, %c1)

  %nul2: ref OpCell? = null
  %f2: ref Frame = alloc Frame
  %fls2: bool = const false
  %z2: i32 = const 0
  %w2: i32 = const 10
  setfield.init Frame.armed %f2, %fls2
  setfield.init Frame.op %f2, %z2
  setfield.init Frame.cell %f2, %nul2
  setfield.init Frame.delay %f2, %d2
  setfield.init Frame.work_iters %f2, %w2
  retain %f2
  %p2: fn() -> i32 = closure.new PollEnv @worker_poll(%f2)
  %c2: fn() -> void = closure.new PollEnv @noop_cancel(%f2)
  %pk2: u64 = call @oxi_sched_spawn(%p2, %c2)
  ret
}

export func @get_acc() -> i32 {
entry:
  %v: i32 = global.get @acc
  ret %v
}

func @main(%timer: i32) -> void {
entry:
  global.set @timer_cap, %timer
  ret
}
"#;

    let wasm = compile_ir(ir, false);
    let run_with_delays = |d1: u32, d2: u32| -> (i32, u64) {
        let clock = VirtualClock::new(0);
        let (mut rt, _, ctrl) = runtime_with_timer(&wasm, clock.clone());
        rt.call_export("run_pair", &[Value::I32(d1 as i32), Value::I32(d2 as i32)])
            .unwrap();
        let mut total_fuel = rt.last_fuel_used();
        loop {
            let now = clock.now_ms();
            let stats = rt.pump().unwrap();
            total_fuel = total_fuel.saturating_add(rt.last_fuel_used());
            let next_tick = rt.tick(now as i64).unwrap();
            total_fuel = total_fuel.saturating_add(rt.last_fuel_used());
            if stats.released > 0
                || stats.delivered > 0
                || (next_tick >= 0 && (next_tick as u64) <= now)
                || ctrl.has_due()
            {
                continue;
            }
            match ctrl.next_deadline_ms() {
                None => break,
                Some(ms) => clock.advance_to(ms),
            }
        }
        let acc = match rt.call_export("get_acc", &[]).unwrap().as_slice() {
            [Value::I32(v)] => *v,
            other => panic!("unexpected acc: {other:?}"),
        };
        assert_eq!(rt.deinit().unwrap(), 0);
        (acc, total_fuel)
    };

    // Short sleep vs very long sleep: waiting consumes zero fuel!
    let (acc_short, fuel_short) = run_with_delays(10, 20);
    let (acc_long, fuel_long) = run_with_delays(10_000, 20_000);
    // Reversed wake order (d1 > d2 vs d1 < d2): fuel is invariant!
    let (acc_rev, fuel_rev) = run_with_delays(20_000, 10_000);
    assert_eq!(acc_short, 90);
    assert_eq!(acc_long, 90);
    assert_eq!(acc_rev, 90);
    assert_eq!(fuel_short, fuel_long);
    assert_eq!(fuel_short, fuel_rev);
}

#[test]
fn stub_mode_refuses_async_scheduler() {
    let mut m = oxiscript_ir::Module {
        name: "stub_refused".into(),
        ..Default::default()
    };
    oxiscript_ir::async_rt::add_async_runtime_decls(&mut m);
    let opts = CompileOptions {
        runtime: RuntimeMode::Stub,
        ..CompileOptions::default()
    };
    let err = compile(&m, &opts).unwrap_err();
    assert!(err.0.iter().any(|d| d.code == E_CONFIG));
}

#[test]
fn non_async_module_has_same_memory_pages_as_pre_a1() {
    // Baseline measured pre-A1 for a minimal linked `oxiscript-rc` module: 2 pages (128 KiB:
    // 64 KiB shadow stack + runtime static data + initial heap remainder).
    const PRE_A1_MIN_PAGES: usize = 2;

    let plain_ir = r#"oxiir 1
module "plain_non_async"

import @log_write = "host:log@1" "write" (i32, u8, str) -> void
data @msg = "hello"

func @main(%log: i32) -> void {
entry:
  %lvl: u8 = const 2
  %s: str = str.const @msg
  call @log_write(%log, %lvl, %s)
  ret
}
"#;
    let plain_wasm = compile_ir(plain_ir, false);
    let (mut plain_rt, plain_sink, _) = runtime_with_timer(&plain_wasm, VirtualClock::new(0));
    assert_eq!(plain_rt.memory_pages(), PRE_A1_MIN_PAGES);
    assert_eq!(
        plain_sink.lines().into_iter().map(|l| l.msg).collect::<Vec<_>>(),
        vec!["hello"]
    );
    assert_eq!(plain_rt.deinit().unwrap(), 0);

    // A module that imports `oxi_sched_spawn` but never spawns pays the exact same 2 pages.
    let unspawned_async_ir = r#"oxiir 1
module "unspawned_async"

import @log_write = "host:log@1" "write" (i32, u8, str) -> void
import @oxi_sched_spawn = "oxi:rt" "oxi_sched_spawn" (fn() -> i32, fn() -> void) -> u64

type Env = closure {}
data @msg = "idle"

func @poll(%e: ref Env) -> i32 {
entry:
  %z: i32 = const 1
  ret %z
}

func @cancel(%e: ref Env) -> void {
entry:
  ret
}

export func @unused_spawn() -> u64 {
entry:
  %p: fn() -> i32 = closure.new Env @poll()
  %c: fn() -> void = closure.new Env @cancel()
  %pk: u64 = call @oxi_sched_spawn(%p, %c)
  ret %pk
}

func @main(%log: i32) -> void {
entry:
  %lvl: u8 = const 2
  %s: str = str.const @msg
  call @log_write(%log, %lvl, %s)
  ret
}
"#;
    let unspawned_wasm = compile_ir(unspawned_async_ir, false);
    let (mut idle_rt, idle_sink, _) = runtime_with_timer(&unspawned_wasm, VirtualClock::new(0));
    assert_eq!(idle_rt.memory_pages(), PRE_A1_MIN_PAGES);
    assert_eq!(
        idle_sink.lines().into_iter().map(|l| l.msg).collect::<Vec<_>>(),
        vec!["idle"]
    );
    assert_eq!(idle_rt.deinit().unwrap(), 0);
}

#[test]
fn lazy_spawn_and_deinit_leak_free_in_debug_runtime() {
    let ir = r#"oxiir 1
module "lazy_spawn_deinit"

import @timer_sleep = "host:timer@1" "sleep_begin" (i32, u32, fn(i32, i32, i32) -> void) -> (i32, i32)
import @timer_cancel = "host:timer@1" "op_cancel" (i32, i32) -> i32
import @oxi_sched_spawn = "oxi:rt" "oxi_sched_spawn" (fn() -> i32, fn() -> void) -> u64
import @oxi_sched_wake = "oxi:rt" "oxi_sched_wake" (u32, u32) -> void
import @oxi_sched_cur_id = "oxi:rt" "oxi_sched_cur_id" () -> u32
import @oxi_sched_cur_gen = "oxi:rt" "oxi_sched_cur_gen" () -> u32
import @oxi_sched_live_tasks = "oxi:rt" "oxi_sched_live_tasks" () -> u32

type OpCell #acyclic = struct { done: bool, status: i32, value: i32, wid: u32, wgen: u32 }
type DoneEnv #acyclic = closure { cell: ref OpCell }
type Frame = struct { armed: bool, op: i32, cell: ref OpCell? }
type PollEnv = closure { f: ref Frame }

global @timer_cap: i32 = 0

func @op_done(%env: ref DoneEnv, %op: i32, %status: i32, %value: i32) -> void {
entry:
  %c: ref OpCell = getfield DoneEnv.cell %env
  setfield OpCell.status %c, %status
  setfield OpCell.value %c, %value
  %t: bool = const true
  setfield OpCell.done %c, %t
  %id: u32 = getfield OpCell.wid %c
  %gen: u32 = getfield OpCell.wgen %c
  call @oxi_sched_wake(%id, %gen)
  ret
}

func @task_poll(%env: ref PollEnv) -> i32 {
entry:
  %f: ref Frame = getfield PollEnv.f %env
  %armed: bool = getfield Frame.armed %f
  br_if %armed, check(), arm()
arm:
  %cell: ref OpCell = alloc OpCell
  retain %cell
  %cb: fn(i32, i32, i32) -> void = closure.new DoneEnv @op_done(%cell)
  %tc: i32 = global.get @timer_cap
  %d: u32 = const 500
  %bs: i32, %op: i32 = call @timer_sleep(%tc, %d, %cb)
  setfield Frame.op %f, %op
  %oc: ref OpCell? = opt %cell
  setfield Frame.cell %f, %oc
  %tr: bool = const true
  setfield Frame.armed %f, %tr
  br check()
check:
  %cc: ref OpCell? = getfield Frame.cell %f
  %c: ref OpCell = unopt %cc
  %done: bool = getfield OpCell.done %c
  br_if %done, fin(), park()
park:
  %wid: u32 = call @oxi_sched_cur_id()
  %wgen: u32 = call @oxi_sched_cur_gen()
  setfield OpCell.wid %c, %wid
  setfield OpCell.wgen %c, %wgen
  %p0: i32 = const 0
  ret %p0
fin:
  %nul: ref OpCell? = null
  setfield Frame.cell %f, %nul
  %p1: i32 = const 1
  ret %p1
}

func @task_cancel(%env: ref PollEnv) -> void {
entry:
  %f: ref Frame = getfield PollEnv.f %env
  %cc: ref OpCell? = getfield Frame.cell %f
  %is_n: bool = is_null %cc
  br_if %is_n, out(), cancel_op()
cancel_op:
  %op: i32 = getfield Frame.op %f
  %tc: i32 = global.get @timer_cap
  %st: i32 = call @timer_cancel(%tc, %op)
  %nul: ref OpCell? = null
  setfield Frame.cell %f, %nul
  br out()
out:
  ret
}

export func @spawn_batch(%n: i32) -> u32 {
entry:
  %z: i32 = const 0
  br loop(%z)
loop(%i: i32):
  %more: bool = lt %i, %n
  br_if %more, body(%i), done()
body(%bi: i32):
  %nul: ref OpCell? = null
  %f: ref Frame = alloc Frame
  %fls: bool = const false
  %z0: i32 = const 0
  setfield.init Frame.armed %f, %fls
  setfield.init Frame.op %f, %z0
  setfield.init Frame.cell %f, %nul
  retain %f
  %p: fn() -> i32 = closure.new PollEnv @task_poll(%f)
  %c: fn() -> void = closure.new PollEnv @task_cancel(%f)
  %pk: u64 = call @oxi_sched_spawn(%p, %c)
  %one: i32 = const 1
  %ni: i32 = add %bi, %one
  br loop(%ni)
done:
  %live: u32 = call @oxi_sched_live_tasks()
  ret %live
}

func @main(%timer: i32) -> void {
entry:
  global.set @timer_cap, %timer
  ret
}
"#;

    let check = |debug_rt: bool| {
        let wasm = compile_ir(ir, debug_rt);
        let clock = VirtualClock::new(0);
        let (mut rt, _, ctrl) = runtime_with_timer(&wasm, clock);
        // Before any spawn, 0 pending timers and lazy scheduler is unallocated.
        assert_eq!(ctrl.pending_count(), 0);
        // Spawn 20 tasks (forces lazy alloc 16 + grow to 32), all park on timers.
        assert_eq!(
            rt.call_export("spawn_batch", &[Value::I32(20)]).unwrap(),
            vec![Value::I32(20)]
        );
        assert_eq!(ctrl.pending_count(), 20);
        // Teardown cancels all 20 parked tasks, cancels their timers, releases all closures,
        // and frees the scheduler buffer cleanly with zero live objects.
        assert_eq!(rt.deinit().unwrap(), 0);
        assert_eq!(ctrl.pending_count(), 0);

        // Restarting after deinit works identically and stays leak-free.
        rt.restart().unwrap();
        assert_eq!(
            rt.call_export("spawn_batch", &[Value::I32(4)]).unwrap(),
            vec![Value::I32(4)]
        );
        assert_eq!(rt.deinit().unwrap(), 0);
    };

    check(false);
    #[cfg(feature = "debug-runtime")]
    check(true);
}
