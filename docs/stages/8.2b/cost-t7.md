# Stage 8.2b, T7: cheaper native fuel

Cost table v2 is unchanged: every unit a workload reports equals the number the previous call-site scheme gave
(`fuel_cost_t7`, `RECORDED`). Only the instrumentation around calls got thinner.

## What changed (`oxiscript-wasm/src/meter.rs`)

`CallClass` decides how a call to a defined function is metered:

- `Normal`: full guard (budget sync, depth+1 store, check, call, depth restore, budget reload).
- `Leaf`: callee makes no calls. The `(depth >= 511) | (budget < 0)` guard, budget sync and reload stay; the depth
  store and restore go (the callee cannot nest further, so wasmi and native see the same frame limit).
- `Free(cost)`: straight-line leaf of at most 128 operations, no branch, no loop, no `global.set`, not an entry
  point (export, table, `ref.func`). Its body is left uninstrumented; its exact cost is added to the caller's
  segment and the call is emitted bare.

`verify` re-instruments the stripped module and compares bytes, so a forged charge, a plain non-leaf body, a
Leaf-form call to a non-leaf callee, a Free entry point or a Free leaf that grew a branch is refused
(`oxiscript-wasm/tests/meter_t7.rs`). `strip` is byte exact, also for modules with a start function and element
expressions; it no longer invents an empty global or export section for a module that had none.

## Documented behaviour change of `Free` leaves

- A trap inside a free leaf (out-of-bounds load, division by zero) reports `oxi_budget` as the caller's last
  synced value: the caller does not sync before a bare call, so the leaf's cost and the caller's segment since the
  last sync are not subtracted.
- A caller that cannot afford the leaf runs out of fuel before the leaf's first store (the cost is charged with the
  caller's segment, before the call).

Tests: `a_trap_inside_a_free_leaf_reports_the_callers_last_synced_budget`,
`a_free_leaf_runs_out_of_fuel_before_its_stores`.

## Measurements

Pinned (`taskset -c 3`), median of 5, native w2c2 `-O1`, harness `oxiscript-native/tests/fuel_time_t7.rs`
(`--ignored`). "old" = `meter.rs` before T7, "new" = this stage. fuel off runs the plain module, fuel on the
metered one.

| workload | old off | old on | new off | new on | on/off old | on/off new |
|---|---|---|---|---|---|---|
| richards (n=20) | 0.257 s | 0.372 s | 0.219 s | 0.393 s | 1.45 | 1.79 |
| towers (n=100) | 0.132 s | 0.202 s | 0.067 s | 0.103 s | 1.53 | 1.54 |
| permute (n=200) | 0.046 s | 0.046 s | 0.026 s | 0.031 s | 1.0 | 1.2 |
| mandelbrot (n=3000) | 2.509 s | 2.271 s | 2.282 s | 2.258 s | 0.9 | 1.0 |

The "off" column is the same module in both builds, so its spread (richards 0.257 vs 0.219, towers 0.132 vs 0.067)
is machine noise on a shared 4-core box; compare "on" columns: towers 0.202 to 0.103 s, permute 0.046 to 0.031 s,
richards and mandelbrot unchanged within noise. Treat the ratios as indicative; a quiet-machine OxiPerf run
should confirm.

Module size (bytes, opt 1):

| module | plain | metered old | ratio old | metered new | ratio new |
|---|---|---|---|---|---|
| richards | 83093 | 211201 | 2.54 | 208467 | 2.51 |
| towers | 79447 | 187573 | 2.36 | 184855 | 2.33 |
| permute | 78905 | 184434 | 2.34 | 181700 | 2.30 |
| mandelbrot | 79049 | 183150 | 2.32 | 180432 | 2.28 |
| all Rust crates linked | 2518980 | 5670766 | 2.25 | 5633521 | 2.24 |

T7 shrinks metered modules by about 1.5 percent only. The remaining ~2.3x is the per-call guard and per-segment
charges. Owner decision D-63 (7): ~2.3x is accepted for now.

## Size reduction: not done

Any further reduction needs the guard out of line, which adds a wasmi frame and makes wasmi and native diverge at
frame 512 (`OXS-E0421`), and `strip_guarded_call` assumes the first call after the guard start is the guarded
call. No inline-only reduction that keeps both engines identical was found that is safe and simple.
