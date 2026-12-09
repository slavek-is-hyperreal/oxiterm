//! Tests for `host:timer@1` (`oxiscript_runtime::caps::timer`).

use oxiscript_abi::idl;
use oxiscript_runtime::caps::timer::{
    TimerLimits, TimerProvider, VirtualClock, STATUS_LIMIT,
};
use oxiscript_runtime::capability::{CapabilityProvider, HostError, InstanceCtx, Value};
use std::time::Duration;

fn timer_fns() -> (idl::IdlFn, idl::IdlFn) {
    let itf = idl::parse(idl::TIMER_IDL).expect("timer.idl parses").remove(0);
    let sleep = itf.find_fn("sleep_begin").unwrap().clone();
    let cancel = itf.find_fn("op_cancel").unwrap().clone();
    (sleep, cancel)
}

#[test]
fn virtual_clock_ordering_and_idempotent_cancel_and_denied_forged_handle() {
    let clock = VirtualClock::new(0);
    let provider = TimerProvider::virtual_clock(clock.clone());
    let ctrl = provider.control();
    let (sleep_fn, cancel_fn) = timer_fns();
    let mut cap = provider.instantiate(&InstanceCtx {
        namespace: "t".into(),
        seed: 7,
    });

    // Spawn 3 timers with mixed delays; two tie at deadline = 50 in creation order.
    let h_long = match cap
        .call(&sleep_fn, &[Value::I32(100), Value::I32(1001)])
        .unwrap()
    {
        Some(Value::I32(h)) => h,
        other => panic!("unexpected sleep_begin result: {other:?}"),
    };
    let h_tie1 = match cap
        .call(&sleep_fn, &[Value::I32(50), Value::I32(1002)])
        .unwrap()
    {
        Some(Value::I32(h)) => h,
        other => panic!("unexpected sleep_begin result: {other:?}"),
    };
    let h_tie2 = match cap
        .call(&sleep_fn, &[Value::I32(50), Value::I32(1003)])
        .unwrap()
    {
        Some(Value::I32(h)) => h,
        other => panic!("unexpected sleep_begin result: {other:?}"),
    };
    let h_zero = match cap
        .call(&sleep_fn, &[Value::I32(0), Value::I32(1004)])
        .unwrap()
    {
        Some(Value::I32(h)) => h,
        other => panic!("unexpected sleep_begin result: {other:?}"),
    };

    assert_eq!(ctrl.pending_count(), 4);
    assert_eq!(ctrl.next_deadline_ms(), Some(0));
    assert!(ctrl.has_due());

    // At t = 0: only `h_zero` is due; does not advance clock.
    let zero_due = cap.take_events(16);
    assert_eq!(zero_due.len(), 1);
    assert_eq!(zero_due[0].closure, 1004);
    assert_eq!(ctrl.next_deadline_ms(), Some(50));
    assert!(!ctrl.has_due());

    // Deliver `zero_due` normally -> queues closure 1004 for release.
    assert!(cap.is_event_valid(&zero_due[0]));
    assert_eq!(cap.take_releases(16), vec![1004]);
    // Cancelling an already-delivered handle is an idempotent no-op (spec AS-22).
    assert_eq!(cap.call(&cancel_fn, &[Value::I32(h_zero)]).unwrap(), None);
    assert_eq!(cap.take_releases(16), Vec::<u32>::new());

    // Forged handle fails with Denied (`status = 2`).
    assert_eq!(
        cap.call(&cancel_fn, &[Value::I32(999_999)]),
        Err(HostError::Denied)
    );

    // Advance clock to 50 ms -> tie1 then tie2 emit in creation order.
    clock.advance_to(50);
    let fifty_due = cap.take_events(16);
    assert_eq!(fifty_due.len(), 2);
    assert_eq!((fifty_due[0].closure, fifty_due[1].closure), (1002, 1003));
    assert_eq!(ctrl.pending_count(), 1);
    assert_eq!(ctrl.next_deadline_ms(), Some(100));

    // Cancel `h_tie2` BEFORE `is_event_valid` runs -> suppresses delivery and releases once!
    assert_eq!(cap.call(&cancel_fn, &[Value::I32(h_tie2)]).unwrap(), None);
    assert!(cap.is_event_valid(&fifty_due[0]));
    assert!(!cap.is_event_valid(&fifty_due[1]));
    let rel = cap.take_releases(16);
    assert_eq!(rel, vec![1003, 1002]);
    // Second cancel of `h_tie2` is idempotent with zero extra release.
    assert_eq!(cap.call(&cancel_fn, &[Value::I32(h_tie2)]).unwrap(), None);
    assert_eq!(cap.take_releases(16), Vec::<u32>::new());

    // Cancel `h_long` before it matures -> releases 1001, clears pending count.
    assert_eq!(cap.call(&cancel_fn, &[Value::I32(h_long)]).unwrap(), None);
    assert_eq!(cap.take_releases(16), vec![1001]);
    assert_eq!(ctrl.pending_count(), 0);
    assert_eq!(ctrl.next_deadline_ms(), None);
    // Backward clock move is ignored.
    clock.advance_to(10);
    assert_eq!(clock.now_ms(), 50);
    // Avoid unused warning on h_tie1 in assertion above.
    assert_ne!(h_tie1, h_tie2);
}

#[test]
fn pending_limit_returns_status_18_and_real_clock_fires() {
    let provider = TimerProvider::real_clock().with_limits(TimerLimits {
        max_pending_ops: 2,
        max_pending_releases: 8,
        max_finished_ops: 8,
    });
    let ctrl = provider.control();
    let (sleep_fn, _cancel_fn) = timer_fns();
    let mut cap = provider.instantiate(&InstanceCtx {
        namespace: "real".into(),
        seed: 11,
    });

    assert!(cap.call(&sleep_fn, &[Value::I32(5), Value::I32(10)]).is_ok());
    assert!(cap.call(&sleep_fn, &[Value::I32(20), Value::I32(20)]).is_ok());
    assert_eq!(
        cap.call(&sleep_fn, &[Value::I32(30), Value::I32(30)]),
        Err(HostError::Status(STATUS_LIMIT))
    );

    std::thread::sleep(Duration::from_millis(8));
    let evs = cap.take_events(16);
    assert!(!evs.is_empty());
    assert_eq!(evs[0].closure, 10);
    assert!(cap.is_event_valid(&evs[0]));
    drop(cap);
    assert_eq!(ctrl.pending_count(), 0);
}
