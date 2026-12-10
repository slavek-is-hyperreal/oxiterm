#![allow(clippy::pedantic)]
//! BAD ACTOR, stage 8.Lim (D-44): resource requests and unlimited fuel, runtime side.
//!
//! Convention: `bad_actor_8lim_*` FAILS today (a finding), `held_8lim_*` passes (an attack that held).
//! Report: `docs/stages/8.Lim/bad-actor-2026-12-01.md`.
mod common;

use common::Fixture;
use oxiscript_abi::limits::{FuelRequest, LimitsRequest};
use oxiscript_runtime::{decide, Error, Grants, Host, HostOptions, Limits, LimitsPolicy, PolicyMode, TrapCause, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

fn ticking_clock(step: u64) -> oxiscript_runtime::Clock {
    let t = Arc::new(AtomicU64::new(1000));
    Arc::new(move || t.fetch_add(step, Ordering::SeqCst))
}

fn with_line(f: &Fixture, line: &str) -> Vec<u8> {
    let mut g = f.clone();
    g.manifest = Some(format!("{}{line}\n", f.manifest_text()));
    g.bytes()
}

fn unlimited_req() -> LimitsRequest {
    LimitsRequest { fuel: Some(FuelRequest::Unlimited), ..LimitsRequest::default() }
}

// ---- L-02: the pump aggregate is uncapped under unlimited fuel when the host has no pump wall cap ----

/// `decide` forces a per-call wall cap when fuel becomes unlimited (`call_wall_micros`), but it also
/// sets `pump_fuel = u64::MAX` and leaves `pump_wall_micros` as the host had it. A host that runs
/// with `pump_wall_micros = 0` (OxiUI's page-script host does exactly this, relying on `pump_fuel`)
/// and allows unlimited then has NO aggregate bound on one `pump`: up to `2 * max_events_per_pump`
/// guest entries (512 by default) each running to the per-call wall cap (60 s by default), i.e.
/// hours inside one `pump` call. The invariant of D-44 ("the timer is the limit") holds per call
/// but not per pump.
#[test]
fn bad_actor_8lim_unlimited_pump_has_no_aggregate_cap_without_pump_wall() {
    let base = Limits { pump_wall_micros: 0, ..Limits::default() };
    let policy = LimitsPolicy { allow_unlimited: true, ..LimitsPolicy::from_limits(&base) };
    let d = decide(&policy, &base, Some(&unlimited_req()), true).expect("granted");
    assert!(d.effective.unlimited_fuel);
    assert!(d.effective.call_wall_micros > 0, "per-call wall cap is forced (held)");
    // the aggregate of one pump: either a finite fuel or a finite wall budget must remain
    let pump_bounded = d.effective.pump_fuel != u64::MAX || d.effective.pump_wall_micros > 0;
    assert!(
        pump_bounded,
        "unlimited fuel left one pump with neither a fuel nor a wall budget: pump_fuel = {}, pump_wall_micros = {}, \
         so a pump can run {} entries x {} us each",
        d.effective.pump_fuel,
        d.effective.pump_wall_micros,
        2 * d.effective.max_events_per_pump,
        d.effective.call_wall_micros
    );
}

// ---- held probes --------------------------------------------------------------------------

const RUNAWAYS: &str = r#"
(func $rec (param i32)
  (if (local.get 0) (then (call $rec (i32.sub (local.get 0) (i32.const 1))))))
(func (export "recurse_forever") (loop $l (call $rec (i32.const 400)) (br $l)))
(func (export "grow_forever") (loop $l (drop (memory.grow (i32.const 1))) (br $l)))
(func (export "fill_forever")
  (loop $l (memory.fill (i32.const 0) (i32.const 0) (i32.mul (memory.size) (i32.const 65536))) (br $l)))
"#;

/// Under unlimited fuel every kind of runaway (deep recursion in a loop, a `memory.grow` loop that
/// hits the ceiling, a bulk `memory.fill` loop) is stopped by the wall clock, the instance is
/// poisoned, and the memory ceiling still holds.
#[test]
fn held_8lim_every_runaway_stops_on_the_timer_under_unlimited_fuel() {
    let wasm = with_line(&Fixture::new(&[]).body(RUNAWAYS), "limits fuel=unlimited memory=1");
    // one clock read = 1 s; the cap is 1.5 s: the second slice boundary stops the call
    let base = Limits { call_wall_micros: 1_500_000, max_memory_pages: 64, ..Limits::default() };
    let policy = LimitsPolicy { allow_unlimited: true, ..LimitsPolicy::from_limits(&base) };
    for f in ["recurse_forever", "grow_forever", "fill_forever"] {
        let h = Host::with_options(
            base.clone(),
            HostOptions { clock: Some(ticking_clock(1_000_000)), limits_policy: Some(policy.clone()), ..HostOptions::default() },
        );
        let mut rt = h.instantiate(&wasm, Grants::none()).expect("loads");
        assert!(rt.limits().unlimited_fuel);
        assert_eq!(rt.limits().max_memory_pages, 16);
        let t = std::time::Instant::now();
        let e = rt.call_export(f, &[]).unwrap_err();
        match e {
            Error::Trap(ref tr) => assert!(
                matches!(tr.cause, TrapCause::HostFailure(ref m) if m.contains("wall-clock")),
                "{f}: {e:?}"
            ),
            ref other => panic!("{f}: {other:?}"),
        }
        assert!(rt.is_poisoned(), "{f}");
        assert!(rt.memory_pages() <= 16, "{f}: memory ceiling kept");
        assert!(t.elapsed() < std::time::Duration::from_secs(60), "{f}");
    }
}

/// `fuel_used` arithmetic around `u64::MAX`: a short call under unlimited fuel reports a small,
/// sane number (no wrap to ~u64::MAX), and the pump's saturating sum never ends the pump early.
#[test]
fn held_8lim_fuel_accounting_near_u64_max_is_sane() {
    let wasm = with_line(&Fixture::new(&[]).body(r#"(func (export "nop"))"#), "limits fuel=unlimited");
    let base = Limits::default();
    let policy = LimitsPolicy { allow_unlimited: true, ..LimitsPolicy::from_limits(&base) };
    let h = Host::with_options(base, HostOptions { clock: Some(ticking_clock(1)), limits_policy: Some(policy), ..HostOptions::default() });
    let mut rt = h.instantiate(&wasm, Grants::none()).expect("loads");
    assert_eq!(rt.limits().fuel_per_call, u64::MAX);
    rt.call_export("nop", &[]).unwrap();
    assert!(rt.last_fuel_used() < 1_000, "{}", rt.last_fuel_used());
    let _ = rt.pump().unwrap();
    let v: Vec<Value> = rt.call_export("nop", &[]).unwrap();
    assert!(v.is_empty());
}

/// Manifest-line smuggling: NUL, a non-ASCII digit, a unicode `=`, leading `+`, a second line
/// glued with `;`, or a key with a lookalike letter never yields a request; every one is a manifest
/// error (OXS-E0402) and nothing is instantiated.
#[test]
fn held_8lim_manifest_line_injection_is_refused() {
    let f = Fixture::new(&[]).body(r#"(func (export "nop"))"#);
    let h = Host::with_options(Limits::default(), HostOptions { no_clock: true, ..HostOptions::default() });
    for line in [
        "limits fuel=5\0",
        "limits fuel=\u{0665}",
        "limits fuel\u{FF1D}5",
        "limits fuel=+5",
        "limits fuel=5;limits fuel=unlimited",
        "limits fu\u{0435}l=5",
        "limits fuel=18446744073709551616",
        "limits fuel=1125899906842625",
        "limits fuel=5 fuel=unlimited",
        "limits memory=1 fuel=unlimited",
        "LIMITS fuel=unlimited",
    ] {
        match h.instantiate(&with_line(&f, line), Grants::none()) {
            Err(Error::Rejected(r)) => assert_eq!(r.code, "OXS-E0402", "{line:?}: {r:?}"),
            Err(other) => panic!("{line:?}: {other:?}"),
            Ok(_) => panic!("{line:?}: accepted"),
        }
    }
    // whitespace variants (doubled blanks, a tab, a CRLF line end) are tolerated but cannot raise anything: the policy still decides
    for line in ["limits  fuel=unlimited", "\tlimits fuel=unlimited", "limits fuel=unlimited\r"] {
        match h.instantiate(&with_line(&f, line), Grants::none()) {
            Err(Error::Rejected(r)) => assert_eq!(r.code, "OXS-E0432", "{line:?}: {r:?}"),
            Err(other) => panic!("{line:?}: {other:?}"),
            Ok(_) => panic!("{line:?}: unlimited granted"),
        }
    }
}

/// Every policy mode, every request shape: the effective values are never above the maxima, and
/// unlimited is never granted without both `allow_unlimited` and a clock.
#[test]
fn held_8lim_decide_never_exceeds_the_maxima() {
    let base = Limits { fuel_per_call: 1_000, pump_fuel: 2_000, max_memory_pages: 32, ..Limits::default() };
    let fuels = [None, Some(FuelRequest::Finite(1)), Some(FuelRequest::Finite(999)), Some(FuelRequest::Finite(5_000)), Some(FuelRequest::Finite(1 << 50)), Some(FuelRequest::Unlimited)];
    let pumps = [None, Some(1u64), Some(3_000), Some(1 << 50)];
    let mems = [None, Some(1u32), Some(2), Some(3), Some(4095)];
    for mode in [PolicyMode::Refuse, PolicyMode::Grant, PolicyMode::GrantLess] {
        for allow in [false, true] {
            for clock in [false, true] {
                let p = LimitsPolicy { max_fuel_per_call: 4_000, max_pump_fuel: 8_000, max_memory_pages: 40, allow_unlimited: allow, mode };
                for f in fuels {
                    for pf in pumps {
                        for m in mems {
                            let r = LimitsRequest { fuel: f, pump_fuel: pf, memory_mib: m, module_mib: None };
                            if r.validate().is_err() {
                                continue;
                            }
                            let Ok(d) = decide(&p, &base, Some(&r), clock) else { continue };
                            let e = &d.effective;
                            if e.unlimited_fuel {
                                assert!(allow && clock, "{mode:?} {r:?}");
                                assert!(e.call_wall_micros > 0);
                            } else {
                                assert!(e.fuel_per_call <= 4_000, "{mode:?} {r:?} {}", e.fuel_per_call);
                                assert!(e.pump_fuel <= 8_000, "{mode:?} {r:?}");
                            }
                            assert!(e.max_memory_pages <= 40, "{mode:?} {r:?}");
                        }
                    }
                }
            }
        }
    }
}

// ---- L-05: the refusal names a wrong "allowed" value when the memory maximum is not whole MiB ----

/// `decide` prints the allowed memory as `max_memory_pages * 64 KiB / 1 MiB`, rounded down: a host
/// with a 2-page (128 KiB) ceiling says "this host allows at most 0 MiB", one with 20 pages says
/// "at most 1 MiB" while 1.25 MiB are allowed. The refusal must name the real allowed value (in
/// KiB or pages when it is not whole MiB), because the author is told to ask for that.
#[test]
fn bad_actor_8lim_memory_refusal_names_a_wrong_allowed_value() {
    let req = LimitsRequest { memory_mib: Some(1), ..LimitsRequest::default() };
    for pages in [2u32, 8, 15] {
        let base = Limits { max_memory_pages: pages, ..Limits::default() };
        let policy = LimitsPolicy::from_limits(&base);
        let msg = decide(&policy, &base, Some(&req), false).expect_err("refused");
        assert!(!msg.contains("at most 0 MiB"), "{pages} pages: {msg}");
    }
}
