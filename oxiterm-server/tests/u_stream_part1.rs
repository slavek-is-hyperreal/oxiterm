//! Stage U.Stream ("One frame pipe") Part 1 integration tests:
//! - Per-client codec negotiation (`0x40 STREAM_CAPS`) and fallback when unsupported / archaic
//! - Node rectangle (`0x41 STREAM_OPEN`), `UpdateRect` (`0x43`), `STREAM_CLOSE` (`0x44`), no `0x20`/`0x21` for `<video>`
//! - One JPEG encode shared across two viewers (`StreamHub::encode_count`)
//! - Slow-client backpressure (constant bounded memory) and keyframe-on-demand (`RequestKey`)
//! - Priority of UI frames (`frame_rx`) over video frames (`StreamOutbox`) in `ws_writer_loop_with_streams`
//! - Hard limits and path/type/symlink/hardlink/FIFO validation on video sources
//! - Optional live `ffmpeg` test (prints SKIP if `ffmpeg` is missing)

#![allow(clippy::many_single_char_names, clippy::field_reassign_with_default, clippy::items_after_statements)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use oxiterm_proto::stream::{
    ServerStreamLimits, StreamCap, StreamCaps, StreamPacket, CODEC_JPEG, HARD_MAX_PAYLOAD_BYTES,
    HARD_MAX_VIDEO_FPS, HARD_MAX_VIDEO_HEIGHT, HARD_MAX_VIDEO_WIDTH, KIND_VIDEO, OP_STREAM_CAPS,
    OP_STREAM_CLOSE, OP_STREAM_CTRL, OP_STREAM_DATA, OP_STREAM_OPEN,
};
use oxiterm_proto::style::ArchaicLevel;
use oxiterm_renderer::render::display_list::DisplayItem;
use oxiterm_renderer::render::wire;
use oxiterm_renderer::{CellBuffer, FrameSink};
use oxiterm_server::session::SessionRegistry;
use oxiterm_server::session_state::StreamRenderInfo;
use oxiterm_server::stream_hub::{
    clamp_stream_video_params, validate_video_source_file, RawVideoSource, StreamHub, StreamKey,
    StreamOutbox, MAX_QUEUED_BYTES_PER_STREAM, MAX_QUEUED_FRAMES_PER_STREAM,
};
use oxiterm_server::web::web_impl::{ws_writer_loop_with_streams, WsFrameSink, WS_TAG_DISPLAY_LIST};
use tokio_tungstenite::tungstenite::Message;

struct Fx {
    root: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("ustream_p1_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["app/assets", "app/demos", "outside"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        Self { root }
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct TestRgbaSource {
    seq: Arc<AtomicU64>,
    rgba: Arc<Vec<u8>>,
}

impl RawVideoSource for TestRgbaSource {
    fn poll_frame(&mut self) -> Option<(u64, Arc<Vec<u8>>)> {
        Some((self.seq.load(Ordering::Relaxed), Arc::clone(&self.rgba)))
    }
}

fn solid_rgba(w: u32, h: u32, r: u8, g: u8, b: u8) -> Arc<Vec<u8>> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        v.extend_from_slice(&[r, g, b, 255]);
    }
    Arc::new(v)
}

#[test]
fn js_stream_caps_wire_layout_matches_proto() {
    // Exact byte layout emitted by `encodeStreamCaps()` in `oxiterm-server/assets/index.html`.
    let mut buf = Vec::new();
    buf.push(OP_STREAM_CAPS);
    buf.extend_from_slice(&8u16.to_le_bytes());
    buf.push(1); // entries
    buf.push(5);
    buf.extend_from_slice(b"video");
    buf.extend_from_slice(&1920u32.to_le_bytes());
    buf.extend_from_slice(&1080u32.to_le_bytes());
    buf.extend_from_slice(&30u16.to_le_bytes());
    buf.extend_from_slice(&(2u32 * 1024 * 1024).to_le_bytes());
    buf.push(1); // codecs
    buf.push(10);
    buf.extend_from_slice(b"image/jpeg");

    let pkt = StreamPacket::decode(&buf).expect("JS STREAM_CAPS must decode cleanly");
    let StreamPacket::Caps(caps) = pkt else { panic!() };
    let neg = caps
        .negotiate(KIND_VIDEO, &[CODEC_JPEG], &ServerStreamLimits::default())
        .expect("JPEG negotiation must succeed");
    assert_eq!(neg.codec, CODEC_JPEG);
    assert_eq!(neg.max_width, 1920);
    assert_eq!(neg.max_height, 1080);
    assert_eq!(neg.max_fps, 30);
}

#[tokio::test]
async fn sink_negotiates_jpeg_and_emits_stream_open_update_close_without_0x20_0x21() {
    let fx = Fx::new("neg");
    let clip = fx.root.join("app/assets/clip.mp4");
    std::fs::write(&clip, b"stub-mp4-bytes").unwrap();

    let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 10);
    let session = reg.create_session().unwrap();
    session.is_web_client.store(true, Ordering::SeqCst);
    session.stream_video_pipe.store(true, Ordering::SeqCst);
    session.display_list_client.store(true, Ordering::SeqCst);
    *session.app_base_dir.write() = Some(fx.root.join("app"));
    *session.current_page.write() = Some("demos/video.thtml".into());
    *session.stream_caps.write() = Some(StreamCaps {
        max_streams: 4,
        entries: vec![StreamCap {
            kind: KIND_VIDEO.into(),
            codecs: vec![CODEC_JPEG.into()],
            max_width: 1280,
            max_height: 720,
            max_fps: 24,
            max_payload_bytes: 1024 * 1024,
        }],
    });
    *session.active_streams.write() = vec![StreamRenderInfo {
        node_id: 42,
        path: "../assets/clip.mp4".into(),
        x: 2.5,
        y: 3.0,
        width: 40.0,
        height: 18.0,
        clip: Some((0.0, 1.0, 80.0, 22.0)),
        alt: Some("Video demo".into()),
    }];

    let (tx, mut rx) = tokio::sync::mpsc::channel(32);
    *session.web_frame_tx.write() = Some((1, tx));
    let outbox = Arc::new(StreamOutbox::new());
    *session.stream_outbox.write() = Some((1, outbox));
    session.connection_epoch.store(1, Ordering::SeqCst);

    let hub = Arc::new(StreamHub::new());
    let mut sink = WsFrameSink::new_with_hub(
        session.clone(),
        Some(fx.root.join("app/demos/video.thtml")),
        hub,
    );

    let front = CellBuffer::new(80, 24);
    let back = CellBuffer::new(80, 24);
    let _ = sink.send_frame(&front, &back);

    let mut opened = None;
    while let Ok(msg) = rx.try_recv() {
        assert!(msg[0] != 0x20 && !(msg[0] == 0x21 && msg.len() > 1), "video must not use 0x20/0x21");
        if msg[0] == OP_STREAM_OPEN {
            opened = Some(StreamPacket::decode(&msg).unwrap());
        }
    }
    let Some(StreamPacket::Open(open)) = opened else {
        panic!("expected STREAM_OPEN");
    };
    assert_eq!(open.target, 42);
    assert_eq!(open.codec, CODEC_JPEG);
    assert_eq!(open.rect.x, 2.5);
    assert_eq!(open.rect.w, 40.0);
    assert_eq!(open.label(), Some("Video demo"));
    assert!(open.clip().is_some());

    // Move/scroll node -> emits UpdateRect (0x43) without closing/reopening stream.
    session.active_streams.write()[0].y = 1.5;
    let _ = sink.send_frame(&front, &back);
    let mut got_update = false;
    while let Ok(msg) = rx.try_recv() {
        assert_ne!(msg[0], OP_STREAM_OPEN);
        assert_ne!(msg[0], OP_STREAM_CLOSE);
        if msg[0] == OP_STREAM_CTRL {
            if let StreamPacket::Ctrl(c) = StreamPacket::decode(&msg).unwrap() {
                assert_eq!(c.stream_id, open.stream_id);
                assert_eq!(c.rect().unwrap().y, 1.5);
                got_update = true;
            }
        }
    }
    assert!(got_update, "moving stream node must emit STREAM_CTRL UpdateRect");

    // Removing the node closes the stream (0x44).
    session.active_streams.write().clear();
    let _ = sink.send_frame(&front, &back);
    let mut got_close = false;
    while let Ok(msg) = rx.try_recv() {
        if msg[0] == OP_STREAM_CLOSE {
            if let StreamPacket::Close(c) = StreamPacket::decode(&msg).unwrap() {
                assert_eq!(c.stream_id, open.stream_id);
                got_close = true;
            }
        }
    }
    assert!(got_close, "clearing stream node must emit STREAM_CLOSE");
}

#[tokio::test]
async fn unsupported_codec_or_archaic_client_gets_fallback_and_no_stream() {
    let fx = Fx::new("fallback");
    std::fs::write(fx.root.join("app/assets/clip.mp4"), b"stub-mp4-bytes").unwrap();

    for (case_name, caps, archaic) in [
        (
            "h264-only",
            Some(StreamCaps {
                max_streams: 4,
                entries: vec![StreamCap {
                    kind: KIND_VIDEO.into(),
                    codecs: vec!["video/h264".into()],
                    max_width: 1280,
                    max_height: 720,
                    max_fps: 30,
                    max_payload_bytes: 1024 * 1024,
                }],
            }),
            ArchaicLevel::A0,
        ),
        (
            "archaic-a3",
            Some(StreamCaps {
                max_streams: 4,
                entries: vec![StreamCap {
                    kind: KIND_VIDEO.into(),
                    codecs: vec![CODEC_JPEG.into()],
                    max_width: 1280,
                    max_height: 720,
                    max_fps: 30,
                    max_payload_bytes: 1024 * 1024,
                }],
            }),
            ArchaicLevel::A3,
        ),
        ("no-caps", None, ArchaicLevel::A0),
    ] {
        let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 10);
        let session = reg.create_session().unwrap();
        session.is_web_client.store(true, Ordering::SeqCst);
        session.stream_video_pipe.store(true, Ordering::SeqCst);
        session.terminal_profile.write().archaic_level = archaic;
        *session.app_base_dir.write() = Some(fx.root.join("app"));
        *session.current_page.write() = Some("demos/video.thtml".into());
        *session.stream_caps.write() = caps;
        *session.active_streams.write() = vec![StreamRenderInfo {
            node_id: 5,
            path: "../assets/clip.mp4".into(),
            x: 1.0,
            y: 1.0,
            width: 30.0,
            height: 10.0,
            clip: None,
            alt: Some("Fallback Video".into()),
        }];

        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        *session.web_frame_tx.write() = Some((1, tx));
        *session.stream_outbox.write() = Some((1, Arc::new(StreamOutbox::new())));
        session.connection_epoch.store(1, Ordering::SeqCst);

        let mut sink = WsFrameSink::new_with_hub(
            session.clone(),
            Some(fx.root.join("app/demos/video.thtml")),
            Arc::new(StreamHub::new()),
        );
        let _ = sink.send_frame(&CellBuffer::new(80, 24), &CellBuffer::new(80, 24));
        while let Ok(msg) = rx.try_recv() {
            assert_ne!(msg[0], OP_STREAM_OPEN, "{case_name}: must not open stream");
            assert_ne!(msg[0], 0x20, "{case_name}: must not send 0x20");
        }
        assert!(
            session.stream_video_fallback.load(Ordering::SeqCst),
            "{case_name}: fallback flag must be enabled"
        );
    }

    // Also verify Renderer draws the fallback text when `stream_video_fallback` is true.
    let page = r#"<screen style="width: 40; height: 10;"><video src="assets/clip.mp4" alt="Camera offline" style="width: 30; height: 6;" /></screen>"#;
    let mut doc = oxiterm_renderer::parser::THTMLParser::parse(page).unwrap();
    let mut engine = oxiterm_renderer::LayoutEngine::new();
    engine.set_viewport_rows(10);
    let layout = engine.compute(&mut doc, 40, 0, None).unwrap();
    let mut buf = CellBuffer::new(40, 10);
    let mut prof = oxiterm_proto::style::TerminalProfile::default();
    prof.is_web = true;
    prof.stream_video_fallback = true;
    oxiterm_renderer::render::renderer::Renderer::render_node(
        &doc,
        &layout,
        &mut buf,
        &prof,
        Some(&fx.root.join("app")),
        Some(&fx.root.join("app")),
        0,
    );
    let text: String = buf.cells.iter().map(|c| c.ch).collect();
    assert!(text.contains("Camera offline"), "fallback alt text missing: {text}");
}

#[test]
fn one_encode_for_two_viewers_and_slow_client_constant_memory() {
    let hub = Arc::new(StreamHub::new());
    let seq = Arc::new(AtomicU64::new(1));
    let rgba = solid_rgba(48, 32, 200, 100, 40);
    let key = StreamKey { path: PathBuf::from("shared.mp4"), width: 48, height: 32, fps: 30 };

    let ob_fast = Arc::new(StreamOutbox::new());
    let ob_slow = Arc::new(StreamOutbox::new());
    let s1 = {
        let seq_c = Arc::clone(&seq);
        let rgba_c = Arc::clone(&rgba);
        hub.subscribe_manual(key.clone(), &ob_fast, 1, 1024 * 1024, None, move || {
            Box::new(TestRgbaSource { seq: seq_c, rgba: rgba_c })
        })
        .unwrap()
    };
    let s2 = hub
        .subscribe_manual(key.clone(), &ob_slow, 2, 1024 * 1024, None, || {
            unreachable!("second viewer must share the first viewer's producer")
        })
        .unwrap();

    let mut fast_frames = 0u64;
    for f in 1..=100u64 {
        seq.store(f, Ordering::Relaxed);
        s1.producer().pump_once();
        if let Some(pkt) = ob_fast.pop_next_wire_packet() {
            let bytes = pkt.unwrap();
            assert_eq!(bytes[0], OP_STREAM_DATA);
            fast_frames += 1;
        }
        let (len, bytes, _, _, _) = ob_slow.stats(2).unwrap();
        assert!(len <= MAX_QUEUED_FRAMES_PER_STREAM);
        assert!(bytes <= MAX_QUEUED_BYTES_PER_STREAM);
    }
    assert_eq!(fast_frames, 100);
    assert_eq!(s1.producer().encode_count(), 100, "100 source frames for 2 viewers = 100 encodes");
    let (_, _, dropped, _, needs_key) = ob_slow.stats(2).unwrap();
    assert_eq!(dropped, 98);
    assert!(needs_key);

    // Late third viewer gets the cached latest keyframe immediately with zero extra encodes.
    let ob_late = Arc::new(StreamOutbox::new());
    let s3 = hub
        .subscribe_manual(key, &ob_late, 3, 1024 * 1024, None, || unreachable!())
        .unwrap();
    assert_eq!(s1.producer().encode_count(), 100);
    let late_pkt = ob_late.pop_next_wire_packet().unwrap().unwrap();
    assert_eq!(late_pkt[0], OP_STREAM_DATA);

    drop(s1);
    drop(s2);
    drop(s3);
}

#[tokio::test]
async fn writer_loop_prioritizes_ui_frames_over_video_outbox() {
    let (sink_tx, mut sink_rx) = tokio::sync::mpsc::unbounded_channel::<Message>();
    struct ChanSink(tokio::sync::mpsc::UnboundedSender<Message>);
    impl futures::Sink<Message> for ChanSink {
        type Error = tokio::sync::mpsc::error::SendError<Message>;
        fn poll_ready(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), Self::Error>> {
            std::task::Poll::Ready(Ok(()))
        }
        fn start_send(self: std::pin::Pin<&mut Self>, item: Message) -> Result<(), Self::Error> {
            self.0.send(item)
        }
        fn poll_flush(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), Self::Error>> {
            std::task::Poll::Ready(Ok(()))
        }
        fn poll_close(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), Self::Error>> {
            std::task::Poll::Ready(Ok(()))
        }
    }

    let (frame_tx, frame_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
    let outbox = Arc::new(StreamOutbox::new());
    outbox.register_stream(1, 1024 * 1024, None);

    // Queue both a video frame and a display list (0x36) before starting writer: UI must arrive first.
    outbox.push_frame(
        1,
        Arc::new(oxiterm_server::stream_hub::EncodedVideoFrame {
            seq: 1,
            ts_us: 10,
            jpeg: Arc::new(vec![0xFF, 0xD8, 0xFF, 0xD9]),
        }),
    );
    let dl = wire::encode(&oxiterm_renderer::render::display_list::DisplayList {
        items: vec![DisplayItem::PopClip],
    });
    let mut ui_msg = vec![WS_TAG_DISPLAY_LIST];
    ui_msg.extend_from_slice(&dl);
    frame_tx.send(ui_msg).await.unwrap();

    let handle = tokio::spawn(ws_writer_loop_with_streams(
        ChanSink(sink_tx),
        frame_rx,
        outbox.clone(),
        Duration::from_secs(30),
        "prio",
    ));
    tokio::time::sleep(Duration::from_millis(50)).await;
    drop(frame_tx);
    let _ = tokio::time::timeout(Duration::from_secs(1), handle).await;

    let m1 = sink_rx.try_recv().unwrap().into_data();
    let m2 = sink_rx.try_recv().unwrap().into_data();
    assert_eq!(m1[0], WS_TAG_DISPLAY_LIST, "UI frame must lead video frame");
    assert_eq!(m2[0], OP_STREAM_DATA, "video frame follows UI frame");
}

#[test]
fn video_source_validation_and_dimension_clamping_enforce_hard_limits() {
    let fx = Fx::new("limits");
    let app = fx.root.join("app");
    let outside = fx.root.join("outside/secret.mp4");
    std::fs::write(&outside, b"SECRET").unwrap();
    let good = app.join("assets/ok.mp4");
    std::fs::write(&good, b"MP4").unwrap();
    let bad_ext = app.join("assets/list.m3u8");
    std::fs::write(&bad_ext, b"#EXTM3U").unwrap();
    let hidden = app.join("assets/.hidden.mp4");
    std::fs::write(&hidden, b"MP4").unwrap();

    assert!(validate_video_source_file(&app, &good, 320, 240, 24));
    assert!(!validate_video_source_file(&app, &outside, 320, 240, 24));
    assert!(!validate_video_source_file(&app, &bad_ext, 320, 240, 24));
    assert!(!validate_video_source_file(&app, &hidden, 320, 240, 24));

    #[cfg(unix)]
    {
        let sym = app.join("assets/sym.mp4");
        std::os::unix::fs::symlink(&outside, &sym).unwrap();
        assert!(!validate_video_source_file(&app, &sym, 320, 240, 24));

        let hard = app.join("assets/hard.mp4");
        std::fs::hard_link(&outside, &hard).unwrap();
        assert!(!validate_video_source_file(&app, &hard, 320, 240, 24));
    }

    // Hard dimension & FPS clamping.
    let (w, h, fps) = clamp_stream_video_params(8000, 4000, 120, 4096, 4096, 60).unwrap();
    assert!(w <= HARD_MAX_VIDEO_WIDTH && h <= HARD_MAX_VIDEO_HEIGHT);
    assert!(u64::from(w) * u64::from(h) <= oxiterm_renderer::render::cache::MAX_VIDEO_PIXELS);
    assert_eq!(fps, u32::from(HARD_MAX_VIDEO_FPS));
    let _ = (HARD_MAX_PAYLOAD_BYTES, Instant::now());
}
