# Stage 8.S1 + U.S1: BAD ACTOR report

Reviewer: Claude Opus 5.5 (BAD ACTOR, owner rule D-33), 2026-11-27.
Target: branch `gemini-s1`, HEAD `f9b8d66` (Gemini's implementation `f0a72f8` plus the fixes in `f9b8d66`).
Mandate: break it, do not fix it.

## Tests

| File | Contents |
|---|---|
| `oxiterm-core/tests/bad_actor_8s1.rs` | Findings BA-S1-01..06, 08, 09; probes; fuel calibration |
| `oxiterm-server/tests/bad_actor_8s1.rs` | Findings BA-S1-07, 10, 11; file-access probes |

How to run:

- `cargo test --release -p oxiterm-core --test bad_actor_8s1 -- --include-ignored`
- `cargo test --release -p oxiterm-server --test bad_actor_8s1`

Tests marked heavy (calibration, 08, 09, lock measurement) are ignored in debug builds. A `ba_s1_*` test fails on `f9b8d66` and its assertion states the expected behaviour. A `probe_*` test is an attack that held and passes.

Calibration on this machine (release build): `fuel_per_call` = 10M is about 250k iterations of a simple loop and about 4 ms of wall time. `pump_fuel` = 30M is about 12 ms.

## Findings

| Id | Sev | Area | Test |
|---|---|---|---|
| BA-S1-08 | **High** | Guest use-after-free / control-flow hijack | `ba_s1_08_stale_ontimer_delivered_after_closure_release` |
| BA-S1-06 | **High** (streamed mode) | Script source rendered to the client | `ba_s1_06_close_tag_inside_inline_script_renders_source_as_text` |
| BA-S1-01 | **Medium** | Liveness: the loop never sleeps | `ba_s1_01_zero_timeout_rearm_never_lets_the_loop_sleep` |
| BA-S1-09 | **Medium** | Liveness: unbounded timer backlog, clicks dropped | `ba_s1_09_interval_backlog_grows_without_bound_and_starves_actions` |
| BA-S1-03 | **Medium** | Capability scope: `set_*` ignores `state-keys` | `ba_s1_03_set_outside_state_keys_overwrites_app_server_key` |
| BA-S1-04 | **Medium** | State integrity: navigation deletes App Server keys | `ba_s1_04_navigation_deletes_key_last_written_by_app_server` |
| BA-S1-02 | Low-Medium | Semantics: a cancelled timer still fires | `ba_s1_02_cancelled_interval_still_fires_in_the_same_tick` |
| BA-S1-07 | Low-Medium | A dot-directory above the app root breaks `src=` | `ba_s1_07_dot_directory_above_app_root_refuses_every_script` |
| BA-S1-10 | Low | A directory symlink into a hidden dir is followed (server) | `ba_s1_10_fs_loader_follows_directory_symlink_into_hidden_dir` |
| BA-S1-11 | Low | Same, in the local-mode `pages.json` bundle | `ba_s1_11_local_bundle_follows_directory_symlink_into_hidden_dir` |
| BA-S1-05 | Low | Raw control characters in the banner text | `ba_s1_05_banner_carries_raw_control_characters` |

### BA-S1-08 (High): a stale `OnTimer` is delivered with a freed closure pointer, so another closure's code runs

**Steps that trigger it:**

1. The page has eight intervals that burn about 7M fuel each, plus a victim interval V, all due on the same tick.
2. Burner 1 calls `cancel_timer(V)`.
3. The first pump stops when `pump_fuel` is used up, after burner 5. V's `OnTimer` is still in the runtime queue.
4. `cancel_timer` has already pushed V's closure to `releases`. `tick` sees releases pending and runs a second pump.
5. That pump releases V's closure first (releases and events alternate).
6. Burner 6 allocates a new `set_timeout(1_000_000, …)` closure, which reuses the freed slot.
7. The stale `OnTimer(V)` is then delivered with the old pointer.

**Expected:** V never runs, the script is not poisoned, and the new closure does not run.

**Actual:** `hijack=Some(1)`. The 1 000-second timeout's closure ran at t=103 ms, called through V's stale pointer.

**Why it matters:**

- This is a use-after-free inside the guest heap that a page script can trigger at will.
- It is a type-confusion and control-flow hijack inside the sandbox. Wasm still bounds it to the instance, so this is not a sandbox escape.
- It breaks the language's memory-safety promise. In a less lucky layout it could corrupt the heap.

**Root cause:**

- `UiCap::cancel_timer` releases right away. So does `on_action`/`on_change` re-registration, which also releases the old closure right away.
- None of them check whether an event for that closure is still queued, either in `UiInstanceState::pending_events` or in the runtime's own queue.
- The same hazard applies to re-registering `on_change(k)` while a deduplicated `OnChange(k)` with the old closure is still pending.

**Fix direction:** drop or invalidate queued events for a closure before releasing it. Alternatively, defer the release until no queued event references it.

### BA-S1-06 (High in streamed mode): `"</script>"` inside an inline script turns the rest of the source into page text

`extract_script_blocks` ends the body at the first `</script`, even inside a string literal. The rest of the source becomes THTML text. The parsed document then contains this text node:

```
"\";\n    const SECRET: string = \"hunter2-salt\";\n    export function main(ui: Ui): void {...}\n  </script>"
```

It is rendered to server-driven clients. The script also fails to compile, so a banner is shown.

**Expected:** a parse error (as HTML does). Script source must never become page content.

The owner's security model says streamed mode leaks no logic, and this breaks it.

### BA-S1-01 (Medium): a self-re-arming `set_timeout(0)` keeps `next_deadline` at "now" forever

The test ticks 2000 times at one instant; the callback ran 2000 times. There is no minimum delay and no per-tick cap.

A single page pins a server core, and in local mode it pins the browser's main thread. A `set_interval(1)` gives 1000 wake-ups per second per session. A script can do the same thing if `oxi_tick` returns `now`.

**Expected:** a clamp (for example the browsers' 4 ms after nesting) or a per-tick budget, after which the deadline moves forward.

### BA-S1-09 (Medium): timer events accumulate without bound, and user actions are dropped

`advance_timers` pushes one `OnTimer` per due interval on every tick. There is no bound, and no coalescing with an `OnTimer` already pending for the same timer. A pump only delivers about `pump_fuel` worth of work.

Measured with ten 1 ms intervals of 7M fuel each:

- After 60 ticks the newest delivered `now_ms` is 30, so callbacks run 30 ms late and the lag keeps growing.
- A click (`inc`) at that point was not handled: `count` stayed 0. The pending queue was past `MAX_TIMERS*4`, so `queue_action` silently dropped it.
- Memory grows linearly for as long as the page stays open.

**Expected:**

- At most one pending `OnTimer` per timer (coalesce, as browsers do).
- User actions never dropped behind timer work.

### BA-S1-03 (Medium): `state-keys` does not limit writes

With `<script state-keys="a">`, `ui.set_str("role", "admin")` succeeds. The value is flushed into the session `StateManager`, overwriting the App Server's `role`. If a page binds that key, the next dispatch sends it to the App Server.

`get_*` reads are effectively scoped, because only visible keys are mirrored into the store. `set_*` only checks `is_valid_script_key`.

**Expected:** with an explicit list, writes outside it return `STATUS_DENIED`. The page's list is the script's whole view of shared state.

The spec (`abi.md` 5.5) only says the list caps `watch`/`on_change`. This is a spec gap; the owner should decide.

### BA-S1-04 (Medium): navigation deletes keys the App Server wrote

The sequence:

1. A page script writes `msg`.
2. The App Server later pushes `msg = "from server"`.
3. The user navigates.

`switch_page` calls `state_mgr.remove` for every key in `active_script_keys`, so the App Server's current value of `msg` is gone (`None`).

The cause is that `mirror_visible_from_state_manager` clears `script_written` only for keys the script watches, so an unwatched key stays "owned" by the script. Navigating back also restores the script's stale value over whatever the App Server set (`restore_page_to_state_manager`).

### BA-S1-02 (Low-Medium): a cancelled interval still fires

Intervals A and B are due on the same tick. A's callback calls `cancel_timer(B)`, which returns `Ok`, yet B's callback still runs in that tick (`b_runs = 1`).

The OnTimer event for B was already queued. This is the benign variant of BA-S1-08: here the closure is released only after delivery.

**Expected:** as with `clearTimeout`, a cancelled timer never fires.

### BA-S1-07 (Low-Medium): any dot-directory above the app root disables `src=` scripts

`FsPageSource::load_text_asset` runs the hidden-segment check on the full resolved path, not on the path relative to the root. A root like `/srv/.deploy/app`, `~/.local/share/x`, or this repo's own `.claude/worktrees/...` refuses every `src="x.oxs"` with `Unavailable`.

The local-mode bundler checks the root-relative path, so the two modes behave differently for the same app.

### BA-S1-10 / BA-S1-11 (Low): directory symlinks are followed into hidden directories

`gitdir -> .git` (inside the root) lets `src="gitdir/x.oxs"` load `.git/x.oxs` on the server and bundle it into `pages.json`.

The hidden check runs on the lexical path, and `symlink_metadata` only refuses a symlink as the last component. The `local_mode` module docs say "symlinks ... are never followed".

This needs an app author to plant the link, hence Low. The `.oxs` extension requirement limits it further.

The check-then-read pattern (`symlink_metadata` followed by `read_to_string`, rather than open once and check the descriptor as `read_media_checked` does) also leaves a swap race. A FIFO or a growing file swapped in after the check would block the session thread or bypass the 512 KiB cap. This is recorded from code reading; there is no test.

### BA-S1-05 (Low): the banner carries raw control characters

`failed to load script `{src}`` embeds the raw `src` attribute, and `media_src_is_plain` allows ESC/BEL. The banner `Text` node therefore holds `\x1b]0;owned\x07\x1b[2J`.

The TUI cell path did not pass them through: the captured cells had no control characters. The raw string still reaches every other consumer of the DOM text (GUI display list, ARIA JSON, logs).

**Expected:** control characters stripped or escaped in diagnostics.

## Design notes (no test, for the owner)

- **N-1 Diagnostics are shown to end users.** Compile errors (codes, messages, line/column) and trap details appear on the page for streamed clients too. For login or banking pages this exposes internals. Suggest: show details only in dev or when a reload watcher is attached; show a generic message in production.
- **N-2 Local mode ships everything.** With `OXITERM_LOCAL_MODE=1`, `pages.json` carries every page, including inline scripts, and every referenced `.oxs`. There is no per-page "server-only" opt-out, so an app cannot mix a local page with a streamed-only sensitive page under one root. This predates 8.S1 for THTML, but scripts now make it a logic leak.
- **N-3 Without `state-keys`, every non-`_` session key is visible.** A script can `watch()` any such key, including `<input bind-value="password">` fields. This is within the "passed through `main`" rule, because the page granted `host:ui`. Consider making `state-keys` mandatory when the page has inputs, or warning when it is missing.
- **N-4 Scripts can take over actions.** A script `on_action(name)` or `@host export name` silently takes over a built-in or App Server action of the same name; `try_dispatch` is skipped.
  - `export_type` does not filter reserved names, so `event-htmx="oxi_init"` takes the script branch and shows a "not a user export" banner instead of falling through.
  - An export with two `i32` parameters receives a string's pointer and length when its action fires (type confusion; deterministic).
- **N-5 Guest code runs under the session state lock.** Guest code and the compiler run while holding `session.state.write()`. A maximal handler holds it for about 4 ms, a tick with two full pumps for about 25 ms, plus compile time for a large script on load or reload. Patch pushes wait for this lock. This is acceptable now; note it for U.Cpu.

## Attacks that held (passing probes and code reading)

- **Capability widening:** `host:state` and other interfaces cannot be imported (only Ui and Log are registered). `caps=` with unknown or versioned entries narrows correctly. A cached module never carries another page's grants (the cache matches on full source text, and grants are computed per tag). (`probe_caps_cannot_be_widened_and_cache_does_not_carry_grants`)
- **Reserved keys:** `_app_token`, `_username` and similar keys are denied for get/set/watch/on_change even when listed in `state-keys`. The App Server's `_app_token` never enters the page store. A key outside the list is denied for `watch`. (`probe_reserved_keys_denied_even_if_listed`)
- **Session isolation:** two sessions on the same page have separate state, timers and callbacks (one `PageScriptController` per `EventLoop`). (`probe_two_sessions_same_page_are_isolated`)
- **Reload:**
  - A reload with a queued `OnChange` and a due timer drops the old queue safely.
  - A reload of a poisoned instance with a good script recovers and removes the banner.
  - A failing reload keeps the old instance (Gemini's tests).
  - (`probe_reload_with_queued_events_and_recovery_from_poison`)
- **Server loader refusals:** traversal (`..`, `%2e`, backslash, NUL), absolute paths, `scheme:`, hidden files, hidden directories by name, final-component symlinks inside and outside the root, hard links, FIFOs, wrong or uppercase extension, non-UTF-8 and over-512-KiB files are all refused. (`probe_fs_script_loader_refuses_everything_but_plain_files`)
- **Local bundle:** contains only referenced plain `.oxs` files. Unreferenced, outside, hidden, symlinked, hard-linked or wrong-extension files are never bundled. (`probe_local_index_bundles_only_referenced_plain_scripts`)
- **Client-chosen actions:** a client cannot name an action. Every `handle_htmx_target` caller takes the target from DOM attributes; `NavigateTo` only reaches pages.
- **Secrets on the wire:** `ScriptTag` and inline source are not serialized into any outbound frame (no `Serialize` on the arena or document; `scripts()` is used only by the controller and the local bundler). Module bytes never leave the server. The only leaks found are BA-S1-06 and the diagnostic banner (N-1).
- **Fuel:** an infinite loop in a handler traps on fuel (10M) and poisons only the script; the session goes on (Gemini's test, confirmed).

## Verdict

**Merge after fixes.**

Must fix before merge:

- BA-S1-08 (guest use-after-free through stale callback events)
- BA-S1-06 (script source rendered to streamed clients)
- BA-S1-01 and BA-S1-09 (a page script can spin or flood a session)
- BA-S1-04 (navigation deletes App Server state)

For the owner to decide:

- BA-S1-03 (should `state-keys` also limit writes?)
- N-1 (diagnostics in production)
- N-2 (local mode ships every page and script)

The rest can be follow-ups. Do not bless the `oxs-counter` golden baselines until the demo is final.
