//! Display-list painter planning (OxiUI phase 3a).
//!
//! [`plan`] turns a decoded [`DisplayList`] into a flat sequence of abstract [`PaintOp`]s in
//! CSS pixels. It is pure (no canvas, no browser), so it is unit-tested on the host; the
//! `WebTerminal::draw_display_list` executor only maps ops 1:1 to Canvas2D calls.

use oxiterm_proto::stream::StreamRect;
use oxiterm_proto::style::{AnsiColor, BorderChars};
use oxiterm_renderer::render::display_list::{
    DisplayItem, DisplayList, GridCell, Modifiers, PathCmd, PointF, RectF, ShapedRun, FACE_MONO,
};
use oxiterm_renderer::font::CELL_W_PX;
use oxiterm_renderer::render::unicode::UnicodeWidthCache;

use crate::get_color_str;

/// Pixel metrics used to map cell units to CSS pixels.
#[derive(Debug, Clone)]
pub struct Metrics {
    /// Cell width in CSS pixels.
    pub cw: f64,
    /// Cell height in CSS pixels.
    pub ch: f64,
    /// Device pixel ratio (the canvas has a `dpr` scale transform applied).
    pub dpr: f64,
    /// Base CSS font, e.g. `16px monospace`.
    pub base_font: String,
}

/// One path segment of a [`PaintOp::Stroke`].
#[derive(Debug, Clone, PartialEq)]
pub enum Seg {
    MoveTo(f64, f64),
    LineTo(f64, f64),
    /// `arc_to(x1, y1, x2, y2, radius)`
    ArcTo(f64, f64, f64, f64, f64),
    /// `quadratic_curve_to(cx, cy, x, y)`
    QuadTo(f64, f64, f64, f64),
    /// `bezier_curve_to(c1x, c1y, c2x, c2y, x, y)`
    CubicTo(f64, f64, f64, f64, f64, f64),
    Close,
}

/// Abstract paint operation (CSS pixels).
#[derive(Debug, Clone, PartialEq)]
pub enum PaintOp {
    Fill { x: f64, y: f64, w: f64, h: f64, color: String },
    Stroke { color: String, width: f64, path: Vec<Seg> },
    /// Fills a (possibly curved) path with the non-zero rule.
    FillPath { color: String, path: Vec<Seg> },
    /// Intersects the clip with a path (must be inside a `Save`/`Restore` pair).
    ClipPath { path: Vec<Seg> },
    /// Glyph drawn with baseline `top` at (x, y).
    Text { ch: char, x: f64, y: f64, font: String, color: String },
    /// Proportional glyph (cluster) drawn with the `alphabetic` baseline at (x, y): `y` is the
    /// baseline, not the line top. The executor restores `top` afterwards.
    Run { text: String, x: f64, y: f64, font: String, color: String },
    /// Paints an active decoded video stream frame (`stream_id`) into `(x, y, w, h)` CSS pixels.
    StreamFrame { stream_id: u32, x: f64, y: f64, w: f64, h: f64 },
    Save,
    ClipRect { x: f64, y: f64, w: f64, h: f64 },
    Restore,
}

/// Active stream slot metadata passed into [`plan_with_streams`] / [`plan_cell_streams`].
#[derive(Debug, Clone, PartialEq)]
pub struct StreamSlot {
    pub stream_id: u32,
    pub target_node: u32,
    pub rect: StreamRect,
    pub clip: Option<StreamRect>,
    pub frame_w: u32,
    pub frame_h: u32,
    pub has_frame: bool,
}

fn contain_rect(bx: f64, by: f64, bw: f64, bh: f64, fw: u32, fh: u32) -> (f64, f64, f64, f64) {
    if fw == 0 || fh == 0 || bw <= 0.0 || bh <= 0.0 {
        return (bx, by, bw, bh);
    }
    let scale = (bw / f64::from(fw)).min(bh / f64::from(fh));
    let dw = f64::from(fw) * scale;
    let dh = f64::from(fh) * scale;
    (bx + (bw - dw) * 0.5, by + (bh - dh) * 0.5, dw, dh)
}

fn emit_stream_ops(ops: &mut Vec<PaintOp>, m: &Metrics, slot: &StreamSlot, content: RectF) {
    if !slot.has_frame || content.w <= 0.0 || content.h <= 0.0 {
        return;
    }
    let content_sr = StreamRect::new(content.x, content.y, content.w, content.h);
    if !content_sr.is_valid() {
        return;
    }
    if let Some(c) = slot.clip {
        if !c.is_valid() {
            return;
        }
        let ix0 = content.x.max(c.x);
        let iy0 = content.y.max(c.y);
        let ix1 = (content.x + content.w).min(c.x + c.w);
        let iy1 = (content.y + content.h).min(c.y + c.h);
        if ix1 <= ix0 || iy1 <= iy0 {
            return;
        }
    }
    let (bx, by, bw, bh) = cell_rect(m, content.x, content.y, content.w, content.h);
    if !bw.is_finite() || !bh.is_finite() || bw <= 0.0 || bh <= 0.0 {
        return;
    }
    ops.push(PaintOp::Save);
    if let Some(c) = slot.clip {
        let (cx, cy, cw, ch) = cell_rect(m, c.x, c.y, c.w, c.h);
        ops.push(PaintOp::ClipRect { x: cx, y: cy, w: cw, h: ch });
    }
    ops.push(PaintOp::ClipRect { x: bx, y: by, w: bw, h: bh });
    let (dx, dy, dw, dh) = contain_rect(bx, by, bw, bh, slot.frame_w, slot.frame_h);
    ops.push(PaintOp::StreamFrame {
        stream_id: slot.stream_id,
        x: dx,
        y: dy,
        w: dw,
        h: dh,
    });
    ops.push(PaintOp::Restore);
}

fn stream_rect_matches(a: RectF, b: RectF) -> bool {
    (a.x - b.x).abs() <= 0.05
        && (a.y - b.y).abs() <= 0.05
        && (a.w - b.w).abs() <= 0.05
        && (a.h - b.h).abs() <= 0.05
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BorderStyle {
    Single,
    Rounded,
    Double,
    /// Unrecognised set (ASCII, custom): drawn as glyphs like the cell renderer.
    Glyphs,
}

fn border_style(c: &BorderChars, w: f32, h: f32) -> BorderStyle {
    // Vector lines need a real rectangle; 1-cell-wide frames fall back to glyphs.
    if w < 2.0 || h < 2.0 {
        return BorderStyle::Glyphs;
    }
    let sides = [c.top, c.bot, c.left, c.right];
    if sides.contains(&' ') {
        return BorderStyle::Glyphs;
    }
    match c.top_left {
        '╭' => BorderStyle::Rounded,
        '╔' => BorderStyle::Double,
        '┌' => BorderStyle::Single,
        _ => BorderStyle::Glyphs,
    }
}

fn font_for(m: &Metrics, faces: LoadedFaces, mods: Modifiers) -> String {
    font_for_faces(&m.base_font, faces, mods)
}

/// CSS font for a cell-grid or unshaped monospace run using `base_font` and `faces`.
pub fn font_for_faces(base_font: &str, faces: LoadedFaces, mods: Modifiers) -> String {
    if base_font.contains("oxi-mono") {
        let (id, sb, si) = faces.resolve(true, mods.bold, mods.italic);
        let family_replaced = if id == "oxi-mono" {
            std::borrow::Cow::Borrowed(base_font)
        } else {
            std::borrow::Cow::Owned(base_font.replacen("oxi-mono", id, 1))
        };
        return format!(
            "{}{}{}",
            if sb { "bold " } else { "" },
            if si { "italic " } else { "" },
            family_replaced
        );
    }
    format!(
        "{}{}{}",
        if mods.bold { "bold " } else { "" },
        if mods.italic { "italic " } else { "" },
        base_font
    )
}

/// Styled font faces loaded from `/oxiui/fonts.json` (or `local_fonts_json`). When a styled face
/// is absent (e.g. `oxi-mono-italic`), Canvas2D receives the CSS `bold` / `italic` keyword so
/// it synthesises that axis; when present, the exact face family is named without synthesis.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoadedFaces {
    pub mono_bold: bool,
    pub mono_italic: bool,
    pub mono_bold_italic: bool,
    pub sans_bold: bool,
    pub sans_italic: bool,
    pub sans_bold_italic: bool,
}

impl LoadedFaces {
    /// Builds a [`LoadedFaces`] set from the face `id` strings advertised in `fonts.json`.
    pub fn from_ids<'a>(ids: impl IntoIterator<Item = &'a str>) -> Self {
        let mut out = Self::default();
        for id in ids {
            match id.trim() {
                "oxi-mono-bold" => out.mono_bold = true,
                "oxi-mono-italic" => out.mono_italic = true,
                "oxi-mono-bold-italic" => out.mono_bold_italic = true,
                "oxi-sans-bold" => out.sans_bold = true,
                "oxi-sans-italic" => out.sans_italic = true,
                "oxi-sans-bold-italic" => out.sans_bold_italic = true,
                _ => {}
            }
        }
        out
    }

    /// Parses a comma-separated list of loaded face ids (used across the wasm-bindgen boundary).
    pub fn from_csv(ids_csv: &str) -> Self {
        Self::from_ids(ids_csv.split(','))
    }

    /// Resolves `(is_mono, bold, italic)` to `(css_family_id, synth_bold, synth_italic)`.
    pub fn resolve(&self, is_mono: bool, bold: bool, italic: bool) -> (&'static str, bool, bool) {
        let (has_b, has_i, has_bi, base, b_id, i_id, bi_id) = if is_mono {
            (
                self.mono_bold,
                self.mono_italic,
                self.mono_bold_italic,
                "oxi-mono",
                "oxi-mono-bold",
                "oxi-mono-italic",
                "oxi-mono-bold-italic",
            )
        } else {
            (
                self.sans_bold,
                self.sans_italic,
                self.sans_bold_italic,
                "oxi-sans",
                "oxi-sans-bold",
                "oxi-sans-italic",
                "oxi-sans-bold-italic",
            )
        };
        match (bold, italic) {
            (true, true) if has_bi => (bi_id, false, false),
            (true, true) if has_b => (b_id, false, true),
            (true, true) if has_i => (i_id, true, false),
            (true, false) if has_b => (b_id, false, false),
            (false, true) if has_i => (i_id, false, false),
            _ => (base, bold, italic),
        }
    }
}

impl Metrics {
    /// `true` when the server's bundled faces (`oxi-mono`, `oxi-sans`) are what the page paints
    /// with; `false` after the browser-monospace fallback of stage 6.1.
    fn bundled_fonts(&self) -> bool {
        self.base_font.contains("oxi-mono")
    }

    /// On-screen scale of the reference cell: `cw / 9.6`. The client rounds the cell to device
    /// pixels (10 px at DPR 1, 9.5 at DPR 2), and proportional glyphs must scale with the very
    /// same factor as their positions, or spacing drifts.
    fn scale(&self) -> f64 {
        self.cw / f64::from(CELL_W_PX)
    }
}

/// CSS font of a shaped glyph: `[bold ][italic ]<size * scale>px "<face>", <generic>`. Without
/// the bundled faces only the generic family is used.
fn run_font(m: &Metrics, faces: LoadedFaces, mods: Modifiers, face: u8, size_px: f32) -> String {
    let px = (f64::from(size_px) * m.scale() * 100.0).round() / 100.0;
    if m.bundled_fonts() {
        let is_mono = face == FACE_MONO;
        let (id, sb, si) = faces.resolve(is_mono, mods.bold, mods.italic);
        let generic = if is_mono { "monospace" } else { "sans-serif" };
        return format!(
            "{}{}{px}px \"{id}\", {generic}",
            if sb { "bold " } else { "" },
            if si { "italic " } else { "" },
        );
    }
    let generic = if face == FACE_MONO { "monospace" } else { "sans-serif" };
    format!("{}{}{px}px {generic}", if mods.bold { "bold " } else { "" }, if mods.italic { "italic " } else { "" })
}

/// Plans one shaped text run (inside the item's clip): a background box per line when the
/// background is not the default, each glyph or cluster with its own `fillText` at its exact
/// position (alphabetic baseline = line top + `run.baseline`), and an underline per line.
#[allow(clippy::too_many_arguments)]
fn plan_shaped(
    ops: &mut Vec<PaintOp>,
    m: &Metrics,
    faces: LoadedFaces,
    origin: PointF,
    glyphs: &[oxiterm_renderer::render::display_list::Glyph],
    run: &ShapedRun,
    fg: &AnsiColor,
    bg: &AnsiColor,
    mods: Modifiers,
) {
    let color = get_color_str(fg, true);
    // Lines are consecutive glyphs sharing a `y`.
    let mut i = 0;
    while i < glyphs.len() {
        let mut j = i;
        while j < glyphs.len() && glyphs[j].y == glyphs[i].y {
            j += 1;
        }
        let line = &glyphs[i..j];
        let top = origin.y + line[0].y;
        let left = origin.x + line[0].x;
        let right = line.iter().map(|g| origin.x + g.x + g.advance).fold(left, f32::max);
        if *bg != AnsiColor::Reset {
            push_fill(ops, m, RectF::new(left, top, right - left, run.line_height), bg);
        }
        let base_y = (top + run.baseline) as f64 * m.ch;
        for (k, g) in line.iter().enumerate() {
            let text = match run.cluster_of(i + k) {
                Some(t) => t.to_string(),
                None => g.ch.to_string(),
            };
            if text.chars().all(char::is_whitespace) {
                continue;
            }
            ops.push(PaintOp::Run {
                text,
                x: (origin.x + g.x) as f64 * m.cw,
                y: base_y,
                font: run_font(m, faces, mods, run.face_of(i + k), run.size_px),
                color: color.clone(),
            });
        }
        if mods.underline {
            let px = f64::from(run.size_px) * m.scale();
            let th = (px * 0.06).max(1.0);
            ops.push(PaintOp::Fill {
                x: left as f64 * m.cw,
                y: base_y + px * 0.12,
                w: (right - left) as f64 * m.cw,
                h: th,
                color: color.clone(),
            });
        }
        i = j;
    }
}

fn cell_rect(m: &Metrics, x: f32, y: f32, w: f32, h: f32) -> (f64, f64, f64, f64) {
    (x as f64 * m.cw, y as f64 * m.ch, w as f64 * m.cw, h as f64 * m.ch)
}

fn push_fill(ops: &mut Vec<PaintOp>, m: &Metrics, r: RectF, color: &AnsiColor) {
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let (x, y, w, h) = cell_rect(m, r.x, r.y, r.w, r.h);
    // Fractional (GUI) rects: round each edge to a device pixel (never the size itself) so
    // adjacent fills share edges without seams or blurry half-covered pixels.
    let sx = |v: f64| (v * m.dpr).round() / m.dpr;
    let (x0, y0, x1, y1) = (sx(x), sx(y), sx(x + w), sx(y + h));
    ops.push(PaintOp::Fill { x: x0, y: y0, w: x1 - x0, h: y1 - y0, color: get_color_str(color, false) });
}

/// Pixel rect of a cell-unit rect plus its corner radius (cells along x -> px), clamped to
/// half of the smaller side so the arcs always fit.
fn rounded_px(m: &Metrics, r: RectF, radius: f32) -> (f64, f64, f64, f64, f64) {
    let (x, y, w, h) = cell_rect(m, r.x, r.y, r.w, r.h);
    let rad = (radius as f64 * m.cw).max(0.0).min(w / 2.0).min(h / 2.0);
    (x, y, w, h, rad)
}

fn push_rounded_fill(ops: &mut Vec<PaintOp>, m: &Metrics, r: RectF, radius: f32, color: &AnsiColor) {
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let (x, y, w, h, rad) = rounded_px(m, r, radius);
    ops.push(PaintOp::FillPath {
        color: get_color_str(color, false),
        path: rect_path(x, y, x + w, y + h, rad),
    });
}

fn pt(m: &Metrics, p: &PointF) -> (f64, f64) {
    (p.x as f64 * m.cw, p.y as f64 * m.ch)
}

fn path_segs(m: &Metrics, cmds: &[PathCmd]) -> Vec<Seg> {
    cmds.iter()
        .map(|c| match c {
            PathCmd::MoveTo(p) => {
                let (x, y) = pt(m, p);
                Seg::MoveTo(x, y)
            }
            PathCmd::LineTo(p) => {
                let (x, y) = pt(m, p);
                Seg::LineTo(x, y)
            }
            PathCmd::QuadTo(c, p) => {
                let (cx, cy) = pt(m, c);
                let (x, y) = pt(m, p);
                Seg::QuadTo(cx, cy, x, y)
            }
            PathCmd::CubicTo(c1, c2, p) => {
                let (c1x, c1y) = pt(m, c1);
                let (c2x, c2y) = pt(m, c2);
                let (x, y) = pt(m, p);
                Seg::CubicTo(c1x, c1y, c2x, c2y, x, y)
            }
            PathCmd::Close => Seg::Close,
        })
        .collect()
}

fn plan_path(
    ops: &mut Vec<PaintOp>,
    m: &Metrics,
    cmds: &[PathCmd],
    fill: &Option<AnsiColor>,
    stroke: &Option<(AnsiColor, f32)>,
) {
    if cmds.is_empty() {
        return;
    }
    let path = path_segs(m, cmds);
    if let Some(c) = fill {
        // Background colour mode (Reset = page bg), like every other filled area.
        ops.push(PaintOp::FillPath { color: get_color_str(c, false), path: path.clone() });
    }
    if let Some((c, w)) = stroke {
        // Width is in cells along x. lineWidth is CSS px (the canvas carries the DPR scale).
        let width = *w as f64 * m.cw;
        if width > 0.0 {
            // Foreground colour mode (Reset = default text colour) for lines.
            ops.push(PaintOp::Stroke { color: get_color_str(c, true), width, path });
        }
    }
}

/// Paints one glyph cell: bg box (`advance` cells wide), glyph, optional underline.
#[allow(clippy::too_many_arguments)]
fn push_glyph_cell(
    ops: &mut Vec<PaintOp>,
    m: &Metrics,
    faces: LoadedFaces,
    cx: f32,
    cy: f32,
    advance: f32,
    ch: char,
    fg: &AnsiColor,
    bg: &AnsiColor,
    mods: Modifiers,
) {
    push_fill(ops, m, RectF::new(cx, cy, advance, 1.0), bg);
    if ch == ' ' || ch == '\0' {
        return;
    }
    let (x, y, w, _) = cell_rect(m, cx, cy, advance, 1.0);
    let color = get_color_str(fg, true);
    ops.push(PaintOp::Text { ch, x, y, font: font_for(m, faces, mods), color: color.clone() });
    if mods.underline {
        ops.push(PaintOp::Fill { x, y: y + m.ch - 2.0, w, h: 2.0, color });
    }
}

/// Keeps hostile coordinates finite and bounded before snapping (same limit as the CPU painter).
fn lim(v: f64) -> f64 {
    const LIM: f64 = 1.0e5;
    if v.is_nan() { 0.0 } else { v.clamp(-LIM, LIM) }
}

fn snap(v: f64, dpr: f64, lw_dev: f64) -> f64 {
    let off = if (lw_dev as i64) % 2 == 1 { 0.5 } else { 0.0 };
    ((v * dpr).round() + off) / dpr
}

fn rect_path(x0: f64, y0: f64, x1: f64, y1: f64, r: f64) -> Vec<Seg> {
    if r <= 0.0 {
        return vec![
            Seg::MoveTo(x0, y0),
            Seg::LineTo(x1, y0),
            Seg::LineTo(x1, y1),
            Seg::LineTo(x0, y1),
            Seg::Close,
        ];
    }
    vec![
        Seg::MoveTo(x0 + r, y0),
        Seg::LineTo(x1 - r, y0),
        Seg::ArcTo(x1, y0, x1, y0 + r, r),
        Seg::LineTo(x1, y1 - r),
        Seg::ArcTo(x1, y1, x1 - r, y1, r),
        Seg::LineTo(x0 + r, y1),
        Seg::ArcTo(x0, y1, x0, y1 - r, r),
        Seg::LineTo(x0, y0 + r),
        Seg::ArcTo(x0, y0, x0 + r, y0, r),
        Seg::Close,
    ]
}

/// Geometry of a frame drawn as a rounded vector stroke, or `None` for every other frame style.
/// This is the single source for the stroke, the ring-background clip and the owning node's
/// fill, so the background never reaches past the visible outline.
fn rounded_frame(m: &Metrics, rect: RectF, radius: f32, chars: &BorderChars) -> Option<(f64, f64, f64, f64, f64)> {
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
    let lw_dev = m.dpr.round().max(1.0);
    let (x, y, w, h) = (rect.x as f64, rect.y as f64, rect.w as f64, rect.h as f64);
    let cx0 = (x + 0.5) * m.cw;
    let cx1 = (x + w - 0.5) * m.cw;
    let cy0 = (y + 0.5) * m.ch;
    let cy1 = (y + h - 0.5) * m.ch;
    let want = if vector_round { radius as f64 * m.cw } else { m.cw.min(m.ch) / 2.0 };
    let r = want.min((cx1 - cx0) / 2.0).min((cy1 - cy0) / 2.0).max(0.0);
    let snap_l = |v: f64| snap(lim(v), m.dpr, lw_dev);
    let (sx0, sy0, sx1, sy1) = (snap_l(cx0), snap_l(cy0), snap_l(cx1), snap_l(cy1));
    if sx1 < sx0 || sy1 < sy0 {
        return None;
    }
    // Same as the CPU and GPU painters: the radius never exceeds half of the snapped side.
    Some((sx0, sy0, sx1, sy1, r.min((sx1 - sx0) / 2.0).min((sy1 - sy0) / 2.0)))
}

fn plan_border(
    ops: &mut Vec<PaintOp>,
    m: &Metrics,
    rect: RectF,
    radius: f32,
    chars: &BorderChars,
    fg: &AnsiColor,
    bg: &AnsiColor,
) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let (x, y, w, h) = (rect.x, rect.y, rect.w, rect.h);
    // Rounded frames (radius > 0, big enough and not a blank-sided set) are drawn as one
    // vector stroke; otherwise the radius-0 logic below applies unchanged.
    let vector_round = radius > 0.0
        && w >= 2.0
        && h >= 2.0
        && ![chars.top, chars.bot, chars.left, chars.right].contains(&' ');
    // Background under the frame ring only, so interior content is never covered. For a
    // rounded frame the ring is clipped to the rounded outer silhouette (the same shape a
    // rounded Fill uses), so no square corners are painted outside the stroke.
    let frame = rounded_frame(m, rect, radius, chars);
    if let Some((fx0, fy0, fx1, fy1, frad)) = frame {
        ops.push(PaintOp::Save);
        ops.push(PaintOp::ClipPath { path: rect_path(fx0, fy0, fx1, fy1, frad) });
    }
    push_fill(ops, m, RectF::new(x, y, w, 1.0), bg);
    if h > 1.0 {
        push_fill(ops, m, RectF::new(x, y + h - 1.0, w, 1.0), bg);
    }
    if h > 2.0 {
        push_fill(ops, m, RectF::new(x, y + 1.0, 1.0, h - 2.0), bg);
        if w > 1.0 {
            push_fill(ops, m, RectF::new(x + w - 1.0, y + 1.0, 1.0, h - 2.0), bg);
        }
    }

    if frame.is_some() {
        ops.push(PaintOp::Restore);
    }
    let style = if vector_round { BorderStyle::Rounded } else { border_style(chars, w, h) };
    if style == BorderStyle::Glyphs {
        // Same cell order as the cell sink; each frame cell drawn once.
        let g = |ops: &mut Vec<PaintOp>, cx: f32, cy: f32, ch: char| {
            push_glyph_cell(ops, m, LoadedFaces::default(), cx, cy, 1.0, ch, fg, bg, Modifiers::default());
        };
        g(ops, x, y, chars.top_left);
        if w > 1.0 {
            g(ops, x + w - 1.0, y, chars.top_right);
        }
        if h > 1.0 {
            g(ops, x, y + h - 1.0, chars.bot_left);
        }
        if w > 1.0 && h > 1.0 {
            g(ops, x + w - 1.0, y + h - 1.0, chars.bot_right);
        }
        let mut i = 1.0;
        while i < w - 1.0 {
            g(ops, x + i, y, chars.top);
            if h > 1.0 {
                g(ops, x + i, y + h - 1.0, chars.bot);
            }
            i += 1.0;
        }
        let mut j = 1.0;
        while j < h - 1.0 {
            g(ops, x, y + j, chars.left);
            if w > 1.0 {
                g(ops, x + w - 1.0, y + j, chars.right);
            }
            j += 1.0;
        }
        return;
    }

    let lw_dev = m.dpr.round().max(1.0);
    let width = lw_dev / m.dpr;
    let color = get_color_str(fg, true);
    // Through the centres of the border cells, where the glyph strokes used to be.
    let cx0 = (x as f64 + 0.5) * m.cw;
    let cx1 = (x as f64 + w as f64 - 0.5) * m.cw;
    let cy0 = (y as f64 + 0.5) * m.ch;
    let cy1 = (y as f64 + h as f64 - 0.5) * m.ch;
    let mut stroke = |x0: f64, y0: f64, x1: f64, y1: f64, r: f64| {
        let path = rect_path(
            snap(x0, m.dpr, lw_dev),
            snap(y0, m.dpr, lw_dev),
            snap(x1, m.dpr, lw_dev),
            snap(y1, m.dpr, lw_dev),
            r,
        );
        ops.push(PaintOp::Stroke { color: color.clone(), width, path });
    };
    match style {
        BorderStyle::Single => stroke(cx0, cy0, cx1, cy1, 0.0),
        BorderStyle::Rounded => {
            let want = if vector_round { radius as f64 * m.cw } else { m.cw.min(m.ch) / 2.0 };
            let r = want.min((cx1 - cx0) / 2.0).min((cy1 - cy0) / 2.0);
            stroke(cx0, cy0, cx1, cy1, r);
        }
        BorderStyle::Double => {
            let d = m.cw.min(m.ch) / 6.0;
            stroke(cx0 - d, cy0 - d, cx1 + d, cy1 + d, 0.0);
            stroke(cx0 + d, cy0 + d, cx1 - d, cy1 - d, 0.0);
        }
        BorderStyle::Glyphs => unreachable!(),
    }
}

fn plan_grid(ops: &mut Vec<PaintOp>, m: &Metrics, faces: LoadedFaces, rect: RectF, cells: &[GridCell]) {
    let w = rect.w.max(0.0) as usize;
    if w == 0 {
        return;
    }
    let max = w * rect.h.max(0.0) as usize;
    for (i, c) in cells.iter().take(max).enumerate() {
        if c.skip {
            continue;
        }
        let col = (i % w) as f32;
        let row = (i / w) as f32;
        let adv = UnicodeWidthCache::get().width(c.ch);
        let adv = if adv == 0 { 1 } else { adv } as f32;
        push_glyph_cell(ops, m, faces, rect.x + col, rect.y + row, adv, c.ch, &c.fg, &c.bg, c.mods);
    }
}

/// Maps a display list to paint operations (no styled faces assumed). Balanced: every `Save` has a `Restore`.
pub fn plan(list: &DisplayList, m: &Metrics) -> Vec<PaintOp> {
    plan_with_streams(list, m, &[])
}

/// Maps a display list to paint operations using the styled faces registered from `fonts.json`.
pub fn plan_with_faces(list: &DisplayList, m: &Metrics, faces: LoadedFaces) -> Vec<PaintOp> {
    plan_with_faces_and_streams(list, m, faces, &[])
}

/// Like [`plan_with_faces`] with no styled faces assumed, while interleaving active stream frames at
/// their target node's exact paint/z-order position (and inside active scroll clips).
pub fn plan_with_streams(list: &DisplayList, m: &Metrics, streams: &[StreamSlot]) -> Vec<PaintOp> {
    plan_with_faces_and_streams(list, m, LoadedFaces::default(), streams)
}

/// The planner: styled faces plus stream frames.
pub fn plan_with_faces_and_streams(
    list: &DisplayList,
    m: &Metrics,
    faces: LoadedFaces,
    streams: &[StreamSlot],
) -> Vec<PaintOp> {
    let mut ops = Vec::new();
    let mut clip_depth = 0usize;
    let mut used = vec![false; streams.len()];
    // `(slot_idx, content_rect, await_border_for_node)`
    let mut pending: Option<(usize, RectF, Option<oxiterm_proto::dom::NodeId>)> = None;

    for (i, item) in list.items.iter().enumerate() {
        // Flush any pending target stream before moving past its Fill/Border/CellGrid group.
        if let Some((idx, rect, await_border)) = pending {
            let stays_in_node = match item {
                DisplayItem::Border { node, .. } if await_border == Some(*node) => true,
                DisplayItem::CellGrid { rect: gr, .. }
                    if await_border.is_none() && stream_rect_matches(*gr, rect) =>
                {
                    true
                }
                _ => false,
            };
            if !stays_in_node {
                pending = None;
                emit_stream_ops(&mut ops, m, &streams[idx], rect);
            }
        }

        match item {
            DisplayItem::Fill { node, rect, radius, bg, .. } => {
                // A box with a rounded frame is filled up to the stroke's centre line, in the
                // stroke's own shape: nothing is painted outside the visible outline.
                let next_border = match list.items.get(i + 1) {
                    Some(DisplayItem::Border { node: bn, rect: br, radius: brad, chars, .. })
                        if bn == node && br == rect && brad.to_bits() == radius.to_bits() =>
                    {
                        Some((*bn, rounded_frame(m, *br, *brad, chars)))
                    }
                    _ => None,
                };
                if let Some((_, Some((x0, y0, x1, y1, r)))) = next_border {
                    ops.push(PaintOp::FillPath {
                        color: get_color_str(bg, false),
                        path: rect_path(x0, y0, x1, y1, r),
                    });
                } else if *radius > 0.0 {
                    push_rounded_fill(&mut ops, m, *rect, *radius, bg)
                } else {
                    push_fill(&mut ops, m, *rect, bg)
                }

                if node.0 != 0 {
                    if let Some(idx) = streams
                        .iter()
                        .position(|s| s.target_node == node.0 && s.has_frame)
                    {
                        used[idx] = true;
                        let has_border = matches!(
                            list.items.get(i + 1),
                            Some(DisplayItem::Border { node: bn, .. }) if bn == node
                        );
                        let content = if has_border {
                            RectF::new(
                                rect.x + 1.0,
                                rect.y + 1.0,
                                (rect.w - 2.0).max(0.0),
                                (rect.h - 2.0).max(0.0),
                            )
                        } else {
                            *rect
                        };
                        pending = Some((idx, content, has_border.then_some(*node)));
                    }
                }
            }
            DisplayItem::Border { node, rect, radius, chars, fg, bg } => {
                plan_border(&mut ops, m, *rect, *radius, chars, fg, bg);
                if let Some((idx, content, Some(bn))) = pending {
                    if bn == *node {
                        pending = Some((idx, content, None));
                    }
                }
            }
            DisplayItem::Text { origin, clip, glyphs, fg, bg, mods, shaped, .. } => {
                let (cx, cy, cw, ch) = cell_rect(m, clip.x, clip.y, clip.w, clip.h);
                ops.push(PaintOp::Save);
                ops.push(PaintOp::ClipRect { x: cx, y: cy, w: cw, h: ch });
                match shaped {
                    Some(run) => plan_shaped(&mut ops, m, faces, *origin, glyphs, run, fg, bg, *mods),
                    None => {
                        for g in glyphs {
                            push_glyph_cell(
                                &mut ops, m, faces, origin.x + g.x, origin.y + g.y, g.advance, g.ch, fg, bg, *mods,
                            );
                        }
                    }
                }
                ops.push(PaintOp::Restore);
            }
            // Never sent by the server (replaced by CellGrid); nothing to paint.
            DisplayItem::Legacy { .. } => {}
            DisplayItem::CellGrid { rect, cells } => {
                if let Some((idx, content, None)) = pending.take() {
                    emit_stream_ops(&mut ops, m, &streams[idx], content);
                } else {
                    plan_grid(&mut ops, m, faces, *rect, cells);
                }
            }
            DisplayItem::PushClip { rect } => {
                let (x, y, w, h) = cell_rect(m, rect.x, rect.y, rect.w, rect.h);
                ops.push(PaintOp::Save);
                ops.push(PaintOp::ClipRect { x, y, w, h });
                clip_depth += 1;
            }
            DisplayItem::Path { cmds, fill, stroke, .. } => {
                plan_path(&mut ops, m, cmds, fill, stroke)
            }
            DisplayItem::PopClip => {
                if clip_depth > 0 {
                    clip_depth -= 1;
                    ops.push(PaintOp::Restore);
                }
            }
        }
    }
    if let Some((idx, content, _)) = pending.take() {
        emit_stream_ops(&mut ops, m, &streams[idx], content);
    }
    for _ in 0..clip_depth {
        ops.push(PaintOp::Restore);
    }
    for (idx, slot) in streams.iter().enumerate() {
        if !used[idx] && slot.target_node == 0 && slot.has_frame {
            let rect = RectF::new(slot.rect.x, slot.rect.y, slot.rect.w, slot.rect.h);
            emit_stream_ops(&mut ops, m, slot, rect);
        }
    }
    ops
}

/// Plans canvas draw operations for active streams in cell mode (no `DisplayList`).
pub fn plan_cell_streams(m: &Metrics, streams: &[StreamSlot]) -> Vec<PaintOp> {
    let mut ops = Vec::new();
    for slot in streams {
        let rect = RectF::new(slot.rect.x, slot.rect.y, slot.rect.w, slot.rect.h);
        emit_stream_ops(&mut ops, m, slot, rect);
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxiterm_proto::dom::NodeId;
    use oxiterm_renderer::render::display_list::{Glyph, PointF};
    use oxiterm_renderer::render::wire;

    fn m() -> Metrics {
        Metrics { cw: 10.0, ch: 20.0, dpr: 1.0, base_font: "16px monospace".into() }
    }

    fn border(chars: BorderChars, w: f32, h: f32) -> DisplayList {
        DisplayList {
            items: vec![DisplayItem::Border {
                node: NodeId(1),
                rect: RectF::new(2.0, 1.0, w, h),
                radius: 0.0,
                chars,
                fg: AnsiColor::TrueColor(1, 2, 3),
                bg: AnsiColor::Reset,
            }],
        }
    }

    fn strokes(ops: &[PaintOp]) -> Vec<&Vec<Seg>> {
        ops.iter().filter_map(|o| if let PaintOp::Stroke { path, .. } = o { Some(path) } else { None }).collect()
    }

    #[test]
    fn roundtrip_and_fill() {
        let list = DisplayList {
            items: vec![DisplayItem::Fill {
                node: NodeId(0),
                rect: RectF::new(0.0, 0.0, 4.0, 2.0),
                radius: 0.0,
                fg: AnsiColor::Reset,
                bg: AnsiColor::Reset,
            }],
        };
        let decoded = wire::decode(&wire::encode(&list)).unwrap();
        let ops = plan(&decoded, &m());
        assert_eq!(
            ops,
            vec![PaintOp::Fill { x: 0.0, y: 0.0, w: 40.0, h: 40.0, color: "#0f172a".into() }]
        );
    }

    #[test]
    fn single_border_is_one_snapped_rect_through_cell_centres() {
        let ops = plan(&border(BorderChars::single(), 5.0, 3.0), &m());
        let s = strokes(&ops);
        assert_eq!(s.len(), 1);
        // x: (2+0.5)*10=25 -> 25.5 ; right (2+5-0.5)*10=65 -> 65.5 ; y: 30 -> 30.5, (1+3-0.5)*20=70 -> 70.5
        assert_eq!(s[0][0], Seg::MoveTo(25.5, 30.5));
        assert_eq!(s[0][2], Seg::LineTo(65.5, 70.5));
        assert!(!ops.iter().any(|o| matches!(o, PaintOp::Text { .. })));
    }

    #[test]
    fn rounded_border_uses_arcs() {
        let ops = plan(&border(BorderChars::rounded(), 5.0, 4.0), &m());
        let s = strokes(&ops);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].iter().filter(|g| matches!(g, Seg::ArcTo(..))).count(), 4);
    }

    #[test]
    fn double_border_has_two_parallel_paths() {
        let ops = plan(&border(BorderChars::double(), 6.0, 4.0), &m());
        assert_eq!(strokes(&ops).len(), 2);
    }

    #[test]
    fn ascii_and_one_cell_borders_fall_back_to_glyphs() {
        let ascii = BorderChars {
            top_left: '+', top: '-', top_right: '+', left: '|', right: '|',
            bot_left: '+', bot: '-', bot_right: '+',
        };
        let ops = plan(&border(ascii, 4.0, 3.0), &m());
        assert!(strokes(&ops).is_empty());
        // 4 corners + 2*2 horizontal + 2*1 vertical = 10 frame cells.
        assert_eq!(ops.iter().filter(|o| matches!(o, PaintOp::Text { .. })).count(), 10);
        let one = plan(&border(BorderChars::single(), 1.0, 3.0), &m());
        assert!(strokes(&one).is_empty());
        assert!(one.iter().any(|o| matches!(o, PaintOp::Text { .. })));
    }

    #[test]
    fn border_bg_covers_ring_only() {
        let ops = plan(&border(BorderChars::single(), 5.0, 4.0), &m());
        let area: f64 = ops
            .iter()
            .filter_map(|o| if let PaintOp::Fill { w, h, .. } = o { Some(w * h) } else { None })
            .sum();
        // Ring = 5*4 - 3*2 = 14 cells of 10x20.
        assert_eq!(area, 14.0 * 200.0);
    }

    #[test]
    fn hidpi_line_is_device_pixel_aligned() {
        let mut mm = m();
        mm.dpr = 2.0;
        let ops = plan(&border(BorderChars::single(), 5.0, 3.0), &mm);
        if let PaintOp::Stroke { width, path, .. } = ops.iter().find(|o| matches!(o, PaintOp::Stroke { .. })).unwrap() {
            assert_eq!(*width, 1.0);
            assert_eq!(path[0], Seg::MoveTo(25.0, 30.0));
        }
    }

    #[test]
    fn text_is_clipped_and_painted_per_glyph() {
        let list = DisplayList {
            items: vec![DisplayItem::Text {
                node: NodeId(1),
                origin: PointF { x: 1.0, y: 2.0 },
                clip: RectF::new(1.0, 2.0, 3.0, 1.0),
                glyphs: vec![
                    Glyph { x: 0.0, y: 0.0, ch: 'a', advance: 1.0 },
                    Glyph { x: 1.0, y: 0.0, ch: '漢', advance: 2.0 },
                ],
                fg: AnsiColor::Reset,
                bg: AnsiColor::Reset,
                mods: Modifiers { bold: true, underline: true, italic: false },
                shaped: None,
            }],
        };
        let ops = plan(&list, &m());
        assert_eq!(ops[0], PaintOp::Save);
        assert_eq!(ops[1], PaintOp::ClipRect { x: 10.0, y: 40.0, w: 30.0, h: 20.0 });
        assert_eq!(*ops.last().unwrap(), PaintOp::Restore);
        assert!(ops.contains(&PaintOp::Fill { x: 20.0, y: 40.0, w: 20.0, h: 20.0, color: "#0f172a".into() }));
        assert!(ops.iter().any(|o| matches!(o, PaintOp::Text { ch: '漢', font, .. } if font == "bold 16px monospace")));
        // One underline per drawn glyph.
        assert_eq!(ops.iter().filter(|o| matches!(o, PaintOp::Fill { h, .. } if *h == 2.0)).count(), 2);
    }

    fn bundled(cw: f64) -> Metrics {
        Metrics { cw, ch: 20.0, dpr: 1.0, base_font: "16px \"oxi-mono\"".into() }
    }

    fn shaped_list(bg: AnsiColor, mods: Modifiers) -> DisplayList {
        DisplayList {
            items: vec![DisplayItem::Text {
                node: NodeId(1),
                origin: PointF { x: 2.0, y: 3.0 },
                clip: RectF::new(2.0, 3.0, 30.0, 3.0),
                glyphs: vec![
                    Glyph { x: 0.0, y: 0.0, ch: 'o', advance: 1.5 },
                    Glyph { x: 1.5, y: 0.0, ch: 'f', advance: 1.0 },
                    Glyph { x: 2.5, y: 0.0, ch: ' ', advance: 0.5 },
                    Glyph { x: 3.0, y: 0.0, ch: '\u{2500}', advance: 1.0 },
                    Glyph { x: 0.0, y: 1.5, ch: 'e', advance: 1.0 },
                ],
                fg: AnsiColor::TrueColor(9, 8, 7),
                bg,
                mods,
                shaped: Some(Box::new(ShapedRun {
                    face: 1,
                    size_px: 24.0,
                    line_height: 1.5,
                    baseline: 1.2,
                    glyph_faces: vec![(3, 0)],
                    clusters: vec![(1, "fi".into())],
                })),
            }],
        }
    }

    fn runs(ops: &[PaintOp]) -> Vec<(&str, f64, f64, &str)> {
        ops.iter()
            .filter_map(|o| match o {
                PaintOp::Run { text, x, y, font, .. } => Some((text.as_str(), *x, *y, font.as_str())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn shaped_glyphs_are_drawn_at_their_exact_position_and_face() {
        // cell width 10 px = 9.6 * 1.0417: glyphs scale with the same factor as positions
        let k = 10.0 / 9.6;
        let ops = plan(&shaped_list(AnsiColor::Reset, Modifiers { bold: true, underline: false, italic: true }), &bundled(10.0));
        let size = ((24.0 * k * 100.0f64).round()) / 100.0;
        let sans = format!("bold italic {size}px \"oxi-sans\", sans-serif");
        let r = runs(&ops);
        // the space is not drawn; the cluster "fi" replaces its glyph's char; glyph 3 is a mono
        // fallback inside the sans run
        assert_eq!(r.len(), 4, "{r:?}");
        // baseline y = (origin.y + line top + baseline) * ch
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-3, "{a} vs {b}");
        assert_eq!(r[0].0, "o");
        near(r[0].1, 20.0);
        near(r[0].2, (3.0 + 1.2) * 20.0);
        assert_eq!(r[0].3, sans);
        assert_eq!(r[1].0, "fi");
        near(r[1].1, 35.0);
        assert_eq!(r[1].3, sans);
        assert_eq!(r[2].0, "\u{2500}");
        near(r[2].1, 50.0);
        assert_eq!(r[2].3, format!("bold italic {size}px \"oxi-mono\", monospace"));
        // second line: its own top
        assert_eq!(r[3].0, "e");
        near(r[3].2, (3.0 + 1.5 + 1.2) * 20.0);
        // alphabetic runs are inside the clip pair
        assert_eq!(ops[0], PaintOp::Save);
        assert_eq!(*ops.last().unwrap(), PaintOp::Restore);
    }

    #[test]
    fn shaped_font_scale_follows_the_device_rounded_cell() {
        // DPR 2: the client rounds 9.6 px to 9.5 px; 16 px text becomes 15.83 px
        let ops = plan(&shaped_list(AnsiColor::Reset, Modifiers::default()), &bundled(9.5));
        let f = &runs(&ops)[0].3.to_string();
        assert_eq!(f, &format!("{}px \"oxi-sans\", sans-serif", ((24.0 * 9.5 / 9.6) * 100.0f64).round() / 100.0));
        // at exactly 9.6 the size is untouched
        let ops = plan(&shaped_list(AnsiColor::Reset, Modifiers::default()), &bundled(9.6));
        assert_eq!(runs(&ops)[0].3, "24px \"oxi-sans\", sans-serif");
    }

    #[test]
    fn shaped_run_falls_back_to_generic_families_without_the_bundled_fonts() {
        let ops = plan(&shaped_list(AnsiColor::Reset, Modifiers::default()), &Metrics { cw: 9.6, ch: 20.0, dpr: 1.0, base_font: "16px monospace".into() });
        let r = runs(&ops);
        assert_eq!(r[0].3, "24px sans-serif");
        assert_eq!(r[2].3, "24px monospace");
    }

    #[test]
    fn shaped_background_is_one_box_per_line_and_only_when_not_default() {
        let fills = |ops: &[PaintOp]| ops.iter().filter(|o| matches!(o, PaintOp::Fill { .. })).count();
        let none = plan(&shaped_list(AnsiColor::Reset, Modifiers::default()), &m());
        assert_eq!(fills(&none), 0);
        let ops = plan(&shaped_list(AnsiColor::TrueColor(1, 2, 3), Modifiers::default()), &m());
        let boxes: Vec<_> = ops.iter().filter_map(|o| if let PaintOp::Fill { x, y, w, h, .. } = o { Some((*x, *y, *w, *h)) } else { None }).collect();
        // line 1 spans x 2.0 .. 2.0+4.0 cells, 1.5 cells high; line 2 starts 1.5 cells lower
        assert_eq!(boxes, vec![(20.0, 60.0, 40.0, 30.0), (20.0, 90.0, 10.0, 30.0)]);
    }

    #[test]
    fn shaped_underline_is_one_per_line() {
        let ops = plan(&shaped_list(AnsiColor::Reset, Modifiers { bold: false, underline: true, italic: false }), &m());
        let ul: Vec<_> = ops.iter().filter_map(|o| if let PaintOp::Fill { x, w, .. } = o { Some((*x, *w)) } else { None }).collect();
        assert_eq!(ul, vec![(20.0, 40.0), (20.0, 10.0)]);
    }

    #[test]
    fn shaped_list_survives_the_wire() {
        let list = shaped_list(AnsiColor::Reset, Modifiers::default());
        let decoded = wire::decode(&wire::encode_for(&list, 3)).unwrap();
        assert_eq!(plan(&decoded, &bundled(10.0)), plan(&list, &bundled(10.0)));
    }

    #[test]
    fn grid_skips_trailer_cells_and_clips_are_balanced() {
        let cell = |ch, skip| GridCell { ch, fg: AnsiColor::Reset, bg: AnsiColor::Reset, mods: Modifiers::default(), skip };
        let list = DisplayList {
            items: vec![
                DisplayItem::PopClip, // unbalanced, ignored
                DisplayItem::PushClip { rect: RectF::new(0.0, 0.0, 2.0, 1.0) },
                DisplayItem::CellGrid {
                    rect: RectF::new(0.0, 0.0, 2.0, 1.0),
                    cells: vec![cell('漢', false), cell(' ', true)],
                },
            ],
        };
        let ops = plan(&list, &m());
        assert_eq!(ops.iter().filter(|o| matches!(o, PaintOp::Text { .. })).count(), 1);
        assert_eq!(ops.iter().filter(|o| matches!(o, PaintOp::Fill { .. })).count(), 1);
        let saves = ops.iter().filter(|o| **o == PaintOp::Save).count();
        let restores = ops.iter().filter(|o| **o == PaintOp::Restore).count();
        assert_eq!(saves, restores);
        assert_eq!(saves, 1);
    }

    fn fill_item(rect: RectF, radius: f32) -> DisplayList {
        DisplayList {
            items: vec![DisplayItem::Fill {
                node: NodeId(0),
                rect,
                radius,
                fg: AnsiColor::Reset,
                bg: AnsiColor::TrueColor(9, 8, 7),
            }],
        }
    }

    fn arcs(p: &[Seg]) -> usize {
        p.iter().filter(|g| matches!(g, Seg::ArcTo(..))).count()
    }

    #[test]
    fn rounded_fill_is_a_filled_path_with_scaled_radius() {
        // radius 0.5 cells = 5px; rect 2x1 cells = 20x20 px.
        let ops = plan(&fill_item(RectF::new(1.0, 1.0, 2.0, 1.0), 0.5), &m());
        assert_eq!(ops.len(), 1);
        let PaintOp::FillPath { color, path } = &ops[0] else { panic!("{ops:?}") };
        assert_eq!(color, "rgb(9,8,7)");
        assert_eq!(path[0], Seg::MoveTo(15.0, 20.0));
        assert_eq!(arcs(path), 4);
        assert!(matches!(path[2], Seg::ArcTo(_, _, _, _, r) if r == 5.0));
    }

    #[test]
    fn square_fill_keeps_plain_fill_op() {
        let ops = plan(&fill_item(RectF::new(1.0, 1.0, 2.0, 1.0), 0.0), &m());
        assert_eq!(
            ops,
            vec![PaintOp::Fill { x: 10.0, y: 20.0, w: 20.0, h: 20.0, color: "rgb(9,8,7)".into() }]
        );
    }

    #[test]
    fn radius_is_clamped_to_half_the_smaller_side() {
        // 4x2 cells = 40x40 px at (0,0); radius 10 cells = 100px -> clamped to 20.
        let ops = plan(&fill_item(RectF::new(0.0, 0.0, 4.0, 2.0), 10.0), &m());
        let PaintOp::FillPath { path, .. } = &ops[0] else { panic!() };
        assert!(path.iter().all(|g| !matches!(g, Seg::ArcTo(_, _, _, _, r) if *r != 20.0)));
        assert_eq!(arcs(path), 4);
        // Wide rect: 8x1 cells = 80x20 px -> clamp is h/2 = 10.
        let ops = plan(&fill_item(RectF::new(0.0, 0.0, 8.0, 1.0), 10.0), &m());
        let PaintOp::FillPath { path, .. } = &ops[0] else { panic!() };
        assert_eq!(path[0], Seg::MoveTo(10.0, 0.0));
    }

    fn rborder(chars: BorderChars, w: f32, h: f32, radius: f32) -> DisplayList {
        let mut l = border(chars, w, h);
        if let DisplayItem::Border { radius: r, .. } = &mut l.items[0] {
            *r = radius;
        }
        l
    }

    #[test]
    fn rounded_border_strokes_with_radius_and_clips_ring_to_silhouette() {
        // Single set but radius 1 cell (10px): rounded vector frame, ring clipped.
        let ops = plan(&rborder(BorderChars::single(), 6.0, 4.0, 1.0), &m());
        assert_eq!(ops[0], PaintOp::Save);
        let PaintOp::ClipPath { path } = &ops[1] else { panic!("{ops:?}") };
        assert_eq!(arcs(path), 4);
        assert!(matches!(ops[2], PaintOp::Fill { .. }));
        let restore = ops.iter().position(|o| *o == PaintOp::Restore).unwrap();
        assert!(ops[2..restore].iter().all(|o| matches!(o, PaintOp::Fill { .. })));
        let s = strokes(&ops);
        assert_eq!(s.len(), 1);
        assert_eq!(arcs(s[0]), 4);
        assert!(matches!(s[0][2], Seg::ArcTo(_, _, _, _, r) if r == 10.0));
        // Same ring area as the square frame: 6*4 - 4*2 = 16 cells.
        let area: f64 = ops
            .iter()
            .filter_map(|o| if let PaintOp::Fill { w, h, .. } = o { Some(w * h) } else { None })
            .sum();
        assert_eq!(area, 16.0 * 200.0);
    }

    fn fill_then_border(chars: BorderChars, radius: f32) -> DisplayList {
        let rect = RectF::new(2.0, 1.0, 6.0, 4.0);
        DisplayList {
            items: vec![
                DisplayItem::Fill { node: NodeId(1), rect, radius, fg: AnsiColor::Reset, bg: AnsiColor::TrueColor(9, 8, 7) },
                DisplayItem::Border { node: NodeId(1), rect, radius, chars, fg: AnsiColor::TrueColor(1, 2, 3), bg: AnsiColor::TrueColor(9, 8, 7) },
            ],
        }
    }

    #[test]
    fn rounded_frame_fill_follows_the_stroke_not_the_cell_box() {
        // 6x4 cells at (2,1) = 60x80 px at (20,20); the stroke runs through the cell centres:
        // x 25..75, y 30..90 (hairline-snapped). The background must not reach past it.
        for list in [fill_then_border(BorderChars::rounded(), 0.0), fill_then_border(BorderChars::single(), 1.0)] {
            let ops = plan(&list, &m());
            let stroke = strokes(&ops)[0].clone();
            let fills: Vec<_> = ops.iter().filter(|o| matches!(o, PaintOp::FillPath { .. })).collect();
            assert_eq!(fills.len(), 1, "{ops:?}");
            let PaintOp::FillPath { path, color } = fills[0] else { unreachable!() };
            assert_eq!(color, "rgb(9,8,7)");
            assert_eq!(*path, stroke, "fill path equals the stroke path");
            // No plain full-box Fill of the node remains.
            assert!(!ops.iter().any(|o| matches!(o, PaintOp::Fill { w, h, .. } if *w >= 60.0 && *h >= 80.0)), "{ops:?}");
        }
        // Square frames and unframed rounded fills are unchanged.
        let sq = plan(&fill_then_border(BorderChars::single(), 0.0), &m());
        assert!(sq.iter().any(|o| matches!(o, PaintOp::Fill { w, h, .. } if *w == 60.0 && *h == 80.0)));
    }

    #[test]
    fn rounded_border_radius_clamps_and_small_frames_fall_back() {
        let ops = plan(&rborder(BorderChars::single(), 4.0, 2.0, 50.0), &m());
        let s = strokes(&ops);
        // Stroke rect is 30x20 px (centres) -> radius <= 10.
        assert!(matches!(s[0][2], Seg::ArcTo(_, _, _, _, r) if r == 10.0));
        let one = plan(&rborder(BorderChars::single(), 1.0, 3.0, 1.0), &m());
        assert!(strokes(&one).is_empty());
        assert!(!one.iter().any(|o| matches!(o, PaintOp::ClipPath { .. })));
    }

    #[test]
    fn zero_radius_border_is_unchanged() {
        let ops = plan(&rborder(BorderChars::single(), 5.0, 3.0, 0.0), &m());
        assert!(!ops.iter().any(|o| matches!(o, PaintOp::ClipPath { .. } | PaintOp::Save)));
    }

    fn p(x: f32, y: f32) -> PointF {
        PointF { x, y }
    }

    fn path_item(fill: Option<AnsiColor>, stroke: Option<(AnsiColor, f32)>) -> DisplayList {
        DisplayList {
            items: vec![DisplayItem::Path {
                node: NodeId(3),
                cmds: vec![
                    PathCmd::MoveTo(p(1.0, 1.0)),
                    PathCmd::LineTo(p(2.5, 1.0)),
                    PathCmd::QuadTo(p(3.0, 1.5), p(2.5, 2.0)),
                    PathCmd::CubicTo(p(2.0, 2.5), p(1.5, 2.5), p(1.0, 2.0)),
                    PathCmd::Close,
                ],
                fill,
                stroke,
            }],
        }
    }

    fn expected_segs() -> Vec<Seg> {
        vec![
            Seg::MoveTo(10.0, 20.0),
            Seg::LineTo(25.0, 20.0),
            Seg::QuadTo(30.0, 30.0, 25.0, 40.0),
            Seg::CubicTo(20.0, 50.0, 15.0, 50.0, 10.0, 40.0),
            Seg::Close,
        ]
    }

    #[test]
    fn path_fill_only() {
        let ops = plan(&path_item(Some(AnsiColor::TrueColor(1, 2, 3)), None), &m());
        assert_eq!(ops, vec![PaintOp::FillPath { color: "rgb(1,2,3)".into(), path: expected_segs() }]);
    }

    #[test]
    fn path_stroke_only_width_is_cells_times_cell_width() {
        let ops = plan(&path_item(None, Some((AnsiColor::TrueColor(4, 5, 6), 0.25))), &m());
        assert_eq!(
            ops,
            vec![PaintOp::Stroke { color: "rgb(4,5,6)".into(), width: 2.5, path: expected_segs() }]
        );
    }

    #[test]
    fn path_fill_then_stroke_and_empty_paths() {
        let both = path_item(
            Some(AnsiColor::TrueColor(1, 2, 3)),
            Some((AnsiColor::TrueColor(4, 5, 6), 1.0)),
        );
        let ops = plan(&both, &m());
        assert_eq!(ops.len(), 2);
        assert!(matches!(ops[0], PaintOp::FillPath { .. }));
        assert!(matches!(&ops[1], PaintOp::Stroke { width, .. } if *width == 10.0));
        // Neither fill nor stroke: nothing to paint.
        assert!(plan(&path_item(None, None), &m()).is_empty());
        let empty = DisplayList {
            items: vec![DisplayItem::Path {
                node: NodeId(1),
                cmds: vec![],
                fill: Some(AnsiColor::Reset),
                stroke: None,
            }],
        };
        assert!(plan(&empty, &m()).is_empty());
    }

    #[test]
    fn fractional_rect_maps_to_pixels() {
        let ops = plan(&fill_item(RectF::new(0.5, 0.25, 1.5, 1.5), 0.0), &m());
        assert_eq!(
            ops,
            vec![PaintOp::Fill { x: 5.0, y: 5.0, w: 15.0, h: 30.0, color: "rgb(9,8,7)".into() }]
        );
        // Adjacent fractional fills share an exact device-pixel edge (no seam).
        let mut mm = m();
        mm.dpr = 2.0;
        let a = plan(&fill_item(RectF::new(0.0, 0.0, 1.55, 1.0), 0.0), &mm);
        let b = plan(&fill_item(RectF::new(1.55, 0.0, 1.0, 1.0), 0.0), &mm);
        let (PaintOp::Fill { x: ax, w: aw, .. }, PaintOp::Fill { x: bx, .. }) = (&a[0], &b[0]) else {
            panic!()
        };
        assert_eq!(ax + aw, *bx);
    }

    #[test]
    fn loaded_styled_faces_drop_synthesis_and_mono_italic_keeps_slant() {
        let faces = LoadedFaces::from_csv(
            "oxi-mono,oxi-sans,oxi-mono-bold,oxi-sans-bold,oxi-sans-italic,oxi-sans-bold-italic",
        );
        let m = bundled(9.6);

        // Sans bold, italic, bold-italic pick the exact styled family with NO CSS bold/italic keyword.
        for (bold, italic, want_sans) in [
            (false, false, "24px \"oxi-sans\", sans-serif"),
            (true, false, "24px \"oxi-sans-bold\", sans-serif"),
            (false, true, "24px \"oxi-sans-italic\", sans-serif"),
            (true, true, "24px \"oxi-sans-bold-italic\", sans-serif"),
        ] {
            let ops = plan_with_faces(
                &shaped_list(AnsiColor::Reset, Modifiers { bold, underline: false, italic }),
                &m,
                faces,
            );
            let r = runs(&ops);
            assert_eq!(r[0].3, want_sans, "sans ({bold},{italic})");
        }

        // Mono fallback inside shaped run + unshaped mono Text + CellGrid:
        // - mono bold -> real oxi-mono-bold (no "bold " prefix)
        // - mono italic -> synthetic "italic " on oxi-mono
        // - mono bold+italic -> real oxi-mono-bold + synthetic "italic "
        for (bold, italic, want_mono_shaped, want_mono_cell) in [
            (true, false, "24px \"oxi-mono-bold\", monospace", "16px \"oxi-mono-bold\""),
            (false, true, "italic 24px \"oxi-mono\", monospace", "italic 16px \"oxi-mono\""),
            (true, true, "italic 24px \"oxi-mono-bold\", monospace", "italic 16px \"oxi-mono-bold\""),
        ] {
            let mods = Modifiers { bold, underline: false, italic };
            let shaped_ops = plan_with_faces(&shaped_list(AnsiColor::Reset, mods), &m, faces);
            assert_eq!(runs(&shaped_ops)[2].3, want_mono_shaped, "mono shaped ({bold},{italic})");

            let mono_text = DisplayList {
                items: vec![DisplayItem::Text {
                    node: NodeId(1),
                    origin: PointF { x: 0.0, y: 0.0 },
                    clip: RectF::new(0.0, 0.0, 4.0, 1.0),
                    glyphs: vec![Glyph { x: 0.0, y: 0.0, ch: 'A', advance: 1.0 }],
                    fg: AnsiColor::Reset,
                    bg: AnsiColor::Reset,
                    mods,
                    shaped: None,
                }],
            };
            let cell_ops = plan_with_faces(&mono_text, &m, faces);
            let font = cell_ops
                .iter()
                .find_map(|o| if let PaintOp::Text { font, .. } = o { Some(font.as_str()) } else { None })
                .unwrap();
            assert_eq!(font, want_mono_cell, "mono unshaped ({bold},{italic})");
        }
    }

    #[cfg(feature = "local")]
    #[test]
    fn loaded_faces_driven_by_bundle_metrics_matches_bundled_slots() {
        let metrics = oxiterm_renderer::text::bundle::FontBundle::metrics();
        let faces = LoadedFaces::from_ids(metrics.faces.iter().map(|f| f.id));
        assert!(faces.mono_bold && faces.sans_bold && faces.sans_italic && faces.sans_bold_italic);
        assert!(!faces.mono_italic && !faces.mono_bold_italic);
    }

    #[test]
    fn stream_frame_paints_in_z_order_under_overlapping_window_and_scroll_clip() {
        let video_node = NodeId(5);
        let window_node = NodeId(10);
        let list = DisplayList {
            items: vec![
                DisplayItem::Fill {
                    node: NodeId(0),
                    rect: RectF::new(0.0, 0.0, 80.0, 24.0),
                    radius: 0.0,
                    fg: AnsiColor::Reset,
                    bg: AnsiColor::Reset,
                },
                DisplayItem::PushClip { rect: RectF::new(1.0, 2.0, 40.0, 10.0) },
                DisplayItem::Fill {
                    node: video_node,
                    rect: RectF::new(2.0, 3.0, 22.0, 12.0),
                    radius: 0.0,
                    fg: AnsiColor::Reset,
                    bg: AnsiColor::TrueColor(0, 0, 0),
                },
                DisplayItem::Border {
                    node: video_node,
                    rect: RectF::new(2.0, 3.0, 22.0, 12.0),
                    radius: 0.0,
                    chars: BorderChars::single(),
                    fg: AnsiColor::TrueColor(255, 255, 255),
                    bg: AnsiColor::Reset,
                },
                DisplayItem::CellGrid {
                    rect: RectF::new(3.0, 4.0, 20.0, 10.0),
                    cells: vec![GridCell {
                        ch: ' ',
                        fg: AnsiColor::Reset,
                        bg: AnsiColor::Reset,
                        mods: Modifiers::default(),
                        skip: false,
                    }],
                },
                DisplayItem::PopClip,
                // Higher z-index floating window overlapping the video rect:
                DisplayItem::Fill {
                    node: window_node,
                    rect: RectF::new(10.0, 6.0, 15.0, 6.0),
                    radius: 0.0,
                    fg: AnsiColor::Reset,
                    bg: AnsiColor::TrueColor(30, 40, 50),
                },
            ],
        };
        let slot = StreamSlot {
            stream_id: 7,
            target_node: video_node.0,
            rect: StreamRect::new(3.0, 4.0, 20.0, 10.0),
            clip: None,
            frame_w: 400,
            frame_h: 200,
            has_frame: true,
        };
        let ops = plan_with_streams(&list, &m(), &[slot]);
        let stream_pos = ops
            .iter()
            .position(|o| matches!(o, PaintOp::StreamFrame { stream_id: 7, .. }))
            .expect("StreamFrame must be emitted");
        let overlay_pos = ops
            .iter()
            .position(|o| matches!(o, PaintOp::Fill { color, .. } if color == "rgb(30,40,50)"))
            .expect("overlapping z-index window Fill must be emitted");
        assert!(
            stream_pos < overlay_pos,
            "stream frame ({stream_pos}) must paint before overlapping z-index window ({overlay_pos})"
        );
        // Must sit inside the scroll PushClip..PopClip Save/Restore pair.
        let clip_push = ops
            .iter()
            .position(|o| matches!(o, PaintOp::ClipRect { x, y, w, h } if *x == 10.0 && *y == 40.0 && *w == 400.0 && *h == 200.0))
            .unwrap();
        assert!(clip_push < stream_pos);
        // Save/Restore must stay balanced.
        assert_eq!(
            ops.iter().filter(|o| **o == PaintOp::Save).count(),
            ops.iter().filter(|o| **o == PaintOp::Restore).count()
        );
    }

    #[test]
    fn ba_us1_12_stream_does_not_swallow_unrelated_sibling_cell_grid() {
        let video_node = NodeId(5);
        let list = DisplayList {
            items: vec![
                DisplayItem::Fill {
                    node: video_node,
                    rect: RectF::new(2.0, 3.0, 22.0, 12.0),
                    radius: 0.0,
                    fg: AnsiColor::Reset,
                    bg: AnsiColor::TrueColor(0, 0, 0),
                },
                DisplayItem::Border {
                    node: video_node,
                    rect: RectF::new(2.0, 3.0, 22.0, 12.0),
                    radius: 0.0,
                    chars: BorderChars::single(),
                    fg: AnsiColor::TrueColor(255, 255, 255),
                    bg: AnsiColor::Reset,
                },
                // Unrelated higher-z-order sibling CellGrid at a different rect (overlapping video):
                DisplayItem::CellGrid {
                    rect: RectF::new(10.0, 6.0, 5.0, 1.0),
                    cells: vec![GridCell {
                        ch: 'X',
                        fg: AnsiColor::TrueColor(255, 0, 0),
                        bg: AnsiColor::TrueColor(10, 20, 30),
                        mods: Modifiers::default(),
                        skip: false,
                    }],
                },
            ],
        };
        let slot = StreamSlot {
            stream_id: 9,
            target_node: video_node.0,
            rect: StreamRect::new(3.0, 4.0, 20.0, 10.0),
            clip: None,
            frame_w: 320,
            frame_h: 180,
            has_frame: true,
        };
        let ops = plan_with_streams(&list, &m(), &[slot]);
        let stream_pos = ops
            .iter()
            .position(|o| matches!(o, PaintOp::StreamFrame { stream_id: 9, .. }))
            .expect("StreamFrame must be emitted");
        let sibling_glyph_pos = ops
            .iter()
            .position(|o| matches!(o, PaintOp::Text { ch: 'X', .. }))
            .expect("unrelated sibling CellGrid glyph must NOT be swallowed by stream");
        assert!(
            stream_pos < sibling_glyph_pos,
            "stream frame ({stream_pos}) must paint before sibling CellGrid ({sibling_glyph_pos})"
        );
    }

    #[test]
    fn ba_us1_12_stream_clipped_out_or_invalid_rect_emits_no_ops() {
        let base_slot = StreamSlot {
            stream_id: 11,
            target_node: 0,
            rect: StreamRect::new(2.0, 2.0, 20.0, 10.0),
            clip: None,
            frame_w: 320,
            frame_h: 180,
            has_frame: true,
        };
        // Disjoint clip -> completely clipped out, 0 ops.
        let mut disjoint = base_slot.clone();
        disjoint.clip = Some(StreamRect::new(50.0, 50.0, 10.0, 10.0));
        assert!(plan_cell_streams(&m(), &[disjoint]).is_empty());

        // Non-finite or huge rect / clip -> 0 ops, no NaN/Inf in PaintOps.
        for bad_slot in [
            StreamSlot { rect: StreamRect::new(f32::NAN, 0.0, 10.0, 10.0), ..base_slot.clone() },
            StreamSlot { rect: StreamRect::new(0.0, 0.0, 1.0e38, 10.0), ..base_slot.clone() },
            StreamSlot { clip: Some(StreamRect::new(f32::INFINITY, 0.0, 10.0, 10.0)), ..base_slot.clone() },
            StreamSlot { clip: Some(StreamRect::new(0.0, 0.0, -5.0, 10.0)), ..base_slot },
        ] {
            let ops = plan_cell_streams(&m(), &[bad_slot]);
            assert!(ops.is_empty(), "invalid/huge stream rect must emit zero ops: {ops:?}");
        }
    }
}
