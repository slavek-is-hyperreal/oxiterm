//! BAD ACTOR round of stage 8.IO slice 2 (`host:proc@1`, `host:net@1`): one regression test per
//! finding, BA-IO2-NN (docs/stages/8.IO/bad-actor-slice2.md). Loopback and ephemeral ports only.
#![cfg(unix)]
#![allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::doc_markdown, clippy::too_many_lines, clippy::many_single_char_names)]

use oxiscript_abi::idl::Interface;
use oxiscript_hostio::net::{MAX_CONNS_PER_RUN, MAX_OPS_PER_TURN};
use oxiscript_hostio::{NetProvider, ProcConfig, ProcProvider};
use oxiscript_runtime::capability::{Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

static N: AtomicU32 = AtomicU32::new(0);

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("oxs-ba2-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Rig {
    cap: Box<dyn Capability>,
    itf: Interface,
}

impl Rig {
    fn net(p: &NetProvider) -> Rig {
        Rig { cap: p.instantiate(&InstanceCtx { namespace: "t".into(), seed: 0x5eed }), itf: p.interface().clone() }
    }
    fn proc(p: &ProcProvider) -> Rig {
        Rig { cap: p.instantiate(&InstanceCtx { namespace: "t".into(), seed: 0x5eed }), itf: p.interface().clone() }
    }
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

fn i(v: i32) -> Value {
    Value::I32(v)
}

// ------------------------------------------------------------------------------------ host:net

/// BA-IO2-01: a server loop in `main` is one turn. Peers must not be able to use up a per-turn or
/// per-run budget that then stops the server: more accepted connections than the per-run limit
/// and more calls than the per-turn limit, all in ONE turn, still work.
#[test]
fn ba_io2_01_peers_cannot_use_up_a_budget_that_stops_a_server() {
    let port = free_port();
    let p = NetProvider::new(&[], &[format!("127.0.0.1:{port}")]).unwrap();
    let mut r = Rig::net(&p);
    let l = r.i("listen", &[i(0)]);
    let n = MAX_CONNS_PER_RUN as usize + 100;
    let client = std::thread::spawn(move || {
        for _ in 0..n {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(b"ping").unwrap();
            let mut b = [0u8; 4];
            s.read_exact(&mut b).unwrap();
            assert_eq!(&b, b"pong");
        }
    });
    let mut calls = 0u32;
    for k in 0..n {
        let c = match r.c("accept", &[i(l), i(5000)]) {
            Ok(Some(Value::I32(c))) => c,
            other => panic!("accept {k} (after {calls} calls): {other:?}"),
        };
        let mut got = Vec::new();
        while got.len() < 4 {
            assert!(matches!(r.c("recv", &[i(c), i(4), i(5000)]), Ok(Some(Value::I32(_)))), "recv {k}");
            match r.c("chunk", &[i(c)]) {
                Ok(Some(Value::Bytes(b))) => got.extend(b),
                other => panic!("{other:?}"),
            }
            calls += 2;
        }
        r.c("write", &[i(c), Value::Bytes(b"pong".to_vec()), i(5000)]).unwrap();
        r.c("close", &[i(c)]).unwrap();
        calls += 3;
    }
    client.join().unwrap();
    assert!(calls > MAX_OPS_PER_TURN && n as u64 > MAX_CONNS_PER_RUN);
    // calls on the listener stay free of the budget (a quiet server polling `accept` must not run
    // out of calls), and they still cost fuel
    let _ = r.cap.take_fuel_cost();
    for _ in 0..(MAX_OPS_PER_TURN + 10) {
        assert_eq!(r.i("local_port", &[i(l)]), i32::from(port));
    }
    assert!(r.cap.take_fuel_cost() > 0);
    assert_eq!(st(&r.c("accept", &[i(l), i(1)])), 18);
    // junk calls on handles that do not exist are still budgeted
    let mut limited = false;
    for _ in 0..(MAX_OPS_PER_TURN + 10) {
        if matches!(r.c("local_port", &[i(-7)]), Err(HostError::Status(20))) {
            limited = true;
            break;
        }
    }
    assert!(limited);
}

/// BA-IO2-01: `close` and `close_listener` are never refused by the call budget (a program at its
/// budget could otherwise not free its handles).
#[test]
fn ba_io2_01_closing_is_never_refused_by_the_call_budget() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let lport = free_port();
    let p = NetProvider::new(&[addr.to_string()], &[format!("127.0.0.1:{lport}")]).unwrap();
    let mut r = Rig::net(&p);
    let c = r.i("connect", &[i(0), i(2000)]);
    let lis = r.i("listen", &[i(0)]);
    // use up the per-turn budget with junk
    let mut limited = false;
    for _ in 0..(MAX_OPS_PER_TURN + 5) {
        if matches!(r.c("connect", &[i(9), i(1)]), Err(HostError::Status(20))) {
            limited = true;
            break;
        }
    }
    assert!(limited);
    assert_eq!(r.c("close", &[i(c)]), Ok(None));
    assert_eq!(r.c("close_listener", &[i(lis)]), Ok(None));
}

/// BA-IO2-03: a write that times out after part of the data went out must not answer "timed out,
/// nothing changed": a retry would send the first part twice. The connection is shut down and the
/// answer is "closed" (19); a plain timeout (18) means that none of the failed write was sent.
#[test]
fn ba_io2_03_a_write_cut_part_way_closes_the_connection() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let p = NetProvider::new(&[addr.to_string()], &[]).unwrap();
    let mut r = Rig::net(&p);
    let c = r.i("connect", &[i(0), i(2000)]);
    let (mut peer, _) = l.accept().unwrap();
    // the peer reads nothing until the program's writes fail
    let block = vec![7u8; 65536];
    let mut sent_ok = 0usize;
    let status = loop {
        match r.c("write", &[i(c), Value::Bytes(block.clone()), i(200)]) {
            Ok(None) => sent_ok += block.len(),
            other => break st(&other),
        }
        assert!(sent_ok < 512 * 1024 * 1024, "the socket buffers never filled");
    };
    peer.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    let mut got = 0usize;
    let mut b = vec![0u8; 65536];
    loop {
        match peer.read(&mut b) {
            Ok(0) | Err(_) => break,
            Ok(n) => got += n,
        }
    }
    match status {
        18 => assert_eq!(got, sent_ok, "a write answered 'timed out' after sending {} bytes", got - sent_ok),
        19 => {
            assert!(got >= sent_ok);
            // and the connection is no longer usable
            assert_eq!(st(&r.c("write", &[i(c), Value::Bytes(b"x".to_vec()), i(200)])), 19);
        }
        other => panic!("status {other}"),
    }
}

/// BA-IO2-08: the bytes moved are charged fuel (the IDL says so), on both kinds of connection.
#[test]
fn ba_io2_08_bytes_moved_cost_fuel() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let p = NetProvider::new(&[addr.to_string()], &[]).unwrap();
    let mut r = Rig::net(&p);
    let c = r.i("connect", &[i(0), i(2000)]);
    let (mut peer, _) = l.accept().unwrap();
    let _ = r.cap.take_fuel_cost();
    r.c("write", &[i(c), Value::Bytes(vec![1u8; 65536]), i(2000)]).unwrap();
    assert!(r.cap.take_fuel_cost() >= 65536);
    peer.write_all(&vec![2u8; 60000]).unwrap();
    let mut n = 0;
    while n < 60000 {
        n += r.i("recv", &[i(c), i(65536), i(2000)]) as usize;
    }
    assert!(r.cap.take_fuel_cost() >= 60000);
}

/// BA-IO2-09: a granted NAME that resolves to this machine, a private or link-local network, or an
/// address that is no destination is reported at start (the answer comes from the name's DNS).
#[test]
fn ba_io2_09_names_that_lead_inside_are_reported() {
    let answer = |ip: &'static str| move |_: &str, port: u16| -> std::io::Result<Vec<SocketAddr>> { Ok(vec![SocketAddr::new(ip.parse().unwrap(), port)]) };
    for ip in ["127.0.0.1", "10.1.2.3", "192.168.0.10", "169.254.169.254", "0.0.0.0", "::1", "fd00::5", "fe80::1", "100.64.0.1"] {
        let p = NetProvider::with_resolver(&["api.example.com:443".to_string()], &[], &answer(ip)).unwrap();
        assert!(p.warnings().iter().any(|w| w.contains(ip)), "{ip}: {:?}", p.warnings());
    }
    let p = NetProvider::with_resolver(&["api.example.com:443".to_string()], &[], &answer("93.184.215.14")).unwrap();
    assert_eq!(p.warnings(), &[] as &[String]);
    // a literal the operator typed is taken at its word, except an address that is no destination
    assert_eq!(NetProvider::new(&["127.0.0.1:9".to_string()], &[]).unwrap().warnings(), &[] as &[String]);
    assert_ne!(NetProvider::new(&["0.0.0.0:9".to_string()], &[]).unwrap().warnings(), &[] as &[String]);
    let p = NetProvider::with_resolver(&["localhost:8080".to_string()], &[], &answer("127.0.0.1")).unwrap();
    assert_eq!(p.warnings(), &[] as &[String], "localhost is expected to be local");
}

// ----------------------------------------------------------------------------------- host:proc

fn script(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
    let f = dir.join(name);
    std::fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    f
}

fn run(r: &mut Rig, prog: i32, args: &[&str]) -> Result<(i32, Vec<u8>), i32> {
    let cmd = r.i("command", &[i(prog)]);
    for a in args {
        r.c("arg", &[i(cmd), Value::Str((*a).to_string())]).unwrap();
    }
    let run = match r.c("run", &[i(cmd), i(0)]) {
        Ok(Some(Value::I32(h))) => h,
        other => return Err(st(&other)),
    };
    let n = r.i("stdout_size", &[i(run)]);
    let out = match r.c("stdout", &[i(run), i(0), i(n.min(65536))]) {
        Ok(Some(Value::Bytes(b))) => b,
        other => panic!("{other:?}"),
    };
    let code = r.i("exit_code", &[i(run)]);
    r.c("release", &[i(run)]).unwrap();
    Ok((code, out))
}

/// BA-IO2-06: a granted file changed IN PLACE (same device and inode: an append through a
/// read-write file grant, `>>` by anyone) is "changed" (19) and is not run.
#[test]
fn ba_io2_06_a_program_changed_in_place_is_not_run() {
    let d = tmp("inplace");
    let tool = script(&d, "tool", "echo original");
    let p = ProcProvider::new(&[tool.to_str().unwrap().to_string()], ProcConfig::default()).unwrap();
    let mut r = Rig::proc(&p);
    assert_eq!(run(&mut r, 0, &[]).unwrap().1, b"original\n");
    let mut f = std::fs::OpenOptions::new().append(true).open(&tool).unwrap();
    f.write_all(b"echo appended\n").unwrap();
    drop(f);
    assert_eq!(run(&mut r, 0, &[]), Err(19), "an appended script was run");
}

/// BA-IO2-05: a descendant that leaves the process group keeps the output pipe. After the run
/// returns, the host stops reading and closes its end, so the escapee gets EPIPE instead of a host
/// thread that reads (and buffers) for it forever. Two escapees: one that writes without pause,
/// and one that stays silent first (a reader blocked in `read` would never notice the run ended).
#[test]
fn ba_io2_05_an_escaped_descendant_loses_its_reader() {
    let Some(setsid) = ["/usr/bin/setsid", "/bin/setsid"].into_iter().find(|p| std::path::Path::new(p).exists()) else { return };
    for (tag, behaviour) in [("busy", "while :; do echo x || exit 0; done"), ("silent", "sleep 1; echo x; sleep 30")] {
        let d = tmp(tag);
        let pidfile = d.join("pid");
        let body = format!("{setsid} /bin/sh -c 'echo $$ > {}; {behaviour}' &\nsleep 0.3", pidfile.display());
        let tool = script(&d, "tool", &body);
        let cfg = ProcConfig::new(5, 4, vec![]).unwrap();
        let p = ProcProvider::new(&[tool.to_str().unwrap().to_string()], cfg).unwrap();
        let mut r = Rig::proc(&p);
        let _ = run(&mut r, 0, &[]).unwrap();
        let pid: i32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        let alive = |pid: i32| std::path::Path::new(&format!("/proc/{pid}")).exists() && !std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default().contains(") Z");
        let end = Instant::now() + Duration::from_secs(4);
        while alive(pid) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        let survived = alive(pid);
        if survived {
            let _ = std::process::Command::new("/bin/kill").args(["-9", &pid.to_string()]).status();
        }
        assert!(!survived, "{tag}: the escaped writer {pid} still had a reader");
    }
}

/// BA-IO2-10: the start-up warning also covers the dynamic loader, `oxi` itself (by device and
/// inode, under any name), tools that open their own network connections, and set-user-ID files.
#[test]
fn ba_io2_10_more_programs_that_run_anything_are_reported() {
    let warned = |p: &str, what: &str| {
        let w = ProcProvider::new(&[p.to_string()], ProcConfig::default()).unwrap();
        assert!(w.warnings().iter().any(|m| m.contains(what)), "{p}: {:?}", w.warnings());
    };
    for ld in ["/lib64/ld-linux-x86-64.so.2", "/lib/ld-linux-aarch64.so.1", "/lib/ld-linux.so.2"] {
        if std::path::Path::new(ld).exists() {
            warned(ld, "anything the operator can");
        }
    }
    // the running executable (here the test binary) stands in for `oxi`, copied under a harmless name
    let d = tmp("self");
    let link = d.join("harmless");
    std::os::unix::fs::symlink(std::env::current_exe().unwrap(), &link).unwrap();
    warned(link.to_str().unwrap(), "anything the operator can");
    for net in ["/usr/bin/curl", "/usr/bin/wget", "/bin/nc", "/usr/bin/nc"] {
        if std::path::Path::new(net).exists() {
            warned(net, "--allow-net");
        }
    }
    let suid = d.join("suid-tool");
    std::fs::copy("/bin/true", &suid).unwrap();
    std::fs::set_permissions(&suid, std::os::unix::fs::PermissionsExt::from_mode(0o4755)).unwrap();
    warned(suid.to_str().unwrap(), "set-user-ID");
}

/// BA-IO2-01 (proc side): `release` and `discard` are never refused by the call budget.
#[test]
fn ba_io2_01_releasing_a_run_is_never_refused() {
    let p = ProcProvider::new(&["/bin/true".to_string()], ProcConfig::default()).unwrap();
    let mut r = Rig::proc(&p);
    let cmd = r.i("command", &[i(0)]);
    let second = r.i("command", &[i(0)]);
    let run = r.i("run", &[i(second), i(0)]);
    let mut limited = false;
    for _ in 0..5000 {
        if matches!(r.c("command", &[i(99)]), Err(HostError::Status(17))) {
            limited = true;
            break;
        }
    }
    assert!(limited);
    assert_eq!(r.c("release", &[i(run)]), Ok(None));
    assert_eq!(r.c("discard", &[i(cmd)]), Ok(None));
}

/// BA-IO2-02: the crate holds exactly one `unsafe` block (the descriptor sweep in `fdclean.rs`,
/// approved under "inform, don't forbid"). A second one must be a conscious decision.
#[test]
fn ba_io2_02_the_crate_has_exactly_one_unsafe_block() {
    fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let (mut found, mut allows) = (Vec::new(), Vec::new());
    for path in &files {
        let text = std::fs::read_to_string(path).unwrap();
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            let at = format!("{}:{}", path.file_name().unwrap().to_string_lossy(), n + 1);
            if code.contains("unsafe {") || code.contains("unsafe fn") || code.contains("unsafe impl") {
                found.push(at.clone());
            }
            if code.contains("allow(unsafe_code)") {
                allows.push(at);
            }
        }
    }
    assert_eq!(found.len(), 1, "unsafe blocks: {found:?}");
    assert!(found[0].starts_with("fdclean.rs:"), "{found:?}");
    // with `deny(unsafe_code)` at the crate root, each `allow` is a place unsafe code may appear
    assert_eq!(allows.len(), 1, "allow(unsafe_code): {allows:?}");
    assert!(allows[0].starts_with("fdclean.rs:"), "{allows:?}");
    let lib = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs")).unwrap();
    assert!(lib.contains("#![deny(unsafe_code)]"));
}
