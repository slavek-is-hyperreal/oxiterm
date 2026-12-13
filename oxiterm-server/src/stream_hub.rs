//! Shared server-side stream hub (`StreamHub`) and per-connection bounded outbox (`StreamOutbox`).
//!
//! Stage U.Stream Part 1:
//! - One `ffmpeg` decode + one JPEG encode per `(canonical_path, width, height, fps)`, shared
//!   across all viewers (`Arc<Vec<u8>>`).
//! - Per-viewer bounded `StreamBackpressureQueue` (capacity 2 frames, 4 MiB ceiling): slow
//!   clients drop old frames and never grow unbounded server memory.
//! - Keyframe on demand (`STREAM_CTRL::RequestKey`) and credit flow control (`STREAM_CTRL::Credit`).
//! - Strict local-file validation (app-relative only, no symlinks/hard-links/FIFOs, extension
//!   allowlist, pixel and file-size caps). Cameras are out of scope in Part 1.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use oxiterm_proto::stream::{
    data_flags, encode_stream_data, QueuePushOutcome, StreamBackpressureQueue, StreamClose,
    StreamPacket, StreamWireError, HARD_MAX_PAYLOAD_BYTES, HARD_MAX_VIDEO_FPS,
    HARD_MAX_VIDEO_HEIGHT, HARD_MAX_VIDEO_WIDTH,
};
use oxiterm_renderer::render::cache::{
    capped_video_dims, encode_rgba_to_jpeg, ffmpeg_video_args, StreamPollState,
    VideoPlayerRegistry, MAX_VIDEO_PLAYERS,
};
use parking_lot::Mutex;
use tokio::sync::Notify;

/// Maximum frames held in a single viewer's stream outbox before oldest droppable frames drop.
pub const MAX_QUEUED_FRAMES_PER_STREAM: usize = 2;
/// Maximum queued payload bytes per stream in a single viewer's outbox (4 MiB).
pub const MAX_QUEUED_BYTES_PER_STREAM: usize = 4 * 1024 * 1024;
/// Maximum video source file size accepted for server-side `ffmpeg` streaming (256 MiB).
pub const MAX_STREAM_SOURCE_FILE_BYTES: u64 = 256 * 1024 * 1024;
/// Default JPEG quality used by the shared encoder.
pub const DEFAULT_JPEG_QUALITY: u8 = 75;
/// Maximum active shared video stream producers on the server at once.
pub const MAX_ACTIVE_PRODUCERS: usize = MAX_VIDEO_PLAYERS;
/// Minimum interval between client-triggered cached keyframe resends (`RequestKey` / `Resume`).
pub const MIN_KEYFRAME_RESEND_INTERVAL: Duration = Duration::from_millis(250);
/// Hard cap on accumulated flow-control credits per stream (`STREAM_CTRL::Credit`).
pub const MAX_STREAM_CREDITS: u32 = 1024;
/// Maximum pending `STREAM_CLOSE` packets buffered in a connection's `StreamOutbox`.
pub const MAX_PENDING_CLOSES: usize = 64;

/// Key identifying a single shared decode + encode pipeline.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StreamKey {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// One encoded JPEG frame shared across all subscribers via `Arc`.
#[derive(Debug, Clone)]
pub struct EncodedVideoFrame {
    pub seq: u32,
    pub ts_us: u64,
    pub jpeg: Arc<Vec<u8>>,
}

/// Abstract RGBA frame source so tests can inject deterministic frames without `ffmpeg`.
pub trait RawVideoSource: Send + 'static {
    /// Returns `Some((source_seq, rgba_arc))` when a frame is available.
    fn poll_frame(&mut self) -> Option<(u64, Arc<Vec<u8>>)>;
    /// Called immediately when the last subscriber disconnects so implementations holding
    /// external resources (e.g. an `ffmpeg` lease) can release them synchronously without
    /// waiting for an async pump task to observe shutdown on its next tick.
    fn stop(&mut self) {}
}

/// Production video source backed by `VideoPlayerRegistry` (`ffmpeg` child process).
///
/// Holds a refcounted lease on the `VideoPlayerRegistry` entry and releases it immediately on
/// `Drop` so window resizes and stream closes reap `ffmpeg` children without hitting
/// `MAX_VIDEO_PLAYERS` or leaving zombies. When constructed with a pre-opened validated `File`
/// (`new_with_file`), `ffmpeg` reads directly from that descriptor on Linux (zero TOCTOU).
pub struct FfmpegVideoSource {
    path: PathBuf,
    width: u32,
    height: u32,
    fps: u32,
    validated_file: Option<std::fs::File>,
    acquired: bool,
    ended: bool,
}

impl FfmpegVideoSource {
    pub fn new(path: PathBuf, width: u32, height: u32, fps: u32) -> Self {
        Self {
            path,
            width,
            height,
            fps,
            validated_file: None,
            acquired: false,
            ended: false,
        }
    }

    /// Creates a source backed by an already-opened, validated local video file descriptor.
    pub fn new_with_file(
        path: PathBuf,
        validated_file: std::fs::File,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Self {
        Self {
            path,
            width,
            height,
            fps,
            validated_file: Some(validated_file),
            acquired: false,
            ended: false,
        }
    }
}

impl RawVideoSource for FfmpegVideoSource {
    fn poll_frame(&mut self) -> Option<(u64, Arc<Vec<u8>>)> {
        if self.ended {
            return None;
        }
        let reg = VideoPlayerRegistry::get();
        if !self.acquired {
            if !reg.acquire_stream_player(
                &self.path,
                self.validated_file.take(),
                self.width,
                self.height,
                self.fps,
            ) {
                self.ended = true;
                return None;
            }
            self.acquired = true;
        }
        match reg.poll_stream_player(&self.path, self.width, self.height, self.fps) {
            StreamPollState::Frame(seq, buf) => Some((seq, buf)),
            StreamPollState::Pending => None,
            StreamPollState::Exited => {
                self.acquired = false;
                self.ended = true;
                None
            }
        }
    }

    fn stop(&mut self) {
        self.ended = true;
        if self.acquired {
            VideoPlayerRegistry::get().release_stream_player(
                &self.path,
                self.width,
                self.height,
                self.fps,
            );
            self.acquired = false;
        }
    }
}

impl Drop for FfmpegVideoSource {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Validates and opens a resolved local video file in a single race-free operation:
/// - must stay within `app_base` (`app_rel`, non-hidden, no control chars or `:`)
/// - extension and dimensions must pass `ffmpeg_video_args`
/// - opened component-by-component with `O_NOFOLLOW` (`open_plain_file_no_symlinks`), rejecting
///   intermediate and final symlinks, directories, FIFOs, `/dev` devices, multi-linked hard links,
///   and files larger than `256 MiB`.
///
/// Returning the opened `std::fs::File` lets the caller hand the validated descriptor directly to
/// `ffmpeg` on Linux (`/proc/self/fd/0`) without a path-reopen TOCTOU gap.
pub fn open_validated_video_source_file(
    app_base: &Path,
    resolved: &Path,
    width: u32,
    height: u32,
    fps: u32,
) -> Option<std::fs::File> {
    let rel = oxiterm_proto::pathsafe::app_rel(app_base, resolved)?;
    if rel.bytes().any(|b| b < 0x20 || b == 0x7f) || rel.contains(':') {
        return None;
    }
    if rel.split('/').any(|seg| seg.is_empty() || seg.starts_with('.')) {
        return None;
    }
    ffmpeg_video_args(resolved, width, height, fps)?;
    oxiterm_proto::pathsafe::open_plain_file_no_symlinks(
        app_base,
        resolved,
        MAX_STREAM_SOURCE_FILE_BYTES,
    )
    .ok()
}

/// Validates a resolved local video file against all Part 1 security and resource limits.
pub fn validate_video_source_file(
    app_base: &Path,
    resolved: &Path,
    width: u32,
    height: u32,
    fps: u32,
) -> bool {
    open_validated_video_source_file(app_base, resolved, width, height, fps).is_some()
}

/// Clamps requested `(pixel_w, pixel_h, fps)` to negotiated client and server hard ceilings.
pub fn clamp_stream_video_params(
    req_w: u32,
    req_h: u32,
    req_fps: u32,
    max_w: u32,
    max_h: u32,
    max_fps: u16,
) -> Option<(u32, u32, u32)> {
    let cap_w = max_w.min(HARD_MAX_VIDEO_WIDTH).max(1);
    let cap_h = max_h.min(HARD_MAX_VIDEO_HEIGHT).max(1);
    let mut w = req_w.max(2);
    let mut h = req_h.max(2);
    if w > cap_w || h > cap_h {
        let sx = f64::from(cap_w) / f64::from(w);
        let sy = f64::from(cap_h) / f64::from(h);
        let scale = sx.min(sy);
        w = ((f64::from(w) * scale) as u32).max(2);
        h = ((f64::from(h) * scale) as u32).max(2);
    }
    let (w, h) = capped_video_dims(w, h)?;
    // JPEG YUV420 / ffmpeg scale friendliness: keep dimensions >= 2.
    let w = w.max(2);
    let h = h.max(2);
    let fps = req_fps.clamp(1, u32::from(max_fps).min(u32::from(HARD_MAX_VIDEO_FPS)).max(1));
    Some((w, h, fps))
}

struct OutboxEntry {
    queue: StreamBackpressureQueue<Arc<EncodedVideoFrame>>,
    last_cached: Option<Arc<EncodedVideoFrame>>,
    max_payload_bytes: usize,
    paused: bool,
    credits_active: bool,
    last_key_resend: Option<Instant>,
}

#[derive(Default)]
struct OutboxInner {
    streams: HashMap<u32, OutboxEntry>,
    order: Vec<u32>,
    cursor: usize,
    pending_closes: VecDeque<StreamClose>,
}

/// Per-connection bounded outbox for `0x42 STREAM_DATA` frames.
///
/// Priority UI messages (`0x36`, `0x37`, `0x41`, `0x44`, `0xFF`) travel on `frame_rx`; video
/// frames stay in `StreamOutbox` so a slow client never starves UI updates or grows memory.
pub struct StreamOutbox {
    inner: Mutex<OutboxInner>,
    notify: Arc<Notify>,
}

impl Default for StreamOutbox {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamOutbox {
    /// Creates an empty per-connection stream outbox.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(OutboxInner::default()),
            notify: Arc::new(Notify::new()),
        }
    }

    /// Returns the wakeup notifier triggered whenever a frame or credit becomes ready.
    pub fn notifier(&self) -> Arc<Notify> {
        Arc::clone(&self.notify)
    }

    /// Registers a stream with bounded queue limits (and optional credit-based flow control).
    pub fn register_stream(
        &self,
        stream_id: u32,
        max_payload_bytes: usize,
        initial_credits: Option<u32>,
    ) {
        let mut inner = self.inner.lock();
        let mut queue = StreamBackpressureQueue::new(
            MAX_QUEUED_FRAMES_PER_STREAM,
            MAX_QUEUED_BYTES_PER_STREAM,
        );
        let credits_active = if let Some(c) = initial_credits {
            queue = queue.with_credits(c.min(MAX_STREAM_CREDITS));
            true
        } else {
            false
        };
        inner.streams.insert(
            stream_id,
            OutboxEntry {
                queue,
                last_cached: None,
                max_payload_bytes: max_payload_bytes.min(HARD_MAX_PAYLOAD_BYTES as usize).max(1),
                paused: false,
                credits_active,
                last_key_resend: None,
            },
        );
        if !inner.order.contains(&stream_id) {
            inner.order.push(stream_id);
        }
    }

    /// Returns `true` if `stream_id` is currently registered on this connection outbox.
    pub fn has_stream(&self, stream_id: u32) -> bool {
        self.inner.lock().streams.contains_key(&stream_id)
    }

    /// Removes a closed stream and frees its buffered frames immediately.
    pub fn unregister_stream(&self, stream_id: u32) {
        let mut inner = self.inner.lock();
        inner.streams.remove(&stream_id);
        inner.order.retain(|&id| id != stream_id);
        if inner.order.is_empty() {
            inner.cursor = 0;
        } else {
            inner.cursor %= inner.order.len();
        }
    }

    /// Enqueues a guaranteed `0x44 STREAM_CLOSE` packet for delivery by `ws_writer_loop_with_streams`
    /// when the priority `frame_tx` channel is full, and unregisters `close.stream_id` immediately so
    /// no further `STREAM_DATA` frames are emitted for the closed slot.
    pub fn enqueue_close(&self, close: StreamClose) {
        let mut inner = self.inner.lock();
        let sid = close.stream_id;
        inner.streams.remove(&sid);
        inner.order.retain(|&id| id != sid);
        if inner.order.is_empty() {
            inner.cursor = 0;
        } else {
            inner.cursor %= inner.order.len();
        }
        if !inner.pending_closes.iter().any(|c| c.stream_id == sid) {
            if inner.pending_closes.len() >= MAX_PENDING_CLOSES {
                inner.pending_closes.pop_front();
            }
            inner.pending_closes.push_back(close);
        }
        self.notify.notify_one();
    }

    /// Pops and encodes the next pending `0x44 STREAM_CLOSE` packet (drained by the writer loop
    /// after `frame_rx` and before any `0x42 STREAM_DATA` frames).
    pub fn pop_next_close_packet(&self) -> Option<Result<Vec<u8>, StreamWireError>> {
        let close = self.inner.lock().pending_closes.pop_front()?;
        Some(StreamPacket::Close(close).encode())
    }

    /// Number of queued reliable `STREAM_CLOSE` packets waiting to drain.
    pub fn pending_close_count(&self) -> usize {
        self.inner.lock().pending_closes.len()
    }

    /// Clears all streams (e.g. on connection takeover/epoch change).
    pub fn clear(&self) {
        let mut inner = self.inner.lock();
        inner.streams.clear();
        inner.order.clear();
        inner.cursor = 0;
        inner.pending_closes.clear();
    }

    /// Pushes a shared encoded frame into `stream_id`'s bounded queue.
    pub fn push_frame(&self, stream_id: u32, frame: Arc<EncodedVideoFrame>) -> QueuePushOutcome {
        let mut inner = self.inner.lock();
        let Some(entry) = inner.streams.get_mut(&stream_id) else {
            return QueuePushOutcome::DroppedIncoming;
        };
        let len = frame.jpeg.len();
        if len > entry.max_payload_bytes {
            entry.queue.request_key();
            return QueuePushOutcome::DroppedIncoming;
        }
        entry.last_cached = Some(Arc::clone(&frame));
        if entry.paused {
            return QueuePushOutcome::DroppedIncoming;
        }
        let outcome = entry.queue.push(len, true, true, frame);
        self.notify.notify_one();
        outcome
    }

    /// Handles `STREAM_CTRL::RequestKey`: arms keyframe demand and re-enqueues the latest cached
    /// keyframe when the queue is empty, rate-limited to [`MIN_KEYFRAME_RESEND_INTERVAL`] per
    /// stream so a hostile client cannot amplify 7-byte control packets into multi-megabyte bursts.
    pub fn request_key(&self, stream_id: u32) {
        self.request_key_at(stream_id, Instant::now());
    }

    /// Deterministic-clock variant of [`Self::request_key`] (also used by rate-limit tests).
    pub fn request_key_at(&self, stream_id: u32, now: Instant) {
        let mut inner = self.inner.lock();
        let Some(entry) = inner.streams.get_mut(&stream_id) else {
            return;
        };
        entry.queue.request_key();
        let within_cooldown = entry
            .last_key_resend
            .is_some_and(|prev| now.saturating_duration_since(prev) < MIN_KEYFRAME_RESEND_INTERVAL);
        if !within_cooldown && entry.queue.is_empty() && !entry.paused {
            if let Some(ref cached) = entry.last_cached {
                let len = cached.jpeg.len();
                if len <= entry.max_payload_bytes {
                    entry.queue.push(len, true, true, Arc::clone(cached));
                    entry.last_key_resend = Some(now);
                    self.notify.notify_one();
                }
            }
        }
    }

    /// Handles `STREAM_CTRL::Credit`: activates or tops up send credits for `stream_id`,
    /// preserving queued frames and counters and clamping accumulated credits to [`MAX_STREAM_CREDITS`].
    pub fn grant_credits(&self, stream_id: u32, credits: u32) {
        let mut inner = self.inner.lock();
        let Some(entry) = inner.streams.get_mut(&stream_id) else {
            return;
        };
        if !entry.credits_active {
            entry.queue.enable_credits(credits, MAX_STREAM_CREDITS);
            entry.credits_active = true;
            if credits > 0 && entry.queue.is_empty() && !entry.paused {
                if let Some(ref cached) = entry.last_cached {
                    if cached.jpeg.len() <= entry.max_payload_bytes {
                        entry.queue.push(cached.jpeg.len(), true, true, Arc::clone(cached));
                    }
                }
            }
        } else {
            entry.queue.grant_credits_capped(credits, MAX_STREAM_CREDITS);
        }
        if credits > 0 {
            self.notify.notify_one();
        }
    }

    /// Handles `STREAM_CTRL::Pause` / `Resume` (rate-limiting cached-keyframe re-enqueues on resume).
    pub fn set_paused(&self, stream_id: u32, paused: bool) {
        self.set_paused_at(stream_id, paused, Instant::now());
    }

    /// Deterministic-clock variant of [`Self::set_paused`].
    pub fn set_paused_at(&self, stream_id: u32, paused: bool, now: Instant) {
        let mut inner = self.inner.lock();
        let Some(entry) = inner.streams.get_mut(&stream_id) else {
            return;
        };
        entry.paused = paused;
        if !paused {
            entry.queue.request_key();
            let within_cooldown = entry
                .last_key_resend
                .is_some_and(|prev| now.saturating_duration_since(prev) < MIN_KEYFRAME_RESEND_INTERVAL);
            if !within_cooldown && entry.queue.is_empty() {
                if let Some(ref cached) = entry.last_cached {
                    if cached.jpeg.len() <= entry.max_payload_bytes {
                        entry.queue.push(cached.jpeg.len(), true, true, Arc::clone(cached));
                        entry.last_key_resend = Some(now);
                    }
                }
            }
            self.notify.notify_one();
        }
    }

    /// Returns current flow-control credit balance for `stream_id` (`None` if unregistered).
    pub fn credits(&self, stream_id: u32) -> Option<Option<u32>> {
        self.inner.lock().streams.get(&stream_id).map(|e| e.queue.credits())
    }

    /// Pops and wire-encodes the next ready `0x42 STREAM_DATA` packet across active streams.
    pub fn pop_next_wire_packet(&self) -> Option<Result<Vec<u8>, StreamWireError>> {
        let mut inner = self.inner.lock();
        let n = inner.order.len();
        if n == 0 {
            return None;
        }
        for step in 0..n {
            let idx = (inner.cursor + step) % n;
            let stream_id = inner.order[idx];
            if let Some(entry) = inner.streams.get_mut(&stream_id) {
                if entry.paused {
                    continue;
                }
                if let Some(frame) = entry.queue.pop_ready() {
                    inner.cursor = (idx + 1) % n;
                    let flags = data_flags::KEY | data_flags::END_OF_UNIT | data_flags::DROPPABLE;
                    return Some(encode_stream_data(
                        stream_id,
                        frame.seq,
                        frame.ts_us,
                        flags,
                        &frame.jpeg,
                    ));
                }
            }
        }
        None
    }

    /// Returns `(queued_len, queued_bytes, dropped_frames, sent_frames, needs_keyframe)` for `stream_id`.
    pub fn stats(&self, stream_id: u32) -> Option<(usize, usize, u64, u64, bool)> {
        let inner = self.inner.lock();
        inner.streams.get(&stream_id).map(|e| {
            (
                e.queue.len(),
                e.queue.queued_bytes(),
                e.queue.dropped_frames(),
                e.queue.sent_frames(),
                e.queue.needs_keyframe(),
            )
        })
    }
}

struct Subscriber {
    id: u64,
    stream_id: u32,
    outbox: Weak<StreamOutbox>,
    max_payload_bytes: usize,
    last_sent_seq: u32,
}

struct ProducerState {
    last_source_seq: Option<u64>,
    next_unit_seq: u32,
    start: Instant,
    last_encoded: Option<Arc<EncodedVideoFrame>>,
    subscribers: Vec<Subscriber>,
}

enum EncodeStepResult {
    NoChange,
    Encoded { src_seq: u64, jpeg: Vec<u8> },
    EncodeFailed { src_seq: u64 },
}

/// Shared decode + single-encode producer for one `(path, width, height, fps)` key.
///
/// The video source and JPEG encoder run strictly OUTSIDE `state` mutex (and inside
/// `tokio::task::spawn_blocking` when pumped by the async hub task), so slow encoding never
/// blocks Tokio worker threads or other sessions' `subscribe`/`drop` operations.
pub struct SharedProducer {
    key: StreamKey,
    encode_count: AtomicU64,
    stopped: AtomicBool,
    source: Arc<Mutex<Box<dyn RawVideoSource>>>,
    state: Mutex<ProducerState>,
}

impl SharedProducer {
    fn new(key: StreamKey, source: Box<dyn RawVideoSource>) -> Self {
        Self {
            key,
            encode_count: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
            source: Arc::new(Mutex::new(source)),
            state: Mutex::new(ProducerState {
                last_source_seq: None,
                next_unit_seq: 1,
                start: Instant::now(),
                last_encoded: None,
                subscribers: Vec::new(),
            }),
        }
    }

    /// Total JPEG encodes performed by this shared producer (must be 1 per changed frame across N viewers).
    pub fn encode_count(&self) -> u64 {
        self.encode_count.load(Ordering::Relaxed)
    }

    /// Number of currently live subscribers attached to this producer.
    pub fn subscriber_count(&self) -> usize {
        let mut st = self.state.lock();
        st.subscribers.retain(|s| {
            s.outbox.upgrade().is_some_and(|ob| ob.has_stream(s.stream_id))
        });
        st.subscribers.len()
    }

    /// Snapshot state under a brief lock before polling/encoding off-lock.
    fn prepare_poll(&self) -> Option<(Option<u64>, bool, usize)> {
        if self.stopped.load(Ordering::Acquire) {
            return None;
        }
        let mut st = self.state.lock();
        st.subscribers.retain(|s| {
            s.outbox.upgrade().is_some_and(|ob| ob.has_stream(s.stream_id))
        });
        if st.subscribers.is_empty() {
            return None;
        }
        // Use the MAX subscriber payload cap (clamped to HARD_MAX_PAYLOAD_BYTES) so one hostile or
        // constrained subscriber announcing a tiny payload cap can never black out or degrade
        // other viewers sharing this producer. Each outbox enforces its own cap independently.
        let target_cap = st
            .subscribers
            .iter()
            .map(|s| s.max_payload_bytes)
            .max()
            .unwrap_or(HARD_MAX_PAYLOAD_BYTES as usize)
            .min(HARD_MAX_PAYLOAD_BYTES as usize);
        Some((st.last_source_seq, st.last_encoded.is_some(), target_cap))
    }

    /// Polls `source` and encodes JPEG with NO `state` mutex held.
    fn poll_and_encode_off_lock(
        source: &Mutex<Box<dyn RawVideoSource>>,
        width: u32,
        height: u32,
        last_source_seq: Option<u64>,
        has_encoded: bool,
        target_cap: usize,
    ) -> EncodeStepResult {
        let polled = {
            let mut src = source.lock();
            src.poll_frame()
        };
        let Some((src_seq, rgba)) = polled else {
            return EncodeStepResult::NoChange;
        };
        if last_source_seq == Some(src_seq) && has_encoded {
            return EncodeStepResult::NoChange;
        }
        for q in [DEFAULT_JPEG_QUALITY, 50, 35] {
            if let Some(jpeg) = encode_rgba_to_jpeg(&rgba, width, height, q) {
                if jpeg.len() <= target_cap {
                    return EncodeStepResult::Encoded { src_seq, jpeg };
                }
            }
        }
        EncodeStepResult::EncodeFailed { src_seq }
    }

    /// Publishes an encoded frame and fans out its `Arc` to every live subscriber under a brief lock.
    fn publish_and_fanout(&self, res: EncodeStepResult) -> bool {
        if self.stopped.load(Ordering::Acquire) {
            return false;
        }
        let mut st = self.state.lock();
        st.subscribers.retain(|s| {
            s.outbox.upgrade().is_some_and(|ob| ob.has_stream(s.stream_id))
        });
        if st.subscribers.is_empty() {
            return false;
        }
        match res {
            EncodeStepResult::NoChange => {}
            EncodeStepResult::Encoded { src_seq, jpeg } => {
                self.encode_count.fetch_add(1, Ordering::Relaxed);
                let seq = st.next_unit_seq;
                st.next_unit_seq = st.next_unit_seq.wrapping_add(1).max(1);
                let ts_us = st.start.elapsed().as_micros() as u64;
                st.last_source_seq = Some(src_seq);
                st.last_encoded = Some(Arc::new(EncodedVideoFrame {
                    seq,
                    ts_us,
                    jpeg: Arc::new(jpeg),
                }));
            }
            EncodeStepResult::EncodeFailed { src_seq } => {
                st.last_source_seq = Some(src_seq);
            }
        }

        let Some(frame) = st.last_encoded.clone() else {
            return true;
        };
        for sub in &mut st.subscribers {
            if sub.last_sent_seq == frame.seq {
                continue;
            }
            if let Some(ob) = sub.outbox.upgrade() {
                ob.push_frame(sub.stream_id, Arc::clone(&frame));
                sub.last_sent_seq = frame.seq;
            }
        }
        true
    }

    /// Polls the source once; if a new frame arrived, encodes JPEG **once** (outside `state` lock)
    /// and fans out the resulting `Arc<EncodedVideoFrame>` to every subscriber. Returns `false`
    /// when no subscribers remain.
    pub fn pump_once(&self) -> bool {
        let Some((last_src_seq, has_encoded, target_cap)) = self.prepare_poll() else {
            return false;
        };
        let res = Self::poll_and_encode_off_lock(
            &self.source,
            self.key.width,
            self.key.height,
            last_src_seq,
            has_encoded,
            target_cap,
        );
        self.publish_and_fanout(res)
    }

    /// Async pump step used by the hub's Tokio task: offloads `poll_frame` and JPEG encoding onto
    /// Tokio's blocking thread pool (`spawn_blocking`) so async worker threads never stall.
    pub async fn pump_once_async(self: &Arc<Self>) -> bool {
        let Some((last_src_seq, has_encoded, target_cap)) = self.prepare_poll() else {
            return false;
        };
        let source = Arc::clone(&self.source);
        let width = self.key.width;
        let height = self.key.height;
        let Ok(res) = tokio::task::spawn_blocking(move || {
            Self::poll_and_encode_off_lock(
                &source,
                width,
                height,
                last_src_seq,
                has_encoded,
                target_cap,
            )
        })
        .await
        else {
            return false;
        };
        self.publish_and_fanout(res)
    }
}

/// RAII handle keeping a subscription alive; dropping unsubscribes and tears down idle producers.
pub struct StreamSubscription {
    hub: Arc<StreamHub>,
    key: StreamKey,
    sub_id: u64,
    stream_id: u32,
    outbox: Weak<StreamOutbox>,
    producer: Arc<SharedProducer>,
}

impl StreamSubscription {
    /// Returns the underlying shared producer (primarily for assertions on encode counts).
    pub fn producer(&self) -> &Arc<SharedProducer> {
        &self.producer
    }
}

impl Drop for StreamSubscription {
    fn drop(&mut self) {
        if let Some(ob) = self.outbox.upgrade() {
            ob.unregister_stream(self.stream_id);
        }
        let empty = {
            let mut map = self.hub.producers.lock();
            let mut st = self.producer.state.lock();
            st.subscribers.retain(|s| {
                s.id != self.sub_id
                    && s.outbox.upgrade().is_some_and(|ob| ob.has_stream(s.stream_id))
            });
            let is_empty = st.subscribers.is_empty();
            if is_empty {
                self.producer.stopped.store(true, Ordering::Release);
                if let Some(cur) = map.get(&self.key) {
                    if Arc::ptr_eq(cur, &self.producer) {
                        map.remove(&self.key);
                    }
                }
            }
            is_empty
        };
        if empty {
            if let Some(mut src) = self.producer.source.try_lock() {
                src.stop();
            }
        }
    }
}

/// Registry sharing one decode+encode [`SharedProducer`] per `(path, width, height, fps)`.
pub struct StreamHub {
    producers: Mutex<HashMap<StreamKey, Arc<SharedProducer>>>,
    next_sub_id: AtomicU64,
}

impl Default for StreamHub {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamHub {
    /// Creates an isolated `StreamHub` (used in tests and as the global singleton).
    pub fn new() -> Self {
        Self {
            producers: Mutex::new(HashMap::new()),
            next_sub_id: AtomicU64::new(1),
        }
    }

    /// Global singleton hub used by `WsFrameSink` in production.
    pub fn global() -> &'static Arc<Self> {
        static INSTANCE: OnceLock<Arc<StreamHub>> = OnceLock::new();
        INSTANCE.get_or_init(|| Arc::new(Self::new()))
    }

    /// Subscribes `outbox` to an `ffmpeg`-backed video file stream.
    pub fn subscribe(
        self: &Arc<Self>,
        key: StreamKey,
        outbox: &Arc<StreamOutbox>,
        stream_id: u32,
        max_payload_bytes: usize,
        initial_credits: Option<u32>,
    ) -> Option<StreamSubscription> {
        let p = key.path.clone();
        let (w, h, f) = (key.width, key.height, key.fps);
        self.subscribe_with_source(key, outbox, stream_id, max_payload_bytes, initial_credits, move || {
            Box::new(FfmpegVideoSource::new(p.clone(), w, h, f))
        })
    }

    /// Subscribes `outbox` to an `ffmpeg`-backed video stream using an already-opened, validated
    /// `std::fs::File` descriptor (closes the check-then-open TOCTOU gap on Linux).
    pub fn subscribe_with_file(
        self: &Arc<Self>,
        key: StreamKey,
        validated_file: std::fs::File,
        outbox: &Arc<StreamOutbox>,
        stream_id: u32,
        max_payload_bytes: usize,
        initial_credits: Option<u32>,
    ) -> Option<StreamSubscription> {
        let p = key.path.clone();
        let (w, h, f) = (key.width, key.height, key.fps);
        self.subscribe_with_source(key, outbox, stream_id, max_payload_bytes, initial_credits, move || {
            Box::new(FfmpegVideoSource::new_with_file(p, validated_file, w, h, f))
        })
    }

    /// Subscribes `outbox` to a shared producer created via `source_factory` if not yet active.
    ///
    /// When `spawn_pump` is `true` and a Tokio runtime is active, spawns a periodic async pump
    /// loop at `key.fps` that stops automatically when the last subscriber drops.
    pub fn subscribe_with_source<F>(
        self: &Arc<Self>,
        key: StreamKey,
        outbox: &Arc<StreamOutbox>,
        stream_id: u32,
        max_payload_bytes: usize,
        initial_credits: Option<u32>,
        source_factory: F,
    ) -> Option<StreamSubscription>
    where
        F: FnOnce() -> Box<dyn RawVideoSource>,
    {
        self.subscribe_inner(key, outbox, stream_id, max_payload_bytes, initial_credits, true, source_factory)
    }

    /// Same as [`Self::subscribe_with_source`], without spawning a background task (for deterministic tests).
    pub fn subscribe_manual<F>(
        self: &Arc<Self>,
        key: StreamKey,
        outbox: &Arc<StreamOutbox>,
        stream_id: u32,
        max_payload_bytes: usize,
        initial_credits: Option<u32>,
        source_factory: F,
    ) -> Option<StreamSubscription>
    where
        F: FnOnce() -> Box<dyn RawVideoSource>,
    {
        self.subscribe_inner(key, outbox, stream_id, max_payload_bytes, initial_credits, false, source_factory)
    }

    fn subscribe_inner<F>(
        self: &Arc<Self>,
        key: StreamKey,
        outbox: &Arc<StreamOutbox>,
        stream_id: u32,
        max_payload_bytes: usize,
        initial_credits: Option<u32>,
        spawn_pump: bool,
        source_factory: F,
    ) -> Option<StreamSubscription>
    where
        F: FnOnce() -> Box<dyn RawVideoSource>,
    {
        let sub_id = self.next_sub_id.fetch_add(1, Ordering::Relaxed);
        let mut idle_sources = Vec::new();
        let (producer, newly_created) = {
            let mut map = self.producers.lock();
            map.retain(|_, p| !p.stopped.load(Ordering::Acquire));
            if !map.contains_key(&key) && map.len() >= MAX_ACTIVE_PRODUCERS {
                map.retain(|_, p| {
                    if p.subscriber_count() == 0 {
                        p.stopped.store(true, Ordering::Release);
                        idle_sources.push(Arc::clone(&p.source));
                        false
                    } else {
                        true
                    }
                });
            }
            let (producer, newly_created) = if let Some(existing) = map.get(&key) {
                (Arc::clone(existing), false)
            } else {
                if map.len() >= MAX_ACTIVE_PRODUCERS {
                    tracing::warn!("stream_hub: {} active producers (cap {}); refusing {:?}", map.len(), MAX_ACTIVE_PRODUCERS, key.path);
                    return None;
                }
                let p = Arc::new(SharedProducer::new(key.clone(), source_factory()));
                map.insert(key.clone(), Arc::clone(&p));
                (p, true)
            };
            outbox.register_stream(stream_id, max_payload_bytes, initial_credits);
            {
                let mut st = producer.state.lock();
                let mut last_sent_seq = 0;
                if let Some(ref cached) = st.last_encoded {
                    outbox.push_frame(stream_id, Arc::clone(cached));
                    last_sent_seq = cached.seq;
                }
                st.subscribers.push(Subscriber {
                    id: sub_id,
                    stream_id,
                    outbox: Arc::downgrade(outbox),
                    max_payload_bytes,
                    last_sent_seq,
                });
            }
            (producer, newly_created)
        };
        for src in idle_sources {
            if let Some(mut guard) = src.try_lock() {
                guard.stop();
            }
        }

        if newly_created && spawn_pump {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                let prod = Arc::clone(&producer);
                let hub = Arc::clone(self);
                let k = key.clone();
                let interval_ms = (1000 / u64::from(key.fps.clamp(1, 60))).max(16);
                handle.spawn(async move {
                    let mut tick = tokio::time::interval(Duration::from_millis(interval_ms));
                    loop {
                        tick.tick().await;
                        if !prod.pump_once_async().await {
                            let mut map = hub.producers.lock();
                            if prod.stopped.load(Ordering::Acquire) || prod.subscriber_count() == 0 {
                                prod.stopped.store(true, Ordering::Release);
                                if let Some(cur) = map.get(&k) {
                                    if Arc::ptr_eq(cur, &prod) {
                                        map.remove(&k);
                                    }
                                }
                                break;
                            }
                        }
                    }
                    let src = Arc::clone(&prod.source);
                    let _ = tokio::task::spawn_blocking(move || {
                        src.lock().stop();
                    })
                    .await;
                });
            }
        }

        Some(StreamSubscription {
            hub: Arc::clone(self),
            key,
            sub_id,
            stream_id,
            outbox: Arc::downgrade(outbox),
            producer,
        })
    }

    /// Number of currently active shared producers in the hub.
    pub fn active_producer_count(&self) -> usize {
        self.producers.lock().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestSource {
        seq: Arc<AtomicU64>,
        rgba: Arc<Vec<u8>>,
    }

    impl RawVideoSource for TestSource {
        fn poll_frame(&mut self) -> Option<(u64, Arc<Vec<u8>>)> {
            Some((self.seq.load(Ordering::Relaxed), Arc::clone(&self.rgba)))
        }
    }

    fn test_rgba(w: u32, h: u32, fill: u8) -> Arc<Vec<u8>> {
        let mut v = vec![fill; (w * h * 4) as usize];
        for px in v.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Arc::new(v)
    }

    #[test]
    fn two_viewers_share_one_encode_and_one_producer() {
        let hub = Arc::new(StreamHub::new());
        let seq = Arc::new(AtomicU64::new(1));
        let rgba = test_rgba(32, 24, 120);
        let key = StreamKey {
            path: PathBuf::from("clip.mp4"),
            width: 32,
            height: 24,
            fps: 24,
        };

        let ob1 = Arc::new(StreamOutbox::new());
        let ob2 = Arc::new(StreamOutbox::new());

        let s1 = {
            let seq_c = Arc::clone(&seq);
            let rgba_c = Arc::clone(&rgba);
            hub.subscribe_manual(key.clone(), &ob1, 1, 1024 * 1024, None, move || {
                Box::new(TestSource { seq: seq_c, rgba: rgba_c })
            })
            .unwrap()
        };
        let s2 = hub
            .subscribe_manual(key.clone(), &ob2, 2, 1024 * 1024, None, || {
                panic!("second viewer must reuse the existing producer, not spawn a new one")
            })
            .unwrap();

        assert_eq!(hub.active_producer_count(), 1);
        assert!(Arc::ptr_eq(s1.producer(), s2.producer()));

        // Pump 3 distinct source frames: total encodes must equal 3 (1 per frame, NOT 6).
        for f in 1..=3u64 {
            seq.store(f, Ordering::Relaxed);
            assert!(s1.producer().pump_once());
            assert_eq!(s1.producer().encode_count(), f);
            let p1 = ob1.pop_next_wire_packet().unwrap().unwrap();
            let p2 = ob2.pop_next_wire_packet().unwrap().unwrap();
            assert_eq!(p1[0], oxiterm_proto::stream::OP_STREAM_DATA);
            assert_eq!(p2[0], oxiterm_proto::stream::OP_STREAM_DATA);
            // Payload bytes are identical (same shared JPEG).
            assert_eq!(&p1[22..], &p2[22..]);
        }

        // Calling pump_once again with unchanged source seq does zero extra encodes.
        assert!(s1.producer().pump_once());
        assert_eq!(s1.producer().encode_count(), 3);

        // Dropping both subscriptions removes the producer cleanly.
        drop(s1);
        assert_eq!(hub.active_producer_count(), 1);
        drop(s2);
        assert_eq!(hub.active_producer_count(), 0);
    }

    #[test]
    fn slow_viewer_backpressure_keeps_constant_memory_while_fast_viewer_gets_all_frames() {
        let hub = Arc::new(StreamHub::new());
        let seq = Arc::new(AtomicU64::new(1));
        let rgba = test_rgba(32, 24, 90);
        let key = StreamKey {
            path: PathBuf::from("slow.mp4"),
            width: 32,
            height: 24,
            fps: 30,
        };

        let fast_ob = Arc::new(StreamOutbox::new());
        let slow_ob = Arc::new(StreamOutbox::new());

        let s_fast = {
            let seq_c = Arc::clone(&seq);
            let rgba_c = Arc::clone(&rgba);
            hub.subscribe_manual(key.clone(), &fast_ob, 10, 1024 * 1024, None, move || {
                Box::new(TestSource { seq: seq_c, rgba: rgba_c })
            })
            .unwrap()
        };
        let s_slow = hub
            .subscribe_manual(key.clone(), &slow_ob, 20, 1024 * 1024, None, || {
                unreachable!()
            })
            .unwrap();

        let mut fast_received = 0u64;
        for f in 1..=200u64 {
            seq.store(f, Ordering::Relaxed);
            s_fast.producer().pump_once();
            if fast_ob.pop_next_wire_packet().is_some() {
                fast_received += 1;
            }
            // slow_ob NEVER reads during the burst: queued len/bytes must remain bounded!
            let (q_len, q_bytes, _, _, _) = slow_ob.stats(20).unwrap();
            assert!(q_len <= MAX_QUEUED_FRAMES_PER_STREAM);
            assert!(q_bytes <= MAX_QUEUED_BYTES_PER_STREAM);
        }
        assert_eq!(fast_received, 200);
        let (q_len, _, dropped, _, needs_key) = slow_ob.stats(20).unwrap();
        assert_eq!(q_len, MAX_QUEUED_FRAMES_PER_STREAM);
        assert_eq!(dropped, 200 - MAX_QUEUED_FRAMES_PER_STREAM as u64);
        assert!(needs_key);

        // Fast viewer can still ask for RequestKey and receive the latest cached frame with 0 encodes.
        let encodes_before = s_fast.producer().encode_count();
        fast_ob.request_key(10);
        assert!(fast_ob.pop_next_wire_packet().is_some());
        assert_eq!(s_fast.producer().encode_count(), encodes_before);

        drop(s_fast);
        drop(s_slow);
    }

    #[test]
    fn optional_ffmpeg_integration_with_clip_mp4() {
        if !VideoPlayerRegistry::is_ffmpeg_available() {
            eprintln!("SKIP: ffmpeg not available on PATH");
            return;
        }
        let clip = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../examples/assets/clip.mp4")
            .canonicalize()
            .unwrap();
        let app_base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../examples")
            .canonicalize()
            .unwrap();
        assert!(validate_video_source_file(&app_base, &clip, 160, 120, 15));

        let hub = Arc::new(StreamHub::new());
        let ob = Arc::new(StreamOutbox::new());
        let key = StreamKey { path: clip, width: 160, height: 120, fps: 15 };
        let sub = hub.subscribe_manual(key, &ob, 1, 1024 * 1024, None, || {
            Box::new(FfmpegVideoSource::new(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../examples/assets/clip.mp4")
                    .canonicalize()
                    .unwrap(),
                160,
                120,
                15,
            ))
        }).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut got = None;
        while Instant::now() < deadline {
            sub.producer().pump_once();
            if let Some(pkt) = ob.pop_next_wire_packet() {
                got = Some(pkt.unwrap());
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let pkt = got.expect("ffmpeg must produce at least one JPEG stream packet");
        let decoded = oxiterm_proto::stream::StreamPacket::decode(&pkt).unwrap();
        let oxiterm_proto::stream::StreamPacket::Data(d) = decoded else { panic!() };
        assert!(d.payload.starts_with(&[0xFF, 0xD8]));
        drop(sub);
        VideoPlayerRegistry::get().cleanup();
    }
}
