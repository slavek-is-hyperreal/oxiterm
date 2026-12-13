# `oxiterm-gpu`

Headless `wgpu` GPU sink for OxiUI (Phase 5, Stage 5.2 + Stage 5.6).

Renders an OxiUI `DisplayList` into an RGBA8 `FrameImage` (and PNG) without a window, using a custom GLES 3.0 / WebGL2-level pipeline (vertex + fragment shaders only in the sink itself; the shared context can also be compute-capable, see Stage 8.3c below):

- **Shared `GpuContext`** (`src/context.rs`): owns `wgpu::Instance`, `wgpu::Adapter`, `wgpu::Device`, and `wgpu::Queue` separately from `GpuSink` (`Arc<GpuContext>`), following OxiUI's *"one device, several users"* rule so OxiScript GPU kernels (Stages 8.3d/8.3e), 3D rendering (Stage 9.3), and window swapchains (Stage 5.3) share one device without CPU round-trips.
- **Instanced SDF pipeline** (`src/shaders/sdf.wgsl`): solid fills, rounded-rect fills (`border-radius`), rounded-border background ring cutouts, and single / rounded / double border strokes with 1 px analytic edge anti-aliasing and crisp miter joins for sharp corners.
- **Instanced glyph-atlas pipeline** (`src/shaders/glyph.wgsl`, `src/atlas.rs`): CPU-rasterized alpha masks (`swash`, quarter-pixel horizontal subpixel phases, synthetic bold/italic, `oxiterm-renderer` `Shaper` for clusters/ligatures) packed with `etagere` into an `R8Unorm` texture (grows up to 2048×2048 and flushes + resets cleanly on overflow). Glyphs scaled above `MAX_GLYPH_PX` (512 px) are skipped and counted in `FrameStats::dropped_oversized_glyphs` (documented Stage 5.2 B-09 parity limit with `oxiterm-fb`).
- **Hardware scissor clips**: `PushClip` / `PopClip` and `DisplayItem::Text { clip, .. }` intersect cleanly on a clip stack and drive `RenderPass::set_scissor_rect`.
- **`CellGrid` support**: renders cell-grid overlays respecting `skip` trailers and wide Unicode characters.
- **`Path` tessellation & AA** (`src/path.rs`, `src/shaders/path.wgsl`, `src/shaders/composite.wgsl`, Stage 5.6): renders `DisplayItem::Path` (`FillRule::NonZero` fills + `Butt`/`Miter` strokes with `miter_limit = 2.0` matching `tiny-skia`'s 4.0) via `lyon_tessellation` (permissive Apache-2.0/MIT license) into a tiled 4×4 supersampled offscreen target (up to 1024×1024 / 4 MiB transient VRAM), resolved and composited in `composite.wgsl` with `textureLoad` and premultiplied alpha. Hostile paths (`> MAX_PATH_CMDS = 32_768`, `NaN`/`Inf`, >1e5 px coords, >1e4 px strokes, or tessellations exceeding per-item vertex/index budgets) are rejected cleanly before exhausting memory/time.
- **Images & video frames as textures** (`src/texture.rs`, Stage 5.6): `GpuTextureRegistry::upload_rgba8`, `upload_image`, `upload_png`, and `write_image` plus `GpuSink::render*_with_node_textures` draw `DisplayItem::Legacy` elements via [`NodeTexture`] bindings in true `DisplayList` z-order with `PushClip`/`PopClip` scissor rects (resolving the GUI media-overlay z-order limit).

## Compute-capable shared context (Stage 8.3c)

```rust
use std::sync::Arc;
use oxiterm_gpu::{ComputeTier, GpuContext, GpuContextOptions, GpuSink, GpuTextureRegistry, TextureDraw, TextureUse};

let ctx = Arc::new(GpuContext::new_negotiated(&GpuContextOptions::default())?);
if ctx.tier() == ComputeTier::Compute {
    let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
    let tex = reg.create(64, 64, TextureUse::Storage)?;
    let view = reg.view(tex).unwrap();
    ctx.with_error_scopes(|gpu| {
        // gpu.create_shader_module(..), gpu.create_compute_pipeline(..)?, record a pass that writes
        // `view` as texture_storage_2d<rgba8unorm, write>, gpu.submit([encoder.finish()]);
        Ok(())
    })?;
    // The sink draws the texture on the same device: no CPU readback of the kernel output.
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);
    let draws = [TextureDraw { id: tex, dst: [0.0, 0.0, 64.0, 64.0] }];
    let frame = sink.render_with_textures(&Default::default(), &reg, &draws, 64, 64)?;
}
# Ok::<(), oxiterm_gpu::GpuError>(())
```

- `GpuContext::new_negotiated[_async]` asks for compute shaders and `Rgba8Unorm` storage textures and falls back to `GraphicsOnly` (the exact 5.2 limits). `GpuContextOptions::max_tier` caps the result; `new_headless*` and `new_for_surface` stay `GraphicsOnly`. The tier is checked against the limits finally requested (a `required_limits` override included): below the compute floor (`context::MIN_COMPUTE_INVOCATIONS` = 64, an 8x8 workgroup, one storage texture) the context is `GraphicsOnly`. `capabilities()` says what was granted and why compute was refused.
- **No raw device or queue.** `device()` and `queue()` are crate-private. A co-user gets a `ScopedGpu` inside `with_error_scopes` (or `with_error_scopes_async`): resource creation, command recording, submit, wait, and nothing that could replace the error handler, leak an error scope or destroy the device. `ScopedGpu` is `!Send` and `!Sync`: wgpu error scopes are per thread, so it cannot be used from a thread spawned inside the closure. Errors come back as `GpuError`; device loss is taken only from the device-lost callback, never from an error's text. Resources taken out of the closure are plain wgpu values: errors from using them later are only counted.
- **One error handler, owned by the context**, installed by every constructor. wgpu's default handler panics; this one counts (`uncaptured_error_count()`, `last_uncaptured_error()`). Healthy use keeps the count at zero. This is a behaviour change for window code (5.3): an error outside any scope is counted, not fatal.
- `destroy()` releases the device on purpose; every later call returns `GpuError::DeviceLost`. Any holder of the `Arc<GpuContext>` can call it (loud, not silent): do not hand the context itself to code that must not end the device for everyone. `readback_count()` counts GPU-to-CPU copies.
- `GpuTextureRegistry`: generational `TextureId`s bound to their registry (another registry does not resolve them; a slot is retired instead of wrapping its generation), limits on count, bytes, size and `image::MAX_PIXELS` per registry (not a device-wide quota: `ScopedGpu` allocations are not counted), `Storage` textures only on a `Compute` context. The registry lock is never held while waiting for the GPU. `GpuSink::draw_textures` and `render_with_textures` draw registered textures with the image pipeline (`textureLoad`, nearest, alpha blended, exact 1:1).
- Window code (`oxiterm-gui`) uses `surface_capabilities`, `configure_surface` and `present` instead of the raw device.
- Open: browser `wgpu` versus a thin JS WebGPU bridge (size spike, `docs/roadmap/oxiscript.md` section 8.3c).

## Example CLI

Render any `.thtml` page to PNG (and optionally benchmark warm frames):

```bash
cargo run -p oxiterm-gpu --example render -- examples/demos/counter.thtml target/gpu-outputs/counter.png --examples examples --bench 20
```

Flags: `--cols N` (default 80), `--rows N` (default 24), `--scale S` (default 1.0), `--bench N` (warm iterations), `--examples DIR`.

## Frame Timing (Stage 5.2)

Measured on Mesa `llvmpipe (LLVM 20.1.2, 256 bits)` software Vulkan (`Vulkan/Cpu`), 80×24 cells at scale 1.0 (768×480 px), **including full GPU-to-CPU staging texture readback**:

### Release build (`--release`)

| Page | DisplayList items | Instances (SDF / glyphs) | Draw batches | Cold frame | Warm median (20 iters) |
|---|---:|---:|---:|---:|---:|
| `examples/demos/counter.thtml` | 53 | 144 / 204 | 45 | 39.1 ms | **8.9 ms/frame** (min 8.2 ms) |
| `examples/index.thtml` | 75 | 231 / 345 | 40 | 33.5 ms | **9.6 ms/frame** (min 9.0 ms) |
| `examples/demos/showcase.thtml` | 143 | 312 / 387 | 120 | 49.2 ms | **13.9 ms/frame** (min 11.7 ms) |

### Debug build (`dev` profile)

| Page | DisplayList items | Instances (SDF / glyphs) | Draw batches | Cold frame | Warm median (20 iters) |
|---|---:|---:|---:|---:|---:|
| `examples/demos/counter.thtml` | 53 | 144 / 204 | 45 | 136.4 ms | **28.6 ms/frame** (min 18.9 ms) |
| `examples/index.thtml` | 75 | 231 / 345 | 46 | 210.4 ms | **25.7 ms/frame** (min 22.9 ms) |
| `examples/demos/showcase.thtml` | 143 | 312 / 387 | 120 | 356.8 ms | **45.5 ms/frame** (min 28.2 ms) |

> Note: These timings are on software Vulkan (`llvmpipe`) and include synchronous `copy_texture_to_buffer` + `map_async` readback every frame; hardware GPUs and window presentation without readback (Stage 5.3) will be dramatically faster.

## Testing & Golden Workflow

```bash
# Unit, primitive, and CPU-vs-GPU differential tests (against oxiterm-fb)
cargo test -p oxiterm-gpu --lib --test primitives --test cpu_compare --test compute_ctx

# Tolerance-based PNG golden tests (6 example pages)
cargo test -p oxiterm-gpu --test golden

# Bless goldens after visual review (lead only)
OXI_BLESS_GPU=1 cargo test -p oxiterm-gpu --test golden
```

- When a golden PNG is missing or differs beyond tolerance (`CHANNEL_TOLERANCE = 2`, `MAX_DIFF_PERCENT = 0.25%`), the test writes `<name>.new.png` next to the golden path and fails with instructions.
- When no `wgpu` adapter is available, GPU tests skip with a printed note (developer machines without a GPU). With `OXI_GPU_REQUIRED=1` a missing adapter is a hard failure; the CI `gpu` job sets it and runs everything on Mesa lavapipe. Goldens compare only on llvmpipe LLVM 20 / Mesa 25.2 (the blessed build) and skip with a note on another llvmpipe build (`OXI_GPU_GOLDEN_ANY_LLVM=1` forces the comparison). Details: `docs/stages/5.2/ci.md`.

Local run exactly like CI (software driver only):

```bash
VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json WGPU_BACKEND=vulkan OXI_GPU_REQUIRED=1 \
  cargo test --release -p oxiterm-gpu -- --test-threads=1
```
