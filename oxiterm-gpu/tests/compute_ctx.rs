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
    for y in 0..h as i64 {
        for x in 0..w as i64 {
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

fn run_blur_kernel(ctx: &GpuContext, reg: &GpuTextureRegistry, src: TextureId, dst: TextureId) -> Result<(), GpuError> {
    let src_view = reg.view(src).expect("registered source");
    let dst_view = reg.view(dst).expect("registered destination");
    let (w, h) = reg.size(dst).unwrap();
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
        let bg = gpu.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blur-bg"),
            layout: &bgl,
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
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
        }
        gpu.submit([enc.finish()]);
        Ok(())
    })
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

/// Measurement, not a gate (run on demand): the 3x3 blur on the GPU against the CPU reference, on a
/// 1024x1024 and a 4096x4096 RGBA8 image. GPU times: upload (`write_rgba8`), kernel (dispatch and
/// wait, with the pipeline set up per call as in the tests above), readback (`read_rgba8`). CPU: the
/// naive reference (`blur_cpu`, one thread, no SIMD) and the same code split over all cores by rows.
/// Medians after warm-up runs. Run:
/// `cargo test --release -p oxiterm-gpu --test compute_ctx -- --ignored bench_blur --nocapture`
#[test]
#[ignore = "measurement; run on demand"]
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
    for &side in &[1024u32, 4096] {
        let img = seeded_image(SRC_SEED, side, side);
        let src = reg.create(side, side, TextureUse::Sampled).unwrap();
        let dst = reg.create(side, side, TextureUse::Storage).unwrap();
        let (mut t_up, mut t_kernel, mut t_down) = (Vec::new(), Vec::new(), Vec::new());
        let mut gpu_out = Vec::new();
        for run in 0..9 {
            let t0 = Instant::now();
            reg.write_rgba8(src, &img).unwrap();
            ctx.with_error_scopes(|g| g.wait_idle()).unwrap();
            let ms_up = ms(t0);
            let t0 = Instant::now();
            run_blur_kernel(&ctx, &reg, src, dst).unwrap();
            ctx.with_error_scopes(|g| g.wait_idle()).unwrap();
            let ms_kernel = ms(t0);
            let t0 = Instant::now();
            let frame = reg.read_rgba8(dst).unwrap();
            let ms_down = ms(t0);
            if run >= 2 {
                t_up.push(ms_up);
                t_kernel.push(ms_kernel);
                t_down.push(ms_down);
            }
            gpu_out = frame.rgba().to_vec();
        }
        let (mut t_cpu1, mut t_cpun) = (Vec::new(), Vec::new());
        let mut cpu_out = Vec::new();
        let runs = if side > 2048 { 4 } else { 9 };
        for run in 0..runs {
            let t0 = Instant::now();
            cpu_out = blur_cpu(&img, side, side);
            let ms_cpu1 = ms(t0);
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
            let ms_cpun = ms(t0);
            if run >= 1 {
                t_cpu1.push(ms_cpu1);
                t_cpun.push(ms_cpun);
            }
            assert_eq!(parts.concat(), cpu_out, "parallel CPU differs from the reference");
        }
        assert_eq!(gpu_out, cpu_out, "GPU differs from CPU at {side}x{side}");
        let (up, kernel, down) = (median(t_up), median(t_kernel), median(t_down));
        let (cpu1, cpun) = (median(t_cpu1), median(t_cpun));
        let total = up + kernel + down;
        eprintln!(
            "{side}x{side}: GPU upload {up:.1} ms, kernel {kernel:.1} ms, readback {down:.1} ms, total {total:.1} ms | \
             CPU 1 thread {cpu1:.1} ms, {threads} threads {cpun:.1} ms | kernel vs 1 thread {:.1}x, vs {threads} threads {:.1}x; \
             with transfers vs {threads} threads {:.1}x",
            cpu1 / kernel,
            cpun / kernel,
            cpun / total
        );
        assert!(reg.remove(src) && reg.remove(dst));
    }
}

/// Rows `y0..y1` of the same blur as `blur_cpu` (for the parallel CPU measurement).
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
