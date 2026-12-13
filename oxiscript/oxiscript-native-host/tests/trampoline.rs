#![allow(clippy::format_collect, clippy::match_same_arms, clippy::implicit_clone, clippy::map_unwrap_or, clippy::case_sensitive_file_extension_comparisons, clippy::redundant_closure_for_method_calls, clippy::used_underscore_binding, clippy::doc_markdown, clippy::needless_pass_by_value)]
//! The trampoline against hostile arguments a typed OxiScript program cannot produce but a hand-made
//! wasm module can: every rule of `oxiscript-runtime/src/host.rs` (make_import) must hold here.

use oxiscript_native_host::*;
use std::ffi::CString;

struct Open {
    handles: [u32; 2],
    ids: [u32; 5],
    // keep the strings alive
    _keep: Vec<CString>,
}

// import ids in the order opened below
const LOG_WRITE: u32 = 0;
const ST_OPEN: u32 = 1;
const ST_SET_I64: u32 = 2;
const ST_GET_I64: u32 = 3;
const ST_READ_STR: u32 = 4;

fn open() -> Open {
    let needs: Vec<CString> = ["host:log@1", "host:state@1"].iter().map(|s| CString::new(*s).unwrap()).collect();
    let mods: Vec<CString> = ["host:log@1", "host:state@1", "host:state@1", "host:state@1", "host:state@1"].iter().map(|s| CString::new(*s).unwrap()).collect();
    let names: Vec<CString> = ["write", "open", "set_i64", "get_i64", "read_str"].iter().map(|s| CString::new(*s).unwrap()).collect();
    let np: Vec<*const std::ffi::c_char> = needs.iter().map(|c| c.as_ptr()).collect();
    let mp: Vec<*const std::ffi::c_char> = mods.iter().map(|c| c.as_ptr()).collect();
    let fp: Vec<*const std::ffi::c_char> = names.iter().map(|c| c.as_ptr()).collect();
    let mut o = Open { handles: [0; 2], ids: [0; 5], _keep: vec![] };
    let rc = unsafe { oxih_open(np.as_ptr(), 2, mp.as_ptr(), fp.as_ptr(), 5, o.handles.as_mut_ptr(), o.ids.as_mut_ptr()) };
    assert_eq!(rc, 0);
    o._keep = needs.into_iter().chain(mods).chain(names).collect();
    o
}

fn call(id: u32, mem: &mut [u8], args: &[u64], nres: usize) -> (i32, Vec<u64>) {
    let mut res = vec![0u64; nres.max(1)];
    let rc = unsafe { oxih_call(id, mem.as_mut_ptr(), mem.len() as u64, args.as_ptr(), args.len() as u32, res.as_mut_ptr(), nres as u32) };
    (rc, res)
}

fn trap_line() -> String {
    oxih_t_trap(TRAP_HOST, 0);
    transcript().last().cloned().unwrap_or_default()
}

#[test]
fn hostile_arguments_to_log_write() {
    let o = open();
    let mut mem = vec![0u8; 65536];
    mem[2048..2053].copy_from_slice(b"hello");
    oxih_begin_turn();
    // a good call logs
    let (rc, _) = call(LOG_WRITE, &mut mem, &[u64::from(o.handles[0]), 2, 2048, 5], 0);
    assert_eq!(rc, 0);
    oxih_end_turn();
    assert_eq!(transcript(), vec!["log 2 hello".to_string()]);

    // pointer into the reserved low memory
    let (rc, _) = call(LOG_WRITE, &mut mem, &[u64::from(o.handles[0]), 2, 16, 5], 0);
    assert_eq!(rc, 1);
    assert!(trap_line().contains("OXS-E0423"), "{}", trap_line());
    // region beyond memory
    let (rc, _) = call(LOG_WRITE, &mut mem, &[u64::from(o.handles[0]), 2, 65530, 100], 0);
    assert_eq!(rc, 1);
    assert!(trap_line().contains("OXS-E0423"));
    // wrapping pointer + length
    let (rc, _) = call(LOG_WRITE, &mut mem, &[u64::from(o.handles[0]), 2, 0xFFFF_FFF0, 0x20], 0);
    assert_eq!(rc, 1);
    // payload above the cap (64 KiB)
    let (rc, _) = call(LOG_WRITE, &mut mem, &[u64::from(o.handles[0]), 2, 2048, 65537], 0);
    assert_eq!(rc, 1);
    // invalid UTF-8
    mem[3000] = 0xff;
    mem[3001] = 0xfe;
    let (rc, _) = call(LOG_WRITE, &mut mem, &[u64::from(o.handles[0]), 2, 3000, 2], 0);
    assert_eq!(rc, 1);
    // non-canonical u8 level
    let (rc, _) = call(LOG_WRITE, &mut mem, &[u64::from(o.handles[0]), 300, 2048, 5], 0);
    assert_eq!(rc, 1);
    // empty string: pointer ignored
    let (rc, _) = call(LOG_WRITE, &mut mem, &[u64::from(o.handles[0]), 2, 0, 0], 0);
    assert_eq!(rc, 0);
    // forged capability handle on a function without a status result: a trap (HostDenied)
    let (rc, _) = call(LOG_WRITE, &mut mem, &[0x1234_5678, 2, 2048, 5], 0);
    assert_eq!(rc, 1);
    assert!(trap_line().contains("OXS-E0424 host_denied host:log@1.write"), "{}", trap_line());
    // the handle of the other capability is not valid for this one
    let (rc, _) = call(LOG_WRITE, &mut mem, &[u64::from(o.handles[1]), 2, 2048, 5], 0);
    assert_eq!(rc, 1);
    // negative handle (bit 31 set)
    let (rc, _) = call(LOG_WRITE, &mut mem, &[0x8000_0001, 2, 2048, 5], 0);
    assert_eq!(rc, 1);
}

#[test]
fn state_results_statuses_and_out_buffer() {
    let o = open();
    let mut mem = vec![0u8; 65536];
    mem[2048..2051].copy_from_slice(b"key");
    oxih_begin_turn();
    let st = u64::from(o.handles[1]);
    // forged capability handle on a function WITH a status result: status 2 (denied), results zeroed, no trap
    let (rc, r) = call(ST_OPEN, &mut mem, &[0xdead_beef, 2048, 3], 2);
    assert_eq!(rc, 0);
    assert_eq!(r[0], 2, "STATUS_DENIED");
    // open + set + get
    let (rc, r) = call(ST_OPEN, &mut mem, &[st, 2048, 3], 2);
    assert_eq!((rc, r[0]), (0, 0));
    let slot = r[1];
    let (rc, r) = call(ST_SET_I64, &mut mem, &[st, slot, 77u64], 1);
    assert_eq!((rc, r[0]), (0, 0));
    let (rc, r) = call(ST_GET_I64, &mut mem, &[st, slot], 2);
    assert_eq!((rc, r[0], r[1]), (0, 0, 77));
    // forged slot: a status function answers denied (status 2), it does not trap
    let (rc, r) = call(ST_GET_I64, &mut mem, &[st, 0x7777_7777], 2);
    assert_eq!((rc, r[0]), (0, 2));
    // read_str of an i64 value: type mismatch (17)
    let (rc, r) = call(ST_READ_STR, &mut mem, &[st, slot, 4096, 16], 2);
    assert_eq!((rc, r[0]), (0, 17));
    // out-buffer outside memory is refused before the capability runs
    let (rc, _) = call(ST_READ_STR, &mut mem, &[st, slot, 65530, 100], 2);
    assert_eq!(rc, 1);
    // empty key is a limit status (18), a 300-byte key too
    let (rc, r) = call(ST_OPEN, &mut mem, &[st, 0, 0], 2);
    assert_eq!((rc, r[0]), (0, 18));
}

#[test]
fn open_refuses_what_it_does_not_provide() {
    let needs = [CString::new("host:ui@1").unwrap()];
    let np = [needs[0].as_ptr()];
    let mut h = [0u32; 1];
    let mut ids = [0u32; 1];
    let rc = unsafe { oxih_open(np.as_ptr(), 1, std::ptr::null(), std::ptr::null(), 0, h.as_mut_ptr(), ids.as_mut_ptr()) };
    assert_ne!(rc, 0);
}

#[test]
fn unlimited_mode_prevents_host_call_out_of_fuel_trap() {
    let o = open();
    let mut mem = vec![0u8; 65536];
    mem[2048..2053].copy_from_slice(b"hello");
    let mut budget: i64 = 0;
    let mut unlimited: i32 = 0;
    oxih_set_budget_ptr(&raw mut budget);
    oxih_set_unlimited_ptr(&raw mut unlimited);

    // Finite mode with tiny budget traps OutOfFuel.
    oxih_reset_budget(10);
    oxih_set_unlimited(0);
    assert_eq!(unlimited, 0);
    oxih_begin_turn();
    let (rc, _) = call(LOG_WRITE, &mut mem, &[u64::from(o.handles[0]), 2, 2048, 5], 0);
    assert_eq!(rc, 1);
    assert_eq!(trap_line(), "trap OXS-E0420 out_of_fuel");
    oxih_end_turn();

    // Unlimited mode with small remaining budget refills instead of trapping.
    oxih_reset_budget(10);
    oxih_set_unlimited(1);
    assert_eq!(unlimited, 1);
    oxih_begin_turn();
    let (rc, _) = call(LOG_WRITE, &mut mem, &[u64::from(o.handles[0]), 2, 2048, 5], 0);
    assert_eq!(rc, 0);
    oxih_end_turn();
    assert!(budget > 10, "budget should be refilled in unlimited mode, got {budget}");

    oxih_set_budget_ptr(std::ptr::null_mut());
    oxih_set_unlimited_ptr(std::ptr::null_mut());
}

#[test]
#[allow(clippy::too_many_lines)]
fn timer_provider_statuses_cancel_and_pump_budget() {
    let needs: Vec<CString> = ["host:timer@1"].iter().map(|s| CString::new(*s).unwrap()).collect();
    let mods: Vec<CString> = ["host:timer@1", "host:timer@1"].iter().map(|s| CString::new(*s).unwrap()).collect();
    let names: Vec<CString> = ["sleep_begin", "op_cancel"].iter().map(|s| CString::new(*s).unwrap()).collect();
    let np: Vec<*const std::ffi::c_char> = needs.iter().map(|c| c.as_ptr()).collect();
    let mp: Vec<*const std::ffi::c_char> = mods.iter().map(|c| c.as_ptr()).collect();
    let fp: Vec<*const std::ffi::c_char> = names.iter().map(|c| c.as_ptr()).collect();
    let mut handles = [0u32; 1];
    let mut ids = [0u32; 2];
    let rc = unsafe {
        oxih_open_clock(np.as_ptr(), 1, mp.as_ptr(), fp.as_ptr(), 2, handles.as_mut_ptr(), ids.as_mut_ptr(), 1)
    };
    assert_eq!(rc, 0);

    let mut mem = vec![0u8; 65536];
    let timer_h = u64::from(handles[0]);
    let mut eff_fuel = 0u64;
    let mut eff_pump = 0u64;
    let mut eff_unl = 0i32;
    let mut eff_pages = 0u32;
    assert_eq!(
        unsafe {
            oxih_resolve_limits(
                0,
                0,
                0,
                0,
                0,
                0,
                100,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                1,
                &raw mut eff_fuel,
                &raw mut eff_pump,
                &raw mut eff_unl,
                &raw mut eff_pages,
            )
        },
        0
    );

    oxih_begin_turn();
    // Forged capability handle -> status 2 (STATUS_DENIED), no trap.
    let (rc, r) = call(0, &mut mem, &[0xDEAD_BEEF, 10, 111], 2);
    assert_eq!((rc, r[0]), (0, 2));
    // Forged op handle to op_cancel -> status 2 (STATUS_DENIED), no trap.
    let (rc, r_bad_cancel) = call(1, &mut mem, &[timer_h, 0xDEAD_BEEF], 1);
    assert_eq!((rc, r_bad_cancel[0]), (0, 2));

    // Start two timers at 10ms, cancel a third before deadline -> cancel queues closure release.
    let (rc, r1) = call(0, &mut mem, &[timer_h, 10, 1001], 2);
    assert_eq!((rc, r1[0]), (0, 0));
    let op1 = r1[1];

    let (rc, r2) = call(0, &mut mem, &[timer_h, 10, 1002], 2);
    assert_eq!((rc, r2[0]), (0, 0));
    let op2 = r2[1];

    let (rc, r3) = call(0, &mut mem, &[timer_h, 25, 1003], 2);
    assert_eq!((rc, r3[0]), (0, 0));
    let op3 = r3[1];

    let (rc, rc_cancel) = call(1, &mut mem, &[timer_h, op3], 1);
    assert_eq!((rc, rc_cancel[0]), (0, 0));
    // Idempotent second cancel -> status 0, no second release.
    let (rc, rc_cancel2) = call(1, &mut mem, &[timer_h, op3], 1);
    assert_eq!((rc, rc_cancel2[0]), (0, 0));
    oxih_end_turn();

    // First pump at t=0 delivers release of op3's cancelled closure 1003, then stops (op1/op2 at t=10).
    let mut rel_ptr = 0u32;
    let mut cb_name: *const std::ffi::c_char = std::ptr::null();
    let mut args = [OxiArg { ty: 0, bits: 0 }; 16];
    let mut nargs = 0u32;
    let op = unsafe {
        oxih_pump_begin(
            mem.as_mut_ptr(),
            mem.len() as u64,
            1024,
            4096,
            &raw mut rel_ptr,
            &raw mut cb_name,
            args.as_mut_ptr(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_RELEASE);
    assert_eq!(rel_ptr, 1003);
    let op = unsafe {
        oxih_pump_step(
            10,
            mem.as_mut_ptr(),
            mem.len() as u64,
            1024,
            4096,
            &raw mut rel_ptr,
            &raw mut cb_name,
            args.as_mut_ptr(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_DONE);
    assert_eq!(oxih_pump_did_work(), 1);

    // Since work ran at t=0, after_turn yields another turn at t=0 before advancing virtual clock.
    let mut wait_ms = 0u64;
    assert_eq!(unsafe { oxih_timer_after_turn(0, -1, &raw mut wait_ms) }, OXI_TURN_CONTINUE);
    assert_eq!(oxih_timer_now_ms(), 0);

    // Quiescent pump at t=0 -> after_turn jumps virtual clock to 10ms.
    let op = unsafe {
        oxih_pump_begin(
            mem.as_mut_ptr(),
            mem.len() as u64,
            1024,
            4096,
            &raw mut rel_ptr,
            &raw mut cb_name,
            args.as_mut_ptr(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_DONE);
    assert_eq!(oxih_pump_did_work(), 0);
    assert_eq!(unsafe { oxih_timer_after_turn(0, -1, &raw mut wait_ms) }, OXI_TURN_CONTINUE);
    assert_eq!(oxih_timer_now_ms(), 10);

    // At t=10, op1 and op2 are both due. Report spent == eff_pump after op1 so pump cuts off cleanly
    // before op2, then finishes op2 on the next turn.
    let op = unsafe {
        oxih_pump_begin(
            mem.as_mut_ptr(),
            mem.len() as u64,
            1024,
            4096,
            &raw mut rel_ptr,
            &raw mut cb_name,
            args.as_mut_ptr(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_CALL);
    let cb_label = unsafe { std::ffi::CStr::from_ptr(cb_name) }.to_str().unwrap();
    assert_eq!(cb_label, "cb:host:timer@1.Timer.Done");
    assert_eq!(nargs, 4);
    assert_eq!((args[0].bits, args[1].bits, args[2].bits), (1001, op1, 0));

    let op = unsafe {
        oxih_pump_step(
            eff_pump,
            mem.as_mut_ptr(),
            mem.len() as u64,
            1024,
            4096,
            &raw mut rel_ptr,
            &raw mut cb_name,
            args.as_mut_ptr(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_DONE);
    assert_eq!(unsafe { oxih_timer_after_turn(10, -1, &raw mut wait_ms) }, OXI_TURN_CONTINUE);

    // Next turn delivers op1's release (queued during is_event_valid(op1)) alternating with op2's call.
    let op = unsafe {
        oxih_pump_begin(
            mem.as_mut_ptr(),
            mem.len() as u64,
            1024,
            4096,
            &raw mut rel_ptr,
            &raw mut cb_name,
            args.as_mut_ptr(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_RELEASE);
    assert_eq!(rel_ptr, 1001);
    let op = unsafe {
        oxih_pump_step(
            5,
            mem.as_mut_ptr(),
            mem.len() as u64,
            1024,
            4096,
            &raw mut rel_ptr,
            &raw mut cb_name,
            args.as_mut_ptr(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_CALL);
    assert_eq!((args[0].bits, args[1].bits, args[2].bits), (1002, op2, 0));
    let op = unsafe {
        oxih_pump_step(
            5,
            mem.as_mut_ptr(),
            mem.len() as u64,
            1024,
            4096,
            &raw mut rel_ptr,
            &raw mut cb_name,
            args.as_mut_ptr(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_DONE);
    assert_eq!(unsafe { oxih_timer_after_turn(10, -1, &raw mut wait_ms) }, OXI_TURN_CONTINUE);

    // Next turn releases op2's closure 1002, then quiescent turn reaches OXI_TURN_DONE.
    let op = unsafe {
        oxih_pump_begin(
            mem.as_mut_ptr(),
            mem.len() as u64,
            1024,
            4096,
            &raw mut rel_ptr,
            &raw mut cb_name,
            args.as_mut_ptr(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_RELEASE);
    assert_eq!(rel_ptr, 1002);
    let op = unsafe {
        oxih_pump_step(
            5,
            mem.as_mut_ptr(),
            mem.len() as u64,
            1024,
            4096,
            &raw mut rel_ptr,
            &raw mut cb_name,
            args.as_mut_ptr(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_DONE);
    assert_eq!(unsafe { oxih_timer_after_turn(10, -1, &raw mut wait_ms) }, OXI_TURN_CONTINUE);

    let op = unsafe {
        oxih_pump_begin(
            mem.as_mut_ptr(),
            mem.len() as u64,
            1024,
            4096,
            &raw mut rel_ptr,
            &raw mut cb_name,
            args.as_mut_ptr(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_DONE);
    assert_eq!(oxih_pump_did_work(), 0);
    assert_eq!(unsafe { oxih_timer_after_turn(10, -1, &raw mut wait_ms) }, OXI_TURN_DONE);

    // Queued deinit release draining works cleanly too.
    let (rc, r4) = call(0, &mut mem, &[timer_h, 5, 1004], 2);
    assert_eq!((rc, r4[0]), (0, 0));
    let (rc, _) = call(1, &mut mem, &[timer_h, r4[1]], 1);
    assert_eq!(rc, 0);
    let mut out_rel = 0u32;
    assert_eq!(unsafe { oxih_deinit_next_release(&raw mut out_rel) }, 1);
    assert_eq!(out_rel, 1004);
    assert_eq!(unsafe { oxih_deinit_next_release(&raw mut out_rel) }, 0);

    // Exhaust max_pending_ops (256) -> 257th sleep_begin returns status 18 (STATUS_LIMIT)
    // and queues its closure for release.
    for idx in 0..256u64 {
        let (rc, rk) = call(0, &mut mem, &[timer_h, 1000, 2000 + idx], 2);
        assert_eq!((rc, rk[0]), (0, 0));
    }
    let (rc, r_lim) = call(0, &mut mem, &[timer_h, 1000, 9999], 2);
    assert_eq!((rc, r_lim[0], r_lim[1]), (0, 18, 0));
    assert_eq!(unsafe { oxih_deinit_next_release(&raw mut out_rel) }, 1);
    assert_eq!(out_rel, 9999);
    assert_eq!(unsafe { oxih_deinit_next_release(&raw mut out_rel) }, 0);
}
