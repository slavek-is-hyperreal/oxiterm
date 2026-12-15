# U.Stream part 1: implementation notes

Scope (O-26, `protocol-draft.md`): the Stream Media Packet envelope, a video-file source through server-side `ffmpeg`, a browser sink that paints into the canvas. No cameras, no H.264, no `video/tiles`, no `host:media@1`.

## Protocol (`oxiterm-proto/src/stream.rs`)
- Opcodes `0x40` CAPS (C to S), `0x41` OPEN (S to C, node id and rectangle in cells, TLV params: width, height, fps, label, clip), `0x42` DATA (seq, timestamp, flags key/end/fragment/droppable), `0x43` CTRL (request_key, credit, pause, resume, update_rect), `0x44` CLOSE (reason, text).
- Registry `oxiterm-proto/registry/streams.txt` (append-only): kind 1 `video`, codec 1 `image/jpeg`. A test keeps the constants and the file in step.
- Every decoder is bounded (packet size, entries, params, strings), rejects truncated, trailing and non-finite input and never allocates from an unchecked length. `FragmentReassembler` caps unit size. `StreamBackpressureQueue` holds at most N frames and M bytes, drops the oldest droppable frame, optional credits, and flags that a keyframe is needed.
- Negotiation is per client (`StreamCaps::negotiate`) and clamped by hard server ceilings (8 streams, 1920x1080, 30 fps, 2 MiB payload).

## Server (`oxiterm-server/src/stream_hub.rs`, `web.rs`)
- `StreamHub`: one shared producer per (canonical path, width, height, fps); one JPEG encode per changed source frame, the `Arc` goes to every viewer (test: two viewers, encode count equals frame count). Producer count is capped; the producer stops with its last subscriber.
- `StreamOutbox` per WebSocket connection: 2 frames and 4 MiB per stream, round-robin, never starves the UI frame channel (writer loop drains the priority channel first). A slow client loses frames, memory stays constant (test: 200 frames, queue stays at 2).
- Source validation: path under the app base, no hidden segments, no symlink, regular single-link file, at most 256 MiB, extension allowlist, pixel cap.
- `<video>` nodes are collected with their content rectangle (`collect_active_streams`); on web connections the old `0x20`/`0x21` overlay is skipped for video (images keep it). A client that did not announce `image/jpeg`, or an archaic level without graphics, gets the node's `alt` (or `stream unsupported: video`) drawn as text.

## Browser (`oxiterm-web`, `assets/index.html`)
- JS parses `0x41`-`0x44`, decodes JPEG with `createImageBitmap`, hands the bitmap to `WebTerminal::set_stream_frame`. `paint::plan_with_streams` emits the frame right after the node's fill and border, inside the active clips, so later items (windows with higher z-index) cover it. Cell mode paints through `plan_cell_streams`.

## Tests
- `cargo test -p oxiterm-proto`, `cargo test -p oxiterm-server --test u_stream_part1`, `cargo test -p oxiterm-server --lib stream_hub`, `cargo test -p oxiterm-web`, `cargo test -p oxiterm-renderer --lib` (jpeg encoder), `node oxiterm-server/tests/stream_web_node.mjs`.

## Not done / risks
- **The committed WASM bundles under `oxiterm-server/assets/pkg` are NOT rebuilt** (integration step, as for 8.Draw: `wasm-pack build` with `--remap-path-prefix`, see README). Until they are, the page announces no stream capability (it checks `term.open_stream`), so `<video>` shows the server-drawn `alt` text instead of video. No real-browser run was done; the canvas sink is covered by the pure paint-plan tests and the node test only.
- Native window and terminal sinks, `host:media@1`, canvas as a source, cameras: later parts.
- ffmpeg is spawned per producer with the existing `ffmpeg_video_args` limits; the producer pumps from a Tokio interval and polls the registry (no decode in the async task beyond one JPEG encode per frame: a candidate for `spawn_blocking`).

## Review round (Claude after the Gemini run)
- Fixed: `bytes[0]` panic on an empty WebSocket binary message during the handshake; missing `HashMap` path and a borrow conflict in `sync_streams`; `ws_writer_loop_with_streams` made reachable by the tests; the writer loop now has ONE code path (`ws_writer_loop` is a test-only wrapper over the production function, so the old ping/close tests cover production); the page announces `STREAM_CAPS` only when the loaded bundle has `open_stream`.
- Known risks for BAD ACTOR: JPEG encode (up to 3 tries per frame) runs on a Tokio worker under the producer mutex; producer keys include the pixel size, so resizing churns ffmpeg children (bounded by `MAX_VIDEO_PLAYERS`); the file is validated before ffmpeg reopens it by path (time-of-check gap); when the priority channel is full a `STREAM_CLOSE` can be dropped and the client keeps a stale slot until the next page frame; clippy: `oxiterm-web/tests/chat_local.rs` and `oxiterm-server/tests/layout_incremental.rs` have older `-D warnings` findings that are not part of this stage.
