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

## First GPU-versus-CPU measurement (2026-12-03, R7 260X)

`bench_blur_gpu_vs_cpu` in `oxiterm-gpu/tests/compute_ctx.rs` (ignored; run on demand), the 3x3 blur of this stage, medians, GPU and CPU results checked equal byte for byte. CPU = the naive reference (no SIMD), on the owner's 4-core machine; a SIMD CPU version would be several times faster, so the CPU columns are a ceiling, not a best effort.

| image | GPU upload | GPU kernel | GPU readback | GPU total | CPU 1 thread | CPU 4 threads | kernel vs 4 threads | with transfers vs 4 threads |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 1024x1024 | 1.0 ms | 3.4 ms | 1.6 ms | 5.9 ms | 46.2 ms | 15.7 ms | 4.6x | 2.6x |
| 4096x4096 | 21.8 ms | 10.0 ms | 60.9 ms | 92.6 ms | 753.9 ms | 203.4 ms | 20.4x | 2.2x |

The kernel time includes building the pipeline on every call. Moving the image to and from the card costs far more than the computation (at 4096x4096, 83 of 93 ms), so a one-off filter gains about 2x; the large gains need data that stays on the GPU between steps (the residency rule of 8.3d) or heavier per-pixel work. Round R2 repeats this with StackBlur against the OxiScript port.
