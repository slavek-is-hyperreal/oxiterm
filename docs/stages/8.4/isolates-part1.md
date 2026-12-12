# 8.4 part 1: isolates, channels, deterministic executor

Code: `oxiscript/oxiscript-runtime/src/iso/`. Spec: `docs/stages/8.4a/async-spec.md` sections 9 and 10.

## What exists

* `host:iso@1`, `host:tx@1`, `host:rx@1` (IDL in `oxiscript-abi/idl/`). `iso.idl` adds, beyond the
  spec's 13.4, `channel_with_length` (AS-74) and `start2_begin` (an isolate holding two ends).
* An isolate is one `Runtime` (own wasmi instance, memory, fuel, limits; `EntryDef`). A child gets
  `host:iso` only if its `EntryDef` says so (no accidental fork bombs). Other capabilities are the
  providers moved in; a `needs` line without one becomes a denied stub (Q-ASYNC-10: channel ends are
  generated from the entry, never listed by the user).
* Channels: declared capacity, FIFO, one sender and one receiver, copied byte blocks (Q-ASYNC-7: copies
  first), send on a full channel waits (`Done` after room appears), `try_send` returns status 16 (Busy,
  the value stays with the caller), declared length gives Overflow (19) on the extra send and
  Truncated (16 on `Rx`) on an early close. Dropping an end closes it, also when the isolate traps.
  Move semantics: after `start_begin` the parent's end answers Denied.
* `Network` plus the `Executor` trait (`iso/executor.rs` is the contract for the parallel executor of
  task T4). `DetExecutor` (`--sched=det`): round robin, or a seeded shuffled order for the gate tests.
* Choice log (`iso/choice.rs`): on by default, `[runtime] choice_log = false` in `oxi.toml` is the only
  switch (to be wired in the CLI), text format `oxi-choice-log 1`, strict parser, replay with divergence
  notes instead of traps.
* Deadlock (`OXS-E0880`): reached when no isolate made progress, nothing outside (timer, host) is
  pending; never a timeout. Report sorted by isolate path, so it is identical under every schedule.

## Not done (open)

* ~~`oxi run --sched/--replay` flags and the `[runtime]` table in `oxi.toml`~~: wired by task F3
  (`docs/stages/8.4/isolate-failure-f3.md`). Since F3 an isolate that stops by itself stops the whole network unless it
  was started supervised (D-63); the "child stop is an `Err` for the parent" tests use `start_supervised_begin`.
* Source locations in the deadlock report (the ABI carries no locations yet).
* Snapshots/hibernation (later, per the owner). A3 lowering (`isolate f(...)`) belongs to T1.
* Fuel of isolates with several tasks may differ between schedules (AS-63); tests compare exactly only
  single-callback isolates.

## Tests

`cargo test -p oxiscript-runtime --test iso` (16 tests, hand-written WAT): backpressure, gate
"parallel = sequential" with 64 randomised orders, deadlock report determinism, move/forged-handle
refusal, limits, child stop is an `Err` for the parent, no fork without the capability, declared length,
byte bounds, try_send log and replay, timer is not a deadlock.
