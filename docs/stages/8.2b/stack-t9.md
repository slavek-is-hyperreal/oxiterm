# 8.2b T9: frame-size-aware stack and signal forwarding

Closes BA-2b2r2-08 (the 512-frame bound was not a byte bound) and owner note 5 of
`bad-actor-slice2-r2.md` (Ctrl-C no longer reached the native child).

## Decision: option (a), size the stacks and refuse above a ceiling

* **Frame metric** (`oxiscript_runtime::frame`): per defined function, `params + results + declared locals + deepest
  operand stack` in values, the stack height measured by the wasmparser validator. It is computed on the module the
  engine sees, that is after the meter, whose extra locals count.
* **Ceiling:** `exports::MAX_FRAME_VALUES = 1024`. The loader (`load::check_frames`, called from `Host::instantiate`)
  refuses a module above it with `OXS-E0434`. `build_exe` runs the same loader in `loader_preflight`, so a native build
  refuses the module before any C is written, in both fuel modes.
* **wasmi:** `Limits::max_stack_height` default is now `2 * 512 * MAX_FRAME_VALUES * 8` bytes (8 MiB, allocated lazily),
  so the value stack cannot run out before the depth counter.
* **Native:** `oxihost.c` runs the whole driver on a thread whose stack is
  `512 * MAX_FRAME_VALUES * 64 + 8 MiB` (`glue::guest_stack_bytes`, emitted into `oxi_glue.c`), with a 1 MiB guard.
  64 bytes per value covers a C compiler at `-O0`; `tests/t9_stack.rs` checks a frame at the ceiling at `-O0` and `-O1`.
  The stack-bounds code of the fault handler (`find_stack`) runs on that thread, so exit 125 still means a real overflow.
* **Why not weighted depth (b):** it would change the meter's guard (T7 owns it) and the reference `fuel` numbers of
  every program. Sizing needs no change to the meter or the cost table.

Consequence: a recursive function with a frame above 1024 values is refused at load instead of trapping at depth. The
reason code is `OXS-E0434`.

## Signals

`run_native` polls an atomic set by `forward_signal(sig)` and sends the signal to the child's process group;
`oxi-native run` installs SIGINT/SIGTERM handlers that call it (async-signal-safe: one atomic store), waits for the
child, prints its transcript and exits `128 + signal` (`NativeRun::shell_status`). The library installs no handler.

## Tests (`oxiscript/oxiscript-native/tests/t9_stack.rs`)

The frame metric; the loader at the ceiling and one above; the BA-2b2r2-08 probe as a parity test (wasmi against native,
frame at the ceiling, depths 0..3000, `-O0` and `-O1`); refusal on both paths; half-ceiling frames; SIGINT and SIGTERM to
the real `oxi-native` binary. The old probe `probe_large_frames_outrun_the_depth_counter` (3000 locals) now ends in
`OXS-E0434`; it is changed accordingly.

## For the merge

Shared files touched: `oxiscript-abi/src/exports.rs`, `codes.txt`, `CHANGELOG.md`; `oxiscript-runtime` (`load.rs`,
`runtime.rs`, `limits.rs`, new `frame.rs`). The meter and cost table are untouched.
