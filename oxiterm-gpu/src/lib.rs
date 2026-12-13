//! `OxiUI` headless GPU sink on `wgpu` (Phase 5.2).
//!
//! Renders an `OxiUI` [`oxiterm_renderer::render::display_list::DisplayList`] into an RGBA8
//! [`FrameImage`] (and PNG) using a custom GLES 3.0 / WebGL2-level pipeline (instanced SDF
//! rounded-rect / border quads, instanced `etagere` glyph-atlas quads, and hardware scissor
//! clips; vertex + fragment shaders only in the sink itself). Since Stage 8.3c the shared context
//! can also be compute-capable ([`ComputeTier`]): a compute kernel writes a registered storage
//! texture ([`GpuTextureRegistry`]) and the sink draws it with [`GpuSink::render_with_textures`],
//! with no CPU readback in between.
//!
//! The `wgpu` instance, adapter, device, and queue live in a separate shared [`GpuContext`] so
//! `OxiScript` GPU kernels (Stages 8.3d/8.3e), 3D rendering (Stage 9.3), and window surfaces
//! (Stage 5.3) share one GPU device without CPU round-trips.
//!
//! ```no_run
//! use std::sync::Arc;
//! use oxiterm_gpu::{page, GpuContext, GpuSink};
//!
//! let ctx = Arc::new(GpuContext::new_headless().expect("GPU adapter"));
//! let list = page::display_list("<box><text>Hello GPU</text></box>", None, None, 80, 24).unwrap();
//! let mut sink = GpuSink::new(ctx, 1.0);
//! let frame = sink.render_cells(&list, 80, 24).unwrap();
//! frame.save_png("out.png".as_ref()).unwrap();
//! ```

//! # The raw device is not reachable
//!
//! Since Stage 8.3c nothing public hands out `&wgpu::Device` or `&wgpu::Queue` (a co-user with
//! the raw device could replace the context's error handler, leak an error scope or destroy the
//! device). These doctests fail to compile on purpose; if one starts compiling, the guarantee is
//! broken.
//!
//! ```compile_fail
//! let ctx = oxiterm_gpu::GpuContext::new_headless().unwrap();
//! let _ = ctx.device();
//! ```
//!
//! ```compile_fail
//! let ctx = oxiterm_gpu::GpuContext::new_headless().unwrap();
//! let _ = ctx.queue();
//! ```
//!
//! ```compile_fail
//! let ctx = oxiterm_gpu::GpuContext::new_headless().unwrap();
//! let _ = ctx.with_error_scopes(|gpu| { gpu.device(); Ok(()) });
//! ```
//!
//! ```compile_fail
//! let ctx = oxiterm_gpu::GpuContext::new_headless().unwrap();
//! let _ = ctx.with_error_scopes(|gpu| { gpu.on_uncaptured_error(std::sync::Arc::new(|_e| {})); Ok(()) });
//! ```
//!
//! ```compile_fail
//! let ctx = oxiterm_gpu::GpuContext::new_headless().unwrap();
//! let _ = ctx.with_error_scopes(|gpu| { let _g = gpu.push_error_scope(wgpu::ErrorFilter::Validation); Ok(()) });
//! ```
//!
//! A [`ScopedGpu`] cannot leave the thread whose error scopes it stands for (BAD ACTOR 8.3c
//! C-02): a call from a spawned thread would bypass every scope.
//!
//! ```compile_fail
//! let ctx = oxiterm_gpu::GpuContext::new_headless().unwrap();
//! let _ = ctx.with_error_scopes(|gpu| {
//!     std::thread::scope(|s| { s.spawn(|| { let _ = gpu.limits(); }); });
//!     Ok(())
//! });
//! ```
//!
//! ```compile_fail
//! fn needs_send<T: Send>(_: T) {}
//! let ctx = oxiterm_gpu::GpuContext::new_headless().unwrap();
//! let _ = ctx.with_error_scopes(|gpu| { needs_send(gpu); Ok(()) });
//! ```
//!
//! Positive control: the same scaffold compiles when the call exists, so the failures above are
//! about the missing methods, not about the scaffold.
//!
//! ```no_run
//! let ctx = oxiterm_gpu::GpuContext::new_headless().unwrap();
//! let _ = ctx.with_error_scopes(|gpu| { let _ = gpu.limits(); Ok(()) });
//! let _ = ctx.uncaptured_error_count();
//! ```
//!
//! The one escape hatch is wgpu's own `unsafe` `as_hal` on a resource, which reaches the
//! backend, not this crate's device handle.

pub mod atlas;
pub mod color;
pub mod context;
pub mod image;
pub mod page;
pub mod path;
pub mod sink;
pub mod texture;

pub use atlas::GlyphAtlas;
pub use context::{
    ComputeTier, GpuCapabilities, GpuContext, GpuContextOptions, GpuError, ScopedGpu,
};
pub use image::{diff_rgba, FrameImage, ImageDiff};
pub use sink::{cell_px_for_scale, FrameStats, GpuSink, TARGET_FORMAT};
pub use texture::{
    GpuTextureRegistry, NodeTexture, RegistryLimits, TextureDraw, TextureId, TextureUse,
    MAX_TEXTURE_DRAWS, REGISTRY_FORMAT,
};
