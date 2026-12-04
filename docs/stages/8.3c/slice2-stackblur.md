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

## 2. The kernel

`stackblur.wgsl`, one entry point run twice (rows, then columns, selected by a uniform). The original's ring buffer is only a cache of the clamped source pixels, so three running sums per channel replace it (all u32, exact): `sum` (triangular weights), `outSum` (taps -r..0) and `inSum` (taps 1..r); the update after writing pixel x is the original's, with `p(x - r)`, `p(x + r + 1)` and `p(x + 1)` read from the source instead of the stack. Two out-of-place dispatches are exact (the in-place original only reads pixels ahead of its write position; the one exception, the read at the last pixel, never feeds an output): rows `src -> mid`, columns `mid -> dst`; `mid` is an 8-bit `Rgba8Unorm` texture because the column pass must read the rounded bytes of the row pass. An invocation owns `chunk` consecutive pixels of one line, seeds the three sums by 2r + 2 direct clamped reads and slides; `chunk` = line length is the original's one-thread-per-line, `chunk` = 1 a pure gather, all give the same bytes (tested). Neighbouring invocations take neighbouring lines (columns in the vertical pass).

Value: `(sum * MUL[r] mod 2^32) >> SHG[r]` in u32 (a test proves `255 (r+1)^2 MUL[r] < 2^32` and the shifted value `<= 255` for every radius, so the wrap never happens and a, c fit a byte). The un-premultiply `c * (255 / a)` is a double expression with round-half-even; WGSL has no doubles, and f32 or an exact rational formula is wrong: of 2167 exact ties (a, c), 23 pairs round differently from the exact half-even rational. So the kernel reads a 256 x 256 byte table built on the CPU from the literal f64 expression (64 KiB storage buffer, shared with the CPU paths). Inputs and outputs are registry textures, so a chain stays resident: `a -> mid -> b -> mid -> a ...`, 2k dispatches recorded in one command encoder and one submit (wgpu inserts the barriers between passes). Radius 0 returns the image unchanged, radius above 254 is an error, height 1 (out of contract in the original: it yields zeros) is clamped like every other edge and tested against the definition.

Chunk length (2048x1536, R7, pure dispatch, ms): r12: 16: 6.2, 64: 6.9, 128: 6.4, 256: 6.1, 512: 4.2, 1024: 3.6, whole line: 5.3; r48: 16: 9.5, 64: 8.6, 128: 7.3, 256: 6.3, 512: 3.6, 1024: 3.5, whole line: 5.3. Default `max(512, 4 (r + 1))`.

## 3. Correctness evidence (lavapipe, release, 12 tests, 25 s)

Chain of references, each against the previous: the literal port of the original (`stackblur_reference`, ring buffer and f64) equals the nine R1 fixtures (`.rgba` made by the original) and the 110 generated cases of `expected.txt` (input checksum, output checksum and first pixels made by the original under node; the images come from a Rust port of `gen.mjs fill`). Then, against that reference: the definition (`stackblur_direct`, O(r) per pixel), the optimised CPU blur (1, 3, 4, 7, 64 threads) and the WGSL kernel on every radius 1..254 over the shapes 1x2, 1x7, 2x2, 9x2, 13x9, 17x13, 31x5 (width 1, height 2, odd sizes, radius larger than the image; noise and transparent-hole images; chunk 7 and default), on the nine fixtures with chunks 1, 7, 64, default and whole line, on the 110 generated cases, on a 257x131 image for chunks 1 to 1000, and on resident chains of 1 to 5 blurs against repeated reference blurs. Every bench run also asserts that GPU equals CPU byte for byte at every size, radius and chain length. Height 1 is covered by the definition only (the original has no defined result there).

## 4. Measurements

Environment: a 4-core machine shared with other builds the whole time (load average 3 to 8), so every CPU column is pessimistic and noisy; medians of 5 to 9 runs. Upload includes an empty submit and a wait; the kernel is the pure dispatch of a pipeline built once, submit and wait; readback is `read_rgba8` with the cached staging buffer. The chain uploads once, records 2k dispatches in one submit, reads back once. CPU is `stackblur_fast_into` on 4 threads into reused buffers (a chain ping-pongs two buffers).

R7 260X (RADV, headless), ms. One-off:

| size, radius | upload | kernel | readback | GPU total | CPU optimised 4 thr (1 thr) | CPU / GPU total |
|---|---:|---:|---:|---:|---:|---:|
| 512x384 r4 | 1.20 | 1.34 | 0.27 | 2.81 | 5.55 (11.0) | 2.0 |
| 512x384 r12 | 0.33 | 1.34 | 0.28 | 1.95 | 5.10 (12.2) | 2.6 |
| 512x384 r48 | 1.45 | 1.54 | 0.39 | 3.38 | 5.06 (10.9) | 1.5 |
| 2048x1536 r4 | 5.42 | 4.28 | 5.10 | 14.79 | 54.0 (84.4) | 3.7 |
| 2048x1536 r12 | 6.27 | 4.19 | 7.55 | 18.02 | 42.0 (80.6) | 2.3 |
| 2048x1536 r48 | 5.48 | 3.68 | 5.27 | 14.43 | 47.1 (83.6) | 3.3 |

Resident chain, total = one upload + k blurs + one readback (ms):

| size, radius | k = 1 GPU / CPU | k = 4 GPU / CPU | k = 16 GPU / CPU | CPU / GPU at k = 16 (kernels only) |
|---|---|---|---|---|
| 512x384 r4 | 2.64 / 5.41 | 6.01 / 25.9 | 21.2 / 87.5 | 4.1x (4.5x) |
| 512x384 r12 | 3.07 / 5.82 | 7.84 / 25.9 | 21.1 / 92.8 | 4.4x (5.0x) |
| 512x384 r48 | 2.65 / 8.63 | 6.67 / 23.8 | 22.2 / 94.1 | 4.3x (4.9x) |
| 2048x1536 r4 | 15.5 / 55.3 | 28.6 / 215.6 | 61.0 / 739 | 12.1x (14.8x) |
| 2048x1536 r12 | 13.4 / 39.2 | 23.1 / 186.3 | 63.8 / 714 | 11.2x (13.9x) |
| 2048x1536 r48 | 13.0 / 38.1 | 22.4 / 171.4 | 61.0 / 760 | 12.5x (15.1x) |

Context, one blur of 512x384 at radius 12 (OxiPerf `lib_stackblur`, same machine and time, `oxiscript-w2c2` with runtime checks, 3 invocations): the OxiScript port 148 ms in w2c2 (1842 ms in wasmi), the original JavaScript under node 15.9 ms, the literal Rust port of the original 14 to 29 ms on one thread, the optimised CPU blur 5.1 ms on 4 threads (12.2 ms on one), the GPU 1.95 ms with transfers (1.34 ms kernel). So here the GPU is about 76x faster than the OxiScript port in w2c2, 8x faster than the original under V8, and 2.6x faster than the optimised CPU in a one-off.

lavapipe (llvmpipe, a CPU pretending to be a GPU), 512x384: GPU total 25 to 37 ms one-off, chain k = 16 360 to 450 ms against 89 to 98 ms for the optimised CPU: the CPU/GPU ratio is 0.14 to 0.28 in every case, i.e. the "GPU" is 4 to 7 times slower, as it must be.

**All R7 numbers in this document are provisional**: they were taken in the daytime with other jobs running (and the 4096x4096 run at 07:40, outside the agreed 02:00 to 05:30 window), so the clean R7 table is pending, night run. R7 260X, 4096x4096 (64 MiB), measured at 07:40 with the load average at 6 to 9 (other jobs running; not the quiet night run, so treat as indicative). The whole r4 block of this run is about 6x slow (kernel 213 ms against 34 to 36 ms for r12 and r48; chain k = 16 4207 ms): unexplained, most likely contention (the R7 also drives the owner's display, load 6 to 9), not repeated; r12 and r48 are consistent with each other.

| radius | upload | kernel | readback | GPU total | CPU optimised 4 thr (1 thr) | CPU / GPU total |
|---|---:|---:|---:|---:|---:|---:|
| r4 (outlier) | 68.9 | 212.6 | 131.1 | 412.5 | 458 (829) | 1.1 |
| r12 | 64.7 | 33.5 | 42.6 | 140.7 | 439 (687) | 3.1 |
| r48 | 52.0 | 36.1 | 51.0 | 139.1 | 393 (862) | 2.8 |

Chain, total ms (GPU / CPU), 4096x4096: r12 k1 182 / 322, k4 303 / 1854, k16 780 / 6561 (8.4x); r48 k1 167 / 359, k4 294 / 2068, k16 812 / 9969 (12.3x). The kernel alone is 9x to 14x faster than the CPU. Transfers are 100 to 110 ms of the 140 ms one-off at 64 MiB (they were 50 ms in the quiet slice 1 run: the machine was busy), which is why a one-off gains only about 3x here while a chain of 16 gains 8x to 12x.

Not measured: lavapipe at 2048x1536 and 4096x4096 (lavapipe at 512x384 already shows the expected 4x to 7x loss), and a clean rerun of everything (R7 and CPU, plus `bench_cpu_passes`) on a quiet machine in the next night window (`OXI_BENCH_SIZES=4096x4096 cargo test --release -p oxiterm-gpu --test stackblur -- --ignored bench_stackblur --nocapture` with `VK_ICD_FILENAMES` set to the radeon or the lvp ICD).

## 5. Prediction against measurement (section 1 against section 4)

**Provisional.** Two caveats apply to everything below. (a) The R7 numbers were taken under load (section 4); the clean rerun is pending, night run. (b) The CPU baseline may not yet be fair: single-thread `stackblur_fast` costs about 55 to 62 ns per pixel against 71 to 147 for the literal port and about 81 for V8, and its row pass does a clamped load per tap and a scalar per-row update, so it may vectorise poorly (the optimised 3x3 of slice 1 was about 12x faster than its naive version, this one only about 2.6x). `bench_cpu_passes` (ignored test) times the two passes separately; it has not been run locally yet. If the row pass dominates, a clamp-free interior and sums laid out across rows would make the CPU faster and shrink every GPU lead below. The lessons at the end of this section are hypotheses until that is settled.

| case (R7) | predicted | measured | decision right? | regret of the predicted choice |
|---|---|---|---|---|
| 512x384 one-off | CPU | GPU 1.5x to 2.6x faster | no | 50% to 160% |
| 512x384 chain k = 4 | CPU | GPU 3.3x to 4.3x | no | 230% to 330% |
| 512x384 chain k = 16 | CPU | GPU 4.1x to 4.4x | no | 310% to 340% |
| 2048x1536 one-off | CPU | GPU 2.3x to 3.7x | no | 130% to 270% |
| 2048x1536 chain k = 4 | borderline GPU | GPU 7.5x to 8.1x | yes | 0 |
| 2048x1536 chain k = 16 | GPU | GPU 11x to 12.5x | yes | 0 |
| 4096x4096 one-off (r12, r48) | CPU (GPU not 1.5x) | GPU 2.8x to 3.1x | no | 180% to 210% |
| 4096x4096 chain k = 4 and 16 (r12, r48) | GPU | GPU 6x to 12x | yes | 0 |
| lavapipe, any | never GPU | CPU 3.6x to 7x faster | yes | 0 |

Decision accuracy on the R7 (provisional): 4 of 9 rows (and the lavapipe rule, "never choose it", holds); the target of the validation plan (no regret above 50%, median under 5%) is missed. The cause is not the margin or the transfer terms, which were close (the 2048x1536 transfers were predicted at 10 ms and measured 11 to 13 ms; the kernel was predicted at 1.7 ms and measured 3.7 to 4.3 ms, 2.2x too optimistic) but the CPU term: it was extrapolated as 2x to 3x the optimised 3x3 blur (about 1 ns per pixel), and the measurement is about 13 ns per pixel on 4 threads (about 26 ns on one), roughly 10x more. A 3x3 blur is a vectorisable stencil; StackBlur on the CPU is a loop-carried dependency per line (the sliding sums), four channels and a table gather per output channel, so throughput scaled from the stencil says nothing about it. Hypotheses for the model (to be confirmed once the CPU baseline is checked):

1. The stress test must measure throughput per operation class including a dependent-chain class and a gather class (`W_c` and `pi_x[c]` of section 2.2 as designed have `int`, `f32`, `f64`, `mem`, `special`; add `dep` and `gather`).
2. Extrapolating one workload's speed to another by operation count is an order of magnitude off exactly where the CPU cannot vectorise.
3. This error favoured the CPU, so the model would have been safe in one direction (it leaves speed on the table, it does not make things slower).
4. Load on a shared machine inflates all CPU timings: the stress test must record a load figure and refuse to publish a profile when it is high. This applies to this very measurement; rerun it on a quiet machine before quoting ratios.

The CPU baseline is also the weakest part of the comparison: the optimised CPU blur is auto-vectorised Rust, not hand-written SIMD (AVX2 or a lookup-free formula could perhaps be 2x faster). The GPU lead of 2.3x to 3.7x in the one-off at 2048x1536 would survive that; the lead of 1.5x at 512x384 r48 would not. Reading for the placement rule: for a loop-carried, gather-heavy filter on this machine the GPU wins even without residency from about 0.2 Mpixel up, and residency multiplies the lead (2x to 3x more at k = 16).

## 6. For a BAD ACTOR round

- The un-premultiply table is read through indices clamped to 255 for both a and c: check that no path reaches a larger value (the test proves the bound over all radii, not for hand-made `Params`).
- `Params` come from the host (`check_radius`); the kernel trusts `radius`, `mul`, `shg`. A made-up pair cannot fault (every read is clamped) but gives garbage: decide whether the kernel must defend itself if it moves from tests into the crate.
- Dispatch geometry: `lines / 64` groups in x, `len / chunk` in y (host clamps chunk to at least 1); check absurd sizes against the 65535 limit.
- `SharedOut` in the fast CPU blur: raw-pointer writes to disjoint column bands; band arithmetic for widths not divisible by the thread count (tested at 3, 7 and 64 threads, widths 1 to 257).
- A resident chain ends in `b` for odd k and in `a` for even k (tested for k = 1 to 5).
