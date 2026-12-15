//! Stage 8.4 part 1: isolates, channels, the deterministic executor, the choice log, deadlock.
//! Guests are hand-written WAT following the callback protocol of abi.md (no compiler involved):
//! every isolate is a single-task state machine driven by `Done` callbacks.
#![allow(clippy::pedantic, clippy::identity_op, dead_code)]

mod common;

use common::Fixture;
use oxiscript_runtime::caps::timer::{TimerProvider, VirtualClock};
use oxiscript_runtime::iso::*;
use oxiscript_runtime::{CapabilityProvider, Limits};
use std::sync::Arc;

const TX: &str = "host:tx@1 Tx";
const RX: &str = "host:rx@1 Rx";
const ISO: &str = "host:iso@1 Iso";
const TIMER: &str = "host:timer@1 Timer";

const TX_IMPORTS: &str = r#"
(import "host:tx@1" "send_begin" (func $tx_send (param i32 i32 i32 i32) (result i32 i32)))
(import "host:tx@1" "try_send" (func $tx_try (param i32 i32 i32) (result i32)))
(import "host:tx@1" "close" (func $tx_close (param i32) (result i32)))
(import "host:tx@1" "op_cancel" (func $tx_cancel (param i32 i32) (result i32)))
"#;
const RX_IMPORTS: &str = r#"
(import "host:rx@1" "recv_begin" (func $rx_recv (param i32 i32) (result i32 i32)))
(import "host:rx@1" "take" (func $rx_take (param i32 i32 i32 i32) (result i32 i32)))
(import "host:rx@1" "op_cancel" (func $rx_cancel (param i32 i32) (result i32)))
"#;
const ISO_IMPORTS: &str = r#"
(import "host:iso@1" "channel" (func $ch (param i32 i32) (result i32 i32)))
(import "host:iso@1" "channel_with_length" (func $chl (param i32 i32 i32) (result i32 i32)))
(import "host:iso@1" "start_begin" (func $start (param i32 i32 i32 i32 i32 i32) (result i32 i32)))
(import "host:iso@1" "start2_begin" (func $start2 (param i32 i32 i32 i32 i32 i32 i32 i32) (result i32 i32)))
(import "host:iso@1" "start_supervised_begin" (func $starts (param i32 i32 i32 i32 i32 i32) (result i32 i32)))
(import "host:iso@1" "op_cancel" (func $iso_cancel (param i32 i32) (result i32)))
"#;

/// A producer: sends `arg` blocks of 16 bytes (first byte = index mod 256), one outstanding send at a
/// time, then closes the stream explicitly. `arg >= 1000` means `arg - 1000` blocks and NO explicit
/// close (the end is closed when the isolate finishes). Result: blocks sent; failures are counted in
/// the high half.
fn producer() -> Vec<u8> {
    Fixture::new(&[TX])
        .imports(TX_IMPORTS)
        .body(
            r#"
(global $frames (mut i32) (i32.const 0))
(global $noclose (mut i32) (i32.const 0))
(global $i (mut i32) (i32.const 0))
(global $fails (mut i32) (i32.const 0))
(func $send_next
  (local $st i32) (local $op i32)
  (if (i32.lt_s (global.get $i) (global.get $frames))
    (then
      (i32.store8 (i32.const 8192) (global.get $i))
      (i32.store (i32.const 8193) (i32.mul (global.get $i) (i32.const 7)))
      (call $tx_send (global.get $cap0) (i32.const 8192) (i32.const 16) (i32.const 1))
      (local.set $op) (local.set $st)
      (if (i32.ne (local.get $st) (i32.const 0))
        (then (global.set $fails (i32.add (global.get $fails) (i32.const 1))))))
    (else
      (if (i32.eqz (global.get $noclose))
        (then (drop (call $tx_close (global.get $cap0))))))))
(func (export "producer") (param $n i32)
  (if (i32.ge_s (local.get $n) (i32.const 1000))
    (then (global.set $noclose (i32.const 1)) (global.set $frames (i32.sub (local.get $n) (i32.const 1000))))
    (else (global.set $frames (local.get $n))))
  (call $send_next))
(func (export "cb:host:tx@1.Tx.Done") (param $cl i32) (param $op i32) (param $st i32) (param $v i32)
  (if (i32.ne (local.get $st) (i32.const 0))
    (then (global.set $fails (i32.add (global.get $fails) (i32.const 1))))
    (else (global.set $i (i32.add (global.get $i) (i32.const 1)))))
  (call $send_next))
(func (export "iso_result") (result i32)
  (i32.add (global.get $i) (i32.shl (global.get $fails) (i32.const 16))))
"#,
        )
        .bytes()
}

/// A consumer: receives until the end of the stream, summing the first byte of every block.
/// Result: the sum; `last_status` of a failed receive goes to the high half.
fn consumer() -> Vec<u8> {
    Fixture::new(&[RX])
        .imports(RX_IMPORTS)
        .body(
            r#"
(global $sum (mut i32) (i32.const 0))
(global $count (mut i32) (i32.const 0))
(global $bad (mut i32) (i32.const 0))
(func $recv (local $st i32) (local $op i32)
  (call $rx_recv (global.get $cap0) (i32.const 2))
  (local.set $op) (local.set $st))
(func (export "consumer") (param i32) (call $recv))
(func (export "cb:host:rx@1.Rx.Done") (param $cl i32) (param $op i32) (param $st i32) (param $v i32)
  (local $s2 i32) (local $len i32)
  (if (i32.ne (local.get $st) (i32.const 0))
    (then (global.set $bad (local.get $st)) (return)))
  (if (i32.lt_s (local.get $v) (i32.const 0)) (then (return)))
  (call $rx_take (global.get $cap0) (local.get $op) (i32.const 8192) (i32.const 64))
  (local.set $len) (local.set $s2)
  (global.set $sum (i32.add (global.get $sum) (i32.load8_u (i32.const 8192))))
  (global.set $count (i32.add (global.get $count) (i32.const 1)))
  (call $recv))
(func (export "iso_result") (result i32)
  (i32.add (global.get $sum) (i32.shl (global.get $bad) (i32.const 16))))
(func (export "count") (result i32) (global.get $count))
"#,
        )
        .bytes()
}

/// A root: `init` runs in `oxi_init` (cap0 = `host:iso`), `result` is the expression of `iso_result`.
/// Helpers: `$mkchan(capacity) -> chan | -status`, `$mkchanl(capacity, length)`, `$go(entry, chan, end,
/// arg, closure) -> status`. Isolate ends arrive at `Done` and land in `$p_st/$p_v` (closure 11) and
/// `$c_st/$c_v` (closure 12). `$s0..$s3` are free for the script.
fn root(init: &str, result: &str) -> Vec<u8> {
    Fixture::new(&[ISO])
        .imports(ISO_IMPORTS)
        .body(&format!(
            r#"
(global $chan (mut i32) (i32.const 0))
(global $p_st (mut i32) (i32.const -1))
(global $p_v (mut i32) (i32.const -1))
(global $c_st (mut i32) (i32.const -1))
(global $c_v (mut i32) (i32.const -1))
(global $s0 (mut i32) (i32.const 0))
(global $s1 (mut i32) (i32.const 0))
(global $s2 (mut i32) (i32.const 0))
(global $s3 (mut i32) (i32.const 0))
(func $mkchan (param $cap i32) (result i32)
  (local $st i32) (local $h i32)
  (call $ch (global.get $cap0) (local.get $cap)) (local.set $h) (local.set $st)
  (if (result i32) (local.get $st) (then (i32.sub (i32.const 0) (local.get $st))) (else (local.get $h))))
(func $mkchanl (param $cap i32) (param $len i32) (result i32)
  (local $st i32) (local $h i32)
  (call $chl (global.get $cap0) (local.get $cap) (local.get $len)) (local.set $h) (local.set $st)
  (if (result i32) (local.get $st) (then (i32.sub (i32.const 0) (local.get $st))) (else (local.get $h))))
(func $go (param $e i32) (param $c i32) (param $end i32) (param $a i32) (param $cb i32) (result i32)
  (local $st i32) (local $op i32)
  (call $start (global.get $cap0) (local.get $e) (local.get $c) (local.get $end) (local.get $a) (local.get $cb))
  (local.set $op) (local.set $st) (local.get $st))
;; the same, supervised (D-63): the child's stop is an `Err` for this isolate, not a stop of the network
(func $gos (param $e i32) (param $c i32) (param $end i32) (param $a i32) (param $cb i32) (result i32)
  (local $st i32) (local $op i32)
  (call $starts (global.get $cap0) (local.get $e) (local.get $c) (local.get $end) (local.get $a) (local.get $cb))
  (local.set $op) (local.set $st) (local.get $st))
(func (export "cb:host:iso@1.Iso.Done") (param $cl i32) (param $op i32) (param $st i32) (param $v i32)
  (if (i32.eq (local.get $cl) (i32.const 11))
    (then (global.set $p_st (local.get $st)) (global.set $p_v (local.get $v))))
  (if (i32.eq (local.get $cl) (i32.const 12))
    (then (global.set $c_st (local.get $st)) (global.set $c_v (local.get $v)))))
(func $script {init})
(func (export "iso_result") (result i32) {result})
"#,
            init = init,
            result = result
        ))
        .init("(call $script)")
        .bytes()
}

fn def(name: &str, wasm: Vec<u8>, export: Option<&str>) -> EntryDef {
    EntryDef {
        name: name.into(),
        wasm: Arc::new(wasm),
        export: export.map(str::to_string),
        limits: Limits::default(),
        grant_iso: false,
        providers: Vec::new(),
    }
}

fn root_def(wasm: Vec<u8>) -> EntryDef {
    EntryDef { grant_iso: true, ..def("main", wasm, None) }
}

fn run_with(cfg: NetworkConfig, root: EntryDef, order: SchedOrder) -> Outcome {
    let net = Network::new(cfg, root, 0).expect("root instantiates");
    DetExecutor::new(order).run(&net)
}

fn cfg(entries: Vec<EntryDef>) -> NetworkConfig {
    NetworkConfig { entries, ..NetworkConfig::default() }
}

/// What must not depend on the schedule (AS-58): results, token histories, the deadlock verdict and its
/// report byte for byte. Fuel is deliberately left out: AS-63 says engine fuel may count re-checks.
fn signature(o: &Outcome) -> String {
    let mut s = format!("stop={:?}\nroot={:?}\n", o.stop, o.root);
    for i in &o.isolates {
        s.push_str(&format!("iso {} {} {:?}\n", i.path, i.name, i.result));
    }
    for c in &o.channels {
        s.push_str(&format!("chan {c:?}\n"));
    }
    s.push_str(&o.choice_log.to_text());
    s
}

const PRODUCER_CONSUMER: &str = r#"
  (global.set $chan (call $mkchan (i32.const 4)))
  (global.set $s0 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 100) (i32.const 11)))
  (global.set $s1 (call $go (i32.const 1) (global.get $chan) (i32.const 1) (i32.const 0) (i32.const 12)))
"#;

fn producer_consumer(order: SchedOrder) -> Outcome {
    run_with(
        cfg(vec![def("producer", producer(), Some("producer")), def("consumer", consumer(), Some("consumer"))]),
        root_def(root(PRODUCER_CONSUMER, "(global.get $c_v)")),
        order,
    )
}

#[test]
fn producer_consumer_backpressure_sums_blocks() {
    let o = producer_consumer(SchedOrder::RoundRobin);
    assert_eq!(o.stop, StopReason::Completed, "{:?}", o.notes);
    // sum of (i mod 256) for i in 0..100
    assert_eq!(o.root, Ok(4950));
    let p = o.isolates.iter().find(|i| i.path == "0.0").unwrap();
    assert_eq!(p.result, Ok(100));
    assert_eq!(o.channels.len(), 1);
    let c = &o.channels[0];
    assert_eq!((c.sent, c.received, c.capacity, c.closed), (100, 100, 4, true));
    // metered run: each isolate used fuel of its own
    assert!(o.isolates.iter().all(|i| i.fuel > 0), "{:?}", o.isolates);
}

#[test]
fn finished_children_are_dropped_beyond_the_retained_window_and_only_counted() {
    for (keep, pruned) in [(1024usize, 0u64), (1, 1), (0, 2)] {
        let mut c = cfg(vec![def("producer", producer(), Some("producer")), def("consumer", consumer(), Some("consumer"))]);
        c.limits.retain_finished = keep;
        let o = run_with(c, root_def(root(PRODUCER_CONSUMER, "(global.get $c_v)")), SchedOrder::RoundRobin);
        assert_eq!(o.stop, StopReason::Completed, "{:?}", o.notes);
        // the result of the run does not depend on what is kept
        assert_eq!(o.root, Ok(4950), "keep {keep}");
        assert_eq!(o.pruned.isolates, pruned, "keep {keep}: {:?}", o.pruned);
        assert_eq!(o.isolates.len() as u64 + o.pruned.isolates, 3, "keep {keep}");
        assert_eq!(o.pruned.failed, 0);
    }
}

#[test]
fn gate_parallel_equals_sequential_randomised_orders() {
    // "parallel = sequential": the deterministic executor under many random visiting orders must give
    // exactly the signature of plain round-robin (the parallel executor is held to the same signature).
    let base = signature(&producer_consumer(SchedOrder::RoundRobin));
    for seed in 0..64u64 {
        let o = producer_consumer(SchedOrder::Shuffled(seed));
        assert_eq!(signature(&o), base, "seed {seed}");
    }
}

#[test]
fn producer_fuel_is_schedule_independent() {
    // AS-63: engine fuel may count re-checks, so only the single-callback producer is compared exactly.
    let fuel = |o: &Outcome| o.isolates.iter().find(|i| i.path == "0.0").unwrap().fuel;
    let base = fuel(&producer_consumer(SchedOrder::RoundRobin));
    assert!(base > 0);
    for seed in 0..16u64 {
        assert_eq!(fuel(&producer_consumer(SchedOrder::Shuffled(seed))), base, "seed {seed}");
    }
}

#[test]
fn dropping_the_sender_closes_the_stream() {
    // arg 1003 = 3 blocks, no explicit close: the end is closed when the producer isolate finishes.
    let init = PRODUCER_CONSUMER.replace("(i32.const 100)", "(i32.const 1003)");
    let o = run_with(
        cfg(vec![def("producer", producer(), Some("producer")), def("consumer", consumer(), Some("consumer"))]),
        root_def(root(&init, "(global.get $c_v)")),
        SchedOrder::RoundRobin,
    );
    assert_eq!(o.root, Ok(0 + 1 + 2));
    assert!(o.channels[0].closed);
}

#[test]
fn deadlock_report_is_deterministic_and_has_a_cycle() {
    // main awaits the producer before starting the consumer (spec 13.3, the deadlocking variant): the
    // root holds the receiving end and never reads.
    let init = r#"
  (global.set $chan (call $mkchan (i32.const 4)))
  (global.set $s0 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 100) (i32.const 11)))
"#;
    let run = |order| {
        run_with(
            cfg(vec![def("producer", producer(), Some("producer"))]),
            root_def(root(init, "(global.get $p_v)")),
            order,
        )
    };
    let base = run(SchedOrder::RoundRobin);
    let StopReason::Deadlock(rep) = &base.stop else { panic!("expected a deadlock, got {:?}", base.stop) };
    assert_eq!(base.code(), Some("OXS-E0880"));
    assert!(rep.text.contains("error[OXS-E0880]: deadlock"), "{}", rep.text);
    assert!(rep.text.contains("isolate #0.0 (producer) waits to send on channel 0:0: full (4 of 4)"), "{}", rep.text);
    assert!(rep.text.contains("isolate #0 (main) waits for the end of isolate #0.0 (producer)"), "{}", rep.text);
    assert_eq!(rep.cycle, vec!["0".to_string(), "0.0".to_string()]);
    for seed in 0..32u64 {
        let o = run(SchedOrder::Shuffled(seed));
        assert_eq!(signature(&o), signature(&base), "seed {seed}");
        let StopReason::Deadlock(r2) = &o.stop else { panic!("seed {seed}") };
        assert_eq!(r2.text, rep.text, "report differs for seed {seed}");
    }
    // The four blocks that fit were queued before the stop.
    assert_eq!(base.channels[0].sent, 4);
}

#[test]
fn moved_end_is_gone_from_the_parent_and_bad_requests_are_refused() {
    // $s0: start moving tx -> ok (0); $s1: the same end again -> Denied (2); $s2: a forged channel
    // handle -> Denied; $s3: a bad entry -> BadEntry (22).
    let init = r#"
  (global.set $chan (call $mkchan (i32.const 2)))
  (global.set $s0 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 0) (i32.const 11)))
  (global.set $s1 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 0) (i32.const 13)))
  (global.set $s2 (call $go (i32.const 0) (i32.const 424242) (i32.const 0) (i32.const 0) (i32.const 13)))
  (global.set $s3 (call $go (i32.const 9) (global.get $chan) (i32.const 1) (i32.const 0) (i32.const 13)))
"#;
    let result = "(i32.add (i32.add (global.get $s0) (i32.shl (global.get $s1) (i32.const 4))) (i32.add (i32.shl (global.get $s2) (i32.const 8)) (i32.shl (global.get $s3) (i32.const 12))))";
    let o = run_with(cfg(vec![def("producer", producer(), Some("producer"))]), root_def(root(init, result)), SchedOrder::RoundRobin);
    // 0 | 2<<4 | 2<<8 | 22<<12
    assert_eq!(o.root, Ok((2 << 4) | (2 << 8) | (22 << 12)), "{o:?}");
}

#[test]
fn capacity_and_isolate_limits_are_enforced() {
    // capacity 0 -> status 21 (limit); more isolates than max_isolates -> 21.
    let init = r#"
  (global.set $s0 (call $mkchan (i32.const 0)))
  (global.set $chan (call $mkchan (i32.const 1)))
  (global.set $s1 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 0) (i32.const 11)))
  (global.set $chan (call $mkchan (i32.const 1)))
  (global.set $s2 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 0) (i32.const 13)))
"#;
    let mut c = cfg(vec![def("producer", producer(), Some("producer"))]);
    c.limits.max_isolates = 2; // root + one child
    let o = run_with(c, root_def(root(init, "(i32.add (i32.sub (i32.const 0) (global.get $s0)) (i32.add (i32.shl (global.get $s1) (i32.const 8)) (i32.shl (global.get $s2) (i32.const 16))))")), SchedOrder::RoundRobin);
    // $s0 = -21 (status 21 as a negative), $s1 = 0, $s2 = 21
    assert_eq!(o.root, Ok(21 + (21 << 16)), "{o:?}");
}

#[test]
fn a_stopped_supervised_child_is_an_error_for_the_parent_never_a_trap() {
    let trapper = Fixture::new(&[]).body(r#"(func (export "boom") (param i32) unreachable)"#).bytes();
    let spinner = Fixture::new(&[]).body(r#"(func (export "spin") (param i32) (loop $l (br $l)))"#).bytes();
    let mut spin_def = def("spinner", spinner, Some("spin"));
    spin_def.limits = Limits { fuel_per_call: 5_000, ..Limits::default() };
    let init = r#"
  (global.set $chan (call $mkchan (i32.const 1)))
  (global.set $s0 (call $gos (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 0) (i32.const 11)))
  (global.set $chan (call $mkchan (i32.const 1)))
  (global.set $s1 (call $gos (i32.const 1) (global.get $chan) (i32.const 0) (i32.const 0) (i32.const 12)))
"#;
    let o = run_with(
        cfg(vec![def("trapper", trapper, Some("boom")), spin_def]),
        root_def(root(init, "(i32.add (i32.add (global.get $p_st) (i32.shl (global.get $c_st) (i32.const 12))) (i32.shl (global.get $c_v) (i32.const 20)))")),
        SchedOrder::RoundRobin,
    );
    assert_eq!(o.stop, StopReason::Completed, "{:?}", o.notes);
    // exact completions (G2): `status` is the reason alone (it used to carry the failure id above the reason),
    // `value` is the failure id = the child's number under its parent (trapper 0, spinner 1)
    assert_eq!(o.root, Ok(ISO_TRAPPED + (ISO_OUT_OF_FUEL << 12) + (1 << 20)), "{o:?}");
    let t = o.isolates.iter().find(|i| i.name == "trapper").unwrap();
    assert_eq!(t.result, Err(IsolateError::Trapped));
    assert!(t.detail.is_some());
}

#[test]
fn a_child_without_the_iso_capability_cannot_fork() {
    // The child module asks for host:iso, but the entry was not given it: the call is denied.
    let forker = Fixture::new(&[ISO])
        .imports(ISO_IMPORTS)
        .body(
            r#"
(global $r (mut i32) (i32.const -1))
(func (export "fork") (param i32)
  (local $st i32) (local $h i32)
  (call $ch (global.get $cap0) (i32.const 1)) (local.set $h) (local.set $st)
  (global.set $r (local.get $st)))
(func (export "cb:host:iso@1.Iso.Done") (param i32 i32 i32 i32))
(func (export "iso_result") (result i32) (global.get $r))
"#,
        )
        .bytes();
    // A denied capability call whose function has a status result answers status 2.
    let init = r#"(global.set $chan (call $mkchan (i32.const 1)))
  (global.set $s0 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 0) (i32.const 11)))"#;
    let o = run_with(cfg(vec![def("forker", forker, Some("fork"))]), root_def(root(init, "(global.get $p_v)")), SchedOrder::RoundRobin);
    assert_eq!(o.root, Ok(2), "{o:?}");
    assert_eq!(o.isolates.len(), 2, "no grandchild may exist");
}

#[test]
fn declared_length_overflow_and_truncation() {
    // channel_with_length(cap 2, length 3); producer sends 5 blocks: the 4th send is refused at the call
    // (Overflow), the receiver sees the end of the stream after 3 items without any close.
    let init = r#"
  (global.set $chan (call $mkchanl (i32.const 2) (i32.const 3)))
  (global.set $s0 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 5) (i32.const 11)))
  (global.set $s1 (call $go (i32.const 1) (global.get $chan) (i32.const 1) (i32.const 0) (i32.const 12)))
"#;
    let entries = || vec![def("producer", producer(), Some("producer")), def("consumer", consumer(), Some("consumer"))];
    let o = run_with(cfg(entries()), root_def(root(init, "(global.get $c_v)")), SchedOrder::RoundRobin);
    assert_eq!(o.root, Ok(0 + 1 + 2), "{o:?}");
    let p = o.isolates.iter().find(|i| i.path == "0.0").unwrap();
    // 3 sent, 1 failure (the 4th send; the producer stops after a failed send)
    assert_eq!(p.result, Ok(3 | (1 << 16)));
    // Truncated: length 5, only 3 blocks, then the producer's end closes.
    let init = init.replace("(i32.const 3)", "(i32.const 5)").replace("(i32.const 5) (i32.const 11)", "(i32.const 3) (i32.const 11)");
    let o = run_with(cfg(entries()), root_def(root(&init, "(global.get $c_v)")), SchedOrder::RoundRobin);
    // the consumer got 0+1+2 and then status 16 (Truncated) in the high half
    assert_eq!(o.root, Ok((0 + 1 + 2) | (RX_TRUNCATED << 16)), "{o:?}");
}

#[test]
fn channel_bytes_are_bounded() {
    // 16-byte blocks, at most 40 bytes per channel: the third queued block is refused (status 18).
    let init = PRODUCER_CONSUMER_NO_CONSUMER;
    let mut c = cfg(vec![def("producer", producer(), Some("producer"))]);
    c.limits.max_channel_bytes = 40;
    let o = run_with(c, root_def(root(init, "(global.get $p_v)")), SchedOrder::RoundRobin);
    let p = o.isolates.iter().find(|i| i.path == "0.0").unwrap();
    assert_eq!(p.result, Ok(2 | (1 << 16)), "{o:?}");
}

const PRODUCER_CONSUMER_NO_CONSUMER: &str = r#"
  (global.set $chan (call $mkchan (i32.const 8)))
  (global.set $s0 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 5) (i32.const 11)))
"#;

/// A child that makes four `try_send` calls on a channel of capacity 2 nobody reads. Result: the status
/// of each call, 2 bits per call (0 ok, 1 busy).
fn trier() -> Vec<u8> {
    Fixture::new(&[TX])
        .imports(TX_IMPORTS)
        .body(
            r#"
(global $bits (mut i32) (i32.const 0))
(func $one (param $k i32)
  (local $st i32)
  (local.set $st (call $tx_try (global.get $cap0) (i32.const 8192) (i32.const 8)))
  (global.set $bits (i32.or (global.get $bits)
    (i32.shl (select (i32.const 1) (i32.const 0) (local.get $st)) (i32.mul (local.get $k) (i32.const 2))))))
(func (export "trier") (param i32)
  (call $one (i32.const 0)) (call $one (i32.const 1)) (call $one (i32.const 2)) (call $one (i32.const 3)))
(func (export "cb:host:tx@1.Tx.Done") (param i32 i32 i32 i32))
(func (export "iso_result") (result i32) (global.get $bits))
"#,
        )
        .bytes()
}

fn trier_net(replay: Option<ChoiceLog>, choice_log: bool) -> Outcome {
    let init = r#"
  (global.set $chan (call $mkchan (i32.const 2)))
  (global.set $s0 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 0) (i32.const 11)))
"#;
    let mut c = cfg(vec![def("trier", trier(), Some("trier"))]);
    c.replay = replay;
    c.choice_log = choice_log;
    run_with(c, root_def(root(init, "(global.get $p_v)")), SchedOrder::RoundRobin)
}

#[test]
fn try_send_is_logged_and_replayed() {
    let o = trier_net(None, true);
    // ok, ok, busy, busy
    assert_eq!(o.root, Ok(0b0101_0000), "{o:?}");
    let log = &o.choice_log;
    let chosen: Vec<i32> = log.sorted_entries().iter().map(|e| e.chosen).collect();
    assert_eq!(chosen, vec![0, 0, 1, 1]);
    assert!(log.sorted_entries().iter().all(|e| e.isolate == "0.0" && e.kind == ChoiceKind::TrySend));
    // Text round trip, then replay reproduces the run with no divergence.
    let text = log.to_text();
    let parsed = ChoiceLog::parse(&text).unwrap();
    let r = trier_net(Some(parsed), true);
    assert_eq!(signature(&r), signature(&o));
    assert!(r.notes.is_empty(), "{:?}", r.notes);

    // Forcing the first call to `busy` is honoured (a send may always be refused).
    let forced = text.replace("n=0 kind=try_send site=0 chosen=0", "n=0 kind=try_send site=0 chosen=1");
    let r = trier_net(Some(ChoiceLog::parse(&forced).unwrap()), true);
    assert_eq!(r.root, Ok(0b0101_0001), "{r:?}");
    // Forcing `ok` on the full channel cannot be honoured: a divergence report, not a trap.
    let forced = text.replace("n=3 kind=try_send site=0 chosen=1", "n=3 kind=try_send site=0 chosen=0");
    let r = trier_net(Some(ChoiceLog::parse(&forced).unwrap()), true);
    assert_eq!(r.stop, StopReason::Completed);
    assert!(r.notes.iter().any(|n| n.contains("replay divergence")), "{:?}", r.notes);
}

#[test]
fn choice_log_can_be_turned_off() {
    let o = trier_net(None, false);
    assert!(o.choice_log.entries().is_empty());
    assert!(!o.choice_log.enabled());
    assert_eq!(o.root, trier_net(None, true).root);
}

#[test]
fn choice_log_parser_is_strict() {
    for bad in [
        "",
        "oxi-choice-log 2\n",
        "oxi-choice-log 1\nchoice iso=0 n=0 kind=try_send site=0\n",
        "oxi-choice-log 1\nchoice iso=x n=0 kind=try_send site=0 chosen=0\n",
        "oxi-choice-log 1\nchoice iso=0 n=0 kind=try_send site=0 chosen=0\nchoice iso=0 n=0 kind=try_send site=0 chosen=1\n",
        "oxi-choice-log 1\nbogus line\n",
    ] {
        assert!(ChoiceLog::parse(bad).is_err(), "{bad:?}");
    }
}

/// A child that sleeps 50 ms on `host:timer`, then sends one block and ends.
fn sleeper() -> Vec<u8> {
    Fixture::new(&[TX, TIMER])
        .imports(TX_IMPORTS)
        .imports(r#"(import "host:timer@1" "sleep_begin" (func $sleep (param i32 i32 i32) (result i32 i32)))"#)
        .body(
            r#"
(global $sent (mut i32) (i32.const 0))
(func (export "sleeper") (param i32)
  (local $st i32) (local $op i32)
  (call $sleep (global.get $cap1) (i32.const 50) (i32.const 3)) (local.set $op) (local.set $st))
(func (export "cb:host:timer@1.Timer.Done") (param $cl i32) (param $op i32) (param $st i32) (param $v i32)
  (local $s i32) (local $o i32)
  (i32.store8 (i32.const 8192) (i32.const 77))
  (call $tx_send (global.get $cap0) (i32.const 8192) (i32.const 4) (i32.const 1)) (local.set $o) (local.set $s)
  (global.set $sent (i32.const 1)))
(func (export "cb:host:tx@1.Tx.Done") (param $cl i32) (param $op i32) (param $st i32) (param $v i32))
(func (export "iso_result") (result i32) (global.get $sent))
"#,
        )
        .bytes()
}

#[test]
fn a_pending_timer_is_not_a_deadlock_and_virtual_time_advances() {
    let clock = VirtualClock::new(0);
    let timer = Arc::new(TimerProvider::virtual_clock(clock.clone()));
    let external = Arc::new(VirtualExternal::new(clock.clone(), timer.control()));
    let init = r#"
  (global.set $chan (call $mkchan (i32.const 2)))
  (global.set $s0 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 0) (i32.const 11)))
  (global.set $s1 (call $go (i32.const 1) (global.get $chan) (i32.const 1) (i32.const 0) (i32.const 12)))
"#;
    let mut sl = def("sleeper", sleeper(), Some("sleeper"));
    sl.providers = vec![timer as Arc<dyn CapabilityProvider>];
    let mut c = cfg(vec![sl, def("consumer", consumer(), Some("consumer"))]);
    c.external = external;
    let o = run_with(c, root_def(root(init, "(global.get $c_v)")), SchedOrder::Shuffled(5));
    assert_eq!(o.stop, StopReason::Completed, "{:?}", o.notes);
    assert_eq!(o.root, Ok(77), "{o:?}");
    assert_eq!(clock.now_ms(), 50);
}

#[test]
fn entry_names_come_from_the_isolates_section() {
    let mut w = producer();
    common::append_custom(&mut w, ISOLATES_SECTION, b"producer\nconsumer\n");
    assert_eq!(isolate_entry_names(&w), vec!["producer".to_string(), "consumer".to_string()]);
    assert!(isolate_entry_names(&consumer()).is_empty());
}

/// A consumer written for the awaitable `recv`: it uses `recv_take` (the member the `async fn recv()` sugar
/// generates) and records the status of the take that follows the end-of-stream completion.
fn end_consumer() -> Vec<u8> {
    Fixture::new(&[RX])
        .imports(r#"
(import "host:rx@1" "recv_begin" (func $rx_recv (param i32 i32) (result i32 i32)))
(import "host:rx@1" "recv_take" (func $rx_take (param i32 i32 i32 i32) (result i32 i32)))
"#)
        .body(
            r#"
(global $count (mut i32) (i32.const 0))
(global $end_st (mut i32) (i32.const -1))
(global $bad (mut i32) (i32.const 0))
(func $recv (local $st i32) (local $op i32)
  (call $rx_recv (global.get $cap0) (i32.const 2))
  (local.set $op) (local.set $st))
(func (export "consumer") (param i32) (call $recv))
(func (export "cb:host:rx@1.Rx.Done") (param $cl i32) (param $op i32) (param $st i32) (param $v i32)
  (local $s2 i32) (local $len i32)
  (if (i32.ne (local.get $st) (i32.const 0))
    (then (global.set $bad (local.get $st)) (return)))
  (call $rx_take (global.get $cap0) (local.get $op) (i32.const 8192) (i32.const 64))
  (local.set $len) (local.set $s2)
  (if (i32.lt_s (local.get $v) (i32.const 0))
    (then (global.set $end_st (local.get $s2)) (return)))
  (global.set $count (i32.add (global.get $count) (i32.const 1)))
  (call $recv))
(func (export "iso_result") (result i32)
  (i32.add (global.get $count) (i32.add (i32.shl (global.get $end_st) (i32.const 8)) (i32.shl (global.get $bad) (i32.const 16)))))
"#,
        )
        .bytes()
}

#[test]
fn recv_take_after_the_end_of_the_stream_answers_end_not_denied() {
    let o = run_with(
        cfg(vec![def("producer", producer(), Some("producer")), def("consumer", end_consumer(), Some("consumer"))]),
        root_def(root(PRODUCER_CONSUMER.replace("(i32.const 100)", "(i32.const 3)").as_str(), "(global.get $c_v)")),
        SchedOrder::RoundRobin,
    );
    assert_eq!(o.stop, StopReason::Completed, "{:?}", o.notes);
    // three items, then the end: `recv_take` answers RX_END (20); the old `take` of a fixture answers NotReady
    assert_eq!(o.root, Ok(3 + (RX_END << 8)), "{o:?}");
}

#[test]
fn a_time_limit_of_the_network_ends_the_run_with_its_own_stop() {
    for (name, run_limit, wall_limit) in [("wall", None, Some(std::time::Duration::ZERO)), ("run", Some(std::time::Duration::ZERO), None)] {
        let mut c = cfg(vec![def("producer", producer(), Some("producer")), def("consumer", consumer(), Some("consumer"))]);
        c.run_limit = run_limit;
        c.wall_limit = wall_limit;
        let o = run_with(c, root_def(root(PRODUCER_CONSUMER, "(global.get $c_v)")), SchedOrder::RoundRobin);
        let StopReason::TimeLimit(why) = &o.stop else { panic!("{name}: {:?}", o.stop) };
        assert!(why.contains(if name == "wall" { "--wall-limit" } else { "--time-limit" }), "{why}");
        assert_eq!(o.code(), Some("OXS-E0424"));
    }
}


/// A consumer that takes every item with a 4-byte buffer first (the host answers "buffer too small" with the
/// needed length) and then with a 64-byte one, the way the lowering of `await rx.recv_async()` does (it starts
/// with a small buffer and repeats the call). Result: the sum of the first bytes, plus `1 << 16` for every
/// first attempt that answered "too small" with length 16, plus `1 << 24` if a retry ever failed.
fn retry_consumer() -> Vec<u8> {
    Fixture::new(&[RX])
        .imports(r#"
(import "host:rx@1" "recv_begin" (func $rx_recv (param i32 i32) (result i32 i32)))
(import "host:rx@1" "recv_take" (func $rx_take (param i32 i32 i32 i32) (result i32 i32)))
"#)
        .body(
            r#"
(global $sum (mut i32) (i32.const 0))
(global $small (mut i32) (i32.const 0))
(global $bad (mut i32) (i32.const 0))
(func $recv (local $st i32) (local $op i32)
  (call $rx_recv (global.get $cap0) (i32.const 2))
  (local.set $op) (local.set $st))
(func (export "consumer") (param i32) (call $recv))
(func (export "cb:host:rx@1.Rx.Done") (param $cl i32) (param $op i32) (param $st i32) (param $v i32)
  (local $s i32) (local $len i32)
  (if (i32.ne (local.get $st) (i32.const 0)) (then (return)))
  (if (i32.lt_s (local.get $v) (i32.const 0)) (then (return)))
  (call $rx_take (global.get $cap0) (local.get $op) (i32.const 8192) (i32.const 4))
  (local.set $len) (local.set $s)
  (if (i32.and (i32.ne (local.get $s) (i32.const 0)) (i32.eq (local.get $len) (i32.const 16)))
    (then (global.set $small (i32.add (global.get $small) (i32.const 1)))))
  (call $rx_take (global.get $cap0) (local.get $op) (i32.const 8192) (i32.const 64))
  (local.set $len) (local.set $s)
  (if (i32.or (i32.ne (local.get $s) (i32.const 0)) (i32.ne (local.get $len) (i32.const 16)))
    (then (global.set $bad (i32.const 1)) (return)))
  (global.set $sum (i32.add (global.get $sum) (i32.load8_u (i32.const 8192))))
  (call $recv))
(func (export "iso_result") (result i32)
  (i32.add (global.get $sum) (i32.add (i32.shl (global.get $small) (i32.const 8)) (i32.shl (global.get $bad) (i32.const 24)))))
"#,
        )
        .bytes()
}

#[test]
fn recv_take_can_be_repeated_with_a_bigger_buffer_without_losing_the_item() {
    let o = run_with(
        cfg(vec![def("producer", producer(), Some("producer")), def("consumer", retry_consumer(), Some("consumer"))]),
        root_def(root(PRODUCER_CONSUMER.replace("(i32.const 100)", "(i32.const 5)").as_str(), "(global.get $c_v)")),
        SchedOrder::RoundRobin,
    );
    assert_eq!(o.stop, StopReason::Completed, "{:?}", o.notes);
    // five items 0..4: sum 10; all five first attempts were "too small" with length 16; no retry failed
    assert_eq!(o.root, Ok(10 + (5 << 8)), "{o:?}");
}
