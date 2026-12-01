//! Tests of the BAD ACTOR fixes of stages 5.3/5.4 that the BA file cannot show (it passes
//! trivially under some designs): the mechanism behind W-02, W-03, W-04 and the 0x35 token.

use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use oxiterm_gui::net::{Connection, NetEvent};
use oxiterm_gui::proto;
use oxiterm_renderer::render::display_list::{DisplayItem, DisplayList, GridCell, Modifiers, RectF};
use oxiterm_renderer::render::wire;
use oxiterm_proto::style::AnsiColor;
use tungstenite::Message;

static LOCK: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn frame_msg(ch: char) -> Vec<u8> {
    use std::io::Write;
    let c = GridCell { ch, fg: AnsiColor::Reset, bg: AnsiColor::Reset, mods: Modifiers::default(), skip: false };
    let list = DisplayList {
        items: vec![DisplayItem::CellGrid { rect: RectF { x: 0.0, y: 0.0, w: 100.0, h: 100.0 }, cells: vec![c; 10_000] }],
    };
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&wire::encode(&list)).unwrap();
    let mut m = vec![0x36];
    m.extend(z.finish().unwrap());
    m
}

fn server(script: impl FnOnce(tungstenite::WebSocket<TcpStream>) + Send + 'static) -> u16 {
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        script(tungstenite::accept(s).unwrap());
    });
    port
}


/// W-02: many frames while nobody polls; exactly the newest survives.
#[test]
fn unpolled_frames_collapse_to_the_newest() {
    let _g = serial();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let port = server(move |mut ws| {
        for i in 0..48u32 {
            ws.send(Message::Binary(frame_msg(char::from_u32(0x41 + i % 26).unwrap()))).unwrap();
        }
        let _ = go_rx.recv_timeout(Duration::from_secs(20));
    });
    let c = Connection::connect(&format!("ws://127.0.0.1:{port}/ws"), vec![proto::caps()], || {}).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let evs = c.poll();
    let frames: Vec<_> = evs.iter().filter_map(|e| if let NetEvent::Frame(f) = e { Some(f) } else { None }).collect();
    assert_eq!(frames.len(), 1);
    // frame 47 -> 'A' + 47 % 26 = 'V'
    let DisplayItem::CellGrid { cells, .. } = &frames[0].items[0] else { panic!() };
    assert_eq!(cells[0].ch, 'V');
    let _ = go_tx.send(());
}

/// W-03: a server that accepts TCP and never answers makes `connect` fail within the timeout
/// (it used to block forever).
#[test]
fn silent_server_fails_within_the_timeout() {
    let _g = serial();
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut keep = Vec::new();
        while let Ok((s, _)) = l.accept() {
            keep.push(s);
        }
    });
    let t = Instant::now();
    let r = Connection::connect(&format!("ws://127.0.0.1:{port}/ws"), vec![proto::caps()], || {});
    let why = r.err().expect("must fail");
    assert!(why.contains("timed out"), "{why}");
    assert!(t.elapsed() < Duration::from_secs(9), "{:?}", t.elapsed());
}

/// A refused connection reports an error that carries no credentials.
#[test]
fn errors_do_not_contain_url_credentials() {
    let _g = serial();
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let why = Connection::connect(&format!("ws://alice:hunter2@127.0.0.1:{port}/ws"), vec![], || {})
        .err()
        .expect("refused");
    assert!(!why.contains("hunter2") && !why.contains("alice"), "{why}");
    assert_eq!(oxiterm_gui::net::endpoint("ws://u:p@h:1", None).unwrap(), "ws://h:1/ws");
}

/// Write timeout: a server that never reads ends the session instead of blocking the net thread
/// and growing the queue.
#[test]
fn server_that_stops_reading_ends_the_session() {
    let _g = serial();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let port = server(move |_ws| {
        let _ = done_rx.recv_timeout(Duration::from_secs(40));
    });
    let c = Connection::connect(&format!("ws://127.0.0.1:{port}/ws"), vec![proto::caps()], || {}).unwrap();
    let big = vec![0x04u8; 60_000];
    let end = Instant::now() + Duration::from_secs(30);
    let mut why = None;
    while Instant::now() < end && why.is_none() {
        for _ in 0..64 {
            c.send(big.clone());
        }
        for e in c.poll() {
            if let NetEvent::Closed(w) = e {
                why = Some(w);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = done_tx.send(());
    assert!(why.is_some_and(|w| w.contains("write timeout")), "session must end by write timeout");
}

/// W-04 scope rules, and `0x35` storage per origin (token file in scratch, never `$HOME`).
#[test]
fn token_scope_and_server_issued_tokens() {
    use oxiterm_gui::token::token_for;
    let _g = serial();
    let dir = std::env::var("TMPDIR").unwrap_or_else(|_| ".".into());
    let file = format!("{dir}/fix53-tokens-{}", std::process::id());
    let _ = std::fs::remove_file(&file);
    std::env::set_var("OXITERM_GUI_TOKEN_FILE", &file);
    std::env::set_var("OXITERM_APP_TOKEN", "SECRET-ENV");
    std::env::remove_var("OXITERM_APP_TOKEN_ORIGIN");
    let u = |s: &str| url::Url::parse(s).unwrap();
    // loopback ws:// gets it; a LAN ws:// and a cleartext public host never do
    assert_eq!(token_for(&u("ws://127.0.0.1:9/ws")).as_deref(), Some("SECRET-ENV"));
    assert_eq!(token_for(&u("ws://localhost:9/ws")).as_deref(), Some("SECRET-ENV"));
    assert_eq!(token_for(&u("ws://192.168.1.5:9/ws")), None);
    assert_eq!(token_for(&u("ws://evil.example:80/ws")), None);
    // wss:// without an origin binding: not sent (an env token has no origin)
    assert_eq!(token_for(&u("wss://evil.example/ws")), None);
    // with a binding: only that origin
    std::env::set_var("OXITERM_APP_TOKEN_ORIGIN", "wss://good.example");
    assert_eq!(token_for(&u("wss://good.example/ws")).as_deref(), Some("SECRET-ENV"));
    assert_eq!(token_for(&u("wss://GOOD.example:443/ws?x=1")).as_deref(), Some("SECRET-ENV"));
    assert_eq!(token_for(&u("wss://evil.example/ws")), None);
    assert_eq!(token_for(&u("wss://good.example:444/ws")), None);
    assert_eq!(token_for(&u("ws://127.0.0.1:9/ws")), None);
    std::env::remove_var("OXITERM_APP_TOKEN");
    std::env::remove_var("OXITERM_APP_TOKEN_ORIGIN");

    // 0x35 from the server is stored for ITS origin and used on the next connect
    let port = server(|mut ws| {
        ws.send(Message::Binary(b"\x35ISSUED-1".to_vec())).unwrap();
        ws.send(Message::Binary(b"\x35bad token with spaces".to_vec())).unwrap();
        std::thread::sleep(Duration::from_millis(500));
    });
    let url = format!("ws://127.0.0.1:{port}");
    let mut c = oxiterm_gui::client::Client::connect(&url, None, (900, 560), 1.0, || {}).unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end && !std::fs::read_to_string(&file).unwrap_or_default().contains("ISSUED-1") {
        c.pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(token_for(&u(&format!("ws://127.0.0.1:{port}/ws"))).as_deref(), Some("ISSUED-1"));
    assert_eq!(token_for(&u(&format!("ws://127.0.0.1:{}/ws", port + 1))), None);
    assert!(!std::fs::read_to_string(&file).unwrap().contains("spaces"));
    // empty 0x35 revokes
    oxiterm_gui::token::save("ws://127.0.0.1:1", "");
    std::env::remove_var("OXITERM_GUI_TOKEN_FILE");
    let _ = std::fs::remove_file(&file);
}

/// W-06: paint cost of lists AT each decoder cap (lavapipe only; skipped elsewhere). The caps are
/// chosen so that none of these takes longer than a few seconds on a software rasteriser.
#[test]
fn lists_at_the_decoder_caps_paint_within_budget() {
    use oxiterm_renderer::render::display_list::{PathCmd, PointF};
    let _g = serial();
    if !std::env::var("VK_ICD_FILENAMES").is_ok_and(|v| v.contains("lvp_icd")) {
        eprintln!("SKIP: not lavapipe");
        return;
    }
    let ctx = std::sync::Arc::new(oxiterm_gpu::GpuContext::new_headless().expect("lavapipe context"));
    let mut sink =
        oxiterm_gpu::GpuSink::try_new_with_format(ctx, 1.0, wgpu::TextureFormat::Bgra8Unorm).unwrap();
    let fill = DisplayItem::Fill {
        node: oxiterm_proto::dom::NodeId(1),
        rect: RectF { x: 1.0, y: 1.0, w: 2.0, h: 1.0 },
        radius: 0.0,
        fg: AnsiColor::Reset,
        bg: AnsiColor::TrueColor(9, 9, 9),
    };
    let cell = GridCell { ch: 'x', fg: AnsiColor::TrueColor(1, 2, 3), bg: AnsiColor::TrueColor(9, 9, 9), mods: Modifiers::default(), skip: false };
    let p = PointF { x: 1.0, y: 1.0 };
    let mut cmds = vec![PathCmd::MoveTo(p)];
    cmds.extend((0..wire::MAX_PATH_CMDS - 1).map(|i| PathCmd::CubicTo(p, PointF { x: 5.0 + (i % 7) as f32, y: 2.0 }, PointF { x: 9.0, y: (i % 5) as f32 })));
    let lists = [
        ("fills", vec![fill; wire::MAX_ITEMS]),
        ("cells", vec![DisplayItem::CellGrid { rect: RectF { x: 0.0, y: 0.0, w: 800.0, h: 500.0 }, cells: vec![cell; wire::MAX_CELLS] }]),
        ("path", vec![DisplayItem::Path { node: oxiterm_proto::dom::NodeId(1), cmds, fill: Some(AnsiColor::TrueColor(1, 2, 3)), stroke: Some((AnsiColor::TrueColor(4, 5, 6), 1.0)) }]),
    ];
    for (name, items) in lists {
        let l = match proto::parse_server(&{
            use std::io::Write;
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            z.write_all(&wire::encode(&DisplayList { items })).unwrap();
            let mut m = vec![0x36];
            m.extend(z.finish().unwrap());
            m
        }) {
            Ok(proto::ServerMsg::List(l)) => l,
            other => panic!("{name}: a list at the cap must decode: {other:?}"),
        };
        let t = Instant::now();
        sink.render(&l, 900, 560).unwrap();
        let d = t.elapsed();
        eprintln!("{name} at the cap: paint {d:?}");
        assert!(d < Duration::from_secs(6), "{name}: {d:?}");
    }
}
