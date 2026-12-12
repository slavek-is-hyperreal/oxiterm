//! Awaitable forms (`*_begin` + `Done` + `op_cancel`) of `host:net@1`, `host:proc@1` and `host:fs@1`
//! (stage 8.4a step A4). The capabilities are driven directly, the way `Runtime::pump` drives them:
//! `take_events`, `is_event_valid`, `take_releases`. Loopback only.
#![cfg(unix)]
#![allow(clippy::too_many_lines, clippy::similar_names, clippy::cast_possible_wrap, clippy::cast_sign_loss, clippy::cast_possible_truncation, clippy::many_single_char_names)]

use oxiscript_abi::idl::Interface;
use oxiscript_hostio::{parse_grant, FsProvider, NetProvider, ProcConfig, ProcProvider};
use oxiscript_runtime::capability::{CallbackEvent, Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

struct Rig {
    cap: Box<dyn Capability>,
    itf: Interface,
}

impl Rig {
    fn new(p: &dyn CapabilityProvider) -> Rig {
        Rig { cap: p.instantiate(&InstanceCtx { namespace: "t".into(), seed: 0x5eed }), itf: p.interface().clone() }
    }
    fn c(&mut self, f: &str, args: &[Value]) -> Result<Option<Value>, HostError> {
        let func = self.itf.find_fn(f).unwrap_or_else(|| panic!("no fn {f}")).clone();
        self.cap.call(&func, args)
    }
    fn h(&mut self, f: &str, args: &[Value]) -> i32 {
        match self.c(f, args) {
            Ok(Some(Value::I32(v))) => v,
            other => panic!("{f}: {other:?}"),
        }
    }
    /// A `*_begin` call: the operation handle.
    fn begin(&mut self, f: &str, args: &[Value]) -> Result<i32, i32> {
        match self.c(f, args) {
            Ok(Some(Value::I32(v))) => Ok(v),
            other => Err(status(&other)),
        }
    }
    /// Pumps until one `Done` event is ready (like the host loop does), within `ms`.
    fn event(&mut self, ms: u64) -> Option<CallbackEvent> {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            if let Some(e) = self.cap.take_events(8).into_iter().next() {
                return Some(e);
            }
            if Instant::now() >= end {
                return None;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    /// Delivers the next completion: (op, status, value).
    fn done(&mut self, ms: u64) -> (i32, i32, i32) {
        let ev = self.event(ms).expect("a completion arrives");
        assert!(self.cap.is_event_valid(&ev), "a fresh completion is valid");
        let a: Vec<i32> = ev.args.iter().map(|v| if let Value::I32(x) = v { *x } else { panic!() }).collect();
        (a[0], a[1], a[2])
    }
    fn releases(&mut self) -> Vec<u32> {
        self.cap.take_releases(64)
    }
}

fn status<T: std::fmt::Debug>(r: &Result<T, HostError>) -> i32 {
    match r {
        Err(HostError::Status(n)) => *n,
        Err(HostError::Denied) => 2,
        other => panic!("expected a status, got {other:?}"),
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn i(v: i32) -> Value {
    Value::I32(v)
}

/// A rig with one outgoing grant to a std listener and one connection made by `connect_async`.
struct NetRig {
    r: Rig,
    srv: TcpListener,
    conn: i32,
    peer: TcpStream,
}

fn net_rig() -> NetRig {
    let srv = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = srv.local_addr().unwrap().port();
    let p = NetProvider::new(&[format!("127.0.0.1:{port}")], &[]).unwrap();
    let mut r = Rig::new(&p);
    let op = r.begin("connect_begin", &[i(0), i(2000), i(900)]).unwrap();
    // never inside the begin call: nothing is delivered before the host asks (and the connect itself is
    // driven by the polling, so the pump comes first; the kernel keeps the peer in the backlog)
    let (dop, st, conn) = r.done(2000);
    let (peer, _) = srv.accept().unwrap();
    assert_eq!((dop, st), (op, 0));
    assert_eq!(r.releases(), vec![900], "the Done closure is released once, at delivery");
    NetRig { r, srv, conn, peer }
}

#[test]
fn connect_recv_write_complete_and_release_each_closure_once() {
    let mut n = net_rig();
    // recv with nothing there yet: no completion, no event
    let rop = n.r.begin("recv_begin", &[i(n.conn), i(100), i(5000), i(901)]).unwrap();
    assert!(n.r.event(30).is_none());
    n.peer.write_all(b"hello").unwrap();
    let (dop, st, len) = n.r.done(2000);
    assert_eq!((dop, st, len), (rop, 0, 5));
    assert_eq!(n.r.releases(), vec![901]);
    // fuel: the 5 bytes are charged (1 per byte) with the next host call on this capability; the polling
    // itself is free (AS-63: waiting costs nothing)
    let f0 = n.r.cap.take_fuel_cost();
    assert!(f0 >= 5, "{f0}");
    assert_eq!(n.r.cap.take_fuel_cost(), 0);
    let _ = n.r.event(10);
    assert_eq!(n.r.cap.take_fuel_cost(), 0, "waiting is free");
    assert_eq!(n.r.c("chunk", &[i(n.conn)]).unwrap(), Some(Value::Bytes(b"hello".to_vec())));
    // write_async
    let wop = n.r.begin("write_begin", &[i(n.conn), Value::Bytes(b"pong".to_vec()), i(2000), i(902)]).unwrap();
    let (dop, st, _) = n.r.done(2000);
    assert_eq!((dop, st), (wop, 0));
    let mut buf = [0u8; 4];
    n.peer.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"pong");
    assert_eq!(n.r.releases(), vec![902]);
    // end of stream: 0 bytes
    drop(n.peer);
    n.r.begin("recv_begin", &[i(n.conn), i(10), i(2000), i(903)]).unwrap();
    assert_eq!(n.r.done(2000).1, 0);
    drop(n.srv);
}

#[test]
fn recv_times_out_with_status_18_and_changes_nothing() {
    let mut n = net_rig();
    n.r.begin("recv_begin", &[i(n.conn), i(10), i(40), i(910)]).unwrap();
    let (_, st, v) = n.r.done(2000);
    assert_eq!((st, v), (18, 0));
    // the connection still works
    n.peer.write_all(b"x").unwrap();
    n.r.begin("recv_begin", &[i(n.conn), i(10), i(2000), i(911)]).unwrap();
    assert_eq!(n.r.done(2000).2, 1);
}

#[test]
fn cancel_before_completion_stops_the_read_and_delivers_nothing() {
    let mut n = net_rig();
    let op = n.r.begin("recv_begin", &[i(n.conn), i(10), i(5000), i(920)]).unwrap();
    assert_eq!(n.r.c("op_cancel", &[i(op)]).unwrap(), None);
    assert_eq!(n.r.releases(), vec![920], "the closure is released by the cancel");
    // data that arrives afterwards is NOT consumed by the cancelled operation
    n.peer.write_all(b"late").unwrap();
    assert!(n.r.event(60).is_none());
    n.r.begin("recv_begin", &[i(n.conn), i(10), i(2000), i(921)]).unwrap();
    let (_, st, len) = n.r.done(2000);
    assert_eq!((st, len), (0, 4), "the bytes were still on the socket");
    // a second cancel of the same handle is an idempotent no-op, with no second release
    assert_eq!(n.r.c("op_cancel", &[i(op)]).unwrap(), None);
    assert!(n.r.releases().iter().all(|c| *c != 920));
}

#[test]
fn cancel_after_completion_before_delivery_drops_the_event_once() {
    let mut n = net_rig();
    let op = n.r.begin("recv_begin", &[i(n.conn), i(10), i(5000), i(930)]).unwrap();
    n.peer.write_all(b"ab").unwrap();
    let ev = n.r.event(2000).expect("completed");
    // the race: cancel after the event was produced, before it was delivered
    assert_eq!(n.r.c("op_cancel", &[i(op)]).unwrap(), None);
    assert!(!n.r.cap.is_event_valid(&ev), "a completion that races a cancel is dropped");
    assert_eq!(n.r.releases(), vec![930]);
}

#[test]
fn double_completion_is_refused() {
    let mut n = net_rig();
    n.r.begin("recv_begin", &[i(n.conn), i(10), i(5000), i(940)]).unwrap();
    n.peer.write_all(b"ab").unwrap();
    let ev = n.r.event(2000).expect("completed");
    assert!(n.r.cap.is_event_valid(&ev));
    assert!(!n.r.cap.is_event_valid(&ev), "the same completion is never delivered twice");
    assert_eq!(n.r.releases(), vec![940]);
    assert!(n.r.event(30).is_none());
}

#[test]
fn a_forged_or_stale_operation_handle_is_denied_and_failed_begins_release_their_closure() {
    let mut n = net_rig();
    assert_eq!(status(&n.r.c("op_cancel", &[i(123_456)])), 2);
    // bad arguments: status 16, the closure is released anyway (the host owned it from the call on)
    assert_eq!(n.r.begin("recv_begin", &[i(n.conn), i(0), i(100), i(950)]), Err(16));
    assert_eq!(n.r.begin("recv_begin", &[i(n.conn), i(10), i(0), i(951)]), Err(16));
    assert_eq!(n.r.begin("recv_begin", &[i(777), i(10), i(100), i(952)]), Err(2));
    assert_eq!(n.r.begin("connect_begin", &[i(9), i(100), i(953)]), Err(16));
    assert_eq!(n.r.releases(), vec![950, 951, 952, 953]);
}

#[test]
fn one_operation_per_direction_and_blocking_calls_respect_it() {
    let mut n = net_rig();
    let a = n.r.begin("recv_begin", &[i(n.conn), i(10), i(5000), i(960)]).unwrap();
    assert_eq!(n.r.begin("recv_begin", &[i(n.conn), i(10), i(5000), i(961)]), Err(20));
    assert_eq!(status(&n.r.c("recv", &[i(n.conn), i(10), i(10)])), 20);
    // a write is another direction
    n.r.begin("write_begin", &[i(n.conn), Value::Bytes(vec![1]), i(1000), i(962)]).unwrap();
    n.r.c("op_cancel", &[i(a)]).unwrap();
    assert!(n.r.releases().contains(&961));
}

#[test]
fn closing_a_connection_ends_its_operations_with_closed() {
    let mut n = net_rig();
    n.r.begin("recv_begin", &[i(n.conn), i(10), i(5000), i(970)]).unwrap();
    n.r.c("close", &[i(n.conn)]).unwrap();
    let (_, st, _) = n.r.done(500);
    assert_eq!(st, 19);
}

#[test]
fn accept_async_and_cancelled_accept_leaves_no_connection() {
    let lp = free_port();
    let p = NetProvider::new(&[], &[format!("127.0.0.1:{lp}")]).unwrap();
    let mut r = Rig::new(&p);
    let l = r.h("listen", &[i(0)]);
    let op = r.begin("accept_begin", &[i(l), i(5000), i(980)]).unwrap();
    assert_eq!(r.begin("accept_begin", &[i(l), i(5000), i(981)]), Err(20), "one accept per listener");
    let _c = TcpStream::connect(("127.0.0.1", lp)).unwrap();
    let (dop, st, conn) = r.done(2000);
    assert_eq!((dop, st), (op, 0));
    assert!(r.c("close", &[i(conn)]).is_ok());
    // cancel an accept: a later client is not taken by it
    let op2 = r.begin("accept_begin", &[i(l), i(5000), i(982)]).unwrap();
    r.c("op_cancel", &[i(op2)]).unwrap();
    let _c2 = TcpStream::connect(("127.0.0.1", lp)).unwrap();
    assert!(r.event(60).is_none());
    // the blocking accept still sees the waiting client
    assert!(r.c("accept", &[i(l), i(1000)]).is_ok());
    // timeout
    r.begin("accept_begin", &[i(l), i(30), i(983)]).unwrap();
    assert_eq!(r.done(2000).1, 18);
}

#[test]
fn cancelled_connect_drops_the_half_made_connection() {
    // a port nobody listens on: the connect is refused quickly; a cancel before that delivers nothing
    let port = free_port();
    let p = NetProvider::new(&[format!("127.0.0.1:{port}")], &[]).unwrap();
    let mut r = Rig::new(&p);
    let op = r.begin("connect_begin", &[i(0), i(2000), i(990)]).unwrap();
    r.c("op_cancel", &[i(op)]).unwrap();
    assert!(r.event(60).is_none());
    assert_eq!(r.releases(), vec![990]);
    r.begin("connect_begin", &[i(0), i(2000), i(991)]).unwrap();
    assert_eq!(r.done(2000).1, 17);
}

#[test]
fn the_async_operation_table_is_bounded() {
    let srv = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = srv.local_addr().unwrap().port();
    let p = NetProvider::new(&[format!("127.0.0.1:{port}")], &[]).unwrap();
    let g = p.gauge();
    let mut r = Rig::new(&p);
    // connects pile up against the 16 open connection limit (the ones in flight count)
    let mut ok = 0;
    let mut limited = 0;
    for k in 0..40 {
        match r.begin("connect_begin", &[i(0), i(2000), i(1000 + k)]) {
            Ok(_) => ok += 1,
            Err(20) => limited += 1,
            Err(e) => panic!("{e}"),
        }
    }
    assert_eq!(ok, 16);
    assert_eq!(limited, 24);
    assert_eq!(g.running() + g.ready(), 16);
    drop(r);
    assert_eq!(g.running() + g.ready(), 0, "dropping the capability ends its operations");
}

// ---- host:proc ---------------------------------------------------------------------------------------

fn proc_rig(prog: &str, timeout_secs: u64) -> (Rig, std::sync::Arc<oxiscript_runtime::caps::asyncop::OpGauge>) {
    let p = ProcProvider::new(&[prog.to_string()], ProcConfig::new(timeout_secs, 1024, vec![]).unwrap()).unwrap();
    (Rig::new(&p), p.gauge())
}

fn command(r: &mut Rig, args: &[&str]) -> i32 {
    let cmd = r.h("command", &[i(0)]);
    for a in args {
        r.c("arg", &[i(cmd), Value::Str((*a).to_string())]).unwrap();
    }
    cmd
}

#[test]
fn proc_run_async_completes_with_a_run_handle() {
    let (mut r, g) = proc_rig("/bin/echo", 10);
    let cmd = command(&mut r, &["hi"]);
    let op = r.begin("run_begin", &[i(cmd), i(0), i(1100)]).unwrap();
    assert!(g.running() + g.ready() >= 1);
    let (dop, st, run) = r.done(5000);
    assert_eq!((dop, st), (op, 0));
    assert_eq!(r.releases(), vec![1100]);
    assert_eq!(r.h("exit_code", &[i(run)]), 0);
    assert_eq!(r.c("stdout", &[i(run), i(0), i(100)]).unwrap(), Some(Value::Bytes(b"hi\n".to_vec())));
    r.c("release", &[i(run)]).unwrap();
    // the Cmd was consumed by the begin call
    assert_eq!(status(&r.c("discard", &[i(cmd)])), 2);
    assert_eq!(g.running() + g.ready(), 0);
}

#[test]
fn proc_cancel_kills_the_child_and_delivers_nothing() {
    let (mut r, g) = proc_rig("/bin/sleep", 30);
    let cmd = command(&mut r, &["30"]);
    let t0 = Instant::now();
    let op = r.begin("run_begin", &[i(cmd), i(0), i(1110)]).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(r.c("op_cancel", &[i(op)]).unwrap(), None);
    assert_eq!(r.releases(), vec![1110]);
    assert!(r.event(150).is_none());
    assert_eq!(g.running() + g.ready(), 0);
    assert!(t0.elapsed() < Duration::from_secs(10), "the run did not wait for the child");
    // no Run handle leaked: all 8 live slots are still free
    for k in 0..8 {
        let c = command(&mut r, &["0"]);
        let o = r.begin("run_begin", &[i(c), i(0), i(1200 + k)]);
        assert!(o.is_ok() || k >= 7, "{o:?} at {k}");
        if let Ok(o) = o {
            r.c("op_cancel", &[i(o)]).unwrap();
        }
    }
}

#[test]
fn proc_time_limit_is_per_operation_and_failed_begins_release() {
    let (mut r, _) = proc_rig("/bin/sleep", 1);
    let cmd = command(&mut r, &["30"]);
    r.begin("run_begin", &[i(cmd), i(200), i(1300)]).unwrap();
    let (_, st, run) = r.done(5000);
    assert_eq!(st, 0);
    assert_eq!(r.h("outcome", &[i(run)]), 2, "stopped by the time limit");
    // a forged Cmd, a negative timeout
    assert_eq!(r.begin("run_begin", &[i(4242), i(0), i(1301)]), Err(2));
    let c2 = command(&mut r, &["0"]);
    assert_eq!(r.begin("run_begin", &[i(c2), i(-1), i(1302)]), Err(16));
    assert_eq!(r.releases(), vec![1300, 1301, 1302]);
}

#[test]
fn proc_runs_per_turn_budget_applies_to_async_runs() {
    let (mut r, _) = proc_rig("/bin/echo", 10);
    let mut limited = 0;
    for k in 0..12 {
        let c = command(&mut r, &["x"]);
        match r.begin("run_begin", &[i(c), i(0), i(1400 + k)]) {
            Ok(_) => {}
            Err(17) => limited += 1,
            Err(e) => panic!("{e}"),
        }
    }
    assert!(limited >= 4, "{limited}");
    r.cap.begin_turn();
}

// ---- host:fs -----------------------------------------------------------------------------------------

fn fs_rig(spec: &str) -> (Rig, i32, std::path::PathBuf) {
    let base = std::env::temp_dir().join(format!("oxs-a4-fs-{}-{}", std::process::id(), spec.len() + free_port() as usize));
    std::fs::create_dir_all(&base).unwrap();
    let g = parse_grant(&format!("{}{}", base.display(), spec)).unwrap();
    let p = FsProvider::new(&[g], 64).unwrap();
    let mut r = Rig::new(&p);
    let dir = r.h("root", &[i(0)]);
    (r, dir, base)
}

#[test]
fn fs_write_and_read_async_deliver_at_the_next_pump_never_inside_begin() {
    let (mut r, dir, base) = fs_rig("");
    let w = r.begin("write_file_begin", &[i(dir), Value::Str("a.txt".into()), Value::Bytes(b"hello".to_vec()), i(1500)]).unwrap();
    // nothing is delivered by the begin call itself; the completion comes with the pump
    let (dop, st, v) = r.done(100);
    assert_eq!((dop, st, v), (w, 0, 0));
    assert_eq!(std::fs::read(base.join("a.txt")).unwrap(), b"hello");
    let rd = r.begin("read_begin", &[i(dir), Value::Str("a.txt".into()), Value::I64(1), i(100), i(1501)]).unwrap();
    let (dop, st, len) = r.done(100);
    assert_eq!((dop, st, len), (rd, 0, 4));
    // the pull is repeatable (out-buffer protocol) until op_cancel releases it
    assert_eq!(r.c("read_take", &[i(rd)]).unwrap(), Some(Value::Bytes(b"ello".to_vec())));
    assert_eq!(r.c("read_take", &[i(rd)]).unwrap(), Some(Value::Bytes(b"ello".to_vec())));
    assert_eq!(r.c("op_cancel", &[i(rd)]).unwrap(), None);
    assert_eq!(status(&r.c("read_take", &[i(rd)])), 2);
    assert_eq!(r.c("op_cancel", &[i(rd)]).unwrap(), None, "idempotent");
    // text and append
    r.begin("append_begin", &[i(dir), Value::Str("a.txt".into()), Value::Bytes(b"!".to_vec()), i(1502)]).unwrap();
    r.done(100);
    let t = r.begin("read_str_begin", &[i(dir), Value::Str("a.txt".into()), Value::I64(0), i(100), i(1503)]).unwrap();
    assert_eq!(r.done(100).2, 6);
    assert_eq!(r.c("read_str_take", &[i(t)]).unwrap(), Some(Value::Str("hello!".into())));
    // the wrong pull for the kind is denied
    assert_eq!(status(&r.c("read_take", &[i(t)])), 2);
    assert_eq!(r.releases(), vec![1500, 1501, 1502, 1503]);
}

#[test]
fn fs_errors_are_the_status_of_the_begin_call_and_keep_the_closure_balance() {
    let (mut r, dir, _) = fs_rig(":ro");
    assert_eq!(r.begin("write_file_begin", &[i(dir), Value::Str("a".into()), Value::Bytes(vec![1]), i(1600)]), Err(18));
    assert_eq!(r.begin("read_begin", &[i(dir), Value::Str("missing".into()), Value::I64(0), i(10), i(1601)]), Err(16));
    assert_eq!(r.begin("read_begin", &[i(dir), Value::Str("../x".into()), Value::I64(0), i(10), i(1602)]), Err(17));
    assert_eq!(r.begin("read_begin", &[i(999), Value::Str("a".into()), Value::I64(0), i(10), i(1603)]), Err(2));
    assert_eq!(r.releases(), vec![1600, 1601, 1602, 1603]);
}

#[test]
fn fs_cancel_after_the_work_does_not_undo_it() {
    let (mut r, dir, base) = fs_rig("");
    let w = r.begin("write_file_begin", &[i(dir), Value::Str("b.txt".into()), Value::Bytes(b"done".to_vec()), i(1700)]).unwrap();
    let ev = r.event(100).expect("ready");
    r.c("op_cancel", &[i(w)]).unwrap();
    assert!(!r.cap.is_event_valid(&ev));
    assert_eq!(r.releases(), vec![1700]);
    assert_eq!(std::fs::read(base.join("b.txt")).unwrap(), b"done", "side effects are not rolled back (AS-53)");
}

#[test]
fn fs_async_operations_are_bounded() {
    let (mut r, dir, base) = fs_rig("");
    let mut refused_write = false;
    let mut hs = Vec::new();
    let mut refused = None;
    std::fs::create_dir_all(base.join("sub")).unwrap();
    for k in 0..40 {
        match r.begin("read_begin", &[i(dir), Value::Str("sub".into()), Value::I64(0), i(1), i(1800 + k)]) {
            Ok(h) => hs.push(h),
            Err(e) => {
                refused = Some(e);
                break;
            }
        }
    }
    // a directory is refused (19, `FsErr::Refused`) by read, so nothing starts: use write_file for the bound
    // (an empty path would be 17, a bad path, before the file is even opened)
    assert_eq!(refused, Some(19));
    for k in 0..40 {
        match r.begin("write_file_begin", &[i(dir), Value::Str(format!("f{k}")), Value::Bytes(vec![]), i(1900 + k)]) {
            Ok(h) => hs.push(h),
            Err(e) => {
                assert_eq!(e, 22, "the operation table is full: limit");
                // refused before the work: the file was not written
                assert!(!base.join(format!("f{k}")).exists(), "a refused begin must not have written");
                refused_write = true;
                break;
            }
        }
    }
    assert!(refused_write);
    assert_eq!(hs.len(), 32, "the table holds exactly its capacity (MAX_ASYNC_OPS)");
}
