#![allow(clippy::many_single_char_names, clippy::needless_pass_by_value, clippy::pedantic)]
//! Stage 8.Lim (D-44): resource requests in the manifest against the host policy, and unlimited fuel.
//! Hand-built modules (`common::Fixture`) so the runtime policy is tested on its own, not through
//! the compiler: a raw module can claim anything, the loader is the gate.
mod common;

use common::{Fixture, IMPORT_LOG, LOG};
use oxiscript_runtime::caps::log::{LogLimits, LogProvider, LogSink};
use oxiscript_runtime::{Error, Grants, Host, HostOptions, Limits, LimitsPolicy, NoticeLevel, PolicyMode, TrapCause, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const SPIN: &str = r#"
(func (export "spin") (loop $l (br $l)))
(func (export "count") (param $n i32) (result i32)
  (local $i i32)
  (loop $l
    (local.set $i (i32.add (local.get $i) (i32.const 1)))
    (br_if $l (i32.lt_u (local.get $i) (local.get $n))))
  (local.get $i))
(func (export "grow") (param i32) (result i32) (memory.grow (local.get 0)))
"#;

fn module(limits_line: Option<&str>) -> Vec<u8> {
    let f = Fixture::new(&[]).body(SPIN);
    match limits_line {
        None => f.bytes(),
        Some(l) => {
            let mut g = f.clone();
            g.manifest = Some(format!("{}{l}\n", f.manifest_text()));
            g.bytes()
        }
    }
}

/// A fake clock that advances `step` microseconds per read.
fn ticking_clock(step: u64) -> oxiscript_runtime::Clock {
    let t = Arc::new(AtomicU64::new(1000));
    Arc::new(move || t.fetch_add(step, Ordering::SeqCst))
}
/// A clock that never advances (time stands still: only fuel can stop a program).
fn frozen_clock() -> oxiscript_runtime::Clock {
    Arc::new(|| 1000)
}

fn host_with(limits: Limits, policy: Option<LimitsPolicy>, clock: Option<oxiscript_runtime::Clock>) -> Host {
    Host::with_options(
        limits,
        HostOptions { clock: clock.clone(), no_clock: clock.is_none(), limits_policy: policy, ..HostOptions::default() },
    )
}

fn base() -> Limits {
    Limits { fuel_per_call: 1_000_000, pump_fuel: 2_000_000, max_memory_pages: 32, ..Limits::default() }
}

fn policy(mode: PolicyMode) -> LimitsPolicy {
    LimitsPolicy { max_fuel_per_call: 5_000_000, max_pump_fuel: 6_000_000, max_memory_pages: 64, allow_unlimited: false, mode }
}

fn refused(e: Error) -> String {
    match e {
        Error::Rejected(r) => {
            assert_eq!(r.code, "OXS-E0432", "{r:?}");
            r.message
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn rejected_code(e: Error) -> (&'static str, String) {
    match e {
        Error::Rejected(r) => (r.code, r.message),
        other => panic!("expected a rejection, got {other:?}"),
    }
}

// ---- without a request nothing changes -------------------------------------------------

#[test]
fn no_request_changes_nothing() {
    let h = host_with(base(), Some(policy(PolicyMode::Refuse)), None);
    let rt = h.instantiate(&module(None), Grants::none()).expect("loads");
    assert_eq!(rt.limits().fuel_per_call, 1_000_000);
    assert_eq!(rt.limits().pump_fuel, 2_000_000);
    assert_eq!(rt.limits().max_memory_pages, 32);
    assert!(!rt.limits().unlimited_fuel);
    assert!(rt.limit_notices().is_empty());
}

#[test]
fn default_policy_is_the_host_limits() {
    let h = host_with(base(), None, None);
    // a request for less than the host default is granted
    let rt = h.instantiate(&module(Some("limits fuel=1000 memory=1")), Grants::none()).expect("loads");
    assert_eq!(rt.limits().fuel_per_call, 1000);
    assert_eq!(rt.limits().max_memory_pages, 16);
    // a request for more than the host default is refused (the default maximum IS the default limit)
    let msg = refused(h.instantiate(&module(Some("limits fuel=1000001")), Grants::none()).err().unwrap());
    assert!(msg.contains("fuel 1000001") && msg.contains("at most 1000000"), "{msg}");
}

// ---- grant within the maximum ----------------------------------------------------------

#[test]
fn request_within_the_maximum_is_granted_and_enforced() {
    let h = host_with(base(), Some(policy(PolicyMode::Refuse)), None);
    // more than the host default, within the maximum
    let mut rt = h.instantiate(&module(Some("limits fuel=4000000 pump_fuel=5000000 memory=2")), Grants::none()).expect("loads");
    assert_eq!(rt.limits().fuel_per_call, 4_000_000);
    assert_eq!(rt.limits().pump_fuel, 5_000_000);
    assert_eq!(rt.limits().max_memory_pages, 32);
    assert!(rt.limit_notices().is_empty());
    // 3M iterations of the counting loop need more than the host default 1M fuel but fit the grant
    assert!(rt.call_export("count", &[Value::I32(300_000)]).is_ok());
    assert!(rt.last_fuel_used() > 1_000_000 / 2);
    // the granted fuel is the limit: a spin runs out of exactly that
    let e = rt.call_export("spin", &[]).unwrap_err();
    assert!(matches!(e, Error::Trap(ref t) if t.cause == TrapCause::OutOfFuel), "{e:?}");
    assert!(rt.last_fuel_used() <= 4_000_000);
    assert!(rt.last_fuel_used() > 3_900_000);
}

#[test]
fn a_lower_request_is_granted_and_enforced() {
    let h = host_with(base(), None, None);
    let mut rt = h.instantiate(&module(Some("limits fuel=5000")), Grants::none()).expect("loads");
    let e = rt.call_export("spin", &[]).unwrap_err();
    assert!(matches!(e, Error::Trap(ref t) if t.cause == TrapCause::OutOfFuel));
    assert!(rt.last_fuel_used() <= 5000);
}

#[test]
fn memory_request_sets_the_memory_ceiling() {
    let h = host_with(base(), Some(policy(PolicyMode::Refuse)), None);
    let mut rt = h.instantiate(&module(Some("limits memory=1")), Grants::none()).expect("loads");
    assert_eq!(rt.limits().max_memory_pages, 16);
    // growing within the grant works, past it fails (memory.grow returns -1)
    assert_eq!(rt.call_export("grow", &[Value::I32(10)]).unwrap(), vec![Value::I32(2)]);
    assert_eq!(rt.call_export("grow", &[Value::I32(100)]).unwrap(), vec![Value::I32(-1)]);
}

// ---- above the maximum: every mode -----------------------------------------------------

#[test]
fn refuse_mode_names_requested_and_allowed() {
    let h = host_with(base(), Some(policy(PolicyMode::Refuse)), None);
    let msg = refused(h.instantiate(&module(Some("limits fuel=5000001")), Grants::none()).err().unwrap());
    assert!(msg.contains("fuel 5000001") && msg.contains("at most 5000000"), "{msg}");
    let msg = refused(h.instantiate(&module(Some("limits pump_fuel=7000000")), Grants::none()).err().unwrap());
    assert!(msg.contains("pump_fuel 7000000") && msg.contains("at most 6000000"), "{msg}");
    let msg = refused(h.instantiate(&module(Some("limits memory=5")), Grants::none()).err().unwrap());
    assert!(msg.contains("memory 5 MiB") && msg.contains("at most 4 MiB"), "{msg}");
    // several shortfalls in one message
    let msg = refused(h.instantiate(&module(Some("limits fuel=9000000 memory=5")), Grants::none()).err().unwrap());
    assert!(msg.contains("fuel 9000000") && msg.contains("memory 5 MiB"), "{msg}");
    assert_eq!(h.live_instances(), 0);
}

#[test]
fn grant_mode_clamps_silently_to_the_maximum() {
    let h = host_with(base(), Some(policy(PolicyMode::Grant)), None);
    let rt = h.instantiate(&module(Some("limits fuel=999999999999 pump_fuel=999999999 memory=100")), Grants::none()).expect("loads");
    assert_eq!(rt.limits().fuel_per_call, 5_000_000);
    assert_eq!(rt.limits().pump_fuel, 6_000_000);
    assert_eq!(rt.limits().max_memory_pages, 64);
    assert!(rt.limit_notices().is_empty());
}

#[test]
fn grant_less_mode_clamps_and_warns() {
    let h = host_with(base(), Some(policy(PolicyMode::GrantLess)), None);
    let rt = h.instantiate(&module(Some("limits fuel=9000000")), Grants::none()).expect("loads");
    assert_eq!(rt.limits().fuel_per_call, 5_000_000);
    let n = rt.limit_notices();
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].level, NoticeLevel::Warning);
    assert_eq!(n[0].code, Some("OXS-W0430"));
    assert!(n[0].message.contains("fuel 9000000") && n[0].message.contains("at most 5000000"), "{}", n[0].message);
    // a request within the maximum draws no warning
    let rt = h.instantiate(&module(Some("limits fuel=100")), Grants::none()).expect("loads");
    assert!(rt.limit_notices().is_empty());
}

#[test]
fn a_request_is_never_granted_above_the_maximum() {
    // sweep requests around and far above every maximum, in every mode
    let values: [u64; 9] = [1, 4_999_999, 5_000_000, 5_000_001, 1 << 32, (1 << 50) - 1, 1 << 50, u64::from(u32::MAX), 123_456_789_012];
    for mode in [PolicyMode::Refuse, PolicyMode::Grant, PolicyMode::GrantLess] {
        let h = host_with(base(), Some(policy(mode)), None);
        for v in values {
            let line = format!("limits fuel={v} pump_fuel={v} memory={}", (v % 4095) + 1);
            let wasm = module(Some(&line));
            match h.instantiate(&wasm, Grants::none()) {
                Ok(rt) => {
                    assert!(rt.limits().fuel_per_call <= 5_000_000, "{mode:?} {line}");
                    assert!(rt.limits().pump_fuel <= 6_000_000, "{mode:?} {line}");
                    assert!(rt.limits().max_memory_pages <= 64, "{mode:?} {line}");
                    assert!(!rt.limits().unlimited_fuel);
                }
                Err(e) => {
                    assert_eq!(mode, PolicyMode::Refuse, "{line}: {e:?}");
                    refused(e);
                }
            }
        }
    }
}

// ---- unlimited fuel ---------------------------------------------------------------------

#[test]
fn unlimited_is_refused_by_default() {
    // default policy, with a clock
    let h = host_with(base(), None, Some(ticking_clock(500)));
    let msg = refused(h.instantiate(&module(Some("limits fuel=unlimited")), Grants::none()).err().unwrap());
    assert!(msg.contains("fuel unlimited") && msg.contains("does not allow unlimited"), "{msg}");
    // and the host default is not unlimited
    assert!(!Limits::default().unlimited_fuel);
    assert!(!LimitsPolicy::from_limits(&Limits::default()).allow_unlimited);
}

#[test]
fn unlimited_needs_a_clock_even_when_allowed() {
    let p = LimitsPolicy { allow_unlimited: true, ..policy(PolicyMode::Refuse) };
    let h = host_with(base(), Some(p.clone()), None);
    let msg = refused(h.instantiate(&module(Some("limits fuel=unlimited")), Grants::none()).err().unwrap());
    assert!(msg.contains("no clock"), "{msg}");
    // the other modes cannot grant it either: they fall back to the finite maximum
    for mode in [PolicyMode::Grant, PolicyMode::GrantLess] {
        let h = host_with(base(), Some(LimitsPolicy { mode, ..p.clone() }), None);
        let rt = h.instantiate(&module(Some("limits fuel=unlimited")), Grants::none()).expect("loads");
        assert!(!rt.limits().unlimited_fuel);
        assert_eq!(rt.limits().fuel_per_call, 5_000_000);
        assert_eq!(rt.limit_notices().is_empty(), mode == PolicyMode::Grant);
    }
}

#[test]
fn unlimited_granted_runs_past_the_old_budget_with_a_notice() {
    let p = LimitsPolicy { allow_unlimited: true, ..policy(PolicyMode::Refuse) };
    let limits = Limits { fuel_per_call: 100_000, ..base() };
    let h = host_with(limits.clone(), Some(p), Some(frozen_clock()));
    // control: the same loop on a limited module runs out of fuel
    let mut lim = h.instantiate(&module(None), Grants::none()).expect("loads");
    let e = lim.call_export("count", &[Value::I32(1_000_000)]).unwrap_err();
    assert!(matches!(e, Error::Trap(ref t) if t.cause == TrapCause::OutOfFuel), "{e:?}");
    // unlimited: it finishes
    let mut rt = h.instantiate(&module(Some("limits fuel=unlimited")), Grants::none()).expect("loads");
    assert!(rt.limits().unlimited_fuel);
    assert!(rt.limits().call_wall_micros > 0, "a wall-clock limit is always forced");
    let n = rt.limit_notices();
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].level, NoticeLevel::Notice);
    assert!(n[0].message.contains("UNLIMITED") && n[0].message.contains("wall-clock"), "{}", n[0].message);
    assert_eq!(rt.call_export("count", &[Value::I32(1_000_000)]).unwrap(), vec![Value::I32(1_000_000)]);
    assert!(rt.last_fuel_used() > 100_000);
}

#[test]
fn a_runaway_loop_stops_on_the_timer_with_unlimited_fuel() {
    let p = LimitsPolicy { allow_unlimited: true, ..policy(PolicyMode::Refuse) };
    let limits = Limits { unlimited_wall_micros: 50_000, ..base() };
    let h = host_with(limits, Some(p), Some(ticking_clock(25_000)));
    let mut rt = h.instantiate(&module(Some("limits fuel=unlimited")), Grants::none()).expect("loads");
    let e = rt.call_export("spin", &[]).unwrap_err();
    match e {
        Error::Trap(t) => match t.cause {
            TrapCause::HostFailure(m) => assert!(m.contains("wall-clock"), "{m}"),
            other => panic!("expected the wall-clock stop, got {other:?}"),
        },
        other => panic!("{other:?}"),
    }
    assert!(rt.is_poisoned());
}

#[test]
fn memory_stays_enforced_with_unlimited_fuel() {
    let p = LimitsPolicy { allow_unlimited: true, ..policy(PolicyMode::Refuse) };
    let h = host_with(base(), Some(p), Some(frozen_clock()));
    let mut rt = h.instantiate(&module(Some("limits fuel=unlimited memory=1")), Grants::none()).expect("loads");
    assert!(rt.limits().unlimited_fuel);
    assert_eq!(rt.limits().max_memory_pages, 16);
    assert_eq!(rt.call_export("grow", &[Value::I32(1000)]).unwrap(), vec![Value::I32(-1)]);
    // without a memory request the host's own memory ceiling applies
    let mut rt = h.instantiate(&module(Some("limits fuel=unlimited")), Grants::none()).expect("loads");
    assert_eq!(rt.limits().max_memory_pages, 32);
    assert_eq!(rt.call_export("grow", &[Value::I32(1000)]).unwrap(), vec![Value::I32(-1)]);
}

#[test]
fn operator_switch_in_limits_needs_a_clock_and_forces_a_wall_cap() {
    let on = Limits { unlimited_fuel: true, ..base() };
    // no clock: the build is refused (the operator's configuration cannot be honoured safely)
    let h = host_with(on.clone(), None, None);
    let msg = refused(h.instantiate(&module(None), Grants::none()).err().unwrap());
    assert!(msg.contains("no clock"), "{msg}");
    // with a clock: unlimited, wall cap forced, notice present, no request needed
    let h = host_with(on, None, Some(frozen_clock()));
    let rt = h.instantiate(&module(None), Grants::none()).expect("loads");
    assert!(rt.limits().unlimited_fuel);
    assert!(rt.limits().call_wall_micros > 0);
    assert_eq!(rt.limit_notices().len(), 1);
}

#[test]
fn an_explicit_wall_cap_of_the_host_is_kept_with_unlimited_fuel() {
    let on = Limits { unlimited_fuel: true, call_wall_micros: 7_000, ..base() };
    let h = host_with(on, None, Some(ticking_clock(5_000)));
    let mut rt = h.instantiate(&module(None), Grants::none()).expect("loads");
    assert_eq!(rt.limits().call_wall_micros, 7_000);
    assert!(rt.call_export("spin", &[]).is_err());
}

// ---- housekeeping stays finite under unlimited fuel -------------------------------------

#[test]
fn cycle_collection_housekeeping_keeps_a_finite_budget_under_unlimited_fuel() {
    // a hostile collector: always "wanted", and every step spins. Housekeeping has no timer tick of
    // its own, so its budget must stay the host's finite one, not become u64::MAX.
    let f = Fixture::new(&[])
        .body(SPIN)
        .body("(func (export \"oxi_collect_stat\") (param i32) (result i32) (i32.const 1))")
        .body("(func (export \"oxi_collect_step\") (param i32) (result i32) (loop $l (br $l)) (i32.const 0))");
    let wasm = f.bytes();
    let limits = Limits { fuel_per_call: 100_000, pump_fuel: 100_000, ..base() };
    let p = LimitsPolicy { allow_unlimited: true, ..LimitsPolicy::from_limits(&limits) };
    let h = host_with(limits, Some(p), Some(ticking_clock(500)));
    let mut unl = module_from(&wasm, Some("limits fuel=unlimited"));
    let t = std::time::Instant::now();
    let mut rt = h.instantiate(&unl, Grants::none()).expect("loads");
    assert!(rt.limits().unlimited_fuel);
    assert_eq!(rt.limits().gc_budget_fuel, 100_000);
    let r = rt.call_export("count", &[Value::I32(10)]);
    // the housekeeping step ran out of its finite fuel (a trap), it did not run on
    match r {
        Err(Error::Trap(ref tr)) => assert_eq!(tr.cause, TrapCause::OutOfFuel, "{r:?}"),
        other => panic!("expected the finite housekeeping budget to stop the spin, got {other:?}"),
    }
    assert!(t.elapsed() < std::time::Duration::from_secs(60));
    unl.clear();
}

fn module_from(base_wasm: &[u8], _line: Option<&str>) -> Vec<u8> {
    // the fixture above has no request line; rebuild it with one
    let f = Fixture::new(&[])
        .body(SPIN)
        .body("(func (export \"oxi_collect_stat\") (param i32) (result i32) (i32.const 1))")
        .body("(func (export \"oxi_collect_step\") (param i32) (result i32) (loop $l (br $l)) (i32.const 0))");
    let _ = base_wasm;
    let mut g = f.clone();
    g.manifest = Some(format!("{}limits fuel=unlimited\n", f.manifest_text()));
    g.bytes()
}

// ---- the decision runs on every build ---------------------------------------------------

#[test]
fn reload_and_restart_decide_again() {
    let h = host_with(base(), Some(policy(PolicyMode::Refuse)), None);
    let mut rt = h.instantiate(&module(Some("limits fuel=100")), Grants::none()).expect("loads");
    assert_eq!(rt.limits().fuel_per_call, 100);
    // a reload carrying a request above the maximum is refused, the old instance stays
    let msg = refused(rt.reload(&module(Some("limits fuel=99999999"))).unwrap_err());
    assert!(msg.contains("fuel 99999999"));
    assert_eq!(rt.limits().fuel_per_call, 100);
    // a reload with a bigger request that is allowed takes effect
    rt.reload(&module(Some("limits fuel=4000000"))).expect("reload");
    assert_eq!(rt.limits().fuel_per_call, 4_000_000);
    // a reload without a request returns to the host default
    rt.reload(&module(None)).expect("reload");
    assert_eq!(rt.limits().fuel_per_call, 1_000_000);
    rt.restart().expect("restart");
    assert_eq!(rt.limits().fuel_per_call, 1_000_000);
}

#[test]
fn a_refusal_happens_before_oxi_init_runs() {
    let sink = LogSink::new(16);
    let h = host_with(base(), Some(policy(PolicyMode::Refuse)), None);
    h.register(Arc::new(LogProvider::new(Arc::clone(&sink), LogLimits::default()))).unwrap();
    let mk = |line: Option<&str>| {
        let f = Fixture::new(&[LOG])
            .imports(IMPORT_LOG)
            .body("(data (i32.const 3000) \"hello\")")
            .init("(call $log_write (local.get $p0) (i32.const 2) (i32.const 3000) (i32.const 5))");
        let mut g = f.clone();
        if let Some(l) = line {
            g.manifest = Some(format!("{}{l}\n", f.manifest_text()));
        }
        g.bytes()
    };
    let _ = refused(h.instantiate(&mk(Some("limits fuel=unlimited")), Grants::all()).err().unwrap());
    let _ = refused(h.instantiate(&mk(Some("limits fuel=99999999")), Grants::all()).err().unwrap());
    assert!(sink.lines().is_empty(), "oxi_init ran under a refused request");
    assert_eq!(h.live_instances(), 0);
    // control: without a request init does run
    let _rt = h.instantiate(&mk(None), Grants::all()).expect("loads");
    assert_eq!(sink.lines().len(), 1);
}

// ---- malformed manifests (a raw module can claim anything) ------------------------------

#[test]
fn malformed_limits_lines_are_manifest_errors() {
    let h = host_with(base(), Some(LimitsPolicy { allow_unlimited: true, ..policy(PolicyMode::Grant) }), Some(frozen_clock()));
    for bad in [
        "limits",
        "limits fuel",
        "limits fuel=",
        "limits fuel=0",
        "limits fuel=-5",
        "limits fuel=+5",
        "limits fuel=007",
        "limits fuel=1e9",
        "limits fuel=0x10",
        "limits fuel=1_000",
        "limits fuel=99999999999999999999999999",
        "limits fuel=18446744073709551615",
        "limits fuel=1125899906842625",
        "limits fuel=Unlimited",
        "limits fuel=unlimited pump_fuel=5",
        "limits pump_fuel=5 fuel=5",
        "limits fuel=5 fuel=6",
        "limits memory=unlimited",
        "limits memory=0",
        "limits memory=4096",
        "limits wall=5",
        "limits FUEL=5",
        "limits fuel=5 memory=1 extra",
        "limits fuel=\u{0663}",
        "limits fuel=5\u{200b}",
        "limits\u{a0}fuel=5",
    ] {
        let e = h.instantiate(&module(Some(bad)), Grants::none()).err().unwrap_or_else(|| panic!("`{bad}` was accepted"));
        let (code, _) = rejected_code(e);
        assert_eq!(code, "OXS-E0402", "`{bad}`");
    }
    // two limits lines
    let e = h.instantiate(&module(Some("limits fuel=5\nlimits memory=1")), Grants::none()).err().unwrap();
    assert_eq!(rejected_code(e).0, "OXS-E0402");
    // tab-separated tokens are fine (the manifest allows space or tab)
    assert!(h.instantiate(&module(Some("limits\tfuel=5\tmemory=1")), Grants::none()).is_ok());
}

#[test]
fn a_limits_line_in_a_second_manifest_section_is_not_a_smuggling_path() {
    // exactly one manifest section is allowed; a second one carrying a request is refused
    let mut f = Fixture::new(&[]).body(SPIN);
    f.extra_custom.push(("oxi.manifest".into(), format!("{}limits fuel=unlimited\n", f.manifest_text()).into_bytes()));
    let h = host_with(base(), None, Some(frozen_clock()));
    let e = h.instantiate(&f.bytes(), Grants::none()).err().unwrap();
    assert_eq!(rejected_code(e).0, "OXS-E0402");
}

#[test]
fn request_cannot_come_from_anywhere_but_the_manifest() {
    // a custom section with another name, and a guest global, change nothing
    let mut f = Fixture::new(&[]).body(SPIN);
    f.extra_custom.push(("oxi.limits".into(), b"fuel=unlimited".to_vec()));
    let h = host_with(base(), None, Some(frozen_clock()));
    let rt = h.instantiate(&f.bytes(), Grants::none()).expect("loads");
    assert!(!rt.limits().unlimited_fuel);
    assert_eq!(rt.limits().fuel_per_call, 1_000_000);
}

#[test]
fn the_notice_sink_fires_before_oxi_init() {
    let sink = LogSink::new(16);
    let seen = Arc::new(std::sync::Mutex::new(Vec::<(String, usize)>::new()));
    let (seen2, sink2) = (Arc::clone(&seen), Arc::clone(&sink));
    let ns: oxiscript_runtime::NoticeSink = Arc::new(move |n| seen2.lock().unwrap().push((n.message.clone(), sink2.lines().len())));
    let p = LimitsPolicy { allow_unlimited: true, ..policy(PolicyMode::Refuse) };
    let h = Host::with_options(base(), HostOptions { clock: Some(frozen_clock()), limits_policy: Some(p), notice_sink: Some(ns), ..HostOptions::default() });
    h.register(Arc::new(LogProvider::new(Arc::clone(&sink), LogLimits::default()))).unwrap();
    let f = Fixture::new(&[LOG])
        .imports(IMPORT_LOG)
        .body("(data (i32.const 3000) \"hello\")")
        .init("(call $log_write (local.get $p0) (i32.const 2) (i32.const 3000) (i32.const 5))");
    let mut g = f.clone();
    g.manifest = Some(format!("{}limits fuel=unlimited\n", f.manifest_text()));
    let _rt = h.instantiate(&g.bytes(), Grants::all()).expect("loads");
    let s = seen.lock().unwrap();
    assert_eq!(s.len(), 1);
    assert!(s[0].0.contains("UNLIMITED"));
    assert_eq!(s[0].1, 0, "the sink ran before main wrote its first line");
    assert_eq!(sink.lines().len(), 1);
}


#[test]
fn a_failed_build_announces_nothing_and_a_good_one_does() {
    // L-08: the notice is only for builds that got past loading, instantiation and the ABI checks
    let seen = Arc::new(std::sync::Mutex::new(0usize));
    let s2 = Arc::clone(&seen);
    let ns: oxiscript_runtime::NoticeSink = Arc::new(move |_| *s2.lock().unwrap() += 1);
    let p = LimitsPolicy { allow_unlimited: true, ..policy(PolicyMode::Refuse) };
    let h = Host::with_options(base(), HostOptions { clock: Some(frozen_clock()), limits_policy: Some(p), notice_sink: Some(ns), ..HostOptions::default() });
    let mk = |abi: u32, scratch_ptr: u32| {
        let mut f = Fixture::new(&[]).body(SPIN);
        f.abi_version = abi;
        f.scratch_ptr = scratch_ptr;
        f.manifest = Some(format!("{}limits fuel=unlimited\n", f.manifest_text()));
        f.bytes()
    };
    // ABI global mismatch (E0403) and a bad scratch region (E0410), both found after instantiation
    assert!(h.instantiate(&mk(2 << 16, 2048), Grants::none()).is_err());
    assert!(h.instantiate(&mk(1 << 16, 1), Grants::none()).is_err());
    assert_eq!(*seen.lock().unwrap(), 0, "a refused build announced unlimited fuel");
    let _rt = h.instantiate(&mk(1 << 16, 2048), Grants::none()).expect("loads");
    assert_eq!(*seen.lock().unwrap(), 1);
}

#[test]
fn ignore_limit_requests_returns_the_host_limits_unchanged() {
    let h = Host::with_options(base(), HostOptions { ignore_limit_requests: true, ..HostOptions::default() });
    for line in ["limits fuel=5", "limits fuel=unlimited", "limits memory=4095", "limits fuel=99999999999 pump_fuel=7 memory=1"] {
        let rt = h.instantiate(&module(Some(line)), Grants::none()).expect("loads");
        assert_eq!(rt.limits().fuel_per_call, 1_000_000, "{line}");
        assert_eq!(rt.limits().max_memory_pages, 32, "{line}");
        assert!(!rt.limits().unlimited_fuel && rt.limit_notices().is_empty(), "{line}");
    }
    // still a strict manifest: a malformed line is refused
    let e = h.instantiate(&module(Some("limits fuel=0")), Grants::none()).err().unwrap();
    assert_eq!(rejected_code(e).0, "OXS-E0402");
}

#[test]
fn unlimited_fuel_bounds_the_pump_in_wall_time_too() {
    let p = LimitsPolicy { allow_unlimited: true, ..policy(PolicyMode::Refuse) };
    let b = Limits { pump_wall_micros: 0, ..base() };
    let h = host_with(b, Some(p), Some(frozen_clock()));
    let rt = h.instantiate(&module(Some("limits fuel=unlimited")), Grants::none()).expect("loads");
    assert!(rt.limits().pump_wall_micros > 0);
}

#[test]
fn memory_refusal_names_the_real_allowed_value() {
    let b = Limits { max_memory_pages: 20, ..base() };
    let h = host_with(b, None, None);
    let msg = refused(h.instantiate(&module(Some("limits memory=2")), Grants::none()).err().unwrap());
    assert!(msg.contains("at most 1280 KiB"), "{msg}");
}

#[test]
fn default_limits_have_no_module_size_ceiling_and_custom_ceiling_names_host_and_switch() {
    assert_eq!(Limits::default().max_module_bytes, None);
    // A valid module > 8 MiB (padded via a custom section) loads cleanly under Limits::default().
    let mut big = module(None);
    let pad_len = (8 << 20) + 1024;
    let mut sec = Vec::with_capacity(pad_len + 16);
    let name = b"pad";
    sec.push(name.len() as u8);
    sec.extend_from_slice(name);
    sec.resize(sec.len() + pad_len, 0);
    big.push(0); // custom section id
    let mut n = sec.len();
    loop {
        let mut b = (n & 0x7f) as u8;
        n >>= 7;
        if n != 0 {
            b |= 0x80;
        }
        big.push(b);
        if n == 0 {
            break;
        }
    }
    big.extend_from_slice(&sec);

    let h_default = Host::new(Limits::default());
    assert!(h_default.instantiate(&big, Grants::none()).is_ok());

    let h_capped = Host::with_options(
        Limits { max_module_bytes: Some(8 << 20), ..Limits::default() },
        HostOptions {
            module_limit_hint: Some("rejected by test-host; pass --max-module-mib".into()),
            ..HostOptions::default()
        },
    );
    let (code, msg) = rejected_code(h_capped.instantiate(&big, Grants::none()).err().unwrap());
    assert_eq!(code, "OXS-E0409");
    assert!(msg.contains("test-host") && msg.contains("--max-module-mib"), "{msg}");
}
