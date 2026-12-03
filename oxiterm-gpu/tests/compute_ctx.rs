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

// ------------------------------------------------------------------ the pattern kernel

const PATTERN_WGSL: &str = r"
@group(0) @binding(0) var out_tex: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let r = (id.x * 4u) & 255u;
    let g = (id.y * 4u) & 255u;
    let b = ((id.x ^ id.y) * 4u) & 255u;
    textureStore(out_tex, vec2<i32>(i32(id.x), i32(id.y)),
        vec4<f32>(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0));
}
";

/// What the kernel must write at `(x, y)`, computed on the CPU with integer arithmetic.
fn pattern(x: u32, y: u32) -> [u8; 4] {
    [((x * 4) & 255) as u8, ((y * 4) & 255) as u8, (((x ^ y) * 4) & 255) as u8, 255]
}

fn run_pattern_kernel(ctx: &GpuContext, reg: &GpuTextureRegistry, id: TextureId) -> Result<(), GpuError> {
    let view = reg.view(id).expect("registered texture");
    let (w, h) = reg.size(id).unwrap();
    ctx.with_error_scopes(|gpu| {
        let module = gpu.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pattern"),
            source: wgpu::ShaderSource::Wgsl(PATTERN_WGSL.into()),
        });
        let bgl = gpu.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pattern-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            }],
        });
        let pl = gpu.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pattern-pl"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = gpu.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("pattern"),
            layout: Some(&pl),
            module: &module,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        })?;
        let bg = gpu.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pattern-bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
        });
        let mut enc = gpu.create_command_encoder(Some("pattern"));
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("pattern"),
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
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/compute_pattern.png")
}

/// The frame the gate expects: `DEFAULT_BG` everywhere, the 64x64 pattern at (16, 8) in a 96x80 target.
fn expected_frame() -> FrameImage {
    let (w, h) = (96u32, 80u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let px = if (16..80).contains(&x) && (8..72).contains(&y) {
                pattern(x - 16, y - 8)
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
            source: wgpu::ShaderSource::Wgsl(PATTERN_WGSL.into()),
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
    let tex = reg.create(64, 64, TextureUse::Storage).unwrap();
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);

    let reads_before = ctx.readback_count();
    run_pattern_kernel(&ctx, &reg, tex).unwrap();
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
    // Zero tolerance: integers on a 1:1 copy are exact on every conforming driver.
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
