//! Parallel isolate executor (stage 8.4, T4) against the deterministic one (T3): both implement
//! `oxiscript_runtime::iso::Executor` and drive the same `Network`, so the gate "parallel = sequential"
//! is: the signature (results, token histories, deadlock verdict and report, choice log) of a
//! `ParExecutor` run with 1, 2 and 4 threads equals that of `DetExecutor` (round robin and shuffled).
//! Guests are the hand-written WAT of `iso.rs` plus a relay isolate for pipelines.
//! Stress sizes are small by default; `OXI_ISO_STRESS=1` runs hundreds of seeds. Run in release with
//! debug assertions: `RUSTFLAGS="-C debug-assertions" cargo test --release -p oxiscript-runtime --test iso_parallel`.
#![allow(clippy::pedantic, clippy::identity_op, dead_code)]

mod common;

use common::Fixture;
use oxiscript_runtime::caps::timer::{TimerProvider, VirtualClock};
use oxiscript_runtime::iso::*;
use oxiscript_runtime::iso_parallel::ParExecutor;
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


/// A relay: receives blocks from its `Rx` (cap 0), adds its argument to the first byte, sends the block
/// on its `Tx` (cap 1), closes the stream when the input ends. Result: blocks relayed.
fn relay() -> Vec<u8> {
    Fixture::new(&[RX, TX])
        .imports(RX_IMPORTS)
        .imports(TX_IMPORTS)
        .body(
            r#"
(global $k (mut i32) (i32.const 0))
(global $n (mut i32) (i32.const 0))
(func $recv (local $st i32) (local $op i32)
  (call $rx_recv (global.get $cap0) (i32.const 2))
  (local.set $op) (local.set $st))
(func (export "relay") (param $a i32) (global.set $k (local.get $a)) (call $recv))
(func (export "cb:host:rx@1.Rx.Done") (param $cl i32) (param $op i32) (param $st i32) (param $v i32)
  (local $s2 i32) (local $len i32) (local $o i32)
  (if (i32.ne (local.get $st) (i32.const 0)) (then (return)))
  (if (i32.lt_s (local.get $v) (i32.const 0))
    (then (drop (call $tx_close (global.get $cap1))) (return)))
  (call $rx_take (global.get $cap0) (local.get $op) (i32.const 8192) (i32.const 64))
  (local.set $len) (local.set $s2)
  (i32.store8 (i32.const 8192) (i32.add (i32.load8_u (i32.const 8192)) (global.get $k)))
  (call $tx_send (global.get $cap1) (i32.const 8192) (i32.const 16) (i32.const 1))
  (local.set $o) (local.set $s2)
  (global.set $n (i32.add (global.get $n) (i32.const 1))))
(func (export "cb:host:tx@1.Tx.Done") (param $cl i32) (param $op i32) (param $st i32) (param $v i32)
  (call $recv))
(func (export "iso_result") (result i32) (global.get $n))
"#,
        )
        .bytes()
}

/// Like `iso.rs`'s root, plus `$mk(i, cap)` / `$h(i)` (channel handles in memory) and `$go2`.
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
(func $mkchan (param $cap i32) (result i32)
  (local $st i32) (local $h i32)
  (call $ch (global.get $cap0) (local.get $cap)) (local.set $h) (local.set $st)
  (if (result i32) (local.get $st) (then (i32.sub (i32.const 0) (local.get $st))) (else (local.get $h))))
(func $mk (param $i i32) (param $cap i32)
  (i32.store (i32.add (i32.const 10000) (i32.mul (local.get $i) (i32.const 4))) (call $mkchan (local.get $cap))))
(func $h (param $i i32) (result i32)
  (i32.load (i32.add (i32.const 10000) (i32.mul (local.get $i) (i32.const 4)))))
(func $go (param $e i32) (param $c i32) (param $end i32) (param $a i32) (param $cb i32) (result i32)
  (local $st i32) (local $op i32)
  (call $start (global.get $cap0) (local.get $e) (local.get $c) (local.get $end) (local.get $a) (local.get $cb))
  (local.set $op) (local.set $st) (local.get $st))
(func $go2 (param $e i32) (param $c i32) (param $end i32) (param $c2 i32) (param $end2 i32) (param $a i32) (param $cb i32) (result i32)
  (local $st i32) (local $op i32)
  (call $start2 (global.get $cap0) (local.get $e) (local.get $c) (local.get $end) (local.get $c2) (local.get $end2) (local.get $a) (local.get $cb))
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

/// The executors under test; `Det` is the oracle.
#[derive(Clone, Copy, Debug)]
enum Ex {
    Det(SchedOrder),
    Par(usize),
}

impl Ex {
    fn run(self, net: &Network) -> Outcome {
        match self {
            Ex::Det(o) => DetExecutor::new(o).run(net),
            Ex::Par(n) => ParExecutor::new(n).run(net),
        }
    }
}

const PAR: [Ex; 3] = [Ex::Par(1), Ex::Par(2), Ex::Par(4)];

fn run_with(cfg: NetworkConfig, root: EntryDef, ex: Ex) -> Outcome {
    let net = Network::new(cfg, root, 0).expect("root instantiates");
    ex.run(&net)
}

fn cfg(entries: Vec<EntryDef>) -> NetworkConfig {
    NetworkConfig { entries, ..NetworkConfig::default() }
}

/// What must not depend on the schedule (AS-58): results, token histories, the deadlock verdict and its
/// report byte for byte, the choice log. Fuel is left out (AS-63).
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

/// Runs `mk()` (a fresh network each time) with the oracle and with every parallel setting and
/// requires the same signature.
fn agree(what: &str, mk: impl Fn(Ex) -> Outcome) -> Outcome {
    let base = mk(Ex::Det(SchedOrder::RoundRobin));
    let want = signature(&base);
    for ex in PAR.iter().copied().chain([Ex::Det(SchedOrder::Shuffled(3))]) {
        for rep in 0..3 {
            let o = mk(ex);
            assert_eq!(signature(&o), want, "{what}: {ex:?} run {rep} differs from the deterministic executor");
        }
    }
    base
}

fn entries() -> Vec<EntryDef> {
    vec![def("producer", producer(), Some("producer")), def("consumer", consumer(), Some("consumer")), def("relay", relay(), Some("relay"))]
}

/// `pipes` independent pipelines of `n` blocks, each producer -> relays (adding `ks`) -> consumer, with
/// the given channel capacities (cycled). The root's result is the last consumer's sum.
fn pipelines_net(pipes: usize, n: u32, ks: &[i32], caps: &[i32]) -> (NetworkConfig, EntryDef) {
    let mut script = String::new();
    let mut ch = 0usize;
    for p in 0..pipes {
        let base = ch;
        for j in 0..=ks.len() {
            script.push_str(&format!("(call $mk (i32.const {}) (i32.const {}))\n", base + j, caps[(p + j) % caps.len()]));
        }
        ch += ks.len() + 1;
        script.push_str(&format!("(drop (call $go (i32.const 0) (call $h (i32.const {base})) (i32.const 0) (i32.const {n}) (i32.const 13)))\n"));
        for (j, k) in ks.iter().enumerate() {
            script.push_str(&format!(
                "(drop (call $go2 (i32.const 2) (call $h (i32.const {})) (i32.const 1) (call $h (i32.const {})) (i32.const 0) (i32.const {k}) (i32.const 13)))\n",
                base + j,
                base + j + 1
            ));
        }
        let cb = if p + 1 == pipes { 12 } else { 13 };
        script.push_str(&format!("(drop (call $go (i32.const 1) (call $h (i32.const {})) (i32.const 1) (i32.const 0) (i32.const {cb})))\n", base + ks.len()));
    }
    (cfg(entries()), root_def(root(&script, "(global.get $c_v)")))
}

fn expected_sum(n: u32, ks: &[i32]) -> i32 {
    let add: i32 = ks.iter().sum();
    (0..n as i32).map(|i| (i % 256 + add) % 256).sum()
}

fn seeds() -> u64 {
    if std::env::var("OXI_ISO_STRESS").is_ok_and(|v| v == "1") {
        200
    } else {
        6
    }
}

fn rnd(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

const PRODUCER_CONSUMER: &str = r#"
  (global.set $chan (call $mkchan (i32.const 4)))
  (global.set $s0 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 100) (i32.const 11)))
  (global.set $s1 (call $go (i32.const 1) (global.get $chan) (i32.const 1) (i32.const 0) (i32.const 12)))
"#;

#[test]
fn producer_consumer_agrees_and_sums() {
    let o = agree("producer/consumer", |ex| {
        run_with(
            cfg(vec![def("producer", producer(), Some("producer")), def("consumer", consumer(), Some("consumer"))]),
            root_def(root(PRODUCER_CONSUMER, "(global.get $c_v)")),
            ex,
        )
    });
    assert_eq!(o.stop, StopReason::Completed, "{:?}", o.notes);
    assert_eq!(o.root, Ok(4950));
    let c = &o.channels[0];
    assert_eq!((c.sent, c.received, c.capacity, c.closed), (100, 100, 4, true));
}

#[test]
fn a_pipeline_through_relays_agrees() {
    let ks = [3, 5];
    let o = agree("pipeline", |ex| {
        let (c, r) = pipelines_net(1, 60, &ks, &[2, 1, 3]);
        run_with(c, r, ex)
    });
    assert_eq!(o.stop, StopReason::Completed, "{:?}", o.notes);
    assert_eq!(o.root, Ok(expected_sum(60, &ks)));
}

#[test]
fn random_kahn_networks_agree_with_the_deterministic_executor() {
    let mut st = 0x9E37_79B9_7F4A_7C15u64;
    for seed in 0..seeds() {
        let pipes = 1 + (rnd(&mut st) % 4) as usize;
        let depth = (rnd(&mut st) % 4) as usize;
        let n = 1 + (rnd(&mut st) % 80) as u32;
        let ks: Vec<i32> = (0..depth).map(|_| (rnd(&mut st) % 200) as i32).collect();
        let caps: Vec<i32> = (0..3).map(|_| 1 + (rnd(&mut st) % 5) as i32).collect();
        let o = agree(&format!("seed {seed}: {pipes} pipes, depth {depth}, {n} blocks, caps {caps:?}"), |ex| {
            let (c, r) = pipelines_net(pipes, n, &ks, &caps);
            run_with(c, r, ex)
        });
        assert_eq!(o.stop, StopReason::Completed, "seed {seed}: {:?}", o.notes);
        assert_eq!(o.root, Ok(expected_sum(n, &ks)), "seed {seed}");
    }
}

#[test]
fn dropping_the_sender_closes_the_stream() {
    let init = PRODUCER_CONSUMER.replace("(i32.const 100)", "(i32.const 1003)");
    let o = agree("implicit close", |ex| {
        run_with(
            cfg(vec![def("producer", producer(), Some("producer")), def("consumer", consumer(), Some("consumer"))]),
            root_def(root(&init, "(global.get $c_v)")),
            ex,
        )
    });
    assert_eq!(o.root, Ok(0 + 1 + 2));
    assert!(o.channels[0].closed);
}

#[test]
fn deadlock_verdict_and_report_are_identical_across_threads() {
    let init = r#"
  (global.set $chan (call $mkchan (i32.const 4)))
  (global.set $s0 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 100) (i32.const 11)))
"#;
    let base = agree("deadlock", |ex| run_with(cfg(vec![def("producer", producer(), Some("producer"))]), root_def(root(init, "(global.get $p_v)")), ex));
    let StopReason::Deadlock(rep) = &base.stop else { panic!("expected a deadlock, got {:?}", base.stop) };
    assert_eq!(base.code(), Some("OXS-E0880"));
    for ex in PAR {
        let o = run_with(cfg(vec![def("producer", producer(), Some("producer"))]), root_def(root(init, "(global.get $p_v)")), ex);
        let StopReason::Deadlock(r2) = &o.stop else { panic!("{ex:?}: {:?}", o.stop) };
        assert_eq!(r2.text, rep.text, "report differs for {ex:?}");
        assert_eq!(r2.cycle, rep.cycle);
    }
}

#[test]
fn a_deadlock_next_to_busy_isolates_is_still_found() {
    // A healthy pipeline runs next to a stuck producer: the verdict must wait for every isolate, on
    // every thread count.
    let init = r#"
  (call $mk (i32.const 0) (i32.const 4))
  (drop (call $go (i32.const 0) (call $h (i32.const 0)) (i32.const 0) (i32.const 100) (i32.const 11)))
  (call $mk (i32.const 1) (i32.const 2))
  (call $mk (i32.const 2) (i32.const 2))
  (drop (call $go (i32.const 0) (call $h (i32.const 1)) (i32.const 0) (i32.const 50) (i32.const 13)))
  (drop (call $go2 (i32.const 2) (call $h (i32.const 1)) (i32.const 1) (call $h (i32.const 2)) (i32.const 0) (i32.const 1) (i32.const 13)))
  (drop (call $go (i32.const 1) (call $h (i32.const 2)) (i32.const 1) (i32.const 0) (i32.const 12)))
"#;
    let o = agree("deadlock + busy", |ex| run_with(cfg(entries()), root_def(root(init, "(global.get $p_v)")), ex));
    assert!(matches!(o.stop, StopReason::Deadlock(_)), "{:?}", o.stop);
}

#[test]
fn a_stopped_child_is_an_error_for_the_parent_on_every_executor() {
    let trapper = Fixture::new(&[]).body(r#"(func (export "boom") (param i32) unreachable)"#).bytes();
    let spinner = Fixture::new(&[]).body(r#"(func (export "spin") (param i32) (loop $l (br $l)))"#).bytes();
    let init = r#"
  (global.set $chan (call $mkchan (i32.const 1)))
  (global.set $s0 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 0) (i32.const 11)))
  (global.set $chan (call $mkchan (i32.const 1)))
  (global.set $s1 (call $go (i32.const 1) (global.get $chan) (i32.const 0) (i32.const 0) (i32.const 12)))
"#;
    let o = agree("trap and fuel in children", |ex| {
        let mut spin_def = def("spinner", spinner.clone(), Some("spin"));
        spin_def.limits = Limits { fuel_per_call: 5_000, ..Limits::default() };
        run_with(
            cfg(vec![def("trapper", trapper.clone(), Some("boom")), spin_def]),
            root_def(root(init, "(i32.add (global.get $p_st) (i32.shl (global.get $c_st) (i32.const 8)))")),
            ex,
        )
    });
    assert_eq!(o.root, Ok(ISO_TRAPPED + (ISO_OUT_OF_FUEL << 8)), "{o:?}");
}

/// A child that makes four `try_send` calls on a channel of capacity 2 nobody reads.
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

fn trier_net(replay: Option<ChoiceLog>, ex: Ex) -> Outcome {
    let init = r#"
  (global.set $chan (call $mkchan (i32.const 2)))
  (global.set $s0 (call $go (i32.const 0) (global.get $chan) (i32.const 0) (i32.const 0) (i32.const 11)))
"#;
    let mut c = cfg(vec![def("trier", trier(), Some("trier"))]);
    c.replay = replay;
    c.choice_log = true;
    run_with(c, root_def(root(init, "(global.get $p_v)")), ex)
}

#[test]
fn try_send_is_logged_and_replays_on_every_executor() {
    let base = trier_net(None, Ex::Det(SchedOrder::RoundRobin));
    assert!(!base.choice_log.to_text().is_empty());
    for ex in PAR {
        let o = trier_net(None, ex);
        assert_eq!(signature(&o), signature(&base), "{ex:?}");
        let log = ChoiceLog::parse(&o.choice_log.to_text()).expect("log parses");
        let r = trier_net(Some(log), ex);
        assert_eq!(signature(&r), signature(&base), "replay on {ex:?}");
        assert!(r.notes.is_empty(), "{:?}", r.notes);
    }
}

fn sleeper_net(ex: Ex) -> (Outcome, u64) {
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
    let o = run_with(c, root_def(root(init, "(global.get $c_v)")), ex);
    (o, clock.now_ms())
}

#[test]
fn a_pending_timer_is_not_a_deadlock_on_any_executor() {
    for ex in PAR {
        let (o, now) = sleeper_net(ex);
        assert_eq!(o.stop, StopReason::Completed, "{ex:?}: {:?}", o.notes);
        assert_eq!(o.root, Ok(77), "{ex:?}: {o:?}");
        assert_eq!(now, 50, "{ex:?}");
    }
}
