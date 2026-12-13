//! Texture registry and the image pipeline (Stage 8.3c).
//!
//! [`GpuTextureRegistry`] owns RGBA8 textures on a shared [`GpuContext`] and hands out
//! generational [`TextureId`]s. A compute kernel writes a [`TextureUse::Storage`] texture
//! (`Rgba8Unorm` storage binding); [`crate::GpuSink`] draws any registered texture with the
//! image pipeline, on the same device, with no CPU readback in between. The registry has hard
//! limits (texture count, total bytes, dimension, [`image::MAX_PIXELS`]) that bound what goes
//! through THIS registry; they are not a device-wide quota (anyone with the context can create
//! more registries, and [`ScopedGpu::create_texture`] is not counted), so give an untrusted
//! script one registry and no [`ScopedGpu`]. A removed or stale id, or an id of another
//! registry, is an error, never a crash.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use oxiterm_proto::dom::NodeId;

use crate::context::{ComputeTier, GpuContext, GpuError, ScopedGpu};
use crate::image::{self, FrameImage};

/// Format of every registered texture (the only storage-capable 8-bit colour format in the
/// WebGPU core feature set, and what the sink's targets use).
pub const REGISTRY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// How a registered texture will be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureUse {
    /// Filled by the CPU ([`GpuTextureRegistry::write_rgba8`]) and drawn.
    Sampled,
    /// Written by a compute kernel as a storage texture, then drawn. Needs
    /// [`ComputeTier::Compute`].
    Storage,
}

/// Hard limits of one registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegistryLimits {
    /// Most textures alive at once.
    pub max_textures: usize,
    /// Most bytes (width * height * 4, summed) alive at once. On top of that the registry keeps
    /// one readback staging buffer between [`GpuTextureRegistry::read_rgba8`] calls, at most
    /// this large and freed when the last texture is removed (a read still running then may cache
    /// its buffer once more); concurrent reads each allocate their own while they run.
    pub max_bytes: u64,
    /// Longest side of one texture.
    pub max_dim: u32,
}

impl Default for RegistryLimits {
    fn default() -> Self {
        Self { max_textures: 256, max_bytes: 256 << 20, max_dim: 4096 }
    }
}

/// Handle to a registered texture. Generational: an id from a removed texture never matches a
/// later one that reuses the slot (a slot whose generation would wrap is retired, never reused).
/// It also names its registry: another registry, even on the same context, does not resolve it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureId {
    registry: u64,
    index: u32,
    generation: u32,
}

/// Source of [`GpuTextureRegistry`] serial numbers (never reused within a process).
static NEXT_REGISTRY: AtomicU64 = AtomicU64::new(1);

/// The generation a slot gets after a removal, or `None` when it would wrap (the slot is then
/// retired so no old id can ever match again).
fn next_generation(g: u32) -> Option<u32> {
    g.checked_add(1)
}

#[derive(Clone)]
struct Entry {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
    usage: TextureUse,
}

struct Slot {
    generation: u32,
    entry: Option<Entry>,
}

#[derive(Default)]
struct Inner {
    slots: Vec<Slot>,
    free: Vec<u32>,
    bytes: u64,
    live: usize,
}

/// Textures shared between kernels and the sink on one [`GpuContext`].
pub struct GpuTextureRegistry {
    ctx: Arc<GpuContext>,
    serial: u64,
    limits: RegistryLimits,
    inner: Mutex<Inner>,
    /// One staging buffer kept between `read_rgba8` calls (creating a 64 MiB buffer costs about
    /// 9 ms on the R7 260X, more than the copy itself). Never locked across a GPU wait: a reader
    /// takes it out, uses it, and puts it back; a concurrent reader finds it empty and allocates.
    /// At most `limits.max_bytes` large, so it at most doubles the registry's own bound.
    staging: Mutex<Option<wgpu::Buffer>>,
}

fn tex_bytes(w: u32, h: u32) -> u64 {
    // Saturating: `u32::MAX x u32::MAX x 4` overflows u64 (debug panic / release wrap, BA-56-06).
    u64::from(w).saturating_mul(u64::from(h)).saturating_mul(4)
}

impl GpuTextureRegistry {
    /// Registry with [`RegistryLimits::default`].
    pub fn new(ctx: Arc<GpuContext>) -> Self {
        Self::with_limits(ctx, RegistryLimits::default())
    }

    pub fn with_limits(ctx: Arc<GpuContext>, limits: RegistryLimits) -> Self {
        Self {
            ctx,
            serial: NEXT_REGISTRY.fetch_add(1, Ordering::Relaxed),
            limits,
            inner: Mutex::new(Inner::default()),
            staging: Mutex::new(None),
        }
    }

    /// The context this registry lives on.
    pub fn context(&self) -> &Arc<GpuContext> {
        &self.ctx
    }

    pub fn limits(&self) -> RegistryLimits {
        self.limits
    }

    /// Number of live textures.
    pub fn len(&self) -> usize {
        self.lock().live
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Bytes held by live textures.
    pub fn bytes_used(&self) -> u64 {
        self.lock().bytes
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A poisoned lock only means a panic elsewhere; the table itself stays consistent
        // because every mutation is a single assignment after the fallible work.
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Creates a `width` x `height` [`REGISTRY_FORMAT`] texture.
    ///
    /// Errors: [`GpuError::InvalidSurfaceSize`] (zero or above the limits),
    /// [`GpuError::LimitExceeded`] (count or bytes), [`GpuError::Unsupported`] (`Storage` on a
    /// `GraphicsOnly` context), plus anything wgpu reports.
    pub fn create(&self, width: u32, height: u32, usage: TextureUse) -> Result<TextureId, GpuError> {
        let dev_max = self.ctx.limits().max_texture_dimension_2d;
        let max_dim = self.limits.max_dim.min(dev_max).min(image::MAX_DIM);
        if width == 0
            || height == 0
            || width > max_dim
            || height > max_dim
            || !image::size_ok(width, height)
        {
            return Err(GpuError::InvalidSurfaceSize { width, height, max_dim });
        }
        if usage == TextureUse::Storage && self.ctx.tier() != ComputeTier::Compute {
            return Err(GpuError::Unsupported(
                "storage textures need a ComputeTier::Compute context".into(),
            ));
        }
        let want = tex_bytes(width, height);
        {
            let inner = self.lock();
            if inner.live >= self.limits.max_textures {
                return Err(GpuError::LimitExceeded(format!(
                    "{} textures alive (limit {})",
                    inner.live, self.limits.max_textures
                )));
            }
            if inner.bytes.saturating_add(want) > self.limits.max_bytes {
                return Err(GpuError::LimitExceeded(format!(
                    "{} + {want} bytes of textures (limit {})",
                    inner.bytes, self.limits.max_bytes
                )));
            }
        }
        let mut tex_usage = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        if usage == TextureUse::Storage {
            tex_usage |= wgpu::TextureUsages::STORAGE_BINDING;
        }
        let (texture, view) = self.ctx.with_error_scopes(|gpu: &ScopedGpu<'_>| {
            let texture = gpu.create_texture(&wgpu::TextureDescriptor {
                label: Some("oxiterm-gpu-registry-texture"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: REGISTRY_FORMAT,
                usage: tex_usage,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            Ok((texture, view))
        })?;
        let entry = Entry { texture, view, width, height, usage };
        let mut inner = self.lock();
        // Re-check under the lock: another thread may have filled the registry meanwhile.
        if inner.live >= self.limits.max_textures
            || inner.bytes.saturating_add(want) > self.limits.max_bytes
        {
            drop(inner);
            entry.texture.destroy();
            return Err(GpuError::LimitExceeded("registry filled concurrently".into()));
        }
        inner.bytes += want;
        inner.live += 1;
        let id = if let Some(index) = inner.free.pop() {
            let slot = &mut inner.slots[index as usize];
            slot.entry = Some(entry);
            TextureId { registry: self.serial, index, generation: slot.generation }
        } else {
            let Ok(index) = u32::try_from(inner.slots.len()) else {
                inner.bytes -= want;
                inner.live -= 1;
                drop(inner);
                entry.texture.destroy();
                return Err(GpuError::LimitExceeded("registry slot table is full".into()));
            };
            inner.slots.push(Slot { generation: 0, entry: Some(entry) });
            TextureId { registry: self.serial, index, generation: 0 }
        };
        Ok(id)
    }

    /// Runs `f` on a snapshot of the entry. The registry lock is NOT held while `f` runs: `f`
    /// may wait for the GPU, which runs every pending `map_async` callback, and a co-user's
    /// callback that asks this registry anything would otherwise deadlock (BAD ACTOR 8.3c C-07).
    /// A texture removed meanwhile is destroyed; using it is then a captured validation error.
    fn with_entry<T>(
        &self,
        id: TextureId,
        f: impl FnOnce(&Entry) -> Result<T, GpuError>,
    ) -> Result<T, GpuError> {
        let entry = {
            let inner = self.lock();
            inner
                .slots
                .get(id.index as usize)
                .filter(|s| id.registry == self.serial && s.generation == id.generation)
                .and_then(|s| s.entry.clone())
                .ok_or_else(|| {
                    GpuError::InvalidTarget(format!("unknown or removed texture {id:?}"))
                })?
        };
        f(&entry)
    }

    /// Size in pixels, or `None` for an unknown id.
    pub fn size(&self, id: TextureId) -> Option<(u32, u32)> {
        self.with_entry(id, |e| Ok((e.width, e.height))).ok()
    }

    /// A view of the texture (for a compute bind group, [`TextureUse::Storage`] textures can be
    /// bound as `texture_storage_2d<rgba8unorm, write>`). `None` for an unknown id. The view
    /// stays valid memory-wise after [`Self::remove`], but using it then is a wgpu validation
    /// error (captured, not a panic, inside [`GpuContext::with_error_scopes`]).
    pub fn view(&self, id: TextureId) -> Option<wgpu::TextureView> {
        self.with_entry(id, |e| Ok(e.view.clone())).ok()
    }

    /// Removes and destroys the texture. Returns whether the id was live.
    pub fn remove(&self, id: TextureId) -> bool {
        if id.registry != self.serial {
            return false;
        }
        let mut inner = self.lock();
        let Some(slot) = inner.slots.get_mut(id.index as usize) else { return false };
        if slot.generation != id.generation {
            return false;
        }
        let Some(entry) = slot.entry.take() else { return false };
        // A slot whose generation would wrap keeps its last generation and is retired (never
        // freed), so an id from 2^32 removals ago cannot match a new texture (ABA).
        if let Some(next) = next_generation(slot.generation) {
            slot.generation = next;
            inner.free.push(id.index);
        }
        inner.bytes -= tex_bytes(entry.width, entry.height);
        inner.live -= 1;
        let emptied = inner.live == 0;
        drop(inner);
        entry.texture.destroy();
        // The cached readback buffer (up to `max_bytes`) is not worth keeping once nothing is
        // left to read (BAD ACTOR R-04).
        if emptied {
            if let Some(buf) = self.staging.lock().unwrap_or_else(PoisonError::into_inner).take() {
                buf.destroy();
            }
        }
        true
    }

    /// Fills a texture from tightly packed RGBA8 rows (`width * height * 4` bytes).
    pub fn write_rgba8(&self, id: TextureId, rgba: &[u8]) -> Result<(), GpuError> {
        self.with_entry(id, |e| {
            let expect = tex_bytes(e.width, e.height);
            if rgba.len() as u64 != expect {
                return Err(GpuError::Readback(format!(
                    "write_rgba8: {} bytes given, {}x{} needs {expect}",
                    rgba.len(),
                    e.width,
                    e.height
                )));
            }
            self.ctx.with_error_scopes(|gpu| {
                gpu.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &e.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    rgba,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(e.width * 4),
                        rows_per_image: Some(e.height),
                    },
                    wgpu::Extent3d { width: e.width, height: e.height, depth_or_array_layers: 1 },
                );
                Ok(())
            })
        })
    }

    /// Creates a [`TextureUse::Sampled`] texture and uploads tightly packed RGBA8 pixels.
    ///
    /// Validates the byte count before allocating on the GPU; removes the texture if upload fails.
    pub fn upload_rgba8(&self, width: u32, height: u32, rgba: &[u8]) -> Result<TextureId, GpuError> {
        let expect = tex_bytes(width, height);
        if rgba.len() as u64 != expect {
            return Err(GpuError::Readback(format!(
                "upload_rgba8: {} bytes given, {width}x{height} needs {expect}",
                rgba.len()
            )));
        }
        let id = self.create(width, height, TextureUse::Sampled)?;
        if let Err(err) = self.write_rgba8(id, rgba) {
            self.remove(id);
            return Err(err);
        }
        Ok(id)
    }

    /// Creates a [`TextureUse::Sampled`] texture from an RGBA8 [`FrameImage`].
    pub fn upload_image(&self, image: &FrameImage) -> Result<TextureId, GpuError> {
        self.upload_rgba8(image.width(), image.height(), image.rgba())
    }

    /// Decodes a PNG byte slice (respecting [`image::MAX_DIM`] / [`image::MAX_PIXELS`]) and
    /// uploads it as a [`TextureUse::Sampled`] texture.
    pub fn upload_png(&self, bytes: &[u8]) -> Result<TextureId, GpuError> {
        let img = FrameImage::from_png(bytes)?;
        self.upload_image(&img)
    }

    /// Updates an existing texture's pixels from `image`, requiring an exact `(width, height)`
    /// match (useful for streaming video frames into a persistent texture without reallocation).
    pub fn write_image(&self, id: TextureId, image: &FrameImage) -> Result<(), GpuError> {
        let Some((w, h)) = self.size(id) else {
            return Err(GpuError::InvalidTarget(format!("unknown or removed texture {id:?}")));
        };
        if w != image.width() || h != image.height() {
            return Err(GpuError::InvalidTarget(format!(
                "write_image: image {}x{} does not match texture {}x{}",
                image.width(),
                image.height(),
                w,
                h
            )));
        }
        self.write_rgba8(id, image.rgba())
    }

    /// Snapshots `(view, width, height)` for a live `TextureId` without retaining the registry lock.
    pub(crate) fn snapshot_view(&self, id: TextureId) -> Result<(wgpu::TextureView, u32, u32), GpuError> {
        self.with_entry(id, |e| Ok((e.view.clone(), e.width, e.height)))
    }

    /// Reads the texture back to the CPU (counted by [`GpuContext::readback_count`]). For tests
    /// and debugging; the draw path never calls it.
    pub fn read_rgba8(&self, id: TextureId) -> Result<FrameImage, GpuError> {
        self.with_entry(id, |e| {
            let unpadded = e.width * 4;
            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let padded = unpadded.div_ceil(align) * align;
            let size = u64::from(padded) * u64::from(e.height);
            self.ctx.note_readback();
            let (rgba, buf) = self.ctx.with_error_scopes(|gpu| {
                let cached = self.staging.lock().unwrap_or_else(PoisonError::into_inner).take();
                let buf = match cached {
                    Some(b) if b.size() == size => b,
                    other => {
                        if let Some(old) = other {
                            old.destroy();
                        }
                        gpu.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("oxiterm-gpu-registry-readback"),
                            size,
                            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                            mapped_at_creation: false,
                        })
                    }
                };
                let mut enc = gpu.create_command_encoder(Some("oxiterm-gpu-registry-readback"));
                enc.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        texture: &e.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: &buf,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(padded),
                            rows_per_image: Some(e.height),
                        },
                    },
                    wgpu::Extent3d { width: e.width, height: e.height, depth_or_array_layers: 1 },
                );
                gpu.submit([enc.finish()]);
                let slice = buf.slice(..);
                let (tx, rx) = std::sync::mpsc::channel();
                slice.map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx.send(r);
                });
                // From here on the buffer is unmapped on every exit path (the error paths then
                // drop it).
                let unmap = UnmapOnDrop(&buf);
                gpu.wait_idle()?;
                rx.recv()
                    .map_err(|er| GpuError::Readback(er.to_string()))?
                    .map_err(|er| GpuError::Readback(er.to_string()))?;
                let mapped =
                    slice.get_mapped_range().map_err(|er| GpuError::Readback(er.to_string()))?;
                let rgba = crate::image::unpad_rows(
                    &mapped,
                    unpadded as usize,
                    padded as usize,
                    e.height as usize,
                );
                drop(mapped);
                drop(unmap);
                Ok((rgba, buf))
            })?;
            // Only a read the error scopes passed puts the buffer back: errors of the copy or
            // the submit (a texture removed mid-read) and an invalid buffer (out of memory) are
            // reported when the scopes pop, after the closure (BAD ACTOR R-02).
            if size <= self.limits.max_bytes {
                *self.staging.lock().unwrap_or_else(PoisonError::into_inner) = Some(buf);
            }
            FrameImage::from_rgba(e.width, e.height, rgba)
        })
    }

    /// What kind of texture `id` is.
    pub fn usage(&self, id: TextureId) -> Option<TextureUse> {
        self.with_entry(id, |e| Ok(e.usage)).ok()
    }
}

/// Unmaps the buffer when dropped, so no exit path leaves it pending-mapped.
struct UnmapOnDrop<'a>(&'a wgpu::Buffer);

impl Drop for UnmapOnDrop<'_> {
    fn drop(&mut self) {
        self.0.unmap();
    }
}

impl Drop for GpuTextureRegistry {
    fn drop(&mut self) {
        let inner = self.inner.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(buf) = self.staging.get_mut().unwrap_or_else(PoisonError::into_inner).take() {
            buf.destroy();
        }
        for slot in &mut inner.slots {
            if let Some(entry) = slot.entry.take() {
                entry.texture.destroy();
            }
        }
    }
}

impl std::fmt::Debug for GpuTextureRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.lock();
        f.debug_struct("GpuTextureRegistry")
            .field("serial", &self.serial)
            .field("live", &inner.live)
            .field("bytes", &inner.bytes)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

/// One texture drawn into a rectangle of the target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextureDraw {
    pub id: TextureId,
    /// Destination `(x, y, width, height)` in target pixels (top-left origin). Must be finite
    /// with positive width and height; the part outside the target is clipped.
    pub dst: [f32; 4],
}

/// Binds a [`oxiterm_renderer::render::display_list::DisplayItem::Legacy`] node to a registered
/// GPU texture so [`crate::GpuSink`] draws the image or video frame in `DisplayList` z-order and
/// under the active [`oxiterm_renderer::render::display_list::DisplayItem::PushClip`] scissor rect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeTexture {
    pub node: NodeId,
    pub id: TextureId,
}

/// Most draws one call accepts (a hostile list cannot allocate unbounded bind groups).
pub const MAX_TEXTURE_DRAWS: usize = 1024;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ImageParams {
    dst: [f32; 4],
    sizes: [f32; 4],
}

/// The textured-quad pipeline (`image.wgsl`) of one target format.
pub(crate) struct ImagePipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

impl ImagePipeline {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("oxiterm-gpu-image-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/image.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("oxiterm-gpu-image-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oxiterm-gpu-image-pl"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oxiterm-gpu-image-pipeline"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(crate::sink::alpha_blend_state()),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline, layout }
    }

    pub(crate) fn pipeline(&self) -> &wgpu::RenderPipeline {
        &self.pipeline
    }

    pub(crate) fn create_draw_bind_group(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        tex_size: [u32; 2],
        dst_xyxy: [f32; 4],
        target_size: [u32; 2],
    ) -> wgpu::BindGroup {
        let params = ImageParams {
            dst: dst_xyxy,
            sizes: [
                target_size[0] as f32,
                target_size[1] as f32,
                tex_size[0] as f32,
                tex_size[1] as f32,
            ],
        };
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oxiterm-gpu-image-params"),
            size: std::mem::size_of::<ImageParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&buf, 0, bytemuck::bytes_of(&params));
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oxiterm-gpu-image-bg"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view),
                },
            ],
        })
    }

    /// Records one pass that draws `draws` over what `view` already holds (`LoadOp::Load`).
    pub(crate) fn draw(
        &self,
        ctx: &Arc<GpuContext>,
        registry: &GpuTextureRegistry,
        draws: &[TextureDraw],
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<(), GpuError> {
        if !Arc::ptr_eq(&registry.ctx, ctx) {
            return Err(GpuError::InvalidTarget(
                "texture registry belongs to a different GpuContext".into(),
            ));
        }
        if draws.len() > MAX_TEXTURE_DRAWS {
            return Err(GpuError::LimitExceeded(format!(
                "{} texture draws (limit {MAX_TEXTURE_DRAWS})",
                draws.len()
            )));
        }
        for d in draws {
            let [x, y, w, h] = d.dst;
            // The far edge and spanned size are checked too: finite halves can sum to infinity (C-04).
            let x1 = x + w;
            let y1 = y + h;
            let finite = [x, y, w, h, x1, y1, x1 - x, y1 - y].iter().all(|v| v.is_finite());
            if !finite
                || w <= 0.0
                || h <= 0.0
            {
                return Err(GpuError::InvalidTarget(format!(
                    "texture draw rectangle {:?} must be finite with positive size",
                    d.dst
                )));
            }
        }
        if draws.is_empty() {
            return Ok(());
        }
        ctx.scoped(|| {
            let device = ctx.device();
            let queue = ctx.queue();
            let mut groups = Vec::with_capacity(draws.len());
            for d in draws {
                let bg = registry.with_entry(d.id, |e| {
                    let [x, y, w, h] = d.dst;
                    Ok(self.create_draw_bind_group(
                        device,
                        queue,
                        &e.view,
                        [e.width, e.height],
                        [x, y, x + w, y + h],
                        [width, height],
                    ))
                })?;
                groups.push(bg);
            }
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("oxiterm-gpu-image-encoder"),
            });
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("oxiterm-gpu-image-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.pipeline);
                for bg in &groups {
                    pass.set_bind_group(0, bg, &[]);
                    pass.draw(0..6, 0..1);
                }
            }
            queue.submit(std::iter::once(encoder.finish()));
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_never_wraps() {
        assert_eq!(next_generation(0), Some(1));
        assert_eq!(next_generation(u32::MAX - 1), Some(u32::MAX));
        assert_eq!(next_generation(u32::MAX), None, "a slot at the last generation is retired");
    }

    fn ctx_or_skip() -> Option<Arc<GpuContext>> {
        match GpuContext::new_negotiated(&crate::GpuContextOptions::default()) {
            Ok(c) => Some(Arc::new(c)),
            Err(GpuError::NoAdapter(m)) => {
                assert!(
                    !matches!(std::env::var("OXI_GPU_REQUIRED").as_deref(), Ok("1" | "true")),
                    "no GPU adapter ({m}) but OXI_GPU_REQUIRED is set"
                );
                eprintln!("SKIP: no GPU adapter ({m})");
                None
            }
            Err(e) => panic!("{e}"),
        }
    }

    /// R-02: the staging buffer went back into the cache inside the closure, before the error
    /// scopes reported the failed copy, so a read that returned `Err` still cached its buffer
    /// (holding the previous texture's pixels; an invalid out-of-memory buffer would have been
    /// reused by every later read of that size). A failed read must leave the cache empty and
    /// never return another texture's pixels.
    #[test]
    fn r02_failed_read_does_not_fill_the_staging_cache() {
        let Some(ctx) = ctx_or_skip() else { return };
        let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
        let a = reg.create(64, 64, TextureUse::Sampled).unwrap();
        let p1: Vec<u8> = (0..64 * 64 * 4).map(|i| (i % 253) as u8 | 1).collect();
        reg.write_rgba8(a, &p1).unwrap();
        assert_eq!(reg.read_rgba8(a).unwrap().rgba(), &p1[..]);
        assert!(reg.staging.lock().unwrap().is_some(), "a clean read caches its buffer");
        let b = reg.create(64, 64, TextureUse::Sampled).unwrap();
        // A texture destroyed under a live id: what `remove` from another thread does mid-read.
        reg.lock().slots[b.index as usize].entry.as_ref().unwrap().texture.destroy();
        let before = ctx.readback_count();
        let r = reg.read_rgba8(b);
        assert!(r.is_err(), "a read of a destroyed texture succeeded: {:?}", r.map(|_| ()));
        assert_eq!(ctx.readback_count(), before + 1, "a failed read is still counted once");
        assert!(reg.staging.lock().unwrap().is_none(), "a failed read cached its buffer");
        // The registry keeps working.
        assert_eq!(reg.read_rgba8(a).unwrap().rgba(), &p1[..]);
    }

    /// R-04: the cached staging buffer outlived every texture (up to `max_bytes` of host-visible
    /// memory held by an empty registry until it was dropped). Removing the last texture frees it.
    #[test]
    fn r04_removing_the_last_texture_frees_the_staging_buffer() {
        let Some(ctx) = ctx_or_skip() else { return };
        let reg = GpuTextureRegistry::new(Arc::clone(&ctx));
        let a = reg.create(32, 32, TextureUse::Sampled).unwrap();
        let b = reg.create(16, 16, TextureUse::Sampled).unwrap();
        reg.read_rgba8(a).unwrap();
        assert!(reg.remove(a));
        assert!(reg.staging.lock().unwrap().is_some(), "kept while a texture is left");
        assert!(reg.remove(b));
        assert!(reg.staging.lock().unwrap().is_none(), "an empty registry holds no staging");
    }
}
