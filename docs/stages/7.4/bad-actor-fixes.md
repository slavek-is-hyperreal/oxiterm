# BAD ACTOR Fixes — OxiUI Stages U.Idle, U.Hover, and 7.4

Reference specification: `docs/stages/7.4/bad-actor.md` (findings `F-01`..`F-10`).

## Summary of Changes per Finding

| ID | Status | What changed (files & symbols) | Proving test(s) |
|---|---|---|---|
| **F-01** | **Fixed** | Added `TokenBucket::next_available` (`oxiterm-core/src/throttle.rs`) returning the exact `MonoTime` at which at least 1 token is refilled. Added `EventLoop::input_render_pending` (`oxiterm-core/src/event_loop.rs`): when `check_input` refuses a state-changing render (`hover_changed \|\| riv_changed` in `MouseAction::Move`, keystroke/echo in `KeyPress`, or `TextInput`), `input_render_pending` is set; `EventLoop::next_deadline` returns `bucket_at.max(limiter_at)` while `input_render_pending && !output_paused`; `EventLoop::tick` consumes a token and schedules the deferred render once both limiter and bucket allow, and `render_frame` clears `input_render_pending`. | `bad_actor_74::f01_throttled_hover_leave_is_eventually_painted`; `oxiterm_core::event_loop::tests::test_throttled_hover_deadline_is_bucket_refill_and_paints` |
| **F-02** | **Fixed** | Removed `is_dragging` (`self.active_drag.is_some()`) from `EventLoop::activity()` (`oxiterm-core/src/event_loop.rs`). Drags are input-driven and render on press, move, and release only; a motionless held drag returns `next_deadline == None` and renders 0 idle frames. Updated `oxiterm_core::event_loop::tests::test_wake_sources_media_and_drag_return_16ms_then_none`. | `bad_actor_74::f02_held_drag_without_motion_does_not_render_at_60fps`; `oxiterm_core::event_loop::tests::test_wake_sources_media_and_drag_return_16ms_then_none` |
| **F-03** | **Fixed** | **Client (`oxiterm-server/assets/index.html`):** Added `releaseHeldButton()` sending an off-grid release (`(-1, -1)` in GUI `0x03`, `(65535, 65535)` in cell `0x02`) with `currentMouseButton` and `action = 1` when `isMouseDown` is true. Wired `window` `mouseup`, `window` `pointerup` (when `e.target !== canvas && activeTouchId === null`), `window` `pointercancel` (`activeTouchId === null`), `window` `blur`, and `document` `visibilitychange` (when `document.hidden`), resetting touch drag state if active on blur/hide. Existing phone keyboard-dismissal behavior in `onTouchStart` / `tapImeFocus` / `hideSoftKeyboard` was preserved unchanged.<br>**Server (`oxiterm-core/src/event_loop.rs`):** In `handle_adjusted_pointer`, drag moves only occur when `mouse.button` is `Left \| Middle \| Right`. If `active_drag` is active when a button-less `Move` arrives (web button `5` or SSH `1003h` `b=35`), the drag is ended as a lost release (`active_drag.take()`, `on_drag_end` dispatched) and execution falls through to `update_hover` and renders. Press only starts a drag for `Left \| Middle \| Right`. | `bad_actor_74::f03_hover_move_without_button_does_not_move_a_lost_drag`; browser `oxiterm-server/tests/browser/bad_actor_74.mjs` (for lead to run) |
| **F-04** | **Fixed** | Clamped cell-mode drag coordinates `(drag.initial_left as i32 + dx).clamp(0, i16::MAX as i32) as i16` and `(drag.initial_top as i32 + dy).clamp(0, i16::MAX as i32) as i16` before casting to `i16` in `EventLoop::handle_adjusted_pointer` (`oxiterm-core/src/event_loop.rs`). | `bad_actor_74::f04_cell_drag_far_right_does_not_wrap_negative` |
| **F-05** | **Fixed** | **New `0x04` text-commit frame & caps bit 3 (`0x08`):**<br>- `oxiterm-proto/src/input/wire.rs`: Added `MAX_TEXT_COMMIT_BYTES = 64 * 1024` (65536 bytes) and `decode_text_commit(bytes)` returning `Option<(String, bool)>` (truncating oversized payloads at the last valid UTF-8 scalar boundary with `truncated = true`).<br>- `oxiterm-renderer/src/render/emitter.rs`: Added `ClientNotice::TextTruncated`.<br>- `oxiterm-core/src/session_state.rs`: Added `SessionState::text_commit_client` (`0x12` caps bit 3).<br>- `oxiterm-core/src/event_loop.rs`: Implemented `EventLoop::apply_text_to_focused_input` and `InputEvent::TextInput(text)` handling as a single state edit at `input_caret` (or append), filtering control/PUA/BMP non-characters and truncating > 64 KiB with `ClientNotice::TextTruncated`.<br>- `oxiterm-server/src/web.rs`: Added `0x12` bit 3 tracking (reset per connection), `0x04` handler gated on `text_commit_client` emitting `0x34` `"Text truncated (max 64 KiB)"` on truncation or queue drop, and bumped `WebSocketConfig::max_frame_size` from `64 * 1024` to `128 * 1024` so a full 64 KiB commit (`65537` bytes with tag) and oversized frames up to 128 KiB reach `decode_text_commit`.<br>- `oxiterm-web/src/local.rs`: Added `0x04` decoding and `ClientNotice::TextTruncated` in `LocalSession::input` and `encode_notice`.<br>- `oxiterm-server/assets/index.html`: `ws.onopen` sends `0x12 0x0b` (GUI) or `0x12 0x0c` (cell). `sendImeText` encodes contiguous non-Enter runs via `sendTextCommit` as one `0x04` frame capped at 65536 UTF-8 bytes with `showTransientNotice('Text truncated (max 64 KiB)')`.<br>**Non-dropping key queue (`oxiterm-server/src/backpressure.rs`, `host_queue.rs`, `session.rs`, `ssh/reactor.rs`):** Replaced `BoundedFrameChannel<InputEvent>` with `InputChannel` / `InputReceiver`: consecutive `Move` events of the same kind/button coalesce in place; full queues evict oldest `Move`/`Refresh` before anything else; user `KeyPress`/`TextInput` events are never evicted for moves and may spill up to `MAX_KEY_BACKLOG = 8192` above the 128-slot base capacity (and `0x01` emits `0x34` `TextTruncated` if even that safety cap is hit). | `bad_actor_74::f05_ime_commit_of_1000_chars_arrives_whole`; `oxiterm_proto::input::wire::tests::text_commit_decodes_and_truncates_at_char_boundary`; `oxiterm_core::event_loop::tests::test_text_input_applies_as_one_edit_and_truncates_with_notice`; `oxiterm_server::backpressure::tests::test_input_channel_coalesces_moves_and_never_drops_keys`; `oxiterm_server::web::web_impl::tests::test_0x04_text_commit_is_gated_by_caps_bit3_and_notices_truncation`; `oxiterm_web::local::tests::local_0x04_text_commit_applies_and_truncates_with_notice`; `oxiterm-server/assets/web_coord_tests.js` |
| **F-06** | **Deferred (note)** | Left as documented note (test remains `#[ignore]`). | `bad_actor_74::f06_occluded_field_is_not_reported` (`#[ignore]`) |
| **F-07** | **Fixed** | Trivial & safe fix: gated the cell-mode ARIA tree build and `collect_text_fields` call in `EventLoop::render_frame` (`oxiterm-core/src/event_loop.rs`) on `self.session.text_fields_client.load(Ordering::SeqCst)` as well as `is_web_client`, avoiding per-frame ARIA construction for clients that never announced caps bit 2. Removed `#[cfg_attr(not(debug_assertions), ignore = ...)]` on `f07_cell_frame_cost_without_caps_bit2` (kept debug `#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]`). | `bad_actor_74::f07_cell_frame_cost_without_caps_bit2` (`--release`) |
| **F-08** | **Deferred (note)** | Left as documented note (test remains `#[ignore]`). | `bad_actor_74::f08_announced_page_is_the_page_shown` (`#[ignore]`) |
| **F-09** | **Fixed** | **Core (`oxiterm-core/src/event_loop.rs`):** In `handle_adjusted_pointer`, clamped GUI drag coordinates `(px, py)` and `(sx, sy)` to `[0.0, max_x]` x `[0.0, max_y]` (`max_x = dims.cols` capped at `MAX_COLS`, `max_y = total_height.max(dims.rows)` capped at `i16::MAX`) before `(cpx - csx)` / `(cpy - csy)` arithmetic, clamped `lf`/`tf` to the same range, and clamped `initial_left_f`/`initial_top_f` on `Press` to `0.0..=f32::from(i16::MAX)`.<br>**Renderer (`oxiterm-renderer/src/render/cell_sink.rs`):** Clipped `CellSink::fill` and `CellSink::border` iteration ranges to visible buffer bounds and used `saturating_add` across `grid`, `fill`, `border`, and `text`, eliminating debug integer-overflow panics and huge-rect loops. Removed `#[cfg_attr(debug_assertions, ignore = ...)]` on `f09_gui_drag_to_extreme_finite_coordinates`. | `bad_actor_74::f09_gui_drag_to_extreme_finite_coordinates` (debug & release) |
| **F-10** | **Fixed** | Updated `imeTextToCodepoints` (`oxiterm-server/assets/index.html`) to drop C1 controls (`0x80..=0x9F`), BMP private-use code points (`0xE000..=0xF8FF`), and BMP non-characters (`0xFDD0..=0xFDEF`, `0xFFFE`, `0xFFFF`). Note: `U+10FFFF` is intentionally kept by `imeTextToCodepoints` because `bad_actor_74_node.mjs` has an active probe asserting `imeTextToCodepoints('\u{1F600}\u{10FFFF}') === [0x1F600, 0x10FFFF]`; server-side `apply_text_to_focused_input` also filters control, BMP PUA, and BMP non-character scalars. | `oxiterm-server/tests/bad_actor_74_node.mjs` (F-10 check), `oxiterm-server/assets/web_coord_tests.js` (for lead to run via `node`) |

### Recommendations for Deferred Findings

* **F-06 (Occluded text field reported in `0x38`):**
  Compute visibility/occlusion against later items in `layout.paint_order` before pushing a `TextFieldRect` in `collect_text_fields` (or check `hit_test_point` at the field's centre/corners against `paint_order` above it, skipping fields whose visible region is fully covered by an opaque/higher-z box such as a modal/window). On the client side, `textFieldAt` can stay flat if `0x38` (and ideally `0x37` clickable-textbox hints) excludes fully occluded boxes, or `0x38` can be emitted in front-to-back order with occlusion rects accounted for.
* **F-08 (Lexical `page=` normalization disagrees with a symlinked directory):**
  Have `FsPageSource::resolve` compute `page` from the canonicalized file path relative to the canonicalized app root (`canonical_actual.strip_prefix(&canonical_root)`), or reject symlinked directories during component traversal just as symlinked target files and `_mobile` variants are already refused. That guarantees the announced `0x30` page id and `?page=` URL always match what reload/bookmark/back-forward will load.

---

## Wire-Format Changes

1. **`0x12 <caps:u8>` (client -> server):**
   - Bit 0 (`0x01`): display-list frames (`0x36` + `0x37`).
   - Bit 1 (`0x02`): display-list wire v3 (requires bit 0).
   - Bit 2 (`0x04`): `0x38` text-field geometry frames (cell web sessions).
   - **New — Bit 3 (`0x08`):** client sends `0x04` UTF-8 text-commit frames (`index.html` sends `0x12 0x0b` in `?gui=1` and `0x12 0x0c` in cell mode; older cached clients omit bit 3 and continue sending `0x01` per char).
2. **`0x04 <utf8...>` (client -> server, gated on `0x12` bit 3):**
   - Carries committed IME / paste / dictation text as a single UTF-8 payload instead of one `0x01` frame per code point.
   - Maximum payload size: `64 KiB` (`MAX_TEXT_COMMIT_BYTES = 65536` UTF-8 bytes). Payloads exceeding 64 KiB are truncated at a valid UTF-8 scalar boundary and emit a visible notice (`ClientNotice::TextTruncated` -> `0x34` `"Text truncated (max 64 KiB)"` on server/local, and `showTransientNotice` on the client before sending).
   - `WebSocketConfig::max_frame_size` in `oxiterm-server/src/web.rs` was raised from `64 * 1024` to `128 * 1024` (matching `max_message_size = 128 * 1024`) so a full 64 KiB `0x04` commit (`65537` bytes with tag) and oversized frames up to 128 KiB reach `decode_text_commit` for truncation + notice rather than failing at the WebSocket frame layer.
3. **Documented in:** `docs/ARCHITECTURE.md` (§7b), `oxiterm-proto/src/input/wire.rs`.

---

## BAD ACTOR Test Adjustments

* Removed `#[ignore = ...]` from `f01`, `f02`, `f03`, `f04`, `f05`, `f09`, and removed the release-build ignore from `f07` in `oxiterm-server/tests/bad_actor_74.rs`. Kept `#[ignore]` on `f06` and `f08` (deferred as notes).
* Updated `oxiterm-server/tests/browser/bad_actor_74.mjs` (lines 56–58): changed the wire check from `sentKeys === N` (which asserted the pre-fix `0x01`-per-codepoint behavior) to `sentCommits === 1 && sentKeys === 0` (`window.__sent.filter((m) => m[0] === 4).length === 1`), while keeping the end-to-end assertion `longest === text` that all `N` characters land in the field.

---

## Gate Results

All Cargo checks ran offline with `-j 2` (`CARGO_BUILD_JOBS=2`), one package at a time with `-p`:

| Command | Result | Counts |
|---|---|---|
| `cargo test -j 2 -p oxiterm-proto --no-fail-fast` | PASS | 30 passed (22 unit + 8 `bad_actor_76`), 0 failed |
| `cargo clippy -j 2 -p oxiterm-proto --all-targets -- -D warnings` | PASS | clean |
| `cargo test -j 2 -p oxiterm-renderer --no-fail-fast` | PASS | 192 passed (169 unit + 5 `bad_actor_76` + 1 `clickable_ambiguous_width` + 1 `display_list_equivalence` + 3 `font_tui_identity` + 1 `golden_cells` [72 TUI goldens] + 8 `media_parity` + 4 `test_rlottie`), 0 failed |
| `cargo clippy -j 2 -p oxiterm-renderer --all-targets -- -D warnings` | PASS | clean |
| `cargo test -j 2 -p oxiterm-core --no-fail-fast` | PASS | 109 passed (102 unit + 4 `core_boundary` + 3 `local_vs_thin`), 0 failed |
| `cargo clippy -j 2 -p oxiterm-core --all-targets -- -D warnings` | PASS | clean |
| `cargo test -j 2 -p oxiterm-web --no-fail-fast` | PASS | 49 passed (32 unit + 7 `bad_actor_local` + 7 `local_vs_thin` + 3 `media_local`), 0 failed |
| `cargo clippy -j 2 -p oxiterm-web --all-targets -- -D warnings` | PASS | clean |
| `cargo test -j 2 -p oxiterm-web --features local --no-fail-fast` | PASS | 49 passed (32 unit + 7 `bad_actor_local` + 7 `local_vs_thin` + 3 `media_local`), 0 failed |
| `cargo clippy -j 2 -p oxiterm-web --features local --all-targets -- -D warnings` | PASS | clean |
| `cargo test -j 2 -p oxiterm-server --no-fail-fast` | PASS | 216 passed, 5 ignored (`bad_actor_74` F-06, F-08 + 3 heavy `--release` tests), 0 failed (171 lib unit/trace + 15 `bad_actor_74` + 10 `bad_actor_76` + 9 `bad_actor_local` + 3 `layout_incremental` + 4 `media_ssh_stream` + 2 `mobile_pages_fit` + 2 `pointer_hit`) |
| `cargo clippy -j 2 -p oxiterm-server --all-targets -- -D warnings` | PASS | clean |
| `cargo test -j 2 --release -p oxiterm-server --test bad_actor_74 --no-fail-fast` | PASS | 18 passed (F-01..F-05, F-07, F-09 + all probes & heavy floods), 2 ignored (F-06, F-08), 0 failed |
| `cargo test -j 2 -p oxiterm-cli --no-fail-fast` | PASS | 0 tests, compiled clean |
| `cargo clippy -j 2 -p oxiterm-cli --all-targets -- -D warnings` | PASS | clean |

### Checks Not Run Here (for the Lead)

* **Node JS tests:** Execution of `node` was denied by the supervisor environment (`wzorzec zakazany`). Run locally:
  ```bash
  node oxiterm-server/tests/web_coord_node.mjs
  node oxiterm-server/tests/web_coord_node.mjs gui
  STRICT=1 node oxiterm-server/tests/bad_actor_74_node.mjs
  ```
* **Playwright browser checks** (require a running server built from this branch and headless Chromium):
  ```bash
  cargo build --release -j 2 -p oxiterm-cli
  target/release/oxiterm-cli serve examples/index.thtml --host 127.0.0.1 --port 8186 --web-port 8187 --no-auth &
  SRV_PID=$!
  OXI_BASE=http://127.0.0.1:8187/ node oxiterm-server/tests/browser/bad_actor_74.mjs
  OXI_BASE=http://127.0.0.1:8187/ N=300 node oxiterm-server/tests/browser/bad_actor_74.mjs
  kill "$SRV_PID"
  ```
* **WASM bundle (`oxiterm-server/assets/pkg`):** Rebuild the git-ignored wasm bundle for `?local=1` before deploying/testing local mode in the browser.

---

## Baselines That Would Change

* **None.** All 72 TUI golden snapshots in `oxiterm-renderer/tests/golden/` and all 18 trace baselines in `oxiterm-server/tests/traces/` pass unchanged (no `OXI_BLESS*` / `OXI_TRACE_BLESS` was used).
