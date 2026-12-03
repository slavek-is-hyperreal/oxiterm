# Stage 8.3c slice 1 BAD ACTOR (compute-capable `GpuContext`)

Target: branch `gate/s83c` at 606dfbc (implementation c08cc17). Attacker: Opus, 2026-12-03.
Environment: Mesa lavapipe (`VK_ICD_FILENAMES=.../lvp_icd.json WGPU_BACKEND=vulkan`,
`OXI_GPU_REQUIRED=1`), wgpu 30.0.2. Probes and regression tests:
`oxiterm-gpu/tests/bad_actor_83c.rs`, unit tests in `oxiterm-gpu/src/context.rs` and
`oxiterm-gpu/src/texture.rs`, `compile_fail` doctests in `oxiterm-gpu/src/lib.rs`, and the
blur size list in `oxiterm-gpu/tests/compute_ctx.rs`. Every finding below reproduced on the
unfixed code before its fix.

| id | severity | finding | status | commit |
|---|---|---|---|---|
| C-01 | high | `map_wgpu_error` treated any validation or internal error whose text contained "device" plus "lost", "destroyed" or "invalid" as device loss and set the context-wide lost flag for good. wgpu prefixes almost every message with `In Device::...` and embeds resource labels, so an ordinary error ended the shared context for every co-user (sink, registries). It happened without any crafted text: the registry's own documented misuse (a view used after `remove`) gives `In Device::create_bind_group ... has been destroyed` and returned `DeviceLost`. A co-user's label `"device lost"` had the same effect. The heuristic dates from the 5.2 fixes; 8.3c made it reachable from public code through `ScopedGpu`. Fix: device loss comes only from the device-lost callback; error text is never trusted. | fixed | 174c6d1 |
| C-02 | medium | `ScopedGpu` was `Send + Sync`. Inside the closure a co-user could `std::thread::scope(...spawn(|| gpu.create_texture(bad)))`. wgpu error scopes are per thread, so the error skipped every scope and was only counted, and `with_error_scopes` returned `Ok(())` (measured: `Ok(())`, uncaptured = 1). Fix: `ScopedGpu` is `!Send + !Sync` (`PhantomData<*const ()>`), with two `compile_fail` doctests. | fixed | 174c6d1 |
| C-03 | medium | `TextureId` carried no registry identity. An id from registry A resolved in registry B on the same context: `size`, `view`, `write_rgba8`, `read_rgba8`, `remove` and draws reached B's texture in the same slot, so one co-user could read, overwrite or delete another's texture. Fix: every registry has a process-unique serial, the id carries it, and every lookup checks it. | fixed | 174c6d1 |
| C-04 | low | Draw rectangles checked only that `x, y, w, h` are finite. `x + w` could still overflow to infinity (`[f32::MAX, 0, f32::MAX, 1]` was accepted and reached the shader). Fix: the far edges must be finite too. | fixed | 174c6d1 |
| C-05 | low | `GpuTextureRegistry::create` ignored `image::MAX_PIXELS`. With custom limits (`max_dim` up to the device's 16384 on lavapipe, `max_bytes` large) it created a 16384² texture. `read_rgba8` would then allocate `w*h*4` bytes before `FrameImage` refused them, and that size overflows `usize` on 32-bit hosts (wasm32, the i686 test machine). Fix: `create` also requires `image::size_ok`. | fixed | 174c6d1 |
| C-06 | low | The tier was decided from the adapter only. A caller's `required_limits` override with no compute limits (`downlevel_webgl2_defaults()`) still gave `tier: Compute`, so every compute pipeline and storage texture would fail validation. The refusal was also not a pure function, so odd adapter limits (zero, below downlevel) were untestable. Fix: `limits_compute_refusal` (pure, unit-tested on odd limits) checks the limits finally requested against a floor: 64 invocations, an 8x8x1 workgroup, one workgroup per dimension, one storage texture. A downgrade gives `GraphicsOnly` and a `compute_refusal` reason. | fixed | 174c6d1 |
| C-07 | medium | The registry mutex was held across the GPU wait in `read_rgba8` (`with_entry` ran the closure under the lock, and that closure polled with `Wait`). The poll runs every pending `map_async` callback, a co-user's included. A callback that asked the registry anything (`len()`) deadlocked the thread for good (measured: the 30 s watchdog fired). Fix: `with_entry` clones the entry (texture, view and size) and releases the lock before the closure runs. A texture removed meanwhile is destroyed, and using it is a captured validation error (and, after C-01, no longer "device lost"). | fixed | 174c6d1 |
| C-08 | low | The slot generation used `wrapping_add`, so after 2^32 removals of one slot an old id matched a new texture (ABA). Fix: a slot at `u32::MAX` is retired, never reused. Unit test `generation_never_wraps`. Slot indices above `u32::MAX` give `LimitExceeded` instead of a truncating `as u32`. | fixed | 174c6d1 |
| C-09 | medium (docs) | Documents said things the code did not do. (a) The `context.rs` module doc and the README said co-users cannot destroy the device, but `GpuContext::destroy(&self)` is public to every `Arc<GpuContext>` holder, and the `Arc` is exactly what co-users get. (b) `texture.rs` said the registry limits exist "so a script cannot exhaust the device", but they are per registry, anyone can create more registries, and `ScopedGpu` allocations are not counted at all. Fix: the wording now says what holds (destroy is loud, never silent; the limits bound one registry; give untrusted code one registry and no `ScopedGpu`). An owner-only `destroy` (a capability split) is a design question for the owner. | docs fixed; design open (owner) | 174c6d1 |
| C-10 | low | Errors outside every scope are now counted, where wgpu's default handler panicked; this behaviour change is in the CHANGELOG. `oxiterm-gui` never looked at the counter, so a broken frame view or present left the window running silently. Fix: the gui shows the latest uncaptured error as its status and writes `gpu_uncaptured_errors` into its report JSON. | fixed (not run: window code, not on this machine's display) | 174c6d1 |
| C-11 | low | A device lost while the closure ran (`destroy()` from another `Arc` holder, a driver reset noticed by a poll inside `f`) still gave `Ok(..)` when wgpu captured no error, although the submitted work never ran. Fix: `finish_scopes` always checks the lost flag before returning `Ok`. | fixed | 174c6d1 |
| C-12 | info | Errors from resources taken out of the closure (an encoder finished later, `create_view` on a returned texture) run outside any scope and are only counted. This is the design ("resources are plain values"), now stated in the module doc and README. | documented | 174c6d1 |

Commit: 174c6d1 on branch `ba-s83c` (docs follow-up after it).

## What held up

- No public path to `&wgpu::Device` or `&wgpu::Queue`: no `Deref` or `AsRef` impls on `GpuContext`, `ScopedGpu` or the registry; nothing is re-exported beyond the listed types; `instance()` and `adapter()` cannot reach this device (a second `request_device` gives an unrelated device). wgpu 30 resources have no getter back to their device. The only escape hatch is wgpu's own `unsafe` `as_hal`, which reaches the backend, not this crate's handler. `ScopedGpu` has no `push_error_scope`, `on_uncaptured_error`, `set_device_lost_callback`, `destroy` or `create_shader_module_trusted`. The existing `compile_fail` doctests cover the first four.
- `with_error_scopes_async`: the three pushes, `f` and the three pops all run in the first poll with no `.await` between them (wgpu 30's `ErrorScopeGuard::pop` takes effect immediately). A future forgotten before or after its first poll holds no scope. Nested scopes, a panic inside `f` (the guards drop in LIFO order; wgpu skips its mismatch panics while unwinding) and a user error inside `f` all behave as documented. The existing tests cover these and pass.
- Registry byte accounting is `u64` (`w*h*4` with `w, h <= 32768` cannot overflow), it is re-checked under the lock after the GPU allocation, and `remove` cannot underflow. `Storage` on `GraphicsOnly` gives `Unsupported`. Zero and oversized dimensions give `InvalidSurfaceSize`. NaN, infinite, zero and negative rectangles and more than `MAX_TEXTURE_DRAWS` draws are refused before any GPU work. A registry of another context is refused by the sink.
- The blur kernel matches the CPU formula `(sum+4)/9` byte for byte on 37x23, 1x1, 1x9, 9x1, 64x3, and on the new 4096x1, 1x4096 and 2x4096 (the default registry's maximum dimension, workgroup remainders in both axes). The input is integer-valued (`round(x*255)`), and the store path `v/255` into `rgba8unorm` rounds back to `v` exactly.
- `destroy()` gives `DeviceLost` on every context, sink and registry entry point, and teardown after the loss does not panic.

## Not testable on lavapipe

- A real driver out-of-memory error, and a hardware device loss or reset in the middle of a frame (lavapipe never resets). Covered only through `destroy()` and the pure error mapping (`error_text_never_marks_the_device_lost`).
- Adapters with odd limits (zero, below downlevel): covered by the pure `compute_floor_on_odd_limits`, not by a real adapter.
- `oxiterm-gui` (C-10): compiled, not run. A window on the real display is not allowed on this machine.
- The R7 260X (RADV): not run in this round. Only lavapipe locally plus the GitHub `gpu` job.

## Run on real hardware (2026-12-03, owner's request)

AMD Radeon R7 260X (`AMD Radeon R7 200 Series (RADV BONAIRE)`, driver radv, Mesa 25.2.8), Vulkan, headless (no window, display untouched), `cargo test --release -p oxiterm-gpu -- --test-threads=1` at d0780ce with only the RADV ICD visible:

- every non-golden test passes: lib 8/8, `bad_actor_52` 20/20 (5 long ones ignored as usual), `bad_actor_83c` 8/8, `compute_ctx` 14/14 (the 3x3 blur equals the CPU formula byte for byte on the real GPU), `cpu_compare` 7/7;
- the golden tests stop by design on any adapter other than llvmpipe (`OXI_GPU_REQUIRED=1` turns that into a failure). With a temporary local override (not committed) that lets the comparison run on any adapter, all 8 golden comparisons pass within the same tolerance (`CHANNEL_TOLERANCE`, `MAX_DIFF_PERCENT`): counter, features, index, input, showcase, styles, and both 8.3c tier variants (forced GraphicsOnly and negotiated).

Still not testable here: a real driver out-of-memory and a hardware reset during a frame.

## First GPU-versus-CPU measurement (2026-12-03, R7 260X; superseded by the next section)

`bench_blur_gpu_vs_cpu` in `oxiterm-gpu/tests/compute_ctx.rs` (ignored; run on demand), the 3x3 blur of this stage, medians, GPU and CPU results checked equal byte for byte. CPU = the naive reference (no SIMD), on the owner's 4-core machine; a SIMD CPU version would be several times faster, so the CPU columns are a ceiling, not a best effort.

| image | GPU upload | GPU kernel | GPU readback | GPU total | CPU 1 thread | CPU 4 threads | kernel vs 4 threads | with transfers vs 4 threads |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 1024x1024 | 1.0 ms | 3.4 ms | 1.6 ms | 5.9 ms | 46.2 ms | 15.7 ms | 4.6x | 2.6x |
| 4096x4096 | 21.8 ms | 10.0 ms | 60.9 ms | 92.6 ms | 753.9 ms | 203.4 ms | 20.4x | 2.2x |

The kernel time includes building the pipeline on every call. Moving the image to and from the card costs far more than the computation (at 4096x4096, 83 of 93 ms), so a one-off filter gains about 2x; the large gains need data that stays on the GPU between steps (the residency rule of 8.3d) or heavier per-pixel work. Round R2 repeats this with StackBlur against the OxiScript port.

## Slow readback explained and fixed; fair CPU baseline (2026-12-03, R7 260X and lavapipe)

### Why the readback took 61 ms for 64 MiB

Phases of `read_rgba8` at 4096x4096 timed inside the call (temporary instrumentation, removed), plus A/B copies of the same 64 MiB:

| phase | time | note |
|---|---:|---|
| `create_buffer` (64 MiB `MAP_READ`, every call) | 9 ms | fresh host memory from the kernel, every call |
| GPU copy texture to buffer + wait | 6.6 ms | about 10 GB/s: the PCIe link is not the problem |
| `map_async` / `get_mapped_range` | 0.003 ms | |
| row copy into a fresh `vec![0; n]` | 40 ms | |
| A/B: mapped buffer to an already touched `Vec` | 9 ms | about 7 GB/s: the mapped memory is host-cached and fast |
| A/B: heap to a touched `Vec` | 11 ms | same cost, so the source is not slow |
| A/B: fill of a fresh `Vec` (first touch only) | 27 ms | page faults, 16k pages, about 1.7 us each |

Root cause: not the link and not an uncached mapping, but memory the CPU side had to obtain: about 27 ms of first-touch page faults of the new output `Vec` (single-threaded) and 9 ms of allocating a new staging buffer on every call. Row alignment is not involved (4096 * 4 bytes is already a multiple of 256, so there was no padding); `map_async` plus poll cost nothing.

Fix (behaviour unchanged, still counted once per call in `readback_count`, still test/measurement-only):

1. `image::unpad_rows` (used by `read_rgba8` and by the sink's frame readback) copies the rows into the output `Vec` in bands on up to 8 cores (bands of at least 1 MiB; BAD ACTOR R-01/R-03 below) for images of 8 MiB and more (page faults of different pages run in parallel); small images stay on one thread.
2. `GpuTextureRegistry` keeps one staging buffer between `read_rgba8` calls (reused when the size matches, replaced otherwise, destroyed with the registry). It is never locked across the GPU wait (a reader takes it out and puts it back; a concurrent reader allocates its own), it is unmapped on every exit path, an errored read drops it instead of caching it, and it is only kept when it is at most `limits.max_bytes`, so it at most doubles the registry's own byte bound.

What remains of the 18 ms readback at 4096x4096: about 6.6 ms GPU copy and the rest first-touch of the output `Vec`, which the 4-core machine only partly parallelises (THP is `madvise`, and std has no `madvise`).

Upload is not fixed and the old numbers misattributed it. `write_texture` only stages the data; wgpu sends it with the next `submit`. The old harness timed "upload" without a submit, so the 64 MiB DMA (about 6 ms) landed in "kernel", which looked like 10 ms. Now the upload includes an empty submit and a wait: 26.5 ms for 64 MiB (about 2.5 GB/s) instead of 21.8 ms without the flush, so the DMA is worth about 5 ms and the other 22 ms are wgpu's internal staging (most likely the same per-call buffer allocation and first-touch of fresh pages as in the readback; not measured separately). Improving it would need a persistent staging buffer and `copy_buffer_to_texture` by hand; left as a candidate.

### Measurement changes

`bench_blur_gpu_vs_cpu` now reports: GPU upload (with flush), kernel with the pipeline built per call, kernel as a pure dispatch of a pipeline built once (`BlurPipeline`), readback; CPU naive and optimised (`blur_fast`) on 1 thread and on all cores. `blur_fast` is separable (a vertical pass summing three clamped rows into `u16` per byte, a horizontal pass over plain slices with clamping only at the two edge pixels), divides by 9 with a multiply-shift (`(s + 4) * 7282 >> 16`, exact for every possible sum, tested), is written for auto-vectorisation (no `std::arch`), and runs in bands of rows on all cores. It equals `blur_cpu` byte for byte on 1x1, 1x9, 9x1, 2x2, 3x3, 37x23, 64x3, 4096x1, 1x4096, 2x4096, on 1, 3, 4 and 64 threads, and on all-0 and all-255 images (tests `fast_cpu_blur_equals_the_reference_byte_for_byte`, `division_by_nine_multiply_shift_is_exact`). New test `readback_roundtrips_reuses_staging_and_counts_each_call`.

### Numbers (medians, 4 cores; before = previous code with the new harness, after = this change; runs back to back on a machine with other builds running, so the CPU columns vary by about 20%)

R7 260X (RADV), 4096x4096:

| | upload | kernel, pipeline per call | kernel, pure dispatch | readback | total (pure dispatch) | naive CPU 1 / 4 threads | optimised CPU 1 / 4 threads |
|---|---:|---:|---:|---:|---:|---:|---:|
| before | 26.8 ms | 5.2 ms | 4.7 ms | 61.3 ms | 92.8 ms | 758 / 237 ms | 70.6 / 22.7 ms |
| after | 26.5 ms | 5.1 ms | 4.6 ms | 18.2 ms | 49.3 ms | 748 / 207 ms | 60.8 / 19.1 ms |

R7 260X, 1024x1024 (after): upload 2.2, kernel 2.0 (per call) / 1.4 (pure), readback 1.5, total 5.2 ms; naive CPU 45.4 / 14.3 ms, optimised CPU 3.1 / 1.0 ms. (Before: readback 1.7 ms; nothing else moved.)

lavapipe (llvmpipe, CPU "GPU"), 4096x4096:

| | upload | kernel, pipeline per call | kernel, pure dispatch | readback | total (pure dispatch) | naive CPU 1 / 4 threads | optimised CPU 1 / 4 threads |
|---|---:|---:|---:|---:|---:|---:|---:|
| before | 41.0 ms | 606 ms | 631 ms | 80.7 ms | 752 ms | 761 / 316 ms | 59.2 / 27.9 ms |
| after | 41.1 ms | 587 ms | 568 ms | 24.0 ms | 633 ms | 749 / 215 ms | 61.6 / 15.9 ms |

lavapipe 1024x1024 (after): kernel 43.5 / 40.4 ms, readback 1.6 ms, optimised CPU 2.4 / 1.1 ms.

### What this changes in the conclusion

The previous table compared the GPU with a naive CPU reference and said the CPU columns were a ceiling. With a fair CPU version the picture is different: at 4096x4096 the optimised CPU needs about 19 ms on 4 threads (61 ms on one), the R7's kernel alone 4.6 ms (4x faster), but kernel plus transfers is 49 ms, so a one-off filter on the R7 is about 2.6x slower than the CPU, and at 1024x1024 the CPU (1.0 ms) beats even the pure kernel (1.4 ms). Lavapipe is slower than the CPU in every case, as expected (it is the CPU). A GPU path pays off only when the data stays resident across several steps (8.3d) or the per-pixel work is much heavier than a 3x3 box. The optimised numbers above allocate a fresh 64 MiB output every call, so they include the same first-touch page faults diagnosed for the readback. With a reused, already touched output (`blur_fast_into`; a later run on a busier machine, so absolute values are about 20% worse than the table) the optimised CPU needs about 32 ms on one thread and 20 ms on four at 4096x4096 (57.7 / 36.9 ms with a fresh output in the same run), and at 1024x1024 2.1 / 1.3 ms. Roughly half of the one-thread time is page faults; 32 ms for 64 MiB (about 2 GB/s) suggests the loops are only partly vectorised by the compiler (no `std::arch` was used), so the CPU side still has headroom. The naive 4-thread figure (207 ms) is not a fair baseline for round R2; use `blur_fast`-class code.

### For a BAD ACTOR round

- `unpad_rows` spawns scoped threads (panics only if the OS cannot create a thread) and runs on the sink's frame readback path too: check thread use under a sandbox, and that `available_parallelism` is sane in containers with CPU quotas.
- The cached staging buffer is memory outside `max_bytes` (bounded by it, at most one buffer per registry); decide if that needs counting, and check concurrent `read_rgba8` on two threads (one gets the cached buffer, the other allocates) and a device lost in the middle of a read.

## BAD ACTOR: readback speed-up (2026-12-03)

Target: branch `worktree-agent-a93b2a1ab3e042c91` at e96035d (`unpad_rows` on scoped threads, cached staging buffer in `GpuTextureRegistry`). Attacker: Opus. Environment: Mesa lavapipe (`OXI_GPU_REQUIRED=1`) and the R7 260X (RADV), headless. Regression tests: unit tests in `oxiterm-gpu/src/image.rs` and `oxiterm-gpu/src/texture.rs`, integration tests in `oxiterm-gpu/tests/bad_actor_readback.rs`. R-01, R-02 and R-04 reproduced on the unfixed code.

| id | severity | finding | status | commit |
|---|---|---|---|---|
| R-01 | medium | `unpad_rows` used `std::thread::scope(...).spawn`, which panics when the OS refuses a thread. Every readback of 8 MiB or more (registry reads and `GpuSink` frames, e.g. 1920x1104) then panicked where the old single-threaded copy worked: a container with a pids limit, `RLIMIT_NPROC`, a busy CI runner. Reproduced: the lib test binary under `prlimit --nproc=1` panicked with `failed to spawn thread: ... WouldBlock`. Fix: bands are handed out one at a time from a shared iterator; workers start with `Builder::spawn_scoped`, a refused spawn just stops spawning, and the calling thread works too, so it copies every band nobody else took. Also: a mapped buffer too short for the rows is now a clear panic on the calling thread (not one re-raised from a band thread). Tests: `r01_unpad_survives_refused_threads` (an impossible stack size makes every spawn fail), `r01_unpad_bands_equal_the_naive_copy` (every thread count 0..height+3, heights not divisible by it, padded strides, 1xN and Nx1), `r01_unpad_threshold_shapes` (exactly 8 MiB, one row below, single row, 1-pixel column, stride != width*4); all pass under `prlimit --nproc=1`. | fixed | 12b4e20 |
| R-02 | low | The staging buffer went back into the cache inside the `with_error_scopes` closure, before the scopes reported errors of the copy or the submit. A read of a texture destroyed mid-read (`remove` from another thread) returned `Err(Validation(...))` correctly, but its buffer, holding the previous texture's pixels, was cached anyway (measured: cache filled after the failed read), contrary to the code comment; an invalid buffer from an out-of-memory `create_buffer` would likewise have been reused by every later read of that size. No foreign pixels ever reached a caller (the scope turned the read into `Err`). Fix: the closure returns `(rgba, buf)` and the buffer is cached only after `with_error_scopes` returned `Ok`. Test: `r02_failed_read_does_not_fill_the_staging_cache` (also checks a failed read is counted once and the registry keeps working). | fixed | 12b4e20 |
| R-03 | low | The thread count was `available_parallelism().min(height)`: on a many-core host an 8 MiB frame was split over dozens of threads (one spawn each, about 128 KiB per band at 64 cores) for page faults that stop scaling much earlier. Fix: at most 8 threads and bands of at least 1 MiB. | fixed | 12b4e20 |
| R-04 | low | The cached buffer (up to `max_bytes`, 256 MiB by default) is memory outside the registry's `max_bytes`, and it stayed after the last texture was removed, until the registry was dropped; the `max_bytes` doc still said it bounds the bytes alive. Fix: removing the last texture frees the buffer (a read already running at that moment may cache its buffer once more; not worth a fix); the `max_bytes` doc says what the registry may hold on top (one buffer of at most `max_bytes`, plus one per concurrent read while it runs). Counting it against `max_bytes` would make a registry filled to its limit unable to read anything back, so it is documented, not counted. Test: `r04_removing_the_last_texture_frees_the_staging_buffer`. | fixed | 12b4e20 |
| R-05 | info | Not in this change: `b_readback_row_padding_exact` (`tests/bad_actor_52.rs`) overflowed `u8` again in debug builds at width 4096 (`(x >> 8) as u8 * 16`); ccd390d had fixed it and the 8.3c slice-1 commit 23efcdb brought the old line back. CI runs `--release`, so only local debug runs failed. Fix: the expected value uses the same wrapping arithmetic as the colour it is compared with. | fixed | 12b4e20 |

### What held up

- Concurrent `read_rgba8` on one registry (4 threads, alternating sizes, so cache hits, size changes and readers that find the cache empty): every read exact, `readback_count` up by exactly one per call, no uncaptured errors (`concurrent_readers_and_size_changes_are_exact_and_counted`).
- Reads racing `remove` and re-create in the same slots: every `Ok` is that id's own pixels, the rest are `InvalidTarget` or `Validation`, never another texture's pixels from the reused buffer; the old id stays dead after slot reuse (`reads_racing_remove_never_return_foreign_pixels`, `over_limit_staging_and_removed_ids`).
- A staging buffer larger than `max_bytes` is not cached and the read is still exact and counted; a read of a removed id fails in the lookup and is not counted, as before.
- `destroy()` after a read that filled the cache: later reads give `DeviceLost`, and dropping the registry (which destroys the cached buffer on a lost device) does not panic. A co-user's `map_async` callback that calls `destroy()` during `read_rgba8`'s wait: the read gives `DeviceLost` (or the real pixels), no hang, clean drop (`device_destroyed_from_a_callback_mid_read`).
- Re-entrancy (C-07 style): a co-user callback that runs during one read's wait and itself reads the same registry completes with the right pixels; the staging lock is a statement-long temporary, never held across a wait (`readback_from_inside_a_map_callback_does_not_deadlock`).
- `UnmapOnDrop` covers every exit after `map_async`; an errored read drops (and thereby frees) its buffer. `Drop for GpuTextureRegistry` destroys the cached buffer before the context field drops.
- `GpuSink` frame readback on the parallel path: a 2000x1104 frame (8.4 MiB, rows of 8000 bytes padded to 8192) equals the texture drawn over it at an exact 8x scale pixel for pixel, one readback per frame (`sink_frame_over_the_parallel_threshold_is_exact`). Smaller frames take the single-thread path, byte-identical to the old loop.
- `available_parallelism` failing (wasm32, odd sandboxes) gives one thread; a cgroup CPU quota lowers it, which only lowers the thread count.

### Not testable here

- A real driver out-of-memory on `create_buffer` (R-02's second case) and a hardware reset mid-read; covered by the restructure and by `destroy()`.

Tests run at 12b4e20: the whole `oxiterm-gpu` suite (`--release --test-threads=1`, as CI) on lavapipe with `OXI_GPU_REQUIRED=1`; lib, `bad_actor_52`, `bad_actor_83c`, `bad_actor_readback` and `compute_ctx` on the R7 260X (RADV); the `unpad` unit tests also under `prlimit --nproc=1`; R-04's test fails with the old `remove` and R-05's test passes in a debug build. In a debug build with parallel test threads `b_instance_buffers_never_shrink`, `b_leak_1000_normal_frames` and `b_leak_size_flipping` fail (the tests share one process and measure it); they pass with `--test-threads=1`, as CI runs them.
