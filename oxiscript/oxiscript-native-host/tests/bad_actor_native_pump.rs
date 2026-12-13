#![allow(
    clippy::doc_markdown,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::unreadable_literal,
    clippy::similar_names
)]
//! BAD ACTOR repro tests for `oxiscript-native-host` async scheduler pump (stage 8.4).
//!
//! Each `ba_np_*` test targets a concrete finding in `docs/stages/8.4/bad-actor-native-pump.md`
//! and fails without the corresponding fix.

use oxiscript_native_host::*;
use std::ffi::CString;
use std::time::{Duration, Instant};

struct StateEnv {
    handles: [u32; 2],
    _keep: Vec<CString>,
}

const ST_OPEN: u32 = 0;
const ST_SET_I64: u32 = 1;
const ST_WRITE_STR: u32 = 2;
const ST_READ_STR: u32 = 3;
const ST_WATCH: u32 = 4;

fn open_state_and_timer(virtual_clock: i32) -> StateEnv {
    let needs: Vec<CString> = ["host:state@1", "host:timer@1"]
        .iter()
        .map(|s| CString::new(*s).unwrap())
        .collect();
    let mods: Vec<CString> = [
        "host:state@1",
        "host:state@1",
        "host:state@1",
        "host:state@1",
        "host:state@1",
        "host:timer@1",
        "host:timer@1",
    ]
    .iter()
    .map(|s| CString::new(*s).unwrap())
    .collect();
    let names: Vec<CString> = [
        "open",
        "set_i64",
        "write_str",
        "read_str",
        "watch",
        "sleep_begin",
        "op_cancel",
    ]
    .iter()
    .map(|s| CString::new(*s).unwrap())
    .collect();
    let np: Vec<*const std::ffi::c_char> = needs.iter().map(|c| c.as_ptr()).collect();
    let mp: Vec<*const std::ffi::c_char> = mods.iter().map(|c| c.as_ptr()).collect();
    let fp: Vec<*const std::ffi::c_char> = names.iter().map(|c| c.as_ptr()).collect();
    let mut handles = [0u32; 2];
    let mut ids = [0u32; 7];
    let rc = unsafe {
        oxih_open_clock(
            np.as_ptr(),
            2,
            mp.as_ptr(),
            fp.as_ptr(),
            7,
            handles.as_mut_ptr(),
            ids.as_mut_ptr(),
            virtual_clock,
        )
    };
    assert_eq!(rc, 0);
    let keep = needs.into_iter().chain(mods).chain(names).collect();
    StateEnv { handles, _keep: keep }
}

const TM_SLEEP_BEGIN: u32 = 5;

fn call(id: u32, mem: &mut [u8], args: &[u64], nres: usize) -> (i32, Vec<u64>) {
    let mut res = vec![0u64; nres.max(1)];
    let rc = unsafe {
        oxih_call(
            id,
            mem.as_mut_ptr(),
            mem.len() as u64,
            args.as_ptr(),
            args.len() as u32,
            res.as_mut_ptr(),
            nres as u32,
        )
    };
    (rc, res)
}

/// BA-NP-01a: When `prepare_cb_delivery` rejects an event (e.g. `max_args` too small or
/// `out_args == NULL`), it must NOT corrupt guest scratch memory first.
/// BA-NP-01b: `prepare_cb_delivery` must validate the entire scratch region
/// (`scratch_ptr >= RESERVED_LOW_BYTES`, 8-byte aligned, `scratch_cap >= SCRATCH_MIN_CAP`,
/// `scratch_ptr + scratch_cap <= mem_len`), even when the payload is empty or short.
#[test]
fn ba_np_01_prepare_cb_delivery_does_not_corrupt_scratch_or_accept_bad_region() {
    let env = open_state_and_timer(1);
    let mut mem = vec![0xAAu8; 65536];
    let key = b"secret_key";
    mem[2048..2048 + key.len()].copy_from_slice(key);

    oxih_begin_turn();
    let st_h = u64::from(env.handles[0]);
    let (rc, r_open) = call(ST_OPEN, &mut mem, &[st_h, 2048, key.len() as u64], 2);
    assert_eq!((rc, r_open[0]), (0, 0));
    let slot = r_open[1];
    let (rc, _) = call(ST_WATCH, &mut mem, &[st_h, slot, 777], 0);
    assert_eq!(rc, 0);
    let (rc, r_set) = call(ST_SET_I64, &mut mem, &[st_h, slot, 1], 1);
    assert_eq!((rc, r_set[0]), (0, 0));
    oxih_end_turn();

    // Case 1: max_args = 2 is too small for OnChange(closure, slot, ptr, len) (4 args).
    // The event must be dropped WITHOUT touching mem[1024..1024+key.len()].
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
            2, // too small!
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_DONE, "undersized max_args must drop event");
    assert_eq!(
        &mem[1024..1024 + key.len()],
        &[0xAAu8; 10],
        "BA-NP-01: dropped event must not overwrite guest scratch memory"
    );

    // Case 2: scratch region extends past mem_len (scratch_ptr=64000, scratch_cap=4096 > 65536).
    oxih_begin_turn();
    let (rc, r_set) = call(ST_SET_I64, &mut mem, &[st_h, slot, 2], 1);
    assert_eq!((rc, r_set[0]), (0, 0));
    oxih_end_turn();
    let op = unsafe {
        oxih_pump_begin(
            mem.as_mut_ptr(),
            mem.len() as u64,
            64000,
            4096, // 64000 + 4096 = 68096 > 65536!
            &raw mut rel_ptr,
            &raw mut cb_name,
            args.as_mut_ptr(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(
        op, OXI_PUMP_DONE,
        "BA-NP-01: scratch region extending past mem_len must be rejected"
    );
    assert_eq!(
        &mem[64000..64000 + key.len()],
        &[0xAAu8; 10],
        "BA-NP-01: out-of-bounds scratch region must not be written"
    );

    // Case 3: scratch_ptr < RESERVED_LOW_BYTES (e.g. 16) or unaligned (1025) or cap < SCRATCH_MIN_CAP.
    for &(bad_ptr, bad_cap) in &[(16u32, 4096u32), (1025, 4096), (1024, 64)] {
        oxih_begin_turn();
        let (rc, r_set) = call(ST_SET_I64, &mut mem, &[st_h, slot, 3], 1);
        assert_eq!((rc, r_set[0]), (0, 0));
        oxih_end_turn();
        let op = unsafe {
            oxih_pump_begin(
                mem.as_mut_ptr(),
                mem.len() as u64,
                bad_ptr,
                bad_cap,
                &raw mut rel_ptr,
                &raw mut cb_name,
                args.as_mut_ptr(),
                16,
                &raw mut nargs,
            )
        };
        assert_eq!(
            op, OXI_PUMP_DONE,
            "BA-NP-01: bad scratch ({bad_ptr}, {bad_cap}) must be rejected"
        );
    }

    // Case 4: out_args == NULL with valid scratch must drop without touching memory.
    oxih_begin_turn();
    let (rc, r_set) = call(ST_SET_I64, &mut mem, &[st_h, slot, 4], 1);
    assert_eq!((rc, r_set[0]), (0, 0));
    oxih_end_turn();
    let op = unsafe {
        oxih_pump_begin(
            mem.as_mut_ptr(),
            mem.len() as u64,
            1024,
            4096,
            &raw mut rel_ptr,
            &raw mut cb_name,
            std::ptr::null_mut(),
            16,
            &raw mut nargs,
        )
    };
    assert_eq!(op, OXI_PUMP_DONE, "BA-NP-01: NULL out_args must drop event");
    assert_eq!(
        &mem[1024..1024 + key.len()],
        &[0xAAu8; 10],
        "BA-NP-01: NULL out_args must not overwrite guest scratch memory"
    );
}

/// BA-NP-02: Events targeting a missing `cb:` export (either via `oxih_set_cb_exports` or via
/// non-zero `last_rc` passed to `oxih_pump_step_rc`) must NOT count as `delivered`, must set
/// `oxih_pump_did_work() == 0`, must increment `dropped_events()`, and (when `cb_exports` is
/// registered) must drop before touching guest scratch memory.
#[test]
fn ba_np_02_missing_cb_export_and_step_rc_do_not_credit_delivered() {
    let env = open_state_and_timer(1);
    let mut mem = vec![0x5Au8; 65536];
    let key = b"no_cb_key";
    mem[6000..6000 + key.len()].copy_from_slice(key);
    let st_h = u64::from(env.handles[0]);

    // 1. Register empty cb_exports list -> OnChange must be dropped BEFORE writing scratch.
    unsafe { oxih_set_cb_exports(std::ptr::null(), 0) };
    oxih_begin_turn();
    let (rc, r_open) = call(ST_OPEN, &mut mem, &[st_h, 6000, key.len() as u64], 2);
    assert_eq!((rc, r_open[0]), (0, 0));
    let slot = r_open[1];
    let (rc, _) = call(ST_WATCH, &mut mem, &[st_h, slot, 555], 0);
    assert_eq!(rc, 0);
    let (rc, r_set) = call(ST_SET_I64, &mut mem, &[st_h, slot, 1], 1);
    assert_eq!((rc, r_set[0]), (0, 0));
    oxih_end_turn();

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
    assert_eq!(op, OXI_PUMP_DONE);
    assert_eq!(oxih_pump_did_work(), 0);
    assert_eq!(dropped_events(), 1);
    assert_eq!(&mem[1024..1024 + key.len()], &[0x5Au8; 9]);

    // 2. Without cb_exports registered (or if oxi_glue_call_cb returns rc=2 mismatch),
    // reporting non-zero rc to oxih_pump_step_rc must count as dropped, not delivered!
    let env2 = open_state_and_timer(1);
    let st_h2 = u64::from(env2.handles[0]);
    oxih_begin_turn();
    let (rc, r_open2) = call(ST_OPEN, &mut mem, &[st_h2, 6000, key.len() as u64], 2);
    assert_eq!((rc, r_open2[0]), (0, 0));
    let slot2 = r_open2[1];
    let (rc, _) = call(ST_WATCH, &mut mem, &[st_h2, slot2, 556], 0);
    assert_eq!(rc, 0);
    let (rc, r_set2) = call(ST_SET_I64, &mut mem, &[st_h2, slot2, 2], 1);
    assert_eq!((rc, r_set2[0]), (0, 0));
    oxih_end_turn();

    let op1 = unsafe {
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
    assert_eq!(op1, OXI_PUMP_CALL);
    let op2 = unsafe {
        oxih_pump_step_rc(
            0,
            2, // signature mismatch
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
    assert_eq!(op2, OXI_PUMP_DONE);
    assert_eq!(oxih_pump_did_work(), 0, "failed delivery must not set pump_did_work");
    assert_eq!(dropped_events(), 1, "failed delivery must increment dropped_events");
    let mut wait_ms = 0u64;
    assert_eq!(
        unsafe { oxih_timer_after_turn(0, -1, &raw mut wait_ms) },
        OXI_TURN_DONE,
        "failed delivery must not cause a spurious extra turn"
    );
}

/// BA-NP-03: `host:state.read_str` output payload must charge `len / bytes_per_fuel` fuel,
/// matching `oxiscript-runtime/src/host.rs`.
#[test]
fn ba_np_03_read_str_output_payload_charges_fuel() {
    let env = open_state_and_timer(1);
    let mut mem = vec![0u8; 65536];
    mem[2048..2051].copy_from_slice(b"big");
    let payload = vec![b'x'; 1600]; // 1600 / 16 = 100 fuel units
    mem[4096..4096 + payload.len()].copy_from_slice(&payload);

    let mut budget: i64 = 0;
    oxih_set_budget_ptr(&raw mut budget);
    oxih_set_unlimited(0);

    oxih_begin_turn();
    let st_h = u64::from(env.handles[0]);
    oxih_reset_budget(10_000);
    let (rc, r_open) = call(ST_OPEN, &mut mem, &[st_h, 2048, 3], 2);
    assert_eq!((rc, r_open[0]), (0, 0));
    let slot = r_open[1];
    let (rc, r_wr) = call(ST_WRITE_STR, &mut mem, &[st_h, slot, 4096, payload.len() as u64], 1);
    assert_eq!((rc, r_wr[0]), (0, 0));

    // Now measure read_str alone: host_call_fuel (200) + len/bytes_per_fuel (1600/16 = 100) = 300.
    oxih_reset_budget(10_000);
    let (rc, r_rd) = call(ST_READ_STR, &mut mem, &[st_h, slot, 8192, 4096], 2);
    assert_eq!((rc, r_rd[0], r_rd[1]), (0, 0, payload.len() as u64));
    let used = oxih_take_fuel_used();
    oxih_end_turn();
    oxih_set_budget_ptr(std::ptr::null_mut());

    assert_eq!(
        used, 300,
        "BA-NP-03: read_str must charge host_call_fuel (200) + 1600/16 (100) = 300, got {used}"
    );
}

/// BA-NP-04: Under `--virtual-clock` + `--unlimited-fuel`, `pump_wall_micros` (50 ms) must
/// still cut off a pump batch after a slow callback (matching `run_reference`), instead of
/// being bypassed by `st.use_pump_wall == false`.
#[test]
fn ba_np_04_virtual_clock_unlimited_fuel_still_enforces_pump_wall_micros() {
    let env = open_state_and_timer(1);
    let mut eff_fuel = 0u64;
    let mut eff_pump = 0u64;
    let mut eff_unl = 0i32;
    let mut eff_pages = 0u32;
    let rc = unsafe {
        oxih_resolve_limits(
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            1, // allow_unlimited
            1, // unlimited_fuel
            0,
            0,
            1, // has_timeout
            1, // fuel_enabled
            &raw mut eff_fuel,
            &raw mut eff_pump,
            &raw mut eff_unl,
            &raw mut eff_pages,
        )
    };
    assert_eq!(rc, 0);
    assert_eq!(eff_unl, 1);

    let mut mem = vec![0u8; 65536];
    let tm_h = u64::from(env.handles[1]);
    oxih_begin_turn();
    // Schedule two timers at 0 ms so both are immediately due in one pump batch.
    let (rc, r1) = call(TM_SLEEP_BEGIN, &mut mem, &[tm_h, 0, 101], 2);
    assert_eq!((rc, r1[0]), (0, 0));
    let (rc, r2) = call(TM_SLEEP_BEGIN, &mut mem, &[tm_h, 0, 102], 2);
    assert_eq!((rc, r2[0]), (0, 0));
    oxih_end_turn();

    let mut rel_ptr = 0u32;
    let mut cb_name: *const std::ffi::c_char = std::ptr::null();
    let mut args = [OxiArg { ty: 0, bits: 0 }; 16];
    let mut nargs = 0u32;
    let op1 = unsafe {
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
    assert_eq!(op1, OXI_PUMP_CALL);

    // Simulate callback 1 taking > 50 ms (default pump_wall_micros = 50_000 us).
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(65) {
        std::thread::sleep(Duration::from_millis(10));
    }

    // With pump_wall_micros enforced, the pump batch MUST yield here instead of delivering timer 2.
    let op2 = unsafe {
        oxih_pump_step(
            0,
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
    assert_eq!(
        op2, OXI_PUMP_DONE,
        "BA-NP-04: pump_wall_micros must cut off batch under virtual_clock + unlimited_fuel"
    );
}

/// BA-NP-07: `oxih_open_clock` must reject `n_needs > MAX_NEEDS` and NULL pointer arrays
/// cleanly with non-zero error codes (never panicking or dereferencing NULL).
#[test]
fn ba_np_07_open_clock_validates_null_pointers_and_max_needs() {
    let mut handles = [0u32; 64];
    let mut ids = [0u32; 1];

    // NULL needs with n_needs = 1 -> non-zero error (not UB/SIGSEGV).
    let rc = unsafe {
        oxih_open_clock(
            std::ptr::null(),
            1,
            std::ptr::null(),
            std::ptr::null(),
            0,
            handles.as_mut_ptr(),
            ids.as_mut_ptr(),
            1,
        )
    };
    assert_ne!(rc, 0);
    assert_ne!(rc, 100, "BA-NP-07: must return clean error code, not panic (100)");

    // NULL handles with n_needs = 1.
    let need = CString::new("host:log@1").unwrap();
    let needs = [need.as_ptr()];
    let rc = unsafe {
        oxih_open_clock(
            needs.as_ptr(),
            1,
            std::ptr::null(),
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            ids.as_mut_ptr(),
            1,
        )
    };
    assert_ne!(rc, 0);
    assert_ne!(rc, 100, "BA-NP-07: NULL handles must return clean error code, not panic");

    // n_needs > MAX_NEEDS (32) -> must return clean error code, not panic (100).
    let many_needs = [need.as_ptr(); 33];
    let rc = unsafe {
        oxih_open_clock(
            many_needs.as_ptr(),
            33,
            std::ptr::null(),
            std::ptr::null(),
            0,
            handles.as_mut_ptr(),
            ids.as_mut_ptr(),
            1,
        )
    };
    assert_ne!(rc, 0);
    assert_ne!(rc, 100, "BA-NP-07: n_needs > MAX_NEEDS must return clean error, not panic (100)");
}
