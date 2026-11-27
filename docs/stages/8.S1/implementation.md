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
  - Backed by `PageStateStore` keyed by normalized logical page id (`PageRef::page`), never shared with other pages.
  - `_`-prefixed session metadata keys (`_username`, `_auth_method`, `_is_web`, `_app_token`, etc.), empty keys, and keys > 256 bytes return `STATUS_DENIED` (`2`) on `get_*`, `set_*`, `watch`, and `on_change`, and are ignored in `<script state-keys="...">`.
  - Host status codes: `16` = key not set, `17` = type mismatch, `18` = host quota exceeded (`MAX_KEYS_PER_PAGE=256`, `MAX_PAGE_STATE_BYTES=65536`, `MAX_STR_LEN=16384`, `MAX_TIMERS=64`, `MAX_ACTIONS=64`, `MAX_CHANGE_WATCHERS=64`).
- **Explicit key visibility (`state-keys` / `watch` / `on_change`)**:
  - External `StateManager` keys (written by App Server patches, `event-htmx` actions, DOM `<input bind-value>`, or drag bindings) are **not** implicitly mirrored via "keys the script already touched".
  - A script may only see external keys that are either **granted by the page** via `<script lang="oxs" state-keys="k1, k2">` (alias `keys="..."`, which also caps `watch`/`on_change` to those keys and returns `STATUS_DENIED` outside them) or **declared by the script** via `ui.watch(key)` / `ui.on_change(key, cb)` when `state-keys` is omitted.
  - Script writes (`ui.set_*`) mark only the written `dirty_keys` for outbound flush to `StateManager` (for THTML `bind-*` rendering) without granting inbound visibility into external writes on un-declared/un-granted keys.
- **External state subscriptions (`on_change`) & concurrent write ordering**:
  - `ui.on_change(key, cb)` delivers `OnChange(key)` callbacks deterministically between turns (`EventLoop::tick` / `LocalSession::pump`, queued like timers and pulling `next_deadline` to `now` while pending) when App Server patches (`AppResponse`/`PushPatch`), built-in `event-htmx` actions, DOM `<input>` edits, or drag updates change the key; never when the script itself writes `key`.
  - **Ordering rule**: last write in the defined event order wins. Within each step, queued input events run in arrival order (`handle_event`), followed by `tick(now)` (`OnChange` callbacks, then due timers, then `oxi_tick`). Script turns flush only `dirty_keys` (never clobbering untouched App Server keys), and external writes mirror only changed visible keys without setting `dirty_keys`.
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
  - If compilation or `oxi_init` fails, `LiveScript` rolls back any partial `PageStateStore` writes from the failed reload, keeps the previous valid instance active (including its timers, `on_action`, and `on_change` closures), and renders a clear diagnostic banner (`#oxs-diagnostic-banner`) at the top of the page DOM.
  - On valid reload, the runtime swaps the Wasm instance atomically (dropping old closures, watchers, and timers while keeping `PageStateStore`), removes any diagnostic banner, and runs `oxi_init` / `oxi_tick`.
  - Runtime traps during an event or timer tick poison the instance cleanly and render `#oxs-diagnostic-banner` without crashing the session.

## 4. Files Changed & Created

- **OxiScript ABI & Tooling**:
  - `oxiscript/oxiscript-abi/idl/ui.idl`: canonical `host:ui@1` IDL including `OnChange`, `watch`, and `on_change`.
  - `oxiscript/oxiscript-abi/src/idl.rs`: exported `UI_IDL` + parser signature test `ui_idl_parses_with_expected_signatures`.
  - `oxiscript/oxiscript-cli/src/project.rs`: added `idl::UI_IDL` to `builtin_hosts()`.
  - `oxiscript/oxiscript-playground/src/lib.rs`: added `idl::UI_IDL` to `host_interfaces()`.
  - `docs/oxiscript/abi.md`: Section 5.5 (`host:ui@1` IDL, explicit key visibility, `on_change`, and concurrent write ordering rule).
- **THTML / Page Sources / Local Mode**:
  - `oxiterm-renderer/src/arena.rs`, `document.rs`, `lib.rs`, `parser/thtml.rs`: `ScriptTag` (`src`, `inline`, `caps`, `state_keys` via `state-keys="..."` / `keys="..."`) & `extract_script_blocks`.
  - `oxiterm-core/src/page_source.rs`: `PageSource::load_text_asset`, `MemPageSource::with_dirs_and_assets` + `.oxs` containment validation.
  - `oxiterm-server/src/fs_page_source.rs`: `FsPageSource::load_text_asset` with `resolve_media`, `.oxs` extension check, hidden-segment refusal, symlink/hardlink checks, and 512 KiB size cap.
  - `oxiterm-server/src/local_mode.rs`: `scan_page` / `LocalIndex` bundles referenced `.oxs` files into `pages.json` (`"scripts"`, passing `Some(&canon_base)` to `resolve_media`) + `index_json_bundles_referenced_oxs_scripts` unit test.
  - `oxiterm-web/src/local.rs`, `oxiterm-web/src/local_wasm.rs`: `LocalSession::new_with_assets` and loading `pages.json["scripts"]` into `MemPageSource`.
  - `oxiterm-cli/src/main.rs`: watch referenced `src="..."` `.oxs` files for hot reload.
- **OxiScript Host Runtime & EventLoop Integration**:
  - `oxiterm-core/Cargo.toml`, `src/lib.rs`, `src/state.rs`: `oxiscript-{abi,check,lower,runtime,syntax}` deps (keeping `core_boundary` clean) and `StateManager::iter()`.
  - `oxiterm-core/src/script.rs`: `PageStateStore` (per-key `dirty_keys`, atomic reload snapshot/rollback), `UiProvider`, `UiCap` (`watch`, `on_change`), source-hash `compile_cached`, capability & key-visibility gating, `PageScriptController`, and `#oxs-diagnostic-banner`.
  - `oxiterm-core/src/event_loop.rs`: wired `PageScriptController` into `prepare_session`, `load_page`, `reload_current_source`, `handle_htmx_target`, `apply_app_patch`, `apply_key_to_focused_input`, drag state updates, `StatePatched`, `tick`, and `next_deadline`.
- **Demo & Tests**:
  - `examples/oxs-counter.thtml`, `examples/oxs-counter.oxs`: counter (`inc`/`dec` callbacks + `@host export reset`), toggle (`running`), 500ms interval timer, and `event-htmx="inc:step"` + `ui.on_change("step", ...)` updating `step_label` and step size.
  - `oxiterm-core/tests/script_8s1.rs`: 8 end-to-end tests covering demo + `on_change(step)`, hot reload state retention + atomic failure rollback, capability/page-scope isolation, cycle collection + mid-stream reload, runtime trap banner resilience, `on_change` delivery between turns (AppResponse/PushPatch/`event-htmx`/DOM `<input>`), last-write-wins concurrent ordering, and explicit key visibility (`watch` / `state-keys` / `_`-denial).
  - `oxiterm-web/tests/local_vs_thin.rs`: extended `oxs_counter_demo_local_equals_server_driven_and_runs_offline` with `inc:step` + `on_change`, and added `oxs_on_change_and_concurrent_write_ordering_local_equals_server_driven` comparing local vs server-driven `EventLoop`.

## 5. Verification & Gate Counts

| Crate / Check | `cargo test --no-fail-fast` | `cargo clippy --all-targets -- -D warnings` | Notes |
|---|---|---|---|
| `oxiscript-syntax` | 87 passed (86 tests + 1 doctest), 0 failed, 2 ignored | pass | `bad_actor_8p_gen` fuzz oracles ignored by default |
| `oxiscript-abi` | 52 passed, 0 failed | pass | Includes updated `ui_idl_parses_with_expected_signatures` |
| `oxiscript-ir` | 45 passed, 0 failed | pass | |
| `oxiscript-rc` | 66 passed, 0 failed, 7 ignored | pass | Heavy/measurement ignored by default |
| `oxiscript-wasm` | 113 passed, 0 failed, 3 ignored (`--release`) | pass | `bad_actor_link_merge` `f64_text_matches_documented_format_1e6` is heavy in debug; ran full suite in `--release` |
| `oxiscript-check` | 187 passed in debug + 1 (`bad_actor_8t_perf`) passed in `--release`, 0 failed | pass | `bad_actor_8t_perf::growth_is_not_superquadratic` hit debug timing jitter (`exp 2.59` > `2.4`), passed in `--release` (12.52s) |
| `oxiscript-runtime` | 83 passed, 0 failed, 1 ignored | pass | `reload_does_not_leak` ignored by default |
| `oxiscript-lower` | 296 passed, 0 failed, 7 ignored (`--release`) | pass | Heavy suites (`bad_actor_link`, `bad_actor_link2`) run in `--release` |
| `oxiscript-cli` | 63 passed, 0 failed | pass | Plus `oxi check examples/oxs-counter.oxs`: `ok: 1 file(s) checked, 0 warning(s)` |
| `oxiscript-playground` | 25 passed, 0 failed, 1 ignored | pass | `mutation_fuzz_no_panic` ignored by default |
| `oxiscript-bench` | 23 passed, 0 failed | pass | |
| `oxiterm-proto` | 29 passed, 0 failed | pass | |
| `oxiterm-renderer` | 192 passed (`unit`, `bad_actor_76`, `clickable_ambiguous_width`, `display_list_equivalence`, `font_tui_identity`, `media_parity`, `test_rlottie`), 1 failed (`golden_cells`: missing baseline for new demo) | pass | `golden_cells` failed ONLY on `oxs-counter@80x24.txt` and `oxs-counter@120x40.txt` (missing baseline; `OXI_BLESS*` forbidden) |
| `oxiterm-core` | 114 passed, 0 failed | pass | Includes 8 tests in `script_8s1`; `cargo check -p oxiterm-core --target wasm32-unknown-unknown` pass |
| `oxiterm-web` (default & `--features local`) | 50 passed (default), 50 passed (`--features local`), 0 failed | pass | Includes `oxs_counter_demo_local_equals_server_driven_and_runs_offline` & `oxs_on_change_and_concurrent_write_ordering_local_equals_server_driven`; `--target wasm32-unknown-unknown` pass (`--no-default-features` & `--features local`) |
| `oxiterm-server` | 196 passed (`168` lib + trace tests, `10` `bad_actor_76`, `9` `bad_actor_local` with `--test-threads=1`, `3` `layout_incremental`, `4` `media_ssh_stream`, `2` `pointer_hit`), 0 failed | pass | `f5_walk_cost_unbounded` hit parallel FS contention in parallel run (86ms > 50ms) and passed cleanly with `--test-threads=1` |
| `oxiterm-cli` | 0 tests (compiles), 0 failed | pass | |

## 6. Baselines To Bless After Review

- `oxiterm-renderer/tests/golden/oxs-counter@80x24.txt` (missing)
- `oxiterm-renderer/tests/golden/oxs-counter@120x40.txt` (missing)
- Reason: `examples/oxs-counter.thtml` was added/extended for Stage 8.S1 + U.S1 (`on_change` demo button `Step +1` and `step_label`); `golden_cells` automatically snapshots every `.thtml` under `examples/`. All existing golden and server trace baselines passed unchanged. Bless with `OXI_BLESS=1 cargo test -p oxiterm-renderer --test golden_cells` once reviewed.

## 7. What Is Not Done & Open Questions

- **Multiple `<script lang="oxs">` tags per page**: Currently constrained to at most one `<script lang="oxs">` per `.thtml` page (a clear diagnostic banner is shown if > 1 is present); composing multiple modules or multiple script tags per page is deferred to follow-up slices.
- **Script reload without `.thtml` edit during standalone `FsPageSource` file-watch**: `oxiterm-cli` watches referenced `.oxs` files alongside `.thtml`, whereas raw `MemPageSource` tests reload on `InputEvent::Reload` after updating page/script content.
- **Open question**: Should `oxiscript/oxiscript-cli/templates/oxiui-page` (and `bad_actor_8t` corpus examples if any) be migrated off the widget-creating placeholder `idl/ui.idl` (`ui.page`, `ui.button`, `ui.text`) to `host:ui@1` in a follow-up UI-widget slice, or kept scoped as a separate template until Stage 8.G?

## 8. Deferred BAD ACTOR Design Notes (N-2, N-4, N-5)

Recorded from `docs/stages/8.S1/bad-actor.md` (no code changes in this pass; kept for owner/follow-up stages):

- **N-2 — Local mode ships every page and script (`OXITERM_LOCAL_MODE=1`)**:
  - *Issue*: `LocalIndex::build` bundles every `.thtml` page (including inline scripts) and every referenced `.oxs` under the app root into `pages.json`, with no per-page "server-only" opt-out.
  - *Status & Recommendation*: Now tracked as stage **U.Mix** (`docs/roadmap/oxiui.md`, owner decision **D-40** in `docs/roadmap/oxiscript.md`; not implemented in 8.S1). Add a per-page opt-out (e.g., `<screen local="false">` or `<script lang="oxs" server-only="true">`) or an app manifest allowlist/denylist checked by `LocalIndex::build` so sensitive pages and scripts stay strictly server-streamed even when local mode is enabled for the rest of the app.
- **N-4 — Scripts can shadow actions / reserved exports / `@host` `(i32, i32)` arity matching**:
  - *Issue*: A script `on_action(name)` or `@host export name` silently shadows built-in or App Server actions of the same name (`try_dispatch` skipped); `export_type` does not filter reserved ABI exports (`oxi_init`, etc.); and a `@host export` with two `i32` parameters is treated as `(ptr, len)` string-taking, which passes string pointers/lengths to unrelated `(i32, i32)` functions.
  - *Recommendation*: (1) Filter out reserved ABI export names (`oxiscript_abi::exports::is_reserved_export_name`) in `try_handle_action` so reserved names fall through rather than showing an error banner; (2) require an explicit `oxs:` prefix or page opt-in before shadowing App Server / built-in actions (or log a warning); (3) add explicit export type metadata in a future ABI minor bump or restrict `event-htmx` string arguments to `ui.on_action(name, cb)` so `(i32, i32)` `@host` exports are never misbound.
- **N-5 — Guest compilation and execution hold `session.state.write()`**:
  - *Issue*: `load_for_doc`, `try_handle_action`, and `tick` acquire `session.state.write()` across script compilation and Wasm execution, blocking App Server push updates for ~4–25 ms per turn (or compile time on load/reload).
  - *Recommendation*: Snapshot visible keys under a brief `session.state.read()` lock, release `session.state` while compiling (`compile_cached`) and executing Wasm (`pump` / `call_export` / `tick`), and re-acquire `session.state.write()` briefly afterward to flush `dirty_keys` (respecting `KeyWriter` so concurrent external pushes win). Track this for `U.Cpu`.
