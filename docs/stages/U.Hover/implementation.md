# Stage U.Hover — `:hover`, sub-cell drag, pointer caret, fractional `.riv` (web-client & terminal parts; implementation notes)

## Summary

Implemented the `:hover` pseudo-class across the TCSS parser/cascade, `oxiterm-core`, SSH terminal negotiation (`1003h`), and the web client, together with sub-cell GUI drag deltas, pointer-press caret placement on `<input>`, and fractional-rect `.riv` hover/click hit-testing. The native `winit` client part waits for stage 5.4.

## What changed

1. **TCSS `:hover` grammar, parser, and cascade (`oxiterm-proto/src/dom.rs`, `oxiterm-renderer/src/parser/tcss.rs`, `docs/tcss-reference.md`):**
   - Added `Node::hover_style: Option<Box<ComputedStyle>>` (default `None`, skipped when unused — zero cost and zero diff for pages without `:hover`).
   - Added `PseudoClass::{Hover, Unknown(String)}` and `Selector::Pseudo(Box<Selector>, PseudoClass)` in `tcss.rs`, plus comma-separated selector lists (`selector ( ',' selector )*`). Unrecognized pseudo-classes (e.g. `:focus`) are parsed and ignored without aborting subsequent rules.
   - `apply_styles_for_mode` computes `node.hover_style` only when at least one active `:hover` rule matches the node, applying CSS specificity order: `Tag (0,0,1) < Class (0,1,0) < Tag:hover (0,1,1) < Class:hover (0,2,0) < Id (1,0,0) < Id:hover (1,1,0) < Inline (1,0,0,0)`. Works with `@media (render: tui|gui)`.
   - Documented the formal EBNF selector grammar, `:hover` ancestor matching, specificity order, and unknown pseudo-class handling in `docs/tcss-reference.md`.

2. **Core hover tracking, sub-cell drag, `<input>` caret, fractional `.riv` (`oxiterm-core/src/event_loop.rs`, `oxiterm-renderer/src/render/cache.rs`):**
   - Added `EventLoop::hovered_node`, `hovered_chain`, and `update_hover(hit)`: matches the deepest hit-tested node and its ancestor chain up to root, swaps `node.style` ↔ `node.hover_style` (restoring animation baselines before swapping and syncing transitions afterward so `:hover` transitions animate), and marks only changed nodes dirty.
   - Hover-only `MouseAction::Move` events suppress redundant renders when neither `:hover` styles nor `.riv` hover state changed, and gate renders on changes through `EventThrottle::check_input`.
   - Sub-cell drag deltas: extended `DragState` with `start_point`, `initial_left_f`, `initial_top_f`; in `RenderMode::Gui` with fractional `0x03` pointers, `node.style.left`/`top` move by exact fractional deltas while `drag-state-x`/`y` stay rounded integers. TUI (`0x02`) integer drag behavior is unchanged.
   - Pointer caret on `<input>`: clicking an `<input>` focuses it and sets `EventLoop::input_caret` from the clicked column offset (`round` in fractional GUI mode, `floor` in cell mode); `apply_key_to_focused_input` inserts and backspaces at the caret index when set, resetting `input_caret` to `None` on keyboard focus navigation or document swap.
   - `.riv` fractional hit-testing: `update_interactive_animations` now tests `hit_point` against the exact fractional layout rect `[x, x+w) x [y, y+h)` (identical to integer cells on TUI rects) and `PlaybackRegistry::set_hover` returns `bool` when hover changed.

3. **Terminal backend (`oxiterm-server/src/ssh/negotiator.rs`, `oxiterm-proto/src/input/decoder.rs`):**
   - Switched `enable_sgr_mouse` from `\x1b[?1002h` to `\x1b[?1003h` (any-event mouse motion tracking) paired with `\x1b[?1006h`; `AnsiFrameSink::cleanup` already sends `\x1b[?1003l`.
   - Verified SGR `1003h` no-button motion decoding (`\x1b[<35;col;rowM` → `MouseButton::None`, `MouseAction::Move`).

4. **Web client (`oxiterm-server/assets/index.html`, `oxiterm-server/assets/web_coord_tests.js`):**
   - `onMouseMove` now sends throttled (16 ms) pointer move events even when no button is pressed (`button = 5`, `action = 2`), and allows sub-cell drag deltas (`>= 0.05` cells) in GUI mode.
   - Added `onMouseLeave` on `<canvas>` to send an out-of-viewport move (`(-1, -1)` in GUI `0x03`, `(65535, 65535)` in cell `0x02`) so hover clears cleanly when the pointer leaves the canvas.

5. **Clippy cleanups in test targets:**
   - Fixed pre-existing Rust 1.98 clippy lints in `oxiterm-proto/src/input/wire.rs` and `oxiterm-renderer/tests/{text_shaping,clickable_ambiguous_width,test_rlottie,display_list_equivalence,font_tui_identity,bad_actor_76,golden_cells}.rs`.

## Review additions (Claude, after the Gemini snapshot)

- Bug fixed: a drag (and state-bound `left/top/width/height/opacity/z-index`) wrote only `node.style`,
  which is the `:hover` copy while hovered, so the node snapped home when the pointer left. Writes are
  now mirrored into `node.hover_style` (`oxiterm-core/src/event_loop.rs`). Test
  `test_drag_on_hover_node_keeps_offset_after_leave` (fails without the fix).
- Verified: the cascade only runs at parse time and `update_doc` clears `hovered_chain`, so a page
  swap / mobile flip cannot leave a node listed as swapped; `<for>` expansion never frees arena slots.
- Verified: the GUI off-grid point `(-1, -1)` hits nothing (negative layout point) and the cell sentinel
  `(65535, 65535)` with any scroll offset saturates, no overflow. Test
  `test_off_grid_pointer_sentinels_clear_hover`.
- Known limit: SSH (1003h) has no pointer-leave report, so `:hover` stays on the last cell the pointer
  crossed until it re-enters the window (the web client sends the off-grid move on `mouseleave`).
- Touch (7.4) sends the same off-grid move after a tap so `:hover` never sticks to a finger.

## Files touched

- `oxiterm-proto/src/dom.rs`
- `oxiterm-proto/src/input/decoder.rs`
- `oxiterm-proto/src/input/wire.rs`
- `oxiterm-renderer/src/parser/tcss.rs`
- `oxiterm-renderer/src/render/cache.rs`
- `oxiterm-renderer/tests/{text_shaping,clickable_ambiguous_width,test_rlottie,display_list_equivalence,font_tui_identity,bad_actor_76,golden_cells}.rs`
- `oxiterm-core/src/event_loop.rs`
- `oxiterm-server/src/ssh/negotiator.rs`
- `oxiterm-server/src/event_loop_trace.rs`
- `oxiterm-server/assets/index.html`
- `oxiterm-server/assets/web_coord_tests.js`
- `docs/tcss-reference.md`

## Tests added

- `oxiterm-proto`: `input::decoder::tests::test_sgr_1003h_hover_motion_decodes_button_none_move`.
- `oxiterm-renderer`: `parser::tcss::tests::test_hover_selector_parsing_and_specificity`.
- `oxiterm-core`:
  - `event_loop::tests::test_hover_enter_leave_ancestor_and_throttle`
  - `event_loop::tests::test_gui_sub_cell_drag_deltas`
  - `event_loop::tests::test_pointer_press_places_input_caret_for_insert_and_backspace`
  - `event_loop::tests::test_riv_hover_and_click_on_fractional_rect`
- `oxiterm-server`: `event_loop_trace::trace_hover_tui` and `event_loop_trace::trace_hover_gui` (full `Run` trace tests verifying base → hover enter (target + ancestor) → hover leave in both cell and display-list modes).
- `oxiterm-server/assets/web_coord_tests.js`: assertions verifying hover moves without button down and `onMouseLeave`.

## Gate counts (at stage completion)

Final run after the Claude review (default features, `cargo test -p <crate> --no-fail-fast`):

- `oxiterm-proto`: 29 passed (21 + 8), clippy clean.
- `oxiterm-renderer`: 191 passed (168 unit + 23 integration incl. the 72 TUI goldens), clippy clean.
- `oxiterm-core`: 106 passed (99 unit + 4 `core_boundary` + 3 `local_vs_thin`), clippy clean.
- `oxiterm-web`: 48 passed (31 + 7 + 7 + 3), clippy clean.
- `oxiterm-server` (default features): 195 passed (167 lib + 10 + 9 + 3 + 4 + 2 integration), clippy `--all-targets` clean.

## Not done / Deferred

- Native `winit` client `:hover` wiring waits for stage 5.4 (explicitly out of scope for this stage).
- Server tests ran against main's prebuilt wasm bundle (see U.Idle notes).

## Baselines that would change

- None. All 72 TUI golden baselines in `oxiterm-renderer/tests/golden/` and all 18 trace baselines in `oxiterm-server/tests/traces/` pass unchanged.
