# Lessons for automatic GPU placement from the first measurement (2026-12-03)

> **Correction (2026-12-03, afternoon).** The first numbers below compared the GPU with a naive CPU and a slow readback path. With the readback fixed (61 to 18 ms at 4096x4096) and a fair optimised CPU blur (separable, auto-vectorised, all cores: 19 ms on 4 threads, 1.0 ms at 1024x1024), a one-off 3x3 blur on the R7 260X is about **2.6x slower on the GPU than on the CPU** (49 ms against 19 ms); the kernel alone (4.6 ms) is about 4x faster than the CPU, and at 1024x1024 the CPU (1.0 ms) beats even the pure kernel (1.4 ms). Lessons 1, 2 and 5 below are therefore stronger than first written: transfers decide, residency is required, and a naive CPU baseline overstates the GPU (here it turned a 2.6x loss into an apparent 2x win). Details: [../stages/8.3c/bad-actor.md](../stages/8.3c/bad-actor.md) (readback section, after the merge of the readback fix).

Source: the first GPU-versus-CPU measurement of stage 8.3c (3x3 blur, AMD R7 260X, 4096x4096 RGBA8: GPU kernel 10.0 ms, upload 21.8 ms, readback 60.9 ms, naive CPU 203.4 ms on 4 threads; [../stages/8.3c/bad-actor.md](../stages/8.3c/bad-actor.md)). Inputs for [8.Lab](../roadmap/oxiscript.md#s-8-lab) (`@place(auto)` with measurement, [D-49](../roadmap/oxiscript.md#d-49)), [8.3d](../roadmap/oxiscript.md#s-8-3d) (residency types) and [8.S4b](../roadmap/oxiscript.md#s-8-s4) (placement report). The numbers will change when the readback path and the CPU baseline are improved (owner 2026-12-03); the lessons do not depend on the exact values.

1. **Transfers dominate; the cost model must price them separately.** 83 of 93 ms were transfers. The model needs at least: host-to-device and device-to-host bandwidth, kernel launch cost, and compute throughput; the decision is driven by bytes moved per unit of work (arithmetic intensity).
2. **Residency is the condition for large gains, not a detail.** The same filter is about 2x faster than 4 CPU threads with transfers and about 20x without them. The optimiser must look at a chain of operations (blur, then sharpen, then threshold) and move data only at its ends; this is what `Resident<T>` with visible `upload`/`download` in 8.3d expresses.
3. **Thresholds are measured per machine, never hard-coded.** On this card readback is about 3x slower than upload; other cards differ. The figures come from the hardware profile (the Koval Hardware Profile, [D-53](../roadmap/oxiscript.md#d-53); GPU upload and readback bandwidth are candidate additions to that format) plus a short calibration run (8.Lab).
4. **Small inputs stay on the CPU.** The size threshold follows from the model in point 1 (fixed launch and transfer costs against compute saved), not from a constant.
5. **Compare against a good CPU.** A naive CPU baseline overstates the GPU; the model assumes an optimised CPU path (SIMD, all cores), otherwise it sends work to the GPU that the CPU would do faster.
6. **Learn from the placement report.** 8.S4b records where each function or loop ran and how long it took; later runs can correct the model's estimates. D-49 stays in force: `@place` forces, `@expect` checks, `auto` is only the default.

## Owner proposal 2026-12-03: a stress test of the target before an `auto` build

Before compiling with `@place(auto)`, measure the target instead of guessing:

- **Where:** on the target machine; for a build on another machine the measurement travels as a hardware-profile file (the Koval Hardware Profile, [D-53](../roadmap/oxiscript.md#d-53)), the way `koval-probe` works today. The compiler only reads the file.
- **What** (seconds, under a hard time and memory limit): host-to-device and device-to-host bandwidth at a few sizes, kernel launch cost, GPU throughput for typical operation classes, CPU throughput on one core, all cores and with SIMD, plus the memory and cache figures the profile already has.
- **Reproducible builds:** the same profile gives the same program; the build records the profile's hash next to its placement decisions (8.S4b report). Without a profile the static model with conservative thresholds applies.
- **Noise:** repeated runs, medians, a margin (the GPU is chosen only with a clear advantage, e.g. over 1.5x) so that a noisy measurement does not flip placement back and forth.
- **Caching:** once per machine; re-run when the hardware or driver version recorded in the profile changes, or on request; never on every build.
- **Safety:** bounded in time and memory; run by the user's tool, never by a page script.
- The run-time placement report (point 6 above) then corrects these starting figures over time.

The GPU fields this needs belong in the Koval Hardware Profile (Koval owns the format); proposed there as an additive change.

The profitability model these lessons call for (roofline per executor plus measured transfer curves, chains placed by a shortest path over residency, a build-time threshold with margin and hysteresis, offline correction from the placement report), the literature behind it, the minimal stress-test set mapped to the Koval GPU fields and a validation plan against this measurement: [gpu-offload-cost-model.md](gpu-offload-cost-model.md).
