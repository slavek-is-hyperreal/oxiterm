# Stage 8.S1 + U.S1 Implementation: `<script lang="oxs">` in OxiUI Pages

## 1. Overview & Architecture

Stage 8.S1 (OxiScript) and Stage U.S1 (OxiUI) integrate `<script lang="oxs">` into OxiUI (`.thtml`) pages across both server-driven (`oxiterm-core` / `EventLoop`) and browser-local WASM (`oxiterm-web` / `LocalSession`) execution modes, with `oxiterm-* -> oxiscript-*` as the sole new dependency direction.

```
  .thtml page + optional src=".oxs"
        │
        ▼  THTMLParser (oxiterm-renderer)
  THTMLDocument { arena.scripts: Vec<ScriptTag> }
        │
        ▼  PageScriptController (oxiterm-core::script)
  ┌──────────────────────────────────────────────────────────┐
  │ 1. Source-hash compile cache (oxiscript-lower::compile_program, Target::Device)
  │ 2. Grant intersection: requested `main` needs ∩ page allowance (`host:ui@1`, `host:log@1`)
  │ 3. Host::with_options(no_clock=true, pump_wall_micros=0, Target::Device)
  │ 4. Page-scoped PageStateStore (`page_id` -> KV) shared across hot reloads
  │ 5. Instance-owned UiInstanceState (timers, `on_action` closures) swapped atomically on reload
  └──────────────────────────────────────────────────────────┘
        │
        ▼  EventLoop (prepare_session / handle_htmx_target / tick / next_deadline / reload)
  Identical StateManager updates, DisplayLists, ARIA JSON, and host timer deadlines
  in server-driven and browser-local (`LocalSession`) modes.
```

## 2. `host:ui@1` Interface & Sandboxing

Defined in `oxiscript/oxiscript-abi/idl/ui.idl` (`oxiscript_abi::idl::UI_IDL`), exposed in `oxiscript-cli::project::builtin_hosts()`, `oxiscript-playground::host_interfaces()`, and documented in `docs/oxiscript/abi.md` (section 5.5):

- **Page-scoped scalar state (`get_i64`, `set_i64`, `get_bool`, `set_bool`, `get_str`, `set_str`)**:
  - Backed by `PageStateStore` keyed by normalized logical page id (`PageRef::page`), never shared with other pages and mirrored only for the currently active page's `<input bind-value>` + script-owned keys into `StateManager`.
  - `_`-prefixed session metadata keys (`_username`, `_auth_method`, `_is_web`, `_app_token`, etc.), empty keys, and keys > 256 bytes return `STATUS_DENIED` (`2`).
  - Host status codes: `16` = key not set, `17` = type mismatch, `18` = host quota exceeded (`MAX_KEYS_PER_PAGE=256`, `MAX_PAGE_STATE_BYTES=65536`, `MAX_STR_LEN=16384`).
- **Rendering & actions (`request_render`, `on_action`, `@host export`)**:
  - THTML `event-htmx` targets dispatch to `ui.on_action(action, cb)` callbacks and/or `@host export` functions matching the action name (with optional `oxs:` prefix stripped).
- **Timers (`set_timeout`, `set_interval`, `cancel_timer`, `oxi_tick`)**:
  - Bounded generational `Timer` handles (`MAX_TIMERS=64`) driven deterministically by `EventLoop::tick(now)` and reflected in `EventLoop::next_deadline(now)` (returns `None` when idle).
  - One-shot `set_timeout` closures remain retained until `take_events` delivers `OnTimer` and are queued for `oxi_release` on the subsequent quiescent pump.
- **Between-event housekeeping**:
  - `oxiscript_runtime::Runtime::pump()`, `tick()`, and `call_export()` execute `maybe_collect_cycles()` between turns with wall-time pump caps disabled (`no_clock: true`, `pump_wall_micros = 0`) so native server and browser WASM remain bit-identical.

## 3. Hot Reload & Diagnostics

- On `InputEvent::Reload`:
  - `EventLoop::reload_current_source()` reparses the `.thtml` document and calls `PageScriptController::load_for_doc`.
  - If compilation or `oxi_init` fails, `LiveScript` keeps the previous valid instance active (including its timers and `on_action` closures) and renders a clear diagnostic banner (`#oxs-diagnostic-banner`) at the top of the page DOM.
  - On valid reload, the runtime swaps the Wasm instance atomically (dropping old closures and timers while keeping `PageStateStore`), removes any diagnostic banner, and runs `oxi_init` / `oxi_tick`.
  - Runtime traps during an event or timer tick poison the instance cleanly and render `#oxs-diagnostic-banner` without crashing the session.

## 4. Files Changed & Created

- **OxiScript ABI & Tooling**:
  - `oxiscript/oxiscript-abi/idl/ui.idl` (new): canonical `host:ui@1` IDL.
  - `oxiscript/oxiscript-abi/src/idl.rs`: exported `UI_IDL` + parser signature test `ui_idl_parses_with_expected_signatures`.
  - `oxiscript/oxiscript-cli/src/project.rs`: added `idl::UI_IDL` to `builtin_hosts()`.
  - `oxiscript/oxiscript-playground/src/lib.rs`: added `idl::UI_IDL` to `host_interfaces()`.
  - `docs/oxiscript/abi.md`: added Section 5.5 (`host:ui@1`).
- **THTML / Page Sources / Local Mode**:
  - `oxiterm-renderer/src/arena.rs`, `document.rs`, `lib.rs`, `parser/thtml.rs`: added `ScriptTag` & `extract_script_blocks` (inline or `src=`, optional `caps="..."`, rejecting missing/unsupported `lang` or ambiguous source).
  - `oxiterm-core/src/page_source.rs`: added `PageSource::load_text_asset`, `MemPageSource::with_dirs_and_assets` + `.oxs` containment validation.
  - `oxiterm-server/src/fs_page_source.rs`: implemented `FsPageSource::load_text_asset` with `resolve_media`, `.oxs` extension check, hidden-segment refusal, symlink/hardlink checks, and 512 KiB size cap.
  - `oxiterm-server/src/local_mode.rs`: `scan_page` / `LocalIndex` bundles referenced `.oxs` files into `pages.json` (`"scripts"`) + `index_json_bundles_referenced_oxs_scripts` unit test.
  - `oxiterm-web/src/local.rs`, `oxiterm-web/src/local_wasm.rs`: added `LocalSession::new_with_assets` and loaded `pages.json["scripts"]` into `MemPageSource`.
  - `oxiterm-cli/src/main.rs`: watch referenced `src="..."` `.oxs` files for hot reload.
- **OxiScript Host Runtime & EventLoop Integration**:
  - `oxiterm-core/Cargo.toml`, `src/lib.rs`, `src/state.rs`: added `oxiscript-{abi,check,lower,runtime,syntax}` deps (keeping `core_boundary` clean) and `StateManager::iter()`.
  - `oxiterm-core/src/script.rs` (new): `PageStateStore`, `UiProvider`, `UiCap`, source-hash `compile_cached`, capability gating, `PageScriptController`, and `#oxs-diagnostic-banner`.
  - `oxiterm-core/src/event_loop.rs`: wired `PageScriptController` into `prepare_session`, `load_page`, `reload_current_source`, `handle_htmx_target`, `tick`, and `next_deadline`.
- **Demo & Tests**:
  - `examples/oxs-counter.thtml`, `examples/oxs-counter.oxs` (new): counter (`inc`/`dec` callbacks + `@host export reset`), toggle (`running`), and 500ms interval timer.
  - `oxiterm-core/tests/script_8s1.rs` (new): 5 end-to-end tests covering demo, hot reload state retention + failure fallback, capability/page-scope isolation, cycle collection + mid-stream reload, and runtime trap banner resilience.
  - `oxiterm-web/tests/local_vs_thin.rs`: added `oxs_counter_demo_local_equals_server_driven_and_runs_offline` comparing local (`actions: false`) vs server-driven `EventLoop` across clicks, timer ticks, toggle, and `@host reset`.

## 5. Verification & Gate Counts

| Crate / Check | `cargo test --no-fail-fast` | `cargo clippy --all-targets -- -D warnings` | Notes |
|---|---|---|---|
| `oxiscript-syntax` | 87 passed, 0 failed, 2 ignored | pass | `bad_actor_8p_gen` fuzz oracles ignored by default |
| `oxiscript-abi` | 52 passed, 0 failed | pass | Includes `ui_idl_parses_with_expected_signatures` |
| `oxiscript-ir` | 45 passed, 0 failed | pass | |
| `oxiscript-rc` | 66 passed, 0 failed, 7 ignored | pass | Heavy/measurement ignored by default |
| `oxiscript-wasm` | 113 passed, 0 failed, 3 ignored | pass | Manual/long ignored by default |
| `oxiscript-check` | 188 passed, 0 failed | pass | |
| `oxiscript-runtime` | 83 passed, 0 failed, 1 ignored | pass | `reload_does_not_leak` ignored by default |
| `oxiscript-lower` | 262 passed, 0 failed, 41 ignored | pass | Release-only `#[ignore]` heavy tests skipped in debug |
| `oxiscript-cli` | 63 passed, 0 failed | pass | Plus `oxi check examples/oxs-counter.oxs`: `ok: 1 file(s) checked, 0 warning(s)` |
| `oxiscript-playground` | 25 passed, 0 failed, 1 ignored | pass | `mutation_fuzz_no_panic` ignored by default |
| `oxiscript-bench` | 23 passed, 0 failed | pass | |
| `oxiterm-proto` | 29 passed, 0 failed | pass | |
| `oxiterm-renderer` | 192 passed (`unit`, `bad_actor_76`, `clickable_ambiguous_width`, `display_list_equivalence`, `font_tui_identity`, `media_parity`, `test_rlottie`), 1 failed (`golden_cells`: missing baseline for new demo) | pass | `golden_cells` failed ONLY on `oxs-counter@80x24.txt` and `oxs-counter@120x40.txt` (missing baseline; `OXI_BLESS*` forbidden) |
| `oxiterm-core` | 111 passed, 0 failed | pass | Plus `cargo check -p oxiterm-core --target wasm32-unknown-unknown` pass |
| `oxiterm-web` (default & `--features local`) | 49 passed, 0 failed | pass | Plus `--target wasm32-unknown-unknown` check (both `--no-default-features` and `--features local`) pass |
| `oxiterm-server` | blocked (did not build) | blocked | Missing `oxiterm-server/assets/pkg/*` (needs `wasm-pack`, outside sandbox allowlist) |
| `oxiterm-cli` | blocked (did not build) | blocked | Depends on `oxiterm-server` (`assets/pkg/*`) |

## 6. Baselines To Bless After Review

- `oxiterm-renderer/tests/golden/oxs-counter@80x24.txt` (missing)
- `oxiterm-renderer/tests/golden/oxs-counter@120x40.txt` (missing)
- Reason: `examples/oxs-counter.thtml` was added as required by deliverable 6; `golden_cells` automatically snapshots every `.thtml` under `examples/`. All existing golden baselines passed unchanged. Bless with `OXI_BLESS=1 cargo test -p oxiterm-renderer --test golden_cells` once reviewed.

## 7. What Is Not Done & Open Questions

- **Server WASM asset bundle rebuild & server-crate test run**: `wasm-pack` could not run inside this environment (`assets/pkg/*` missing in git worktree), so `oxiterm-server` and `oxiterm-cli` compilation/tests (including `fs_page_source.rs` and `local_mode.rs` edits) were not executed here and remain to be verified once `wasm-pack` runs.
- **Multiple `<script lang="oxs">` tags per page**: Currently constrained to at most one `<script lang="oxs">` per `.thtml` page (a clear diagnostic banner is shown if > 1 is present); composing multiple modules or multiple script tags per page is deferred to follow-up slices.
- **Script reload without `.thtml` edit during standalone `FsPageSource` file-watch**: `oxiterm-cli` now watches referenced `.oxs` files alongside `.thtml`, whereas raw `MemPageSource` tests reload on `InputEvent::Reload` after updating page/script content.
- **Open question**: Should `oxiscript/oxiscript-cli/templates/oxiui-page` (and `bad_actor_8t` corpus examples if any) be migrated off the widget-creating placeholder `idl/ui.idl` (`ui.page`, `ui.button`, `ui.text`) to `host:ui@1` in a follow-up UI-widget slice, or kept scoped as a separate template until Stage 8.G?
