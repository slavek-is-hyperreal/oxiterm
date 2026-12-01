# Stage U.Archaic — Graceful Degradation for Legacy Terminals (first slices: A0..A4)

## Summary

Implemented the first rendering, layout, input, detection, and server-policy slices of `U.Archaic` (`A0`..`A4`) while keeping `A0` output byte-identical to standard OxiTerm and holding `O-25` server authority (the operator configures `--archaic`, while client `TERM`, `COLORTERM`, and DA1/DECID probes remain advisory asks). `A5` (hardcopy/line-only dumb terminal) and archaic transports (legacy-algorithm SSH, Telnet, RS-232 serial gateway) are left to later slices.

## Design

1. **Level & Policy Types (`oxiterm-proto/src/style.rs`, `oxiterm-proto/src/lib.rs`):**
   - Added `ColorDepth::Monochrome`, `ArchaicLevel` (`A0`..`A4`), and `ArchaicPolicy` (`Auto | Forced(ArchaicLevel)`).
   - Added helper predicates on `ArchaicLevel`: `color_depth()`, `allows_mouse()` (`A0..A2`), `allows_graphics()` (`A0`), `allows_bsu_esu()` (`A0..A1`), and `allows_alt_screen()` (`A0..A2`).
   - Added `TerminalProfile::detect_archaic_level(term, colorterm)`, `resolve_archaic(term, colorterm, policy)`, `apply_archaic_level(level)`, and updated `parse_da1_response(response)`.
   - `da1_primary_code` inspects the primary conformance parameter (`Ps1` in `CSI ? Ps1 ; ... c`) so VT100/VT102 (`?1` / `?6`) downgrades `Auto` to `A3` and DECID (`\x1b/Z`, `\x1b/K`) downgrades `Auto` to `A4`, without misclassifying modern VT220+ (`?62`..`?65`) replies that carry `;1;` or `;6;` extension flags. An archaic `TERM` (`vt100`, `vt52`, `linux`, etc.) or `ArchaicPolicy::Forced` is never escalated by client DA1 or Kitty APC replies (`O-25`).

2. **Deterministic Colour Quantization, Attributes & Line/Glyph Fallbacks (`oxiterm-renderer/src/render/archaic.rs`, `buffer.rs`, `cell_sink.rs`, `diff.rs`, `renderer.rs`):**
   - Added `reverse` and `blink` fields to `Cell`.
   - `quantize_256`: deterministic perceptual OKLab nearest-neighbour mapping to the fixed xterm 240-entry colour/grayscale palette (`16..=255`).
   - `quantize_16`: chroma-weighted OKLab distance (`dl*dl + 6.0*(da*da + db*db)`) onto the fixed ANSI 16-colour VGA palette (`0..=15`) plus an `A2` foreground/background contrast guard so distinct pairs do not collapse onto identical indices.
   - `A3` monochrome mapping: strips colour SGR (`fg`/`bg` reset), maps bright/accent foregrounds to `bold` (`\x1b[1m`), critical red foregrounds to `bold + blink` (`\x1b[1m\x1b[5m`), and bright/accent backgrounds to `reverse` (`\x1b[7m`); box drawing switches into DEC Special Graphics via `\x1b(0` ... `\x1b(B` (resetting charset before SGR `\x1b[0m` resets); non-ASCII Latin text folds to 7-bit ASCII.
   - `A4` VT52-class rendering: emits plain 7-bit ASCII (`+`, `-`, `|`), strips all SGR attribute sequences (`\x1b[...m`), and uses plain ANSI CSI cursor addressing (`\x1b[row;colH`, `\x1b[2J\x1b[H`) so screens wider than 95 columns (e.g. `120x40`) and `TERM=vt52 ssh` in modern emulators work cleanly without 95-column `ESC Y` overflow.
   - Glyph & wide-character stability: `fallback_glyph_1col` and `fallback_wide_glyph_2col` preserve exact cell column widths across `A2` (CP437/Latin-1) and `A3`/`A4` (ASCII); `downgrade_buffer` preserves `'\0'` dirty sentinels.
   - Image fallback (`image_cell_fallback` in `renderer.rs`): gates Kitty/Sixel by `profile.archaic_level.allows_graphics()` (`A0` only); uses TrueColor half-blocks (`A0`), quantized 256-colour half-blocks (`A1`), quantized 16-colour half-blocks (`A2`), and the 10-step ASCII luminance ramp ` .:-=+*#%@` (`A3`/`A4`).
   - `DiffEngine::encode_frame_for(prev, next, level)` delegates `A0` unchanged to `DiffEngine::diff` + `DiffEngine::encode_ansi` (byte-identical) and routes `A1`..`A4` through `archaic::diff_and_encode`.

3. **Mouse-less Behaviour & Static Draggable Windows (`oxiterm-renderer/src/layout/engine.rs`, `oxiterm-renderer/src/render/build.rs`, `oxiterm-core/src/event_loop.rs`, `oxiterm-proto/src/input/decoder.rs`):**
   - `LayoutEngine::set_static_draggable(true)` (enabled when `!allows_mouse()`, i.e. `A3`/`A4`) lays out `draggable="true"` nodes as static in-flow panels (`Position::Relative`, `Rect::auto()`, `z_index = 0`) so floating panels cannot trap or hide interactive controls without a mouse.
   - `oxiterm-proto/src/input/decoder.rs` adds `State::Ss3` (VT100/VT220 `ESC O A..D`), `State::Vt52Id` (`ESC / Z`, `ESC / K`), VT52 arrow keys (`ESC A..D`), and CSI `Shift+Tab` (`ESC [ Z`) / CSI arrows (`ESC [ A..D`).
   - `oxiterm-core/src/event_loop.rs` suppresses mouse/pointer events when `!allows_mouse()`, supports `Shift+Tab` backward focus navigation alongside `Tab`/arrows/`Enter`, and triggers re-render if `CapabilityResponse` changes `archaic_level`.

4. **Server Negotiation, Frame Sink & CLI (`oxiterm-server/src/config.rs`, `session.rs`, `ssh/negotiator.rs`, `ssh/server.rs`, `oxiterm-cli/src/main.rs`):**
   - Added `ServerConfig::archaic_policy` (`OXITERM_ARCHAIC`), propagated via `OxiServer` (`env` `COLORTERM`, `pty-req` `TERM`, `shell_request`), and `--archaic=<A0..A4|auto>` on `oxiterm-cli serve` and `oxiterm-cli demo`.
   - `negotiate_capabilities_for` skips Kitty Graphics probes at `A2..A4`, skips SGR mouse tracking (`?1003h`/`?1006h`) at `A3..A4`, and skips DA1 at `A4`.
   - `AnsiFrameSink` skips `?1049h`/`?25l` at `A3`/`A4`, gates `?2026h`/`?2026l` BSU/ESU by `allows_bsu_esu()` (`A0..A1`), and clears with `\x1b[2J\x1b[H` when leaving `A3`/`A4`.

5. **Documentation (`docs/archaic.md`, `docs/ARCHITECTURE.md`):**
   - Updated `docs/ARCHITECTURE.md` and created `docs/archaic.md` (structured as the single source for the website "Legacy terminals / archaic mode" subpage with exact `Level` (`A0..A5`) and `Transport` status tables, "What you lose at each level", "How to try it", and "Security").

## Files touched / created

- `oxiterm-proto/src/lib.rs`, `oxiterm-proto/src/style.rs`, `oxiterm-proto/src/input/decoder.rs`
- `oxiterm-renderer/src/render/archaic.rs` (new)
- `oxiterm-renderer/src/render/{mod.rs,buffer.rs,cell_sink.rs,diff.rs,renderer.rs,build.rs}`
- `oxiterm-renderer/src/layout/engine.rs`
- `oxiterm-renderer/tests/golden_archaic.rs` (new) + 16 new baselines under `oxiterm-renderer/tests/golden_archaic/`
- `oxiterm-core/src/event_loop.rs`
- `oxiterm-server/src/{config.rs,session.rs,ssh/negotiator.rs,ssh/server.rs}`
- `oxiterm-cli/src/main.rs`
- `docs/ARCHITECTURE.md`, `docs/archaic.md` (new), `docs/stages/U.Archaic/implementation.md` (new)

## Tests added

- `oxiterm-proto`: `style::tests::{test_archaic_detection_from_term_and_colorterm, test_archaic_policy_o25_server_overrides_client, test_archaic_da1_detection_and_no_upgrade_for_vt100}`, `input::decoder::tests::test_archaic_cursor_keys_and_vt52_id`.
- `oxiterm-renderer`:
  - Unit tests (`render::archaic::tests`): luminance ramp monotonicity, `quantize_256` determinism/cube hits, `quantize_16` hue preservation, glyph fallback & wide stability, `A3` DEC Special Graphics + attribute mapping, `A4` SGR-free pure ASCII output.
  - Integration (`tests/golden_archaic.rs`): `a0_output_is_byte_identical_to_existing_baseline`, `archaic_golden_renders_match_a1_through_a4`, `archaic_wire_invariants_across_levels`, `archaic_images_quantize_and_use_luminance_ramp`.
- `oxiterm-core`: `event_loop::tests::test_archaic_a3_a4_mouseless_static_draggable_and_tab_enter`.
- `oxiterm-server`: `ssh::negotiator::tests::test_archaic_vt100_and_vt52_da1_and_o25`, `session::tests::test_ansi_frame_sink_a0_and_archaic_levels`.

## Gate counts (post-final-edit)

All Cargo checks ran with `CARGO_BUILD_JOBS=2`, one crate at a time (`-p`):

- `oxiterm-proto`:
  - `cargo test -p oxiterm-proto --no-fail-fast`: **33 passed, 0 failed** (25 unit + 8 `bad_actor_76`).
  - `cargo clippy -p oxiterm-proto --all-targets -- -D warnings`: **0 warnings / exit 0**.
- `oxiterm-core`:
  - `cargo test -p oxiterm-core --no-fail-fast`: **108 passed, 0 failed** (101 unit + 4 `core_boundary` + 3 `local_vs_thin`).
  - `cargo clippy -p oxiterm-core --all-targets -- -D warnings`: **0 warnings / exit 0**.
- `oxiterm-renderer`:
  - Targeted post-edit run (`--lib --test golden_archaic --test clickable_ambiguous_width --test display_list_equivalence --test font_tui_identity --test media_parity --test test_rlottie`): **196 passed, 0 failed** (175 unit + 4 `golden_archaic` + 1 `clickable_ambiguous_width` + 1 `display_list_equivalence` + 3 `font_tui_identity` + 8 `media_parity` + 4 `test_rlottie`). Earlier full run also passed `bad_actor_76` (5 passed), while `golden_cells` had **36 pre-existing `*_mobile` baseline mismatches** (left untouched per policy; all desktop baselines and `a0_output_is_byte_identical_to_existing_baseline` pass).
  - `cargo clippy -p oxiterm-renderer --all-targets -- -D warnings`: **0 warnings / exit 0**.
- `oxiterm-server` (built with `--no-default-features`, because `oxiterm-server/assets/pkg/*` is git-ignored in a worktree without a `wasm-pack` web bundle):
  - `cargo test -p oxiterm-server --no-default-features --lib --no-fail-fast`: **114 passed, 4 failed**; all 4 failures are pre-existing stale `\r` (`\u{d}`) trace baselines from the base branch (`event_loop_trace::trace_{counter_cell,counter_gui,input_cell,input_gui}`, left un-blessed per policy).
  - Non-`web` integration targets (`--test bad_actor_local --test layout_incremental --test media_ssh_stream --test mobile_pages_fit --test pointer_hit`): **20 passed, 0 failed** (`9 + 3 + 4 + 2 + 2`).
  - `cargo clippy -p oxiterm-server --no-default-features --lib --bins --test bad_actor_local --test layout_incremental --test media_ssh_stream --test mobile_pages_fit --test pointer_hit -- -D warnings`: **0 warnings / exit 0**.
  - Default-feature (`web`) build and `tests/bad_actor_76.rs` failed at compile time on missing `oxiterm-server/assets/pkg/{oxiterm_web.js,oxiterm_web_bg.wasm,oxiterm_local.js,oxiterm_local_bg.wasm}`.
- `oxiterm-cli`:
  - `cargo test -p oxiterm-cli --no-fail-fast` / `cargo clippy -p oxiterm-cli --all-targets -- -D warnings`: **blocked at compile time in this worktree** because `oxiterm-cli` enables `oxiterm-server`'s `web` feature, which requires the `wasm-pack`-built `oxiterm-server/assets/pkg/*` bundle (unavailable offline without `wasm-pack` assets).

## New golden files for the lead to review / bless

Created 16 new baselines (zero existing golden/trace files were modified or blessed):

- `oxiterm-renderer/tests/golden_archaic/index@A1.txt`
- `oxiterm-renderer/tests/golden_archaic/index@A2.txt`
- `oxiterm-renderer/tests/golden_archaic/index@A3.txt`
- `oxiterm-renderer/tests/golden_archaic/index@A4.txt`
- `oxiterm-renderer/tests/golden_archaic/features@A1.txt`
- `oxiterm-renderer/tests/golden_archaic/features@A2.txt`
- `oxiterm-renderer/tests/golden_archaic/features@A3.txt`
- `oxiterm-renderer/tests/golden_archaic/features@A4.txt`
- `oxiterm-renderer/tests/golden_archaic/demos__showcase@A1.txt`
- `oxiterm-renderer/tests/golden_archaic/demos__showcase@A2.txt`
- `oxiterm-renderer/tests/golden_archaic/demos__showcase@A3.txt`
- `oxiterm-renderer/tests/golden_archaic/demos__showcase@A4.txt`
- `oxiterm-renderer/tests/golden_archaic/demos__diagram@A1.txt`
- `oxiterm-renderer/tests/golden_archaic/demos__diagram@A2.txt`
- `oxiterm-renderer/tests/golden_archaic/demos__diagram@A3.txt`
- `oxiterm-renderer/tests/golden_archaic/demos__diagram@A4.txt`

## Left for later slices

- **A5 (hardcopy / strict `dumb` line-oriented mode):** linear prompt/summary output with no cursor addressing and text alt-labels only.
- **Legacy-algorithm SSH:** operator opt-in legacy KEX/ciphers (`rsa`/`cbc`/`hmac-sha1`), disabled by default, excluded from sensitive pages.
- **Telnet transport:** operator opt-in cleartext NVT listener bound to localhost/LAN only, off by default.
- **RS-232 serial gateway:** local `/dev/ttyS*` / USB-UART bridge with baud/flow-control pacing, operator opt-in and off by default.
- **Worktree follow-up for lead:** rebuild `oxiterm-web` into `oxiterm-server/assets/pkg/` with `wasm-pack`, then run full default-feature `oxiterm-server` and `oxiterm-cli` gates.

## Slice 2: level A5 (dumb terminal / teletype)

Added by Claude on branch `archaic-a5` (started from Gemini's slice 1). The behaviour is documented in [archaic.md](../../archaic.md).

- `ArchaicLevel::A5`; a `TERM` of `dumb`, `unknown`, `network`, `lpr`, `teletype`, `ttyNN` or an empty `TERM` resolves to it, `--archaic=a5` forces it (O-25: the server decides). A DA1/DECID/Kitty reply can never move a session up from `A5`.
- `oxiterm-core/src/teletype.rs`: the pure page builder (`build_page`: the page rendered at the line width into a tall cell grid, folded to printable ASCII, images as `[image: alt]`, `[n]` markers and a Choices menu in focus order) and the server-side line editor (`Teletype`: echo, Backspace as `BS SP BS`, Ctrl-U/Ctrl-C/Ctrl-D, 1024-character line cap, no echo for passwords, 2 s rate limit for unsolicited reprints).
- `EventLoop`: at `A5` typed characters go to the line editor (so `q`, Space and Tab are plain text, not quit/scroll/focus), a number runs the same path as Enter on a focused element (`handle_htmx_target`), an input prompts for its value and writes it like committed text; every render prints the whole page via `FrameSink::send_teletype`, only if it changed; the layout runs at the line width with no minimum height; no timers.
- `AnsiFrameSink` at `A5`: `setup`, `clear_screen` and `send_frame` write nothing, `send_teletype` forwards plain lines, the negotiator sends no probe.
- Tests: `oxiterm-proto` (detection, policy), `oxiterm-core` (`teletype` unit tests, `test_a5_*` event-loop tests asserting that no escape byte is written), `oxiterm-server/tests/golden_teletype.rs` with goldens in `oxiterm-server/tests/golden_teletype/` (six demo pages at widths 80 and 72; bless with `BLESS_TELETYPE=1`).
- Planned, not started: legacy-algorithm SSH listener, Telnet, RS-232 serial gateway.
