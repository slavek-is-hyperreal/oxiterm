//! CPU-rasterized glyph atlas packed with `etagere` into an `R8Unorm` GPU texture.
//!
//! Uses the exact same bundled fonts (`FontBundle::bundled_faces()`),
//! `swash` outline rasterizer (quarter-pixel horizontal subpixel phases, synthetic bold/italic
//! only when a style slot is absent), and `oxiterm-renderer` cluster `Shaper` as `oxiterm-fb` so
//! GPU text matches CPU reference rendering pixel-for-pixel.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use etagere::{size2, AtlasAllocator};
use oxiterm_renderer::render::display_list::{FACE_MONO, FACE_SANS};
use oxiterm_renderer::text::bundle::{FontBundle, MONO_ID, SANS_ID};
use oxiterm_renderer::text::shaping::Shaper;
use swash::scale::outline::Outline;
use swash::scale::{image::Image, Render, ScaleContext, Source};
use swash::zeno::{Angle, Format, Mask, Origin, Placement, Point, Transform, Vector, Verb};
use swash::FontRef;

/// Subpixel phases of the x origin (quarter pixels), matching `oxiterm-fb`.
pub const SUBPIXEL_STEPS: u8 = 4;
/// Initial atlas texture side length in pixels (1024x1024 `R8Unorm` = 1 MiB).
pub const INITIAL_ATLAS_SIZE: u32 = 1024;
/// Maximum atlas texture side length (capped further by device `max_texture_dimension_2d`).
pub const MAX_ATLAS_SIZE: u32 = 2048;
/// Smallest glyph pixel size rasterized or shaped.
pub const MIN_GLYPH_PX: f32 = 0.5;
/// Largest glyph pixel size rasterized or shaped (512 px).
///
/// Known accepted limit (Stage 5.2 B-09, Stage 5.6): runs whose scaled size (`size_px * scale`)
/// exceeds `512.0` px are skipped rather than allocated in the 2048x2048 atlas, matching
/// `oxiterm-fb` (`MAX_GLYPH_PX = 512`). Skipped runs are counted in
/// [`GlyphAtlas::dropped_oversized_glyphs`] and [`crate::FrameStats::dropped_oversized_glyphs`].
pub const MAX_GLYPH_PX: f32 = 512.0;
/// Longest cluster text re-shaped; longer ones fall back to their first char.
pub const MAX_CLUSTER_CHARS: usize = 64;
/// Synthetic bold strength as a fraction of pixel size (matches `oxiterm-fb`).
pub const BOLD_STRENGTH: f32 = 0.035;
/// Synthetic italic slant in degrees (matches `oxiterm-fb`).
pub const ITALIC_DEGREES: f32 = 14.0;
/// Byte budget for the CPU cluster cache before clearing.
const CLUSTER_CACHE_BUDGET: usize = 8 << 20;
const CLUSTER_ENTRY_OVERHEAD: usize = 96;
/// Byte budget for the glyph entry map (mirrors `oxiterm-fb`'s bounded cache design).
pub const ENTRY_CACHE_BUDGET: usize = 16 << 20;
const MASK_ENTRY_OVERHEAD: usize = 96;
/// Hard upper bound on cached visible glyph entries before triggering an atlas flush + reset.
const MAX_ATLAS_ENTRIES: usize = 65_536;
/// Small bounded set of blank/outline-less glyph keys so repeated zero-width lookups stay fast
/// without unbounded growth across distinct sizes.
const MAX_EMPTY_ENTRIES: usize = 512;
/// 1 px zero border on each side of every packed glyph to prevent neighbour bleed.
const GLYPH_PAD: u32 = 1;

/// Returns `true` for a pixel size the atlas will rasterize or shape.
pub fn size_ok(px: f32) -> bool {
    px.is_finite() && (MIN_GLYPH_PX..=MAX_GLYPH_PX).contains(&px)
}

/// One shaped glyph within a multi-char cluster.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClusterGlyph {
    pub face: u8,
    pub gid: u16,
    /// Horizontal offset from the cluster origin in px.
    pub dx: f32,
    pub synth_bold: bool,
    pub synth_italic: bool,
}

/// Placement and atlas pixel coordinates of a cached glyph mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtlasEntry {
    /// Horizontal bearing from pen origin to left edge of mask (px).
    pub left: i32,
    /// Vertical bearing from baseline up to top edge of mask (px).
    pub top: i32,
    /// Mask width in pixels (excluding padding).
    pub width: u32,
    /// Mask height in pixels (excluding padding).
    pub height: u32,
    /// X coordinate of the mask's top-left pixel inside the atlas texture.
    pub atlas_x: u32,
    /// Y coordinate of the mask's top-left pixel inside the atlas texture.
    pub atlas_y: u32,
}

/// Outcome of requesting a glyph in the atlas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtlasLookup {
    /// Glyph is resident in the atlas (newly uploaded or cache hit).
    Hit(AtlasEntry),
    /// Glyph has no visible outline (e.g. whitespace or empty glyph).
    Empty,
    /// The atlas texture has no space left for this glyph; caller should grow or flush+reset.
    Full,
}

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct MaskKey {
    face: u8,
    gid: u16,
    size_bits: u32,
    bold: bool,
    italic: bool,
    sub: u8,
}

fn base_id(face: u8) -> &'static str {
    if face == FACE_SANS { SANS_ID } else { MONO_ID }
}

/// Cluster cache key: `(face, bold, italic, text, size bits)`.
type ClusterKey = (u8, bool, bool, Box<str>, u32);

/// Dynamic GPU glyph atlas backed by `etagere`, `swash`, and an `R8Unorm` `wgpu::Texture`.
pub struct GlyphAtlas {
    fonts: Vec<FontRef<'static>>,
    scale_ctx: ScaleContext,
    shaper: Shaper,
    mono_baseline_px: f32,

    atlas_size: u32,
    max_atlas_size: u32,
    allocator: AtlasAllocator,
    texture: wgpu::Texture,
    sampler: wgpu::Sampler,
    bind_group: wgpu::BindGroup,

    entries: HashMap<MaskKey, AtlasEntry>,
    entry_bytes: usize,
    empty_glyphs: HashSet<MaskKey>,
    clusters: HashMap<ClusterKey, Arc<[ClusterGlyph]>>,
    cluster_bytes: usize,

    hits: u64,
    misses: u64,
    resets: u64,
    dropped_oversized_glyphs: u64,
}

impl GlyphAtlas {
    /// Creates a new glyph atlas texture and bind group on `device`.
    pub fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> Self {
        let mut shaper = Shaper::new(FontBundle::shaper_bytes()).expect("bundled faces shape");
        let mono_baseline_px = shaper
            .shape_paragraphs(FACE_MONO as usize, "M", 16.0, 20.0, false, false)
            .into_iter()
            .next()
            .flatten()
            .map(|p| p.baseline_off)
            .expect("mono baseline");
        let fonts = FontBundle::bundled_faces()
            .iter()
            .map(|f| FontRef::from_index(f.bytes, 0).expect("bundled face parses"))
            .collect();

        let max_dim = device.limits().max_texture_dimension_2d;
        let max_atlas_size = MAX_ATLAS_SIZE.min(max_dim).max(256);
        let atlas_size = INITIAL_ATLAS_SIZE.min(max_atlas_size);

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("oxiterm-glyph-atlas-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            // Nearest sampling keeps pixel-aligned swash masks crisp and 1:1 with oxiterm-fb.
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let (texture, bind_group) = create_atlas_texture(device, layout, &sampler, atlas_size);
        let allocator = AtlasAllocator::new(size2(atlas_size.cast_signed(), atlas_size.cast_signed()));

        Self {
            fonts,
            scale_ctx: ScaleContext::new(),
            shaper,
            mono_baseline_px,
            atlas_size,
            max_atlas_size,
            allocator,
            texture,
            sampler,
            bind_group,
            entries: HashMap::new(),
            entry_bytes: 0,
            empty_glyphs: HashSet::new(),
            clusters: HashMap::new(),
            cluster_bytes: 0,
            hits: 0,
            misses: 0,
            resets: 0,
            dropped_oversized_glyphs: 0,
        }
    }

    /// Distance from the top of a cell to the baseline of default (16 px, 20 px line) mono text.
    pub fn mono_baseline_px(&self) -> f32 {
        self.mono_baseline_px
    }

    /// Current square side length of the atlas texture in pixels.
    pub fn size(&self) -> u32 {
        self.atlas_size
    }

    /// Current GPU bind group (`@binding(0)` texture view + `@binding(1)` sampler).
    pub fn bind_group(&self) -> &wgpu::BindGroup {
        &self.bind_group
    }

    /// Number of glyph entries currently cached.
    pub fn glyph_count(&self) -> usize {
        self.entries.len()
    }

    /// Cache hit counter (for diagnostics and tests).
    pub fn hits(&self) -> u64 {
        self.hits
    }

    /// Cache miss counter (for diagnostics and tests).
    pub fn misses(&self) -> u64 {
        self.misses
    }

    /// Number of atlas clears/resizes performed.
    pub fn resets(&self) -> u64 {
        self.resets
    }

    /// Cumulative number of glyphs/runs dropped because their scaled pixel size exceeded
    /// [`MAX_GLYPH_PX`] (512 px).
    pub fn dropped_oversized_glyphs(&self) -> u64 {
        self.dropped_oversized_glyphs
    }

    pub(crate) fn record_oversized_glyph(&mut self, count: u64) {
        self.dropped_oversized_glyphs = self.dropped_oversized_glyphs.saturating_add(count);
    }

    /// Returns `true` if the atlas can still double in size before hitting `max_atlas_size`.
    pub fn can_grow(&self) -> bool {
        self.atlas_size < self.max_atlas_size
    }

    /// Doubles the atlas size (up to `max_atlas_size`), recreating a zero-initialised texture and
    /// clearing all entries. Returns `false` if already at maximum size.
    pub fn grow(&mut self, device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> bool {
        if !self.can_grow() {
            return false;
        }
        let next = (self.atlas_size.saturating_mul(2)).min(self.max_atlas_size);
        self.atlas_size = next;
        self.reset(device, layout);
        true
    }

    /// Clears all cached glyphs and allocates a fresh zero-initialised GPU atlas texture.
    pub fn reset(&mut self, device: &wgpu::Device, layout: &wgpu::BindGroupLayout) {
        let (texture, bind_group) =
            create_atlas_texture(device, layout, &self.sampler, self.atlas_size);
        self.texture.destroy();
        self.texture = texture;
        self.bind_group = bind_group;
        self.allocator =
            AtlasAllocator::new(size2(self.atlas_size.cast_signed(), self.atlas_size.cast_signed()));
        if self.entries.capacity() > 4096 {
            self.entries = HashMap::new();
        } else {
            self.entries.clear();
        }
        self.entry_bytes = 0;
        self.empty_glyphs.clear();
        self.resets += 1;
    }

    fn lookup_cmap(&self, slot: usize, ch: char) -> u16 {
        self.fonts.get(slot).map_or(0, |f| f.charmap().map(ch))
    }

    /// Maps one character for `(face, bold, italic)` to `(font_slot, glyph_id, synth_bold,
    /// synth_italic)`, checking the resolved styled slot, then the base family Regular slot, then
    /// the other bundled family. Returns `None` when neither family contains the character.
    pub fn char_glyph_styled(
        &self,
        face: u8,
        ch: char,
        bold: bool,
        italic: bool,
    ) -> Option<(u8, u16, bool, bool)> {
        let face = face.min(FACE_SANS);
        let r = FontBundle::resolve_face(base_id(face), bold, italic);
        let g = self.lookup_cmap(r.index, ch);
        if g != 0 {
            return Some((r.index as u8, g, r.synth_bold, r.synth_italic));
        }
        if r.index != face as usize {
            let g = self.lookup_cmap(face as usize, ch);
            if g != 0 {
                return Some((face, g, bold, italic));
            }
        }
        let other = 1 - face;
        let ro = FontBundle::resolve_face(base_id(other), bold, italic);
        let g = self.lookup_cmap(ro.index, ch);
        if g != 0 {
            return Some((ro.index as u8, g, ro.synth_bold, ro.synth_italic));
        }
        if ro.index != other as usize {
            let g = self.lookup_cmap(other as usize, ch);
            if g != 0 {
                return Some((other, g, bold, italic));
            }
        }
        None
    }

    /// Maps one character to `(face, glyph_id)` in Regular style using the requested face then the
    /// other bundled face. Returns `None` when neither face contains the character.
    pub fn char_glyph(&self, face: u8, ch: char) -> Option<(u8, u16)> {
        self.char_glyph_styled(face, ch, false, false).map(|(f, g, _, _)| (f, g))
    }

    /// Shapes a multi-character cluster (e.g. ligature or combining mark) at `size_px` for
    /// `(face, bold, italic)`.
    pub fn cluster_glyphs_styled(
        &mut self,
        face: u8,
        text: &str,
        size_px: f32,
        bold: bool,
        italic: bool,
    ) -> Arc<[ClusterGlyph]> {
        let face = face.min(FACE_SANS);
        if !size_ok(size_px) || text.is_empty() || text.chars().nth(MAX_CLUSTER_CHARS).is_some() {
            return Arc::from([]);
        }
        let key = (face, bold, italic, Box::<str>::from(text), size_px.to_bits());
        if let Some(c) = self.clusters.get(&key) {
            return c.clone();
        }
        let resolved = FontBundle::resolve_face(base_id(face), bold, italic);
        let paras = self.shaper.shape_paragraphs(resolved.index, text, size_px, size_px * 1.25, bold, italic);
        let bundled = FontBundle::bundled_faces();
        let glyphs: Vec<ClusterGlyph> = paras.into_iter().next().flatten().map_or_default(|p| {
            p.glyphs
                .iter()
                .filter(|g| g.glyph_id != 0)
                .map(|g| {
                    let slot = if g.font < self.fonts.len() { g.font } else { resolved.index };
                    let bf = &bundled[slot];
                    ClusterGlyph {
                        face: slot as u8,
                        gid: g.glyph_id,
                        dx: g.x,
                        synth_bold: bold && !bf.bold,
                        synth_italic: italic && !bf.italic,
                    }
                })
                .collect()
        });
        let arc: Arc<[ClusterGlyph]> = glyphs.into();
        let cost = CLUSTER_ENTRY_OVERHEAD + text.len() + arc.len() * std::mem::size_of::<ClusterGlyph>();
        if self.cluster_bytes.saturating_add(cost) > CLUSTER_CACHE_BUDGET {
            self.clusters.clear();
            self.cluster_bytes = 0;
        }
        self.cluster_bytes += cost;
        self.clusters.insert(key, arc.clone());
        arc
    }

    /// Shapes a multi-character cluster at `size_px` in Regular style.
    pub fn cluster_glyphs(&mut self, face: u8, text: &str, size_px: f32) -> Arc<[ClusterGlyph]> {
        self.cluster_glyphs_styled(face, text, size_px, false, false)
    }

    fn remember_empty(&mut self, key: MaskKey) {
        if self.empty_glyphs.len() >= MAX_EMPTY_ENTRIES {
            self.empty_glyphs.clear();
        }
        self.empty_glyphs.insert(key);
    }

    /// Looks up or rasterizes + uploads a glyph mask into the GPU atlas.
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_insert(
        &mut self,
        queue: &wgpu::Queue,
        face: u8,
        gid: u16,
        size_px: f32,
        bold: bool,
        italic: bool,
        sub: u8,
    ) -> AtlasLookup {
        if !size_ok(size_px) {
            if size_px.is_finite() && size_px > MAX_GLYPH_PX {
                self.record_oversized_glyph(1);
            }
            return AtlasLookup::Empty;
        }
        let max_face = self.fonts.len().saturating_sub(1) as u8;
        let face = face.min(max_face);
        let key = MaskKey { face, gid, size_bits: size_px.to_bits(), bold, italic, sub };
        if let Some(entry) = self.entries.get(&key) {
            self.hits += 1;
            return AtlasLookup::Hit(*entry);
        }
        if self.empty_glyphs.contains(&key) {
            self.hits += 1;
            return AtlasLookup::Empty;
        }

        // Rasterize with swash identically to oxiterm-fb.
        let Some((p, data)) = rasterize_glyph(&mut self.scale_ctx, self.fonts[face as usize], gid, size_px, bold, italic, sub) else {
            self.misses += 1;
            self.remember_empty(key);
            return AtlasLookup::Empty;
        };

        let padded_w = p.width.saturating_add(GLYPH_PAD * 2);
        let padded_h = p.height.saturating_add(GLYPH_PAD * 2);
        if padded_w > self.atlas_size || padded_h > self.atlas_size {
            // Single glyph exceeds current atlas dimension; caller may grow or skip.
            return if self.can_grow() && padded_w <= self.max_atlas_size && padded_h <= self.max_atlas_size {
                AtlasLookup::Full
            } else {
                self.misses += 1;
                self.remember_empty(key);
                AtlasLookup::Empty
            };
        }

        // Enforce entry-count and metadata-byte budgets so the map never grows without bound.
        if !self.entries.is_empty()
            && (self.entries.len() >= MAX_ATLAS_ENTRIES
                || self.entry_bytes.saturating_add(MASK_ENTRY_OVERHEAD) > ENTRY_CACHE_BUDGET)
        {
            return AtlasLookup::Full;
        }

        let Some(alloc) =
            self.allocator.allocate(size2(padded_w.cast_signed(), padded_h.cast_signed()))
        else {
            return AtlasLookup::Full;
        };

        let atlas_x = (alloc.rectangle.min.x as u32) + GLYPH_PAD;
        let atlas_y = (alloc.rectangle.min.y as u32) + GLYPH_PAD;

        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: atlas_x, y: atlas_y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(p.width),
                rows_per_image: Some(p.height),
            },
            wgpu::Extent3d { width: p.width, height: p.height, depth_or_array_layers: 1 },
        );

        let entry = AtlasEntry {
            left: p.left,
            top: p.top,
            width: p.width,
            height: p.height,
            atlas_x,
            atlas_y,
        };
        self.misses += 1;
        self.entry_bytes = self.entry_bytes.saturating_add(MASK_ENTRY_OVERHEAD);
        self.entries.insert(key, entry);
        AtlasLookup::Hit(entry)
    }
}

fn rasterize_glyph(
    scale_ctx: &mut ScaleContext,
    font: FontRef<'_>,
    gid: u16,
    size_px: f32,
    bold: bool,
    italic: bool,
    sub: u8,
) -> Option<(Placement, Vec<u8>)> {
    let mut scaler = scale_ctx.builder(font).size(size_px).hint(false).build();
    let offset = Vector::new(f32::from(sub) / f32::from(SUBPIXEL_STEPS), 0.0);
    if bold {
        // swash's `LayerMut::embolden` computes a single winding across the flat point buffer, so
        // cross-contour jumps can flip the sign on narrow multi-part glyphs (e.g. Mono 'i') and
        // shrink them inward. Embolden per contour using the summed closed-contour signed area.
        let mut outline = Outline::new();
        if !scaler.scale_outline_into(gid, &mut outline) {
            return None;
        }
        embolden_outline(&mut outline, size_px * BOLD_STRENGTH);
        if italic {
            outline.transform(&Transform::skew(
                Angle::from_degrees(ITALIC_DEGREES),
                Angle::from_degrees(0.0),
            ));
        }
        let mut data = Vec::new();
        let p = Mask::new(outline.path())
            .format(Format::Alpha)
            .origin(Origin::BottomLeft)
            .offset(offset)
            .render_offset(offset)
            .inspect(|fmt, w, h| data.resize(fmt.buffer_size(w, h), 0))
            .render_into(&mut data[..], None);
        return (p.width > 0 && p.height > 0).then_some((p, data));
    }
    let mut render = Render::new(&[Source::Outline]);
    render.format(Format::Alpha).offset(offset);
    if italic {
        render.transform(Some(Transform::skew(
            Angle::from_degrees(ITALIC_DEGREES),
            Angle::from_degrees(0.0),
        )));
    }
    let mut image = Image::new();
    if !render.render_into(&mut scaler, gid, &mut image) {
        return None;
    }
    let p = image.placement;
    (p.width > 0 && p.height > 0).then_some((p, image.data))
}

fn contour_signed_area(points: &[Point]) -> f32 {
    if points.is_empty() {
        return 0.0;
    }
    let mut area = 0.0f32;
    let mut prev = points[points.len() - 1];
    for &cur in points {
        area += (cur.y - prev.y) * (cur.x + prev.x);
        prev = cur;
    }
    area
}

#[allow(clippy::many_single_char_names)]
fn embolden_contour(points: &mut [Point], winding: u8, strength: f32) {
    if points.is_empty() || strength == 0.0 {
        return;
    }
    let last = points.len() - 1;
    let mut i = last;
    let mut j = 0;
    let mut k = usize::MAX;
    let mut out_len;
    let mut in_len = 0.0f32;
    let mut anchor_len = 0.0f32;
    let mut anchor = Point::ZERO;
    let mut out;
    let mut in_ = Point::ZERO;
    while j != i && i != k {
        if j == k {
            out = anchor;
            out_len = anchor_len;
        } else {
            out = points[j] - points[i];
            out_len = out.length();
            if out_len == 0.0 {
                j = if j < last { j + 1 } else { 0 };
                continue;
            }
            let s = 1.0 / out_len;
            out.x *= s;
            out.y *= s;
        }
        if in_len == 0.0 {
            i = j;
        } else {
            if k == usize::MAX {
                k = i;
                anchor = in_;
                anchor_len = in_len;
            }
            let mut d = (in_.x * out.x) + (in_.y * out.y);
            let shift = if d > -0.9396 {
                d += 1.0;
                let mut sx = in_.y + out.y;
                let mut sy = in_.x + out.x;
                if winding == 0 {
                    sx = -sx;
                } else {
                    sy = -sy;
                }
                let mut q = (out.x * in_.y) - (out.y * in_.x);
                if winding == 0 {
                    q = -q;
                }
                let l = in_len.min(out_len);
                if strength * q <= l * d {
                    sx = sx * strength / d;
                    sy = sy * strength / d;
                } else {
                    sx = sx * l / q;
                    sy = sy * l / q;
                }
                Point::new(sx, sy)
            } else {
                Point::ZERO
            };
            while i != j {
                points[i].x += strength + shift.x;
                points[i].y += strength + shift.y;
                i = if i < last { i + 1 } else { 0 };
            }
        }
        in_ = out;
        in_len = out_len;
        j = if j < last { j + 1 } else { 0 };
    }
}

fn embolden_outline(outline: &mut Outline, strength: f32) {
    let mut ranges = Vec::new();
    for layer_idx in 0..outline.len() {
        let Some(mut layer) = outline.get_mut(layer_idx) else {
            continue;
        };
        ranges.clear();
        let mut start = 0usize;
        let mut pos = 0usize;
        for &verb in layer.verbs() {
            match verb {
                Verb::MoveTo | Verb::Close => {
                    if start < pos {
                        ranges.push((start, pos));
                    }
                    start = pos;
                    if verb == Verb::MoveTo {
                        pos += 1;
                    }
                }
                Verb::LineTo => pos += 1,
                Verb::QuadTo => pos += 2,
                Verb::CurveTo => pos += 3,
            }
        }
        if pos > start {
            ranges.push((start, pos));
        }
        let pts = layer.points_mut();
        let total_area: f32 = ranges
            .iter()
            .filter_map(|&(s, e)| pts.get(s..e))
            .map(contour_signed_area)
            .sum();
        let winding = u8::from(total_area > 0.0);
        for &(s, e) in &ranges {
            if let Some(contour) = pts.get_mut(s..e) {
                embolden_contour(contour, winding, strength);
            }
        }
    }
}

fn create_atlas_texture(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    size: u32,
) -> (wgpu::Texture, wgpu::BindGroup) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("oxiterm-glyph-atlas"),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("oxiterm-glyph-atlas-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    });
    (texture, bind_group)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{GpuContext, GpuError};

    fn test_ctx() -> Option<GpuContext> {
        match GpuContext::new_headless() {
            Ok(c) => Some(c),
            Err(GpuError::NoAdapter(msg)) => {
                eprintln!("SKIP atlas unit test: {msg}");
                None
            }
            Err(other) => panic!("GPU context init failed unexpectedly: {other}"),
        }
    }

    fn atlas_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("test-atlas-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                    count: None,
                },
            ],
        })
    }

    #[test]
    fn styled_faces_resolve_correctly_and_key_separately_in_atlas() {
        let Some(ctx) = test_ctx() else { return };
        let bgl = atlas_layout(ctx.device());
        let mut atlas = GlyphAtlas::new(ctx.device(), &bgl);

        // Sans bold, italic, bold-italic pick real styled slots with no synthetic flags.
        let (reg_slot, reg_gid, reg_sb, reg_si) =
            atlas.char_glyph_styled(FACE_SANS, 'A', false, false).unwrap();
        assert_eq!((reg_slot, reg_sb, reg_si), (FACE_SANS, false, false));

        for (bold, italic, want_id) in [
            (true, false, "oxi-sans-bold"),
            (false, true, "oxi-sans-italic"),
            (true, true, "oxi-sans-bold-italic"),
        ] {
            let (slot, gid, sb, si) = atlas.char_glyph_styled(FACE_SANS, 'A', bold, italic).unwrap();
            assert!(!sb && !si, "sans ({bold}, {italic}) must not synthesize");
            assert_eq!(FontBundle::bundled_faces()[slot as usize].id, want_id);
            assert!(matches!(
                atlas.get_or_insert(ctx.queue(), slot, gid, 16.0, sb, si, 0),
                AtlasLookup::Hit(_)
            ));
        }

        // Mono bold uses oxi-mono-bold without synthetic emboldening.
        let (mb_slot, mb_gid, mb_sb, mb_si) =
            atlas.char_glyph_styled(FACE_MONO, 'A', true, false).unwrap();
        assert_eq!(FontBundle::bundled_faces()[mb_slot as usize].id, "oxi-mono-bold");
        assert!(!mb_sb && !mb_si);
        assert!(matches!(
            atlas.get_or_insert(ctx.queue(), mb_slot, mb_gid, 16.0, mb_sb, mb_si, 0),
            AtlasLookup::Hit(_)
        ));

        // Mono italic lacks an upstream file -> Regular slot + synthetic slant.
        let (mi_slot, mi_gid, mi_sb, mi_si) =
            atlas.char_glyph_styled(FACE_MONO, 'A', false, true).unwrap();
        assert_eq!((mi_slot, mi_sb, mi_si), (FACE_MONO, false, true));
        assert!(matches!(
            atlas.get_or_insert(ctx.queue(), mi_slot, mi_gid, 16.0, mi_sb, mi_si, 0),
            AtlasLookup::Hit(_)
        ));

        // Mono bold+italic -> oxi-mono-bold + synthetic slant.
        let (mbi_slot, mbi_gid, mbi_sb, mbi_si) =
            atlas.char_glyph_styled(FACE_MONO, 'A', true, true).unwrap();
        assert_eq!(FontBundle::bundled_faces()[mbi_slot as usize].id, "oxi-mono-bold");
        assert!(!mbi_sb && mbi_si);
        assert!(matches!(
            atlas.get_or_insert(ctx.queue(), mbi_slot, mbi_gid, 16.0, mbi_sb, mbi_si, 0),
            AtlasLookup::Hit(_)
        ));

        // Regular sans too -> all 7 distinct (face_slot, synth_flags) entries live together.
        assert!(matches!(
            atlas.get_or_insert(ctx.queue(), reg_slot, reg_gid, 16.0, reg_sb, reg_si, 0),
            AtlasLookup::Hit(_)
        ));
        assert_eq!(atlas.glyph_count(), 7);
        assert_eq!(atlas.misses(), 7);

        // Second lookup is a cache hit (no new atlas entry).
        assert!(matches!(
            atlas.get_or_insert(ctx.queue(), mb_slot, mb_gid, 16.0, mb_sb, mb_si, 0),
            AtlasLookup::Hit(_)
        ));
        assert_eq!(atlas.hits(), 1);

        // Cluster cache distinguishes Regular vs Bold Sans clusters.
        let c_reg = atlas.cluster_glyphs_styled(FACE_SANS, "fi", 16.0, false, false);
        let c_bold = atlas.cluster_glyphs_styled(FACE_SANS, "fi", 16.0, true, false);
        assert_eq!(c_reg[0].face, FACE_SANS);
        assert_eq!(FontBundle::bundled_faces()[c_bold[0].face as usize].id, "oxi-sans-bold");
        assert!(!c_bold[0].synth_bold && !c_bold[0].synth_italic);
    }
}
