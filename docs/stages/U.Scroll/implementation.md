# Stage U.Scroll: scrolling boxes and the bottom anchor (implementation notes)

Roadmap: [oxiui.md, U.Scroll](../../roadmap/oxiui.md#s-u-scroll). User-facing reference: [tcss-reference.md section 5b](../../tcss-reference.md). First user: the AI chat demo ([U.ChatDemo](../U.ChatDemo/implementation.md)).

## 1. What was built

`overflow-y: hidden | scroll | auto` and `scroll-anchor: auto | end` on a `<box>`, the same in cell mode (SSH, web cell), GUI mode (display list) and local mode (the same core in the browser). `overflow` is accepted as an alias of `overflow-y`; there is no `overflow-x`.

| Piece | Where |
|---|---|
| Style fields `overflow_y`, `scroll_anchor` (serde default) | `oxiterm-proto/src/style.rs`, parsed in `oxiterm-renderer/src/parser/tcss.rs` |
| Layout: scroll state, clipping, culling, scroll chain, reveal | `oxiterm-renderer/src/layout/engine.rs` (`apply_scroll`, `scroll_chain`, `scroll_box_by`, `reveal_in_boxes`) |
| Result data: `LayoutResult::clips`, `LayoutResult::scroll_boxes` (`ScrollBoxInfo`), clip-aware `HitTester` | `oxiterm-renderer/src/layout/types.rs` |
| Painting: `PushClip` / `PopClip`, scrollbar items, text row trim | `oxiterm-renderer/src/render/build.rs` |
| Cell sink: a clip stack honoured by every write | `oxiterm-renderer/src/render/cell_sink.rs` |
| Input routing, keys, focus reveal, overlays | `oxiterm-core/src/event_loop.rs` |
| ARIA mirror: visible part only, clip in the cache key | `oxiterm-a11y/src/lib.rs` |

## 2. Design

**Scroll lives after the solve, not in Taffy.** A scroll box is a normal flex container to Taffy except for two style facts: `Overflow::Scroll` (so its automatic minimum height is 0 and the box may be shorter than its content) with `scrollbar_width = 1` (a reserved column on the right), and `flex-shrink: 0` on a clipping box that has an explicit height and on its direct children (they keep their natural height). The Taffy tree therefore never sees an offset: a wheel notch changes nothing the reconcile looks at, so the next `compute` is a quiet incremental call (test `a_scroll_only_frame_is_a_quiet_incremental_solve`) and the content of a long transcript is laid out once, not per frame.

`LayoutEngine::compute` solves and flattens as before into the "natural" layout, then `apply_scroll` runs only when some node clips:

1. For every clipping box: the viewport (inside the border, minus the scrollbar column), the content height (bottom of the lowest in-flow descendant, nested clipping boxes count as their own rectangle, plus bottom padding) and the maximum offset `ceil(content - viewport)`.
2. The state step. State per box is `{ offset, pinned }` in the engine. A `scroll-anchor: end` box that is `pinned` takes `offset = max`; every other box keeps its requested offset clamped to `0..=max`. After the step `pinned = offset >= max` (initially `true` for `end`). User scrolling sets the offset and recomputes `pinned` the same way, so scrolling up un-pins (new content does not move the view) and scrolling back to the end re-pins.
3. A top-down walk shifts the content of each box by minus its offset (nested boxes add up), records the clip rectangle of every node inside a box (the intersection of the enclosing viewports) and **removes nodes that lie wholly outside their clip** from `nodes` and `paint_order` (a node stays when it or any descendant shows). `position: fixed` subtrees are not shifted or clipped.
4. `total_height` is recomputed from what remains, a clipped node counting up to its clip: the page does not grow with the hidden content, and centering does not move.

Culling is what bounds the cost: painting, hit testing, the ARIA mirror and the wire only ever see the visible nodes (100 messages of which 3 show cost 3 nodes). The unscrolled layout is kept (`natural`) for revealing a node.

**One mechanism for every client.** The display-list builder emits `PushClip` before the first node of a clip and `PopClip` when the clip changes (never nested: a node's clip already is the intersection), and a scrollbar as two `Fill` items (track, thumb) after the last descendant of the box, in the gutter column. The cell sink got a clip stack (`PushClip` was reserved and ignored before; with no clip pushed every write is unchanged, so no existing golden moved). Web, GPU and framebuffer sinks already honoured the items. Because the scrollbar and the clips are display-list items, the terminal, the GUI canvas and local mode cannot disagree. In cell mode text rows outside the clip are dropped from the item (bounded wire size); proportional runs keep their glyphs (their face/cluster tables index them) and rely on the client clip.

**Input.**

* Wheel (`MouseInput` cell or `PointerInput` fractional, desktop wheel and touch drag alike: the touch client already sends wheel notches at its start point): the point is mapped to layout space, hit-tested with clipping (so a fixed bar on top is hit first), and the scroll chain (scrollable boxes on the path from the root to the hit node, innermost first) is walked: the first box that can still move that way takes the notch (3 rows), else the page. Non-finite coordinates never reach a box. Notches between two frames add up (the pending offset is read from the engine state, not from the last frame).
* PgUp / PgDn: `preprocess_key` now maps them to `ScrollUp/Down` even while an input has the focus (they are never text; before, they did nothing there). Target: the box around the focus, else the box under the pointer, else the first box of the page when the page itself cannot move that way. A box scrolls one view minus a line; at its end the page takes over.
* Arrow Up / Down: a box without any focusable node inside, hovered or holding the focus, scrolls one line; otherwise the arrows move the focus as before.
* Focus moved into a box (Tab, arrows): `reveal_in_boxes` scrolls every scrollable box around the new focus just enough, once per focus change.
* Overlays: the focus ring only draws while its row is inside the clip; media inside a box must lie wholly inside it (the browser overlay is not clipped by the display list).

**Offsets and hostile input.** Offsets are `u16` cells clamped to `0..=max` at every use; `scroll_box_by` uses `i64` arithmetic with a clamp; NaN / infinite / huge pointer coordinates are dropped before routing; extents are saturated at `u16::MAX`. The state map is bounded (pruned beyond `4 * boxes + 64` entries) and cleared by `reset_layout_and_scroll`.

## 3. Chat demo

Both pages show the whole conversation in `.chatbox { height: 13 (desktop) | 11 (phone); flex-direction: column; overflow-y: scroll; scroll-anchor: end }` above the fixed input bar. `host:ui` has no list setter, so there are 100 slots `m1..m100` (one `<text>` per message, oldest first) instead of the old six slots with the last 500 bytes each. `chat.oxs` keeps at most 100 messages and about 40000 bytes (page state holds 64 KiB in all, one value 16 KiB): the oldest messages are dropped first (always keeping the newest question and its answer), a message is cut for display past 15000 bytes, and a streamed chunk rewrites only the slot of the answer being written. The box ends above the bar: `position: fixed` sits where the flow ends, so the chat screen has an explicit height (header 3 + padding + hint + box + status + padding = 21 rows).

## 4. Tests

| Test | What it covers |
|---|---|
| `oxiterm-renderer/tests/scroll_box.rs` (11) | box height and natural content height, goldens (`tests/golden_scroll/`) at bottom / top / middle with the scrollbar column, clipped content neither painted nor hit, anchor follows growth only at the bottom and holds a scrolled-up view (200+ appends), clamping of every offset request, no bar for short content, display list balanced clips and `CellSink` reproduces the cell buffer in TUI and GUI, bounded glyph count, a scroll-only frame is a quiet solve, nested boxes and chain order, reveal, one tall text scrolled to its last line |
| `oxiterm-core` `event_loop::tests::test_*` (9) | wheel routing box -> page chaining, notches between frames, clicks on visible vs clipped rows, hostile pointers (NaN, infinities, 1e30, `u16::MAX`), PgUp/PgDn with an input focused, hover preference, arrows, reset on a new page |
| `oxiterm-core/tests/chat_demo.rs` | a 200-line streamed answer stays in view after every chunk, scrolling up holds the view while 30 more lines arrive, the whole answer is reachable (wheel to the top), follows again at the bottom, the 100-message window, a 15000-byte cut, the phone page |
| `oxiterm-core/tests/local_vs_thin.rs` | a scroll box in GUI mode: clips and bar survive the wire bit-exactly, glyph hits agree, the wheel scrolls the box and not the page, clipped rows are not on the wire |
| `oxiterm-a11y` | a node cut by a clip is reported as its visible part, the cache key sees the clip |
| `oxiterm-server/tests/browser/chat_demo.mjs` | Chromium against the mock Gemini server: 10 turns scroll the first out of view, wheel (or touch drag with `OXI_PHONE=1`) over the box shows it again, a 90-line streamed answer moves the picture, a scrolled-up view stays still while it arrives; `OXI_GUI=1` for the GUI renderer |

## 5. Not done / noted

* No horizontal scrolling, no scroll snap, no scrollbar dragging or clicking (the track is drawn, not interactive), no "new messages" indicator (optional in the brief).
* A script cannot read or set a box's offset.
* The scroll offset is whole cells; in GUI mode there is no smooth sub-cell scrolling.
* A media element partly inside a box is hidden until it fits.
* The page-level scroll indicator and the wheel step (3 rows) are unchanged.
