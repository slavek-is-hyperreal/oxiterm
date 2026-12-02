//! BAD ACTOR probes for stages 5.3 / 5.4 (`oxiterm-gui`, thin client against a MALICIOUS server).
//! Report-only: a test that FAILS documents a finding (docs/stages/5.3/bad-actor-2026-12-01.md);
//! a test that passes documents what held.
//!
//! Run (single thread: a counting global allocator and `OXITERM_APP_TOKEN` are process-wide):
//!   ulimit -c 0; cargo test -p oxiterm-gui --test bad_actor_53 -- --test-threads=1 --nocapture
//! GPU probes run only on lavapipe and only when `VK_ICD_FILENAMES` points at it:
//!   VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json WGPU_BACKEND=vulkan cargo test ...
//!
//! Fake servers are in-process `tungstenite::accept` endpoints on 127.0.0.1:0 (a free high port).

#![allow(clippy::all, clippy::pedantic)]

#[path = "../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Write as _;
use std::net::{TcpListener, TcpStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use oxiterm_gui::input::{Button, InputMapper, Mods};
use oxiterm_gui::net::{Connection, NetEvent};
use oxiterm_gui::proto::{self, ServerMsg, MAX_INFLATED};
use oxiterm_proto::dom::NodeId;
use oxiterm_proto::style::AnsiColor;
use oxiterm_renderer::render::display_list::{
    DisplayItem, DisplayList, Glyph, GridCell, Modifiers, PathCmd, PointF, RectF, ShapedRun,
};
use oxiterm_renderer::render::wire;
use tungstenite::Message;

// ---------------------------------------------------------------- counting allocator

struct Counting;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static LARGEST: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let c = CUR.fetch_add(l.size(), Ordering::Relaxed) + l.size();
            PEAK.fetch_max(c, Ordering::Relaxed);
            LARGEST.fetch_max(l.size(), Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CUR.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, new) };
        if !q.is_null() {
            if new >= l.size() {
                let c = CUR.fetch_add(new - l.size(), Ordering::Relaxed) + (new - l.size());
                PEAK.fetch_max(c, Ordering::Relaxed);
            } else {
                CUR.fetch_sub(l.size() - new, Ordering::Relaxed);
            }
            LARGEST.fetch_max(new, Ordering::Relaxed);
        }
        q
    }
}

#[global_allocator]
static A: Counting = Counting;

/// Every test takes this lock first: the counters and `OXITERM_APP_TOKEN` are process-wide, and
/// `cargo test --workspace` (ci.yml) runs tests in parallel.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn reset_peaks() -> usize {
    let c = CUR.load(Ordering::Relaxed);
    PEAK.store(c, Ordering::Relaxed);
    LARGEST.store(0, Ordering::Relaxed);
    c
}

// ---------------------------------------------------------------- helpers

fn zlib(raw: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(raw).unwrap();
    let mut m = vec![0x36];
    m.extend(z.finish().unwrap());
    m
}

fn frame(list: &DisplayList) -> Vec<u8> {
    zlib(&wire::encode(list))
}

const MIB: usize = 1 << 20;

/// A fake server: accepts one WebSocket, records what the client sends (on its own thread) and
/// runs `script` with the socket. The socket is kept open until `script` returns.
struct FakeServer {
    port: u16,
    received: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
    done: mpsc::Receiver<()>,
}

fn fake_server_on(
    bind: &str,
    script: impl FnOnce(&mut tungstenite::WebSocket<TcpStream>) + Send + 'static,
) -> FakeServer {
    let l = TcpListener::bind((bind, 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    assert!(![8080, 8095, 2223, 8087].contains(&port));
    let received = Arc::new(std::sync::Mutex::new(Vec::new()));
    let rec = Arc::clone(&received);
    let (dtx, done) = mpsc::channel();
    std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        let mut ws = tungstenite::accept(s).unwrap();
        ws.get_mut().set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        // drain the handshake the client sends first
        let until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < until {
            if let Ok(Message::Binary(b)) = ws.read() {
                rec.lock().unwrap().push(b);
            }
        }
        script(&mut ws);
        let _ = dtx.send(());
    });
    FakeServer { port, received, done }
}

fn fake_server(script: impl FnOnce(&mut tungstenite::WebSocket<TcpStream>) + Send + 'static) -> FakeServer {
    fake_server_on("127.0.0.1", script)
}

fn wait_closed(c: &Connection, t: Duration) -> Option<String> {
    let deadline = Instant::now() + t;
    while Instant::now() < deadline {
        for ev in c.poll() {
            if let NetEvent::Closed(w) = ev {
                return Some(w);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

// ---------------------------------------------------------------- W-01: decode amplification

/// `0x36` payload of `n` PopClip items (v2): 5 header bytes + n bytes, compresses ~1000:1.
fn popclip_payload(n: usize) -> Vec<u8> {
    let mut raw = Vec::with_capacity(5 + n);
    raw.push(2);
    raw.extend_from_slice(&(n as u32).to_le_bytes());
    raw.resize(5 + n, 6);
    raw
}

#[test]
fn bad_actor_decode_popclip_allocation_amplification() {
    let _serial = serial();
    let item = std::mem::size_of::<DisplayItem>();
    let n = 2 * MIB;
    let raw = popclip_payload(n);
    let msg = zlib(&raw);
    drop(raw);
    let base = reset_peaks();
    let r = proto::parse_server(&msg);
    let peak = PEAK.load(Ordering::Relaxed) - base;
    let largest = LARGEST.load(Ordering::Relaxed);
    let accepted = matches!(r, Ok(ServerMsg::List(_)));
    drop(r);
    let ratio = peak as f64 / (n + 5) as f64;
    let worst = MAX_INFLATED as u64 * item as u64;
    eprintln!(
        "size_of::<DisplayItem>() = {item}; message {} B on the wire -> {n} B inflated -> peak heap {} MiB \
         (largest single allocation {} MiB), {ratio:.1}x the inflated size; at the 32 MiB cap: \
         {} MiB from a ~{} KiB message",
        msg.len(),
        peak / MIB,
        largest / MIB,
        worst / MIB as u64,
        msg.len() * (MAX_INFLATED / n) / 1024
    );
    // Passes once the list is rejected by an item cap, or decoding stays within 8x the input.
    assert!(
        !accepted || ratio <= 8.0,
        "W-01: a {}-byte zlib message makes the client allocate {}x the inflated size; at the \
         32 MiB inflate cap that is {} MiB (decode checks count against 1 byte/item, not size_of)",
        msg.len(),
        ratio as u64,
        worst / MIB as u64
    );
}

#[test]
fn bad_actor_decode_path_close_allocation_amplification() {
    let _serial = serial();
    let cmd = std::mem::size_of::<PathCmd>();
    let n = 2 * MIB;
    let mut raw = vec![2u8];
    raw.extend_from_slice(&1u32.to_le_bytes());
    raw.push(8); // TAG_PATH
    raw.extend_from_slice(&0u32.to_le_bytes());
    raw.extend_from_slice(&(n as u32).to_le_bytes());
    raw.resize(raw.len() + n, 4); // OP_CLOSE
    raw.extend_from_slice(&[0, 0]);
    let inflated = raw.len();
    let msg = zlib(&raw);
    drop(raw);
    let base = reset_peaks();
    let r = proto::parse_server(&msg);
    let peak = PEAK.load(Ordering::Relaxed) - base;
    let accepted = matches!(r, Ok(ServerMsg::List(_)));
    drop(r);
    let ratio = peak as f64 / inflated as f64;
    eprintln!(
        "size_of::<PathCmd>() = {cmd}; {} B message -> peak {} MiB for {inflated} B inflated ({:.1}x)",
        msg.len(),
        peak / MIB,
        peak as f64 / inflated as f64
    );
    assert!(
        !accepted || ratio <= 8.0,
        "W-01 (path): Close commands cost 1 wire byte and {cmd} heap bytes ({ratio:.0}x): {} MiB at the cap",
        MAX_INFLATED * cmd / MIB
    );
}

/// The reservation happens BEFORE the first item is checked: a list whose first tag is invalid
/// still reserves `count * size_of::<DisplayItem>()` (untouched under overcommit, but under
/// `vm.overcommit_memory=2` or a cgroup limit the request itself aborts the process).
#[test]
fn bad_actor_decode_reserves_before_validating_first_item() {
    let _serial = serial();
    let n = 4 * MIB;
    let mut raw = popclip_payload(n);
    raw[5] = 0xEE; // unknown tag: decode must fail
    let msg = zlib(&raw);
    drop(raw);
    reset_peaks();
    let r = proto::parse_server(&msg);
    let largest = LARGEST.load(Ordering::Relaxed);
    assert!(r.is_err());
    eprintln!("invalid list of {n} B: largest single allocation {} MiB", largest / MIB);
    assert!(
        largest <= 2 * (n + 5) + MIB,
        "W-01: an invalid list still reserved {} MiB before failing on its first tag",
        largest / MIB
    );
}

// ---------------------------------------------------------------- W-02: frame backlog

/// A CellGrid frame of `cells` cells: ~7 wire bytes per cell, `size_of::<GridCell>()` in memory.
fn grid_list(cells: usize, salt: u32) -> DisplayList {
    let c = GridCell {
        ch: char::from_u32(0x41 + salt % 26).unwrap(),
        fg: AnsiColor::Reset,
        bg: AnsiColor::Reset,
        mods: Modifiers::default(),
        skip: false,
    };
    DisplayList {
        items: vec![DisplayItem::CellGrid { rect: RectF { x: 0.0, y: 0.0, w: 1000.0, h: (cells / 1000) as f32 }, cells: vec![c; cells] }],
    }
}

#[test]
fn bad_actor_net_frame_backlog_is_unbounded() {
    let _serial = serial();
    let cells = 500_000;
    let frames = 48usize;
    let per_frame = cells * std::mem::size_of::<GridCell>();
    let msgs: Vec<Vec<u8>> = (0..frames).map(|i| frame(&grid_list(cells, i as u32))).collect();
    let wire_total: usize = msgs.iter().map(Vec::len).sum();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let srv = fake_server(move |ws| {
        for m in msgs {
            ws.send(Message::Binary(m)).unwrap();
        }
        let _ = stop_rx.recv_timeout(Duration::from_secs(30));
    });
    let base = reset_peaks();
    // The window thread is busy (a slow frame on a software driver, a modal resize loop): it
    // does not poll. The wake callback is a no-op.
    let conn = Connection::connect(&format!("ws://127.0.0.1:{}/ws", srv.port), vec![proto::caps()], || {})
        .expect("connect");
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut held = 0;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
        let now = CUR.load(Ordering::Relaxed).saturating_sub(base);
        if now >= held {
            held = now;
        }
        if held >= frames * per_frame * 9 / 10 {
            break;
        }
    }
    let evs = conn.poll();
    let got = evs.iter().filter(|e| matches!(e, NetEvent::Frame(_))).count();
    drop(evs);
    let _ = stop_tx.send(());
    drop(conn);
    eprintln!(
        "{frames} frames, {} KiB on the wire in total, {} MiB decoded per frame: live heap while \
         unpolled {} MiB (poll returned {got} frame)",
        wire_total / 1024,
        per_frame / MIB,
        held / MIB
    );
    assert!(
        held <= 4 * per_frame,
        "W-02: undrained frames pile up in the unbounded net channel: {} MiB live for a \
         {} KiB stream (only the newest frame is ever shown)",
        held / MIB,
        wire_total / 1024
    );
}

// ---------------------------------------------------------------- W-03: connect hang

#[test]
fn bad_actor_net_connect_hangs_on_silent_server() {
    let _serial = serial();
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        // accept and never answer the HTTP upgrade
        let mut keep = Vec::new();
        while let Ok((s, _)) = l.accept() {
            keep.push(s);
        }
    });
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let r = Connection::connect(&format!("ws://127.0.0.1:{port}/ws"), vec![proto::caps()], || {});
        let _ = tx.send(r.map(|_| ()));
    });
    let r = rx.recv_timeout(Duration::from_secs(10));
    eprintln!("connect to a silent server after 10 s: {r:?}");
    assert!(
        r.is_ok(),
        "W-03: Connection::connect (called on the winit thread in App::resumed) blocks forever on a \
         server that accepts TCP and never answers the upgrade: no connect/handshake timeout"
    );
}

// ---------------------------------------------------------------- W-04: app token scope

fn lan_ip() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?; // TEST-NET-1, no packet is sent for a UDP connect
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

#[test]
fn bad_actor_token_sent_to_any_host_over_cleartext() {
    let _serial = serial();
    let Some(ip) = lan_ip() else {
        eprintln!("SKIP: no non-loopback address");
        return;
    };
    let secret = "BA53-APP-TOKEN-SECRET";
    std::env::set_var("OXITERM_APP_TOKEN", secret);
    let srv = fake_server_on(&ip.to_string(), |_ws| std::thread::sleep(Duration::from_millis(200)));
    let c = oxiterm_gui::client::Client::connect(&format!("ws://{ip}:{}", srv.port), None, (900, 560), 1.0, || {});
    std::env::remove_var("OXITERM_APP_TOKEN");
    let _ = srv.done.recv_timeout(Duration::from_secs(5));
    drop(c);
    let rec = srv.received.lock().unwrap();
    let leaked = rec.iter().any(|m| m.windows(secret.len()).any(|w| w == secret.as_bytes()));
    eprintln!("handshake to ws://{ip}: {} messages, token present: {leaked}", rec.len());
    assert!(
        !leaked,
        "W-04: OXITERM_APP_TOKEN is sent in cleartext (ws://) to an arbitrary non-loopback host; \
         the browser binds its token to the origin (localStorage) and the native client has no \
         host binding"
    );
}

// ---------------------------------------------------------------- held: TLS

#[test]
fn bad_actor_tls_self_signed_certificate_rejected() {
    let _serial = serial();
    if std::process::Command::new("openssl").arg("version").output().is_err() {
        eprintln!("SKIP: no openssl");
        return;
    }
    let dir = std::env::temp_dir();
    let dir = std::path::PathBuf::from(dir).join(format!("ba53-tls-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (key, crt) = (dir.join("k.pem"), dir.join("c.pem"));
    let ok = std::process::Command::new("openssl")
        .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-subj", "/CN=127.0.0.1"])
        .args(["-addext", "subjectAltName=IP:127.0.0.1,DNS:localhost"])
        .arg("-keyout")
        .arg(&key)
        .arg("-out")
        .arg(&crt)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(ok, "openssl req");
    let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    let mut child = std::process::Command::new("openssl")
        .args(["s_server", "-quiet", "-accept"])
        .arg(port.to_string())
        .arg("-cert")
        .arg(&crt)
        .arg("-key")
        .arg(&key)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while TcpStream::connect(("127.0.0.1", port)).is_err() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let r = Connection::connect(&format!("wss://127.0.0.1:{port}/ws"), vec![proto::caps()], || {});
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
    let err = r.err().expect("wss:// to a self-signed certificate must fail");
    eprintln!("self-signed wss:// -> {err}");
    assert!(err.to_lowercase().contains("certificate") || err.contains("UnknownIssuer"), "{err}");
}

// ---------------------------------------------------------------- held: protocol desync

#[test]
fn bad_actor_proto_unknown_opcodes_then_frame_then_truncated() {
    let _serial = serial();
    let good = frame(&grid_list(10, 1));
    let srv = fake_server(move |ws| {
        for m in [vec![], vec![0x99, 1, 2], vec![0x37, b'{'], vec![0x20; 1000], vec![0x35, b'x']] {
            ws.send(Message::Binary(m)).unwrap();
        }
        ws.send(Message::Text("hello".into())).unwrap();
        ws.send(Message::Ping(vec![1; 100])).unwrap();
        ws.send(Message::Binary(good)).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        // a truncated zlib stream: the session must end cleanly, not panic
        ws.send(Message::Binary(vec![0x36, 0x78, 0x9c, 0x63])).unwrap();
        std::thread::sleep(Duration::from_millis(500));
    });
    let conn = Connection::connect(&format!("ws://127.0.0.1:{}/ws", srv.port), vec![proto::caps()], || {}).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut frames = 0;
    let mut closed = None;
    while Instant::now() < deadline && closed.is_none() {
        for ev in conn.poll() {
            match ev {
                NetEvent::Frame(_) => frames += 1,
                NetEvent::Closed(w) => closed = Some(w),
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    eprintln!("frames {frames}, closed {closed:?}");
    assert_eq!(frames, 1, "junk opcodes are ignored and the valid frame arrives");
    assert!(closed.unwrap_or_default().contains("0x36"), "truncated 0x36 ends the session cleanly");
}

#[test]
fn bad_actor_proto_zlib_bomb_over_websocket_closes_cleanly() {
    let _serial = serial();
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    let chunk = vec![0u8; MIB];
    for _ in 0..(MAX_INFLATED / MIB + 4) {
        z.write_all(&chunk).unwrap();
    }
    let mut bomb = vec![0x36];
    bomb.extend(z.finish().unwrap());
    let srv = fake_server(move |ws| {
        ws.send(Message::Binary(bomb)).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
    });
    let base = reset_peaks();
    let conn = Connection::connect(&format!("ws://127.0.0.1:{}/ws", srv.port), vec![], || {}).unwrap();
    let why = wait_closed(&conn, Duration::from_secs(10));
    let peak = PEAK.load(Ordering::Relaxed) - base;
    eprintln!("bomb: closed {why:?}, peak heap {} MiB", peak / MIB);
    assert!(why.unwrap_or_default().contains("exceeds"));
    assert!(peak <= 3 * MAX_INFLATED, "inflate cap enforced while reading");
}

// ---------------------------------------------------------------- held: decoder fuzz

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn f(&mut self) -> f32 {
        match self.below(8) {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => -1e30,
            3 => f32::MAX,
            _ => (self.next() % 2000) as f32 - 1000.0,
        }
    }
}

fn hostile_list(rng: &mut Rng) -> DisplayList {
    let mut items = Vec::new();
    for _ in 0..rng.below(40) {
        let rect = RectF { x: rng.f(), y: rng.f(), w: rng.f(), h: rng.f() };
        items.push(match rng.below(6) {
            0 => DisplayItem::Fill { node: NodeId(rng.next() as u32), rect, radius: rng.f(), fg: AnsiColor::Reset, bg: AnsiColor::TrueColor(1, 2, 3) },
            1 => DisplayItem::PushClip { rect },
            2 => DisplayItem::PopClip,
            3 => DisplayItem::CellGrid {
                rect,
                cells: vec![GridCell { ch: '\u{202E}', fg: AnsiColor::Color256(255), bg: AnsiColor::Reset, mods: Modifiers::default(), skip: rng.below(2) == 0 }; rng.below(50)],
            },
            4 => DisplayItem::Path {
                node: NodeId(1),
                cmds: vec![PathCmd::MoveTo(PointF { x: rng.f(), y: rng.f() }), PathCmd::CubicTo(PointF { x: rng.f(), y: 0.0 }, PointF { x: 0.0, y: rng.f() }, PointF { x: rng.f(), y: rng.f() }), PathCmd::Close],
                fill: Some(AnsiColor::Reset),
                stroke: Some((AnsiColor::Reset, rng.f())),
            },
            _ => DisplayItem::Text {
                node: NodeId(2),
                origin: PointF { x: rng.f(), y: rng.f() },
                clip: rect,
                glyphs: (0..rng.below(30)).map(|i| Glyph { x: i as f32, y: rng.f(), ch: ['a', '\u{0}', '\u{FFFF}', '\u{10FFFF}', '\u{301}'][i % 5], advance: rng.f() }).collect(),
                fg: AnsiColor::Reset,
                bg: AnsiColor::Reset,
                mods: Modifiers::default(),
                shaped: None,
            },
        });
    }
    DisplayList { items }
}

#[test]
fn bad_actor_proto_fuzz_parse_server_never_panics() {
    let _serial = serial();
    let mut rng = Rng(fuzz_seed::seed("bad_actor_proto_fuzz_parse_server_never_panics", 0x5eed_53));
    let start = Instant::now();
    let mut ok = 0;
    let mut iters = 0;
    let mut worst_largest = 0usize;
    while start.elapsed() < Duration::from_secs(20) && iters < 30_000 {
        iters += 1;
        let list = hostile_list(&mut rng);
        let mut raw = wire::encode(&list);
        match rng.below(4) {
            0 => {}
            1 => {
                for _ in 0..1 + rng.below(8) {
                    let i = rng.below(raw.len());
                    raw[i] ^= 1 << rng.below(8);
                }
            }
            2 => raw.truncate(rng.below(raw.len() + 1)),
            _ => {
                let i = rng.below(raw.len());
                raw[i..].iter_mut().for_each(|b| *b = rng.next() as u8);
            }
        }
        let msg = if rng.below(10) == 0 { let mut m = vec![0x36]; m.extend(&raw); m } else { zlib(&raw) };
        reset_peaks();
        let r = catch_unwind(AssertUnwindSafe(|| proto::parse_server(&msg)));
        worst_largest = worst_largest.max(LARGEST.load(Ordering::Relaxed));
        match r {
            Ok(Ok(_)) => ok += 1,
            Ok(Err(_)) => {}
            Err(_) => panic!("parse_server panicked on iteration {iters}: {msg:02x?}"),
        }
    }
    eprintln!("{iters} messages, {ok} decoded, largest single allocation {} KiB", worst_largest / 1024);
}

// ---------------------------------------------------------------- input

/// W-05: a press, the cursor leaving the window, and the release outside it (X11 delivers the
/// release to the window; so does a focus change) leaves the mapper "pressed": every later hover
/// is sent as a button-0 drag, and the server never gets a release.
#[test]
fn bad_actor_input_stuck_drag_after_release_outside_window() {
    let _serial = serial();
    let (cw, ch) = oxiterm_gpu::cell_px_for_scale(1.0);
    let mut m = InputMapper::new(cw, ch);
    m.cursor_moved(50.0, 50.0, Mods::default(), 100);
    let press = m.button(Button::Left, true, Mods::default());
    assert_eq!(press.len(), 1);
    m.cursor_moved(-30.0, 50.0, Mods::default(), 200);
    assert!(m.cursor_left().is_empty());
    let release = m.button(Button::Left, false, Mods::default());
    // back inside: a plain hover
    let hover = m.cursor_moved(200.0, 100.0, Mods::default(), 400);
    let b = hover.first().map(|h| h[9]);
    eprintln!("release outside sent {} message(s); next move button = {b:?}", release.len());
    assert!(
        !release.is_empty() && b == Some(proto::BTN_NONE),
        "W-05: release outside the window is dropped (cursor None) and `pressed` stays set: the \
         next hover goes out as button {b:?} action 2 (a drag); the browser releases on window \
         mouseup/blur"
    );
}

#[test]
fn bad_actor_input_fuzz_messages_are_well_formed() {
    let _serial = serial();
    let mut rng = Rng(fuzz_seed::seed("bad_actor_input_fuzz_messages_are_well_formed", 0xc0ffee));
    let scales = [f64::NAN, f64::INFINITY, -1.0, 0.0, 1e-9, 0.5, 1.0, 1.25, 1.5, 2.0, 3.0, 1e9];
    let (cw, ch) = oxiterm_gpu::cell_px_for_scale(1.0);
    let mut m = InputMapper::new(cw, ch);
    let mut now = 0u64;
    for _ in 0..200_000 {
        now += rng.below(40) as u64;
        let px = (rng.next() % 200_000) as f64 - 100_000.0;
        let py = (rng.next() % 200_000) as f64 / 3.0 - 100.0;
        let out = match rng.below(7) {
            0 => {
                let (a, b) = oxiterm_gpu::cell_px_for_scale(scales[rng.below(scales.len())]);
                m.set_cell_px(a, b);
                vec![]
            }
            1 => m.cursor_left(),
            2 => m.button([Button::Left, Button::Right, Button::Middle, Button::Other][rng.below(4)], rng.below(2) == 0, Mods::default()),
            3 => m.wheel(rng.f() as f64, Mods::default(), now),
            _ => m.cursor_moved(px, py, Mods::default(), now),
        };
        for msg in out {
            assert_eq!(msg.len(), 12);
            let x = f32::from_le_bytes(msg[1..5].try_into().unwrap());
            let y = f32::from_le_bytes(msg[5..9].try_into().unwrap());
            assert!(x.is_finite() && y.is_finite(), "non-finite pointer {x},{y}");
            assert!(msg[9] <= 5 && msg[10] <= 2);
        }
    }
    let (a, b) = oxiterm_gpu::cell_px_for_scale(f64::NAN);
    assert!(a > 0.0 && b > 0.0 && a.is_finite());
    assert_eq!(oxiterm_gui::client::grid_for(u32::MAX, u32::MAX, 0.0), (u16::MAX, u16::MAX));
    assert_eq!(oxiterm_gui::client::grid_for(0, 0, f64::NAN), (1, 1));
}

#[test]
fn bad_actor_input_text_commit_capped_on_char_boundary() {
    let _serial = serial();
    let s = "\u{1F600}".repeat(40_000); // 160 KB
    let m = proto::text_commit(&s);
    assert!(m.len() <= 65537);
    assert!(std::str::from_utf8(&m[1..]).is_ok());
    let ctrl = proto::text_commit("\x1b_Aevil\x1b\\\u{0}");
    assert_eq!(&ctrl[1..], "\x1b_Aevil\x1b\\\u{0}".as_bytes(), "raw passthrough; the server side parses 0x04 as text");
}

// ---------------------------------------------------------------- GPU (lavapipe only)

fn lavapipe_ctx() -> Option<Arc<oxiterm_gpu::GpuContext>> {
    let icd = std::env::var("VK_ICD_FILENAMES").unwrap_or_default();
    if !icd.contains("lvp_icd") {
        eprintln!("SKIP: GPU probes run only on lavapipe (set VK_ICD_FILENAMES=.../lvp_icd.json)");
        return None;
    }
    oxiterm_gpu::GpuContext::new_headless().ok().map(Arc::new)
}

#[test]
fn bad_actor_gpu_bgra_sink_hostile_decoded_lists() {
    let _serial = serial();
    let Some(ctx) = lavapipe_ctx() else { return };
    let mut rng = Rng(fuzz_seed::seed("bad_actor_gpu_bgra_sink_hostile_decoded_lists", 0xbad_5_3));
    let mut sink = oxiterm_gpu::GpuSink::try_new_with_format(Arc::clone(&ctx), 1.5, wgpu::TextureFormat::Bgra8Unorm).unwrap();
    let start = Instant::now();
    let mut n = 0;
    while start.elapsed() < Duration::from_secs(30) && n < 300 {
        n += 1;
        let raw = wire::encode(&hostile_list(&mut rng));
        let Ok(ServerMsg::List(l)) = proto::parse_server(&zlib(&raw)) else { continue };
        let r = catch_unwind(AssertUnwindSafe(|| sink.render(&l, 320, 200)));
        assert!(r.is_ok(), "GpuSink panicked on a decoded hostile list (iteration {n})");
    }
    // deep clip stack + a 1e9-wide grid with 3 cells + a single huge item
    let mut items = vec![DisplayItem::PushClip { rect: RectF { x: 0.0, y: 0.0, w: 10.0, h: 10.0 } }; 200_000];
    items.push(DisplayItem::CellGrid { rect: RectF { x: 0.0, y: 0.0, w: 1e9, h: 1e9 }, cells: vec![GridCell { ch: 'x', fg: AnsiColor::Reset, bg: AnsiColor::Reset, mods: Modifiers::default(), skip: false }; 3] });
    let l = match proto::parse_server(&frame(&DisplayList { items })) { Ok(ServerMsg::List(l)) => l, other => panic!("{other:?}") };
    let t = Instant::now();
    let r = catch_unwind(AssertUnwindSafe(|| sink.render(&l, 320, 200)));
    eprintln!("{n} fuzz frames; deep clip list rendered in {:?}: {:?}", t.elapsed(), r.as_ref().map(|x| x.is_ok()));
    assert!(r.is_ok());
}

/// Per-frame CPU work of the painter for the largest list the inflate cap admits (fills).
#[test]
fn bad_actor_gpu_max_size_fill_list_frame_time() {
    let _serial = serial();
    let Some(ctx) = lavapipe_ctx() else { return };
    let fill = DisplayItem::Fill { node: NodeId(1), rect: RectF { x: 1.0, y: 1.0, w: 2.0, h: 1.0 }, radius: 0.0, fg: AnsiColor::Reset, bg: AnsiColor::TrueColor(9, 9, 9) };
    let one = wire::encode(&DisplayList { items: vec![fill.clone()] }).len() - 5;
    let n = (MAX_INFLATED - 5) / one;
    let msg = frame(&DisplayList { items: vec![fill; n] });
    let t = Instant::now();
    let l = match proto::parse_server(&msg) {
        Ok(ServerMsg::List(l)) => l,
        other => {
            eprintln!("max-size fill list rejected by the client ({:?}): budget enforced", other.err());
            return;
        }
    };
    let decode = t.elapsed();
    let mut sink = oxiterm_gpu::GpuSink::try_new_with_format(ctx, 1.0, wgpu::TextureFormat::Bgra8Unorm).unwrap();
    let t = Instant::now();
    sink.render(&l, 900, 560).unwrap();
    let paint = t.elapsed();
    eprintln!("{n} fills ({} KiB on the wire): decode {decode:?}, paint {paint:?}", msg.len() / 1024);
    assert!(
        paint <= Duration::from_secs(2),
        "W-06: one {} KiB message costs {paint:?} of painting on the window thread (no per-frame \
         item/instance budget); the server can repeat it to keep the window frozen",
        msg.len() / 1024
    );
}

/// v3 shaped runs from the server: face ids out of range (run face 255, overrides 200), long
/// cluster text, a 60k-glyph run.
#[test]
fn bad_actor_gpu_shaped_run_bad_faces_and_huge_run() {
    let _serial = serial();
    let Some(ctx) = lavapipe_ctx() else { return };
    let n = 60_000u32;
    let glyphs: Vec<Glyph> = (0..n).map(|i| Glyph { x: i as f32 * 0.5, y: 0.0, ch: ['a', '\u{FFFD}', '\u{1F600}', '\u{301}'][i as usize % 4], advance: 0.5 }).collect();
    let run = ShapedRun {
        face: 255,
        size_px: 16.0,
        line_height: 1.0,
        baseline: 0.8,
        glyph_faces: (0..n).step_by(7).map(|i| (i, 200u8)).collect(),
        clusters: (0..n).step_by(11).map(|i| (i, "\u{202E}x\u{301}".repeat(if i % 2 == 0 { 1 } else { 40 }).into_boxed_str())).collect(),
    };
    let text = DisplayItem::Text {
        node: NodeId(1),
        origin: PointF { x: 0.0, y: 1.0 },
        clip: RectF { x: 0.0, y: 0.0, w: 1e6, h: 10.0 },
        glyphs,
        fg: AnsiColor::Reset,
        bg: AnsiColor::Reset,
        mods: Modifiers { bold: true, underline: true, italic: true },
        shaped: Some(Box::new(run)),
    };
    let msg = frame(&DisplayList { items: vec![text] });
    let l = match proto::parse_server(&msg) {
        Ok(ServerMsg::List(l)) => l,
        other => {
            eprintln!("shaped run rejected by the decoder: {:?}", other.err());
            return;
        }
    };
    let mut sink = oxiterm_gpu::GpuSink::try_new_with_format(ctx, 1.25, wgpu::TextureFormat::Bgra8Unorm).unwrap();
    let t = Instant::now();
    let r = catch_unwind(AssertUnwindSafe(|| sink.render(&l, 640, 200)));
    eprintln!("shaped run, {} KiB message: render {:?} in {:?}", msg.len() / 1024, r.as_ref().map(|x| x.is_ok()), t.elapsed());
    assert!(r.is_ok(), "GpuSink panicked on a shaped run with out-of-range faces");
}

// ---------------------------------------------------------------- W-07: supply chain

/// `cargo audit` (ci.yml `audit` job) on this branch reports 7 vulnerabilities in rustls 0.22.4 and
/// rustls-webpki 0.102.8, pulled in only by `tungstenite 0.21` + `rustls-tls-native-roots` for
/// `oxiterm-gui`. `main` has only rustls 0.23.46 / rustls-webpki 0.103.17.
#[test]
fn bad_actor_supply_chain_no_vulnerable_tls_stack() {
    let _serial = serial();
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.lock")).unwrap();
    let mut bad = Vec::new();
    let mut name = "";
    for line in lock.lines() {
        if let Some(n) = line.strip_prefix("name = ") {
            name = n.trim_matches('"');
        } else if let Some(v) = line.strip_prefix("version = ") {
            let v = v.trim_matches('"');
            if (name == "rustls" && v.starts_with("0.22.")) || (name == "rustls-webpki" && v.starts_with("0.102.")) {
                bad.push(format!("{name} {v}"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "W-07: Cargo.lock carries {bad:?} (RUSTSEC-2026-0346, -0349, -0049, -0098, -0099, -0104, -0382); \
         the wss:// path of oxiterm-gui links them through tungstenite 0.21"
    );
}
