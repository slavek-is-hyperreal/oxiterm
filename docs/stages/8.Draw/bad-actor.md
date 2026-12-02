# Stages 8.Draw + U.Rive BAD ACTOR report (combined Opus round)

Base: the 8.Draw branch at `fe03fda` (it already contains main with U.Rive merged). Threat model: a page
script is written by the app author, but its fuel and pixel budgets are the boundary the server relies on
(a page script on the server has no wall clock); `.riv` files and other media can come from people other
than the author (uploads); the visitor controls the viewport and the client.

How each finding was verified (precisely):

* A test that failed on the old code and passes on the fixed code: D-01, D-02, D-03, D-09, D-12 and R-01.
* D-06 and D-07 were verified by reading the code only; there is no test for them (D-06 is a JSON shape, D-07 a
  copy count).
* D-10 and D-11 have tests that fail by construction (the old default set contained `canvas`; the old message was
  `OXS-E0000`, which is not in the registry), but they were not run against the old code.

| id | sev | finding | test | fix commit | status |
|---|---|---|---|---|---|
| D-01 | High | `rect(..., fill=false)` charged the **visible** part only (about one pixel for an outline far off the canvas) while the side loop walked the whole **unclipped** height (up to 131072 rows). 4096 such calls per guest entry were about 270-540 million host iterations for about 1000 fuel (4.05 s for one entry in a debug build); a server page script has no wall clock and may run up to 64 entries per turn. Host work without fuel. | `oxiscript-canvas/tests/bad_actor_8draw.rs` `d01_offscreen_outline_rect_does_no_uncharged_work`, `d01_clipped_outline_draws_the_same_pixels` | `2c475ea` | fixed (pixels unchanged, goldens unchanged) |
| D-02 | Low | A new program taking over the frame callback (hot reload, the page visited again) inherited the old program's frame counter, the frames still queued for the old program and its pending closure releases (which the new instance would then have released in its own handle table). Core side: navigating to another page with a canvas of the same size showed the previous page's picture until the new page drew. | `oxiscript-runtime/tests/bad_actor_8draw.rs` `d02_a_new_program_starts_at_frame_zero`; `oxiterm-core/tests/bad_actor_urive_8draw.rs` `d02_another_page_never_shows_the_previous_pages_picture` | `4131792` (runtime), `773de6e` (core) | fixed |
| D-03 | Medium | "At most one `<canvas>` per page" was checked at parse time only. A `<canvas>` inside a `<for each>` template was cloned once per list item; each clone costs a full downsample of the session canvas (307200 source pixels) on every render. | `oxiterm-core/tests/bad_actor_urive_8draw.rs` `d03_a_canvas_cannot_be_repeated_by_a_for_template` | `26d6476` | fixed (template expansion refuses it) |
| D-09 | Medium (integrity, inside the sandbox) | Same takeover path: closure releases queued by the old instance (it had replaced its own frame callback) were drained by the **new** instance and passed to its `oxi_release`. Releases are raw guest pointers, so the new program decremented the reference count of whatever object sits at that address in its own heap: guest heap corruption (use after free) of a page script after an ordinary hot reload. | `oxiscript-runtime/tests/bad_actor_8draw.rs` `d02_a_new_program_starts_at_frame_zero` (the `take_releases` assertion; fails on the pre-fix capability) | `4131792` | fixed (takeover clears the old release list) |
| D-06 | Low | Playground `canvas_start_json`: the error path returned the exported names unsanitised (the ok path sanitises them) and the ok path reported `dropped: 0` instead of the dropped log lines. | read (JSON shape) | `75b0092` | fixed |
| D-07 | Low (perf) | `publish_canvas` copied the 1.2 MiB buffer twice per frame (snapshot, then `to_vec`). | read | `773de6e` | fixed (moved out) |
| D-10 | Medium (policy) | Lead item 1: 8.Draw widened the default capability set of a page script without `caps` to `ui`, `log` **and `canvas`**, against the explicit-capability rule (capabilities are asked for, never taken) and the docs (abi.md 5.6, `script_net.rs`) that still said `ui` + `log`. The default is `ui` + `log` again; a drawing page names `canvas` (all shipped pages already did). | `oxiterm-core/tests/bad_actor_urive_8draw.rs` `d10_canvas_is_not_in_the_default_capabilities` | `c1ff63f` | fixed, abi.md 5.8 updated |
| D-11 | Low (process) | Lead item 2: a second `<script lang="oxs">` on a page was reported as `OXS-E0000`, a code that is not in the append-only registry. Registered as `OXS-E0433` (More than one page script) and emitted with the tag count. | `d11_two_page_scripts_report_a_registered_code` | `c1ff63f` | fixed |
| D-12 | Low (UX) | Lead item 3: an author-written `src="canvas:"` ended in a bare "Missing: src" (img) or was silently dropped (other tags). It is now refused at validation with "`canvas:` is a reserved src scheme; use the <canvas> element" on any element. | `oxiterm-renderer/tests/canvas_node.rs` `one_canvas_per_page_and_img_cannot_borrow_the_canvas` | `c1ff63f` | fixed |
| R-01 | Medium | The browser chooses the Rive player by the `RIVE` magic of the bytes, not by the file name. A file named like an image (an upload, `avatar.png`) whose bytes start with `RIVE` skipped the header validator and the 4 MiB cap and reached the Rive wasm runtime, both over the WebSocket (0x20) and through the local-mode asset route. | `oxiterm-server/src/web.rs` `bad_actor_r01_rive_bytes_under_another_name_are_not_sent` | `d0a6dc7` | fixed: the sender refuses `RIVE` bytes for a non-`.riv` name; the client plays Rive bytes only for a node the core sent a playback description for (only validated `.riv` nodes get one), which also covers local mode |

## Left open (recorded, not fixed)

* **D-04 (Low).** A reload whose new `main` registers `on_frame` and then traps takes the callback over and,
  when the dead instance is dropped, clears it: the old program keeps running but its animation stops. Ownership
  should move only once the new instance starts successfully.
* **D-05 (Low, documented).** The frame clock keeps running at archaic levels A1-A5 and while a session is
  detached; it is bounded by the fuel per turn like `host:ui` timers (docs/archaic.md already names it).
* **D-08 (Low).** A 1 px ring is charged 3 per row while a row near the top or bottom of a large ring may draw up to
  a canvas width; bounded by the canvas area per call (probe below), not worth a cost change that would move
  the drop points of existing programs.

## Probes that held

* Lines charge their full unclipped length; circles walk clipped rows only; a frame of 4096 worst lines, rings
  and discs at the coordinate limit stays in budget and fast (`probe_lines_and_circles_at_the_limits_stay_bounded`).
* Integer overflow: coordinates are clamped to +-65536 before any arithmetic; `isqrt`, `r*r`, `2r+1`, rect
  edges, glyph offsets (`saturating_add`) and `w*h` (sides checked first) stay in range; NaN drops the call.
* Text: at most 256 characters per call, scale clamped to 1..=8, the string itself is capped and charged by
  the host boundary (`max_host_payload`, `bytes_per_fuel`) before it reaches the capability.
* Fuel: every draw's pixel cost is charged after the call (`take_fuel_cost`), `begin_turn` resets the per-entry
  budget; the 30 M fuel per turn bounds all entries of a turn together.
* A dead (trapped) script does not keep waking the loop: `next_deadline_ms` is `None` once the runtime is poisoned.
* Capabilities: a `caps` list without `canvas` is refused with `OXS-E0400` (existing test); see D-10 for the
  default set. A page cannot reach the canvas except through `<canvas>` (D-12).
* Sessions: the surface belongs to one controller; published frames are keyed by the session scope and
  dropped with the event loop (`sessions_do_not_share_a_canvas`).
* Terminal output: the half-block path prints fixed block characters with colours only; archaic levels print
  `[canvas: alt]` in printable ASCII cut to the box; `text` never reaches a terminal, log or a11y mirror.
* 8.Lim seam: `CanvasSession::start_cfg` goes through `make_host`, so the playground and `oxi run` canvas
  sessions obey the limits policy (existing test `canvas_session_obeys_the_limits_policy`).
* Rive validator: no panic or allocation on hostile headers (varuint length, shift at byte 10, TOC cap,
  `checked_add`), Backboard required; it runs on the bytes actually sent on all three paths (WebSocket,
  local asset route, `mount_asset`).
* Rive bindings are one-way (page state to the player): no client message is sent on a Rive state change, so
  a binding cannot write any state key; `_` keys and password keys are never sent, only bool/number values.
* Rive `src`: absolute URLs, `data:` and traversal fail `resolve_src` / `media_rel_path`; the runtime gets the
  bytes, never a URL. The asset CDN loader is off (`enableRiveAssetCDN: false`) and `connect-src 'self'` would
  block it anyway; wasm fallback/threads URLs and script fetch are disabled; artboard / state-machine / input
  names go to the runtime and `dataset` only (JSON-escaped by serde, never into HTML).
* CSP: the server page and the site `/app/*` keep `script-src 'self' 'wasm-unsafe-eval'`, no inline script;
  `.riv` responses carry `sandbox` + `nosniff`; vendor files `default-src 'none'`.

## Notes for the merge

* The wasm bundles in `oxiterm-server/assets/pkg` were **not** rebuilt in this round (the local-mode bundle
  carried the pre-fix core and rasteriser); they are rebuilt at integration with the usual `--remap-path-prefix`
  recipe. `index.html` (R-01 client check) needs no rebuild.
* R-01's client half was covered by reading and by the server-side test in the BAD ACTOR round. At integration
  `rive_gate.mjs` gained a check for it: it injects bytes starting with `RIVE` plus a `0x21` position message with
  no playback description into the real client socket and asserts that no Rive slot appears and the runtime is not
  even requested. It passes in Chromium (GUI and local mode runs of the gate all pass); with the client guard
  (`cached.type === 'rive' && !cfg`) removed, two of its assertions fail.
