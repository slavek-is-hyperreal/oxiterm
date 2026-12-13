//! BAD ACTOR adversarial integration tests for Stage U.Stream Part 1 (`oxiterm-server`).
//!
//! Covers:
//! - BA-US1-04: Cross-client video blackout via tiny `max_payload_bytes`
//! - BA-US1-05: `RequestKey` / `Pause`+`Resume` flood rate limiting, credit clamping & stat preservation,
//!   cross-session stream control isolation, and client `STREAM_CLOSE` subscriber pruning
//! - BA-US1-07: Guaranteed `STREAM_CLOSE` delivery when priority `frame_tx` is full + `UpdateRect` retry
//! - BA-US1-08: Offloading poll + JPEG encode off Tokio worker threads (`spawn_blocking`) and outside mutex
//! - BA-US1-09: Resize churn past `MAX_VIDEO_PLAYERS` and corrupt-file zombie reaping
//! - BA-US1-10: Zero-TOCTOU validated fd handoff to `ffmpeg` + intermediate directory symlink rejection
//! - BA-US1-11: FIFO (non-blocking refusal), `/dev/null`, newlines, protocols, leading `-`, traversal
//! - BA-US1-14: Fallback text rendered in both Cell and GUI `DisplayList` modes for old bundles

#![allow(clippy::many_single_char_names, clippy::field_reassign_with_default)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use oxiterm_proto::stream::{
    StreamCap, StreamCaps, StreamPacket, CODEC_JPEG, KIND_VIDEO, OP_STREAM_CLOSE, OP_STREAM_CTRL,
    OP_STREAM_DATA, OP_STREAM_OPEN,
};
use oxiterm_renderer::render::cache::{VideoPlayerRegistry, MAX_VIDEO_PLAYERS};
use oxiterm_renderer::{CellBuffer, FrameSink};
use oxiterm_server::session::SessionRegistry;
use oxiterm_server::session_state::StreamRenderInfo;
use oxiterm_server::stream_hub::{
    open_validated_video_source_file, validate_video_source_file, EncodedVideoFrame,
    FfmpegVideoSource, RawVideoSource, StreamHub, StreamKey, StreamOutbox, MAX_STREAM_CREDITS,
    MIN_KEYFRAME_RESEND_INTERVAL,
};
use oxiterm_server::web::web_impl::{ws_writer_loop_with_streams, WsFrameSink};
use tokio_tungstenite::tungstenite::Message;

struct Fx {
    root: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("ba_ustream_{name}_{}", std::process::id()));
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

struct SlowRgbaSource {
    seq: Arc<AtomicU64>,
    rgba: Arc<Vec<u8>>,
    delay: Duration,
    entered: Arc<AtomicBool>,
}

impl RawVideoSource for SlowRgbaSource {
    fn poll_frame(&mut self) -> Option<(u64, Arc<Vec<u8>>)> {
        self.entered.store(true, Ordering::SeqCst);
        std::thread::sleep(self.delay);
        Some((self.seq.fetch_add(1, Ordering::Relaxed) + 1, Arc::clone(&self.rgba)))
    }
}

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

fn solid_rgba(w: u32, h: u32, r: u8, g: u8, b: u8) -> Arc<Vec<u8>> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        v.extend_from_slice(&[r, g, b, 255]);
    }
    Arc::new(v)
}

#[test]
fn ba_us1_04_hostile_tiny_payload_subscriber_cannot_blackout_honest_viewer() {
    let hub = Arc::new(StreamHub::new());
    let seq = Arc::new(AtomicU64::new(1));
    let rgba = solid_rgba(64, 48, 120, 180, 60);
    let key = StreamKey { path: PathBuf::from("shared.mp4"), width: 64, height: 48, fps: 24 };

    let honest_ob = Arc::new(StreamOutbox::new());
    let hostile_ob = Arc::new(StreamOutbox::new());

    let s_honest = {
        let seq_c = Arc::clone(&seq);
        let rgba_c = Arc::clone(&rgba);
        hub.subscribe_manual(key.clone(), &honest_ob, 1, 1024 * 1024, None, move || {
            Box::new(TestRgbaSource { seq: seq_c, rgba: rgba_c })
        })
        .unwrap()
    };
    // Hostile subscriber joins the SAME shared producer with a 1-byte payload cap.
    let s_hostile = hub
        .subscribe_manual(key, &hostile_ob, 2, 1, None, || unreachable!())
        .unwrap();

    for f in 1..=5u64 {
        seq.store(f, Ordering::Relaxed);
        assert!(s_honest.producer().pump_once());
        let pkt = honest_ob
            .pop_next_wire_packet()
            .expect("honest viewer must still receive JPEG frame despite hostile 1-byte sibling")
            .unwrap();
        assert_eq!(pkt[0], OP_STREAM_DATA);
        assert!(
            hostile_ob.pop_next_wire_packet().is_none(),
            "hostile 1-byte viewer must drop oversized frames in its own outbox only"
        );
    }
    assert_eq!(s_honest.producer().encode_count(), 5);
    drop(s_hostile);
    drop(s_honest);
}

#[test]
fn ba_us1_05_ctrl_flood_rate_limit_credit_cap_cross_client_isolation_and_client_close() {
    let ob_a = Arc::new(StreamOutbox::new());
    let ob_b = Arc::new(StreamOutbox::new());
    ob_a.register_stream(7, 1024 * 1024, None);
    ob_b.register_stream(7, 1024 * 1024, None);

    let frame = Arc::new(EncodedVideoFrame {
        seq: 1,
        ts_us: 100,
        jpeg: Arc::new(vec![0xFF, 0xD8, 0x00, 0xFF, 0xD9]),
    });
    ob_a.push_frame(7, Arc::clone(&frame));
    ob_b.push_frame(7, Arc::clone(&frame));
    // Drain initial frame on A.
    assert!(ob_a.pop_next_wire_packet().is_some());

    // 1. Tight RequestKey flood (1000 requests at same Instant) -> only 1 cached resend!
    let t0 = Instant::now();
    let mut resent = 0usize;
    for _ in 0..1000 {
        ob_a.request_key_at(7, t0);
        if ob_a.pop_next_wire_packet().is_some() {
            resent += 1;
        }
    }
    assert_eq!(resent, 1, "RequestKey flood within cooldown must yield at most 1 resend");

    // 2. Tight Pause/Resume loop within cooldown -> 0 extra resends!
    for _ in 0..1000 {
        ob_a.set_paused_at(7, true, t0);
        ob_a.set_paused_at(7, false, t0);
        assert!(
            ob_a.pop_next_wire_packet().is_none(),
            "Pause/Resume loop within cooldown must not amplify cached keyframe resends"
        );
    }

    // After cooldown expires, one more RequestKey succeeds.
    ob_a.request_key_at(7, t0 + MIN_KEYFRAME_RESEND_INTERVAL);
    assert!(ob_a.pop_next_wire_packet().is_some());

    // 3. Credits: u32::MAX (e.g. -1i32 on wire) is clamped to MAX_STREAM_CREDITS and preserves stats!
    let sent_before = ob_a.stats(7).unwrap().3;
    ob_a.grant_credits(7, u32::MAX);
    assert_eq!(ob_a.credits(7), Some(Some(MAX_STREAM_CREDITS)));
    assert_eq!(
        ob_a.stats(7).unwrap().3,
        sent_before,
        "activating credits must not reset sent_frames counter"
    );
    // Overflowing second grant stays clamped.
    ob_a.grant_credits(7, u32::MAX);
    assert_eq!(ob_a.credits(7), Some(Some(MAX_STREAM_CREDITS)));

    // 4. Cross-client isolation: actions on ob_a's stream 7 never affect ob_b's stream 7.
    ob_a.set_paused(7, true);
    ob_a.unregister_stream(7);
    assert!(ob_b.has_stream(7));
    assert!(ob_b.pop_next_wire_packet().is_some(), "Client B stream 7 must stay unaffected");

    // 5. Client-sent STREAM_CLOSE (unregister_stream) prunes subscriber from SharedProducer immediately.
    let hub = Arc::new(StreamHub::new());
    let seq = Arc::new(AtomicU64::new(1));
    let key = StreamKey { path: PathBuf::from("close.mp4"), width: 16, height: 16, fps: 15 };
    let ob_c = Arc::new(StreamOutbox::new());
    let sub = hub
        .subscribe_manual(key, &ob_c, 9, 65536, None, {
            let seq = Arc::clone(&seq);
            move || Box::new(TestRgbaSource { seq, rgba: solid_rgba(16, 16, 10, 20, 30) })
        })
        .unwrap();
    assert_eq!(sub.producer().subscriber_count(), 1);
    ob_c.unregister_stream(9);
    assert_eq!(
        sub.producer().subscriber_count(),
        0,
        "client STREAM_CLOSE must prune subscriber from SharedProducer"
    );
    assert!(
        !sub.producer().pump_once(),
        "producer must stop once all clients closed their stream"
    );
}

#[tokio::test]
async fn ba_us1_07_full_priority_channel_never_drops_stream_close_or_update_rect() {
    let fx = Fx::new("close_full");
    std::fs::write(fx.root.join("app/assets/clip.mp4"), b"stub-mp4-bytes").unwrap();

    let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 10);
    let session = reg.create_session().unwrap();
    session.is_web_client.store(true, Ordering::SeqCst);
    session.stream_video_pipe.store(true, Ordering::SeqCst);
    *session.app_base_dir.write() = Some(fx.root.join("app"));
    *session.current_page.write() = Some("demos/video.thtml".into());
    *session.stream_caps.write() = Some(StreamCaps {
        max_streams: 4,
        entries: vec![StreamCap {
            kind: KIND_VIDEO.into(),
            codecs: vec![CODEC_JPEG.into()],
            max_width: 640,
            max_height: 480,
            max_fps: 24,
            max_payload_bytes: 512 * 1024,
        }],
    });
    *session.active_streams.write() = vec![StreamRenderInfo {
        node_id: 42,
        path: "../assets/clip.mp4".into(),
        x: 1.0,
        y: 2.0,
        width: 20.0,
        height: 10.0,
        clip: None,
        alt: None,
    }];

    let (frame_tx, mut frame_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(4);
    *session.web_frame_tx.write() = Some((1, frame_tx.clone()));
    let outbox = Arc::new(StreamOutbox::new());
    *session.stream_outbox.write() = Some((1, outbox.clone()));
    session.connection_epoch.store(1, Ordering::SeqCst);

    let mut sink = WsFrameSink::new_with_hub(
        session.clone(),
        Some(fx.root.join("app/demos/video.thtml")),
        Arc::new(StreamHub::new()),
    );
    let (front, back) = (CellBuffer::new(80, 24), CellBuffer::new(80, 24));

    // Frame 1 opens stream 1.
    let _ = sink.send_frame(&front, &back);
    let mut open_id = None;
    while let Ok(msg) = frame_rx.try_recv() {
        if msg[0] == OP_STREAM_OPEN {
            if let StreamPacket::Open(o) = StreamPacket::decode(&msg).unwrap() {
                open_id = Some(o.stream_id);
            }
        }
    }
    let open_id = open_id.expect("STREAM_OPEN must arrive");

    // Saturate priority `frame_tx` completely (4 dummy UI messages) then move node -> UpdateRect fails.
    for _ in 0..4 { frame_tx.try_send(vec![0x34, b'x']).unwrap(); }
    session.active_streams.write()[0].y = 9.0;
    let _ = sink.send_frame(&front, &back);
    for _ in 0..4 { let _ = frame_rx.try_recv().unwrap(); }
    // Next frame must retry UpdateRect because previous attempt was dropped!
    let _ = sink.send_frame(&front, &back);
    let mut saw_retry_rect = false;
    while let Ok(msg) = frame_rx.try_recv() {
        if msg[0] == OP_STREAM_CTRL {
            if let StreamPacket::Ctrl(c) = StreamPacket::decode(&msg).unwrap() {
                if c.rect().is_some_and(|r| (r.y - 9.0).abs() < 0.01) {
                    saw_retry_rect = true;
                }
            }
        }
    }
    assert!(saw_retry_rect, "UpdateRect dropped on full channel must retry on next frame");

    // Saturate priority `frame_tx` AGAIN and remove the video node -> STREAM_CLOSE must NOT be lost!
    for _ in 0..4 { frame_tx.try_send(vec![0x34, b'y']).unwrap(); }
    session.active_streams.write().clear();
    let _ = sink.send_frame(&front, &back);
    assert_eq!(outbox.pending_close_count(), 1, "STREAM_CLOSE must spill into outbox close lane");

    // Run the real ws_writer_loop_with_streams: client must receive the 4 UI notices followed by STREAM_CLOSE!
    let (sink_tx, mut sink_rx) = tokio::sync::mpsc::unbounded_channel::<Message>();

    let handle = tokio::spawn(ws_writer_loop_with_streams(
        ChanSink(sink_tx),
        frame_rx,
        outbox.clone(),
        Duration::from_secs(30),
        "close_full",
    ));
    tokio::time::sleep(Duration::from_millis(50)).await;
    *session.web_frame_tx.write() = None;
    drop(frame_tx);
    let _ = tokio::time::timeout(Duration::from_secs(1), handle).await;

    let mut received = Vec::new();
    while let Ok(m) = sink_rx.try_recv() {
        received.push(m.into_data());
    }
    assert!(received.len() >= 5, "expected 4 notices + STREAM_CLOSE, got {}", received.len());
    let close_msg = received
        .iter()
        .find(|m| m.first() == Some(&OP_STREAM_CLOSE))
        .expect("STREAM_CLOSE must be delivered even when frame_tx was full");
    let StreamPacket::Close(c) = StreamPacket::decode(close_msg).unwrap() else { panic!() };
    assert_eq!(c.stream_id, open_id);
}

#[test]
fn ba_us1_08_jpeg_encode_runs_off_tokio_worker_thread_and_never_stalls_other_sessions() {
    // Single-threaded Tokio runtime: ANY blocking work on the async worker stalls all other tasks!
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    rt.block_on(async {
        let hub = Arc::new(StreamHub::new());
        let entered = Arc::new(AtomicBool::new(false));
        let key = StreamKey { path: PathBuf::from("slow_enc.mp4"), width: 32, height: 24, fps: 30 };
        let ob = Arc::new(StreamOutbox::new());
        let entered_c = Arc::clone(&entered);
        let sub = hub
            .subscribe_with_source(key, &ob, 1, 1024 * 1024, None, move || {
                Box::new(SlowRgbaSource {
                    seq: Arc::new(AtomicU64::new(0)),
                    rgba: solid_rgba(32, 24, 50, 100, 150),
                    delay: Duration::from_millis(250),
                    entered: entered_c,
                })
            })
            .unwrap();

        // Wait until the slow poll/encode has actually started running.
        let wait_start = Instant::now();
        while !entered.load(Ordering::SeqCst) && wait_start.elapsed() < Duration::from_secs(2) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(entered.load(Ordering::SeqCst), "producer pump must have entered poll_frame");

        // Another session's async task AND subscriber_count() (state mutex) must NOT stall behind the 250ms encode!
        let probe_start = Instant::now();
        let other_session = tokio::spawn(async {
            for _ in 0..3 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        assert_eq!(sub.producer().subscriber_count(), 1);
        other_session.await.unwrap();
        let elapsed = probe_start.elapsed();
        assert!(
            elapsed < Duration::from_millis(150),
            "other session stalled behind JPEG encode on Tokio worker: {elapsed:?}"
        );

        drop(sub);
    });
}

static FFMPEG_REGISTRY_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn ba_us1_09_resize_churn_and_corrupt_video_never_exhaust_max_video_players_or_leak_zombies() {
    let _guard = FFMPEG_REGISTRY_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !VideoPlayerRegistry::is_ffmpeg_available() {
        eprintln!("SKIP: ffmpeg not available on PATH");
        return;
    }
    VideoPlayerRegistry::get().cleanup();

    let clip = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../examples/assets/clip.mp4")
        .canonicalize()
        .unwrap();

    // 1. Churn through MAX_VIDEO_PLAYERS + 4 distinct sizes in rapid succession (< 1s).
    let hub = Arc::new(StreamHub::new());
    let ob = Arc::new(StreamOutbox::new());
    for step in 0..(MAX_VIDEO_PLAYERS + 4) {
        let w = 64 + (step as u32) * 8;
        let h = 48 + (step as u32) * 4;
        let key = StreamKey { path: clip.clone(), width: w, height: h, fps: 15 };
        let sub = hub.subscribe_manual(key, &ob, (step + 1) as u32, 512 * 1024, None, {
            let clip = clip.clone();
            move || Box::new(FfmpegVideoSource::new(clip, w, h, 15))
        })
        .expect("resize past MAX_VIDEO_PLAYERS must succeed once previous stream dropped");
        // Trigger spawn.
        let _ = sub.producer().pump_once();
        assert!(
            VideoPlayerRegistry::get().active_player_count() <= 1,
            "previous resize ffmpeg process must be reaped immediately on drop"
        );
        if step == MAX_VIDEO_PLAYERS + 3 {
            // Confirm final resized stream actually produces a valid JPEG frame!
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut got = false;
            while Instant::now() < deadline {
                sub.producer().pump_once();
                if let Some(Ok(pkt)) = ob.pop_next_wire_packet() {
                    if let Ok(StreamPacket::Data(d)) = StreamPacket::decode(&pkt) {
                        assert!(d.payload.starts_with(&[0xFF, 0xD8]));
                        got = true;
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(got, "12th resized stream must decode a valid JPEG frame");
        }
        drop(sub);
    }
    assert_eq!(VideoPlayerRegistry::get().active_player_count(), 0);

    // 2. Corrupt video file: ffmpeg exits immediately and is reaped (0 zombies, no respawn storm).
    let fx = Fx::new("corrupt");
    let corrupt = fx.root.join("app/assets/corrupt.mp4");
    std::fs::write(&corrupt, b"definitely-not-a-valid-mp4-container").unwrap();
    let key = StreamKey { path: corrupt.clone(), width: 64, height: 48, fps: 15 };
    let sub = hub
        .subscribe_manual(key, &ob, 99, 512 * 1024, None, move || {
            Box::new(FfmpegVideoSource::new(corrupt, 64, 48, 15))
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let _ = sub.producer().pump_once();
        if VideoPlayerRegistry::get().active_player_count() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(
        VideoPlayerRegistry::get().active_player_count(),
        0,
        "exited corrupt ffmpeg process must be reaped (no zombie squatting in MAX_VIDEO_PLAYERS)"
    );
    // Subsequent polls must NOT respawn ffmpeg in a tight loop.
    let _ = sub.producer().pump_once();
    assert_eq!(VideoPlayerRegistry::get().active_player_count(), 0);
    drop(sub);
    VideoPlayerRegistry::get().cleanup();
}

#[test]
fn ba_us1_10_toctou_swap_after_open_validated_file_and_dir_symlink_refused() {
    let _guard = FFMPEG_REGISTRY_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let fx = Fx::new("toctou");
    let app = fx.root.join("app");
    let outside = fx.root.join("outside");
    let outside_clip = outside.join("secret.mp4");
    std::fs::write(&outside_clip, b"SECRET").unwrap();

    // Intermediate directory symlink inside app_base pointing outside MUST be refused.
    #[cfg(unix)]
    {
        let link_dir = app.join("assets/escape_dir");
        std::os::unix::fs::symlink(&outside, &link_dir).unwrap();
        assert!(
            !validate_video_source_file(&app, &link_dir.join("secret.mp4"), 160, 120, 15),
            "intermediate directory symlink must be refused by open_plain_file_no_symlinks"
        );
    }

    // Zero-TOCTOU proof on Linux when ffmpeg is available:
    // Validate & open clip.mp4 ONCE, then swap clip.mp4 with a symlink to outside/secret.mp4
    // BEFORE ffmpeg even spawns — ffmpeg must still decode the original validated inode!
    #[cfg(target_os = "linux")]
    if VideoPlayerRegistry::is_ffmpeg_available() {
        VideoPlayerRegistry::get().cleanup();
        let src_clip = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/assets/clip.mp4");
        let target_clip = app.join("assets/race.mp4");
        std::fs::copy(&src_clip, &target_clip).unwrap();

        let validated_file = open_validated_video_source_file(&app, &target_clip, 160, 120, 15)
            .expect("valid clip must open");

        // Attacker swaps the file on disk with a symlink to outside/secret.mp4 BEFORE ffmpeg runs!
        std::fs::remove_file(&target_clip).unwrap();
        std::os::unix::fs::symlink(&outside_clip, &target_clip).unwrap();

        let hub = Arc::new(StreamHub::new());
        let ob = Arc::new(StreamOutbox::new());
        let key = StreamKey { path: target_clip.clone(), width: 160, height: 120, fps: 15 };
        let sub = hub
            .subscribe_manual(key, &ob, 1, 512 * 1024, None, move || {
                Box::new(FfmpegVideoSource::new_with_file(
                    target_clip,
                    validated_file,
                    160,
                    120,
                    15,
                ))
            })
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut got_jpeg = false;
        while Instant::now() < deadline {
            sub.producer().pump_once();
            if let Some(Ok(pkt)) = ob.pop_next_wire_packet() {
                if let Ok(StreamPacket::Data(d)) = StreamPacket::decode(&pkt) {
                    assert!(d.payload.starts_with(&[0xFF, 0xD8]));
                    got_jpeg = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            got_jpeg,
            "ffmpeg reading from validated fd must decode original inode even after path swap"
        );
        drop(sub);
        VideoPlayerRegistry::get().cleanup();
    }
}

#[test]
fn ba_us1_11_special_files_fifo_dev_newlines_and_protocols_rejected() {
    let fx = Fx::new("special");
    let app = fx.root.join("app");

    // /dev/null and /dev/zero must never pass.
    assert!(!validate_video_source_file(&app, Path::new("/dev/null"), 160, 120, 15));
    assert!(!validate_video_source_file(&app, Path::new("/dev/zero"), 160, 120, 15));

    // Hostile filenames with newlines, protocols, leading dash, traversal.
    for bad in [
        app.join("assets/evil\n.mp4"),
        app.join("assets/evil\r.mp4"),
        app.join("assets/concat:a.mp4|b.mp4"),
        app.join("assets/http:x.mp4"),
        app.join("assets/file:x.mp4"),
        app.join("assets/../outside/secret.mp4"),
    ] {
        // Create file on disk inside the temp fixture where OS allows it so we test the validator, not ENOENT.
        let _ = std::fs::write(&bad, b"MP4");
        assert!(
            !validate_video_source_file(&app, &bad, 160, 120, 15),
            "hostile path {bad:?} must be refused"
        );
    }
    // Relative leading-dash path (never written to workspace CWD).
    assert!(
        !validate_video_source_file(&app, Path::new("-re.mp4"), 160, 120, 15),
        "relative leading-dash path must be refused"
    );

    // UNIX FIFO (named pipe) with .mp4 extension MUST be refused immediately without blocking!
    #[cfg(unix)]
    {
        let fifo = app.join("assets/pipe.mp4");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo command failed");
        assert!(status.success(), "mkfifo failed");
        let start = Instant::now();
        assert!(
            !validate_video_source_file(&app, &fifo, 160, 120, 15),
            "FIFO must be rejected"
        );
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "FIFO validation must not block"
        );
    }
}

#[test]
fn ba_us1_14_old_bundle_fallback_renders_alt_text_in_both_cell_and_gui_modes() {
    let fx = Fx::new("old_bundle");
    let app = fx.root.join("app");
    std::fs::write(app.join("assets/clip.mp4"), b"MP4").unwrap();

    let page = r#"<screen style="width: 48; height: 10;"><video src="assets/clip.mp4" alt="Upgrade client" style="width: 32; height: 6;" /></screen>"#;
    let mut doc = oxiterm_renderer::parser::THTMLParser::parse(page).unwrap();
    let mut engine = oxiterm_renderer::LayoutEngine::new();
    engine.set_viewport_rows(10);
    let layout = engine.compute(&mut doc, 48, 0, None).unwrap();

    let mut prof = oxiterm_proto::style::TerminalProfile::default();
    prof.is_web = true;
    prof.stream_video_fallback = true;

    // 1. Cell mode
    let mut cell_buf = CellBuffer::new(48, 10);
    oxiterm_renderer::render::renderer::Renderer::render_node(
        &doc,
        &layout,
        &mut cell_buf,
        &prof,
        Some(&app),
        Some(&app),
        0,
    );
    let cell_text: String = cell_buf.cells.iter().map(|c| c.ch).collect();
    assert!(cell_text.contains("Upgrade client"), "cell fallback missing: {cell_text}");

    // 2. GUI DisplayList mode
    let mut gui_buf = CellBuffer::new(48, 10);
    let list = oxiterm_renderer::render::renderer::Renderer::render_frame_mode(
        &doc,
        &layout,
        &mut gui_buf,
        &prof,
        Some(&app),
        Some(&app),
        0,
        oxiterm_proto::style::RenderMode::Gui,
    );
    let grid_text: String = list
        .items
        .iter()
        .filter_map(|it| match it {
            oxiterm_renderer::render::display_list::DisplayItem::CellGrid { cells, .. } => {
                Some(cells.iter().map(|c| c.ch).collect::<String>())
            }
            _ => None,
        })
        .collect();
    assert!(
        grid_text.contains("Upgrade client"),
        "GUI DisplayList fallback missing: {grid_text}"
    );
}
