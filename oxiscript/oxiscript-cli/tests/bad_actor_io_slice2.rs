//! BAD ACTOR round of stage 8.IO slice 2, through the real `oxi`: the counter App Server
//! (`examples/oxs-counter-server.oxs`) against hostile clients. Loopback and ephemeral ports only.
//! Report: docs/stages/8.IO/bad-actor-slice2.md.
#![cfg(unix)]
#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation)]

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const TOKEN: &str = "correct-horse-battery";

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("oxi-ba-io2-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

struct Server {
    child: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn world(tag: &str, token: &str) -> PathBuf {
    let w = tmp(tag);
    std::fs::create_dir_all(w.join("secrets")).unwrap();
    std::fs::write(w.join("secrets/app-token"), token).unwrap();
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/oxs-counter-server.oxs");
    std::fs::copy(&example, w.join("main.oxs")).unwrap();
    w
}

fn start(tag: &str) -> Server {
    let w = world(tag, &format!("{TOKEN}\n"));
    let port = free_port();
    let child = Command::new(env!("CARGO_BIN_EXE_oxi"))
        .args(["run", "main.oxs", "--fuel", "2000000000", &format!("--allow-listen=127.0.0.1:{port}"), "--allow-fs=secrets=secrets:ro"])
        .current_dir(&w)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut s = Server { child, port };
    let t = Instant::now();
    // wait until it serves (the probe gets an answer, so it costs the server nothing but one 400)
    loop {
        if let Ok(mut c) = TcpStream::connect(("127.0.0.1", port)) {
            let _ = c.shutdown(Shutdown::Write);
            let mut b = Vec::new();
            let _ = c.read_to_end(&mut b);
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(60), "the server did not start");
        assert!(s.child.try_wait().unwrap().is_none(), "the server stopped early");
        std::thread::sleep(Duration::from_millis(100));
    }
    s.port = port;
    s
}

fn send(port: u16, raw: &[u8]) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let _ = s.write_all(raw);
    let _ = s.shutdown(Shutdown::Write);
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

fn post(port: u16, token: &str, body: &str) -> String {
    send(port, format!("POST /events HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes())
}

fn inc(session: i64) -> String {
    format!("{{\"action\":\"counter_inc\",\"session_id\":{session}}}")
}

fn assert_alive(s: &mut Server, what: &str) {
    assert!(s.child.try_wait().unwrap().is_none(), "the server stopped after {what}");
    let r = post(s.port, TOKEN, &inc(42));
    assert!(r.starts_with("HTTP/1.1 200"), "after {what}: {r}");
}

/// BA-IO2-01, end to end: the server lives in one `main` call (one turn). Before the fix, about
/// 800 requests used up the per-turn call budget (or 1024 the per-run connection cap) and the server
/// stopped with status 20, for anyone who could connect.
#[test]
fn ba_io2_01_many_clients_cannot_stop_the_counter_server() {
    let mut s = start("many");
    for k in 0..1100 {
        let r = post(s.port, "wrong-token", &inc(1));
        assert!(r.starts_with("HTTP/1.1 401"), "request {k}: {r}");
    }
    assert_alive(&mut s, "1100 unauthenticated requests");
}

/// BA-IO2-11: a client that sends one byte now and then, always inside the read timeout, held the
/// single-threaded server for as long as it liked. A request now has a deadline and a read count.
#[test]
fn ba_io2_11_a_dripping_client_cannot_hold_the_counter_server() {
    let s = start("drip");
    let port = s.port;
    let drip = std::thread::spawn(move || {
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = b"POST /events HTTP/1.1\r\nHost: x\r\nX-Pad: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        for b in req {
            if c.write_all(&[*b]).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(400));
        }
    });
    std::thread::sleep(Duration::from_millis(300));
    let t = Instant::now();
    let r = post(port, TOKEN, &inc(7));
    let waited = t.elapsed();
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    assert!(waited < Duration::from_secs(12), "a dripping client held the server for {waited:?}");
    drop(s);
    let _ = drip.join();
}

/// BA-IO2-11: hostile bytes (binary, cut, oversized, odd lengths and headers) never stop the
/// server: every one gets an answer or a close, and a good request is served afterwards.
#[test]
fn ba_io2_11_hostile_requests_never_stop_the_counter_server() {
    let mut s = start("fuzz");
    let good = format!("POST /events HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 40\r\n\r\n{{\"action\":\"counter_inc\",\"session_id\":1}}");
    let mut fixed: Vec<Vec<u8>> = vec![
        b"\r\n\r\n".to_vec(),
        b"POST /events HTTP/1.1\r\nContent-Length: -1\r\n\r\n".to_vec(),
        b"POST /events HTTP/1.1\r\nContent-Length: 99999999999999999999\r\n\r\n".to_vec(),
        b"POST /events HTTP/1.1\r\nContent-Length: +5\r\n\r\nhello".to_vec(),
        b"POST /events HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 0\r\n\r\nhello".to_vec(),
        b"POST /events HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n".to_vec(),
        "POST /events HTTP/1.1\r\nContent-Length: \u{e9}\u{e9}\r\nAuthorization: \u{1F600}\r\n\r\n".as_bytes().to_vec(),
        b"POST /events HTTP/1.1\r\nAuthorization: Bearer \xff\xfe\r\n\r\n".to_vec(),
        format!("POST /events HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(70000)).into_bytes(),
        format!("{good}{good}{good}").into_bytes(),
        format!("POST /events HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 30\r\n\r\n{{\"action\":\"counter_inc\",\"session_id\":1e400}}").into_bytes(),
        format!("POST /events HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 60\r\n\r\n{{\"action\":\"counter_inc\",\"session_id\":9223372036854775808}}").into_bytes(),
        format!("POST /events HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 20\r\n\r\n{}", "[".repeat(20)).into_bytes(),
    ];
    // deterministic mutations of the good request: flipped, cut and duplicated bytes
    let mut seed: u64 = 0x0b1d_5eed;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..250 {
        let mut m = good.clone().into_bytes();
        for _ in 0..=(next() % 4) {
            let at = (next() % m.len() as u64) as usize;
            match next() % 4 {
                0 => m[at] = (next() & 0xff) as u8,
                1 => m.truncate(at.max(1)),
                2 => m.insert(at, m[at]),
                _ => {
                    m.remove(at);
                }
            }
            if m.is_empty() {
                m.push(b'x');
            }
        }
        fixed.push(m);
    }
    for (k, raw) in fixed.iter().enumerate() {
        let _ = send(s.port, raw);
        assert!(s.child.try_wait().unwrap().is_none(), "the server stopped on input {k}: {:?}", String::from_utf8_lossy(&raw[..raw.len().min(200)]));
    }
    assert_alive(&mut s, "hostile requests");
}

/// BA-IO2-12: a token file longer than the server reads was silently cut (the first 256 bytes were
/// the token). It is now refused with a message.
#[test]
fn ba_io2_12_an_overlong_token_is_refused_not_cut() {
    let w = world("longtoken", &"t".repeat(2000));
    let o = Command::new(env!("CARGO_BIN_EXE_oxi"))
        .args(["run", "main.oxs", "--fuel", "2000000000", &format!("--allow-listen=127.0.0.1:{}", free_port()), "--allow-fs=secrets=secrets:ro"])
        .current_dir(&w)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(text.contains("longer than") && !text.contains("listening"), "{text}");
}
