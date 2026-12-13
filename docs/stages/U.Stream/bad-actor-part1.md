# BAD ACTOR Review — OxiUI Stage U.Stream Part 1 ("One frame pipe")

Scope: adversarial security and reliability review of commit `b5f079f` (`gemini-ustream1`) covering the Stream Media Packet (SMP) protocol (`0x40`–`0x44`), `FragmentReassembler`, `StreamBackpressureQueue`, server-side `StreamHub` / `StreamOutbox` / `WsFrameSink` / `VideoPlayerRegistry`, browser canvas painter (`oxiterm-web`), and JS WebSocket bridge (`oxiterm-server/assets/index.html`).

Attack model:
- Hostile WebSocket client sending arbitrary binary frames (`0x40`–`0x44`), floods, contradictory TLVs, extreme floats, tiny/overflowing limits, and cross-session stream IDs.
- Hostile application/page supplying crafted `<video src="...">` paths (traversal, symlinks, intermediate directory symlinks, hard links, FIFOs, `/dev/*`, newlines, leading `-`, `ffmpeg` protocols, TOCTOU swaps) and adversarial layouts (overlapping windows, sibling `CellGrid`s, huge/disjoint clips).
- Slow or stalled WebSocket readers saturating priority `frame_tx` and video `StreamOutbox`.

Every finding below was reproduced with a failing test before the fix and verified green after the fix (JS harness changes in `stream_web_node.mjs` could not be executed directly in this environment because `node` is blocked by sandbox policy; Rust protocol, renderer, web paint-plan, and server integration suites including live `ffmpeg` tests all ran and passed).

---

## Summary Table

| ID | Severity | Area | Title | Status |
|---|---|---|---|---|
| BA-US1-01 | P2 | Proto / JS / Web | Unbounded `StreamRect` coordinates allow `f32::MAX` / `1e38` (`x + w = Inf`) | Fixed |
| BA-US1-02 | P2 | Proto / JS | Contradictory fields and permissive JS TLV/opcode parsing in `0x40`–`0x44` | Fixed |
| BA-US1-03 | P1 | Proto | `FragmentReassembler` empty/micro-fragment flood, heap retention, cross-stream splicing | Fixed |
| BA-US1-04 | P1 | Server / Proto | Cross-client video blackout and 3x encode amplification via `min_cap` in `SharedProducer` | Fixed |
| BA-US1-05 | P1 | Server | `RequestKey` / `Pause`+`Resume` amplification flood, credit cap/stat wipe, `STREAM_CAPS` churn, unpruned client `STREAM_CLOSE` | Fixed |
| BA-US1-06 | P1 | Proto | `StreamBackpressureQueue::push` violates frame/byte bounds for `droppable == false` | Fixed |
| BA-US1-07 | P1 | Server | Full priority channel (`frame_tx`) silently drops `STREAM_CLOSE` (dead client slot) and `UpdateRect` | Fixed |
| BA-US1-08 | P1 | Server | JPEG encoding runs synchronously on Tokio async worker thread under producer mutex | Fixed |
| BA-US1-09 | P1 | Server / Renderer | Resize churn exhausts `MAX_VIDEO_PLAYERS` (5s orphan TTL) and exited `ffmpeg` children remain zombies | Fixed |
| BA-US1-10 | P1 | Server / Renderer | TOCTOU gap between file validation and `ffmpeg` path reopen + intermediate directory symlink bypass | Fixed |
| BA-US1-11 | P2 | Proto / Renderer / Server | Newlines/control chars, leading `-`, `..`, protocols (`concat:`, `http:`, `file:`), FIFOs, `/dev/*` | Fixed |
| BA-US1-12 | P2 | Web Client | `plan_with_streams` swallows unrelated sibling `CellGrid` and lacks clip intersection / rect guards | Fixed |
| BA-US1-13 | P2 | Web Client / JS | `ImageBitmap` GPU memory leaks on `ws.onclose`, `0xFF`, `WebTerminal::Drop`, `set_stream_frame` error, unbounded `activeStreams` | Fixed |
| BA-US1-14 | P3 | Server / JS | Old WASM bundle without `open_stream` renders blank Frame 1 before fallback and still decodes unsolicited `0x41`/`0x42` | Fixed |

---

## Detailed Findings

### BA-US1-01 (P2) — Unbounded `StreamRect` coordinates allow `f32::MAX` / `1e38`
- **Repro:** Send `0x41 STREAM_OPEN` or `0x43 UpdateRect` with `x = 1e38, w = 1e38` (or `f32::MAX`). `StreamRect::is_valid()` only checked `is_finite() && w >= 0.0 && h >= 0.0`, accepting rects whose right/bottom edge overflows to `+Inf` and whose CSS pixel coordinates reach `1e39`. `WebTerminal::{open_stream, update_stream_rect, set_stream_clip}` and JS `readStreamRect` accepted the same unbounded values.
- **Fix:** Added `MAX_STREAM_RECT_COORD = 1.0e5` in `oxiterm-proto/src/stream.rs` and enforced `|x|, |y|, w, h <= 1.0e5` in `StreamRect::is_valid()`, mirrored in `oxiterm-server/assets/index.html` (`readStreamRect`), `oxiterm-web/src/lib.rs`, and `oxiterm-web/src/paint.rs`.
- **Test:** `oxiterm-proto/tests/bad_actor_u_stream.rs::ba_us1_01_rejects_huge_and_non_finite_stream_rects`; `oxiterm-web/src/paint.rs::ba_us1_12_stream_clipped_out_or_invalid_rect_emits_no_ops`; `oxiterm-server/tests/stream_web_node.mjs`.

### BA-US1-02 (P2) — Contradictory fields in `0x40`–`0x44` and permissive JS parser
- **Repro:**
  - Rust `StreamPacket::decode` accepted `0x42` with `flags = 0` (neither `FRAGMENT` nor `END_OF_UNIT`) and empty `FRAGMENT` packets; `0x43` typed ops (`Credit`, `UpdateRect`, `Reject`, `Seek`) without required TLV parameters; `0x41` with `Width(0)`/`Height(0)`/`Fps(0)` or duplicate TLV tags; `0x40` with duplicate `kind` entries.
  - JS `parseStreamPacket` / `parseStreamTlv` in `assets/index.html` did not enforce `MAX_STREAM_PACKET_BYTES` (4 MiB) or `MAX_STREAM_PARAMS` (32), silently turned invalid (`NaN`/`Inf`/negative) `CLIP`/`RECT` TLVs into `null` instead of rejecting the packet, ignored wrong lengths for known TLV tags, used non-fatal `TextDecoder`, and did not validate `open_flags`, `data_flags`, `ctrlOp`, `closeReason`, or registry names.
- **Fix:** Added `StreamWireError::ContradictoryFields` and strict encode/decode validation in `oxiterm-proto/src/stream.rs`; hardened `parseStreamTlv` and `parseStreamPacket` in `oxiterm-server/assets/index.html` (including `SampleRate(0)` parity) to mirror the Rust wire contract; added `fuzz/fuzz_targets/stream_wire.rs` (registered in `fuzz/Cargo.toml`) and a 15,000-case seeded fuzz test in `oxiterm-proto/tests/bad_actor_u_stream.rs`.
- **Test:** `oxiterm-proto/tests/bad_actor_u_stream.rs::{ba_us1_02_rejects_contradictory_fields_and_duplicate_tlvs, ba_us1_fuzz_stream_decoders_and_state_machines}`; `oxiterm-server/tests/stream_web_node.mjs`.

### BA-US1-03 (P1) — `FragmentReassembler` exhaustion, heap retention, and cross-stream splicing
- **Repro:**
  - Sending `FRAGMENT` packets with 0-byte payloads (or 1-byte micro-fragments) kept `buf.len() <= max_unit_bytes` indefinitely, stalling reassembly with unbounded packet counts.
  - Sending `max_unit_bytes - 1` bytes followed by a `SequenceMismatch` called `self.buf.clear()`, retaining the multi-megabyte heap allocation indefinitely.
  - Interleaving fragments with different `stream_id`s or `KEY` on continuation fragments spliced unrelated bytes together.
- **Fix:** Capped fragments per unit at `MAX_FRAGMENTS_PER_UNIT = 512`, rejected empty fragments, continuation `KEY` flags, and `stream_id` mismatches, clamped `max_unit_bytes` to `MAX_STREAM_PACKET_BYTES`, and replaced `self.buf.clear()` with `self.buf = Vec::new()` in `FragmentReassembler::reset()`.
- **Test:** `oxiterm-proto/tests/bad_actor_u_stream.rs::ba_us1_03_fragment_reassembler_rejects_empty_flood_count_exhaustion_and_stream_splice`.

### BA-US1-04 (P1) — Cross-client video blackout and 3x encode amplification via `min_cap`
- **Repro:** Honest Viewer B watches a shared video with `max_payload_bytes = 1 MiB`. Hostile Client A announces `max_payload_bytes = 1` (accepted by `StreamCaps::negotiate`) and joins the same `SharedProducer`. `SharedProducer::pump_once` took `min()` across subscribers (`min_cap = 1`), causing all three JPEG attempts (q=75, 50, 35) to fail `jpeg.len() <= 1` and blacking out Viewer B while tripling server CPU encoding work.
- **Fix:** Enforced `MIN_STREAM_PAYLOAD_BYTES = 1024` in `StreamCaps::negotiate` and switched `SharedProducer` to target the `max()` subscriber payload ceiling (clamped to `HARD_MAX_PAYLOAD_BYTES`). Each subscriber's `StreamOutbox::push_frame` still enforces its own `max_payload_bytes` independently.
- **Test:** `oxiterm-proto/tests/bad_actor_u_stream.rs::ba_us1_04_negotiate_rejects_unusable_tiny_payload_cap`; `oxiterm-server/tests/bad_actor_u_stream.rs::ba_us1_04_hostile_tiny_payload_subscriber_cannot_blackout_honest_viewer`.

### BA-US1-05 (P1) — `STREAM_CTRL` amplification flood, credit cap/stat reset, `STREAM_CAPS` churn, unpruned client `STREAM_CLOSE`
- **Repro:**
  - Sending 7-byte `RequestKey` or 14-byte `Pause`+`Resume` pairs in a tight loop re-enqueued the cached up-to-2 MiB JPEG on every packet (up to ~285,000x bandwidth amplification).
  - First `STREAM_CTRL::Credit` replaced `entry.queue` via `std::mem::replace`, losing queued frames and resetting counters, while `Credit(u32::MAX)` (`-1i32` on wire) accumulated an unbounded credit balance.
  - Repeated `0x40 STREAM_CAPS` packets in the reader loop unconditionally triggered `InputEvent::Refresh` (churning `ffmpeg` on alternating dimensions), and handshake `OP_STREAM_CAPS` lacked an epoch check.
  - Client-sent `0x44 STREAM_CLOSE` unregistered the stream from `StreamOutbox`, but `SharedProducer` only checked `outbox.strong_count() > 0`, keeping idle producers alive.
- **Fix:** Added per-stream `MIN_KEYFRAME_RESEND_INTERVAL = 250ms` cooldown on both `request_key` and `Resume` in `StreamOutbox`; added in-place `StreamBackpressureQueue::enable_credits` / `grant_credits_capped` with `MAX_STREAM_CREDITS = 1024`; pruned subscribers via `ob.has_stream(sub.stream_id)` in `SharedProducer` and pruned zero-subscriber producers when `MAX_ACTIVE_PRODUCERS` is reached (stopping idle sources outside the hub mutex); added epoch check in handshake `OP_STREAM_CAPS` and 500ms / no-op deduplication in reader-loop `OP_STREAM_CAPS`. Verified cross-client `stream_id` isolation.
- **Test:** `oxiterm-server/tests/bad_actor_u_stream.rs::ba_us1_05_ctrl_flood_rate_limit_credit_cap_cross_client_isolation_and_client_close`.

### BA-US1-06 (P1) — `StreamBackpressureQueue::push` unbounded growth for `droppable == false`
- **Repro:** Pushing `droppable == false` items into `StreamBackpressureQueue::new(2, 1024)` broke out of the eviction loop and still pushed items beyond `max_frames` and `max_bytes`, allowing unbounded memory growth.
- **Fix:** Enforced `byte_len <= self.max_bytes` unconditionally and returned `QueuePushOutcome::DroppedIncoming` whenever no droppable entry can be evicted to make room within `max_frames` and `max_bytes`.
- **Test:** `oxiterm-proto/tests/bad_actor_u_stream.rs::ba_us1_06_backpressure_queue_enforces_hard_bounds_for_non_droppable_items`.

### BA-US1-07 (P1) — Dropped `STREAM_CLOSE` and `UpdateRect` on full priority channel
- **Repro:** When `frame_tx` (capacity 32) was full, `WsFrameSink::sync_streams` and `close_all_streams` ignored `try_send` errors on `STREAM_CLOSE` while removing the stream server-side, leaving the client holding a dead stream slot indefinitely. Similarly, `UpdateRect` mutated `cur.rect`/`cur.clip` before `send_bytes` succeeded, never retrying dropped geometry updates.
- **Fix:** Added a bounded, deduplicated `pending_closes` lane (`MAX_PENDING_CLOSES = 64`) in `StreamOutbox` drained by `ws_writer_loop_with_streams` strictly AFTER `frame_rx` (preserving `STREAM_OPEN` -> `STREAM_CLOSE` ordering) and BEFORE `STREAM_DATA`. `WsFrameSink::send_stream_close` spills into `outbox.enqueue_close` (or local fallback queue) on full `frame_tx`. `UpdateRect` now updates `cur.rect`/`cur.clip` only after `send_bytes` succeeds.
- **Test:** `oxiterm-server/tests/bad_actor_u_stream.rs::ba_us1_07_full_priority_channel_never_drops_stream_close_or_update_rect`.

### BA-US1-08 (P1) — Synchronous JPEG encoding on Tokio worker thread under producer mutex
- **Repro:** `SharedProducer::pump_once()` ran `source.poll_frame()` and up to three `encode_rgba_to_jpeg()` calls synchronously on the Tokio async task while holding `self.inner.lock()`, stalling other WebSocket sessions on the same runtime and blocking `subscribe()`/`Drop`.
- **Fix:** Split `SharedProducer` into separate `source: Arc<Mutex<Box<dyn RawVideoSource>>>` and `state: Mutex<ProducerState>`. Polling and JPEG encoding run completely outside `state` lock, and the hub's async pump task executes them via `tokio::task::spawn_blocking` (`SharedProducer::pump_once_async`).
- **Test:** `oxiterm-server/tests/bad_actor_u_stream.rs::ba_us1_08_jpeg_encode_runs_off_tokio_worker_thread_and_never_stalls_other_sessions` (single-threaded Tokio runtime verifying another session completes while a 250ms encode runs).

### BA-US1-09 (P1) — `ffmpeg` process churn on resize and permanent zombies on corrupt files
- **Repro:**
  - `FfmpegVideoSource` did not release its `VideoPlayerRegistry` entry on drop, so resizing a `<video>` node more than `MAX_VIDEO_PLAYERS` (8) times within 5 seconds left 8 orphan `ffmpeg` children alive and refused new streams.
  - `VideoPlayerRegistry::get_frame_with_seq()` refreshed `last_accessed` without checking `child.try_wait()`, leaving exited `ffmpeg` processes (e.g. corrupt `.mp4`) as permanent zombies occupying `MAX_VIDEO_PLAYERS` slots forever.
- **Fix:** Added `exited: Arc<AtomicBool>`, `has_exited()` (`exited` + `child.try_wait()`), and refcounted `leases` (`acquire_stream_player`, `poll_stream_player`, `release_stream_player`) to `VideoPlayerRegistry`. Added `RawVideoSource::stop()` invoked synchronously from `StreamSubscription::drop` when the last subscriber leaves (killing and reaping `ffmpeg` immediately on resize/close), and marked `FfmpegVideoSource::ended = true` when a child exits so corrupt files do not fork-bomb respawns.
- **Test:** `oxiterm-server/tests/bad_actor_u_stream.rs::ba_us1_09_resize_churn_and_corrupt_video_never_exhaust_max_video_players_or_leak_zombies`.

### BA-US1-10 (P1) — TOCTOU file validation gap and intermediate directory symlink bypass
- **Repro:** `validate_video_source_file` used `open_media_checked` (which only applied `O_NOFOLLOW` to the leaf, not intermediate directories) and discarded the opened `File`, allowing a local race to swap the path before `ffmpeg` reopened it by name.
- **Fix:** Added `open_validated_video_source_file` built on `oxiterm_proto::pathsafe::open_plain_file_no_symlinks` (component-wise `openat(..., O_DIRECTORY | O_NOFOLLOW)`, `fstat` regular/single-link/size check, `/proc/self/fd/N` containment). On Linux, `WsFrameSink` hands the already-opened `std::fs::File` directly to `StreamHub::subscribe_with_file` -> `VideoPlayerRegistry` (`Stdio::from(file)` + `ffmpeg_video_args_fd(..., "/proc/self/fd/0", ...)`), completely closing the TOCTOU gap and eliminating untrusted filenames from `ffmpeg` argv. (Non-Linux platforms fall back to the hardened path-based `ffmpeg_video_args`.)
- **Test:** `oxiterm-server/tests/bad_actor_u_stream.rs::ba_us1_10_toctou_swap_after_open_validated_file_and_dir_symlink_refused`.

### BA-US1-11 (P2) — Special files (FIFO, `/dev`), newlines, leading `-`, and `ffmpeg` protocol prefixes
- **Repro:** `media_src_is_plain` accepted `\n`/`\r`/control characters and `:` in inner path segments; `ffmpeg_video_args` accepted relative paths starting with `-`, `..` components, `:` protocol prefixes (`concat:`, `http:`, `file:`, `pipe:`), and control characters.
- **Fix:** Hardened `media_src_is_plain`, `open_validated_video_source_file`, and `ffmpeg_video_args` (`is_safe_ffmpeg_path`) to reject control chars (`< 0x20`, `0x7f`), `..`, leading `-`, and `:` (outside Windows drive letters), while preserving valid paths like `/app/-.mp4`. Verified FIFOs (`mkfifo`) and `/dev/null`/`/dev/zero` are rejected non-blockingly.
- **Test:** `oxiterm-proto/tests/bad_actor_u_stream.rs::ba_us1_11_media_src_rejects_newlines_control_chars_and_inner_colons`; `oxiterm-renderer/src/render/cache.rs::ba_us1_11_ffmpeg_video_args_rejects_flags_protocols_traversal_and_newlines`; `oxiterm-server/tests/bad_actor_u_stream.rs::ba_us1_11_special_files_fifo_dev_newlines_and_protocols_rejected`.

### BA-US1-12 (P2) — `plan_with_streams` swallows unrelated sibling `CellGrid` and lacks clip guards
- **Repro:** When a `<video>` node had `Fill` + `Border` and no `CellGrid` of its own (normal web mode), `pending` stayed armed and absorbed the next item's `DisplayItem::CellGrid` even when it belonged to a different sibling/overlapping node, erasing that widget from the canvas. Additionally, disjoint `slot.clip` still emitted `StreamFrame` ops and invalid rects were not filtered.
- **Fix:** Matched `DisplayItem::CellGrid.rect` against the pending video node's `content` rect before absorbing it (flushing `pending` first for unrelated `CellGrid`s); validated `content`/`slot.clip` via `StreamRect::is_valid()` and skipped emission when `slot.clip` has empty intersection with `content`.
- **Test:** `oxiterm-web/src/paint.rs::{ba_us1_12_stream_does_not_swallow_unrelated_sibling_cell_grid, ba_us1_12_stream_clipped_out_or_invalid_rect_emits_no_ops}`.

### BA-US1-13 (P2) — `ImageBitmap` GPU memory leaks on disconnect, takeover, drop, and rapid switching
- **Repro:** `ws.onclose` and `0xFF` termination in `assets/index.html` never called `resetAllStreams()`; `WebTerminal` lacked a `Drop` implementation to close held `ImageBitmap`s; `term.set_stream_frame` errors leaked `bmp`; `activeStreams` had no client-side size cap; overwritten/closed stream entries did not clear `pending` buffers.
- **Fix:** Wired `resetAllStreams()` into `ws.onclose` and `0xFF` handling; cleared `entry.pending` on close/overwrite/reset; capped `activeStreams` at 8 in JS and `WebTerminal::open_stream` at `HARD_MAX_STREAMS_PER_CLIENT` (8) in WASM; wrapped `term.set_stream_frame` in `try/catch` closing `bmp` on failure; initialized `lastSeq: null` and rate-limited client `RequestKey`; implemented `Drop for WebTerminal` closing every stored `ImageBitmap`.
- **Test:** `oxiterm-server/tests/stream_web_node.mjs` (section 4: rapid open/decode/close + `0xFF` takeover + 8-stream cap).

### BA-US1-14 (P3) — Old WASM bundle without `open_stream` gets blank Frame 1 and decodes unsolicited `0x41`/`0x42`
- **Repro:** `web.rs` initialized `stream_video_fallback = false` on WebSocket connect, causing an old WASM bundle (which sends no `0x40 STREAM_CAPS`) to render an empty video box on Frame 1 before `sync_streams` toggled fallback and triggered a second render. In `assets/index.html`, an unsolicited `0x41` still inserted into `activeStreams` and ran `createImageBitmap` even when `term.open_stream` was absent.
- **Fix:** Defaulted `stream_video_fallback` to `true` on WebSocket connect in `web.rs` and cleared it immediately during handshake if valid `0x40 STREAM_CAPS` negotiates JPEG on a graphics-capable profile; refused `0x41` early in `assets/index.html` when `term.open_stream` is missing.
- **Test:** `oxiterm-server/tests/bad_actor_u_stream.rs::ba_us1_14_old_bundle_fallback_renders_alt_text_in_both_cell_and_gui_modes`; `oxiterm-server/tests/stream_web_node.mjs` (section 5).
