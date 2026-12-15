//! Stage 8.3c: the compute-capable, shareable `GpuContext`.
//!
//! Proven here (on lavapipe in CI, on any adapter locally): tier negotiation, a compute kernel
//! writing an `Rgba8Unorm` storage texture that `GpuSink` draws with zero readback (byte-exact
//! PNG golden), the context-owned error handler, scope isolation (panics, nesting, forgotten
//! futures), registry limits, and device destruction.
//!
//! Not provable on lavapipe (software, always has memory, never resets): a real out-of-memory
//! from the driver and a hardware device loss. Those paths are covered through their error
//! mapping only (`Validation` for an oversized request, `destroy()` for loss).

mod common;

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use oxiterm_gpu::color::DEFAULT_BG;
use oxiterm_gpu::{
    ComputeTier, FrameImage, GpuContext, GpuContextOptions, GpuError, GpuSink, GpuTextureRegistry,
    RegistryLimits, TextureDraw, TextureId, TextureUse,
};
use oxiterm_renderer::render::display_list::DisplayList;

fn negotiated() -> Option<Arc<GpuContext>> {
    common::ctx_or_skip("compute_ctx", GpuContext::new_negotiated(&GpuContextOptions::default()))
        .map(Arc::new)
}

fn forced_graphics() -> Option<Arc<GpuContext>> {
    common::ctx_or_skip(
        "compute_ctx forced",
        GpuContext::new_negotiated(&GpuContextOptions {
            max_tier: Some(ComputeTier::GraphicsOnly),
            ..GpuContextOptions::default()
        }),
    )
    .map(Arc::new)
}

/// A compute context, or `None` (skip) when the adapter has none. With `OXI_GPU_REQUIRED=1` on
/// llvmpipe (the CI adapter) a missing compute tier is a failure.
fn compute_ctx(label: &str) -> Option<Arc<GpuContext>> {
    let ctx = negotiated()?;
    if ctx.tier() == ComputeTier::Compute {
        return Some(ctx);
    }
    let why = format!("adapter {:?} gives no compute: {:?}", ctx.adapter_info().name, ctx.capabilities().compute_refusal);
    if ctx.adapter_info().name.to_ascii_lowercase().contains("llvmpipe") {
        assert!(!common::gpu_required(), "{label}: lavapipe must negotiate Compute, but {why}");
    }
    common::skip_or_fail(label, &why);
    None
}

// ------------------------------------------------------------------ the blur kernel
//
// First compute kernel: a 3x3 box blur on tightly packed RGBA8 (row-major, width x height x 4
// bytes), the same data layout the image-filter ports use, so round R2 can swap the generated
// input for their fixtures without touching the kernel or the harness.
//
// Contract (shared by the WGSL and `blur_cpu`, both integer arithmetic, so exact):
// * edge handling: clamp-to-edge (a tap outside the image reads the nearest edge texel);
// * per channel (alpha included): v = (sum of 9 taps + 4) / 9, integer division (round half up);
// * input: `Sampled` registry texture filled with `write_rgba8`; output: `Storage` texture.

const BLUR_WGSL: &str = r"
@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var out_tex: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = vec2<i32>(textureDimensions(src_tex));
    if (i32(id.x) >= dims.x || i32(id.y) >= dims.y) { return; }
    var sum = vec4<u32>(0u, 0u, 0u, 0u);
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let p = clamp(vec2<i32>(i32(id.x) + dx, i32(id.y) + dy), vec2<i32>(0, 0), dims - vec2<i32>(1, 1));
            sum = sum + vec4<u32>(round(textureLoad(src_tex, p, 0) * 255.0));
        }
    }
    let v = (sum + vec4<u32>(4u, 4u, 4u, 4u)) / vec4<u32>(9u, 9u, 9u, 9u);
    textureStore(out_tex, vec2<i32>(i32(id.x), i32(id.y)), vec4<f32>(v) / 255.0);
}
";

/// Deterministic input: an xorshift generator from `seed`, alpha fixed at 255.
fn seeded_image(seed: u32, w: u32, h: u32) -> Vec<u8> {
    let mut state = seed | 1;
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..w * h {
        for _ in 0..3 {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            out.push((state >> 8) as u8);
        }
        out.push(255);
    }
    out
}

/// CPU reference of the contract above.
fn blur_cpu(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; rgba.len()];
    for y in 0..i64::from(h) {
        for x in 0..i64::from(w) {
            for c in 0..4usize {
                let mut sum = 0u32;
                for dy in -1..=1i64 {
                    for dx in -1..=1i64 {
                        let (sx, sy) = ((x + dx).clamp(0, i64::from(w) - 1), (y + dy).clamp(0, i64::from(h) - 1));
                        sum += u32::from(rgba[((sy * i64::from(w) + sx) * 4) as usize + c]);
                    }
                }
                out[((y * i64::from(w) + x) * 4) as usize + c] = ((sum + 4) / 9) as u8;
            }
        }
    }
    out
}

const SRC_SEED: u32 = 0x5eed_1234;

/// The blur pipeline, built once (shader, layout, pipeline), so a measurement can time the pure
/// dispatch separately from the setup.
struct BlurPipeline {
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl BlurPipeline {
    fn new(ctx: &GpuContext) -> Result<Self, GpuError> {
        ctx.with_error_scopes(|gpu| {
            let module = gpu.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("blur"),
                source: wgpu::ShaderSource::Wgsl(BLUR_WGSL.into()),
            });
            let bgl = gpu.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("blur-bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            view_dimension: wgpu::TextureViewDimension::D2,
                        },
                        count: None,
                    },
                ],
            });
            let pl = gpu.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("blur-pl"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
            let pipeline = gpu.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("blur"),
                layout: Some(&pl),
                module: &module,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })?;
            Ok(Self { bgl, pipeline })
        })
    }

    /// Records and submits one dispatch (does not wait).
    fn dispatch(&self, ctx: &GpuContext, reg: &GpuTextureRegistry, src: TextureId, dst: TextureId) -> Result<(), GpuError> {
        let src_view = reg.view(src).expect("registered source");
        let dst_view = reg.view(dst).expect("registered destination");
        let (w, h) = reg.size(dst).unwrap();
        ctx.with_error_scopes(|gpu| {
            let bg = gpu.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blur-bg"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&src_view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&dst_view) },
                ],
            });
            let mut enc = gpu.create_command_encoder(Some("blur"));
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("blur"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &bg, &[]);
                pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
            }
            gpu.submit([enc.finish()]);
            Ok(())
        })
    }
}

/// Builds the pipeline and dispatches once (the per-call setup the tests use).
fn run_blur_kernel(ctx: &GpuContext, reg: &GpuTextureRegistry, src: TextureId, dst: TextureId) -> Result<(), GpuError> {
    BlurPipeline::new(ctx)?.dispatch(ctx, reg, src, dst)
}

fn golden_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/compute_blur.png")
}

/// The frame the gate expects: `DEFAULT_BG` everywhere, the blurred 64x64 image at (16, 8) in a 96x80 target.
fn expected_frame() -> FrameImage {
    let (w, h) = (96u32, 80u32);
    let blurred = blur_cpu(&seeded_image(SRC_SEED, 64, 64), 64, 64);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let px: [u8; 4] = if (16..80).contains(&x) && (8..72).contains(&y) {
                let i = (((y - 8) * 64 + (x - 16)) * 4) as usize;
                [blurred[i], blurred[i + 1], blurred[i + 2], blurred[i + 3]]
            } else {
                [DEFAULT_BG[0], DEFAULT_BG[1], DEFAULT_BG[2], 255]
            };
            let i = ((y * w + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&px);
        }
    }
    FrameImage::from_rgba(w, h, rgba).unwrap()
}

// ------------------------------------------------------------------ negotiation

#[test]
fn lavapipe_negotiates_compute_and_reports_capabilities() {
    let Some(ctx) = negotiated() else { return };
    let caps = ctx.capabilities();
    eprintln!("negotiated: {:?} on {:?}", caps.tier, ctx.adapter_info().name);
    assert_eq!(caps.tier, caps.adapter_tier, "an uncapped request gets everything the adapter offers");
    assert_eq!(caps.compute_refusal.is_none(), caps.adapter_tier == ComputeTier::Compute);
    if ctx.adapter_info().name.to_ascii_lowercase().contains("llvmpipe") && common::gpu_required() {
        assert_eq!(caps.tier, ComputeTier::Compute, "lavapipe must negotiate Compute");
    }
    if caps.tier == ComputeTier::Compute {
        let l = ctx.limits();
        assert!(l.max_compute_invocations_per_workgroup >= 256);
        assert!(l.max_storage_textures_per_shader_stage >= 4);
        assert!(l.max_texture_dimension_2d >= 2048, "downlevel floor");
        // `or_worse_values_from` never asks for more than the adapter has.
        let a = ctx.adapter().limits();
        assert!(caps.limits.max_compute_workgroups_per_dimension <= a.max_compute_workgroups_per_dimension);
    }
}

#[test]
fn forced_graphics_only_has_the_5_2_limits_and_refuses_compute() {
    let (Some(plain), Some(forced)) = (
        common::ctx_or_skip("plain", GpuContext::new_headless()),
        forced_graphics(),
    ) else {
        return;
    };
    assert_eq!(plain.tier(), ComputeTier::GraphicsOnly, "new_headless is the 5.2 baseline");
    assert_eq!(forced.tier(), ComputeTier::GraphicsOnly);
    assert_eq!(forced.capabilities().limits, plain.capabilities().limits, "forced tier = exactly today's limits");
    // The adapter's own verdict is still reported.
    assert_eq!(forced.capabilities().adapter_tier, negotiated().map_or(forced.capabilities().adapter_tier, |c| c.capabilities().adapter_tier));

    let reg = GpuTextureRegistry::new(Arc::clone(&forced));
    assert!(matches!(reg.create(8, 8, TextureUse::Storage), Err(GpuError::Unsupported(_))));
    assert!(reg.create(8, 8, TextureUse::Sampled).is_ok());
    let r = forced.with_error_scopes(|gpu| {
        let module = gpu.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(BLUR_WGSL.into()),
        });
        gpu.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        })
        .map(|_| ())
    });
    assert!(matches!(r, Err(GpuError::Unsupported(_))), "{r:?}");
    assert_eq!(forced.uncaptured_error_count(), 0);
}

#[test]
fn negotiated_async_matches_sync() {
    let Some(sync) = negotiated() else { return };
    let asy = pollster::block_on(GpuContext::new_negotiated_async(&GpuContextOptions::default())).unwrap();
    assert_eq!(asy.tier(), sync.tier());
    assert_eq!(asy.capabilities().limits, sync.capabilities().limits);
}

// ------------------------------------------------------------------ the gate: compute -> sink

#[test]
fn compute_kernel_writes_storage_texture_drawn_by_sink_with_zero_readback() {
    let Some(ctx) = compute_ctx("compute golden") else { return };
    let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
    let src = reg.create(64, 64, TextureUse::Sampled).unwrap();
    reg.write_rgba8(src, &seeded_image(SRC_SEED, 64, 64)).unwrap();
    let tex = reg.create(64, 64, TextureUse::Storage).unwrap();
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);

    let reads_before = ctx.readback_count();
    run_blur_kernel(&ctx, &reg, src, tex).unwrap();
    assert_eq!(ctx.readback_count(), reads_before, "the kernel step reads nothing back");

    let draws = [TextureDraw { id: tex, dst: [16.0, 8.0, 64.0, 64.0] }];
    let got = sink.render_with_textures(&DisplayList::new(), &reg, &draws, 96, 80).unwrap();
    assert_eq!(
        ctx.readback_count(),
        reads_before + 1,
        "exactly one readback: the final frame (the texture itself is never copied to the CPU)"
    );
    assert_eq!(ctx.uncaptured_error_count(), 0);

    // The golden is written from the CPU formula, never from GPU output.
    let want_cpu = expected_frame();
    if std::env::var("OXI_BLESS_GPU").as_deref() == Ok("1") {
        want_cpu.save_png(&golden_path()).unwrap();
    }
    if !golden_path().exists() {
        got.save_png(&golden_path().with_extension("new.png")).unwrap();
        panic!("missing golden {}; bless with OXI_BLESS_GPU=1 cargo test -p oxiterm-gpu --test compute_ctx", golden_path().display());
    }
    let want = FrameImage::load_png(&golden_path()).unwrap();
    assert_eq!(want, want_cpu, "the committed PNG equals the CPU formula");
    if got != want {
        got.save_png(&golden_path().with_extension("new.png")).unwrap();
    }
    // Zero tolerance: integer arithmetic and a 1:1 copy are exact on every conforming driver.
    assert_eq!(got.rgba(), want.rgba(), "GPU frame differs from the golden");
}

#[test]
fn image_pipeline_scales_nearest_and_blends_over_the_frame() {
    let Some(ctx) = common::ctx_or_skip("image pipeline", GpuContext::new_headless()).map(Arc::new) else { return };
    let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
    let tex = reg.create(4, 4, TextureUse::Sampled).unwrap();
    let mut data = Vec::new();
    for y in 0..4u8 {
        for x in 0..4u8 {
            data.extend_from_slice(&[x * 60, y * 60, 7, 255]);
        }
    }
    reg.write_rgba8(tex, &data).unwrap();
    assert_eq!(reg.read_rgba8(tex).unwrap().rgba(), &data[..], "write/read round trip");
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);
    let got = sink
        .render_with_textures(&DisplayList::new(), &reg, &[TextureDraw { id: tex, dst: [0.0, 0.0, 16.0, 16.0] }], 16, 16)
        .unwrap();
    for y in 0..16u32 {
        for x in 0..16u32 {
            let (sx, sy) = ((x / 4) as u8, (y / 4) as u8);
            assert_eq!(got.pixel(x, y), [sx * 60, sy * 60, 7], "px {x},{y}");
        }
    }
    // A translucent texel blends over the background.
    reg.write_rgba8(tex, &[[255u8, 255, 255, 0]; 16].concat()).unwrap();
    let got = sink
        .render_with_textures(&DisplayList::new(), &reg, &[TextureDraw { id: tex, dst: [0.0, 0.0, 4.0, 4.0] }], 8, 8)
        .unwrap();
    assert_eq!(got.pixel(1, 1), [DEFAULT_BG[0], DEFAULT_BG[1], DEFAULT_BG[2]], "alpha 0 leaves the frame");
}

#[test]
fn blur_kernel_matches_cpu_on_odd_sizes_and_edges() {
    let Some(ctx) = compute_ctx("blur odd sizes") else { return };
    let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
    // Sizes that are not multiples of the 8x8 workgroup, plus 1-pixel-wide and 1x1 edge cases.
    for (w, h, seed) in [(37u32, 23u32, 1u32), (1, 1, 2), (1, 9, 3), (9, 1, 4), (64, 3, 5), (4096, 1, 6), (1, 4096, 7), (2, 4096, 8)] {
        let input = seeded_image(seed, w, h);
        let src = reg.create(w, h, TextureUse::Sampled).unwrap();
        reg.write_rgba8(src, &input).unwrap();
        let dst = reg.create(w, h, TextureUse::Storage).unwrap();
        run_blur_kernel(&ctx, &reg, src, dst).unwrap();
        // Output readback is for tests only; the draw path never reads back.
        let got = reg.read_rgba8(dst).unwrap();
        assert_eq!(got.rgba(), &blur_cpu(&input, w, h)[..], "{w}x{h}");
        reg.remove(src);
        reg.remove(dst);
    }
    assert_eq!(ctx.uncaptured_error_count(), 0);
}

// ------------------------------------------------------------------ registry

/// `read_rgba8` returns exactly what `write_rgba8` stored, for sizes with and without row padding
/// and on both sides of the multi-threaded unpadding threshold, reusing its staging buffer between
/// calls of the same size and replacing it when the size changes; every call is counted once, and
/// a failed read (stale id) leaves the cache usable.
#[test]
fn readback_roundtrips_reuses_staging_and_counts_each_call() {
    let Some(ctx) = common::ctx_or_skip("readback", GpuContext::new_headless()).map(Arc::new) else {
        return;
    };
    let reg = GpuTextureRegistry::with_limits(
        Arc::clone(&ctx),
        RegistryLimits { max_textures: 8, max_bytes: 1 << 28, max_dim: 4096 },
    );
    // 1x1 and 37x23 (padded rows), 256x16 (no padding), 2050x1030 and 2048x2048 (>= 8 MiB, with and
    // without padding: the threaded path).
    let sizes = [(1u32, 1u32), (37, 23), (256, 16), (2050, 1030), (2048, 2048), (37, 23), (2050, 1030)];
    let before = ctx.readback_count();
    for (i, &(w, h)) in sizes.iter().enumerate() {
        let id = reg.create(w, h, TextureUse::Sampled).unwrap();
        let img = seeded_image(SRC_SEED ^ (i as u32 + 1), w, h);
        reg.write_rgba8(id, &img).unwrap();
        for _ in 0..2 {
            let frame = reg.read_rgba8(id).unwrap();
            assert!(frame.rgba() == img.as_slice(), "{w}x{h} round trip differs");
        }
        assert!(reg.remove(id));
        assert!(reg.read_rgba8(id).is_err(), "stale id must fail");
    }
    // Two reads per size plus the stale read, which counts too only if it reached the GPU path: it
    // is refused by the lookup first, so exactly two per size.
    assert_eq!(ctx.readback_count() - before, 2 * sizes.len() as u64);
    assert_eq!(ctx.uncaptured_error_count(), 0);
}

#[test]
fn registry_limits_stale_ids_and_foreign_contexts() {
    let (Some(ctx), Some(other)) = (
        common::ctx_or_skip("registry", GpuContext::new_headless()).map(Arc::new),
        common::ctx_or_skip("registry other", GpuContext::new_headless()).map(Arc::new),
    ) else {
        return;
    };
    let reg = GpuTextureRegistry::with_limits(
        Arc::clone(&ctx),
        RegistryLimits { max_textures: 2, max_bytes: 64 * 64 * 4 + 16, max_dim: 128 },
    );
    assert!(matches!(reg.create(0, 5, TextureUse::Sampled), Err(GpuError::InvalidSurfaceSize { .. })));
    assert!(matches!(reg.create(129, 5, TextureUse::Sampled), Err(GpuError::InvalidSurfaceSize { .. })));
    let a = reg.create(64, 64, TextureUse::Sampled).unwrap();
    assert!(matches!(reg.create(64, 64, TextureUse::Sampled), Err(GpuError::LimitExceeded(_))), "bytes");
    let b = reg.create(2, 2, TextureUse::Sampled).unwrap();
    assert!(matches!(reg.create(1, 1, TextureUse::Sampled), Err(GpuError::LimitExceeded(_))), "count");
    assert_eq!((reg.len(), reg.bytes_used()), (2, 64 * 64 * 4 + 16));

    assert!(reg.remove(a));
    assert!(!reg.remove(a), "double remove");
    assert!(reg.view(a).is_none() && reg.size(a).is_none());
    assert!(matches!(reg.write_rgba8(a, &[0; 4]), Err(GpuError::InvalidTarget(_))));
    let c = reg.create(8, 8, TextureUse::Sampled).unwrap();
    assert_ne!(a, c, "a reused slot gets a new generation");
    assert!(reg.view(a).is_none());
    assert!(matches!(reg.write_rgba8(c, &[0; 3]), Err(GpuError::Readback(_))), "wrong byte count");

    // A registry of another context cannot be drawn by this sink.
    let mut sink = GpuSink::new(Arc::clone(&other), 1.0);
    let r = sink.render_with_textures(&DisplayList::new(), &reg, &[TextureDraw { id: b, dst: [0.0, 0.0, 2.0, 2.0] }], 8, 8);
    assert!(matches!(r, Err(GpuError::InvalidTarget(_))), "{r:?}");
    // Hostile draw lists.
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);
    for dst in [[f32::NAN, 0.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0], [0.0, 0.0, -2.0, 1.0], [f32::INFINITY, 0.0, 1.0, 1.0]] {
        let r = sink.render_with_textures(&DisplayList::new(), &reg, &[TextureDraw { id: b, dst }], 8, 8);
        assert!(matches!(r, Err(GpuError::InvalidTarget(_))), "{dst:?}: {r:?}");
    }
    let many = vec![TextureDraw { id: b, dst: [0.0, 0.0, 1.0, 1.0] }; oxiterm_gpu::MAX_TEXTURE_DRAWS + 1];
    assert!(matches!(
        sink.render_with_textures(&DisplayList::new(), &reg, &many, 8, 8),
        Err(GpuError::LimitExceeded(_))
    ));
    let stale = [TextureDraw { id: a, dst: [0.0, 0.0, 1.0, 1.0] }];
    assert!(matches!(
        sink.render_with_textures(&DisplayList::new(), &reg, &stale, 8, 8),
        Err(GpuError::InvalidTarget(_))
    ));
    // The sink is still healthy afterwards.
    assert!(sink.render_with_textures(&DisplayList::new(), &reg, &[TextureDraw { id: b, dst: [0.0, 0.0, 1.0, 1.0] }], 8, 8).is_ok());
    assert_eq!(ctx.uncaptured_error_count(), 0);
}

// ------------------------------------------------------------------ handler ownership and scopes

/// A texture whose creation fails validation (zero width).
fn bad_texture(gpu: &oxiterm_gpu::ScopedGpu<'_>) -> wgpu::Texture {
    gpu.create_texture(&wgpu::TextureDescriptor {
        label: Some("bad"),
        size: wgpu::Extent3d { width: 0, height: 4, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn good_texture(gpu: &oxiterm_gpu::ScopedGpu<'_>) -> wgpu::Texture {
    gpu.create_texture(&wgpu::TextureDescriptor {
        label: Some("good"),
        size: wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

/// Succeeds only if a validation error raised now is caught by this scope (so no leaked or
/// foreign scope sits above it).
fn assert_scopes_healthy(ctx: &GpuContext) {
    let r = ctx.with_error_scopes(|gpu| {
        let _ = bad_texture(gpu);
        Ok(())
    });
    assert!(matches!(r, Err(GpuError::Validation(_))), "validation error must be returned, got {r:?}");
}

#[test]
fn handler_is_context_owned_and_counts_what_no_scope_catches() {
    let Some(ctx) = negotiated() else { return };
    // Use every public entry point first: none may disturb the handler.
    let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
    let t = reg.create(8, 8, TextureUse::Sampled).unwrap();
    reg.write_rgba8(t, &[1u8; 8 * 8 * 4]).unwrap();
    let _ = reg.read_rgba8(t).unwrap();
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);
    let _ = sink.render_cells(&DisplayList::new(), 4, 2).unwrap();
    pollster::block_on(ctx.with_error_scopes_async(|_| Ok(()))).unwrap();
    assert_eq!(ctx.uncaptured_error_count(), 0);
    assert_eq!(ctx.last_uncaptured_error(), None);

    // An error outside every scope (a resource method) reaches OUR handler: counted, no panic.
    let tex = ctx.with_error_scopes(|gpu| Ok(good_texture(gpu))).unwrap();
    let _view = tex.create_view(&wgpu::TextureViewDescriptor {
        format: Some(wgpu::TextureFormat::Bgra8Unorm), // not in view_formats
        ..Default::default()
    });
    assert_eq!(ctx.uncaptured_error_count(), 1, "wgpu's default handler would have panicked here");
    assert!(ctx.last_uncaptured_error().is_some());
    // And it keeps counting after more traffic.
    assert_scopes_healthy(&ctx);
    let _ = tex.create_view(&wgpu::TextureViewDescriptor {
        format: Some(wgpu::TextureFormat::Bgra8Unorm),
        ..Default::default()
    });
    assert_eq!(ctx.uncaptured_error_count(), 2);
}

#[test]
fn a_panic_inside_a_scope_closure_pops_the_scopes() {
    let Some(ctx) = negotiated() else { return };
    let r = catch_unwind(AssertUnwindSafe(|| {
        let _ = ctx.with_error_scopes(|gpu| -> Result<(), GpuError> {
            let _ = bad_texture(gpu);
            panic!("co-user bug");
        });
    }));
    assert!(r.is_err());
    // The error raised before the panic went into the (dropped) scope, not to the handler, and
    // the next scope sees only its own errors.
    assert_eq!(ctx.uncaptured_error_count(), 0);
    assert_scopes_healthy(&ctx);
    assert!(ctx.with_error_scopes(|gpu| {
            drop(good_texture(gpu));
            Ok(())
        }).is_ok(), "no stale error leaks in");
}

#[test]
fn nested_scopes_each_catch_their_own_errors() {
    let Some(ctx) = negotiated() else { return };
    let outer = ctx.with_error_scopes(|_| {
        let inner = ctx.with_error_scopes(|gpu| {
            let _ = bad_texture(gpu);
            Ok(())
        });
        assert!(matches!(inner, Err(GpuError::Validation(_))), "inner scope owns the error");
        Ok(())
    });
    assert!(outer.is_ok(), "the outer scope did not see the inner error: {outer:?}");
    assert_eq!(ctx.uncaptured_error_count(), 0);
}

#[test]
fn forgotten_values_do_not_poison_the_context() {
    let Some(ctx) = negotiated() else { return };
    // The only way to leak an error scope is a forgotten `ErrorScopeGuard`, which nobody outside
    // the crate can create. What a co-user *can* forget: the async future (never polled here; the
    // scopes are pushed and popped synchronously inside its first poll, so a future forgotten
    // after one poll holds no scope either), resources, a registry, a sink.
    std::mem::forget(ctx.with_error_scopes_async(|_| Ok::<(), GpuError>(())));
    let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
    let _ = reg.create(16, 16, TextureUse::Sampled).unwrap();
    let tex = ctx.with_error_scopes(|gpu| Ok(good_texture(gpu))).unwrap();
    std::mem::forget(tex);
    std::mem::forget(reg);
    std::mem::forget(GpuSink::new(Arc::clone(&ctx), 1.0));
    std::mem::forget(Arc::clone(&ctx));
    assert_scopes_healthy(&ctx);
    assert_eq!(ctx.uncaptured_error_count(), 0);
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);
    assert!(sink.render_cells(&DisplayList::new(), 4, 2).is_ok());
}

#[test]
fn async_twin_behaves_like_the_sync_call() {
    let Some(ctx) = negotiated() else { return };
    let ok = pollster::block_on(ctx.with_error_scopes_async(|gpu| {
            drop(good_texture(gpu));
            Ok(())
        }));
    assert!(ok.is_ok());
    let bad = pollster::block_on(ctx.with_error_scopes_async(|gpu| {
        let _ = bad_texture(gpu);
        Ok(())
    }));
    assert!(matches!(bad, Err(GpuError::Validation(_))), "{bad:?}");
    let user_err = pollster::block_on(ctx.with_error_scopes_async(|_| Err::<(), _>(GpuError::Internal("mine".into()))));
    assert!(matches!(user_err, Err(GpuError::Internal(m)) if m == "mine"));
    assert_eq!(ctx.uncaptured_error_count(), 0);
}

#[test]
fn bad_shader_and_oversized_buffer_are_errors_not_panics() {
    let Some(ctx) = compute_ctx("bad shader") else { return };
    let r = ctx.with_error_scopes(|gpu| {
        let _ = gpu.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("broken"),
            source: wgpu::ShaderSource::Wgsl("this is not wgsl".into()),
        });
        Ok(())
    });
    assert!(matches!(r, Err(GpuError::Validation(_))), "{r:?}");
    // One request beyond the device limit: wgpu validates it before any driver allocation, so
    // this is `Validation` (a real driver OOM cannot be provoked safely on lavapipe, which
    // overcommits host memory; the `OutOfMemory` mapping is the same code path as in 5.2).
    let too_big = ctx.limits().max_buffer_size + 1;
    let r = ctx.with_error_scopes(|gpu| {
        let _ = gpu.create_buffer(&wgpu::BufferDescriptor {
            label: Some("too-big"),
            size: too_big,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        Ok(())
    });
    assert!(matches!(r, Err(GpuError::Validation(_) | GpuError::OutOfMemory(_))), "{r:?}");
    assert_eq!(ctx.uncaptured_error_count(), 0);
}

// ------------------------------------------------------------------ device loss

#[test]
fn destroyed_device_returns_device_lost_everywhere() {
    let Some(ctx) = negotiated() else { return };
    let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
    let t = reg.create(8, 8, TextureUse::Sampled).unwrap();
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);
    assert!(sink.render_cells(&DisplayList::new(), 4, 2).is_ok());

    ctx.destroy();
    assert!(ctx.is_device_lost());
    assert!(matches!(ctx.with_error_scopes(|_| Ok(())), Err(GpuError::DeviceLost(_))));
    assert!(matches!(
        pollster::block_on(ctx.with_error_scopes_async(|_| Ok(()))),
        Err(GpuError::DeviceLost(_))
    ));
    assert!(matches!(reg.create(4, 4, TextureUse::Sampled), Err(GpuError::DeviceLost(_))));
    assert!(matches!(reg.write_rgba8(t, &[0; 8 * 8 * 4]), Err(GpuError::DeviceLost(_))));
    assert!(matches!(reg.read_rgba8(t), Err(GpuError::DeviceLost(_))));
    let r = sink.render_with_textures(&DisplayList::new(), &reg, &[TextureDraw { id: t, dst: [0.0, 0.0, 1.0, 1.0] }], 8, 8);
    assert!(matches!(r, Err(GpuError::DeviceLost(_))), "{r:?}");
    // Teardown of the registry after the loss must not panic.
    let _ = reg.view(t);
    assert!(reg.remove(t), "bookkeeping still works on a lost device");
    drop(reg);
    assert!(
        pollster::block_on(GpuContext::new_negotiated_async(&GpuContextOptions::default())).is_ok(),
        "a fresh context is independent of the lost one"
    );
}

/// Measurement, not a gate (run on demand): the 3x3 blur on the GPU against the CPU, on a
/// 1024x1024 and a 4096x4096 RGBA8 image. GPU times: upload (`write_rgba8`, then an empty submit
/// and a wait so the copy to the card is included: wgpu only sends a `write_texture` with the next
/// submit), kernel with the pipeline built per call (as the tests do), kernel as a pure dispatch of
/// a pipeline built once, readback (`read_rgba8`). CPU: the naive reference (`blur_cpu`) and the
/// optimised version (`blur_fast`), each on one thread and on all cores. Medians after warm-up
/// runs; every result is checked equal to the reference. Run:
/// `cargo test --release -p oxiterm-gpu --test compute_ctx -- --ignored bench_blur --nocapture`
#[test]
#[ignore = "measurement; run on demand"]
#[allow(clippy::too_many_lines)]
fn bench_blur_gpu_vs_cpu() {
    use std::time::Instant;
    let Some(ctx) = negotiated() else { return };
    let info = ctx.adapter_info();
    eprintln!("adapter: {} ({:?})", info.name, info.backend);
    let limits = RegistryLimits { max_textures: 8, max_bytes: 1 << 30, max_dim: 4096 };
    let reg = GpuTextureRegistry::with_limits(Arc::clone(&ctx), limits);
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let ms = |t0: Instant| t0.elapsed().as_secs_f64() * 1e3;
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let pipeline = BlurPipeline::new(&ctx).unwrap();
    for &side in &[1024u32, 4096] {
        let img = seeded_image(SRC_SEED, side, side);
        let src = reg.create(side, side, TextureUse::Sampled).unwrap();
        let dst = reg.create(side, side, TextureUse::Storage).unwrap();
        let (mut t_up, mut t_kernel, mut t_pure, mut t_down) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut gpu_out = Vec::new();
        for run in 0..9 {
            let t0 = Instant::now();
            reg.write_rgba8(src, &img).unwrap();
            ctx.with_error_scopes(|g| {
                g.submit(std::iter::empty());
                g.wait_idle()
            })
            .unwrap();
            let ms_up = ms(t0);
            let t0 = Instant::now();
            run_blur_kernel(&ctx, &reg, src, dst).unwrap();
            #[allow(clippy::redundant_closure_for_method_calls)] // a fn path is not higher-ranked enough here
            ctx.with_error_scopes(|g| g.wait_idle()).unwrap();
            let ms_kernel = ms(t0);
            let t0 = Instant::now();
            pipeline.dispatch(&ctx, &reg, src, dst).unwrap();
            #[allow(clippy::redundant_closure_for_method_calls)]
            ctx.with_error_scopes(|g| g.wait_idle()).unwrap();
            let ms_pure = ms(t0);
            let t0 = Instant::now();
            let frame = reg.read_rgba8(dst).unwrap();
            let ms_down = ms(t0);
            if run >= 2 {
                t_up.push(ms_up);
                t_kernel.push(ms_kernel);
                t_pure.push(ms_pure);
                t_down.push(ms_down);
            }
            gpu_out = frame.rgba().to_vec();
        }
        let runs = if side > 2048 { 4 } else { 9 };
        let (mut naive_one, mut naive_all, mut fast_one, mut fast_all) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let (mut warm_one, mut warm_all) = (Vec::new(), Vec::new());
        let mut reused = vec![0u8; img.len()];
        let mut cpu_out = Vec::new();
        for run in 0..runs {
            let t0 = Instant::now();
            cpu_out = blur_cpu(&img, side, side);
            let m_naive_one = ms(t0);
            let t0 = Instant::now();
            let band = side.div_ceil(u32::try_from(threads).unwrap());
            let parts: Vec<Vec<u8>> = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..u32::try_from(threads).unwrap())
                    .map(|part| {
                        let img = &img;
                        scope.spawn(move || blur_rows(img, side, part * band, ((part + 1) * band).min(side)))
                    })
                    .collect();
                handles.into_iter().map(|h| h.join().unwrap()).collect()
            });
            let m_naive_all = ms(t0);
            assert_eq!(parts.concat(), cpu_out, "parallel naive CPU differs from the reference");
            let t0 = Instant::now();
            let f1 = blur_fast(&img, side, side, 1);
            let m_fast_one = ms(t0);
            let t0 = Instant::now();
            let fnn = blur_fast(&img, side, side, threads);
            let m_fast_all = ms(t0);
            assert!(f1 == cpu_out && fnn == cpu_out, "optimised CPU differs from the reference");
            let t0 = Instant::now();
            blur_fast_into(&img, side, side, 1, &mut reused);
            let m_warm_one = ms(t0);
            let t0 = Instant::now();
            blur_fast_into(&img, side, side, threads, &mut reused);
            let m_warm_all = ms(t0);
            assert!(reused == cpu_out, "optimised CPU (reused output) differs from the reference");
            if run >= 1 {
                naive_one.push(m_naive_one);
                naive_all.push(m_naive_all);
                fast_one.push(m_fast_one);
                fast_all.push(m_fast_all);
                warm_one.push(m_warm_one);
                warm_all.push(m_warm_all);
            }
        }
        assert_eq!(gpu_out, cpu_out, "GPU differs from CPU at {side}x{side}");
        let (up, kernel, pure, down) = (median(t_up), median(t_kernel), median(t_pure), median(t_down));
        let (naive_one, naive_all, fast_one, fast_all) = (median(naive_one), median(naive_all), median(fast_one), median(fast_all));
        let (warm_one, warm_all) = (median(warm_one), median(warm_all));
        let total = up + pure + down;
        eprintln!(
            "{side}x{side}: GPU upload {up:.1} ms, kernel (pipeline per call) {kernel:.1} ms, kernel (pure dispatch) {pure:.1} ms, \
             readback {down:.1} ms, total with pure dispatch {total:.1} ms | CPU naive 1 thread {naive_one:.1} ms, {threads} threads {naive_all:.1} ms; \
             optimised 1 thread {fast_one:.1} ms, {threads} threads {fast_all:.1} ms (reused output {warm_one:.1} / {warm_all:.1} ms) | pure dispatch vs optimised {threads} threads {:.1}x; \
             with transfers vs optimised {threads} threads {:.2}x",
            fast_all / pure,
            fast_all / total
        );
        assert!(reg.remove(src) && reg.remove(dst));
    }
}

/// Rows `y0..y1` of the same blur as `blur_cpu` (naive, for the parallel naive-CPU measurement).
fn blur_rows(rgba: &[u8], side: u32, y0: u32, y1: u32) -> Vec<u8> {
    let w = i64::from(side);
    let mut out = vec![0u8; (y1.saturating_sub(y0) * side * 4) as usize];
    for y in y0..y1 {
        for x in 0..side {
            for channel in 0..4usize {
                let mut sum = 0u32;
                for dy in -1..=1i64 {
                    for dx in -1..=1i64 {
                        let sx = (i64::from(x) + dx).clamp(0, w - 1);
                        let sy = (i64::from(y) + dy).clamp(0, w - 1);
                        sum += u32::from(rgba[usize::try_from((sy * w + sx) * 4).unwrap() + channel]);
                    }
                }
                out[(((y - y0) * side + x) * 4) as usize + channel] = ((sum + 4) / 9) as u8;
            }
        }
    }
    out
}

/// Optimised CPU blur of rows `y0..y1` into `out` (`(y1 - y0) * w * 4` bytes), equal to `blur_cpu`.
/// Separable: a vertical pass sums the three clamped source rows into `u16` per byte (an
/// auto-vectorisable loop over whole rows), then a horizontal pass adds the three neighbours (clamp
/// only at the two edge pixels; the interior is a plain slice loop) and divides by 9 with a
/// multiply-shift (`(s + 4) / 9 == ((s + 4) * 7282) >> 16` for `s + 4 <= 2299`, checked below).
fn blur_rows_fast(rgba: &[u8], width: usize, height: usize, first: usize, end: usize, out: &mut [u8]) {
    let row = width * 4;
    let mut vsum = vec![0u16; row];
    for y in first..end {
        let up = &rgba[y.saturating_sub(1) * row..][..row];
        let mid = &rgba[y * row..][..row];
        let down = &rgba[(y + 1).min(height - 1) * row..][..row];
        for (((v, &a), &b), &c) in vsum.iter_mut().zip(up).zip(mid).zip(down) {
            *v = u16::from(a) + u16::from(b) + u16::from(c);
        }
        let dst = &mut out[(y - first) * row..][..row];
        let div = |s: u16| -> u8 { (((u32::from(s) + 4) * 7282) >> 16) as u8 };
        // x = 0 and x = width - 1 clamp; every channel `c` of pixel x reads vsum[x * 4 + c].
        for c in 0..4 {
            let right = vsum[1_usize.min(width - 1) * 4 + c];
            dst[c] = div(vsum[c] * 2 + right);
            let l = vsum[(width.saturating_sub(2)) * 4 + c];
            dst[(width - 1) * 4 + c] = div(l + vsum[(width - 1) * 4 + c] * 2);
        }
        if width > 2 {
            let len = (width - 2) * 4;
            let (l, m, r) = (&vsum[..len], &vsum[4..4 + len], &vsum[8..8 + len]);
            for (((d, &a), &b), &c) in dst[4..4 + len].iter_mut().zip(l).zip(m).zip(r) {
                *d = div(a + b + c);
            }
        }
    }
}

/// `blur_rows_fast` over the whole image into `out` on `threads` threads (bands of rows, each
/// thread owns its slice of `out`).
fn blur_fast_into(rgba: &[u8], width: u32, height: u32, threads: usize, out: &mut [u8]) {
    let (width, height) = (width as usize, height as usize);
    let band = height.div_ceil(threads.max(1)).max(1);
    std::thread::scope(|scope| {
        for (i, chunk) in out.chunks_mut(band * width * 4).enumerate() {
            let first = i * band;
            let end = first + chunk.len() / (width * 4);
            scope.spawn(move || blur_rows_fast(rgba, width, height, first, end, chunk));
        }
    });
}

/// `blur_fast_into` into a fresh output (what a caller that needs a new image pays, first-touch
/// page faults of the output included).
fn blur_fast(rgba: &[u8], width: u32, height: u32, threads: usize) -> Vec<u8> {
    let mut out = vec![0u8; rgba.len()];
    blur_fast_into(rgba, width, height, threads, &mut out);
    out
}

#[test]
fn division_by_nine_multiply_shift_is_exact() {
    for s in 0..=9 * 255u32 {
        assert_eq!(((s + 4) * 7282) >> 16, (s + 4) / 9, "s = {s}");
    }
}

#[test]
fn fast_cpu_blur_equals_the_reference_byte_for_byte() {
    for &(w, h) in &[(1u32, 1u32), (1, 9), (9, 1), (2, 2), (3, 3), (37, 23), (64, 3), (4096, 1), (1, 4096), (2, 4096)] {
        let img = seeded_image(SRC_SEED ^ (w * 31 + h), w, h);
        let want = blur_cpu(&img, w, h);
        for threads in [1, 3, 4, 64] {
            assert_eq!(blur_fast(&img, w, h, threads), want, "{w}x{h} on {threads} threads");
        }
    }
    // Extremes: all 255 (sum 2295, the worst case of the multiply-shift) and all 0.
    for v in [0u8, 255] {
        let img = vec![v; 37 * 23 * 4];
        assert_eq!(blur_fast(&img, 37, 23, 2), blur_cpu(&img, 37, 23));
    }
}
