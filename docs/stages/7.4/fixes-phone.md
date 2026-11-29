# Stage 7.4 phone fixes (Android Chrome, owner test 2026-11-27)

Six bugs found on a real phone. The owner ran the default (cell) mode, not `?gui=1`; every check below
was run in both modes (Playwright, Chromium, 412x915 and 360x800/640, touch, DPR 2.625).

## 1. One-finger scroll did nothing

Cause: 7.4 mapped one finger to the primary button only (press on touchstart), so a drag was a drag-on-press and
never a wheel. Fix (`oxiterm-server/assets/index.html`, touch handlers): nothing is sent on touchstart; the touch is
decided by movement.
* tap (moved <= 10 px, released): press + release + off-grid move (a click, `:hover` cleared as before);
* swipe (> 10 px): wheel notches, buttons 3/4 action 0 (the exact events the desktop wheel sends, 0x02 or 0x03),
  one per 3 rows of travel (the server's `WHEEL_LINE_STEP`), max 6 per touchmove so a flick cannot flood the input
  bucket; finger up = WheelDown. Horizontal travel is ignored, as `deltaX` is on the desktop. No press is ever sent;
* long press (350 ms without moving): press now, then the finger drags and release on lift (the U.Hover drag of
  `draggable` targets still works, by long press; the client cannot know what is draggable);
* cancel with no press pending sends nothing.
Proof: `scroll.mjs` (real CDP touch events): swipe sends WheelDown only, no press, the canvas changes, the page does
not change, swipe back down restores; a tap still navigates. Unit tests in `web_coord_tests.js` section 5.

## 2. No soft keyboard on tap

Cause (two parts): (a) in cell mode (the owner's) the client had no text-field geometry at all (`0x37` goes to
display-list sessions only), so `focusImeAt` never ran; (b) in GUI mode only a tap inside the *already focused* field
focused the textarea; the first tap focuses the field on the server and the reply arrives after the gesture, where
Chrome refuses to open the keyboard. Fix: new wire frame `0x38` (cell web sessions only): u16le count, then per field
`x,y,w,h` (u16le screen cells) + focus byte; built in `EventLoop::render_frame` from the ARIA tree
(`collect_text_fields`), sent by `WsFrameSink::send_text_fields` when changed (new `FrameSink::send_text_fields`,
default no-op). The client keeps `textFields` (from `0x37` or `0x38`) and on touchend hit-tests the tap against ALL
fields and focuses `#ime-input` synchronously (`tapImeFocus`); a tap elsewhere blurs it. The textarea is sized to the
field, `inputmode="text"`, no `aria-hidden`, not readonly, `z-index:-1`, opacity 0.
Proof (`e2e.mjs`): a window `touchend` listener (bubbles after the canvas handler) records
`document.activeElement.id === "ime-input"` after a `touchscreen.tap` on the field; the textarea rect is non-zero and
inside the viewport; `keyboard.insertText` changes the page; a tap outside blurs it; a slow tap (500 ms, no movement; it is a long press by then) also focuses it (`press.mjs`). Not provable here: that the
Android keyboard actually opens (headless Chromium has none).

## 3. Input Demo wider than the portrait viewport

Cause: the pages. `*_mobile.thtml` roots/panels use fixed widths (48, 44, 40, 38, 20x2). A 360 px phone at DPR 2 has
37 columns (cell = round(9.6 * dpr) device px), 412 px has 43; boxes with a fixed width are not clamped and unbreakable
text sets a minimum width, so the right edge is cut. The client grid (`container.clientWidth`) and the server grid
size were right (`cols` = viewport / cell). Also: `document.scrollWidth` was 424..433 at 412 because the animated
`body::before` glow scales past the viewport; `html { overflow: hidden }` fixes the metric (no layout change).
Fix: all `*_mobile` roots are `width: 36`, inner fixed widths <= 34, panels stretch (`align-items: stretch`),
buttons `flex: 1`, long labels `wrap: word`, footers shortened. New test `oxiterm-server/tests/mobile_pages_fit.rs`
fails for any fixed width > 36 in a `*_mobile.thtml`. Every demo has a `_mobile` variant (10 of 10), plus index,
features, quickstart, reference/*, spotify/panel. Desktop-only pages are not touched (no variant falls back to the
80-column page on a phone). Screenshots at 360x800 of all 17 mobile pages checked by eye.

## 4. `page=` grows `reference/../reference/../demos/...`

Cause: the session keeps its page id un-normalized (`demos/../features.thtml`, pinned by trace baselines), relative
navigation joins onto it, and the id is announced as `0x30` and written to the address bar as is. Fix without touching
the session id (so no trace baseline moves): `normalize_page_path` (lexical; `.`/empty dropped, `..` resolved, a `..`
above the root refused, never clamped) is applied in the server to the `0x30` announce, to `decode_page_param`
(`a/../b` is now `b`; every escape stays refused), to the 0x31 popstate message and to the attach `page=`; the client
has the same `normalizePagePath` for the announce, the connect URL (a grown bookmark is cleaned once) and popstate.
Related bug found on the way: the popstate `0x31` and the reattach `page=` were resolved relative to the current page
(`demos/demos/x`, the error chip "NIE ZNALEZIONO STRONY"); both now use `NavigateToAppPath` (app-root relative).
Tests: `web::tests::test_normalize_page_path`, updated `test_decode_page_param_*`; e2e back/forward twice plus
`history.back()`: `page=` is always `features.thtml` / `demos/input.thtml`.

## 5. Wide-glyph window icon garbled / stale half glyph after a fast drag (cell mode)

Cause: `DiffEngine::diff` skips a cell that equals the previous frame's. A wide glyph's continuation cell is a styled
space, so when the glyph moved (its own cell changed) the continuation cell often equalled the old one and was not
rewritten, but the web canvas paints a wide glyph as one image over two cells and keeps the half until that cell is
painted again. Fix: cells covered by a previous-frame wide glyph whose own cell changed are rewritten (`forced`).
Proof: unit test `diff::tests::test_wide_glyph_moves_leave_no_stale_cells` (200 random 1..3 cell moves against a
canvas model, equal to a full repaint; fails without the fix at step 5), and in a real browser
(`tests/browser/drag.mjs cell go 440 148`, 60 mouse moves of 1..3 cells, last move 1 cell left, then a forced full
repaint by a viewport round trip): worst 40x20 block of differing pixels around the title icon 155 without the fix,
40 (anti-aliasing noise floor) with it. GUI mode repaints whole display lists: live and fresh frames are identical
(0 differing pixels).
Also (found while reading, not reproduced visually): the web client kept SetColor/SetModifiers state between frames
while the diff engine encodes each frame as if starting from reset colours; `WebTerminal::draw_commands` now resets
that state at the start of every frame (`oxiterm-web/src/lib.rs`).

## 6. Typing with no focused input drew text at the page's top-left (the stray "q")

Cause: in the `KeyPress` arm, any key the focused input did not take went into the predictive-echo buffer, which is
drawn at the page origin when no node is active: with nothing focused (or a button) every key, even Enter (`\r`) and
arrows, was painted top-left, in both modes (the old trace baselines even contain that `\u{d}`; in `counter-*` it
overwrote the `┌` corner). Fix: echo only a printable key typed into a focused `<input>`. Test
`event_loop::tests::test_key_without_focused_input_renders_nothing` (cell and GUI; fails without the fix). The IME
textarea only forwards its text as 0x01 key presses, so it goes through the same path.

## Compatibility note (cached page)

`0x38` is only sent to a client that announced it: the cell client now sends `0x12 0x04` (caps bit 2) before the first
`0x10`; an old cached `index.html` never does, so it never receives a frame it would misread as cell commands.
The page/wasm are embedded at compile time (`include_bytes!`): after pulling, `cargo build --release -p oxiterm-cli`
and restart; `/` is served without `Cache-Control`, so a phone may need a reload.

## Baselines that must change (not blessed; the lead decides)

* `oxiterm-server/tests/traces/{input-cell,input-gui,counter-cell,counter-gui}.txt` (4 failing tests
  `event_loop_trace::trace_{input,counter}_{cell,gui}`): full diff checked (traces dumped to a scratch dir, baselines
  untouched): 4 changed lines per cell trace and 6 per gui trace, all the `\u{d}` echo glyph, its style line and its
  `CellGrid` item (in `counter-*` the `┌` corner returns). `OXI_TRACE_BLESS=1` after review.
* `oxiterm-renderer/tests/golden_cells.rs`: 36 snapshots, `{demos__counter,diagram,input,media,navigation,showcase,state,
  styles,todo,video}_mobile, features_mobile, index_mobile, quickstart_mobile, reference__{appserver,architecture,tcss,
  thtml}_mobile, spotify__panel_mobile}@80x24.txt` and `@120x40.txt` (18 pages x 2): the pages themselves changed (bug 3).
* Test updated, not a baseline: `layout::engine::tests::test_examples_video_mobile_t19` (video width 38 -> 32).

## Choice for the lead's bug 3 question

(a) fix the pages, because the engine neither clamps fixed widths nor shrinks text, and a page that fits the narrowest
phone grid (36 columns) fits every wider one; (b) font scaling would make the grid narrower still and change every
click mapping, (c) a renderer clamp would change desktop layouts and the baselines of every page. The lint is a cargo
test (`tests/mobile_pages_fit.rs`), not an `oxiterm check` warning (that command has no layout/width warning path).
`10 of 20 demos have a mobile variant` is 10 demos + their 10 variants: every demo has one; a page without one would
fall back to the desktop page (80 columns) on a phone.

## Browser checks (Playwright, Chromium headless, scripts in `oxiterm-server/tests/browser/`)

`e2e.mjs` (cell and gui), `scroll.mjs` (cell, gui), `press.mjs` (cell, gui), `fit.mjs` (gui, 360x800 DPR 2, 18 pages:
all ARIA elements inside the canvas), `drag.mjs`. The one `scroll.mjs` failure at 360x640 is the script's tap
coordinates for the features page, not a bug.

## Needs the owner's phone

The Android keyboard actually opening (headless Chromium has none; iOS Safari too), the feel of the swipe step
(3 rows per `3*cellH` px, no momentum), long-press drag of a draggable target, and a phone that still has the old page
cached. The server on 192.168.1.155 is `target/release`: rebuild with `cargo build --release -p oxiterm-cli` and restart.
