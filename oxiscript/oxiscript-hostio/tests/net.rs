//! `host:net@1`: grants, pinned resolution, limits and escape attempts. Loopback and ephemeral
//! ports only; nothing here touches the network (stage 8.IO slice 2).
#![cfg(unix)]
#![allow(clippy::many_single_char_names, clippy::struct_field_names, clippy::cloned_ref_to_slice_refs, clippy::similar_names, clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_wrap, clippy::cast_possible_truncation, clippy::cast_sign_loss)]

use oxiscript_abi::idl::Interface;
use oxiscript_hostio::net::{MAX_CONNS, MAX_OPS_PER_TURN};
use oxiscript_hostio::{parse_connect_grant, parse_listen_grant, NetProvider};
use oxiscript_runtime::capability::{Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Rig {
    cap: Box<dyn Capability>,
    itf: Interface,
}

fn rig(p: &NetProvider) -> Rig {
    Rig { cap: p.instantiate(&InstanceCtx { namespace: "t".into(), seed: 0xabcd_1234 }), itf: p.interface().clone() }
}

fn st(r: &Result<Option<Value>, HostError>) -> i32 {
    match r {
        Err(HostError::Status(n)) => *n,
        Err(HostError::Denied) => 2,
        other => panic!("expected a status, got {other:?}"),
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

impl Rig {
    fn c(&mut self, f: &str, args: &[Value]) -> Result<Option<Value>, HostError> {
        let func = self.itf.fns.iter().find(|x| x.name == f).unwrap_or_else(|| panic!("no fn {f}")).clone();
        self.cap.call(&func, args)
    }
    fn i(&mut self, f: &str, args: &[Value]) -> i32 {
        match self.c(f, args) {
            Ok(Some(Value::I32(v))) => v,
            other => panic!("{f}: {other:?}"),
        }
    }
    fn connect(&mut self, idx: i32) -> Result<i32, i32> {
        match self.c("connect", &[Value::I32(idx), Value::I32(2000)]) {
            Ok(Some(Value::I32(h))) => Ok(h),
            other => Err(st(&other)),
        }
    }
    fn read(&mut self, h: i32, max: i32, ms: i32) -> Result<Vec<u8>, i32> {
        match self.c("recv", &[Value::I32(h), Value::I32(max), Value::I32(ms)]) {
            Ok(Some(Value::I32(_))) => {}
            other => return Err(st(&other)),
        }
        // `chunk` is idempotent: asking twice gives the same bytes
        let a = self.c("chunk", &[Value::I32(h)]);
        let b = self.c("chunk", &[Value::I32(h)]);
        assert_eq!(a, b);
        match a {
            Ok(Some(Value::Bytes(b))) => Ok(b),
            other => Err(st(&other)),
        }
    }
    fn write(&mut self, h: i32, data: &[u8]) -> Result<(), i32> {
        match self.c("write", &[Value::I32(h), Value::Bytes(data.to_vec()), Value::I32(2000)]) {
            Ok(None) => Ok(()),
            other => Err(st(&other)),
        }
    }
}

fn grants(c: &[String], l: &[String]) -> NetProvider {
    NetProvider::new(c, l).unwrap()
}

/// A server that echoes everything it receives until the peer closes, one thread per connection.
fn echo_server() -> (SocketAddr, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = Arc::clone(&n);
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            n2.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                let mut s = s;
                let mut b = [0u8; 4096];
                while let Ok(k) = s.read(&mut b) {
                    if k == 0 || s.write_all(&b[..k]).is_err() {
                        break;
                    }
                }
            });
        }
    });
    (addr, n)
}

#[test]
fn grant_specs_are_exact_and_strict() {
    assert!(parse_connect_grant("127.0.0.1:80").is_ok());
    assert!(parse_connect_grant("localhost:8080").is_ok());
    assert!(parse_connect_grant("[::1]:8080").is_ok());
    assert!(parse_connect_grant("example.org:443").is_ok());
    for bad in ["", "host", "host:", ":80", "host:0", "host:65536", "host:-1", "host:80x", "a b:80", "a/b:80", "a@b:80", "[::1:80", "[::1]80", "-x:80", ".x:80", "host:80:81", "*:80", "http://host:80", "ho\0st:80", "host:+80"] {
        assert!(parse_connect_grant(bad).is_err(), "`{bad}` was accepted");
    }
    assert_eq!(parse_listen_grant("127.0.0.1:9000").unwrap(), "127.0.0.1:9000".parse().unwrap());
    assert!(parse_listen_grant("[::1]:9000").is_ok());
    for bad in ["localhost:9000", "127.0.0.1:0", "127.0.0.1", "0.0.0.0", ":9000", "example.org:9000", "127.0.0.1:99999"] {
        assert!(parse_listen_grant(bad).is_err(), "`{bad}` was accepted");
    }
    assert!(NetProvider::new(&[], &[]).is_err());
    assert!(NetProvider::new(&["127.0.0.1:9".to_string(), "127.0.0.1:9".to_string()], &[]).is_err(), "granted twice");
    let w = NetProvider::new(&[], &["0.0.0.0:9000".to_string(), "127.0.0.1:9001".to_string()]).unwrap();
    assert_eq!(w.warnings().len(), 1, "{:?}", w.warnings());
    assert!(w.warnings()[0].contains("0.0.0.0:9000"));
}

#[test]
fn a_granted_connection_carries_bytes_both_ways() {
    let (addr, _) = echo_server();
    let p = grants(&[addr.to_string()], &[]);
    let mut r = rig(&p);
    assert_eq!((r.i("connect_count", &[]), r.i("listen_count", &[])), (1, 0));
    assert_eq!(r.c("connect_name", &[Value::I32(0)]).unwrap(), Some(Value::Str(addr.to_string())));
    let c = r.connect(0).unwrap();
    r.write(c, b"hello").unwrap();
    let mut got = Vec::new();
    while got.len() < 5 {
        got.extend(r.read(c, 100, 2000).unwrap());
    }
    assert_eq!(got, b"hello");
    // nothing to read: a timeout, and the connection is still usable
    let t = Instant::now();
    assert_eq!(r.read(c, 10, 150), Err(18));
    assert!(t.elapsed() >= Duration::from_millis(140) && t.elapsed() < Duration::from_secs(3));
    r.write(c, b"again").unwrap();
    assert_eq!(r.read(c, 100, 2000).unwrap(), b"again");
    r.c("close", &[Value::I32(c)]).unwrap();
    assert_eq!(st(&r.c("close", &[Value::I32(c)])), 2, "closed twice");
    assert_eq!(r.read(c, 1, 10), Err(2), "read after close");
}

#[test]
fn the_end_of_the_stream_is_an_empty_read_and_a_reset_is_a_status() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let p = grants(&[addr.to_string()], &[]);
    let mut r = rig(&p);
    let c = r.connect(0).unwrap();
    let (mut s, _) = l.accept().unwrap();
    s.write_all(b"bye").unwrap();
    drop(s);
    assert_eq!(r.read(c, 10, 2000).unwrap(), b"bye");
    assert_eq!(r.read(c, 10, 2000).unwrap(), b"", "EOF");
    assert_eq!(r.read(c, 10, 2000).unwrap(), b"", "EOF again");
    // writing into a connection the peer closed ends in 19 within a few writes
    let mut status = None;
    for _ in 0..50 {
        if let Err(e) = r.write(c, &[0u8; 8192]) {
            status = Some(e);
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(status, Some(19));
}

#[test]
fn nothing_but_the_granted_address_is_reachable() {
    let (granted, hits) = echo_server();
    let (other, other_hits) = echo_server();
    let nl = TcpListener::bind("127.0.0.1:0").unwrap();
    nl.set_nonblocking(true).unwrap();
    let p = grants(&[granted.to_string()], &[]);
    let mut r = rig(&p);
    // the interface has no way to name a host or port; every index but 0 is refused
    for idx in [-1, 1, 2, 99, i32::MIN, i32::MAX] {
        assert_eq!(r.connect(idx), Err(16), "{idx}");
    }
    let c = r.connect(0).unwrap();
    r.c("close", &[Value::I32(c)]).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(other_hits.load(Ordering::SeqCst), 0, "{other} was contacted");
    assert!(nl.accept().is_err());
    // the same host, another port: a different grant is needed
    assert_ne!(granted.port(), other.port());
}

#[test]
fn a_refused_connection_and_a_closed_port_are_a_status() {
    let port = free_port();
    let p = grants(&[format!("127.0.0.1:{port}")], &[]);
    let mut r = rig(&p);
    assert_eq!(r.connect(0), Err(17));
    for ms in [0, -1, 30001, i32::MIN, i32::MAX] {
        assert_eq!(st(&r.c("connect", &[Value::I32(0), Value::I32(ms)])), 16, "timeout {ms}");
    }
}

#[test]
fn a_name_is_resolved_once_and_never_again() {
    let (addr, hits) = echo_server();
    let (evil, evil_hits) = echo_server();
    let calls = Arc::new(AtomicUsize::new(0));
    let c2 = Arc::clone(&calls);
    let (a, e) = (addr, evil);
    // the first answer is the granted server; every later answer would be the attacker's
    let resolver = move |host: &str, port: u16| -> std::io::Result<Vec<SocketAddr>> {
        assert_eq!(host, "rebind.test");
        let _ = port;
        let n = c2.fetch_add(1, Ordering::SeqCst);
        Ok(vec![if n == 0 { a } else { e }])
    };
    // the port in the grant must match what the resolver answers
    let spec = format!("rebind.test:{}", addr.port());
    let p = NetProvider::with_resolver(&[spec.clone()], &[], &resolver).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1, "one lookup at start");
    assert!(p.describe()[0].contains(&addr.to_string()), "the notice shows what the name resolved to: {:?}", p.describe());
    let mut r = rig(&p);
    for _ in 0..5 {
        let c = r.connect(0).unwrap();
        r.c("close", &[Value::I32(c)]).unwrap();
    }
    // a new run instance does not look it up again either
    let mut r2 = rig(&p);
    let c = r2.connect(0).unwrap();
    r2.c("close", &[Value::I32(c)]).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1, "connect never resolves a name");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(hits.load(Ordering::SeqCst), 6);
    assert_eq!(evil_hits.load(Ordering::SeqCst), 0, "the re-pointed name was followed");
}

#[test]
fn a_name_that_resolves_wrongly_is_refused_at_start() {
    let ok = |a: &str| -> Vec<SocketAddr> { vec![a.parse().unwrap()] };
    let none = |_: &str, _: u16| Ok(Vec::new());
    assert!(NetProvider::with_resolver(&["x.test:80".to_string()], &[], &none).err().unwrap().contains("no address"));
    let failing = |_: &str, _: u16| Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no such host"));
    assert!(NetProvider::with_resolver(&["x.test:80".to_string()], &[], &failing).err().unwrap().contains("cannot resolve"));
    // an answer on another port than the grant names is not a grant
    let other_port = move |_: &str, _: u16| Ok(ok("127.0.0.1:81"));
    assert!(NetProvider::with_resolver(&["x.test:80".to_string()], &[], &other_port).err().unwrap().contains("another port"));
    // an IP literal is never given to the resolver
    let never = |_: &str, _: u16| -> std::io::Result<Vec<SocketAddr>> { panic!("an IP literal was resolved") };
    assert!(NetProvider::with_resolver(&["127.0.0.1:80".to_string(), "[::1]:80".to_string()], &[], &never).is_ok());
}

#[test]
fn several_addresses_are_tried_in_order_and_only_those() {
    let (addr, _) = echo_server();
    let dead = free_port();
    let v6_dead: SocketAddr = format!("[::1]:{}", addr.port()).parse().unwrap();
    let dead4: SocketAddr = format!("127.0.0.1:{dead}").parse().unwrap();
    let _ = dead4;
    let resolver = move |_: &str, _: u16| Ok(vec![v6_dead, addr]);
    let p = NetProvider::with_resolver(&[format!("multi.test:{}", addr.port())], &[], &resolver).unwrap();
    let mut r = rig(&p);
    // `::1` has no listener there (or it is not the echo server): the next address is used
    let c = r.connect(0).unwrap();
    r.write(c, b"x").unwrap();
    assert_eq!(r.read(c, 10, 2000).unwrap(), b"x");
}

#[test]
fn an_ipv4_mapped_ipv6_grant_is_the_ipv4_address() {
    let (addr, hits) = echo_server();
    let spec = format!("[::ffff:127.0.0.1]:{}", addr.port());
    let p = grants(&[spec], &[]);
    let mut r = rig(&p);
    // the connection is made to 127.0.0.1 and the peer check normalises it
    let c = r.connect(0).expect("a mapped address that denotes the granted IPv4 address");
    r.c("close", &[Value::I32(c)]).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[test]
fn connection_and_data_limits() {
    let (addr, _) = echo_server();
    let p = grants(&[addr.to_string()], &[]);
    let mut r = rig(&p);
    let hs: Vec<i32> = (0..MAX_CONNS).map(|_| r.connect(0).unwrap()).collect();
    assert_eq!(r.connect(0), Err(20), "the 17th open connection");
    r.c("close", &[Value::I32(hs[0])]).unwrap();
    let c = r.connect(0).unwrap();
    // chunk limits
    assert_eq!(r.write(c, &vec![0u8; 65537]), Err(16));
    r.write(c, &vec![1u8; 65536]).unwrap();
    for bad in [0, -1, 65537, i32::MAX] {
        assert_eq!(r.read(c, bad, 100), Err(16), "max {bad}");
    }
    for bad in [0, -5, 30001] {
        assert_eq!(r.read(c, 10, bad), Err(16), "timeout {bad}");
    }
    assert_eq!(st(&r.c("write", &[Value::I32(c), Value::Bytes(vec![1]), Value::I32(0)])), 16);
    // bytes per turn: 16 MiB
    let mut moved = 65536u64;
    let mut hit = None;
    for _ in 0..400 {
        match r.write(c, &vec![2u8; 65536]) {
            Ok(()) => moved += 65536,
            Err(e) => {
                hit = Some(e);
                break;
            }
        }
        // keep the echo flowing so the socket buffers never fill
        let mut got = 0;
        while got < 65536 {
            match r.read(c, 65536, 2000) {
                Ok(b) => {
                    got += b.len();
                    moved += b.len() as u64;
                }
                Err(e) => {
                    hit = Some(e);
                    break;
                }
            }
        }
        if hit.is_some() {
            break;
        }
    }
    assert_eq!(hit, Some(20), "moved {moved}");
    assert!(moved <= 16 * 1024 * 1024 + 2 * 65536, "{moved}");
    // a new turn starts fresh
    r.cap.begin_turn();
    assert_eq!(r.write(c, b"fresh"), Ok(()));
}

#[test]
fn calls_per_turn_are_limited_and_refusals_cost_fuel() {
    let port = free_port();
    let p = grants(&[format!("127.0.0.1:{port}")], &[]);
    let mut r = rig(&p);
    assert_eq!(r.cap.take_fuel_cost(), 0);
    let mut refused = None;
    for i in 0..(MAX_OPS_PER_TURN + 5) {
        assert!(r.c("recv", &[Value::I32(7), Value::I32(1), Value::I32(1)]).is_err(), "a forged handle read something");
        assert!(r.cap.take_fuel_cost() != 0, "a refused call at {i} was free");
        if matches!(r.c("connect", &[Value::I32(5), Value::I32(1)]), Err(HostError::Status(20))) {
            refused = Some(i);
            break;
        }
    }
    assert!(refused.is_some(), "no per-turn call limit");
    r.cap.begin_turn();
    assert!(!matches!(r.c("connect", &[Value::I32(5), Value::I32(1)]), Err(HostError::Status(20))));
}

#[test]
fn forged_handles_are_denied_and_the_two_kinds_do_not_mix() {
    let (addr, _) = echo_server();
    let lport = free_port();
    let p = grants(&[addr.to_string()], &[format!("127.0.0.1:{lport}")]);
    let mut r = rig(&p);
    let c = r.connect(0).unwrap();
    let l = r.i("listen", &[Value::I32(0)]);
    for forged in [0, 1, -1, 7, i32::MAX, i32::MIN, c ^ 1, c.wrapping_add(1), l ^ 1, l.wrapping_sub(1)] {
        for f in ["close", "close_listener", "local_port"] {
            if forged != c && forged != l {
                assert_eq!(st(&r.c(f, &[Value::I32(forged)])), 2, "{f}({forged})");
            }
        }
    }
    // a connection handle is no listener and a listener is no connection
    assert_eq!(st(&r.c("local_port", &[Value::I32(c)])), 2);
    assert_eq!(st(&r.c("accept", &[Value::I32(c), Value::I32(10)])), 2);
    assert_eq!(st(&r.c("close_listener", &[Value::I32(c)])), 2);
    assert_eq!(st(&r.c("close", &[Value::I32(l)])), 2);
    assert_eq!(r.read(l, 1, 10), Err(2));
    assert_eq!(r.write(l, b"x"), Err(2));
}

#[test]
fn a_listener_binds_exactly_the_granted_address_and_accepts() {
    let port = free_port();
    let p = grants(&[], &[format!("127.0.0.1:{port}")]);
    let mut r = rig(&p);
    assert_eq!((r.i("connect_count", &[]), r.i("listen_count", &[])), (0, 1));
    assert_eq!(r.c("listen_name", &[Value::I32(0)]).unwrap(), Some(Value::Str(format!("127.0.0.1:{port}"))));
    for idx in [-1, 1, 5] {
        assert_eq!(st(&r.c("listen", &[Value::I32(idx)])), 16);
    }
    let l = r.i("listen", &[Value::I32(0)]);
    assert_eq!(r.i("local_port", &[Value::I32(l)]), i32::from(port));
    // one listener per grant at a time
    assert_eq!(st(&r.c("listen", &[Value::I32(0)])), 20);
    // nothing waiting: a timeout
    let t = Instant::now();
    assert_eq!(st(&r.c("accept", &[Value::I32(l), Value::I32(150)])), 18);
    assert!(t.elapsed() >= Duration::from_millis(140));
    // a client arrives
    let client = std::thread::spawn(move || {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(b"GET / ").unwrap();
        let mut b = [0u8; 5];
        s.read_exact(&mut b).unwrap();
        b
    });
    let c = match r.c("accept", &[Value::I32(l), Value::I32(5000)]) {
        Ok(Some(Value::I32(c))) => c,
        other => panic!("{other:?}"),
    };
    assert_eq!(r.read(c, 100, 2000).unwrap(), b"GET / ");
    r.write(c, b"reply").unwrap();
    assert_eq!(&client.join().unwrap(), b"reply");
    r.c("close", &[Value::I32(c)]).unwrap();
    // closing the listener frees the grant, and the port can be bound again
    r.c("close_listener", &[Value::I32(l)]).unwrap();
    let l2 = r.i("listen", &[Value::I32(0)]);
    r.c("close_listener", &[Value::I32(l2)]).unwrap();
}

#[test]
fn a_port_in_use_and_a_dropped_instance_are_handled() {
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = busy.local_addr().unwrap().port();
    let p = grants(&[], &[format!("127.0.0.1:{port}")]);
    let mut r = rig(&p);
    assert_eq!(st(&r.c("listen", &[Value::I32(0)])), 21, "the address is in use");
    // the failed attempt did not keep the grant taken
    drop(busy);
    let l = r.i("listen", &[Value::I32(0)]);
    let _ = l;
    // dropping the instance (a reload) frees the grant and closes the socket
    drop(r);
    let mut r2 = rig(&p);
    let l2 = r2.i("listen", &[Value::I32(0)]);
    r2.c("close_listener", &[Value::I32(l2)]).unwrap();
}

#[test]
fn a_connection_from_a_listener_hits_the_connection_limit_too() {
    let port = free_port();
    let p = grants(&[], &[format!("127.0.0.1:{port}")]);
    let mut r = rig(&p);
    let l = r.i("listen", &[Value::I32(0)]);
    let mut clients = Vec::new();
    for _ in 0..MAX_CONNS {
        clients.push(TcpStream::connect(("127.0.0.1", port)).unwrap());
        assert!(matches!(r.c("accept", &[Value::I32(l), Value::I32(2000)]), Ok(Some(Value::I32(_)))));
    }
    clients.push(TcpStream::connect(("127.0.0.1", port)).unwrap());
    assert_eq!(st(&r.c("accept", &[Value::I32(l), Value::I32(500)])), 20);
}

#[test]
fn an_accepted_connection_waits_for_late_data() {
    let port = free_port();
    let p = grants(&[], &[format!("127.0.0.1:{port}")]);
    let mut r = rig(&p);
    let l = r.i("listen", &[Value::I32(0)]);
    let client = std::thread::spawn(move || {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        s.write_all(b"late").unwrap();
        std::thread::sleep(Duration::from_millis(300));
    });
    let c = r.i("accept", &[Value::I32(l), Value::I32(5000)]);
    let t = Instant::now();
    assert_eq!(r.read(c, 100, 2000).unwrap(), b"late");
    assert!(t.elapsed() >= Duration::from_millis(100), "the read did not wait: {:?}", t.elapsed());
    client.join().unwrap();
}

#[test]
fn a_refused_read_never_takes_bytes_off_the_socket() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let p = grants(&[addr.to_string()], &[]);
    let mut r = rig(&p);
    let c = r.connect(0).unwrap();
    let (peer, _) = l.accept().unwrap();
    // use up the per-turn budget of 16 MiB with reads of 64 KiB each
    let block = vec![9u8; 65536];
    let sender = {
        let mut peer2 = peer.try_clone().unwrap();
        std::thread::spawn(move || {
            for _ in 0..(16 * 16) {
                peer2.write_all(&block).unwrap();
            }
            peer2.write_all(b"precious").unwrap();
        })
    };
    // read until the per-turn budget refuses a read
    let mut got: Vec<u8> = Vec::new();
    loop {
        match r.read(c, 65536, 2000) {
            Ok(b) => got.extend(b),
            Err(e) => {
                assert_eq!(e, 20);
                break;
            }
        }
    }
    assert!(got.len() <= 16 * 1024 * 1024);
    // nothing was lost by the refusal: the next turn gets every remaining byte, in order
    r.cap.begin_turn();
    sender.join().unwrap();
    while got.len() < 16 * 1024 * 1024 + 8 {
        got.extend(r.read(c, 65536, 2000).unwrap());
    }
    assert_eq!(got.len(), 16 * 1024 * 1024 + 8);
    assert!(got.starts_with(&[9u8; 16]) && got.ends_with(b"precious"));
    assert!(got[..16 * 1024 * 1024].iter().all(|b| *b == 9));
}
