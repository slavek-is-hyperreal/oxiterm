# Stage U.Idle — Idle Wake-ups (implementation notes)

## Summary

Eliminated the periodic 1000 ms idle timer wake-up in `oxiterm-core` so an idle session sleeps with zero timer wake-ups in both server-driven mode and browser-local mode, while keeping all active wake sources (CSS transitions, active drag, SSH media animations, debounced resize timers, frame-limiter deferred renders, initial frame render) responsive and ensuring a dropped `try_send(Resize)` on a full queue still wakes the loop.

## What changed

1. **Core `next_deadline` returns `None` when idle (`oxiterm-core/src/event_loop.rs`):**
   - `EventLoop::next_deadline(&self, now: MonoTime) -> Option<MonoTime>` no longer synthesizes a `now + 1000 ms` fallback deadline.
   - It returns `Some(min_deadline)` only when at least one wake source is active:
     - `activity()` (`animation_controller.has_active()` || `has_active_animations()` || `active_drag.is_some()`) → `now + 16 ms`.
     - Pending debounced resize (`session.resize_debouncer.read().due_at()`) → debounce expiry (`pushed_at + 100 ms + 1 ns`).
     - Owed render (`(first_frame || render_carry || needs_render) && !output_paused`) → `frame_limiter.next_allowed().unwrap_or(now)`.
   - Otherwise returns `None`.
   - Note on blinking caret: OxiTerm has no blinking-caret timer in `oxiterm-core` or `oxiterm-renderer` (`<input>` renders statically with the `>`/`<` focus ring); tested that a focused `<input>` remains at zero idle timer wake-ups.

2. **Server driver long idle sleep & lock-free channel close (`oxiterm-core/src/event_loop.rs`, `oxiterm-server/src/backpressure.rs`, `oxiterm-server/src/session.rs`):**
   - `EventLoop::run()` now sleeps for the remaining SA-10 session idle timeout (`600 s - host.idle_for() + 1 ms`) when `next_deadline` returns `None`, instead of polling every 1000 ms.
   - Added `BoundedFrameChannel::close(&self)` and `reopen(&self)` so `ClientSession::close()` signals the shared channel condvar directly through `event_tx` without contending on `event_rx`'s mutex while `EventLoop::run()` is parked inside `wait_event` (preventing a 600 s shutdown stall and eliminating the prior up-to-1 s close latency).

3. **Dropped `try_send(Resize)` wake-up (`oxiterm-server/src/backpressure.rs`, `oxiterm-server/src/session.rs`, `oxiterm-server/src/web.rs`, `oxiterm-server/src/ssh/reactor.rs`):**
   - Added a sticky `woken` flag and `BoundedFrameChannel::wake(&self)` (and clamped capacity to `>= 1`) so an out-of-band wake interrupts a sleeping `recv_timeout` even if no item is enqueued or `try_send` dropped on a full queue.
   - Added `ClientSession::push_resize(cols, rows)` used by `web.rs` (`0x10`) and called `tx.wake()` in `ssh/reactor.rs` whenever `try_send(InputEvent::Resize)` does not return `SendResult::Sent`. Even if `InputEvent::Resize` is dropped or evicted before reaching `EventLoop::handle_event`, waking the loop re-evaluates `next_deadline` against `resize_debouncer.due_at()` and applies the resize on expiry.

4. **Browser local mode zero-timer idle (`oxiterm-web/src/local.rs`, `oxiterm-web/src/local_wasm.rs`, `oxiterm-server/assets/index.html`):**
   - `LocalSession::next_delay_ms` and `LocalApp::next_delay_ms` now return `Option<f64>` (`Some(0.0)` when the local reply queue is non-empty, else `next_deadline(now)` in ms, else `None`).
   - `index.html` `localPump()` schedules `setTimeout` only when `next_delay_ms` returns a finite non-negative delay; otherwise no timer is armed.
   - `fetchLocalAsset()` calls `localPump()` after `app.mount_asset()` for `.mmd` diagrams so mounted diagrams render immediately without relying on a 1 s idle tick.

5. **Clippy & doc updates:**
   - Fixed pre-existing `manual_let_else` lints in `oxiterm-proto/src/pathsafe.rs` and Rust 1.98 clippy lints in `oxiterm-core/tests/{local_vs_thin,core_boundary}.rs` and `oxiterm-web/tests/bad_actor_local.rs` so `--all-targets -- -D warnings` passes cleanly.
   - Updated `docs/ARCHITECTURE.md` §5 Dynamic Ticking Loop description.

## Files touched

- `oxiterm-core/src/event_loop.rs`
- `oxiterm-core/tests/core_boundary.rs`
- `oxiterm-core/tests/local_vs_thin.rs`
- `oxiterm-proto/src/pathsafe.rs`
- `oxiterm-server/src/backpressure.rs`
- `oxiterm-server/src/session.rs`
- `oxiterm-server/src/ssh/reactor.rs`
- `oxiterm-server/src/web.rs`
- `oxiterm-server/assets/index.html`
- `oxiterm-web/src/local.rs`
- `oxiterm-web/src/local_wasm.rs`
- `oxiterm-web/tests/local_vs_thin.rs`
- `oxiterm-web/tests/bad_actor_local.rs`
- `docs/ARCHITECTURE.md`

## Tests added / updated

- `oxiterm-core`:
  - `test_idle_session_zero_timer_wakeups_over_simulated_period` (0 wake-ups over simulated 600 s with focused `<input>`).
  - `test_wake_sources_media_and_drag_return_16ms_then_none` (SSH `.json`/`.riv`/`<video>` vs web, active drag start/end).
  - Updated `test_next_deadline_16ms_active_none_idle`, `test_step_api_counter_without_threads`, `test_resize_deadline_and_coalescing_without_threads`, `test_deferred_render_deadline_is_the_limiter_slot` to assert `None` when idle.
- `oxiterm-server`:
  - `backpressure::tests::test_wake_unblocks_sleeping_receiver_and_is_sticky`.
  - `session::tests::test_dropped_resize_on_full_queue_still_wakes_and_applies` (wake-only without queued `Resize`, plus full-queue saturation and eviction).
  - `session::tests::test_idle_driver_has_zero_timer_wakeups` (real `EventLoop::run()` thread over 1.2 s with counting `EventSource`).
- `oxiterm-web`:
  - Updated `local_vs_thin::next_delay_follows_the_core_deadline` to assert `None` when idle before/after resize.

## Gate counts (at stage completion)

- `oxiterm-core`: 100 passed (93 unit + 4 `core_boundary` + 3 `local_vs_thin`), 0 failed; `cargo clippy -p oxiterm-core --all-targets -- -D warnings` clean.
- `oxiterm-web`: 48 passed (31 unit + 7 `bad_actor_local` + 7 `local_vs_thin` + 3 `media_local`), 0 failed; `cargo clippy -p oxiterm-web --all-targets -- -D warnings` clean.
- `oxiterm-server --lib --no-default-features`: 113 passed (including all 18 `event_loop_trace` baselines unchanged), 0 failed; `cargo clippy -p oxiterm-server --lib --no-default-features -- -D warnings` clean.

## Not done / Environment notes

- `oxiterm-server` default `web` feature embeds `oxiterm-server/assets/pkg/{oxiterm_web,oxiterm_local}*.{js,wasm}`, which are absent in a fresh worktree and `wasm-pack` is not permitted in this environment. The `web` feature tests (`web::web_impl::tests`, `tests/bad_actor_76.rs`) therefore require the web bundle built by the lead.

## Baselines that would change

- None. All 18 trace baselines in `oxiterm-server/tests/traces/` pass unchanged.
