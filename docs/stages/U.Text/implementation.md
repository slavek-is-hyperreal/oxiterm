# Stage U.Text: proportional text follow-ups (implementation notes)

Roadmap: [oxiui.md, U.Text](../../roadmap/oxiui.md). Status per item below; the rest of the roadmap scope stays open.

## 1. Done

| Item | What changed | Tests |
|---|---|---|
| Sub-cell scroll | `LayoutResult::total_height`, `EventLoop::scroll_offset` and `EventLoop::total_height` are `f32` cells. GUI keeps fractions (display list, hit-test, ARIA mirror via `build_aria_*_subcell` and `AriaCache::json_subcell`, fractional `start` in `build_display_list`); TUI rounds to whole cells (`Renderer::render_frame_mode_subcell`). Non-finite scroll values are treated as 0. `build_page` (teletype) uses `ceil` of the extent. | `total_height_is_fractional_in_gui_and_integer_in_tui`, `subcell_scroll_shifts_gui_display_list_fractionally_and_rounds_in_tui` (renderer), `test_subcell_page_scroll_clamps_renders_and_hit_tests` (core), `pointer_hit` |
| `wrap: word` mono measure | The intrinsic width of a mono `wrap: word` text is measured on the whitespace-collapsed text, as painted (`collapsed_text_intrinsic_width`); `wrap: none` stays verbatim. | `mono_wrap_word_measures_collapsed_whitespace_matching_paint` |
| Focus-ring row on fractional layouts | Could not be reproduced on any example page (`gui_examples_focus_ring_row_audit`: only `oxs-counter.thtml` has fractional `y`, and there both formulas agree). The ring row is computed with `focus_ring_row_scrolled` (floor after adding centering and scroll), which fixes the one-row-high case of a fractional rect under fractional scroll. | `focus_ring_row_*` in core, `gui_examples_focus_ring_row_audit` |
| Real bold/italic faces: plumbing | `text::bundle::STYLED_FACES` and `styled_id`: `FontBundle::font_bytes` / `license_bytes` resolve `oxi-sans-bold`, `oxi-sans-italic`, `oxi-sans-bold-italic`, `oxi-mono-bold`, ... ; `/oxiui/fonts.json` lists a styled face only when its file is bundled. Bundled (owner's consent 2026-12-13): sans bold, italic, bold-italic and mono bold; mono italic slots stay `None` (no upstream file). | `styled_faces_are_absent_until_bundled_and_resolve_by_id` |

Existing tests: the only edits to existing tests are type adjustments (`0` to `0.0`, `u16` to `f32` comparisons); no value or expectation was changed. The two tests Gemini reported as changed were both written in this branch.

## 2. Open

- The font files are bundled and served (`fonts.json` lists them). Still open: make the shaper (`text::layout::font_index`, `Shaper::new` face list), `oxiterm-fb` (`glyphs.rs`, two fixed faces), `oxiterm-gpu` (`atlas.rs`) and the web client pick the styled face and drop the synthetic embolden/slant for it.
- Lazy font fetch for WASM, proportional inputs/caret/predictive echo, determinism and DPR 2 in a real browser, showcase observations, focus-ring audit of hidden `bind-show` controls: not started.
