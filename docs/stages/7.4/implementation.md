# Stage 7.4 — Touch, IME, visualViewport (web client; implementation notes)

## Summary

The web client (`oxiterm-server/assets/index.html`) now handles touch, soft-keyboard / IME text and
`visualViewport` resizes. Gemini left this stage half-written: the IME `<textarea>`, its CSS, the
`touchToCoords` / `effectiveViewportSize` helpers and an a11y hook that called the undefined
`focusImeAt` and `lastInteractionWasTouch` (a `ReferenceError` on every a11y update). All of it is
now defined and wired.

## What changed

1. **Touch to pointer events.** `touchstart/move/end/cancel` on the canvas (`passive: false`,
   `preventDefault`, so no scroll and no synthesized mouse events). One finger is the primary
   button: press, throttled move, release, through `0x03` (exact fractional cell, GUI sessions) or
   `0x02` (1-based cell). Extra fingers are ignored; `touchend` is followed by an off-grid move (no sticky `:hover` on a finger); `touchcancel`
   releases at an off-grid point so a drag ends and hover clears (the press has already activated, as for
   a mouse: activation is on press). Mapping is `touchToCoords` over the rendered cell size
   (`cellW`/`cellH`), identical to the mouse path.
2. **Virtual keyboard / IME.** `focusImeAt(x, y)` focuses the 1px transparent `#ime-input`
   textarea at the focused text field (a11y `textbox` node) after a touch interaction, and a tap
   inside the already focused field focuses it synchronously (iOS opens the keyboard only from a
   gesture). Committed text goes out as `0x01` key presses, one per code point
   (`imeTextToCodepoints`: astral characters whole, line break = Enter, other controls dropped);
   `compositionend` sends composed text once (every `*Composition*` inputType is skipped, so WebKit's
   `insertFromComposition` / `deleteCompositionText` do not double-send). The textarea always holds
   one zero-width sentinel (`IME_SENTINEL`): after each `input`, `imeDiff` reads the value, a removed
   sentinel is a Backspace (GBoard reports nothing for Backspace on an empty field), text after it is
   sent, and the sentinel is restored. Non-composing `keydown` reuses `onKeyDown`.
3. **visualViewport.** `visualViewport` `resize`/`scroll` set `--vv-width` / `--vv-height` (already
   used by the `max-width: 799px` CSS) so `.window` stays above the keyboard, then `resizeTerminal`
   resizes the grid (0x10). `isMobile` stays on `window.innerWidth`: a pinch-zoom shrinks the visual
   viewport only and must not flip the 0x11 mobile/desktop layout.

## Tests

- `oxiterm-server/assets/web_coord_tests.js` section 5: touch mapping equals mouse mapping (fractional
  and cell), tap wire events (press, release, off-grid move, second finger ignored, cancel off-grid) in
  cell and GUI mode, IME code points, sentinel Backspace diff, composition guards, visualViewport vars and
  fallbacks.
- `oxiterm-server/tests/web_coord_node.mjs`: runs `web_coord_tests.js` against the module script of
  `index.html` in plain Node with a stubbed DOM (`node oxiterm-server/tests/web_coord_node.mjs [gui]`):
  27/27 in both modes. It is not wired into `cargo test` (no JS CI yet).

## Not done

- Browser-pane / real-device check of the mobile viewport and a real soft keyboard (no browser pane
  in this environment; the server `web` feature needs the wasm bundle absent from a worktree). The lead
  should check it: Android Chrome (keyboard shrinks the visual viewport) and iOS Safari (keyboard only
  from a gesture).
- Single-touch only: no pinch, no two-finger scroll (wheel emulation), no long-press to right-click.
- `docs/roadmap/oxiui.md` status lines are left for the lead.

## Baselines that would change

None (client JS only; no golden or trace touched).
