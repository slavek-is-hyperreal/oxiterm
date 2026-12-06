# BAD ACTOR: media clip (Lottie/Rive over the scroll status bar), 2026-12-05

Scope: branch `gemini-media-clip` (clip rectangle `"c"` in the `0x21` media frame; `collect_active_media` in
`oxiterm-core/src/event_loop.rs`; `mediaClipPath` / `mediaBoxCss` in `oxiterm-server/assets/index.html`; local mode
in `oxiterm-web/src/local.rs`). Headless only; no browser was opened.

## Findings

| id | severity | finding | status |
|---|---|---|---|
| MC-1 | low (perf) | `collect_active_media` built a `HashMap` of the whole paint order and scanned every node for fixed bars on **every** frame of **every** session (SSH included), even when the page has no media. The old code was a single DFS. | fixed: `media_bars` runs lazily on the first media node; pages without media pay nothing |
| MC-2 | info | Two nodes with the same media file share one wire key; `WsFrameSink` compares coordinates per key, so a change only in the first node is not seen. Pre-existing, not introduced by the clip. | open (documented here) |
| MC-3 | info | Only a fixed bar that spans the visible width (or height) of the media clips it; a fixed bar crossing the middle, or covering a corner, is not expressible as one rectangle and is not clipped. A bar fully covering the media drops it. | accepted limit |
| MC-4 | info | Descendants of a fixed node scroll with the page in the renderer (`render/build.rs` `walk`), so a transparent fixed wrapper around an opaque header is not a "bar" and media inside a fixed box scrolls away. The media layer matches the renderer exactly (checked with probes), so there is no overlap to clip. | not a media bug |

## Checked and sound

* Old client + new server: a clip-only tail is parsed as a (non-Rive) config and ignored; a clipped `.riv` always carries `"r":1` when it has no other field, so the old `cached.type === 'rive' && !cfg` guard still plays it. New client + old server: no tail, no clip, `#media-layer` clipping as before.
* Page not scrollable: `clip` is `None`, the frame is byte-identical to the old one. Scrolled to top and bottom, element taller than the viewport, element fully scrolled out (dropped), rows = 2 (clip height 1): probed.
* Nested scroll boxes inside a scrolled page: `layout.clips` is already the intersection of all boxes; probed at three scroll offsets.
* Resize: the clip is part of `MediaRenderInfo` equality, so the web sink and local mode re-send; cell size / DPR changes go through `repositionMedia`, which recomputes `clip-path` (JS test). New test `media_clip_follows_resize`.
* Pointer input: `clip-path` also clips hit-testing, so a clipped `.rive-slot` no longer catches clicks over the status bar.
* SSH / terminal: `active_media` is read only by `web.rs` and `oxiterm-web/src/local.rs`; nothing new is emitted over SSH. The native GUI client ignores `0x20/0x21`.
* Bundles contain the clip encoder (`{"c":[` in the local bundle; the web bundle only decodes), `check-wasm-bundles.mjs` ok.
* Docs: `docs/ARCHITECTURE.md` (media coordinate and clip wire format) is updated and consistent.
* `node oxiterm-server/tests/web_coord_node.mjs` and `... gui`: 45/45 each.

New tests: `media_clip_bar_cover_oversize_and_scrolled_out`, `media_clip_follows_resize` (`oxiterm-core`).
