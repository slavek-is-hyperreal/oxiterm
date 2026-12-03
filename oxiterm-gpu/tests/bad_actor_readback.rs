//! BAD ACTOR round on the GPU readback speed-up (docs/stages/8.3c/bad-actor.md, section
//! "Readback speed-up"): the parallel row copy and the registry's cached staging buffer.
//! Findings R-01 and R-02 have unit tests in `src/image.rs` and `src/texture.rs`; the tests here
//! pin down what held up.

mod common;

use std::sync::mpsc::RecvTimeoutError;
use std::sync::Arc;
use std::time::Duration;

use oxiterm_gpu::{
    GpuContext, GpuContextOptions, GpuError, GpuSink, GpuTextureRegistry, RegistryLimits,
    TextureDraw, TextureId, TextureUse,
};
use oxiterm_renderer::render::display_list::DisplayList;

fn negotiated() -> Option<Arc<GpuContext>> {
    common::ctx_or_skip("bad_actor_readback", GpuContext::new_negotiated(&GpuContextOptions::default()))
        .map(Arc::new)
}

/// Opaque pixels that differ per texture (`seed`) and per position.
fn pattern(w: u32, h: u32, seed: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let k = x.wrapping_mul(7) ^ y.wrapping_mul(13) ^ seed.wrapping_mul(101);
            v.extend_from_slice(&[(k % 251) as u8, (k / 3 % 241) as u8, seed as u8, 255]);
        }
    }
    v
}

fn filled(reg: &GpuTextureRegistry, w: u32, h: u32, seed: u32) -> TextureId {
    let id = reg.create(w, h, TextureUse::Sampled).unwrap();
    reg.write_rgba8(id, &pattern(w, h, seed)).unwrap();
    id
}

/// Several threads read one registry at once, alternating sizes (cache hit, size change, a
/// concurrent reader that finds the cache empty): every read is exact and counted once.
#[test]
fn concurrent_readers_and_size_changes_are_exact_and_counted() {
    let Some(ctx) = negotiated() else { return };
    let reg = Arc::new(GpuTextureRegistry::new(Arc::clone(&ctx)));
    let shapes = [(64, 64), (37, 5), (64, 64), (1, 300), (300, 1), (513, 9)];
    let ids: Vec<(TextureId, Vec<u8>)> = shapes
        .iter()
        .enumerate()
        .map(|(i, &(w, h))| (filled(&reg, w, h, i as u32), pattern(w, h, i as u32)))
        .collect();
    let ids = Arc::new(ids);
    let before = ctx.readback_count();
    let rounds = 12;
    let workers = 4;
    let handles: Vec<_> = (0..workers)
        .map(|t| {
            let reg = Arc::clone(&reg);
            let ids = Arc::clone(&ids);
            std::thread::spawn(move || {
                for r in 0..rounds {
                    let (id, want) = &ids[(t + r) % ids.len()];
                    let got = reg.read_rgba8(*id).unwrap();
                    assert_eq!(got.rgba(), &want[..], "thread {t} round {r}");
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(ctx.readback_count(), before + (workers * rounds) as u64);
    assert_eq!(ctx.uncaptured_error_count(), 0, "{:?}", ctx.last_uncaptured_error());
}

/// A staging buffer larger than `max_bytes` is never cached; the read is still exact and counted.
/// A read of a removed id fails before any GPU work and is not counted.
#[test]
fn over_limit_staging_and_removed_ids() {
    let Some(ctx) = negotiated() else { return };
    // 1x64 is 256 bytes of texture but 64 rows of 256 bytes (16 KiB) of staging.
    let limits = RegistryLimits { max_textures: 4, max_bytes: 1024, max_dim: 64 };
    let reg = GpuTextureRegistry::with_limits(Arc::clone(&ctx), limits);
    let id = filled(&reg, 1, 64, 3);
    let before = ctx.readback_count();
    for _ in 0..3 {
        assert_eq!(reg.read_rgba8(id).unwrap().rgba(), &pattern(1, 64, 3)[..]);
    }
    assert_eq!(ctx.readback_count(), before + 3);
    assert!(reg.remove(id));
    assert!(matches!(reg.read_rgba8(id), Err(GpuError::InvalidTarget(_))));
    assert_eq!(ctx.readback_count(), before + 3, "a removed id is refused before the readback");
    // The slot is reused by a new texture of the same size: the old id stays dead (no ABA) and
    // the new id reads its own pixels, not the cached buffer's previous content.
    let id2 = filled(&reg, 1, 64, 4);
    assert!(reg.read_rgba8(id).is_err());
    assert_eq!(reg.read_rgba8(id2).unwrap().rgba(), &pattern(1, 64, 4)[..]);
}

/// One thread removes and re-creates textures while others read them. A read either fails or
/// returns exactly the pixels of the texture its id names, never the pixels a reused staging
/// buffer held from another texture.
#[test]
fn reads_racing_remove_never_return_foreign_pixels() {
    let Some(ctx) = negotiated() else { return };
    let reg = Arc::new(GpuTextureRegistry::new(Arc::clone(&ctx)));
    let (w, h) = (64, 32);
    let live = Arc::new(std::sync::Mutex::new(Vec::<(TextureId, u32)>::new()));
    for seed in 0..4 {
        live.lock().unwrap().push((filled(&reg, w, h, seed), seed));
    }
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let churn = {
        let (reg, live, stop) = (Arc::clone(&reg), Arc::clone(&live), Arc::clone(&stop));
        std::thread::spawn(move || {
            let mut seed = 4;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let old = live.lock().unwrap().remove(0);
                reg.remove(old.0);
                let id = filled(&reg, w, h, seed);
                live.lock().unwrap().push((id, seed));
                seed += 1;
            }
        })
    };
    let (mut ok, mut err) = (0, 0);
    for i in 0..200 {
        let (id, seed) = {
            let l = live.lock().unwrap();
            l[i % l.len()]
        };
        match reg.read_rgba8(id) {
            Ok(img) => {
                assert_eq!(img.rgba(), &pattern(w, h, seed)[..], "read {i}: foreign pixels");
                ok += 1;
            }
            Err(GpuError::InvalidTarget(_) | GpuError::Validation(_)) => err += 1,
            Err(other) => panic!("read {i}: {other}"),
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    churn.join().unwrap();
    eprintln!("racing reads: {ok} ok, {err} refused");
    assert!(ok > 0);
    assert!(!ctx.is_device_lost());
}

/// `destroy()` after a read that filled the cache: later reads are `DeviceLost`, and dropping the
/// registry (which destroys the cached buffer) after the loss does not panic.
#[test]
fn destroy_after_cached_read_then_drop() {
    let Some(ctx) = negotiated() else { return };
    let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
    let id = filled(&reg, 16, 16, 1);
    assert!(reg.read_rgba8(id).is_ok());
    ctx.destroy();
    assert!(matches!(reg.read_rgba8(id), Err(GpuError::DeviceLost(_))));
    drop(reg);
    drop(ctx);
}

/// A co-user's `map_async` callback that runs during `read_rgba8`'s wait and destroys the
/// device: the read reports `DeviceLost` (never stale or partial pixels), nothing deadlocks, the
/// mapped buffer is released, and the registry drops cleanly.
#[test]
fn device_destroyed_from_a_callback_mid_read() {
    let Some(ctx) = negotiated() else { return };
    let reg = Arc::new(GpuTextureRegistry::new(Arc::clone(&ctx)));
    let id = filled(&reg, 32, 32, 2);
    assert!(reg.read_rgba8(id).is_ok(), "fill the staging cache first");
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let (reg2, ctx2) = (Arc::clone(&reg), Arc::clone(&ctx));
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
        let killer = Arc::clone(&ctx2);
        buf.slice(..).map_async(wgpu::MapMode::Read, move |_| killer.destroy());
        let r = reg2.read_rgba8(id).map(|img| img.rgba().to_vec());
        let _ = done_tx.send(r);
        drop(reg2);
    });
    match done_rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(px)) => assert_eq!(px, pattern(32, 32, 2), "an Ok read must be the real pixels"),
        Ok(Err(e)) => assert!(matches!(e, GpuError::DeviceLost(_)), "{e}"),
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
            panic!("read_rgba8 hung or panicked when a callback destroyed the device")
        }
    }
    assert!(ctx.is_device_lost());
    assert!(matches!(reg.read_rgba8(id), Err(GpuError::DeviceLost(_))));
}

/// The sink's frame readback goes through the parallel row copy once a frame reaches 8 MiB.
/// 2000x1104 is 8.4 MiB with rows of 8000 bytes padded to 8192: the frame must equal the texture
/// drawn over it at an exact 8x scale, pixel for pixel, in every band including the last.
#[test]
fn sink_frame_over_the_parallel_threshold_is_exact() {
    let Some(ctx) = negotiated() else { return };
    let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
    let (tw, th, scale) = (250u32, 138u32, 8u32);
    let (fw, fh) = (tw * scale, th * scale);
    assert!((fw * fh * 4) as usize >= 8 << 20 && (fw * 4) % 256 != 0);
    let id = filled(&reg, tw, th, 9);
    let tex = pattern(tw, th, 9);
    let mut sink = GpuSink::new(Arc::clone(&ctx), 1.0);
    let draw = TextureDraw { id, dst: [0.0, 0.0, fw as f32, fh as f32] };
    let before = ctx.readback_count();
    let frame = sink.render_with_textures(&DisplayList::new(), &reg, &[draw], fw, fh).unwrap();
    assert_eq!(ctx.readback_count(), before + 1, "one readback per frame");
    let px = frame.rgba();
    assert_eq!(px.len(), (fw * fh * 4) as usize);
    for y in 0..fh {
        for x in 0..fw {
            let f = ((y * fw + x) * 4) as usize;
            let t = (((y / scale) * tw + x / scale) * 4) as usize;
            assert_eq!(&px[f..f + 4], &tex[t..t + 4], "pixel ({x}, {y})");
        }
    }
}

/// Re-entrancy (C-07 style): a co-user's `map_async` callback that runs during one
/// `read_rgba8`'s wait and itself reads from the same registry. The staging lock is never held
/// across a wait, so this must not deadlock on the registry's own locks.
#[test]
fn readback_from_inside_a_map_callback_does_not_deadlock() {
    let Some(ctx) = negotiated() else { return };
    let reg = Arc::new(GpuTextureRegistry::new(Arc::clone(&ctx)));
    let a = filled(&reg, 16, 16, 5);
    let b = filled(&reg, 16, 16, 6);
    assert!(reg.read_rgba8(a).is_ok(), "fill the staging cache first");
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let (reg2, ctx2) = (Arc::clone(&reg), Arc::clone(&ctx));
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
        let (inner_tx, inner_rx) = std::sync::mpsc::channel();
        let probe = Arc::clone(&reg2);
        buf.slice(..).map_async(wgpu::MapMode::Read, move |_| {
            let _ = inner_tx.send(probe.read_rgba8(b).map(|img| img.rgba().to_vec()));
        });
        let outer = reg2.read_rgba8(a).map(|img| img.rgba().to_vec());
        let _ = done_tx.send((outer, inner_rx.try_recv().ok()));
    });
    match done_rx.recv_timeout(Duration::from_secs(30)) {
        Ok((outer, inner)) => {
            assert_eq!(outer.unwrap(), pattern(16, 16, 5));
            eprintln!("inner read from the callback: {:?}", inner.as_ref().map(|r| r.as_ref().map(|_| ())));
            if let Some(Ok(px)) = inner {
                assert_eq!(px, pattern(16, 16, 6));
            }
        }
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
            panic!("read_rgba8 from inside a map_async callback deadlocked or panicked")
        }
    }
}
