# Stage 8.3c slice 2 (round R2 of 8.S5): StackBlur as a GPU kernel, measured honestly

Date: 2026-12-03. Code: `oxiterm-gpu/tests/stackblur.rs` (kernel host, tests, measurement), `oxiterm-gpu/tests/stackblur.wgsl` (the kernel), `oxiterm-gpu/tests/stackblur_support/mod.rs` (tables, the literal port of the original, the definition, the optimised CPU blur). Inputs: [r1-close.md](../8.S5/r1-close.md) ("Into round R2"), [bad-actor.md](bad-actor.md) (readback fix, fair CPU), [gpu-placement-lessons.md](../../research/gpu-placement-lessons.md), [gpu-offload-cost-model.md](../../research/gpu-offload-cost-model.md), the port in `std-preview/stackblur/`.

## 1. Prediction written before the StackBlur measurement

Rule of [gpu-offload-cost-model.md](../../research/gpu-offload-cost-model.md) section 2 and 4.2: GPU only when `T_cpu >= 1.5 * T_gpu` (margin m = 0.5), one-off `T_gpu = t_up + t_kernel + t_down`, chain `T_gpu = t_up + k * t_kernel + t_down` against `k * t_cpu`. Inputs are the slice 1 numbers for the 3x3 blur on the R7 260X after the readback fix ([bad-actor.md](bad-actor.md); NOT any StackBlur number): 4096x4096 upload 26.5 ms, readback 18.2 ms, pure kernel 4.6 ms, optimised CPU on 4 threads 19.1 ms; 1024x1024 upload 2.2, readback 1.5, pure kernel 1.4, optimised CPU 1.0 ms. Transfers scale with bytes (upload about 2.5 GB/s, readback about 3.7 GB/s at 64 MiB), kernel and CPU with pixels. StackBlur is two passes with a sliding sum, about 2x the integer work per pixel of the separable 3x3 (4 channels, three running sums, a multiply, a shift and a table lookup per channel), independent of the radius apart from the 2r + 2 reads that seed each chunk. So the predicted kernel is 2 x the 3x3 kernel (about 9 ms at 4096x4096) and the predicted CPU is 2x to 3x the 3x3 CPU time (the horizontal pass is sequential per row, so it vectorises worse than the 3x3): about 40 to 55 ms at 4096x4096. Predicted per size (R7 260X, radius-independent; the 20% spread is the honest error of this extrapolation):

| size | one-off GPU total | CPU 4 threads | predicted one-off | chain k = 4 (GPU total / CPU) | chain k = 16 |
|---|---:|---:|---|---|---|
| 512x384 (0.8 MB) | about 1.5 ms (0.15 up, 0.2 down, 0.5 kernel, 0.5 launch and flush) | about 0.5 ms | CPU | CPU (GPU about 2.9 ms vs 2.0 ms) | CPU (GPU about 9 ms vs 8 ms, not 1.5x) |
| 2048x1536 (12.6 MB) | about 12 ms | about 7 to 10 ms | CPU | borderline GPU (17 ms vs 28 to 40 ms, 1.6x to 2.4x) | GPU (37 ms vs 110 to 160 ms) |
| 4096x4096 (64 MiB) | about 54 ms | about 40 to 55 ms | CPU (GPU not 1.5x faster) | GPU (81 ms vs 160 to 220 ms, 2x to 2.7x) | GPU (190 ms vs 640 to 880 ms, over 3x) |

Break-even chain length at 4096x4096 (formula of section 2.4, `k* = (1 + m)(t_u + t_d) / (t_c - (1 + m) t_k)`): `1.5 * 44.7 / (45 - 13.5)` is about 2.1 with a CPU of 45 ms, so k = 4 and 16 are on the GPU side and k = 1 is on the CPU side. Lavapipe is the CPU itself: the model must never choose it (its kernel is far slower than the optimised CPU). Radius: predicted not to change any decision (both sides are O(1) per pixel); at radius 48 the seeding overhead of the GPU (2r + 2 reads per chunk of 196 pixels, about 0.5x extra reads) is the one place where the GPU kernel may lose some of its edge.

## 2. Status at the time of writing (incomplete)

Done and passing on lavapipe (12 tests, release, 25 s): the kernel equals the original byte for byte on the 9 R1 fixtures (chunk sizes 1, 7, 64, default, whole line), on the 110 generated cases of `expected.txt` (checksums made by the original under node), on every radius 1..254 over seven awkward shapes (widths 1, height 2, odd sizes, radius larger than the image), and on resident chains of 1 to 5 blurs. The un-premultiply step needs the table built from the literal f64 expression: of 2167 exact ties, 23 (a, c) pairs round differently from the exact rational with half-even, so a "mathematically correct" integer formula would have failed the alpha fixtures.

First short R7 260X run (headless, RADV, 512x384 and 2048x1536, radii 4, 12, 48; the machine was loaded by other builds, load average about 3 to 8 on 4 cores, so the CPU columns are pessimistic; chunk length 128 for these rows, the sweep below shows 512 to 1024 is about 1.7x faster, the default is now 512). Medians, ms:

| size, radius | GPU upload / kernel / readback / total | CPU optimised, 4 threads | chain k = 4: GPU total / CPU | chain k = 16: GPU total / CPU |
|---|---|---:|---|---|
| 512x384 r4 | 0.40 / 0.54 / 0.36 / 1.30 | 2.4 to 2.9 | 2.7 / 7.2 | 7.3 / 28.9 |
| 512x384 r12 | 0.42 / 0.61 / 0.43 / 1.46 | 1.8 to 2.9 | 2.6 / 10.6 | 7.3 / 29.6 |
| 512x384 r48 | 0.42 / 0.85 / 0.42 / 1.69 | 1.5 | 3.5 / 7.1 | 11.0 / 32.6 |
| 2048x1536 r4 | 5.5 / 6.0 / 3.9 / 15.5 | 36.7 to 50.7 | 46.5 / 190.5 | 110.7 / 885 |
| 2048x1536 r12 | 7.5 / 6.6 / 5.6 / 19.7 | 48.6 to 62.9 | 38.1 / 187.6 | 163.1 / 914 |
| 2048x1536 r48 | 6.3 / 7.2 / 6.4 / 19.9 | 56.8 to 59.2 | 44.8 / 263.1 | 148.3 / 927 |

Chunk sweep (2048x1536, pure dispatch, ms) r12: 16: 7.2, 64: 7.1, 128: 7.1, 256: 9.0, 512: 4.2, 1024: 4.9, whole line: 5.4. r48: 16: 9.6, 128: 7.3, 256: 6.5, 512: 3.7, 1024: 3.7, whole line: 5.4.

Not yet done: the 4096x4096 rows on the R7 (reserved for the night window, they load the CPU for minutes), the lavapipe table, the OxiScript port time (OxiPerf `lib_stackblur`, w2c2), the scored comparison with the section 1 prediction, the gate, and the clippy check. The shared storage pool was full (no free bytes) when this was written, which blocked any further build or run.
