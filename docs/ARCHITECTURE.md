# OxiTerm Architecture

This document details the architecture of the OxiTerm system — a TUI (Terminal User Interface) framework operating in a Server-Side Rendering (SSR) model — and of what grew on top of it: the portable core and local mode (§10) and the OxiScript toolchain (§11).

---

## 1. THTML (Terminal HTML)

The THTML markup language is used to declaratively describe the structure of the terminal interface.
* **`<screen>`**: The implicit top-level container (root) of the document, representing the entire terminal workspace.
* **`<box>`**: A universal layout container (equivalent to `<div>`). Supports full Flexbox positioning.
* **`<text>`**: Represents text content. Supports word-wrapping (`wrap: word`, resolved via Taffy measure functions so height follows the wrapped width), Unicode characters, double-width characters (e.g. CJK), and emojis.
* **`<input>`**: An interactive text field for keyboard character input.
* **`<button>`**: A focusable button that triggers action events.
* **`<img>`**: Embeds SVG vector graphics (`.svg`), Lottie animations (`.json`), and interactive Rive controls (`.riv`). Vector graphics are rasterized in real-time to pixels using `resvg` and `tiny-skia` libraries, and then transmitted using the terminal's graphics protocol.
* **`<video>`**: Enables smooth video playback (`.mp4` and others). Video frames are decoded and rasterized in the background using the `ffmpeg` tool.
* **`<for>`**: A loop template. Its single child is cloned once per element of a `List` state value named by the `each` attribute; `{item}` in the template's text is substituted per iteration, and the block re-expands reactively on state change.
* **`<diagram>`**: Renders Mermaid flowchart diagrams as character cell grids with `minimap`, `crop`, and `fit` preview modes.

---

## 2. TCSS (Terminal CSS)

TCSS is a simplified CSS dialect tailored for character grids.
* **Units:** Dimensions (width, height, margin, padding) are expressed as integers representing character cells.
* **Layout:** Supports Flexbox (directions, alignment, gaps).
* **Colors:** Supports TrueColor (24-bit RGB), 256-color ANSI palette, named colors, and special values (`reset`, `transparent`).
* **Borders:** Generated using Unicode semigraphics (Box Drawing Characters) in the following styles: `single`, `double`, and `rounded`.

---

## 3. SSR Rendering Pipeline (Server-Side Rendering)

The process of generating the frame and sending it to the client proceeds in the following steps:

```mermaid
graph TD
    THTML[THTML File] --> Parser[nom THTML Parser]
    Parser --> AST[AST Tree / DOM Arena]
    CSS[TCSS Rules] --> Cascade[Style Application & Cascade]
    AST --> Cascade
    Cascade --> Layout[Taffy Layout Engine]
    Layout --> Render[Render to CellBuffer]
    Render --> Diff[Diffing & ANSI Generation]
    Diff --> Transport[SSH/WS Client Transport]
```

1. **THTML Parsing:** The parser, based on the `nom` library, builds a DOM tree inside an optimized memory arena (`DOM Arena`), filtering and sanitizing dangerous tags and attributes.
2. **Style Cascade:** TCSS rules from the `<style>` block and inline `style` attributes are applied to nodes in a single cascade pass, resolving priorities (tag < class < id < inline).
3. **Layout Calculation (Layout Engine):** The **Taffy** engine calculates the final positions and sizes of each element on the terminal grid. At this stage, `bind-show` conditions are evaluated — invisible nodes are marked as `Display::None` and consume no space.
4. **Rendering to Buffer:** The built tree with calculated dimensions is drawn to a two-dimensional frame buffer (`CellBuffer`). Multimedia elements (SVG/Lottie/Rive/Video) are rasterized to pixels and compressed to Kitty/Sixel formats.
5. **ANSI Generation (Diffing Engine):** The final frame in the buffer (`DoubleBuffer`) is compared with the previous frame sent to the client. A minimal sequence of ANSI escape codes is generated to control the cursor and colors, dramatically reducing network overhead.

---

## 4. Transport Architecture

OxiTerm supports two independent TUI image distribution channels:
* **SSH Server (russh):** An asynchronous SSH daemon. It negotiates PTY parameters (window dimensions, `TERM`/`COLORTERM`, DA1, Kitty Graphics, SGR mouse) and captures input byte streams from the client, returning compressed ANSI diffs tailored to the session's resolved [`ArchaicLevel`](archaic.md) (`A0`..`A5`).
* **Archaic Mode (`A0`..`A5`, see [archaic.md](archaic.md)):** Graceful degradation across terminal eras (`A0` TrueColor/Unicode/Kitty/Sixel -> `A1` 256-colour -> `A2` 16-colour + CP437/Latin-1 -> `A3` VT100 monochrome attributes + DEC Special Graphics + ASCII luminance images + mouse-less static panels -> `A4` VT52-class plain ASCII without SGR -> `A5` dumb terminal/teletype: no escape bytes, the page printed as lines, numbered choices answered with a number + Enter, `oxiterm-core/src/teletype.rs`). Under owner decision O-25, `--archaic=<A0..A5|auto>` lets the server operator force a level while `TERM`/`COLORTERM`/DA1 are advisory client hints.
* **WebSocket Server:** Enables running OxiTerm applications directly in web browsers. The frontend is a custom Rust→WASM client (`oxiterm-web`, class `WebTerminal`) that decodes the server's binary cell-diff stream and paints it onto an HTML `<canvas>` — it does **not** use xterm.js. Raster/SVG/Lottie/video media is overlaid as positioned DOM elements above the canvas (`#media-layer`, fed by `0x20` bytes and `0x21` positions); the procedural Rive widget and `<diagram>` are drawn into the cells themselves (see section 7c).

---

## 5. Resilience and Optimizations

OxiTerm's performance and stability in a network environment rely on several key mechanisms:
* **Resilient Reactor Thread (RRT):** A dedicated, non-blocking OS thread used to read user input from SSH. The RRT parses the raw byte stream into keyboard and mouse events (Kitty/SGR) using the `InputStateMachine`, preventing the event loop from blocking and mitigating DoS attacks (e.g., excessively long escape sequences are rejected in `sanitize_frame`).
* **Dynamic Ticking Loop:** The core's step API reports when `tick` must run next (`EventLoop::next_deadline`): every 16 ms (about 60 FPS) while an animation, a drag or SSH media is active, at a pending debounced resize expiry (`ResizeDebouncer::due_at`), or at the frame-limiter slot when a render is owed; otherwise `None` so an idle session sleeps with zero periodic timer wake-ups (the server driver sleeps until the 600 s SA-10 idle expiry; browser local mode schedules no `setTimeout`).
* **Dual-Tier Graphic Cache:**
  - `SvgCache`: Stores once-parsed `usvg::Tree` vector structures to avoid repeating expensive XML parsing.
  - `AssetCache`: Stores pre-compressed Sixel/Kitty graphic byte streams matching the current frame resolution, bypassing the entire rasterization process when there are no changes.
* **Synchronized Updates (BSU/ESU):** Prevents screen tearing by wrapping ANSI diff packets in the terminal frame synchronization protocol (`\x1b[?2026h` / `\x1b[?2026l`).
* **Predictive Local Echo:** A server-side text prediction buffer (`SessionState`, event loop) that echoes typing in `<input>` fields before the application state round trip finishes. It is not a client-side layer; adaptive switching on round-trip time is not implemented (decision recorded in U.Term).
* **Backpressure (Congestion Control):** A bounded frame channel (`BoundedFrameChannel`). Slow client terminals that cannot keep up with receiving diffs cause safe frame dropping on the server, preventing memory leaks.
* **Scrollback Buffer Clearing:** Upon startup and resize, a `\x1b[3J` sequence is sent to clear the client's scrollback history, preventing graphic artifacts.

---

## 6. Accessibility

When launching the server with the `--a11y` flag, the engine switches to the **LinearFrameSink** mode:
* Instead of a two-dimensional ANSI buffer, the document is rendered as a linear text tree, ideal for screen readers.
* The `oxiterm-a11y` crate exposes an AT-SPI/D-Bus API surface (`DBusBridge`, `register_at_spi`, `update_focus`), but **the transport layer is not yet implemented** — no D-Bus connections are established at runtime. The API is a skeleton for future integration with speech synthesizers and Braille displays. The linear `--a11y` sink is what SSH users get today; AccessKit for the native window is stage 5.7 and the open question of an AT-SPI tunnel for SSH users is U.A11y in [roadmap/oxiui.md](roadmap/oxiui.md).

**GUI web clients (`?gui=1`, display-list sessions) get an ARIA mirror.** The canvas is opaque to screen readers, so the server also sends the accessibility tree as JSON (`0x37`, see §7b) and the client renders it as transparent, non-`display:none` DOM positioned over the canvas (buttons as `<button>`, inputs as `role="textbox"`, images as `role="img"`, labelled groups as `role="group"`, the root as a labelled region). Keyboard focus stays on the canvas, which carries `role="application"`, `aria-owns` and `aria-activedescendant` pointing at the mirrored focused element; an `aria-live="polite"` region announces focus changes. A click dispatched on a mirrored button by assistive technology is translated into a mouse press + release at the centre of that node. The text of `<input type="password">` is never sent.

---

## 7. Mobile Responsive Support

OxiTerm features a unified, client-driven responsive design system:
* **Single Client Interface:** The web server serves a unified responsive `index.html` at `/` for all devices. Path-based redirections, multiple HTML documents (`index_mobile.html`), and cookies have been fully removed.
* **Client-Side Classification:** The browser client determines its device classification based on viewport size. Screen widths under `800px` are classified as mobile.
* **Viewport Sync Protocol:** 
  - **Initial Sync:** On WebSocket connection, the client sends a `0x11` binary viewport configuration message containing the initial mobile status flag (`1` for mobile, `0` for desktop).
  - **Dynamic Resize:** If the physical window is resized across the `800px` threshold, the client sends an updated `0x11` message.
* **Server-Side Hot Swap:** When the server receives a `0x11` message, it stores the mobile status in `ClientSession::is_mobile` and issues a `SwitchViewport(is_mobile)` event to the event loop. The event loop reloads the current page layout in real time.
* **Dynamic Template Resolution:** During page loading, the resolver checks if a mobile variant (suffixed with `_mobile.thtml`) exists on disk. If found and `is_mobile` is true, the mobile variant is served; otherwise, it gracefully falls back to the default desktop layout.
* **Mobile-Optimized Layouts:** Mobile templates target a standard PTY grid of `48x30` cells, featuring stacked visual hierarchies and larger interaction tap targets.

---

## 7b. Display-List Protocol (OxiUI phase 3a/3b)

Web clients may opt in to receive a `DisplayList` per frame instead of cell diffs (see [roadmap/oxiui.md](roadmap/oxiui.md); the Phase 0-7 narrative is in [history/oxi-ui-plan-history.md](history/oxi-ui-plan-history.md)). Since phase 3b the session's layout engine runs in `RenderMode::Gui` for such clients (fractional rects, origins and sizes; it switches back to Tui when the flag is reset), and the builder keeps that geometry instead of snapping it. The client paints with vector primitives. Wire version 2 is the baseline; version 3 (Phase 6.4, proportional text) is negotiated per connection. Clients that do not opt in, and SSH, are unaffected.

**Negotiation (client to server):** `0x12 <caps:u8>`. Bit 0 (`0x01`) = "display list". Bit 1 (`0x02`) = "wire v3" (positioned proportional glyph runs; only meaningful with bit 0; the GUI client sends `0x12 0x0b`). Bit 2 (`0x04`) = "text fields" (`0x38` geometry frame for cell sessions). Bit 3 (`0x08`) = "text commit" (`0x04` UTF-8 text-commit frame; cell client sends `0x12 0x0c`, GUI client sends `0x12 0x0b`). The server stores `SessionState::display_list_v3` (reachable as `ClientSession::display_list_v3`) for bit 1 (reset on every new connection like the rest, and only used to pick the wire version), `text_fields_client` for bit 2, `text_commit_client` for bit 3, and stores `ClientSession::display_list_client`, emits `InputEvent::SetDisplayList(on)`, and the event loop reparses the current page with `RenderMode::Gui` (`@media gui` rules apply) and re-renders. All later page loads use the same mode. The capability is **per connection**: it is reset to cell diffs on every new connection, reattach or takeover (re-parsing the page in TUI mode if it was set), and the client must resend `0x12` each time. A `0x12` from a superseded connection is ignored. Clients should send `0x12` **before** their first `0x10`: the handshake then already knows the mode, so the page is parsed in GUI mode from the start and the first frame is a display list (no cell frame first). A `0x12` sent after the first `0x10` still works, but the client briefly sees a cell frame before the switch.

**Fonts and the cell (Phase 6.1).** In GUI mode the cell is defined by the server's bundled mono face, never by the client's own monospace font. Before opening the WebSocket a GUI client fetches `GET /oxiui/fonts.json` (`cell_w_px`, `cell_h_px`, `font_size_px`, `faces[{id, family_name, url_path, license_path}]`; today 9.6 x 20 px at 16 px), loads each face under its `id` (`oxi-mono`, `oxi-sans`) with the FontFace API from `GET /oxiui/fonts/<id>.ttf` (long-lived cache; OFL text at `/oxiui/fonts/LICENSE-<id>.txt`), and derives cols/rows (device-pixel rounded), painting and pointer mapping from that cell. The WebSocket handshake is unchanged. If the fetch or a font load fails the client falls back to measuring its own monospace and warns in the console.

**Frames (server to client):** `0x36` followed by a **zlib** stream (RFC 1950, i.e. browser `DecompressionStream('deflate')`) of `wire::encode(list)`. (`0x30` was already taken by the page announce, so the display list uses `0x36`.) A frame is sent only when the encoded list differs from the last one sent; after a (re)attach the next frame is always sent. No cell-diff frames (`0x01..`) are sent to such a session. `0x20`/`0x21` media messages, `0x30` page announce, `0x32`..`0x35` notices and `0xFF` are unchanged.

**ARIA mirror (`0x37`, phase 3c):** server to client, `0x37` followed by UTF-8 JSON, sent only to display-list sessions, right after the display list of the same frame and only when the bytes differ from the last one sent (reset on epoch change/reattach like the list):
`{"v":1,"focus":<node id|null>,"nodes":[{"id":u32,"role":"button|textbox|img|group|text|application","label":"…","value":"…"|null,"x":f32,"y":f32,"w":f32,"h":f32,"children":[…]}]}`.
Geometry is in the same logical cell units and absolute coordinates as the display list (centering and scroll applied; `position: fixed` nodes use the unscrolled origin). Nodes without a layout rect (hidden by `bind-show`/`display: none`) are dropped with their subtrees, unlabeled empty containers are pruned, a button's text children are folded into its label, and `value` is always `null` for `<input type="password">`. Built by `oxiterm_a11y::build_aria_json`; sent via `FrameSink::send_a11y`.

**Inflated payload** (`oxiterm-renderer/src/render/wire.rs`, all little-endian):

| Element | Layout |
|---|---|
| list | `version:u8` (`2` or `3`; the decoder accepts both), `count:u32`, then `count` items; no trailing bytes. `wire::encode` always writes 2. `wire::encode_for(list, max)` writes 3 only when `max >= 3` **and** the list holds a shaped run (tag `9`); every other list is byte-identical v2 for every client, so pages with only default-font text never change on the wire. |
| colour | `0` (Reset) \| `1 r g b` (TrueColor) \| `2 idx` (Color256) |
| rect | `x:f32 y:f32 w:f32 h:f32` |
| f32 | little-endian IEEE-754; NaN and infinities are rejected by the decoder |
| char | `u32` Unicode code point |
| mods | `u8`: `1` bold, `2` underline, `4` italic, `8` skip (grid cells only; wide-glyph trailer, do not draw) |
| `1` Fill | `node:u32 rect radius:f32 fg bg` : cells in `rect` become `' '` with `fg`/`bg` |
| `2` Border | `node:u32 rect radius:f32` + 8 chars (`top_left top top_right left right bot_left bot bot_right`) + `fg bg` |
| `3` Text | `node:u32 origin_x:f32 origin_y:f32 clip:rect fg bg mods:u8 n:u32` + `n` x (`x:f32 y:f32 ch:char advance:f32`); glyph positions are relative to `origin` |
| `9` TextRun (v3 only) | `node:u32 origin_x:f32 origin_y:f32 clip:rect fg bg mods:u8` (as tag 3), then `face:u8` (`0` mono, `1` sans = FontBundle `oxi-mono`/`oxi-sans`) `size_px:f32 line_height:f32 baseline:f32`, `n:u32` + `n` x (`x y ch advance`, as tag 3), `nf:u32` + `nf` x (`glyph:u32 face:u8`) = glyphs drawn in another face (fallback, e.g. box drawing inside sans), `nc:u32` + `nc` x (`glyph:u32 len:u32 utf8*len`) = cluster text of glyphs that cover more than their `ch` (ligature `ffi`, base + combining mark). Both tables are strictly ascending by glyph index, indexes `< n`; any violation, invalid UTF-8 or a non-finite float is a decode error. |
| `4` Legacy | `node:u32 rect` (never sent by the server; replaced by CellGrid) |
| `5` PushClip | `rect` |
| `6` PopClip | (empty) |
| `7` CellGrid | `rect n:u32` + `n` x (`ch:char fg bg mods:u8`), row-major, `n = w*h`; paint verbatim |
| `8` Path | `node:u32 n:u32` + `n` commands + `fill_flag:u8` (`0` none, `1` + colour) + `stroke_flag:u8` (`0` none, `1` + colour + `width:f32`) |
| path command | `op:u8` + f32 operands: `0` MoveTo `x y`; `1` LineTo `x y`; `2` QuadTo `cx cy x y`; `3` CubicTo `c1x c1y c2x c2y x y`; `4` Close (no operands). Any other op is an error. Flags other than 0/1 are errors. |

**Units (v2).** Everything is in logical cell units. `Fill`/`Border` `radius` (0 = square) and the Path stroke `width` are measured along the horizontal axis: a GUI painter multiplies them by the cell width in pixels. Path x/y coordinates are absolute and scale by cell width and cell height respectively. `rect`s and text `origin`/`clip` may be fractional; glyph `x`/`y` offsets inside a default-font text run remain whole cells (text wraps against `floor(inner width)` columns); shaped runs carry fractional offsets (below). The cell sink (and so the TUI) ignores `radius` and `Path` completely; they are GUI-only. `radius` comes from the TCSS `border-radius` property.

**Shaped text runs (Phase 6.4).** In GUI mode a text leaf or button whose font is not the root default (mono, 16 px, 20 px line) is emitted from the layout engine's stored shaped layout as one `Text` item with `shaped: Some(ShapedRun)`. Units are the reference cell (9.6 x 20 px): glyph `x` = `px / 9.6` from the item origin, glyph `y` = the **top of its line box** (`line top px / 20`, so `floor(y)` is the row the line starts in), `advance` = `px / 9.6`, line box height `line_height` cells, the baseline of every line at `y + baseline`. `ch` is the first char of the glyph's cluster. A client paints each glyph (or its cluster string) in its face at `(x, baseline)` with `font-size = size_px * (actual cell width / 9.6)`: the client rounds the cell to device pixels (9.5 px at DPR 2), and glyph size must scale with the same factor as positions. Only glyphs whose origin lies inside `clip` are emitted. Inputs, the caret and predictive echo never have a shaped run (cell path, password masking unchanged), and the TUI never shapes.

**v2 clients and shaped runs.** A client that did not announce bit 1 gets version 2 with every shaped run flattened deterministically (`wire::downgrade_v2`): one glyph per char, all chars of a cluster at the cluster's `x`/`y` (the first keeps the advance, the rest get `0.0`), face, size, baseline and line height dropped, `y` still the line top. The cell sink does the same for its own rasterization: each glyph's first char at `(floor(origin.x + x), floor(origin.y + y))`, nothing else.

**Input.** `0x02 <col:u16le> <row:u16le> <button:u8> <action:u8> <flags:u8>` is the cell event (1-based `col`/`row`, hit-tested at the centre of the cell); SSH and every non-display-list web client use only this, unchanged.

**Text commit (`0x04`), client to server (gated by `0x12` caps bit 3):** `0x04 <utf8...>` carries committed text (IME / paste / dictation) as a single message instead of one `0x01` key press per code point. Payloads are capped at 64 KiB (`65536` UTF-8 bytes); anything larger is truncated on a valid UTF-8 scalar boundary and triggers a visible `0x34` notice (never silently truncated). The server applies the text to the focused `<input>` as one edit, filtering control, BMP private-use (`U+E000..=U+F8FF`), and BMP non-character code points. Old clients that do not announce caps bit 3 continue sending `0x01` per character.

**Fractional pointer (`0x03`, Phase 6.5), client to server:** `0x03 <x:f32le> <y:f32le> <button:u8> <action:u8> <flags:u8>` (12 bytes). `x = (clientX - canvasLeft) / cellW`, `y = (clientY - canvasTop) / cellH`, where `cellW`/`cellH` are the client's own device-rounded on-screen cell, so the value is in the same reference-cell units as the layout and the display list. It is **0-based** (cell `(c, r)` covers `[c, c+1) x [r, r+1)`; no `+1` as in `0x02`), may be negative or past the viewport (a drag that left the canvas), and a non-finite coordinate or a message shorter than 12 bytes is dropped. `button`, `action` (`0` press, `1` release, `2` move) and `flags` (`1` shift, `2` ctrl, `4` alt) are `0x02`'s bytes. No caps bit: the GUI client of this build sends `0x03` for press, release, drag-move and wheel whenever `?gui=1`, and keeps `0x02` for everything else; a server answers `0x03` on a session that is not a display-list client by turning it into the `0x02` event of the containing cell, and `0x02` stays valid for display-list sessions (fallback). The ARIA-mirror click (`0x37` node activated by assistive technology) sends press + release at the exact centre `(x + w/2, y + h/2)` of the node.

**Hit-test rule.** The event loop maps the screen point into layout space by subtracting the centering offset and adding the scroll (both whole cells; the same transform `0x02` uses), then picks the top-most node, in paint (z) order, whose fractional rect contains the point, each rect half-open `[x, x+w) x [y, y+h)` (`LayoutEngine::hit_test_point`, `HitTester::find_node`). The cell event is the special case of probing the cell centre `(col + 0.5, row + 0.5)`, so on whole-number layouts (TUI, and `0x03` at cell centres) both give the same node. A point left of or above the page is negative in layout space and hits nothing. Consumers that need a whole cell take its floor (clamped at zero): drag start and deltas (`left`/`top` stay whole cells) and the `.riv` hover/click. The wheel is a line-step scroll; since U.Scroll it carries its position, which picks the scroll box under the pointer (see below); without a box under it the page scrolls.

Items are painted in list order, later items overwrite earlier ones. The first item is a full-viewport `Fill` (the page background), so a client may repaint from scratch each frame. `<diagram>` areas, the procedural Rive widget and session overlays (focus ring, predictive echo, scroll indicator) arrive as `CellGrid` items. Raster/SVG/Lottie/video nodes are **not** in the list: the client shows them as DOM overlays fed by `0x20`/`0x21` (see section 7c, which also records why the GUI keeps the overlay). Painting the list onto an empty cell buffer reproduces the cell frame exactly.

---

## 7c. Media across modes (Stage 7.6)

Every media node reaches the screen in every output; which part draws it is fixed per kind:

| Node | SSH (cell sink) | Web cell (default) | Web GUI `?gui=1` | Web local `?local=1` |
|---|---|---|---|---|
| `<img>` png/jpg/gif | Kitty, Sixel or half blocks | DOM `<img>` overlay | DOM `<img>` overlay | DOM `<img>` overlay |
| `<img>` svg | resvg to Kitty/Sixel/half blocks | DOM overlay | DOM overlay | DOM overlay |
| `<img>` lottie `.json` | rlottie frames, as above | lottie-web in the overlay | same | same |
| `<img>` `.riv` | procedural toggle (`render/rive.rs`) to Kitty/Sixel/half blocks | procedural toggle in half-block cells | real Rive in a DOM overlay (U.Rive); the toggle only for a file that fails the header check | same as GUI (core in the page) |
| `<video>` | ffmpeg frames | DOM `<video>` overlay | DOM overlay | DOM overlay |
| `<diagram>` | cells | cells | cells (a `CellGrid`) | cells (core reads the mounted `.mmd`) |
| `<canvas>` (8.Draw) | half blocks (A0), text fallback (A1-A5) | same | same, cells | same, cells (core in the page) |

* **Source resolution is one rule** (`oxiterm_proto::pathsafe::resolve_media`): a `src` is relative to the
  directory of the page that contains it; absolute paths, URL schemes, backslashes, NUL and percent-encoded
  `.`/`/`/`\` are refused; the result must stay inside the app base (lexically, and on disk for symlinks). The
  renderer, both loops of `WsFrameSink::sync_preamble` (bytes 0x20 and positions 0x21), the Rive click handler
  and the local-mode client all call it, so they cannot disagree again (they did until 7.6: the position check
  used the page directory, so `../assets/x.png` never got a position).
  Wire keys (0x20 bytes, 0x21 positions, local 0xE0 requests) are a 64-bit FNV-1a (`pathsafe::media_key`, 8 bytes
  little-endian after the tag) of the file's path relative to the app base, not of the raw `src`; bytes are read through
  `pathsafe::read_media_checked` (descriptor checks, 16 MiB cap, media types only, no hidden segments).
* **GUI uses the same overlay as the cell client** rather than image items in the display list. Reasons: no wire
  bump (v2/v3 stay byte-identical, `0x20`/`0x21` already exist), the browser decodes and scales SVG/PNG/Lottie/video
  natively and animates them without server frames, and local mode already worked that way. Known limits, both
  accepted: the overlay always sits *above* the canvas, so a `z-index` window drawn over a media node does not
  hide it; and `0x21` positions are whole cells while the GUI layout is fractional (the overlay snaps to the
  rounded content rect).
* **Media coordinate & clip wire format (`0x21`):** `[0x21]` (1 byte) soft-clears `#media-layer` before a coordinate refresh; `[0x21][key:u64le][x:i16le][y:i16le][width:u16le][height:u16le]` (17 bytes, screen cells) positions an overlay, optionally followed by a UTF-8 JSON tail (`MediaRenderInfo::encode_coords_message`). When the visible viewport for a media item is narrower than the full canvas — because the page scroll status bar occupies row `rows - 1` (`total_height > rows`), the node sits inside an `overflow-y` clip box (`layout.clips`), or an opaque `position: fixed` bar paints over part of it — the JSON tail carries `"c": [clip_x, clip_y, clip_w, clip_h]` in screen cells (omitted when full-canvas, keeping non-scrolling frames byte-identical). The client applies `"c"` via CSS `clip-path: inset(...)` on the overlay element so partially scrolled media never covers the status bar or fixed bars, and updates it on resize/DPR changes. Backwards-compatible both ways: older clients ignore `"c"` in the JSON tail, and newer clients without `"c"` fall back to full-canvas `#media-layer` (`overflow: hidden`) clipping.
* **Local mode** (`native-media` off, no file system): the core's app base is the empty path (a virtual root,
  lexical checks only). `LocalSession` emits `0xE0` fetch requests for media `src` and `<diagram src>`; the page
  fetches `/oxiui/local/asset/<rel>` and hands `.mmd` text to the core (`mount_asset`, kept in `VIRTUAL_FS`),
  which redraws. The asset route serves images/video always, and `.json`/`.mmd` only when an indexed page names
  that exact file as the `src` of an `img`/`video`/`diagram`.
* **Lottie player:** lottie-web "light" (MIT, SVG renderer), vendored in `oxiterm-server/assets/vendor/` and served
  same-origin at `/oxiui/vendor/lottie_light.min.js` (licence at `/oxiui/vendor/LICENSE-lottie-web.txt`); the page
  loads it lazily. No CDN. Static hosts that copy `index.html` must copy `oxiui/vendor/` next to it.
* **Rive player (U.Rive):** `@rive-app/canvas` 2.50.0 (MIT, Canvas2D renderer; `rive.js` + `rive.wasm`, sums in
  `oxiterm-server/assets/vendor/rive.sha256`, provenance in `PROVENANCE.txt`), served same-origin at
  `/oxiui/vendor/rive.js|rive.wasm|LICENSE-rive-canvas.txt` and loaded lazily the first time a `.riv` node is on
  screen. Only a **display-list client** (`session.display_list_client`: GUI, and local mode) gets a `.riv` node as media:
  the event loop puts it in `active_media` only when `Renderer::rive_overlay_playable` accepts the file
  (`render::rive::playable_file`: `oxiterm_proto::riv::validate` = header, size cap and first object must be the Backboard, cached per path/size/mtime; in local mode the file
  must be mounted in the virtual file system first), and the renderer then draws no cells for it
  (`TerminalProfile::rive_overlay`). Cell-mode web clients and SSH keep the procedural toggle, as does a GUI client
  for a file that fails the check. Wire: the `0x20` blob is the file (detected by the `RIVE` magic); the `0x21`
  position message of a `.riv` node carries, after its 17 fixed bytes, a UTF-8 JSON tail (`event_loop::rive_config`):
  `{"a": artboard, "s": state machine, "m": animation, "f": fit, "i": {input: value}, "x": 1}` (plus `"c"` when clipped, and `"r": 1` when a clipped `.riv` node has no other playback fields; older clients ignore unknown keys and the non-`.riv` tail). Input values come from the `rive-inputs` page keys and are part of the node's `MediaRenderInfo`, so a changed
  key re-sends the position; the client keeps the pooled Rive instance (same artboard/machine/fit) and applies only the
  values that changed. The runtime gets `RuntimeLoader.setWasmUrl(<same origin>)`, no fallback, no threads, no script
  fetch, `enableRiveAssetCDN: false`; `connect-src 'self'` backs that up. Pointer events reach the runtime because the
  slot (`.rive-slot`) takes the pointer inside its box (`#media-layer` is otherwise `pointer-events: none`);
  keyboard focus is handed back to the terminal canvas on `pointerdown`. Like every overlay it sits above `z-index`
  windows (the documented limit). Reduced motion (browser) and `OXITERM_STRICT_MOTION=1` (server) give a static frame; streamed sessions enforce the latter in the server, local mode via `strict_motion` in `pages.json` (client-enforced).
  Untrusted input: `.riv` is served only from the app base, up to 4 MiB, after `riv::validate` on both routes (the
  `0x20` sender and `/oxiui/local/asset/`), and in local mode `mount_asset` validates again before the core accepts it.
* **Regression net:** `oxiterm-renderer/tests/media_parity.rs` (cell sink per profile, traversal matrix),
  `oxiterm-proto` `pathsafe/media_tests.rs`, `WsFrameSink` stream test in `web.rs`,
  `oxiterm-web/tests/media_local.rs` (local session), and the headless browser matrix `scripts/media_matrix.mjs`
  (page x mode).

---

## 8. Session Lifecycle & Reconnection

OxiTerm manages connections separately from persistent interactive sessions:
* **Session Reattachment:** Browser clients can reattach to existing server-side sessions by presenting a unique session token in the first WebSocket message, `0x13 <token>` (1 to 128 visible ASCII characters). The server reads the first binary message before it picks a session: a resume message with a valid token of the same identity resumes, any other message is the first message of a new session, a connection that closes first opens none, and a client that stays silent for 10 seconds gets a new session. `0x13` later in the connection and `session` in the query string are ignored.
* **Connection Takeover:** If a second connection resumes a session that is still connected, the server registers the new connection and issues a `0xFF` control byte to the old connection. The old connection immediately terminates its socket and stops auto-reconnection attempts, avoiding contention between the two clients.
* **One Tab, One Session:** The client keeps the token (`0x32`) in `sessionStorage` and marks its history entries (`history.state.oxiTab`). A page load on a marked entry (reload, back, restored tab) resumes; an unmarked entry (link, typed address, new tab) drops the stored token. A duplicated tab copies both, so before its first connection a tab asks on the `BroadcastChannel` `oxiterm-tabs` whether a live tab holds the token and starts a new session if one answers within 200 ms. `session` in the page's address is removed unread.
* **Opened Number:** `?act=` (exactly one, six ASCII digits) is removed from the address and sent as `0x14 <6 digits>`. The server accepts it once and only on the connection that created the session, and queues `InputEvent::Opened`; the loop dispatches the action `opened` with `act` in the payload's state. The number is not stored in the session state and selects no page. With `?local=1` the client uses the thin GUI instead of local mode, because the event needs a server session.
* **Auto-Reconnection:** On accidental disconnection, the client enters an auto-reconnection loop with exponential backoff capped at 8 seconds.
* **Reattach Navigation:** If the `/ws` address of a resuming client names a different page (e.g., `?page=other.thtml`), the server validates the path and triggers a navigation event (`NavigateTo`) to synchronize the session state to the new page.

---

## 9. Retro Hardware & Desktop Environment ("OxiDE")

For a detailed blueprint on adapting OxiTerm as a standalone Desktop Environment (GUI/DE) for vintage and resource-constrained Linux hardware (direct `/dev/fb0`, DRM/KMS, raw TTY console, multi-window compositing, and D-Bus system integration), see [docs/retro-desktop-environment.md](retro-desktop-environment.md). The software sink `oxiterm-fb` is merged (stage 7.2); the console runner `oxide run` (stage 7.2b, in review, see [oxide-runner.md](oxide-runner.md)) is built on it; the desktop shell is stage U.OxiDE in [roadmap/oxiui.md](roadmap/oxiui.md).


---

## 10. Portable core and local mode (OxiUI phases 4 and 7)

The session logic lives in **`oxiterm-core`**: state, events and actions, animation, page loading from a `PageSource`, throttling and the event loop. It has no transport, threads, real clock or filesystem; hosts supply time and I/O. The event loop is driven either by `run()` (the server, with a blocking `EventSource`) or by the **step API** (`handle_event` / `tick` / `next_deadline`), which a browser, desktop or framebuffer host calls itself. `oxiterm-server` re-exports the core modules and keeps only what needs a real host (sessions, filesystem page source, host clock and queue, HTTP App Server dispatch, path safety). A boundary test (`oxiterm-core/tests/core_boundary.rs`) fails if a forbidden dependency or host API enters the core, and CI builds the core alone for `wasm32-unknown-unknown` and `aarch64-linux-android`.

* **Server-driven mode** (the default): the core runs on the server; terminals get ANSI cell diffs, `?gui=1` browsers get the display list (§7b).
* **Local mode** (phase 7.1, `--local-mode` / `OXITERM_LOCAL_MODE=1`, `?local=1` in the client): the core runs in the browser inside `oxiterm-web` (`src/local.rs`, `src/local_wasm.rs`); pages and assets come from an in-memory page source, timers drive the step API, and App Server actions are proxied. The static websites under `sites/` use this mode with no server at all.
* **OxiDE** (phase 7.2, crate `oxiterm-fb`): a software rasterizer that draws a display list into RGBA (fills, rounded borders, paths, glyphs from the bundled fonts) and writes PNG, `/dev/fb0` or a DRM dumb buffer. Device output needs an explicit opt-in; tests only write PNG.
* **OxiDE runner** (stage 7.2b, `oxide run page.thtml`, crate `oxiterm-fb`): the core in local mode (the glue of the browser's `?local=1`) drives the page, `evdev` records are mapped to the web protocol's input messages, the 7.2 sink draws, the result goes to `/dev/fb0` (fbdev only; a DRM loop is a follow-up). The console is put into graphics mode and the devices are grabbed, and restored on every exit path. See [oxide-runner.md](oxide-runner.md).

Status, measurements and remaining stages (Android shell, native GPU window): [roadmap/oxiui.md](roadmap/oxiui.md); the measurement history is in [history/oxi-ui-plan-history.md](history/oxi-ui-plan-history.md).

---

## 11. OxiScript toolchain (phase 8)

OxiScript programs (`.oxs`) are compiled to Core WebAssembly and run in the **wasmi** interpreter with fuel limits and capabilities. Each compiler stage is its own crate, and what each may rely on is fixed in [oxiscript/contracts.md](oxiscript/contracts.md):

```mermaid
graph LR
    Src[.oxs source] --> Syntax[oxiscript-syntax<br/>lexer, parser, formatter]
    Syntax --> Check[oxiscript-check<br/>types, effects, laws]
    Check --> Lower[oxiscript-lower<br/>typed AST to OxiIR]
    Lower --> IR[oxiscript-ir<br/>verifier]
    IR --> Wasm[oxiscript-wasm<br/>OxiIR to Wasm]
    Wasm --> Run[oxiscript-runtime<br/>wasmi host]
    RC[oxiscript-rc<br/>RC + cycle collector] -. linked into .-> Wasm
    ABI[oxiscript-abi<br/>layout, IDL, codes] -. used by all .-> Check
```

* **`oxiscript-abi`** fixes the memory layout, the host interface language (IDL), the manifest and the registry of stable diagnostic codes (`OXS-E…`, append-only).
* **`oxiscript-ir`** (OxiIR) is a typed SSA IR with explicit reference counting; every module is verified before code generation.
* **`oxiscript-rc`** is the memory runtime (reference counting with elision hooks and a cycle collector) compiled to Wasm. The compiler's default tests link a small stub runtime instead; linking the real one into every program is stage 8.M-link ([roadmap/oxiscript.md](roadmap/oxiscript.md#s-8-m-link), in progress).
* **`oxiscript-runtime`** loads modules under strict limits (own pre-scan of the binary first, then wasmi), binds host capabilities from the IDL and supports hot reload by instance swap.
* **Tools:** `oxiscript-cli` (the `oxi` command: check with JSON diagnostics and fixes, fmt, explain, new, run, build), `oxiscript-playground` (the compiler built for the browser, used by oxiscript.slavekm.pl) and the VS Code extension in `editors/vscode-oxiscript`.

Language reference: [oxiscript/grammar.md](oxiscript/grammar.md); IR: [oxiscript/ir.md](oxiscript/ir.md); ABI: [oxiscript/abi.md](oxiscript/abi.md).

**Scripts and drawing in pages.** A `.thtml` page may carry one `<script lang="oxs">` (stages 8.S1 + U.S1; parser `extract_script_blocks`, runtime `oxiterm-core::script::PageScriptController`, `script_net.rs` for the browser-only `host:storage` / `host:http`). The tag is cut out of the markup before node parsing and lands in `THTMLDocument::scripts()`; the controller compiles it (source-hash cache), grants only the capabilities the tag's `caps` allows (default `ui`, `log`; a drawing page names `canvas`), runs it under the shared-host limits of 8.Lim (never unlimited fuel), and wires `event-htmx` actions, timers and `on_change` into `EventLoop::tick` / `next_deadline`, identically in the server session and in browser local mode. A `<canvas>` (stage 8.Draw, `host:canvas@1`) is parsed as an `<img>` with the reserved source `canvas:`; the controller publishes the script's pixel buffer per session scope (`render::canvas::CanvasFrames`) and the renderer reduces it to half-block cells, so every client gets it through the normal cell/display-list path (`docs/archaic.md` for the text fallback). Author-facing reference: `docs/thtml-reference.md` sections 4b and 4c.

## Scroll boxes (U.Scroll)

`overflow-y: scroll | auto | hidden` and `scroll-anchor: end` on a `<box>` (reference: `docs/tcss-reference.md` section 5b, notes: `docs/stages/U.Scroll/implementation.md`). Scrolling is applied to the solved layout, never to the Taffy tree: `LayoutEngine::compute` flattens the natural layout and, when a node clips, runs `apply_scroll`, which keeps per-box state (`offset`, `pinned`) in the engine, shifts the content of each box, records `LayoutResult::clips`, and removes nodes wholly outside their clip from `nodes` and `paint_order` (so painting, hit testing, the ARIA mirror and the wire only see what shows). The display-list builder emits `PushClip`/`PopClip` and the scrollbar items; `CellSink` honours the clip stack, so cell, GUI, SSH and local mode share one path. The event loop routes the wheel (innermost scrollable box under the pointer, then outwards, then the page), PgUp/PgDn and arrows to boxes, and reveals the focused node.
