# Stage U.Text: proportional text follow-ups (implementation notes)

Roadmap: [oxiui.md, U.Text](../../roadmap/oxiui.md). Status per item below; the rest of the roadmap scope stays open.

## 1. Done

| Item | What changed | Tests |
|---|---|---|
| Sub-cell scroll | `LayoutResult::total_height`, `EventLoop::scroll_offset` and `EventLoop::total_height` are `f32` cells. GUI keeps fractions (display list, hit-test, ARIA mirror via `build_aria_*_subcell` and `AriaCache::json_subcell`, fractional `start` in `build_display_list`); TUI rounds to whole cells (`Renderer::render_frame_mode_subcell`). Non-finite scroll values are treated as 0. `build_page` (teletype) uses `ceil` of the extent. | `total_height_is_fractional_in_gui_and_integer_in_tui`, `subcell_scroll_shifts_gui_display_list_fractionally_and_rounds_in_tui` (renderer), `test_subcell_page_scroll_clamps_renders_and_hit_tests` (core), `pointer_hit` |
| `wrap: word` mono measure | The intrinsic width of a mono `wrap: word` text is measured on the whitespace-collapsed text, as painted (`collapsed_text_intrinsic_width`); `wrap: none` stays verbatim. | `mono_wrap_word_measures_collapsed_whitespace_matching_paint` |
| Focus-ring row on fractional layouts | Could not be reproduced on any example page (`gui_examples_focus_ring_row_audit`: only `oxs-counter.thtml` has fractional `y`, and there both formulas agree). The ring row is computed with `focus_ring_row_scrolled` (floor after adding centering and scroll), which fixes the one-row-high case of a fractional rect under fractional scroll. | `focus_ring_row_*` in core, `gui_examples_focus_ring_row_audit` |
| Real bold/italic faces: plumbing | `text::bundle::STYLED_FACES` and `styled_id`: `FontBundle::font_bytes` / `license_bytes` resolve `oxi-sans-bold`, `oxi-sans-italic`, `oxi-sans-bold-italic`, `oxi-mono-bold`, ... ; `/oxiui/fonts.json` lists a styled face only when its file is bundled. Bundled (owner's consent 2026-12-13): sans bold, italic, bold-italic and mono bold; mono italic slots stay `None` (no upstream file). | `styled_faces_are_absent_until_bundled_and_resolve_by_id` |
| Real bold/italic faces in every consumer | `FontBundle::bundled_faces` (slot 0 mono, 1 sans, then every populated `STYLED_FACES` slot), `shaper_bytes` and `resolve_face(base, bold, italic)` -> slot plus `synth_bold` / `synth_italic`. Sans bold, italic and bold-italic use their own file and synthesise nothing; mono bold uses `oxi-mono-bold`; mono italic has no file and stays regular with synthetic slant; mono bold-italic is `oxi-mono-bold` plus synthetic slant. Consumers: the shaper (`text::layout::font_index(face, bold, italic)`, `Shaper::shape_paragraphs(.., bold, italic)`, one cosmic-text family per slot), `oxiterm-fb` (`GlyphCache::char_glyph_styled`, `cluster_glyphs_styled`; cluster cache key and mask key include the slot), `oxiterm-gpu` (the same on `GlyphAtlas`; atlas key `MaskKey` includes the slot and the synthesis flags), the web client (`paint::LoadedFaces`, `plan_with_faces_and_streams`; the CSS family is the exact styled id and carries no `bold`/`italic` keyword; `index.html` `noteFaceLoaded` tells the painter which faces have actually arrived and repaints). A styled face still downloading, or one that failed (REL08-04), keeps the synthetic look. Mono bold keeps the cell advance of mono regular (checked). | `resolve_face_picks_styled_or_marks_synthetic_axes`, `mono_bold_has_identical_cell_advance` (bundle), `styled_faces_select_real_fonts_and_keep_mono_cell_width` (layout), `styled_faces_use_real_fonts_and_mono_italic_uses_synthetic_slant` (fb), `styled_faces_resolve_correctly_and_key_separately_in_atlas` (gpu), `loaded_styled_faces_drop_synthesis_and_mono_italic_keeps_slant` (web), `gui_fonts_node.mjs` |

### Goldens changed by real faces

- `oxiterm-renderer/tests/golden_dl/sans@80x24.txt`: only the page title (`font-weight: bold`, 24 px) changes; the Noto Sans Bold advances are wider than the regular ones, so the run is 43.08 cells instead of 40.41 wide (Fill/Text rect and each glyph `x`/`adv`). Every other line is identical (72 diff lines, all inside the title run). Intended: proportional bold is wider.
- `oxiterm-fb/tests/golden/sans.png`: the same title now uses the real bold outlines (wider, heavier strokes than the old synthetic embolden); nothing else moves. `counter.png` is unchanged (mono text only, no bold).

Existing tests: the only edits to existing tests are type adjustments (`0` to `0.0`, `u16` to `f32` comparisons); no value or expectation was changed. The two tests Gemini reported as changed were both written in this branch.

## 2. Open

- The committed web WASM bundles must be rebuilt (the painter and the shaper changed); until then the committed bundles still synthesise.
- A mono italic file (none upstream) would replace the last synthetic case; the code needs no change when `STYLED_FACES` gets it.
- Lazy font fetch for WASM, proportional inputs/caret/predictive echo, determinism and DPR 2 in a real browser, showcase observations, focus-ring audit of hidden `bind-show` controls: not started.
