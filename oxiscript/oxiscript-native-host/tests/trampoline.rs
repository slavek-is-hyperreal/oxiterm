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
