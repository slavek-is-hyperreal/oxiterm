//! BAD ACTOR round on Stage 8.3c slice 1 (docs/stages/8.3c/bad-actor.md). Every test here is the
//! regression test of one finding (id in the test name).

mod common;

use std::sync::Arc;

use oxiterm_gpu::{
    ComputeTier, GpuContext, GpuContextOptions, GpuError, GpuSink, GpuTextureRegistry,
    RegistryLimits, ScopedGpu, TextureDraw, TextureUse,
};
use oxiterm_renderer::render::display_list::DisplayList;

fn negotiated() -> Option<Arc<GpuContext>> {
    common::ctx_or_skip("bad_actor_83c", GpuContext::new_negotiated(&GpuContextOptions::default()))
        .map(Arc::new)
}

fn labelled_bad_texture(gpu: &ScopedGpu<'_>, label: &str) -> wgpu::Texture {
    gpu.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: 0, height: 4, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

/// C-01: a co-user's ordinary validation error whose text mentions "device" and "lost" /
/// "invalid" / "destroyed" (here through its own resource label) must not mark the SHARED
/// context as lost for every other user.
#[test]
fn c01_validation_error_text_cannot_brick_the_shared_context() {
    let Some(ctx) = negotiated() else { return };
    for label in ["device lost", "Device destroyed", "invalid device"] {
        let r = ctx.with_error_scopes(|gpu| {
            let _ = labelled_bad_texture(gpu, label);
            Ok(())
        });
        assert!(r.is_err(), "the co-user still gets its error: {r:?}");
        assert!(!ctx.is_device_lost(), "label {label:?} marked the shared device lost: {r:?}");
    }
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);
    assert!(sink.render_cells(&DisplayList::new(), 4, 2).is_ok(), "the sink keeps rendering");
    assert!(ctx.with_error_scopes(|_| Ok(())).is_ok());
}

/// C-03: a `TextureId` names a texture of ONE registry; another registry on the same context
/// must not resolve it to one of its own textures.
#[test]
fn c03_ids_do_not_cross_registries() {
    let Some(ctx) = negotiated() else { return };
    let a = GpuTextureRegistry::new(Arc::clone(&ctx));
    let b = GpuTextureRegistry::new(Arc::clone(&ctx));
    let id_a = a.create(4, 4, TextureUse::Sampled).unwrap();
    let id_b = b.create(8, 8, TextureUse::Sampled).unwrap();
    assert!(b.size(id_a).is_none(), "registry b resolved a's id");
    assert!(b.view(id_a).is_none());
    assert!(matches!(b.write_rgba8(id_a, &[0; 8 * 8 * 4]), Err(GpuError::InvalidTarget(_))));
    assert!(matches!(b.read_rgba8(id_a), Err(GpuError::InvalidTarget(_))));
    assert!(!b.remove(id_a), "registry b removed its own texture through a's id");
    assert_eq!(b.size(id_b), Some((8, 8)));
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);
    let r = sink.render_with_textures(
        &DisplayList::new(),
        &b,
        &[TextureDraw { id: id_a, dst: [0.0, 0.0, 2.0, 2.0] }],
        8,
        8,
    );
    assert!(matches!(r, Err(GpuError::InvalidTarget(_))), "{r:?}");
    assert_eq!(a.size(id_a), Some((4, 4)));
}

/// C-04: finite inputs whose sum overflows to infinity are rejected like an infinite input.
#[test]
fn c04_rect_whose_far_edge_overflows_is_rejected() {
    let Some(ctx) = negotiated() else { return };
    let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
    let id = reg.create(2, 2, TextureUse::Sampled).unwrap();
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);
    for (dst, legal) in [
        ([f32::MAX, 0.0, f32::MAX, 1.0], false),
        ([0.0, f32::MAX, 1.0, f32::MAX], false),
        ([-f32::MAX, 0.0, f32::MAX, 1.0], true),
    ] {
        let r = sink.render_with_textures(&DisplayList::new(), &reg, &[TextureDraw { id, dst }], 8, 8);
        if legal {
            // -MAX + MAX = 0: finite, legal (fully clipped).
            assert!(r.is_ok(), "{dst:?}: {r:?}");
        } else {
            assert!(matches!(r, Err(GpuError::InvalidTarget(_))), "{dst:?}: {r:?}");
        }
    }
    assert_eq!(ctx.uncaptured_error_count(), 0);
}

/// C-05: a registry configured above [`oxiterm_gpu::image::MAX_PIXELS`] must refuse a texture it could never
/// read back (and that a 32-bit host could not even size), before touching the GPU.
#[test]
fn c05_registry_refuses_textures_above_max_pixels() {
    let Some(ctx) = negotiated() else { return };
    let reg = GpuTextureRegistry::with_limits(
        Arc::clone(&ctx),
        RegistryLimits { max_textures: 4, max_bytes: u64::MAX, max_dim: u32::MAX },
    );
    let side = ctx.limits().max_texture_dimension_2d.min(oxiterm_gpu::image::MAX_DIM);
    if u64::from(side) * u64::from(side) <= oxiterm_gpu::image::MAX_PIXELS {
        eprintln!("SKIP c05: device max side {side} stays under MAX_PIXELS");
        return;
    }
    let r = reg.create(side, side, TextureUse::Sampled);
    assert!(matches!(r, Err(GpuError::InvalidSurfaceSize { .. })), "{r:?}");
    assert_eq!(reg.bytes_used(), 0);
}

/// C-06: a caller's `required_limits` override with no compute limits must not produce a context
/// that claims `ComputeTier::Compute` (every compute pipeline would then fail validation).
#[test]
fn c06_override_limits_without_compute_do_not_claim_the_compute_tier() {
    let Some(ctx) = common::ctx_or_skip(
        "c06",
        GpuContext::new_negotiated(&GpuContextOptions {
            required_limits: Some(wgpu::Limits::downlevel_webgl2_defaults()),
            ..GpuContextOptions::default()
        }),
    ) else {
        return;
    };
    let caps = ctx.capabilities();
    if caps.adapter_tier == ComputeTier::Compute {
        assert_eq!(caps.tier, ComputeTier::GraphicsOnly, "webgl2 limits have no compute: {caps:?}");
        assert!(caps.compute_refusal.is_some());
    }
    let reg = GpuTextureRegistry::new(Arc::new(ctx));
    assert!(matches!(reg.create(4, 4, TextureUse::Storage), Err(GpuError::Unsupported(_))));
}

/// C-01 without any crafted text: the registry's own documented misuse (a view used after
/// `remove`) is an ordinary validation error ("In `Device::create_bind_group` ... destroyed") and
/// must stay a `Validation` error of that one call.
#[test]
fn c01_view_after_remove_is_a_plain_validation_error() {
    let Some(ctx) = negotiated() else { return };
    let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
    let id = reg.create(4, 4, TextureUse::Sampled).unwrap();
    let view = reg.view(id).unwrap();
    assert!(reg.remove(id));
    let r = ctx.with_error_scopes(|gpu| {
        let bgl = gpu.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let _ = gpu.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        Ok(())
    });
    eprintln!("view after remove: {r:?}");
    assert!(!ctx.is_device_lost(), "an ordinary validation error marked the device lost: {r:?}");
    assert!(matches!(r, Err(GpuError::Validation(_)) | Ok(())), "{r:?}");
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);
    assert!(sink.render_cells(&DisplayList::new(), 4, 2).is_ok());
}

/// C-07: `read_rgba8` waits for the GPU, which runs every pending `map_async` callback, a
/// co-user's included. A callback that asks the registry anything must not deadlock.
#[test]
fn c07_registry_lock_is_not_held_while_waiting_for_the_gpu() {
    let Some(ctx) = negotiated() else { return };
    let reg = Arc::new(GpuTextureRegistry::new(Arc::clone(&ctx)));
    let id = reg.create(4, 4, TextureUse::Sampled).unwrap();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let reg2 = Arc::clone(&reg);
    let ctx2 = Arc::clone(&ctx);
    std::thread::spawn(move || {
        let buf = ctx2
            .with_error_scopes(|gpu| {
                Ok(gpu.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("co-user"),
                    size: 256,
                    usage: wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }))
            })
            .unwrap();
        let probe = Arc::clone(&reg2);
        buf.slice(..).map_async(wgpu::MapMode::Read, move |_| {
            // A co-user's callback that looks at the registry.
            let _ = probe.len();
        });
        let r = reg2.read_rgba8(id);
        let _ = done_tx.send(r.map(|_| ()));
    });
    match done_rx.recv_timeout(std::time::Duration::from_secs(30)) {
        Ok(r) => assert!(r.is_ok(), "{r:?}"),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout | std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("read_rgba8 deadlocked on the registry lock inside a map_async callback"),
    }
}

/// C-11: a device lost while the closure runs makes the call `DeviceLost`, never `Ok`.
#[test]
fn c11_device_lost_inside_the_closure_is_not_ok() {
    let Some(ctx) = negotiated() else { return };
    let r = ctx.with_error_scopes(|gpu| {
        let _ = gpu.create_command_encoder(Some("before loss"));
        ctx.destroy();
        Ok(())
    });
    assert!(matches!(r, Err(GpuError::DeviceLost(_))), "{r:?}");
    let Some(ctx) = negotiated() else { return };
    let r = pollster::block_on(ctx.with_error_scopes_async(|_| {
        ctx.destroy();
        Ok(())
    }));
    assert!(matches!(r, Err(GpuError::DeviceLost(_))), "{r:?}");
}
