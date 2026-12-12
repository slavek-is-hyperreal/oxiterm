# 8.2b T9: frame-size-aware stack and signal forwarding

Closes BA-2b2r2-08 (the 512-frame bound was not a byte bound) and owner note 5 of
`bad-actor-slice2-r2.md` (Ctrl-C no longer reached the native child).

## Decision: option (a), size the stacks and refuse above a ceiling

* **Frame metric** (`oxiscript_runtime::frame`): per defined function, `params + results + declared locals + deepest
  operand stack` in values, the stack height measured by the wasmparser validator. It is computed on the module the
  engine sees, that is after the meter, whose extra locals count.
* **Ceiling:** `exports::MAX_FRAME_VALUES = 2048` (first 1024; raised in the wave merge, see below). The loader (`load::check_frames`, called from `Host::instantiate`)
  refuses a module above it with `OXS-E0434`. `build_exe` runs the same loader in `loader_preflight`, so a native build
  refuses the module before any C is written, in both fuel modes.
* **wasmi:** `Limits::max_stack_height` default is now `2 * 512 * MAX_FRAME_VALUES * 8` bytes (8 MiB, allocated lazily),
  so the value stack cannot run out before the depth counter.
* **Native:** `oxihost.c` runs the whole driver on a thread whose stack is
  `512 * MAX_FRAME_VALUES * 64 + 8 MiB` (72 MiB at 2048) (`glue::guest_stack_bytes`, emitted into `oxi_glue.c`), with a 1 MiB guard.
  64 bytes per value covers a C compiler at `-O0`; `tests/t9_stack.rs` checks a frame at the ceiling at `-O0` and `-O1`.
  The stack-bounds code of the fault handler (`find_stack`) runs on that thread, so exit 125 still means a real overflow.
* **Why not weighted depth (b):** it would change the meter's guard (T7 owns it) and the reference `fuel` numbers of
  every program. Sizing needs no change to the meter or the cost table.

Consequence: a function with a frame above 2048 values is refused at load instead of trapping at depth. The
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

## Wave merge: cap raised from 1024 to 2048, and what the cap means

The codegen gives every SSA value its own Wasm local, so the frame metric counts the length of a function, not the values live at one moment. The generated std-preview test drivers (`test_main.oxs`: csv 1962 values, jsonpatch 1097) were refused at 1024 and `std_preview::every_port_matches_the_original` failed; the libraries themselves are small (csv 441; the other test drivers peak at 982, 888 and below), the OxiPerf and example corpus peaks at 797, `std/json` 623, `std/regex` 313. The test drivers are a long straight list of cases in one function, the same shape as a real long function, so the cap is now 2048 (`wasmi` value stack 16 MiB lazily allocated; native guest stack 64 MiB plus 8 MiB margin virtual, touched lazily; check the i686 test machine before the next release). 1962 is close to the new cap: a longer generated driver will hit it again.

Still above the cap (compile fine, refused at load with `OXS-E0434`; `oxi build` succeeds, `oxi run` refuses): about 250 sequential loops, a 1000-case `switch`, 4000 straight-line statements in one function, an `else if` chain of several hundred, and an async function with about 75 awaits (an await costs about 26 frame values). Tests that generated such functions were changed to accept the refusal and to run a below-cap variant (`bad_actor_8g_limits`, `bad_actor_8l_robust`, `async_a3`). The 8.G finding F3 ("codegen accepts means the host loads") no longer holds. The real fix is liveness-based local reuse in the code generator; that is an owner decision (it also helps the meter and the native C stack).

## F1 (after the wave merge): the note above is resolved

Local reuse by liveness is implemented in the code generator, a function above the cap is refused at compile time, and the three test workarounds are reverted: see [frames-f1.md](frames-f1.md). The shapes listed above (about 250 sequential loops, a 1000-case `switch`, 4000 straight-line statements, about 75 awaits) now have frames of a few dozen values and load.
