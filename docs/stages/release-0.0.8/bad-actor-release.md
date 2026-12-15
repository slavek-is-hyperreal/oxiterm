# BAD ACTOR round for the release (OxiScript 0.0.8 candidate)

Date: 2026-12-14. Reviewer: Claude (Opus), branch `release-0.0.8-ba` = `origin/dev` at `2b54460`.
Scope: everything on dev since `oxiscript-v0.0.76` (184 commits, 441 files).

The stages that already had their own round were not attacked again. Their regression tests ran in the gate. Those rounds are:

* the async wave (`8.4/bad-actor-wave.md`, BA-W-01..07)
* OxiUI 5.6 (`5.6/bad-actor.md`)
* U.Stream part 1 (`U.Stream/bad-actor-part1.md`)
* the native async pump (`8.4/bad-actor-native-pump.md`)
* the 8.S3 micro target (`8.S3/bad-actor-micro.md`)

This round attacked what had no round of its own:

* the U.Text follow-ups (f32 page extent and scroll, the sub-cell paths, the AriaCache key, the bundled styled faces, the mono wrap measure)
* the merge fix `6dd3fcb` (video streams follow the fractional GUI scroll)
* the rebuilt web bundles `7a6af81`
* the How it works site change
* the integration of async programs with the playground engine

## Verdict

**Release-ready after this branch.** Two findings were fixed here:

* REL08-01 (P2): on a page taller than 65,535 rows, clicks miss what is painted.
* REL08-04 (P3): the GUI start depends on the optional styled faces.

One P3 overflow was also fixed (REL08-02). One P3 remains open with a proposal (REL08-03, image overlays under a fractional GUI scroll). No memory-safety, sandbox or fuel divergence was found in the scope. The committed web bundles matched the source at `2b54460`.

**Lead: rebuild both web bundles after merging this branch.** REL08-01 and REL08-02 change `oxiterm-renderer`, which both bundles contain, so local mode (the core in the browser) ships without these fixes until the bundles are rebuilt. Use the CI commands with the path remapping, as for `7a6af81`.

## Findings

| Id | Severity | Area | What | Fix / status | Test |
|---|---|---|---|---|---|
| REL08-01 | P2 (regression of U.Text, hostile page author) | `oxiterm-renderer` layout extent, `oxiterm-core` hit test and media | Up to 0.0.76 the layout capped `total_height` at `u16::MAX` rows. U.Text made it an uncapped `f32`, so the page scroll can go past 65,535. Painting follows the full `f32` scroll (`render_frame_mode_subcell`). Several paths still clamp the scroll to `u16::MAX`: the cell hit test (`cell_event_to_layout`, wire `0x02`), the image/Lottie/Rive overlays (`collect_active_media`) and the TUI text-field ARIA tree. Repro: two `height: 40000` boxes, then an image and a button. At the end of the page the button is painted on screen row 22, but a click on it hits nothing. The click is resolved at the row clamped to 65,535, 14,447 rows above the painted one, so it can hit any node placed there. The image overlay is missing although its box is painted. A page author can make a click land on another control than the one shown. | Fixed: `total_height` is capped at `u16::MAX` again (`MAX_PAGE_EXTENT` in `layout/engine.rs`, both compute paths). This is the 0.0.76 behaviour: content below row 65,535 is not reachable, as before. | `rel08_01_page_taller_than_u16_max_keeps_paint_hit_and_media_on_one_scroll` (core; failed before: `left: None, right: Some("bottom")`). A second page of 65,405 rows, just under the cap, checks that the click at its very end hits the button and that the image is on screen. |
| REL08-02 | P3 (robustness, hostile page or bound state) | mono text measure and paint | The column width of a word was a plain `u16` `sum()`. This applied to the new `collapsed_text_intrinsic_width` and to the older `text_intrinsic_width`, `longest_word_width`, `word_wrapped_line_count` and the paint-time wrap in `render/build.rs`. One word of 33,000 wide characters (66,000 columns) overflows: a debug build panics with "attempt to add with overflow", and a release build wraps it to a width of 464 columns. The line-join sum `current + 1 + word` could overflow the same way. So could the glyph column and row in `text_item` (paint, TUI and GUI cells): a release build wrapped the column back into the box and painted the tail of the line over its head. | Fixed: `UnicodeWidthCache::str_width` saturates at `u16::MAX`, the join check is done in `u32` (a saturated word still breaks the line), and `text_item` keeps glyph positions in `u32`. Other `width(..) as u16` uses (`diff.rs`, `archaic.rs`) are per cell, not summed: held. | `rel08_02_word_wider_than_u16_max_saturates` and `rel08_02_paint_of_a_word_wider_than_u16_max` (renderer; both failed before with "attempt to add with overflow") |
| REL08-03 | P3 (visual, open) | GUI image overlays under a fractional scroll | 6dd3fcb taught `collect_active_streams` the fractional GUI scroll. `collect_active_media` (img, Lottie, Rive DOM overlays, wire `0x21`) still takes the rounded scroll, because its coordinates are `i16` cells on the wire. The display list paints the placeholder box at the fractional position. Whenever the GUI page scroll is fractional, an overlay therefore sits up to half a cell off its box. The scroll is fractional after autoscroll to a fractionally placed focus, and at the end of a page whose proportional extent is fractional. Before U.Text the scroll was whole, so this did not happen. The clip rules (MC-1, never over a fixed bar) still hold in whole cells. No security effect. | Open. Proposal: either an optional fractional `y` in the `0x21` JSON tail (the client already parses a tail, `"c"`), or snapping the GUI page scroll to whole cells while an overlay is visible. A wire change is the lead's call. | none (code reference: `event_loop.rs`, `collect_active_media(.., scroll_u16, ..)` against `render_frame_mode_subcell(.., self.scroll_offset, ..)`) |
| REL08-04 | P3 (availability, regression of the bundled faces) | web client font loading (`assets/index.html`) | Since U.Text, `fonts.json` (and `local_fonts_json`) lists the four bundled styled faces. Both `loadGuiFonts` and `loadLocalFonts` awaited every listed face in one `Promise.all`. So in GUI mode every browser downloaded an extra ~1.7 MB, and the client waited for it before the first frame, although nothing paints with these faces yet (U.Text item 1 is still open). One styled face that fails turned the whole result to `null`: a blocked request, a 404 or a decode error was enough. The client then dropped the server-defined cell and fell back to the browser's monospace cell, so clicks drifted against server-shaped text. | Fixed: the base faces (`oxi-mono`, `oxi-sans`) are still awaited. The other faces load in the background (`loadOptionalFaces`), and a failure is only a console warning. | `oxiterm-server/tests/gui_fonts_node.mjs` (node; failed before: 6 failures, metrics `null` and a start blocked by a hanging styled face). Like `web_coord_node.mjs`, it is not wired into `cargo test` or CI: run it by hand. |

## Held (attacked, no finding)

* **Non-finite scroll values.** Every reader of `scroll_offset` and `total_height` treats a non-finite value as 0: render, autoscroll, hit test, ARIA, streams, media and the indicator. `scroll_page_by` ignores NaN and Inf deltas. No wire message carries a fractional page-scroll delta: the wheel steps whole rows, and fractions come only from layout rects. Negative zero: the AriaCache key normalises `-0.0` to `0.0`. A NaN start only causes misses. The debug build compares every cache hit with a fresh build, and that check stayed green in all core tests.
* **6dd3fcb (streams under sub-cell scroll).**
  * TUI rounds the same way as the paint (`round`). GUI uses the same `f32` origin as `build_display_list`, both for the node rect and for the box clip.
  * A scroll changes only the rect and clip of an open stream, so the server sends one `update_rect` control packet per open stream and frame. The stream key (path, size, fps) does not depend on the scroll, so scrolling never reopens or restarts ffmpeg.
  * The number of streams stays bounded by `max_streams` and 64 new candidates per frame (BA-US1-C01).
* **`Box::leak` in `FontBundle::metrics`.** It runs inside a `OnceLock` initialiser, so it leaks four short strings once per process.
* **Styled faces that are not bundled.** `oxi-mono-italic` and `oxi-mono-bold-italic` answer 404 (`font_bytes`/`license_bytes` return `None`) and do not fall back to the regular face. `fonts.json` does not list them. A page cannot name an arbitrary face: `font-family` maps to the `FontFace` enum (`Mono`, `Sans`). Path traversal is impossible on `/oxiui/fonts/`, because the id is only compared with the static table.
* **Teletype page.** `build_page` clamps the `f32` extent (`ceil`, then `1..=2 * MAX_PAGE_ROWS`) and handles a non-finite extent.
* **Web bundles (`7a6af81`), state at `2b54460`.**
  * Between `7a6af81` and `2b54460` no source file of any crate in the bundles' dependency trees changed. The trees were taken from `cargo tree` in `oxiterm-web`, thin and `--features local`: `oxiterm-proto`, `oxiterm-renderer`, `oxiterm-web`, plus `oxiterm-core`, `oxiterm-a11y` and the `oxiscript-*` compiler crates for local. This round's fixes change `oxiterm-renderer`, so the bundles need a rebuild after the merge (see the verdict).
  * They were rebuilt with the CI commands into a scratch directory, with `--no-opt` because there is no `wasm-opt` here. Exports and imports match the committed bundles name for name: thin 29/34, local 46/47, `open_stream` present in both. The `.d.ts` files are identical byte for byte, and the `.js` glue differs only in hash suffixes.
  * Sizes are of the same order: unoptimised 4.1 MB and 17.4 MB, against the committed (wasm-opt) 3.1 MB and 13.0 MB. The local bundle grew from 10.0 MB to 13.0 MB, about 1.7 MB of which is the four Noto faces. The thin bundle stayed at +6 KB and does not embed them.
  * `scripts/check-wasm-bundles.mjs` passes on all 12 files, `scripts/check-no-local-paths.sh` passes, and there is no home or pool path in the `.wasm`, `.js` or `.d.ts` files.
* **Async on the playground engine (the site playground and `oxi run` without timers).** Two hostile programs were run:
  * a `main` that yields forever
  * a two-way spawn bomb inside scopes

  Both stop with a classified `OXS-E` code within the fuel budget and in bounded wall time (`MAX_SCHEDULER_TURNS`, `spent > fuel`). The tests are `rel08_pg_*` in `oxiscript-playground/tests/bad_actor_release008.rs`.
* **BA-W-02a/b.** The regression tests of the wave round pass in the gate (`oxiscript-lower`). Nothing beyond `8.4/bad-actor-wave.md` is described here.
* **How it works (site).** The new claims match the code: the OxiDE input loop through evdev, `<script lang="oxs">`, GPU paths and images, video as JPEG frames, and OxiScript only on the ESP32 simulator. One wording is generous: "GUI mode also scrolls by fractions of a cell". The wheel steps whole rows, and fractions come from autoscroll and from the end of a proportional page. This was left as is. `node sites/build.mjs` and `node sites/check.mjs` pass.

## Not covered

* Timer edge values (`u64::MAX` delays, wrapping deadlines) on native against wasmi, beyond the BA-NP differential tests.
* The site playground in a real browser. The engine path (`run_json`) was attacked; the page and its worker were not.
* REL08-03 has no test, because it is open.

## Runs

Results:

* `scripts/oxiscript-gate.sh quick`: **GREEN**. All 17 steps passed (every `oxiscript-*` crate, bench, perf, `targets-web`, clippy). They include the BA-W-02a/b regression tests in `oxiscript-lower` and the new `rel08_pg_*` in `oxiscript-playground`.
* `cargo test -p oxiterm-core -p oxiterm-renderer -p oxiterm-server -p oxiterm-web`:
  * On the candidate (before the fixes): one failure, `test_display_list_flag_resets_on_takeover` ("taken-over client received no cell-diff frame"). It ran under load next to the gate build and passed alone four times, so it is a load-timing flake, not a finding.
  * On the final tree: 885 passed, 0 failed, 10 ignored.
* `cargo test -p oxiscript-native` with w2c2 (`OXI_REQUIRE_W2C2=1`, release `oxiscript-native-host`): 131 passed, 0 failed, 4 ignored.
* `cargo clippy -p oxiterm-renderer -p oxiterm-core --all-targets -D warnings`: clean on every file this round changed. It still fails on older integration tests that this round did not touch (`oxiterm-core/tests/canvas_page.rs`, `chat_demo.rs`, `bad_actor_chat.rs`, ...; `oxiterm-renderer/tests/shaped_display_list.rs`, `dl_dump.rs`, ...). CI runs `cargo clippy --workspace` without `-D warnings --all-targets`, so these were never gated.
* `check-docs`, `sites/build` + `sites/check`, `check-wasm-bundles` (12 files), `check-no-local-paths`, `web_coord_node.mjs` (45/45, cell and gui) and `gui_fonts_node.mjs`: ok.

Commands (per package, `CARGO_BUILD_JOBS=2`, `ulimit -c 0`, scratch target and TMPDIR):

* `cargo build --release -p oxiscript-native-host`
* `cargo test -p oxiterm-core -p oxiterm-renderer -p oxiterm-server -p oxiterm-web`
* `scripts/oxiscript-gate.sh quick`
* `cargo test -p oxiscript-native` (with w2c2, `OXI_REQUIRE_W2C2=1`, `OXI_NATIVE_HOST_LIB`)
* `node scripts/check-docs.mjs`, `node sites/build.mjs && node sites/check.mjs`, `node scripts/check-wasm-bundles.mjs`, `scripts/check-no-local-paths.sh`
* `node oxiterm-server/tests/web_coord_node.mjs [gui]`, `node oxiterm-server/tests/gui_fonts_node.mjs`
