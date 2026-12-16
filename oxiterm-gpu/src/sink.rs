//! Headless `wgpu` `DisplayList` sink (`OxiUI` Phase 5.2 + Stage 5.6).
//!
//! Renders [`DisplayItem::Fill`], [`DisplayItem::Border`] (single, rounded, double, radius ring,
//! and glyph fallback), [`DisplayItem::Text`] (both default monospace runs and shaped proportional
//! runs with clusters/ligatures/bold/italic/underline), [`DisplayItem::Path`] (tessellated via
//! `lyon_tessellation` with tiled 4x4 SSAA resolve + premultiplied alpha composite),
//! [`DisplayItem::CellGrid`], [`DisplayItem::Legacy`] (when bound via [`NodeTexture`]), and
//! [`DisplayItem::PushClip`]/[`DisplayItem::PopClip`] using GLES 3.0 / WebGL2-compatible
//! vertex + fragment pipelines (no storage buffers; compute lives in the shared context).
//!
//! Glyphs whose scaled pixel size exceeds [`crate::atlas::MAX_GLYPH_PX`] (512 px) are skipped and
//! counted in [`FrameStats::dropped_oversized_glyphs`] (documented accepted limit, 5.2 B-09,
//! matching `oxiterm-fb`).

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use oxiterm_proto::dom::NodeId;
use oxiterm_proto::style::{AnsiColor, BorderChars};
use oxiterm_renderer::font::{CELL_H_PX, CELL_W_PX};
use oxiterm_renderer::render::display_list::{
    DisplayItem, DisplayList, Glyph, GridCell, Modifiers, PathCmd, PointF, RectF, ShapedRun,
    FACE_MONO, FACE_SANS,
};
use oxiterm_renderer::render::unicode::UnicodeWidthCache;

use crate::atlas::{self, AtlasEntry, AtlasLookup, GlyphAtlas, MAX_CLUSTER_CHARS, SUBPIXEL_STEPS};
use crate::color::{self, Rgb, DEFAULT_BG};
use crate::context::{GpuContext, GpuError};
use crate::image::{self, FrameImage};
use crate::path::{
    self, PathSkip, PathTessellator, PathVertex, MAX_PATH_INDICES_PER_ITEM,
    MAX_PATH_INDICES_PER_PASS, MAX_PATH_VERTICES_PER_PASS,
};
use crate::texture::{
    GpuTextureRegistry, ImagePipeline, NodeTexture, TextureDraw, MAX_TEXTURE_DRAWS,
};

/// Target format for headless rendering. Straight sRGB byte values (`Rgba8Unorm`, not `*Srgb`) so
/// alpha blending matches `oxiterm-fb` and `Canvas2D` (`fg * a + bg * (1 - a)` in sRGB space).
pub const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn clamp_scale(scale: f64) -> f64 {
    if scale.is_finite() {
        scale.clamp(0.25, 16.0)
    } else {
        1.0
    }
}

/// Cell size `(cw, ch)` in surface pixels at pixel `scale` (clamped like [`GpuSink::new`]). Pure, so
/// a window client can derive its grid and pointer mapping without a GPU.
pub fn cell_px_for_scale(scale: f64) -> (f64, f64) {
    let scale = clamp_scale(scale);
    // Match oxiterm-fb's decimal rounding of CELL_W_PX (9.6) and CELL_H_PX (20.0).
    (
        (f64::from(CELL_W_PX) * 1e4).round() / 1e4 * scale,
        (f64::from(CELL_H_PX) * 1e4).round() / 1e4 * scale,
    )
}

/// Default text size (px at scale 1) of the cell-wise font.
const CELL_FONT_PX: f32 = 16.0;
/// Coordinate clamp margin in surface pixels (matches `oxiterm-fb`, prevents float/int overflow).
const LIM: f64 = 1.0e5;
/// Soft upper bound on instances queued into a single pass (8K x 48 B = 384 KiB per buffer).
/// Always further clamped to `device.limits().max_buffer_size / stride`. Keeping each chunk to
/// 384 KiB keeps normal UI frames (hundreds of instances) in one pass while bounding peak GPU
/// vertex, staging, and software-rasterizer binning memory on multi-million-item hostile frames.
const MAX_INSTANCES_PER_PASS: usize = 8_192;
/// Minimum instance / batch buffer capacity retained when shrinking after a spike.
const MIN_RETAINED_CAP: usize = 1024;
/// Number of consecutive low-usage frames (< 1/4 capacity) before shrinking oversized buffers.
const SHRINK_AFTER_LOW_FRAMES: u32 = 4;
/// Subpixel supersampling multiplier per axis for `DisplayItem::Path` scratch tiles (`4x4` grid).
const PATH_SSAA: u32 = 4;
/// Maximum logical destination width/height per `Path` scratch tile (`256 * 4 = 1024` px).
const PATH_MAX_TILE_PX: u32 = 256;
/// Upper bound on SSAA path tiles rasterized per frame before falling back to direct 1x draws.
const MAX_SSAA_TILES_PER_FRAME: usize = 64;

fn fin(v: &[f32]) -> bool {
    v.iter().all(|x| x.is_finite())
}

fn mono_glyphs_non_overlapping(glyphs: &[Glyph]) -> bool {
    let mut prev: Option<(f32, f32)> = None;
    for g in glyphs {
        if !fin(&[g.x, g.y, g.advance]) || g.advance <= 0.0 {
            return false;
        }
        if let Some((py, px_end)) = prev {
            if g.y < py || (g.y.to_bits() == py.to_bits() && g.x < px_end) {
                return false;
            }
        }
        prev = Some((g.y, g.x + g.advance));
    }
    true
}

fn lim(v: f64) -> f64 {
    v.clamp(-LIM, LIM)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlobalsUniform {
    viewport: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PathTileUniform {
    origin_size: [f32; 4],
    params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SdfInstance {
    rect: [f32; 4],
    color: [f32; 4],
    params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlyphInstance {
    pos_size: [f32; 4],
    uv_rect: [f32; 4],
    color: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BatchKind {
    Sdf,
    Glyph,
    Path,
    Image,
}

#[derive(Debug, Clone)]
struct DrawBatch {
    kind: BatchKind,
    scissor: [u32; 4],
    bounds: [u32; 4],
    range: Range<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct IRect {
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
}

impl IRect {
    fn intersect(self, other: IRect) -> IRect {
        let out = IRect {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        };
        if out.x1 < out.x0 || out.y1 < out.y0 {
            IRect { x0: out.x0, y0: out.y0, x1: out.x0, y1: out.y0 }
        } else {
            out
        }
    }

    fn to_scissor(self, surface_w: u32, surface_h: u32) -> Option<[u32; 4]> {
        let clamped = self.intersect(IRect {
            x0: 0,
            y0: 0,
            x1: i64::from(surface_w),
            y1: i64::from(surface_h),
        });
        if clamped.x1 <= clamped.x0 || clamped.y1 <= clamped.y0 {
            None
        } else {
            Some([
                clamped.x0 as u32,
                clamped.y0 as u32,
                (clamped.x1 - clamped.x0) as u32,
                (clamped.y1 - clamped.y0) as u32,
            ])
        }
    }
}

/// Per-frame target state threaded through `DisplayList` traversal.
struct FrameTarget<'a> {
    view: &'a wgpu::TextureView,
    width: u32,
    height: u32,
    clips: Vec<IRect>,
    cleared: bool,
}

impl FrameTarget<'_> {
    fn clip(&self) -> IRect {
        *self.clips.last().expect("clip stack is never empty")
    }

    fn push_clip(&mut self, rect: IRect) {
        let next = self.clip().intersect(rect);
        self.clips.push(next);
    }

    fn scissor(&self) -> Option<[u32; 4]> {
        self.clip().to_scissor(self.width, self.height)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BorderStyle {
    Single,
    Rounded,
    Double,
    Glyphs,
}

fn border_style(chars: &BorderChars, width: f32, height: f32) -> BorderStyle {
    if width < 2.0 || height < 2.0 {
        return BorderStyle::Glyphs;
    }
    if [chars.top, chars.bot, chars.left, chars.right].contains(&' ') {
        return BorderStyle::Glyphs;
    }
    match chars.top_left {
        '╭' => BorderStyle::Rounded,
        '╔' => BorderStyle::Double,
        '┌' => BorderStyle::Single,
        _ => BorderStyle::Glyphs,
    }
}

/// Reusable offscreen render target + staging readback buffer for a fixed pixel size.
struct OffscreenTarget {
    width: u32,
    height: u32,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: wgpu::Buffer,
    padded_bytes_per_row: u32,
}

impl OffscreenTarget {
    fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Result<Self, GpuError> {
        let max_dim = device.limits().max_texture_dimension_2d.min(image::MAX_DIM);
        if width == 0
            || height == 0
            || width > max_dim
            || height > max_dim
            || !image::size_ok(width, height)
        {
            return Err(GpuError::InvalidSurfaceSize { width, height, max_dim });
        }

        let unpadded = width
            .checked_mul(4)
            .ok_or(GpuError::InvalidSurfaceSize { width, height, max_dim })?;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bytes_per_row = unpadded.div_ceil(align) * align;
        let readback_size = u64::from(padded_bytes_per_row) * u64::from(height);
        if readback_size > device.limits().max_buffer_size {
            return Err(GpuError::InvalidSurfaceSize { width, height, max_dim });
        }

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("oxiterm-gpu-offscreen-target"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oxiterm-gpu-readback"),
            size: readback_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        Ok(Self { width, height, texture, view, readback, padded_bytes_per_row })
    }
}

/// Reusable tiled 4x4 supersampled offscreen target for anti-aliased `Path` rendering.
struct PathScratchTarget {
    width: u32,
    height: u32,
    resolve_texture: wgpu::Texture,
    resolve_view: wgpu::TextureView,
    composite_bg: wgpu::BindGroup,
}

impl PathScratchTarget {
    fn new(
        device: &wgpu::Device,
        composite_bgl: &wgpu::BindGroupLayout,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Self {
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let resolve_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("oxiterm-gpu-path-ssaa"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let resolve_view = resolve_texture.create_view(&wgpu::TextureViewDescriptor::default());

        let composite_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oxiterm-gpu-path-composite-bg"),
            layout: composite_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&resolve_view),
            }],
        });

        Self { width, height, resolve_texture, resolve_view, composite_bg }
    }

    fn destroy(self) {
        self.resolve_texture.destroy();
    }
}

/// Statistics from the most recent frame rendered by [`GpuSink`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub sdf_instances: usize,
    pub glyph_instances: usize,
    pub path_vertices: usize,
    pub path_indices: usize,
    pub image_draws: usize,
    pub draw_batches: usize,
    pub passes: usize,
    /// Number of glyphs/runs dropped because their scaled pixel size exceeded [`crate::atlas::MAX_GLYPH_PX`] (512 px).
    pub dropped_oversized_glyphs: usize,
    /// Number of `Path` items dropped because they exceeded [`crate::path::MAX_PATH_CMDS`] or tessellation limits.
    pub dropped_oversized_paths: usize,
}

type NodeTextureMap = HashMap<NodeId, (wgpu::TextureView, u32, u32)>;

/// Headless GPU `DisplayList` sink backed by `wgpu`.
///
/// Shares a [`GpuContext`] (`Arc<GpuContext>`) rather than owning the device privately, so other
/// GPU subsystems (`OxiScript` kernels, 3D rendering, window surfaces) can share the same device.
pub struct GpuSink {
    ctx: Arc<GpuContext>,
    scale: f64,
    format: wgpu::TextureFormat,
    cw: f64,
    ch: f64,
    init_error: Option<GpuError>,

    sdf_pipeline: wgpu::RenderPipeline,
    glyph_pipeline: wgpu::RenderPipeline,
    path_pipeline: wgpu::RenderPipeline,
    path_tile_bgl: wgpu::BindGroupLayout,
    path_tile_stride: usize,
    path_tile_max_dim: u32,
    path_tile_buf: Option<(wgpu::Buffer, usize, wgpu::BindGroup)>,
    composite_pipeline: wgpu::RenderPipeline,
    composite_bgl: wgpu::BindGroupLayout,
    image_pipeline: ImagePipeline,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    atlas_bind_group_layout: wgpu::BindGroupLayout,
    atlas: GlyphAtlas,
    tessellator: PathTessellator,

    max_sdf_per_pass: usize,
    max_glyph_per_pass: usize,
    max_path_vertices_per_pass: usize,
    max_path_indices_per_pass: usize,
    sdf_buf: Option<(wgpu::Buffer, usize)>,
    glyph_buf: Option<(wgpu::Buffer, usize)>,
    path_vbuf: Option<(wgpu::Buffer, usize)>,
    path_ibuf: Option<(wgpu::Buffer, usize)>,
    offscreen: Option<OffscreenTarget>,
    path_msaa: Option<PathScratchTarget>,

    sdf_instances: Vec<SdfInstance>,
    glyph_instances: Vec<GlyphInstance>,
    path_vertices: Vec<PathVertex>,
    path_indices: Vec<u32>,
    image_groups: Vec<wgpu::BindGroup>,
    batches: Vec<DrawBatch>,
    frame_peak_sdf: usize,
    frame_peak_glyph: usize,
    frame_peak_path_verts: usize,
    frame_peak_path_idx: usize,
    frame_peak_batches: usize,
    sdf_low_frames: u32,
    glyph_low_frames: u32,
    path_low_frames: u32,
    /// Frame-wide wall-clock budget for path tessellation (BA-56-02).
    path_frame_deadline: std::time::Instant,
    batches_low_frames: u32,
    last_stats: FrameStats,
}

type TileSlot = ([u32; 4], u32);
type PathRunPlan = (usize, Vec<TileSlot>);

struct SinkPipelines {
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    atlas_bind_group_layout: wgpu::BindGroupLayout,
    path_tile_bgl: wgpu::BindGroupLayout,
    sdf_pipeline: wgpu::RenderPipeline,
    glyph_pipeline: wgpu::RenderPipeline,
    path_pipeline: wgpu::RenderPipeline,
    composite_bgl: wgpu::BindGroupLayout,
    composite_pipeline: wgpu::RenderPipeline,
    image_pipeline: ImagePipeline,
    atlas: GlyphAtlas,
}

fn build_sink_pipelines(device: &wgpu::Device, format: wgpu::TextureFormat) -> SinkPipelines {
    let (globals_buffer, globals_bgl, globals_bind_group) = create_globals_resources(device);
    let atlas_bind_group_layout = create_atlas_bind_group_layout(device);
    let path_tile_bgl = create_path_tile_bgl(device);
    let sdf_pipeline = create_sdf_pipeline(device, &globals_bgl, format);
    let glyph_pipeline =
        create_glyph_pipeline(device, &globals_bgl, &atlas_bind_group_layout, format);
    let path_pipeline = create_path_pipeline(device, &path_tile_bgl, format);
    let (composite_bgl, composite_pipeline) =
        create_composite_pipeline(device, &path_tile_bgl, format);
    let image_pipeline = ImagePipeline::new(device, format);
    let atlas = GlyphAtlas::new(device, &atlas_bind_group_layout);
    SinkPipelines {
        globals_buffer,
        globals_bind_group,
        atlas_bind_group_layout,
        path_tile_bgl,
        sdf_pipeline,
        glyph_pipeline,
        path_pipeline,
        composite_bgl,
        composite_pipeline,
        image_pipeline,
        atlas,
    }
}

impl GpuSink {
    /// Creates a new [`GpuSink`] on the shared `ctx` at pixel `scale` (clamped to `0.25..=16.0`).
    ///
    /// Never panics even if the underlying `wgpu::Device` has been lost or destroyed; any device
    /// initialization failure is captured and returned cleanly from subsequent render calls.
    /// Prefer [`Self::try_new`] when you want construction-time error reporting.
    pub fn new(ctx: Arc<GpuContext>, scale: f64) -> Self {
        Self::new_with_format(ctx, scale, TARGET_FORMAT)
    }

    /// Like [`Self::new`] but the pipelines target `format`, so [`Self::render_into_view`] works on
    /// a window swapchain view. Supported: `Rgba8Unorm` (default) and `Bgra8Unorm`, the usual
    /// swapchain formats. The shaders write straight sRGB bytes, so an `*Srgb` format would
    /// encode them twice and is refused (`InvalidTarget` on the first render call).
    pub fn new_with_format(ctx: Arc<GpuContext>, scale: f64, format: wgpu::TextureFormat) -> Self {
        let bad_format = !matches!(
            format,
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
        );
        let format = if bad_format { TARGET_FORMAT } else { format };
        let scale = clamp_scale(scale);
        let (cw, ch) = cell_px_for_scale(scale);

        let device = ctx.device();
        let max_buf = device.limits().max_buffer_size;
        let max_sdf_per_pass = ((max_buf / std::mem::size_of::<SdfInstance>() as u64) as usize)
            .clamp(1, MAX_INSTANCES_PER_PASS);
        let max_glyph_per_pass = ((max_buf / std::mem::size_of::<GlyphInstance>() as u64) as usize)
            .clamp(1, MAX_INSTANCES_PER_PASS);
        let max_path_vertices_per_pass =
            ((max_buf / std::mem::size_of::<PathVertex>() as u64) as usize)
                .clamp(1, MAX_PATH_VERTICES_PER_PASS);
        let max_path_indices_per_pass = ((max_buf / std::mem::size_of::<u32>() as u64) as usize)
            .clamp(1, MAX_PATH_INDICES_PER_PASS);

        let align = device.limits().min_uniform_buffer_offset_alignment.max(1) as usize;
        let path_tile_stride = std::mem::size_of::<PathTileUniform>().next_multiple_of(align);
        let path_tile_max_dim =
            (device.limits().max_texture_dimension_2d / PATH_SSAA).clamp(1, PATH_MAX_TILE_PX);

        let (res, init_error) = ctx.capture_error_scopes(|| build_sink_pipelines(device, format));

        let init_error = init_error.or_else(|| {
            bad_format.then(|| {
                GpuError::InvalidTarget(
                    "pipeline format must be Rgba8Unorm or Bgra8Unorm (shaders write sRGB bytes)".into(),
                )
            })
        });
        Self {
            ctx,
            scale,
            format,
            cw,
            ch,
            init_error,
            sdf_pipeline: res.sdf_pipeline,
            glyph_pipeline: res.glyph_pipeline,
            path_pipeline: res.path_pipeline,
            path_tile_bgl: res.path_tile_bgl,
            path_tile_stride,
            path_tile_max_dim,
            path_tile_buf: None,
            composite_pipeline: res.composite_pipeline,
            composite_bgl: res.composite_bgl,
            image_pipeline: res.image_pipeline,
            globals_buffer: res.globals_buffer,
            globals_bind_group: res.globals_bind_group,
            atlas_bind_group_layout: res.atlas_bind_group_layout,
            atlas: res.atlas,
            tessellator: PathTessellator::new(),
            max_sdf_per_pass,
            max_glyph_per_pass,
            max_path_vertices_per_pass,
            max_path_indices_per_pass,
            sdf_buf: None,
            glyph_buf: None,
            path_vbuf: None,
            path_ibuf: None,
            offscreen: None,
            path_msaa: None,
            sdf_instances: Vec::new(),
            glyph_instances: Vec::new(),
            path_vertices: Vec::new(),
            path_indices: Vec::new(),
            image_groups: Vec::new(),
            batches: Vec::new(),
            frame_peak_sdf: 0,
            frame_peak_glyph: 0,
            frame_peak_path_verts: 0,
            frame_peak_path_idx: 0,
            frame_peak_batches: 0,
            sdf_low_frames: 0,
            glyph_low_frames: 0,
            path_low_frames: 0,
            path_frame_deadline: std::time::Instant::now(),
            batches_low_frames: 0,
            last_stats: FrameStats::default(),
        }
    }

    /// Fallible constructor equivalent to [`Self::new`], returning `Err(GpuError::DeviceLost(_))`
    /// or another [`GpuError`] immediately if the shared device is lost or pipeline creation fails.
    pub fn try_new(ctx: Arc<GpuContext>, scale: f64) -> Result<Self, GpuError> {
        Self::try_new_with_format(ctx, scale, TARGET_FORMAT)
    }

    /// Fallible [`Self::new_with_format`].
    pub fn try_new_with_format(
        ctx: Arc<GpuContext>,
        scale: f64,
        format: wgpu::TextureFormat,
    ) -> Result<Self, GpuError> {
        ctx.check_device_lost()?;
        let sink = Self::new_with_format(ctx, scale, format);
        if let Some(err) = sink.init_error {
            return Err(err);
        }
        Ok(sink)
    }

    /// Returns the shared [`GpuContext`].
    pub fn context(&self) -> &Arc<GpuContext> {
        &self.ctx
    }

    /// The colour format the pipelines render to.
    pub fn target_format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// Pixel scale factor.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// Cell dimensions in surface pixels `(cw, ch)`.
    pub fn cell_px(&self) -> (f64, f64) {
        (self.cw, self.ch)
    }

    /// Pixel size of a `cols` x `rows` cell viewport (rounded up, matching `oxiterm-fb`).
    pub fn pixel_size(&self, cols: u32, rows: u32) -> (u32, u32) {
        let up = |v: f64| ((v * 1e6).round() / 1e6).ceil() as u32;
        (up(f64::from(cols) * self.cw), up(f64::from(rows) * self.ch))
    }

    /// Read-only access to the glyph atlas (metrics, tests).
    pub fn atlas(&self) -> &GlyphAtlas {
        &self.atlas
    }

    /// Clears the glyph atlas (useful for cold-cache benchmarks and tests).
    pub fn clear_atlas(&mut self) {
        if self.ctx.is_device_lost() || self.init_error.is_some() {
            return;
        }
        let ctx = Arc::clone(&self.ctx);
        let ((), err) = ctx.capture_error_scopes(|| {
            self.atlas.reset(ctx.device(), &self.atlas_bind_group_layout);
        });
        if let Some(err) = err {
            if matches!(err, GpuError::DeviceLost(_)) {
                self.init_error = Some(err);
            }
        }
    }

    /// Statistics recorded for the last rendered frame.
    pub fn last_stats(&self) -> FrameStats {
        self.last_stats
    }

    fn check_ready(&self) -> Result<(), GpuError> {
        self.ctx.check_device_lost()?;
        if let Some(err) = &self.init_error {
            return Err(err.clone());
        }
        Ok(())
    }

    /// Renders `list` at `cols` x `rows` cells into a read-back RGBA8 [`FrameImage`].
    pub fn render_cells(
        &mut self,
        list: &DisplayList,
        cols: u32,
        rows: u32,
    ) -> Result<FrameImage, GpuError> {
        let (w, h) = self.pixel_size(cols, rows);
        self.render(list, w, h)
    }

    /// Renders `list` into a `width` x `height` pixel RGBA8 [`FrameImage`] (headless readback).
    pub fn render(
        &mut self,
        list: &DisplayList,
        width: u32,
        height: u32,
    ) -> Result<FrameImage, GpuError> {
        self.check_ready()?;
        self.ensure_offscreen(width, height)?;
        let target = self.offscreen.take().expect("offscreen target just ensured");
        let render_res = self.render_into_view(list, &target.view, width, height);
        if let Err(err) = render_res {
            self.offscreen = Some(target);
            return Err(err);
        }

        let readback_res = self.readback_target(&target);
        self.offscreen = Some(target);
        readback_res
    }

    /// Renders `list` directly into a caller-provided `Rgba8Unorm` / `Bgra8Unorm` texture view
    /// (e.g. for window swapchains or offscreen composition without CPU readback).
    pub fn render_into_view(
        &mut self,
        list: &DisplayList,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<(), GpuError> {
        self.render_into_view_internal(list, None, view, width, height)
    }

    /// Renders `list` at `cols` x `rows` cells with [`NodeTexture`] bindings for
    /// [`DisplayItem::Legacy`] nodes, returning a read-back RGBA8 [`FrameImage`].
    ///
    /// Bound images and video frames are drawn at their exact `DisplayList` z-order position and
    /// clipped by the active [`DisplayItem::PushClip`] / [`DisplayItem::PopClip`] scissor stack,
    /// so higher `z-index` windows emitted later in the list occlude media cleanly.
    pub fn render_cells_with_node_textures(
        &mut self,
        list: &DisplayList,
        registry: &GpuTextureRegistry,
        bindings: &[NodeTexture],
        cols: u32,
        rows: u32,
    ) -> Result<FrameImage, GpuError> {
        let (w, h) = self.pixel_size(cols, rows);
        self.render_with_node_textures(list, registry, bindings, w, h)
    }

    /// Renders `list` into a `width` x `height` pixel RGBA8 [`FrameImage`], resolving
    /// [`DisplayItem::Legacy`] nodes against `bindings` in `registry`.
    pub fn render_with_node_textures(
        &mut self,
        list: &DisplayList,
        registry: &GpuTextureRegistry,
        bindings: &[NodeTexture],
        width: u32,
        height: u32,
    ) -> Result<FrameImage, GpuError> {
        self.check_ready()?;
        let resolved = self.resolve_node_textures(registry, bindings)?;
        self.ensure_offscreen(width, height)?;
        let target = self.offscreen.take().expect("offscreen target just ensured");
        let render_res =
            self.render_into_view_internal(list, Some(&resolved), &target.view, width, height);
        if let Err(err) = render_res {
            self.offscreen = Some(target);
            return Err(err);
        }

        let readback_res = self.readback_target(&target);
        self.offscreen = Some(target);
        readback_res
    }

    /// Renders `list` with [`NodeTexture`] bindings directly into a caller-provided texture view.
    pub fn render_into_view_with_node_textures(
        &mut self,
        list: &DisplayList,
        registry: &GpuTextureRegistry,
        bindings: &[NodeTexture],
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<(), GpuError> {
        self.check_ready()?;
        let resolved = self.resolve_node_textures(registry, bindings)?;
        self.render_into_view_internal(list, Some(&resolved), view, width, height)
    }

    fn resolve_node_textures(
        &self,
        registry: &GpuTextureRegistry,
        bindings: &[NodeTexture],
    ) -> Result<NodeTextureMap, GpuError> {
        if !Arc::ptr_eq(registry.context(), &self.ctx) {
            return Err(GpuError::InvalidTarget(
                "texture registry belongs to a different GpuContext".into(),
            ));
        }
        if bindings.len() > MAX_TEXTURE_DRAWS {
            return Err(GpuError::LimitExceeded(format!(
                "{} node texture bindings (limit {MAX_TEXTURE_DRAWS})",
                bindings.len()
            )));
        }
        let mut map = HashMap::with_capacity(bindings.len());
        for b in bindings {
            let (view, tw, th) = registry.snapshot_view(b.id)?;
            map.insert(b.node, (view, tw, th));
        }
        Ok(map)
    }

    fn render_into_view_internal(
        &mut self,
        list: &DisplayList,
        node_textures: Option<&NodeTextureMap>,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<(), GpuError> {
        self.check_ready()?;

        let max_dim = self.ctx.device().limits().max_texture_dimension_2d.min(image::MAX_DIM);
        if width == 0
            || height == 0
            || width > max_dim
            || height > max_dim
            || !image::size_ok(width, height)
        {
            return Err(GpuError::InvalidSurfaceSize { width, height, max_dim });
        }

        validate_target_view(view, width, height, self.format)?;

        let ctx = Arc::clone(&self.ctx);
        ctx.scoped(|| {
            let globals = GlobalsUniform { viewport: [width as f32, height as f32, 0.0, 0.0] };
            self.ctx
                .queue()
                .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

            self.sdf_instances.clear();
            self.glyph_instances.clear();
            self.path_vertices.clear();
            self.path_indices.clear();
            self.image_groups.clear();
            self.batches.clear();
            self.frame_peak_sdf = 0;
            self.frame_peak_glyph = 0;
            self.frame_peak_path_verts = 0;
            self.frame_peak_path_idx = 0;
            self.frame_peak_batches = 0;
            self.last_stats = FrameStats::default();
            self.path_frame_deadline = std::time::Instant::now() + path::PATH_FRAME_BUDGET;
            let dropped_before = self.atlas.dropped_oversized_glyphs();

            let mut frame = FrameTarget {
                view,
                width,
                height,
                clips: vec![IRect { x0: 0, y0: 0, x1: i64::from(width), y1: i64::from(height) }],
                cleared: false,
            };

            self.paint_items(list, node_textures, &mut frame);

            // Always execute at least one pass so the background clear happens even for empty lists.
            self.flush_pass(frame.view, frame.width, frame.height, !frame.cleared, false);
            self.last_stats.dropped_oversized_glyphs =
                (self.atlas.dropped_oversized_glyphs().saturating_sub(dropped_before)) as usize;
            self.maybe_shrink_buffers();
            Ok(())
        })
    }

    /// Draws registered textures over what `view` already holds, in order, after
    /// [`Self::render_into_view`] (or any other pass into the same view). This is the image
    /// pipeline: each texture is copied (nearest neighbour when scaled, alpha blended) into its
    /// destination rectangle on the GPU, so a texture written by a compute kernel reaches the
    /// frame without any CPU readback. `registry` must live on this sink's context.
    pub fn draw_textures(
        &mut self,
        registry: &GpuTextureRegistry,
        draws: &[TextureDraw],
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<(), GpuError> {
        self.check_ready()?;
        let max_dim = self.ctx.device().limits().max_texture_dimension_2d.min(image::MAX_DIM);
        if width == 0
            || height == 0
            || width > max_dim
            || height > max_dim
            || !image::size_ok(width, height)
        {
            return Err(GpuError::InvalidSurfaceSize { width, height, max_dim });
        }
        validate_target_view(view, width, height, self.format)?;
        self.image_pipeline.draw(&self.ctx, registry, draws, view, width, height)
    }

    /// [`Self::render`] plus `draws` on top, into a read-back [`FrameImage`]. The only readback
    /// is the final frame; the textures are never copied to the CPU.
    pub fn render_with_textures(
        &mut self,
        list: &DisplayList,
        registry: &GpuTextureRegistry,
        draws: &[TextureDraw],
        width: u32,
        height: u32,
    ) -> Result<FrameImage, GpuError> {
        self.check_ready()?;
        self.ensure_offscreen(width, height)?;
        let target = self.offscreen.take().expect("offscreen target just ensured");
        let res = self
            .render_into_view(list, &target.view, width, height)
            .and_then(|()| self.draw_textures(registry, draws, &target.view, width, height));
        let out = match res {
            Ok(()) => self.readback_target(&target),
            Err(e) => Err(e),
        };
        self.offscreen = Some(target);
        out
    }

    fn ensure_offscreen(&mut self, width: u32, height: u32) -> Result<(), GpuError> {
        if let Some(target) = &self.offscreen {
            if target.width == width && target.height == height {
                return Ok(());
            }
        }
        let ctx = Arc::clone(&self.ctx);
        let target = ctx.scoped(|| OffscreenTarget::new(ctx.device(), width, height, self.format))?;
        if let Some(old) = self.offscreen.replace(target) {
            old.texture.destroy();
            old.readback.destroy();
        }
        Ok(())
    }

    fn readback_target(&self, target: &OffscreenTarget) -> Result<FrameImage, GpuError> {
        self.ctx.note_readback();
        self.ctx.scoped(|| {
            let device = self.ctx.device();
            let queue = self.ctx.queue();

            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("oxiterm-gpu-readback-encoder"),
            });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &target.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &target.readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(target.padded_bytes_per_row),
                        rows_per_image: Some(target.height),
                    },
                },
                wgpu::Extent3d {
                    width: target.width,
                    height: target.height,
                    depth_or_array_layers: 1,
                },
            );
            let sub_idx = queue.submit(std::iter::once(encoder.finish()));

            let slice = target.readback.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            // Ensure `unmap()` is always called on every exit path (including poll/recv/map errors)
            // so the staging buffer is never left pending-mapped.
            let unmap_guard = BufferUnmapGuard(&target.readback);

            device
                .poll(wgpu::PollType::Wait { submission_index: Some(sub_idx), timeout: None })
                .map_err(|e| GpuError::Readback(e.to_string()))?;
            rx.recv()
                .map_err(|e| GpuError::Readback(e.to_string()))?
                .map_err(|e| GpuError::Readback(e.to_string()))?;

            let mapped = slice
                .get_mapped_range()
                .map_err(|e| GpuError::Readback(e.to_string()))?;
            let mut rgba = crate::image::unpad_rows(
                &mapped,
                (target.width as usize) * 4,
                target.padded_bytes_per_row as usize,
                target.height as usize,
            );
            drop(mapped);
            drop(unmap_guard);
            if self.format == wgpu::TextureFormat::Bgra8Unorm {
                for px in rgba.as_chunks_mut::<4>().0 {
                    px.swap(0, 2);
                }
            }

            FrameImage::from_rgba(target.width, target.height, rgba)
        })
    }

    fn ensure_path_target(&mut self, width: u32, height: u32) {
        if let Some(target) = &self.path_msaa {
            if target.width == width && target.height == height {
                return;
            }
        }
        let target = PathScratchTarget::new(
            self.ctx.device(),
            &self.composite_bgl,
            width,
            height,
            self.format,
        );
        if let Some(old) = self.path_msaa.replace(target) {
            old.destroy();
        }
    }

    fn ensure_path_tile_buf(&mut self, slots: usize) {
        if let Some((_, cap, _)) = &self.path_tile_buf {
            if *cap >= slots {
                return;
            }
        }
        let device = self.ctx.device();
        let stride = self.path_tile_stride;
        let max_cap = ((device.limits().max_buffer_size / stride as u64) as usize).max(1);
        let cap = slots.next_power_of_two().max(16).min(max_cap);
        let size = (cap * stride) as u64;
        if let Some((old, _, _)) = self.path_tile_buf.take() {
            old.destroy();
        }
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oxiterm-gpu-path-tiles"),
            size,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_size =
            NonZeroU64::new(std::mem::size_of::<PathTileUniform>() as u64).expect("non-zero");
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oxiterm-gpu-path-tiles-bg"),
            layout: &self.path_tile_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buf,
                    offset: 0,
                    size: Some(uniform_size),
                }),
            }],
        });
        self.path_tile_buf = Some((buf, cap, bg));
    }

    #[allow(clippy::too_many_lines)]
    fn flush_pass(
        &mut self,
        view: &wgpu::TextureView,
        width: u32,
        height: u32,
        clear: bool,
        wait_to_reclaim: bool,
    ) {
        let ctx = Arc::clone(&self.ctx);
        let device = ctx.device();
        let queue = ctx.queue();

        self.frame_peak_sdf = self.frame_peak_sdf.max(self.sdf_instances.len());
        self.frame_peak_glyph = self.frame_peak_glyph.max(self.glyph_instances.len());
        self.frame_peak_path_verts = self.frame_peak_path_verts.max(self.path_vertices.len());
        self.frame_peak_path_idx = self.frame_peak_path_idx.max(self.path_indices.len());
        self.frame_peak_batches = self.frame_peak_batches.max(self.batches.len());

        if !self.sdf_instances.is_empty() {
            ensure_gpu_buffer(
                device,
                &mut self.sdf_buf,
                self.sdf_instances.len(),
                std::mem::size_of::<SdfInstance>(),
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                "oxiterm-gpu-sdf-instances",
            );
            let (buf, _) = self.sdf_buf.as_ref().expect("sdf buffer ensured");
            queue.write_buffer(buf, 0, bytemuck::cast_slice(&self.sdf_instances));
        }

        if !self.glyph_instances.is_empty() {
            ensure_gpu_buffer(
                device,
                &mut self.glyph_buf,
                self.glyph_instances.len(),
                std::mem::size_of::<GlyphInstance>(),
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                "oxiterm-gpu-glyph-instances",
            );
            let (buf, _) = self.glyph_buf.as_ref().expect("glyph buffer ensured");
            queue.write_buffer(buf, 0, bytemuck::cast_slice(&self.glyph_instances));
        }

        if !self.path_vertices.is_empty() && !self.path_indices.is_empty() {
            ensure_gpu_buffer(
                device,
                &mut self.path_vbuf,
                self.path_vertices.len(),
                std::mem::size_of::<PathVertex>(),
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                "oxiterm-gpu-path-vertices",
            );
            let (vbuf, _) = self.path_vbuf.as_ref().expect("path vertex buffer ensured");
            queue.write_buffer(vbuf, 0, bytemuck::cast_slice(&self.path_vertices));

            ensure_gpu_buffer(
                device,
                &mut self.path_ibuf,
                self.path_indices.len(),
                std::mem::size_of::<u32>(),
                wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                "oxiterm-gpu-path-indices",
            );
            let (ibuf, _) = self.path_ibuf.as_ref().expect("path index buffer ensured");
            queue.write_buffer(ibuf, 0, bytemuck::cast_slice(&self.path_indices));
        }

        let has_paths = self.batches.iter().any(|b| b.kind == BatchKind::Path && !b.range.is_empty());
        let mut run_tiles: Vec<PathRunPlan> = Vec::new();
        let mut tile_uniforms: Vec<PathTileUniform> = Vec::new();
        let mut total_ssaa_tiles = 0usize;

        if has_paths {
            let tile_max = self.path_tile_max_dim;
            let mut scan = 0usize;
            while scan < self.batches.len() {
                if self.batches[scan].kind != BatchKind::Path {
                    scan += 1;
                    continue;
                }
                let run_end = self.batches[scan..]
                    .iter()
                    .position(|b| b.kind != BatchKind::Path)
                    .map_or(self.batches.len(), |p| scan + p);
                let mut rx0 = u32::MAX;
                let mut ry0 = u32::MAX;
                let mut rx1 = 0u32;
                let mut ry1 = 0u32;
                for b in &self.batches[scan..run_end] {
                    if !b.range.is_empty() && b.bounds[2] > b.bounds[0] && b.bounds[3] > b.bounds[1]
                    {
                        rx0 = rx0.min(b.bounds[0]);
                        ry0 = ry0.min(b.bounds[1]);
                        rx1 = rx1.max(b.bounds[2]);
                        ry1 = ry1.max(b.bounds[3]);
                    }
                }
                if rx1 > rx0 && ry1 > ry0 {
                    let mut tiles = Vec::new();
                    let mut ty = ry0;
                    while ty < ry1 {
                        let th = (ry1 - ty).min(tile_max);
                        let mut tx = rx0;
                        while tx < rx1 {
                            let tw = (rx1 - tx).min(tile_max);
                            let hits_batch = self.batches[scan..run_end].iter().any(|b| {
                                !b.range.is_empty()
                                    && b.bounds[2] > tx
                                    && b.bounds[0] < tx + tw
                                    && b.bounds[3] > ty
                                    && b.bounds[1] < ty + th
                            });
                            if hits_batch {
                                tiles.push(([tx, ty, tw, th], 0u32));
                            }
                            tx += tw;
                        }
                        ty += th;
                    }
                    total_ssaa_tiles += tiles.len();
                    run_tiles.push((scan, tiles));
                }
                scan = run_end;
            }
        }

        let use_ssaa =
            has_paths && !run_tiles.is_empty() && total_ssaa_tiles <= MAX_SSAA_TILES_PER_FRAME;
        let mut direct_tile_offset = 0u32;

        if use_ssaa {
            let mut max_tile_w = 1u32;
            let mut max_tile_h = 1u32;
            for (_, tiles) in &run_tiles {
                for &(t, _) in tiles {
                    max_tile_w = max_tile_w.max(t[2]);
                    max_tile_h = max_tile_h.max(t[3]);
                }
            }
            let target_w = max_tile_w.saturating_mul(PATH_SSAA);
            let target_h = max_tile_h.saturating_mul(PATH_SSAA);
            self.ensure_path_target(target_w, target_h);

            let stride = self.path_tile_stride as u32;
            for (_, tiles) in &mut run_tiles {
                for (t, off) in tiles.iter_mut() {
                    let slot = tile_uniforms.len() as u32;
                    tile_uniforms.push(PathTileUniform {
                        origin_size: [
                            t[0] as f32,
                            t[1] as f32,
                            max_tile_w as f32,
                            max_tile_h as f32,
                        ],
                        params: [PATH_SSAA as f32, 0.0, 0.0, 0.0],
                    });
                    *off = slot * stride;
                }
            }
        }

        if has_paths {
            let slot = tile_uniforms.len() as u32;
            tile_uniforms.push(PathTileUniform {
                origin_size: [0.0, 0.0, width as f32, height as f32],
                params: [1.0, 0.0, 0.0, 0.0],
            });
            direct_tile_offset = slot * self.path_tile_stride as u32;

            self.ensure_path_tile_buf(tile_uniforms.len());
            let mut ubo_bytes = vec![0u8; tile_uniforms.len() * self.path_tile_stride];
            for (idx, u) in tile_uniforms.iter().enumerate() {
                let start = idx * self.path_tile_stride;
                ubo_bytes[start..start + std::mem::size_of::<PathTileUniform>()]
                    .copy_from_slice(bytemuck::bytes_of(u));
            }
            let (tbuf, _, _) = self.path_tile_buf.as_ref().expect("path tile buffer ensured");
            queue.write_buffer(tbuf, 0, &ubo_bytes);
        }

        let clear_bg = wgpu::Color {
            r: f64::from(DEFAULT_BG[0]) / 255.0,
            g: f64::from(DEFAULT_BG[1]) / 255.0,
            b: f64::from(DEFAULT_BG[2]) / 255.0,
            a: 1.0,
        };

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("oxiterm-gpu-render-encoder"),
        });

        let mut need_clear = clear;
        let mut passes_recorded = 0usize;
        let mut cursor = 0usize;
        let mut next_run_idx = 0usize;

        if self.batches.is_empty() && need_clear {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("oxiterm-gpu-clear-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear_bg),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            need_clear = false;
            passes_recorded += 1;
        }

        while cursor < self.batches.len() {
            let is_path_ssaa_run = use_ssaa
                && self.batches[cursor].kind == BatchKind::Path
                && next_run_idx < run_tiles.len()
                && run_tiles[next_run_idx].0 == cursor;

            if is_path_ssaa_run {
                let tiles = &run_tiles[next_run_idx].1;
                next_run_idx += 1;
                let path_end = self.batches[cursor..]
                    .iter()
                    .position(|b| b.kind != BatchKind::Path)
                    .map_or(self.batches.len(), |p| cursor + p);
                let next_end = self.batches[path_end..]
                    .iter()
                    .position(|b| b.kind == BatchKind::Path)
                    .map_or(self.batches.len(), |p| path_end + p);

                let target = self.path_msaa.as_ref().expect("path scratch target ensured");
                let (_, _, tile_bg) =
                    self.path_tile_buf.as_ref().expect("path tile buffer ensured");
                let (vbuf, _) = self.path_vbuf.as_ref().expect("path vbuf");
                let (ibuf, _) = self.path_ibuf.as_ref().expect("path ibuf");

                for (tile_i, &([tx0, ty0, tw, th], tile_off)) in tiles.iter().enumerate() {
                    {
                        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("oxiterm-gpu-path-ssaa-pass"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &target.resolve_view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                            multiview_mask: None,
                        });
                        pass.set_pipeline(&self.path_pipeline);
                        pass.set_bind_group(0, tile_bg, &[tile_off]);
                        pass.set_vertex_buffer(0, vbuf.slice(..));
                        pass.set_index_buffer(ibuf.slice(..), wgpu::IndexFormat::Uint32);
                        let mut active_scissor: Option<[u32; 4]> = None;
                        for batch in &self.batches[cursor..path_end] {
                            if batch.range.is_empty() {
                                continue;
                            }
                            let [sx, sy, sw, sh] = batch.scissor;
                            let ix0 = sx.max(batch.bounds[0]).max(tx0);
                            let iy0 = sy.max(batch.bounds[1]).max(ty0);
                            let ix1 = sx.saturating_add(sw).min(batch.bounds[2]).min(tx0 + tw);
                            let iy1 = sy.saturating_add(sh).min(batch.bounds[3]).min(ty0 + th);
                            if ix1 <= ix0 || iy1 <= iy0 {
                                continue;
                            }
                            let sc = [
                                (ix0 - tx0) * PATH_SSAA,
                                (iy0 - ty0) * PATH_SSAA,
                                (ix1 - ix0) * PATH_SSAA,
                                (iy1 - iy0) * PATH_SSAA,
                            ];
                            if active_scissor != Some(sc) {
                                pass.set_scissor_rect(sc[0], sc[1], sc[2], sc[3]);
                                active_scissor = Some(sc);
                            }
                            pass.draw_indexed(batch.range.clone(), 0, 0..1);
                        }
                    }
                    passes_recorded += 1;

                    let load_op = if need_clear {
                        need_clear = false;
                        wgpu::LoadOp::Clear(clear_bg)
                    } else {
                        wgpu::LoadOp::Load
                    };
                    let is_last_tile = tile_i + 1 == tiles.len();
                    {
                        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("oxiterm-gpu-pass"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations { load: load_op, store: wgpu::StoreOp::Store },
                            })],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                            multiview_mask: None,
                        });
                        pass.set_pipeline(&self.composite_pipeline);
                        pass.set_bind_group(0, &target.composite_bg, &[]);
                        pass.set_bind_group(1, tile_bg, &[tile_off]);
                        pass.set_scissor_rect(tx0, ty0, tw, th);
                        pass.draw(0..3, 0..1);
                        if is_last_tile && next_end > path_end {
                            self.record_direct_batches(
                                &mut pass,
                                &self.batches[path_end..next_end],
                                direct_tile_offset,
                            );
                        }
                    }
                    passes_recorded += 1;
                }
                cursor = next_end;
            } else {
                let end = if use_ssaa {
                    self.batches[cursor..]
                        .iter()
                        .position(|b| b.kind == BatchKind::Path)
                        .map_or(self.batches.len(), |p| cursor + p)
                } else {
                    self.batches.len()
                };
                let load_op = if need_clear {
                    need_clear = false;
                    wgpu::LoadOp::Clear(clear_bg)
                } else {
                    wgpu::LoadOp::Load
                };
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("oxiterm-gpu-pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations { load: load_op, store: wgpu::StoreOp::Store },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    self.record_direct_batches(
                        &mut pass,
                        &self.batches[cursor..end],
                        direct_tile_offset,
                    );
                }
                passes_recorded += 1;
                cursor = end;
            }
        }

        if need_clear {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("oxiterm-gpu-clear-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear_bg),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            passes_recorded += 1;
        }

        let sub_idx = queue.submit(std::iter::once(encoder.finish()));
        if wait_to_reclaim {
            let _ =
                device.poll(wgpu::PollType::Wait { submission_index: Some(sub_idx), timeout: None });
        }

        self.last_stats.sdf_instances += self.sdf_instances.len();
        self.last_stats.glyph_instances += self.glyph_instances.len();
        self.last_stats.path_vertices += self.path_vertices.len();
        self.last_stats.path_indices += self.path_indices.len();
        self.last_stats.image_draws += self.image_groups.len();
        self.last_stats.draw_batches += self.batches.len();
        self.last_stats.passes += passes_recorded;

        self.sdf_instances.clear();
        self.glyph_instances.clear();
        self.path_vertices.clear();
        self.path_indices.clear();
        self.image_groups.clear();
        self.batches.clear();
    }

    fn record_direct_batches<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        batches: &[DrawBatch],
        direct_tile_offset: u32,
    ) {
        let mut active_kind: Option<BatchKind> = None;
        let mut active_scissor: Option<[u32; 4]> = None;

        for batch in batches {
            if batch.range.is_empty() {
                continue;
            }
            if active_kind != Some(batch.kind) {
                match batch.kind {
                    BatchKind::Sdf => {
                        pass.set_pipeline(&self.sdf_pipeline);
                        pass.set_bind_group(0, &self.globals_bind_group, &[]);
                        let (buf, _) = self.sdf_buf.as_ref().expect("sdf buf");
                        pass.set_vertex_buffer(0, buf.slice(..));
                    }
                    BatchKind::Glyph => {
                        pass.set_pipeline(&self.glyph_pipeline);
                        pass.set_bind_group(0, &self.globals_bind_group, &[]);
                        pass.set_bind_group(1, self.atlas.bind_group(), &[]);
                        let (buf, _) = self.glyph_buf.as_ref().expect("glyph buf");
                        pass.set_vertex_buffer(0, buf.slice(..));
                    }
                    BatchKind::Path => {
                        pass.set_pipeline(&self.path_pipeline);
                        let (_, _, tile_bg) =
                            self.path_tile_buf.as_ref().expect("path tile buffer ensured");
                        pass.set_bind_group(0, tile_bg, &[direct_tile_offset]);
                        let (vbuf, _) = self.path_vbuf.as_ref().expect("path vbuf");
                        let (ibuf, _) = self.path_ibuf.as_ref().expect("path ibuf");
                        pass.set_vertex_buffer(0, vbuf.slice(..));
                        pass.set_index_buffer(ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    }
                    BatchKind::Image => {
                        pass.set_pipeline(self.image_pipeline.pipeline());
                    }
                }
                active_kind = Some(batch.kind);
            }
            if active_scissor != Some(batch.scissor) {
                let [sx, sy, sw, sh] = batch.scissor;
                pass.set_scissor_rect(sx, sy, sw, sh);
                active_scissor = Some(batch.scissor);
            }
            match batch.kind {
                BatchKind::Sdf | BatchKind::Glyph => pass.draw(0..6, batch.range.clone()),
                BatchKind::Path => pass.draw_indexed(batch.range.clone(), 0, 0..1),
                BatchKind::Image => {
                    for idx in batch.range.clone() {
                        pass.set_bind_group(0, &self.image_groups[idx as usize], &[]);
                        pass.draw(0..6, 0..1);
                    }
                }
            }
        }
    }

    fn maybe_shrink_buffers(&mut self) {
        let mut shrunk_gpu = false;

        shrunk_gpu |= shrink_buf_pair(
            &mut self.sdf_buf,
            &mut self.sdf_instances,
            self.frame_peak_sdf,
            &mut self.sdf_low_frames,
        );
        shrunk_gpu |= shrink_buf_pair(
            &mut self.glyph_buf,
            &mut self.glyph_instances,
            self.frame_peak_glyph,
            &mut self.glyph_low_frames,
        );

        let path_v_cap = self
            .path_vbuf
            .as_ref()
            .map_or(0, |(_, c)| *c)
            .max(self.path_vertices.capacity());
        let path_i_cap = self
            .path_ibuf
            .as_ref()
            .map_or(0, |(_, c)| *c)
            .max(self.path_indices.capacity());
        let path_low = (path_v_cap > MIN_RETAINED_CAP && self.frame_peak_path_verts < path_v_cap / 4)
            || (path_i_cap > MIN_RETAINED_CAP && self.frame_peak_path_idx < path_i_cap / 4)
            || (self.path_msaa.is_some() && self.frame_peak_path_verts == 0);
        if path_low {
            self.path_low_frames += 1;
            if self.path_low_frames >= SHRINK_AFTER_LOW_FRAMES {
                if self.frame_peak_path_verts == 0 {
                    if let Some(old) = self.path_msaa.take() {
                        old.destroy();
                        shrunk_gpu = true;
                    }
                    if let Some((buf, _, _)) = self.path_tile_buf.take() {
                        buf.destroy();
                        shrunk_gpu = true;
                    }
                }
                let tv = self.frame_peak_path_verts.next_power_of_two().max(MIN_RETAINED_CAP);
                if self.path_vbuf.as_ref().is_some_and(|(_, c)| *c > tv) {
                    if let Some((buf, _)) = self.path_vbuf.take() {
                        buf.destroy();
                    }
                    shrunk_gpu = true;
                }
                if self.path_vertices.capacity() > tv {
                    self.path_vertices = Vec::with_capacity(tv);
                }
                let ti = self.frame_peak_path_idx.next_power_of_two().max(MIN_RETAINED_CAP);
                if self.path_ibuf.as_ref().is_some_and(|(_, c)| *c > ti) {
                    if let Some((buf, _)) = self.path_ibuf.take() {
                        buf.destroy();
                    }
                    shrunk_gpu = true;
                }
                if self.path_indices.capacity() > ti {
                    self.path_indices = Vec::with_capacity(ti);
                }
                self.path_low_frames = 0;
            }
        } else {
            self.path_low_frames = 0;
        }

        let batch_cap = self.batches.capacity();
        if batch_cap > MIN_RETAINED_CAP && self.frame_peak_batches < batch_cap / 4 {
            self.batches_low_frames += 1;
            if self.batches_low_frames >= SHRINK_AFTER_LOW_FRAMES {
                let target = self.frame_peak_batches.next_power_of_two().max(MIN_RETAINED_CAP);
                if self.batches.capacity() > target {
                    self.batches = Vec::with_capacity(target);
                }
                self.batches_low_frames = 0;
            }
        } else {
            self.batches_low_frames = 0;
        }

        if shrunk_gpu {
            let _ = self.ctx.device().poll(wgpu::PollType::Poll);
        }
    }

    // ---- DisplayList traversal --------------------------------------------------------------

    fn paint_items(
        &mut self,
        list: &DisplayList,
        node_textures: Option<&NodeTextureMap>,
        frame: &mut FrameTarget<'_>,
    ) {
        let base_depth = frame.clips.len();
        for (i, item) in list.items.iter().enumerate() {
            match item {
                DisplayItem::Fill { node, rect, radius, bg, .. } => {
                    if !fin(&[rect.x, rect.y, rect.w, rect.h, *radius]) {
                        continue;
                    }
                    // A box with a rounded frame is filled up to the stroke's centre line, in the
                    // stroke's own shape (same geometry as the Canvas2D painter), so nothing is
                    // painted outside the visible outline. The Border item only adds the ring.
                    if let Some(DisplayItem::Border { node: bn, rect: br, radius: brad, chars, .. }) =
                        list.items.get(i + 1)
                    {
                        if bn == node && br == rect && brad.to_bits() == radius.to_bits() {
                            if let Some((fx0, fy0, fx1, fy1, frad)) = self.rounded_frame(*br, *brad, chars) {
                                self.push_sdf(
                                    SdfInstance {
                                        rect: [fx0 as f32, fy0 as f32, fx1 as f32, fy1 as f32],
                                        color: color::to_rgba_f32(color::bg(bg)),
                                        params: [frad as f32, 0.0, 0.0, 0.0],
                                    },
                                    frame,
                                );
                                continue;
                            }
                        }
                    }
                    if *radius > 0.0 {
                        self.rounded_fill(*rect, *radius, *bg, frame);
                    } else {
                        self.push_fill(*rect, color::bg(bg), frame);
                    }
                }
                DisplayItem::Border { rect, radius, chars, fg, bg, .. } => {
                    if fin(&[rect.x, rect.y, rect.w, rect.h, *radius]) {
                        self.border(*rect, *radius, chars, *fg, *bg, frame);
                    }
                }
                DisplayItem::Text { origin, clip, glyphs, fg, bg, mods, shaped, .. } => {
                    if !fin(&[origin.x, origin.y, clip.x, clip.y, clip.w, clip.h]) {
                        continue;
                    }
                    let clip_rect = self.cell_irect(*clip);
                    frame.push_clip(clip_rect);
                    match shaped {
                        Some(run) => self.shaped(*origin, glyphs, run, *fg, *bg, *mods, frame),
                        None => self.mono_text(*origin, glyphs, *fg, *bg, *mods, frame),
                    }
                    frame.clips.pop();
                }
                DisplayItem::CellGrid { rect, cells } => {
                    if fin(&[rect.x, rect.y, rect.w, rect.h]) {
                        self.grid(*rect, cells, frame);
                    }
                }
                DisplayItem::PushClip { rect } => {
                    let clip_rect = if fin(&[rect.x, rect.y, rect.w, rect.h]) {
                        self.cell_irect(*rect)
                    } else {
                        // Non-finite clip fails closed (clips everything away).
                        IRect { x0: 0, y0: 0, x1: 0, y1: 0 }
                    };
                    frame.push_clip(clip_rect);
                }
                DisplayItem::PopClip => {
                    if frame.clips.len() > base_depth {
                        frame.clips.pop();
                    }
                }
                DisplayItem::Path { cmds, fill, stroke, .. } => {
                    self.path_item(cmds, *fill, *stroke, frame);
                }
                DisplayItem::Legacy { node, content } => {
                    if let Some(map) = node_textures {
                        if let Some((tex_view, tw, th)) = map.get(node) {
                            self.legacy_texture(*content, tex_view, *tw, *th, frame);
                        }
                    }
                }
            }
        }
        frame.clips.truncate(base_depth);
    }

    // ---- geometry & batching helpers --------------------------------------------------------

    fn cell_edges(&self, x: f32, y: f32, w: f32, h: f32) -> (f64, f64, f64, f64) {
        let (x0, y0) = (f64::from(x) * self.cw, f64::from(y) * self.ch);
        let (x1, y1) = (x0 + f64::from(w) * self.cw, y0 + f64::from(h) * self.ch);
        (lim(x0), lim(y0), lim(x1), lim(y1))
    }

    fn cell_irect(&self, rect: RectF) -> IRect {
        let (x0, y0, x1, y1) = self.cell_edges(rect.x, rect.y, rect.w, rect.h);
        IRect {
            x0: x0.round() as i64,
            y0: y0.round() as i64,
            x1: x1.round() as i64,
            y1: y1.round() as i64,
        }
    }

    fn visible(clip: IRect, x0: f64, y0: f64, x1: f64, y1: f64, pad: f64) -> bool {
        x1 + pad > clip.x0 as f64
            && x0 - pad < clip.x1 as f64
            && y1 + pad > clip.y0 as f64
            && y0 - pad < clip.y1 as f64
    }

    fn rounded_px(&self, rect: RectF, radius: f32) -> (f64, f64, f64, f64, f64) {
        let (x0, y0, x1, y1) = self.cell_edges(rect.x, rect.y, rect.w, rect.h);
        let (width, height) = (x1 - x0, y1 - y0);
        let rad = (f64::from(radius) * self.cw).max(0.0).min(width / 2.0).min(height / 2.0);
        (x0, y0, width, height, rad)
    }

    /// Snapped geometry `(x0, y0, x1, y1, radius)` of a frame drawn as a rounded vector stroke
    /// (through the centres of the border cells), or `None` for any other frame style. The
    /// stroke, the ring background and the owner's fill all use it, so the background never
    /// reaches past the visible outline (same geometry as the `Canvas2D` painter).
    fn rounded_frame(&self, rect: RectF, radius: f32, chars: &BorderChars) -> Option<(f64, f64, f64, f64, f64)> {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return None;
        }
        let vector_round = radius > 0.0
            && rect.w >= 2.0
            && rect.h >= 2.0
            && ![chars.top, chars.bot, chars.left, chars.right].contains(&' ');
        if !vector_round && border_style(chars, rect.w, rect.h) != BorderStyle::Rounded {
            return None;
        }
        let lw_dev = self.scale.round().max(1.0);
        let off = if (lw_dev as i64) % 2 == 1 { 0.5 } else { 0.0 };
        let snap = |v: f64| lim(v).round() + off;
        let (xf, yf, wf, hf) = (f64::from(rect.x), f64::from(rect.y), f64::from(rect.w), f64::from(rect.h));
        let cx0 = (xf + 0.5) * self.cw;
        let cx1 = (xf + wf - 0.5) * self.cw;
        let cy0 = (yf + 0.5) * self.ch;
        let cy1 = (yf + hf - 0.5) * self.ch;
        let want = if vector_round { f64::from(radius) * self.cw } else { self.cw.min(self.ch) / 2.0 };
        let rad = want.min((cx1 - cx0) / 2.0).min((cy1 - cy0) / 2.0).max(0.0);
        let (sx0, sy0, sx1, sy1) = (snap(cx0), snap(cy0), snap(cx1), snap(cy1));
        if sx1 < sx0 || sy1 < sy0 {
            return None;
        }
        Some((sx0, sy0, sx1, sy1, rad.min((sx1 - sx0) / 2.0).min((sy1 - sy0) / 2.0)))
    }

    fn push_sdf(&mut self, inst: SdfInstance, frame: &mut FrameTarget<'_>) {
        let Some(scissor) = frame.scissor() else { return };
        if self.sdf_instances.len() >= self.max_sdf_per_pass {
            self.flush_pass(frame.view, frame.width, frame.height, !frame.cleared, true);
            frame.cleared = true;
        }
        let idx = self.sdf_instances.len() as u32;
        self.sdf_instances.push(inst);
        if let Some(last) = self.batches.last_mut() {
            if last.kind == BatchKind::Sdf && last.scissor == scissor && last.range.end == idx {
                last.range.end = idx + 1;
                return;
            }
        }
        self.batches.push(DrawBatch {
            kind: BatchKind::Sdf,
            scissor,
            bounds: [0; 4],
            range: idx..idx + 1,
        });
    }

    fn push_glyph(&mut self, inst: GlyphInstance, frame: &mut FrameTarget<'_>) {
        let Some(scissor) = frame.scissor() else { return };
        if self.glyph_instances.len() >= self.max_glyph_per_pass {
            self.flush_pass(frame.view, frame.width, frame.height, !frame.cleared, true);
            frame.cleared = true;
        }
        let idx = self.glyph_instances.len() as u32;
        self.glyph_instances.push(inst);
        if let Some(last) = self.batches.last_mut() {
            if last.kind == BatchKind::Glyph && last.scissor == scissor && last.range.end == idx {
                last.range.end = idx + 1;
                return;
            }
        }
        self.batches.push(DrawBatch {
            kind: BatchKind::Glyph,
            scissor,
            bounds: [0; 4],
            range: idx..idx + 1,
        });
    }

    fn push_path_batch(
        &mut self,
        start_idx: usize,
        end_idx: usize,
        scissor: [u32; 4],
        bounds: [u32; 4],
    ) {
        if end_idx <= start_idx || bounds[2] <= bounds[0] || bounds[3] <= bounds[1] {
            return;
        }
        let s = start_idx as u32;
        let e = end_idx as u32;
        if let Some(last) = self.batches.last_mut() {
            if last.kind == BatchKind::Path && last.scissor == scissor && last.range.end == s {
                last.bounds = [
                    last.bounds[0].min(bounds[0]),
                    last.bounds[1].min(bounds[1]),
                    last.bounds[2].max(bounds[2]),
                    last.bounds[3].max(bounds[3]),
                ];
                last.range.end = e;
                return;
            }
        }
        self.batches.push(DrawBatch { kind: BatchKind::Path, scissor, bounds, range: s..e });
    }

    // ---- paths & legacy textures ------------------------------------------------------------

    fn finish_path_batch(
        &mut self,
        start_v: usize,
        start_i: usize,
        end_i: usize,
        scissor: [u32; 4],
    ) {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for v in &self.path_vertices[start_v..] {
            min_x = min_x.min(v.pos[0]);
            min_y = min_y.min(v.pos[1]);
            max_x = max_x.max(v.pos[0]);
            max_y = max_y.max(v.pos[1]);
        }
        let [sx, sy, sw, sh] = scissor;
        let clip_right = sx.saturating_add(sw);
        let clip_bottom = sy.saturating_add(sh);
        let bx0 = (min_x.floor() - 1.0).max(sx as f32).min(clip_right as f32) as u32;
        let by0 = (min_y.floor() - 1.0).max(sy as f32).min(clip_bottom as f32) as u32;
        let bx1 = (max_x.ceil() + 1.0).max(bx0 as f32).min(clip_right as f32) as u32;
        let by1 = (max_y.ceil() + 1.0).max(by0 as f32).min(clip_bottom as f32) as u32;
        if bx1 > bx0 && by1 > by0 && end_i > start_i {
            self.push_path_batch(start_i, end_i, scissor, [bx0, by0, bx1, by1]);
        } else {
            self.path_vertices.truncate(start_v);
            self.path_indices.truncate(start_i);
        }
    }

    fn emit_path_tess(
        &mut self,
        frame: &mut FrameTarget<'_>,
        scissor: [u32; 4],
        item_max_v: usize,
        item_max_i: usize,
        est_segments: usize,
        mut run: impl FnMut(
            &mut PathTessellator,
            &mut Vec<PathVertex>,
            &mut Vec<u32>,
            usize,
            usize,
        ) -> Result<(), PathSkip>,
    ) {
        let now = std::time::Instant::now();
        let spent = now >= self.path_frame_deadline;
        let cheap = est_segments <= path::CHEAP_PATH_SEGMENTS;
        // Hard ceiling: past twice the frame budget every path but tiny ones (rectangles, icons) is dropped; past the budget only
        // small items are still tessellated, with a tiny time and vertex allowance, so hostile
        // items can neither stall the frame nor starve ordinary ones.
        let hard = self.path_frame_deadline + path::PATH_FRAME_BUDGET;
        if (now >= hard && est_segments > path::TINY_PATH_SEGMENTS) || (spent && !cheap) {
            self.last_stats.dropped_oversized_paths += 1;
            return;
        }
        let (item_max_v, item_max_i, deadline) = if spent {
            let v = item_max_v.min(est_segments.saturating_mul(2).saturating_add(64));
            (v, item_max_i.min(v.saturating_mul(6)), now + path::PATH_SPENT_BUDGET)
        } else {
            (
                item_max_v,
                item_max_i,
                (now + path::PATH_TESSELLATION_BUDGET).min(self.path_frame_deadline),
            )
        };
        self.tessellator.set_deadline(Some(deadline));
        let start_v = self.path_vertices.len();
        let start_i = self.path_indices.len();
        let max_v = start_v.saturating_add(item_max_v).min(self.max_path_vertices_per_pass);
        let max_i = start_i.saturating_add(item_max_i).min(self.max_path_indices_per_pass);
        // Only a failure caused by the PASS capacity (not by the item's own budget or deadline)
        // is worth a flush and a retry on an empty pass.
        let pass_clipped = start_v.saturating_add(item_max_v) > self.max_path_vertices_per_pass
            || start_i.saturating_add(item_max_i) > self.max_path_indices_per_pass;
        let ok = if start_v < self.max_path_vertices_per_pass
            && start_i < self.max_path_indices_per_pass
        {
            run(&mut self.tessellator, &mut self.path_vertices, &mut self.path_indices, max_v, max_i)
        } else {
            Err(PathSkip::Oversized)
        };
        match ok {
            Ok(()) => {
                let end_i = self.path_indices.len();
                self.finish_path_batch(start_v, start_i, end_i, scissor);
            }
            Err(PathSkip::Oversized) if pass_clipped && (start_v > 0 || start_i > 0) => {
                self.path_vertices.truncate(start_v);
                self.path_indices.truncate(start_i);
                self.flush_pass(frame.view, frame.width, frame.height, !frame.cleared, true);
                frame.cleared = true;
                if let Ok(()) = run(
                    &mut self.tessellator,
                    &mut self.path_vertices,
                    &mut self.path_indices,
                    item_max_v,
                    item_max_i,
                ) {
                    let end_i = self.path_indices.len();
                    self.finish_path_batch(0, 0, end_i, scissor);
                } else {
                    self.path_vertices.clear();
                    self.path_indices.clear();
                    self.last_stats.dropped_oversized_paths += 1;
                }
            }
            Err(_) => {
                self.last_stats.dropped_oversized_paths += 1;
            }
        }
    }

    fn path_item(
        &mut self,
        cmds: &[PathCmd],
        fill: Option<AnsiColor>,
        stroke: Option<(AnsiColor, f32)>,
        frame: &mut FrameTarget<'_>,
    ) {
        let Some(scissor) = frame.scissor() else { return };
        let clip = frame.clip();
        let prep = match path::prepare_path(
            cmds,
            stroke.map(|(_, w)| w),
            fill.is_some(),
            self.cw,
            self.ch,
            |bx0, by0, bx1, by1, pad| Self::visible(clip, bx0, by0, bx1, by1, pad),
        ) {
            Ok(p) => p,
            Err(PathSkip::Ignored) => return,
            Err(PathSkip::Oversized) => {
                self.last_stats.dropped_oversized_paths += 1;
                return;
            }
        };

        let item_max_v = prep.vertex_budget().min(self.max_path_vertices_per_pass);
        let item_max_i =
            (item_max_v.saturating_mul(6)).min(MAX_PATH_INDICES_PER_ITEM).min(self.max_path_indices_per_pass);

        if let Some(c) = fill {
            let rgba = color::to_rgba_f32(color::bg(&c));
            self.emit_path_tess(frame, scissor, item_max_v, item_max_i, prep.est_segments, |tess, verts, idx, mv, mi| {
                tess.tessellate_fill(&prep.path, rgba, verts, idx, mv, mi)
            });
        }
        if let Some((c, _)) = stroke {
            if prep.stroke_px > 0.0 {
                let rgba = color::to_rgba_f32(color::fg(&c));
                let w = prep.stroke_px as f32;
                self.emit_path_tess(frame, scissor, item_max_v, item_max_i, prep.est_segments, |tess, verts, idx, mv, mi| {
                    tess.tessellate_stroke(&prep.path, w, rgba, verts, idx, mv, mi)
                });
            }
        }
    }

    fn legacy_texture(
        &mut self,
        content: RectF,
        tex_view: &wgpu::TextureView,
        tex_w: u32,
        tex_h: u32,
        frame: &mut FrameTarget<'_>,
    ) {
        if !fin(&[content.x, content.y, content.w, content.h])
            || content.w <= 0.0
            || content.h <= 0.0
        {
            return;
        }
        let (x0, y0, x1, y1) = self.cell_edges(content.x, content.y, content.w, content.h);
        if x1 <= x0 || y1 <= y0 || !Self::visible(frame.clip(), x0, y0, x1, y1, 0.0) {
            return;
        }
        let Some(scissor) = frame.scissor() else { return };
        if self.image_groups.len() >= MAX_TEXTURE_DRAWS {
            self.flush_pass(frame.view, frame.width, frame.height, !frame.cleared, true);
            frame.cleared = true;
        }
        let bg = self.image_pipeline.create_draw_bind_group(
            self.ctx.device(),
            self.ctx.queue(),
            tex_view,
            [tex_w, tex_h],
            [x0 as f32, y0 as f32, x1 as f32, y1 as f32],
            [frame.width, frame.height],
        );
        let idx = self.image_groups.len() as u32;
        self.image_groups.push(bg);
        self.batches.push(DrawBatch {
            kind: BatchKind::Image,
            scissor,
            bounds: [0; 4],
            range: idx..idx + 1,
        });
    }

    // ---- fills ------------------------------------------------------------------------------

    fn fill_edges(
        &mut self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        rgb: Rgb,
        frame: &mut FrameTarget<'_>,
    ) {
        let clip = frame.clip();
        let (x0, y0, x1, y1) = (lim(x0).round(), lim(y0).round(), lim(x1).round(), lim(y1).round());
        if x1 <= x0 || y1 <= y0 || !Self::visible(clip, x0, y0, x1, y1, 0.0) {
            return;
        }
        self.push_sdf(
            SdfInstance {
                rect: [x0 as f32, y0 as f32, x1 as f32, y1 as f32],
                color: color::to_rgba_f32(rgb),
                params: [0.0, 0.0, 0.0, 0.0],
            },
            frame,
        );
    }

    fn fill_frect(
        &mut self,
        px: f64,
        py: f64,
        pw: f64,
        ph: f64,
        rgb: Rgb,
        frame: &mut FrameTarget<'_>,
    ) {
        if px.is_finite() && py.is_finite() && pw.is_finite() && ph.is_finite() {
            self.fill_edges(px, py, px + pw, py + ph, rgb, frame);
        }
    }

    fn push_fill(&mut self, rect: RectF, rgb: Rgb, frame: &mut FrameTarget<'_>) {
        if !fin(&[rect.x, rect.y, rect.w, rect.h]) || rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let (x0, y0, x1, y1) = self.cell_edges(rect.x, rect.y, rect.w, rect.h);
        self.fill_edges(x0, y0, x1, y1, rgb, frame);
    }

    fn rounded_fill(&mut self, rect: RectF, radius: f32, bg: AnsiColor, frame: &mut FrameTarget<'_>) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let clip = frame.clip();
        let (px, py, pw, ph, rad) = self.rounded_px(rect, radius);
        if pw <= 0.0 || ph <= 0.0 || !Self::visible(clip, px, py, px + pw, py + ph, 2.0) {
            return;
        }
        self.push_sdf(
            SdfInstance {
                rect: [px as f32, py as f32, (px + pw) as f32, (py + ph) as f32],
                color: color::to_rgba_f32(color::bg(&bg)),
                params: [rad as f32, 0.0, 0.0, 0.0],
            },
            frame,
        );
    }

    // ---- borders ----------------------------------------------------------------------------

    fn border(
        &mut self,
        rect: RectF,
        radius: f32,
        chars: &BorderChars,
        fg: AnsiColor,
        bg: AnsiColor,
        frame: &mut FrameTarget<'_>,
    ) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let (bx0, by0, bx1, by1) = self.cell_edges(rect.x, rect.y, rect.w, rect.h);
        if !Self::visible(frame.clip(), bx0, by0, bx1, by1, self.cw + self.ch + 4.0) {
            return;
        }
        let (rx, ry, rw, rh) = (rect.x, rect.y, rect.w, rect.h);
        let bgc = color::bg(&bg);
        let fgc = color::fg(&fg);
        let vector_round = radius > 0.0
            && rw >= 2.0
            && rh >= 2.0
            && ![chars.top, chars.bot, chars.left, chars.right].contains(&' ');

        if let Some((fx0, fy0, fx1, fy1, frad)) = self.rounded_frame(rect, radius, chars) {
            self.push_sdf(
                SdfInstance {
                    rect: [fx0 as f32, fy0 as f32, fx1 as f32, fy1 as f32],
                    color: color::to_rgba_f32(bgc),
                    // Ring only (inner edge at the cell box's inner line), like Canvas2D.
                    params: [frad as f32, 0.0, (self.cw / 2.0) as f32, (self.ch / 2.0) as f32],
                },
                frame,
            );
        } else {
            self.push_fill(RectF::new(rx, ry, rw, 1.0), bgc, frame);
            if rh > 1.0 {
                self.push_fill(RectF::new(rx, ry + rh - 1.0, rw, 1.0), bgc, frame);
            }
            if rh > 2.0 {
                self.push_fill(RectF::new(rx, ry + 1.0, 1.0, rh - 2.0), bgc, frame);
                if rw > 1.0 {
                    self.push_fill(RectF::new(rx + rw - 1.0, ry + 1.0, 1.0, rh - 2.0), bgc, frame);
                }
            }
        }

        let style = if vector_round { BorderStyle::Rounded } else { border_style(chars, rw, rh) };
        if style == BorderStyle::Glyphs {
            self.glyph_frame(rect, chars, fg, bg, frame);
            return;
        }

        // Vector lines through the centres of the border cells, snapped to the pixel grid.
        let (cw, ch) = (self.cw, self.ch);
        let lw_dev = self.scale.round().max(1.0);
        let off = if (lw_dev as i64) % 2 == 1 { 0.5 } else { 0.0 };
        let snap = |v: f64| lim(v).round() + off;
        let (xf, yf, wf, hf) = (f64::from(rx), f64::from(ry), f64::from(rw), f64::from(rh));
        let cx0 = (xf + 0.5) * cw;
        let cx1 = (xf + wf - 0.5) * cw;
        let cy0 = (yf + 0.5) * ch;
        let cy1 = (yf + hf - 0.5) * ch;

        let mut emit_stroke = |x0: f64, y0: f64, x1: f64, y1: f64, rad: f64| {
            let (sx0, sy0, sx1, sy1) = (snap(x0), snap(y0), snap(x1), snap(y1));
            if sx1 < sx0 || sy1 < sy0 {
                return;
            }
            let clamped_r = rad.min((sx1 - sx0) / 2.0).min((sy1 - sy0) / 2.0).max(0.0);
            self.push_sdf(
                SdfInstance {
                    rect: [sx0 as f32, sy0 as f32, sx1 as f32, sy1 as f32],
                    color: color::to_rgba_f32(fgc),
                    params: [clamped_r as f32, lw_dev as f32, 0.0, 0.0],
                },
                frame,
            );
        };

        match style {
            BorderStyle::Single => emit_stroke(cx0, cy0, cx1, cy1, 0.0),
            BorderStyle::Rounded => {
                let want = if vector_round { f64::from(radius) * cw } else { cw.min(ch) / 2.0 };
                let rad = want.min((cx1 - cx0) / 2.0).min((cy1 - cy0) / 2.0);
                emit_stroke(cx0, cy0, cx1, cy1, rad);
            }
            BorderStyle::Double => {
                let delta = cw.min(ch) / 6.0;
                emit_stroke(cx0 - delta, cy0 - delta, cx1 + delta, cy1 + delta, 0.0);
                emit_stroke(cx0 + delta, cy0 + delta, cx1 - delta, cy1 - delta, 0.0);
            }
            BorderStyle::Glyphs => unreachable!("handled above"),
        }
    }

    fn glyph_frame(
        &mut self,
        rect: RectF,
        chars: &BorderChars,
        fg: AnsiColor,
        bg: AnsiColor,
        frame: &mut FrameTarget<'_>,
    ) {
        let (rx, ry, rw, rh) = (rect.x, rect.y, rect.w, rect.h);
        let mods = Modifiers::default();
        let clip = frame.clip();
        let range = |lo_px: i64, hi_px: i64, cell: f64, origin: f32, n_max: i64| {
            let lo = ((lo_px as f64 / cell).floor() - 1.0 - f64::from(origin)).ceil() as i64;
            let hi = ((hi_px as f64 / cell).ceil() + 1.0 - f64::from(origin)).floor() as i64;
            (lo.max(1), hi.min(n_max))
        };
        let n_cols = (rw - 1.0).ceil() as i64 - 1;
        let n_rows = (rh - 1.0).ceil() as i64 - 1;
        let (i0, i1) = range(clip.x0, clip.x1, self.cw, rx, n_cols);
        let (j0, j1) = range(clip.y0, clip.y1, self.ch, ry, n_rows);

        // When border cells do not overlap (rw >= 2 && rh >= 2), batch all background fills first
        // and then all glyphs to avoid alternating SDF/Glyph pipelines on every border cell (F-08).
        if rw >= 2.0 && rh >= 2.0 {
            let bgc = color::bg(&bg);
            self.push_fill(RectF::new(rx, ry, 1.0, 1.0), bgc, frame);
            self.push_fill(RectF::new(rx + rw - 1.0, ry, 1.0, 1.0), bgc, frame);
            self.push_fill(RectF::new(rx, ry + rh - 1.0, 1.0, 1.0), bgc, frame);
            self.push_fill(RectF::new(rx + rw - 1.0, ry + rh - 1.0, 1.0, 1.0), bgc, frame);
            for col in i0..=i1 {
                let cx = rx + col as f32;
                self.push_fill(RectF::new(cx, ry, 1.0, 1.0), bgc, frame);
                self.push_fill(RectF::new(cx, ry + rh - 1.0, 1.0, 1.0), bgc, frame);
            }
            for row in j0..=j1 {
                let cy = ry + row as f32;
                self.push_fill(RectF::new(rx, cy, 1.0, 1.0), bgc, frame);
                self.push_fill(RectF::new(rx + rw - 1.0, cy, 1.0, 1.0), bgc, frame);
            }

            let fgc = color::fg(&fg);
            let px = CELL_FONT_PX * self.scale as f32;
            let baseline_off = f64::from(self.atlas.mono_baseline_px()) * self.scale;
            let mut draw_ch = |cx: f32, cy: f32, ch: char| {
                if ch == ' ' || ch == '\0' || !fin(&[cx, cy]) {
                    return;
                }
                let (x0, y0, _, _) = self.cell_edges(cx, cy, 1.0, 1.0);
                self.text_at(FACE_MONO, ch, None, px, x0, y0 + baseline_off, fgc, mods, frame);
            };
            draw_ch(rx, ry, chars.top_left);
            draw_ch(rx + rw - 1.0, ry, chars.top_right);
            draw_ch(rx, ry + rh - 1.0, chars.bot_left);
            draw_ch(rx + rw - 1.0, ry + rh - 1.0, chars.bot_right);
            for col in i0..=i1 {
                let cx = rx + col as f32;
                draw_ch(cx, ry, chars.top);
                draw_ch(cx, ry + rh - 1.0, chars.bot);
            }
            for row in j0..=j1 {
                let cy = ry + row as f32;
                draw_ch(rx, cy, chars.left);
                draw_ch(rx + rw - 1.0, cy, chars.right);
            }
            return;
        }

        self.glyph_cell(rx, ry, 1.0, chars.top_left, fg, bg, mods, frame);
        if rw > 1.0 {
            self.glyph_cell(rx + rw - 1.0, ry, 1.0, chars.top_right, fg, bg, mods, frame);
        }
        if rh > 1.0 {
            self.glyph_cell(rx, ry + rh - 1.0, 1.0, chars.bot_left, fg, bg, mods, frame);
        }
        if rw > 1.0 && rh > 1.0 {
            self.glyph_cell(rx + rw - 1.0, ry + rh - 1.0, 1.0, chars.bot_right, fg, bg, mods, frame);
        }
        for col in i0..=i1 {
            let cx = rx + col as f32;
            self.glyph_cell(cx, ry, 1.0, chars.top, fg, bg, mods, frame);
            if rh > 1.0 {
                self.glyph_cell(cx, ry + rh - 1.0, 1.0, chars.bot, fg, bg, mods, frame);
            }
        }
        for row in j0..=j1 {
            let cy = ry + row as f32;
            self.glyph_cell(rx, cy, 1.0, chars.left, fg, bg, mods, frame);
            if rw > 1.0 {
                self.glyph_cell(rx + rw - 1.0, cy, 1.0, chars.right, fg, bg, mods, frame);
            }
        }
    }

    // ---- text & cell grids ------------------------------------------------------------------

    /// Paints an unshaped monospace `Text` run. When glyphs are non-overlapping, non-italic, and
    /// non-bold, batches all background fills first and then all glyph quads to avoid alternating
    /// SDF/Glyph draw calls on every character. Bold and italic glyphs can overhang into the next
    /// cell and must draw in per-cell order to match `oxiterm-fb`.
    #[allow(clippy::too_many_arguments)]
    fn mono_text(
        &mut self,
        origin: PointF,
        glyphs: &[Glyph],
        fg: AnsiColor,
        bg: AnsiColor,
        mods: Modifiers,
        frame: &mut FrameTarget<'_>,
    ) {
        let can_batch = !mods.italic && !mods.bold && mono_glyphs_non_overlapping(glyphs);
        if !can_batch {
            for glyph in glyphs {
                if fin(&[glyph.x, glyph.y, glyph.advance]) {
                    self.glyph_cell(
                        origin.x + glyph.x,
                        origin.y + glyph.y,
                        glyph.advance,
                        glyph.ch,
                        fg,
                        bg,
                        mods,
                        frame,
                    );
                }
            }
            return;
        }

        let bgc = color::bg(&bg);
        for glyph in glyphs {
            if fin(&[glyph.x, glyph.y, glyph.advance]) {
                self.push_fill(
                    RectF::new(origin.x + glyph.x, origin.y + glyph.y, glyph.advance, 1.0),
                    bgc,
                    frame,
                );
            }
        }

        let fgc = color::fg(&fg);
        let px = CELL_FONT_PX * self.scale as f32;
        let baseline_off = f64::from(self.atlas.mono_baseline_px()) * self.scale;
        for glyph in glyphs {
            if !fin(&[glyph.x, glyph.y, glyph.advance]) || glyph.ch == ' ' || glyph.ch == '\0' {
                continue;
            }
            let (x0, y0, _, _) =
                self.cell_edges(origin.x + glyph.x, origin.y + glyph.y, glyph.advance, 1.0);
            self.text_at(FACE_MONO, glyph.ch, None, px, x0, y0 + baseline_off, fgc, mods, frame);
        }

        if mods.underline {
            let thickness = (2.0 * self.scale).round().max(1.0);
            for glyph in glyphs {
                if !fin(&[glyph.x, glyph.y, glyph.advance]) || glyph.ch == ' ' || glyph.ch == '\0' {
                    continue;
                }
                let (x0, y0, x1, _) =
                    self.cell_edges(origin.x + glyph.x, origin.y + glyph.y, glyph.advance, 1.0);
                self.fill_frect(x0, y0 + self.ch - thickness, x1 - x0, thickness, fgc, frame);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn glyph_cell(
        &mut self,
        cx: f32,
        cy: f32,
        advance: f32,
        ch: char,
        fg: AnsiColor,
        bg: AnsiColor,
        mods: Modifiers,
        frame: &mut FrameTarget<'_>,
    ) {
        if !fin(&[cx, cy, advance]) {
            return;
        }
        self.push_fill(RectF::new(cx, cy, advance, 1.0), color::bg(&bg), frame);
        if ch == ' ' || ch == '\0' {
            return;
        }
        let (x0, y0, x1, _) = self.cell_edges(cx, cy, advance, 1.0);
        let width_px = x1 - x0;
        let fgc = color::fg(&fg);
        let base_y = y0 + f64::from(self.atlas.mono_baseline_px()) * self.scale;
        let px = CELL_FONT_PX * self.scale as f32;
        self.text_at(FACE_MONO, ch, None, px, x0, base_y, fgc, mods, frame);
        if mods.underline {
            let thickness = (2.0 * self.scale).round().max(1.0);
            self.fill_frect(x0, y0 + self.ch - thickness, width_px, thickness, fgc, frame);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text_at(
        &mut self,
        face: u8,
        ch: char,
        cluster: Option<&str>,
        px: f32,
        x_px: f64,
        base_y: f64,
        rgb: Rgb,
        mods: Modifiers,
        frame: &mut FrameTarget<'_>,
    ) {
        match cluster {
            Some(text) if text.chars().nth(MAX_CLUSTER_CHARS).is_none() => {
                let shaped_glyphs = self.atlas.cluster_glyphs_styled(face, text, px, mods.bold, mods.italic);
                for glyph in shaped_glyphs.iter() {
                    self.draw_glyph(
                        glyph.face,
                        glyph.gid,
                        px,
                        x_px + f64::from(glyph.dx),
                        base_y,
                        rgb,
                        glyph.synth_bold,
                        glyph.synth_italic,
                        frame,
                    );
                }
            }
            _ => {
                if let Some((resolved_face, gid, synth_bold, synth_italic)) =
                    self.atlas.char_glyph_styled(face, ch, mods.bold, mods.italic)
                {
                    self.draw_glyph(
                        resolved_face,
                        gid,
                        px,
                        x_px,
                        base_y,
                        rgb,
                        synth_bold,
                        synth_italic,
                        frame,
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_glyph(
        &mut self,
        face: u8,
        gid: u16,
        px: f32,
        x_px: f64,
        base_y: f64,
        rgb: Rgb,
        synth_bold: bool,
        synth_italic: bool,
        frame: &mut FrameTarget<'_>,
    ) {
        if !x_px.is_finite() || !base_y.is_finite() || frame.scissor().is_none() {
            return;
        }
        let (x_px, base_y) = (lim(x_px), lim(base_y));
        let steps = f64::from(SUBPIXEL_STEPS);
        let mut ix = x_px.floor() as i64;
        let mut sub = ((x_px - x_px.floor()) * steps).round() as u8;
        if sub >= SUBPIXEL_STEPS {
            ix += 1;
            sub = 0;
        }
        let by = base_y.round() as i64;

        let entry = match self.atlas.get_or_insert(
            self.ctx.queue(),
            face,
            gid,
            px,
            synth_bold,
            synth_italic,
            sub,
        ) {
            AtlasLookup::Hit(entry) => entry,
            AtlasLookup::Empty => return,
            AtlasLookup::Full => {
                // Flush pending draw calls that reference the current atlas texture before
                // growing or resetting the atlas into a new texture.
                self.flush_pass(frame.view, frame.width, frame.height, !frame.cleared, false);
                frame.cleared = true;
                let device = self.ctx.device();
                if !self.atlas.grow(device, &self.atlas_bind_group_layout) {
                    self.atlas.reset(device, &self.atlas_bind_group_layout);
                }
                match self.atlas.get_or_insert(
                    self.ctx.queue(),
                    face,
                    gid,
                    px,
                    synth_bold,
                    synth_italic,
                    sub,
                ) {
                    AtlasLookup::Hit(entry) => entry,
                    AtlasLookup::Empty | AtlasLookup::Full => return,
                }
            }
        };

        self.emit_glyph_quad(entry, ix, by, rgb, frame);
    }

    fn emit_glyph_quad(
        &mut self,
        entry: AtlasEntry,
        ix: i64,
        by: i64,
        rgb: Rgb,
        frame: &mut FrameTarget<'_>,
    ) {
        let dx = ix + i64::from(entry.left);
        let dy = by - i64::from(entry.top);
        let glyph_rect = IRect {
            x0: dx,
            y0: dy,
            x1: dx + i64::from(entry.width),
            y1: dy + i64::from(entry.height),
        };
        let visible = glyph_rect.intersect(frame.clip());
        if visible.x1 <= visible.x0 || visible.y1 <= visible.y0 {
            return;
        }
        let atlas_sz = self.atlas.size() as f32;
        let u0 = entry.atlas_x as f32 / atlas_sz;
        let v0 = entry.atlas_y as f32 / atlas_sz;
        let u1 = (entry.atlas_x + entry.width) as f32 / atlas_sz;
        let v1 = (entry.atlas_y + entry.height) as f32 / atlas_sz;

        self.push_glyph(
            GlyphInstance {
                pos_size: [dx as f32, dy as f32, entry.width as f32, entry.height as f32],
                uv_rect: [u0, v0, u1, v1],
                color: color::to_rgba_f32(rgb),
            },
            frame,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn shaped_line_glyphs(
        &mut self,
        origin: PointF,
        glyphs: &[Glyph],
        run: &ShapedRun,
        start: usize,
        end: usize,
        base_y: f64,
        px: f32,
        fgc: Rgb,
        mods: Modifiers,
        frame: &mut FrameTarget<'_>,
    ) {
        for (offset, glyph) in glyphs[start..end].iter().enumerate() {
            if !fin(&[glyph.x, glyph.advance]) {
                continue;
            }
            let cluster = run.cluster_of(start + offset);
            let text_blank = match cluster {
                Some(text) => text.chars().all(char::is_whitespace),
                None => glyph.ch.is_whitespace(),
            };
            if text_blank {
                continue;
            }
            let x_px = f64::from(origin.x + glyph.x) * self.cw;
            let face = run.face_of(start + offset).min(FACE_SANS);
            self.text_at(face, glyph.ch, cluster, px, x_px, base_y, fgc, mods, frame);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn shaped(
        &mut self,
        origin: PointF,
        glyphs: &[Glyph],
        run: &ShapedRun,
        fg: AnsiColor,
        bg: AnsiColor,
        mods: Modifiers,
        frame: &mut FrameTarget<'_>,
    ) {
        struct ShapedLine {
            start: usize,
            end: usize,
            top: f32,
            left: f32,
            right: f32,
        }

        let px = run.size_px * self.scale as f32;
        if !atlas::size_ok(px) || !fin(&[run.line_height, run.baseline]) {
            if px.is_finite() && px > atlas::MAX_GLYPH_PX {
                self.atlas.record_oversized_glyph(glyphs.len().max(1) as u64);
            }
            return;
        }
        let fgc = color::fg(&fg);
        let mut lines = Vec::new();
        let mut line_start = 0;
        while line_start < glyphs.len() {
            let mut line_end = line_start + 1;
            let first_y_bits = glyphs[line_start].y.to_bits();
            while line_end < glyphs.len() && glyphs[line_end].y.to_bits() == first_y_bits {
                line_end += 1;
            }
            let line = &glyphs[line_start..line_end];
            let top = origin.y + line[0].y;
            let left = origin.x + line[0].x;
            let right = line
                .iter()
                .filter(|g| fin(&[g.x, g.advance]))
                .map(|g| origin.x + g.x + g.advance)
                .fold(left, f32::max);
            if fin(&[top, left, right]) {
                lines.push(ShapedLine { start: line_start, end: line_end, top, left, right });
            }
            line_start = line_end;
        }

        let can_batch_lines = lines.len() > 1
            && run.line_height > 0.0
            && !mods.bold
            && !mods.italic
            && lines.windows(2).all(|w| w[1].top >= w[0].top + run.line_height);

        if can_batch_lines {
            if bg != AnsiColor::Reset {
                let bgc = color::bg(&bg);
                for ln in &lines {
                    self.push_fill(
                        RectF::new(ln.left, ln.top, ln.right - ln.left, run.line_height),
                        bgc,
                        frame,
                    );
                }
            }
            for ln in &lines {
                let base_y = f64::from(ln.top + run.baseline) * self.ch;
                self.shaped_line_glyphs(
                    origin, glyphs, run, ln.start, ln.end, base_y, px, fgc, mods, frame,
                );
            }
            if mods.underline {
                let pxf = f64::from(run.size_px) * self.scale;
                let thickness = (pxf * 0.06).max(1.0);
                for ln in &lines {
                    let base_y = f64::from(ln.top + run.baseline) * self.ch;
                    self.fill_frect(
                        f64::from(ln.left) * self.cw,
                        base_y + pxf * 0.12,
                        f64::from(ln.right - ln.left) * self.cw,
                        thickness,
                        fgc,
                        frame,
                    );
                }
            }
            return;
        }

        for ln in &lines {
            if bg != AnsiColor::Reset {
                self.push_fill(
                    RectF::new(ln.left, ln.top, ln.right - ln.left, run.line_height),
                    color::bg(&bg),
                    frame,
                );
            }
            let base_y = f64::from(ln.top + run.baseline) * self.ch;
            self.shaped_line_glyphs(
                origin, glyphs, run, ln.start, ln.end, base_y, px, fgc, mods, frame,
            );
            if mods.underline {
                let pxf = f64::from(run.size_px) * self.scale;
                let thickness = (pxf * 0.06).max(1.0);
                self.fill_frect(
                    f64::from(ln.left) * self.cw,
                    base_y + pxf * 0.12,
                    f64::from(ln.right - ln.left) * self.cw,
                    thickness,
                    fgc,
                    frame,
                );
            }
        }
    }

    fn grid_batched(
        &mut self,
        rect: RectF,
        cols: usize,
        slice: &[GridCell],
        has_underline: bool,
        frame: &mut FrameTarget<'_>,
    ) {
        let width_cache = UnicodeWidthCache::get();
        for (idx, cell) in slice.iter().enumerate() {
            if cell.skip {
                continue;
            }
            let raw_adv = width_cache.width(cell.ch);
            let adv = f32::from(if raw_adv == 0 { 1 } else { raw_adv });
            self.push_fill(
                RectF::new(rect.x + (idx % cols) as f32, rect.y + (idx / cols) as f32, adv, 1.0),
                color::bg(&cell.bg),
                frame,
            );
        }
        let px = CELL_FONT_PX * self.scale as f32;
        let baseline_off = f64::from(self.atlas.mono_baseline_px()) * self.scale;
        for (idx, cell) in slice.iter().enumerate() {
            if cell.skip || cell.ch == ' ' || cell.ch == '\0' {
                continue;
            }
            let raw_adv = width_cache.width(cell.ch);
            let adv = f32::from(if raw_adv == 0 { 1 } else { raw_adv });
            let cx = rect.x + (idx % cols) as f32;
            let cy = rect.y + (idx / cols) as f32;
            let (x0, y0, _, _) = self.cell_edges(cx, cy, adv, 1.0);
            self.text_at(
                FACE_MONO,
                cell.ch,
                None,
                px,
                x0,
                y0 + baseline_off,
                color::fg(&cell.fg),
                cell.mods,
                frame,
            );
        }
        if has_underline {
            let thickness = (2.0 * self.scale).round().max(1.0);
            for (idx, cell) in slice.iter().enumerate() {
                if cell.skip || !cell.mods.underline || cell.ch == ' ' || cell.ch == '\0' {
                    continue;
                }
                let raw_adv = width_cache.width(cell.ch);
                let adv = f32::from(if raw_adv == 0 { 1 } else { raw_adv });
                let cx = rect.x + (idx % cols) as f32;
                let cy = rect.y + (idx / cols) as f32;
                let (x0, y0, x1, _) = self.cell_edges(cx, cy, adv, 1.0);
                self.fill_frect(
                    x0,
                    y0 + self.ch - thickness,
                    x1 - x0,
                    thickness,
                    color::fg(&cell.fg),
                    frame,
                );
            }
        }
    }

    fn grid(&mut self, rect: RectF, cells: &[GridCell], frame: &mut FrameTarget<'_>) {
        let cols = rect.w.max(0.0) as usize;
        if cols == 0 {
            return;
        }
        let max_cells = cols.saturating_mul(rect.h.max(0.0) as usize);
        let slice = &cells[..cells.len().min(max_cells)];
        if slice.is_empty() {
            return;
        }

        // Batch backgrounds -> glyphs -> underlines when no cell is bold/italic and no wide cell
        // overlaps a subsequent non-skipped cell on the same row (F-08, preserves bold/italic
        // per-cell overhang parity with oxiterm-fb).
        let mut can_batch = true;
        let mut has_underline = false;
        let width_cache = UnicodeWidthCache::get();
        let mut cur_row = usize::MAX;
        let mut next_free_col = 0usize;
        for (idx, cell) in slice.iter().enumerate() {
            let row = idx / cols;
            let col = idx % cols;
            if row != cur_row {
                cur_row = row;
                next_free_col = 0;
            }
            if cell.skip {
                continue;
            }
            if cell.mods.bold || cell.mods.italic || col < next_free_col {
                can_batch = false;
                break;
            }
            if cell.mods.underline {
                has_underline = true;
            }
            let raw_adv = width_cache.width(cell.ch);
            let adv = usize::from(if raw_adv == 0 { 1 } else { raw_adv });
            next_free_col = col.saturating_add(adv);
        }

        if can_batch {
            self.grid_batched(rect, cols, slice, has_underline, frame);
            return;
        }

        for (idx, cell) in slice.iter().enumerate() {
            if cell.skip {
                continue;
            }
            let raw_adv = width_cache.width(cell.ch);
            let adv = f32::from(if raw_adv == 0 { 1 } else { raw_adv });
            self.glyph_cell(
                rect.x + (idx % cols) as f32,
                rect.y + (idx / cols) as f32,
                adv,
                cell.ch,
                cell.fg,
                cell.bg,
                cell.mods,
                frame,
            );
        }
    }
}

struct BufferUnmapGuard<'a>(&'a wgpu::Buffer);

impl Drop for BufferUnmapGuard<'_> {
    fn drop(&mut self) {
        self.0.unmap();
    }
}

fn validate_target_view(
    view: &wgpu::TextureView,
    width: u32,
    height: u32,
    expected: wgpu::TextureFormat,
) -> Result<(), GpuError> {
    let tex = view.texture();
    if tex.format() != expected {
        return Err(GpuError::InvalidTarget(format!(
            "target texture format {:?} does not match expected {:?}",
            tex.format(),
            expected
        )));
    }
    if !tex.usage().contains(wgpu::TextureUsages::RENDER_ATTACHMENT) {
        return Err(GpuError::InvalidTarget(
            "target texture is missing RENDER_ATTACHMENT usage".into(),
        ));
    }
    if tex.sample_count() != 1 {
        return Err(GpuError::InvalidTarget(format!(
            "target texture sample_count {} is unsupported (expected 1)",
            tex.sample_count()
        )));
    }
    if tex.dimension() != wgpu::TextureDimension::D2 {
        return Err(GpuError::InvalidTarget(format!(
            "target texture dimension {:?} is unsupported (expected D2)",
            tex.dimension()
        )));
    }
    if tex.width() != width || tex.height() != height {
        return Err(GpuError::InvalidTarget(format!(
            "target texture dimensions {}x{} do not match requested render size {width}x{height}",
            tex.width(),
            tex.height()
        )));
    }
    Ok(())
}

pub(crate) fn alpha_blend_state() -> wgpu::BlendState {
    wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
    }
}

fn premultiplied_blend_state() -> wgpu::BlendState {
    wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
    }
}

fn create_globals_resources(
    device: &wgpu::Device,
) -> (wgpu::Buffer, wgpu::BindGroupLayout, wgpu::BindGroup) {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("oxiterm-gpu-globals"),
        size: std::mem::size_of::<GlobalsUniform>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("oxiterm-gpu-globals-bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("oxiterm-gpu-globals-bg"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
    });
    (buffer, layout, bind_group)
}

fn create_atlas_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("oxiterm-gpu-atlas-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

fn create_sdf_pipeline(
    device: &wgpu::Device,
    globals_bgl: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("oxiterm-gpu-sdf-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/sdf.wgsl").into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("oxiterm-gpu-sdf-pl"),
        bind_group_layouts: &[Some(globals_bgl)],
        immediate_size: 0,
    });
    let attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("oxiterm-gpu-sdf-pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<SdfInstance>() as wgpu::BufferAddress,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attrs,
            })],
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
                blend: Some(alpha_blend_state()),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_glyph_pipeline(
    device: &wgpu::Device,
    globals_bgl: &wgpu::BindGroupLayout,
    atlas_bgl: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("oxiterm-gpu-glyph-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/glyph.wgsl").into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("oxiterm-gpu-glyph-pl"),
        bind_group_layouts: &[Some(globals_bgl), Some(atlas_bgl)],
        immediate_size: 0,
    });
    let attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("oxiterm-gpu-glyph-pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<GlyphInstance>() as wgpu::BufferAddress,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attrs,
            })],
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
                blend: Some(alpha_blend_state()),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_path_tile_bgl(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let min_size =
        NonZeroU64::new(std::mem::size_of::<PathTileUniform>() as u64).expect("non-zero");
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("oxiterm-gpu-path-tile-bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: Some(min_size),
            },
            count: None,
        }],
    })
}

fn create_path_pipeline(
    device: &wgpu::Device,
    path_tile_bgl: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("oxiterm-gpu-path-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/path.wgsl").into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("oxiterm-gpu-path-pl"),
        bind_group_layouts: &[Some(path_tile_bgl)],
        immediate_size: 0,
    });
    let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("oxiterm-gpu-path-pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<PathVertex>() as wgpu::BufferAddress,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attrs,
            })],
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
                blend: Some(alpha_blend_state()),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_composite_pipeline(
    device: &wgpu::Device,
    path_tile_bgl: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("oxiterm-gpu-composite-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/composite.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("oxiterm-gpu-composite-bgl"),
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
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("oxiterm-gpu-composite-pl"),
        bind_group_layouts: &[Some(&bgl), Some(path_tile_bgl)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("oxiterm-gpu-composite-pipeline"),
        layout: Some(&layout),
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
                blend: Some(premultiplied_blend_state()),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    (bgl, pipeline)
}

fn ensure_gpu_buffer(
    device: &wgpu::Device,
    slot: &mut Option<(wgpu::Buffer, usize)>,
    needed: usize,
    stride: usize,
    usage: wgpu::BufferUsages,
    label: &str,
) {
    if let Some((_, cap)) = slot {
        if *cap >= needed {
            return;
        }
    }
    let max_cap = ((device.limits().max_buffer_size / stride as u64) as usize).max(1);
    let cap = needed.next_power_of_two().max(256).min(max_cap);
    let size = (cap * stride) as u64;
    if let Some((old, _)) = slot.take() {
        old.destroy();
    }
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    });
    *slot = Some((buf, cap));
}

fn shrink_buf_pair<T>(
    gpu_buf: &mut Option<(wgpu::Buffer, usize)>,
    cpu_vec: &mut Vec<T>,
    frame_peak: usize,
    low_frames: &mut u32,
) -> bool {
    let cap = gpu_buf.as_ref().map_or(0, |(_, c)| *c).max(cpu_vec.capacity());
    if cap > MIN_RETAINED_CAP && frame_peak < cap / 4 {
        *low_frames += 1;
        if *low_frames >= SHRINK_AFTER_LOW_FRAMES {
            let target = frame_peak.next_power_of_two().max(MIN_RETAINED_CAP);
            let mut shrunk = false;
            if gpu_buf.as_ref().is_some_and(|(_, c)| *c > target) {
                if let Some((buf, _)) = gpu_buf.take() {
                    buf.destroy();
                }
                shrunk = true;
            }
            if cpu_vec.capacity() > target {
                *cpu_vec = Vec::with_capacity(target);
            }
            *low_frames = 0;
            return shrunk;
        }
    } else {
        *low_frames = 0;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxiterm_proto::dom::NodeId;

    fn test_ctx() -> Option<Arc<GpuContext>> {
        match GpuContext::new_headless() {
            Ok(c) => Some(Arc::new(c)),
            Err(GpuError::NoAdapter(msg)) => {
                eprintln!("SKIP sink unit test: {msg}");
                None
            }
            Err(other) => panic!("GPU context init failed unexpectedly: {other}"),
        }
    }

    #[test]
    fn gpu_sink_and_atlas_are_send() {
        fn assert_send<T: Send>() {}
        assert_send::<GpuContext>();
        assert_send::<GlyphAtlas>();
        assert_send::<GpuSink>();
    }

    #[test]
    fn multipass_instance_cap_split_matches_single_pass() {
        let Some(ctx) = test_ctx() else { return };
        let mut items = Vec::new();
        for i in 0..24u32 {
            items.push(DisplayItem::Fill {
                node: NodeId(i + 1),
                rect: RectF::new((i % 8) as f32 * 1.5, (i / 8) as f32 * 1.5, 1.2, 1.2),
                radius: 0.2,
                fg: AnsiColor::Reset,
                bg: AnsiColor::TrueColor((i * 10) as u8, 120, 220),
            });
        }
        items.push(DisplayItem::Text {
            node: NodeId(100),
            origin: PointF { x: 0.5, y: 0.5 },
            clip: RectF::new(0.0, 0.0, 14.0, 5.0),
            glyphs: "SplitPassTest!"
                .chars()
                .enumerate()
                .map(|(i, ch)| Glyph { x: i as f32, y: 0.0, ch, advance: 1.0 })
                .collect(),
            fg: AnsiColor::TrueColor(255, 255, 255),
            bg: AnsiColor::Reset,
            mods: Modifiers::default(),
            shaped: None,
        });
        let list = DisplayList { items };

        let mut single = GpuSink::new(Arc::clone(&ctx), 1.0);
        let ref_img = single.render_cells(&list, 14, 5).unwrap();
        assert_eq!(single.last_stats().passes, 1);

        let mut split = GpuSink::new(ctx, 1.0);
        split.max_sdf_per_pass = 5;
        split.max_glyph_per_pass = 4;
        let split_img = split.render_cells(&list, 14, 5).unwrap();
        assert!(split.last_stats().passes >= 5, "expected multi-pass split, got {:?}", split.last_stats());
        assert_eq!(split_img, ref_img, "multi-pass split must be byte-identical to single-pass");
    }

    #[test]
    fn oversized_instance_buffers_shrink_after_low_usage_frames() {
        let Some(ctx) = test_ctx() else { return };
        let mut sink = GpuSink::new(ctx, 1.0);
        let big: Vec<DisplayItem> = (0..10_000u32)
            .map(|i| DisplayItem::Fill {
                node: NodeId(1),
                rect: RectF::new((i % 50) as f32 * 0.2, (i / 50) as f32 * 0.02, 0.2, 0.2),
                radius: 0.0,
                fg: AnsiColor::Reset,
                bg: AnsiColor::TrueColor((i & 255) as u8, 40, 80),
            })
            .collect();
        let _ = sink.render_cells(&DisplayList { items: big }, 12, 6).unwrap();
        let peak_vec_cap = sink.sdf_instances.capacity();
        let peak_buf_cap = sink.sdf_buf.as_ref().map_or(0, |(_, c)| *c);
        assert!(peak_buf_cap >= MAX_INSTANCES_PER_PASS, "expected grown GPU buffer, got {peak_buf_cap}");
        assert!(peak_vec_cap >= MAX_INSTANCES_PER_PASS, "expected grown CPU Vec, got {peak_vec_cap}");

        let small = DisplayList {
            items: vec![DisplayItem::Fill {
                node: NodeId(1),
                rect: RectF::new(0.0, 0.0, 2.0, 1.0),
                radius: 0.0,
                fg: AnsiColor::Reset,
                bg: AnsiColor::TrueColor(10, 20, 30),
            }],
        };
        for _ in 0..SHRINK_AFTER_LOW_FRAMES {
            let _ = sink.render_cells(&small, 12, 6).unwrap();
        }
        assert!(
            sink.sdf_instances.capacity() <= MIN_RETAINED_CAP,
            "CPU Vec did not shrink: cap={}",
            sink.sdf_instances.capacity()
        );
        assert!(sink.sdf_buf.is_none(), "oversized GPU buffer should be released after low-usage frames");

        // Next small frame reallocates only the small capacity.
        let _ = sink.render_cells(&small, 12, 6).unwrap();
        let new_buf_cap = sink.sdf_buf.as_ref().map_or(0, |(_, c)| *c);
        assert!(new_buf_cap <= MIN_RETAINED_CAP, "reallocated GPU buffer too large: {new_buf_cap}");
    }
}
