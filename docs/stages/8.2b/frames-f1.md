# F1: local reuse by liveness, frame check at compile time, time-limit code

## Problem

`OXS-E0434` bounds the frame of a function (`params + results + locals + deepest operand stack`, `MAX_FRAME_VALUES` = 2048). The code generator gave every OxiIR value its own Wasm local, so the cap limited the *length* of a function, not the number of values live at one moment. Functions of about 250 sequential loops, a 1000-case `switch`, 4000 statements or about 75 awaits compiled with `oxi build` and were refused by `oxi run`: the invariant of 8.G F3 ("the code generator accepted it, so the host loads it") was broken.

## Design

1. **Local reuse (`oxiscript-wasm/src/localalloc.rs`).** The pass runs on the bytes of the finished body, after the peephole. The order matters: the peephole decides by "written once" and "read once" counts per local, so it must see one local per value; running reuse first would switch off constant folding, copy forwarding and the `set; get` stacking and raise fuel. After the peephole, locals that are no longer referenced disappear, and the rest are mapped onto slots, per value type, by a linear scan over live ranges.
   * live range of a local = `[first reference, last reference]` in code order. In structured Wasm control moves forward in code order except along a loop's back edge, and the lowering emits a block after the blocks that dominate it, so a value defined at `s` and read at `g` is live only inside `[s, g]`;
   * a local referenced inside a loop that was set before the loop started is live around the back edge: its range is extended to the end of that loop (loop-carried block parameters, values defined before a loop and read in it);
   * parameters, and locals whose first reference is a `local.get` (they would read their zero initial value), keep their own slot;
   * slots are handed out lowest-first, slots are numbered grouped by type (i32, i64, f32, f64): the output is deterministic.
   `CompileOptions::reuse_locals` (default `true`, doc-hidden) turns the pass off for differential tests.
2. **Compile-time refusal.** After linking and metering, `compile` measures every function of the final module with the same validator-based measure as the loader (`oxiscript-wasm/src/frame.rs`; a test checks that it agrees with `oxiscript_runtime::frame`) and refuses a module with a frame above `MAX_FRAME_VALUES`: `OXS-E0434`, naming the function, suggesting to split it. The loader check stays as defence for modules from elsewhere. Only `compile` / `oxi build` do this; `oxi check` does not run the code generator, so a function that is too big for the host is found by `oxi build`, not by `oxi check`.
3. **Time-limit code.** `--time-limit` / `--wall-limit` used `OXS-E0424`, whose registry title is "Capability denied". They now stop with the new `OXS-E0443` "Time limit reached"; `OXS-E0424` keeps its meaning. (Highest code in the registry on every branch was `OXS-E0442`.)

## Fuel

The cost table is unchanged (`COST_TABLE_VERSION` stays 2): same operators run, in the same order. The only difference is the entry charge for zeroing declared locals, `ceil(locals / 8)`, which is lower with fewer locals (D-55: a newer compiler lowering units is accepted; an increase would be a bug). `tests/f1_frames.rs::assert_equivalent` asserts for each shape, at opt 0, opt 1 and metered, equal results and `fuel_reuse <= fuel_noreuse` with a difference of at most `ceil(removed locals / 8) + 1`.

Recorded units (`oxiscript-native/tests/fuel_cost_t7.rs::RECORDED`, native `fuel: on`) were re-recorded: every number is equal or lower (init at most -2 units, run -0.00% to -2.07%, e.g. awfy_richards opt 0 310052002 -> 309171249, awfy_bounce opt 1 3708006 -> 3631196). Justification: the same operators run; only the entry charge `ceil(declared locals / 8)` per call fell with the locals. The test asserts that no new number is above the old one. Calibrations pinned to the earlier code generator version are therefore slightly conservative (they over-estimate by at most about 2%).

Other test changes: `oxiscript-runtime/tests/sec_8sec.rs` (the 1 000 000-locals loader cap test used 50 functions of 20 000 locals, which has a frame far above the cap and is refused by `OXS-E0434` first; now 1000 functions of 1000 locals, same total, both sides of the `OXS-E0408` boundary unchanged); `oxiscript-lower/tests/async_a3.rs` (3000 awaits were expected to be refused with `OXS-E0603`; now they compile and load, and the test accepts a clean `OXS-E0603`/`OXS-E0434` refusal for 30 000); the goldens of `oxiscript-wasm/tests/golden` (fewer `(local ...)` declarations, same operators).

## Tests

`oxiscript-wasm/tests/f1_frames.rs`: straight-line functions (up to 12000 statements), switches (up to 3000 cases), 250 sequential loops stay under 64 values; a function with 3000 simultaneously live values is refused with `OXS-E0434` naming `f`; a hand-written loop with loop-carried parameters, values defined outside a loop, a parameter swap and an arm merge agrees with the one-local-per-value code; the frame measure agrees with the loader. Reverted workarounds: `bad_actor_8g_limits` (`load_or_frame_refusal`), `bad_actor_8l_robust` (compile-only paths), `async_a3` (300 awaits instead of 30). `OXS-E0443`: `oxiscript-cli/tests/io_8io.rs`, `oxi explain OXS-E0443`.
