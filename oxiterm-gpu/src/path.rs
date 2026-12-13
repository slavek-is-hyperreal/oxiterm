//! Vector path tessellation via `lyon_tessellation` for [`crate::GpuSink`] (Stage 5.6).
//!
//! Translates [`PathCmd`] items into bounded pixel-space geometry (`FillRule::NonZero` fills
//! and `Butt`/`Miter` strokes matching `oxiterm-fb`), rejecting non-finite or oversized inputs
//! before `lyon_tessellation` allocates or subdivides.

use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use lyon_tessellation::geometry_builder::{
    FillGeometryBuilder, GeometryBuilder, GeometryBuilderError, StrokeGeometryBuilder,
};
use lyon_tessellation::math::{point, Point};
use lyon_tessellation::path::Path as LyonPath;
use lyon_tessellation::{
    FillOptions, FillRule, FillTessellator, FillVertex, LineCap, LineJoin, StrokeOptions,
    StrokeTessellator, StrokeVertex, VertexId,
};
use oxiterm_renderer::render::display_list::{PathCmd, PointF};

/// Maximum number of commands accepted in a single `DisplayItem::Path`.
///
/// Hostile lists with hundreds of thousands of commands are rejected in O(1) before building a
/// `lyon` path or tessellating.
pub const MAX_PATH_CMDS: usize = 32_768;

/// Maximum pixel stroke width handed to `lyon_tessellation` (matches `oxiterm-fb`).
pub const MAX_STROKE_PX: f64 = 1.0e4;

/// Coordinate clamp bound in surface pixels (matches `oxiterm-fb` and `sink::LIM`).
pub const LIM_PX: f64 = 1.0e5;

/// Upper bound on the number of line segments the curves of one `DisplayItem::Path` may flatten
/// into at [`PATH_FLATTEN_TOLERANCE`] (estimated with Wang's formula before `lyon` is called).
/// `lyon` keeps every flattened segment in its own event queue before emitting a vertex, so the
/// output caps alone do not bound memory (BA-56-01).
pub const MAX_FLATTENED_SEGMENTS: usize = 16_384;

/// Vertices a tessellation may emit per estimated flattened segment (plus [`PATH_VERTEX_SLACK`]).
/// A simple outline needs about one vertex per edge; a path emitting far more is dominated by
/// self-intersections, whose sweep cost is superlinear (BA-56-02).
pub const PATH_VERTICES_PER_SEGMENT: usize = 12;

/// Constant slack added to the per-segment vertex budget.
pub const PATH_VERTEX_SLACK: usize = 1_024;

/// Wall-clock backstop for one tessellation call (hostile input only, see BA-56-02).
pub const PATH_TESSELLATION_BUDGET: std::time::Duration = std::time::Duration::from_millis(25);

/// Wall-clock budget for all path tessellation of one frame (hostile input only, see BA-56-02).
pub const PATH_FRAME_BUDGET: std::time::Duration = std::time::Duration::from_millis(120);

/// Paths with at most this many estimated segments are tessellated even past the hard frame
/// ceiling (at most ~100 intersections: microseconds), so a hostile frame still draws rectangles.
pub const TINY_PATH_SEGMENTS: usize = 16;

/// Wall-clock allowance of a small item once the frame budget is spent.
pub const PATH_SPENT_BUDGET: std::time::Duration = std::time::Duration::from_millis(1);

/// Paths with at most this many estimated segments are still tessellated after the frame budget
/// is spent (cost is trivial), so hostile items cannot starve ordinary ones.
pub const CHEAP_PATH_SEGMENTS: usize = 256;

/// Flattening tolerance in surface pixels for quadratic/cubic Bezier curves.
pub const PATH_FLATTEN_TOLERANCE: f32 = 0.025;

/// Maximum tessellated vertices permitted from a single `DisplayItem::Path` (fill + stroke).
pub const MAX_PATH_VERTICES_PER_ITEM: usize = 131_072;

/// Maximum tessellated indices permitted from a single `DisplayItem::Path` (fill + stroke).
pub const MAX_PATH_INDICES_PER_ITEM: usize = 393_216;

/// Soft upper bound on path vertices queued into a single render pass (~6 MiB at 24 B/vertex).
pub(crate) const MAX_PATH_VERTICES_PER_PASS: usize = 262_144;

/// Soft upper bound on path indices queued into a single render pass (~3 MiB at 4 B/index).
pub(crate) const MAX_PATH_INDICES_PER_PASS: usize = 786_432;

/// GPU vertex emitted by `lyon_tessellation` for `shaders/path.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct PathVertex {
    pub pos: [f32; 2],
    pub color: [f32; 4],
}

/// Sanitized pixel-space representation of a [`DisplayItem::Path`].
pub(crate) struct PreparedPath {
    pub path: LyonPath,
    pub stroke_px: f64,
    /// Upper bound on the flattened line segments of `path` at [`PATH_FLATTEN_TOLERANCE`].
    pub est_segments: usize,
}

impl PreparedPath {
    /// Vertex budget for one tessellation of this path, derived from the segment estimate.
    pub fn vertex_budget(&self) -> usize {
        self.est_segments
            .saturating_mul(PATH_VERTICES_PER_SEGMENT)
            .saturating_add(PATH_VERTEX_SLACK)
            .min(MAX_PATH_VERTICES_PER_ITEM)
    }
}

/// Reason a [`DisplayItem::Path`] was skipped or dropped before/during tessellation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathSkip {
    /// Empty command list, non-finite inputs, zero/empty stroke+fill, or culled by clip.
    Ignored,
    /// Exceeded [`MAX_PATH_CMDS`] or tessellation vertex/index bounds.
    Oversized,
}

#[inline]
fn clamp_px(v: f64) -> f32 {
    v.clamp(-LIM_PX, LIM_PX) as f32
}

/// Validates and builds a pixel-space `lyon` path from `cmds` without panicking on malformed
/// command sequences (e.g. `LineTo` before `MoveTo`, consecutive `MoveTo`, `Close` without open
/// subpath).
pub(crate) fn prepare_path(
    cmds: &[PathCmd],
    stroke_cells: Option<f32>,
    has_fill: bool,
    cw: f64,
    ch: f64,
    clip_check: impl FnOnce(f64, f64, f64, f64, f64) -> bool,
) -> Result<PreparedPath, PathSkip> {
    if cmds.is_empty() {
        return Err(PathSkip::Ignored);
    }
    if cmds.len() > MAX_PATH_CMDS {
        return Err(PathSkip::Oversized);
    }
    if let Some(w) = stroke_cells {
        if !w.is_finite() {
            return Err(PathSkip::Ignored);
        }
    }
    let stroke_px =
        stroke_cells.map_or(0.0, |w| (f64::from(w) * cw).clamp(0.0, MAX_STROKE_PX));
    if !has_fill && stroke_px <= 0.0 {
        return Err(PathSkip::Ignored);
    }

    let mut bx0 = f64::INFINITY;
    let mut by0 = f64::INFINITY;
    let mut bx1 = f64::NEG_INFINITY;
    let mut by1 = f64::NEG_INFINITY;
    let mut has_points = false;

    let mut visit_pt = |p: &PointF| -> bool {
        if !p.x.is_finite() || !p.y.is_finite() {
            return false;
        }
        let x = (f64::from(p.x) * cw).clamp(-LIM_PX, LIM_PX);
        let y = (f64::from(p.y) * ch).clamp(-LIM_PX, LIM_PX);
        bx0 = bx0.min(x);
        bx1 = bx1.max(x);
        by0 = by0.min(y);
        by1 = by1.max(y);
        has_points = true;
        true
    };

    for cmd in cmds {
        let ok = match cmd {
            PathCmd::MoveTo(p) | PathCmd::LineTo(p) => visit_pt(p),
            PathCmd::QuadTo(c, p) => visit_pt(c) && visit_pt(p),
            PathCmd::CubicTo(c1, c2, p) => visit_pt(c1) && visit_pt(c2) && visit_pt(p),
            PathCmd::Close => true,
        };
        if !ok {
            return Err(PathSkip::Ignored);
        }
    }

    if !has_points {
        return Err(PathSkip::Ignored);
    }
    let pad = stroke_px / 2.0 + 4.0;
    if !clip_check(bx0, by0, bx1, by1, pad) {
        return Err(PathSkip::Ignored);
    }

    let (path, est_segments) = build_lyon_path(cmds, cw, ch);
    if est_segments > MAX_FLATTENED_SEGMENTS {
        return Err(PathSkip::Oversized);
    }
    Ok(PreparedPath { path, stroke_px, est_segments })
}

/// Wang's bound on the segments needed to flatten a curve of degree `degree` whose largest
/// second difference has length `m`, at [`PATH_FLATTEN_TOLERANCE`].
fn wang_segments(degree: f64, m: f64) -> f64 {
    ((degree * (degree - 1.0) / 8.0) * m / f64::from(PATH_FLATTEN_TOLERANCE)).sqrt().ceil().max(1.0)
}

fn second_diff(a: Point, b: Point, c: Point) -> f64 {
    let dx = f64::from(a.x) - 2.0 * f64::from(b.x) + f64::from(c.x);
    let dy = f64::from(a.y) - 2.0 * f64::from(b.y) + f64::from(c.y);
    dx.hypot(dy)
}

fn build_lyon_path(cmds: &[PathCmd], cw: f64, ch: f64) -> (LyonPath, usize) {
    let mut segs = 0.0f64;
    let to_pt = |p: &PointF| -> Point {
        point(clamp_px(f64::from(p.x) * cw), clamp_px(f64::from(p.y) * ch))
    };

    let mut builder = LyonPath::builder();
    let mut in_subpath = false;
    let mut subpath_start = point(0.0, 0.0);
    let mut cur = point(0.0, 0.0);

    for cmd in cmds {
        match cmd {
            PathCmd::MoveTo(p) => {
                if in_subpath {
                    builder.end(false);
                }
                let pt = to_pt(p);
                builder.begin(pt);
                in_subpath = true;
                subpath_start = pt;
                cur = pt;
            }
            PathCmd::LineTo(p) => {
                if !in_subpath {
                    builder.begin(cur);
                    subpath_start = cur;
                    in_subpath = true;
                }
                let pt = to_pt(p);
                builder.line_to(pt);
                segs += 1.0;
                cur = pt;
            }
            PathCmd::QuadTo(c, p) => {
                if !in_subpath {
                    builder.begin(cur);
                    subpath_start = cur;
                    in_subpath = true;
                }
                let cp = to_pt(c);
                let pt = to_pt(p);
                builder.quadratic_bezier_to(cp, pt);
                segs += wang_segments(2.0, second_diff(cur, cp, pt));
                cur = pt;
            }
            PathCmd::CubicTo(c1, c2, p) => {
                if !in_subpath {
                    builder.begin(cur);
                    subpath_start = cur;
                    in_subpath = true;
                }
                let cp1 = to_pt(c1);
                let cp2 = to_pt(c2);
                let pt = to_pt(p);
                builder.cubic_bezier_to(cp1, cp2, pt);
                segs += wang_segments(
                    3.0,
                    second_diff(cur, cp1, cp2).max(second_diff(cp1, cp2, pt)),
                );
                cur = pt;
            }
            PathCmd::Close => {
                if in_subpath {
                    segs += 1.0;
                    builder.end(true);
                    in_subpath = false;
                    cur = subpath_start;
                }
            }
        }
    }
    if in_subpath {
        builder.end(false);
    }

    (builder.build(), if segs >= usize::MAX as f64 { usize::MAX } else { segs as usize })
}

/// Reusable `lyon_tessellation` tessellators with bounded geometry output.
pub(crate) struct PathTessellator {
    fill: FillTessellator,
    stroke: StrokeTessellator,
    /// Instant after which the running tessellation is aborted and reported `Oversized`.
    deadline: Option<Instant>,
}

impl PathTessellator {
    pub fn new() -> Self {
        Self { fill: FillTessellator::new(), stroke: StrokeTessellator::new(), deadline: None }
    }

    /// Sets the instant after which tessellation calls abort (rolled back, `Oversized`).
    pub fn set_deadline(&mut self, deadline: Option<Instant>) {
        self.deadline = deadline;
    }

    /// Tessellates `path` into `vertices` and `indices` with `color`, stopping and rolling back
    /// cleanly if vertex or index counts exceed `max_vertices` / `max_indices`.
    pub fn tessellate_fill(
        &mut self,
        path: &LyonPath,
        color: [f32; 4],
        vertices: &mut Vec<PathVertex>,
        indices: &mut Vec<u32>,
        max_vertices: usize,
        max_indices: usize,
    ) -> Result<(), PathSkip> {
        let start_v = vertices.len();
        let start_i = indices.len();
        let mut out = BoundedMeshBuilder::new(vertices, indices, color, max_vertices, max_indices, self.deadline);
        let opts = FillOptions::tolerance(PATH_FLATTEN_TOLERANCE).with_fill_rule(FillRule::NonZero);
        let res = self.fill.tessellate_path(path, &opts, &mut out);
        if res.is_err() || out.index_limit_hit {
            vertices.truncate(start_v);
            indices.truncate(start_i);
            return Err(PathSkip::Oversized);
        }
        Ok(())
    }

    /// Tessellates the stroke of `path` with `stroke_px` width (`Butt` cap, `Miter` join, limit 4)
    /// into `vertices` and `indices`, rolling back cleanly on overflow.
    #[allow(clippy::too_many_arguments)]
    pub fn tessellate_stroke(
        &mut self,
        path: &LyonPath,
        stroke_px: f32,
        color: [f32; 4],
        vertices: &mut Vec<PathVertex>,
        indices: &mut Vec<u32>,
        max_vertices: usize,
        max_indices: usize,
    ) -> Result<(), PathSkip> {
        let start_v = vertices.len();
        let start_i = indices.len();
        let mut out = BoundedMeshBuilder::new(vertices, indices, color, max_vertices, max_indices, self.deadline);
        let opts = StrokeOptions::tolerance(PATH_FLATTEN_TOLERANCE)
            .with_line_width(stroke_px)
            .with_line_cap(LineCap::Butt)
            .with_line_join(LineJoin::Miter)
            // `lyon` compares half-miter / stroke_width against `miter_limit`, whereas SVG and
            // `tiny-skia` compare full-miter / stroke_width (= half-miter / half-width) against 4.0.
            .with_miter_limit(2.0);
        let res = self.stroke.tessellate_path(path, &opts, &mut out);
        if res.is_err() || out.index_limit_hit {
            vertices.truncate(start_v);
            indices.truncate(start_i);
            return Err(PathSkip::Oversized);
        }
        Ok(())
    }
}

struct BoundedMeshBuilder<'a> {
    vertices: &'a mut Vec<PathVertex>,
    indices: &'a mut Vec<u32>,
    color: [f32; 4],
    base_vertex: usize,
    max_vertices: usize,
    max_indices: usize,
    index_limit_hit: bool,
    deadline: Option<Instant>,
    ticks: u32,
}

impl<'a> BoundedMeshBuilder<'a> {
    fn new(
        vertices: &'a mut Vec<PathVertex>,
        indices: &'a mut Vec<u32>,
        color: [f32; 4],
        max_vertices: usize,
        max_indices: usize,
        deadline: Option<Instant>,
    ) -> Self {
        let base_vertex = vertices.len();
        Self {
            vertices,
            indices,
            color,
            base_vertex,
            max_vertices,
            max_indices,
            index_limit_hit: false,
            deadline,
            ticks: 0,
        }
    }

    /// True once the wall-clock deadline passed (clock read every 32 calls).
    fn timed_out(&mut self) -> bool {
        self.ticks = self.ticks.wrapping_add(1);
        if !self.ticks.is_multiple_of(32) {
            return false;
        }
        self.deadline.is_some_and(|d| Instant::now() >= d)
    }

    fn push_point(&mut self, p: Point) -> Result<VertexId, GeometryBuilderError> {
        if self.vertices.len() >= self.max_vertices || self.timed_out() {
            return Err(GeometryBuilderError::TooManyVertices);
        }
        let Ok(idx) = u32::try_from(self.vertices.len()) else {
            return Err(GeometryBuilderError::TooManyVertices);
        };
        let local_idx = idx - (self.base_vertex as u32);
        self.vertices.push(PathVertex { pos: [p.x, p.y], color: self.color });
        Ok(VertexId(local_idx))
    }
}

impl GeometryBuilder for BoundedMeshBuilder<'_> {
    fn begin_geometry(&mut self) {}

    fn end_geometry(&mut self) {}

    fn add_triangle(&mut self, a: VertexId, b: VertexId, c: VertexId) {
        if self.index_limit_hit || self.indices.len() + 3 > self.max_indices {
            self.index_limit_hit = true;
            return;
        }
        let base = self.base_vertex as u32;
        self.indices.push(base + a.0);
        self.indices.push(base + b.0);
        self.indices.push(base + c.0);
    }

    fn abort_geometry(&mut self) {
        self.vertices.truncate(self.base_vertex);
    }
}

impl FillGeometryBuilder for BoundedMeshBuilder<'_> {
    fn add_fill_vertex(&mut self, vertex: FillVertex<'_>) -> Result<VertexId, GeometryBuilderError> {
        let p = vertex.position();
        self.push_point(p)
    }
}

impl StrokeGeometryBuilder for BoundedMeshBuilder<'_> {
    fn add_stroke_vertex(&mut self, vertex: StrokeVertex<'_, '_>) -> Result<VertexId, GeometryBuilderError> {
        let p = vertex.position();
        self.push_point(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f32, y: f32) -> PointF {
        PointF { x, y }
    }

    #[test]
    fn hostile_cmd_count_is_rejected_before_tessellation() {
        let cmds = vec![PathCmd::MoveTo(pt(0.0, 0.0)); 200_000];
        let res = prepare_path(&cmds, None, true, 9.6, 20.0, |_, _, _, _, _| true);
        assert!(matches!(res, Err(PathSkip::Oversized)));
    }

    #[test]
    fn non_finite_coords_or_stroke_are_ignored() {
        let bad_pt = [PathCmd::MoveTo(pt(f32::NAN, 1.0)), PathCmd::LineTo(pt(2.0, 2.0))];
        assert!(matches!(
            prepare_path(&bad_pt, None, true, 9.6, 20.0, |_, _, _, _, _| true),
            Err(PathSkip::Ignored)
        ));

        let bad_stroke = [PathCmd::MoveTo(pt(1.0, 1.0)), PathCmd::LineTo(pt(2.0, 2.0))];
        assert!(matches!(
            prepare_path(&bad_stroke, Some(f32::INFINITY), true, 9.6, 20.0, |_, _, _, _, _| true),
            Err(PathSkip::Ignored)
        ));
    }

    #[test]
    fn malformed_subpaths_and_1e20_coords_build_without_panic() {
        let cmds = [
            PathCmd::Close,
            PathCmd::LineTo(pt(1.0, 1.0)),
            PathCmd::MoveTo(pt(1e20, -1e20)),
            PathCmd::MoveTo(pt(2.0, 2.0)),
            PathCmd::CubicTo(pt(1e20, 3.0), pt(4.0, -1e20), pt(5.0, 5.0)),
            PathCmd::Close,
            PathCmd::LineTo(pt(6.0, 6.0)),
        ];
        let prep = prepare_path(&cmds, Some(1e20), true, 9.6, 20.0, |_, _, _, _, _| true)
            .expect("clamped path prepares");
        assert_eq!(prep.stroke_px, MAX_STROKE_PX);
        let mut tess = PathTessellator::new();
        let mut verts = Vec::new();
        let mut idx = Vec::new();
        let _ = tess.tessellate_fill(&prep.path, [1.0; 4], &mut verts, &mut idx, 10_000, 30_000);
        let _ = tess.tessellate_stroke(&prep.path, prep.stroke_px as f32, [1.0; 4], &mut verts, &mut idx, 10_000, 30_000);
    }

    #[test]
    fn vertex_and_index_caps_abort_and_roll_back() {
        let mut cmds = vec![PathCmd::MoveTo(pt(1.0, 1.0))];
        for i in 0..100 {
            let a = (i as f32) * 0.0628;
            cmds.push(PathCmd::CubicTo(
                pt(5.0 + a.cos() * 3.0, 5.0 + a.sin() * 3.0),
                pt(5.0 - a.sin() * 3.0, 5.0 + a.cos() * 3.0),
                pt(5.0 + a.cos() * 2.0, 5.0 + a.sin() * 2.0),
            ));
        }
        cmds.push(PathCmd::Close);
        let prep = prepare_path(&cmds, None, true, 9.6, 20.0, |_, _, _, _, _| true).unwrap();
        let mut tess = PathTessellator::new();
        let mut verts = vec![PathVertex { pos: [0.0, 0.0], color: [0.0; 4] }];
        let mut idx = vec![0u32];
        let res = tess.tessellate_fill(&prep.path, [1.0; 4], &mut verts, &mut idx, 20, 100);
        assert!(matches!(res, Err(PathSkip::Oversized)));
        assert_eq!(verts.len(), 1, "rolled back vertices");
        assert_eq!(idx.len(), 1, "rolled back indices");
    }

    #[test]
    fn sharp_star_miter_bevels_at_svg_limit_4() {
        let star = [
            PathCmd::MoveTo(pt(40.0, 1.5)),
            PathCmd::LineTo(pt(42.2, 7.2)),
            PathCmd::LineTo(pt(36.8, 3.6)),
            PathCmd::LineTo(pt(43.2, 3.6)),
            PathCmd::LineTo(pt(37.8, 7.2)),
            PathCmd::Close,
        ];
        let prep = prepare_path(&star, Some(0.1), true, 9.6, 20.0, |_, _, _, _, _| true).unwrap();
        let mut tess = PathTessellator::new();
        let mut verts = Vec::new();
        let mut idx = Vec::new();
        tess.tessellate_stroke(
            &prep.path,
            prep.stroke_px as f32,
            [1.0; 4],
            &mut verts,
            &mut idx,
            10_000,
            30_000,
        )
        .unwrap();
        let min_y = verts.iter().map(|v| v.pos[1]).fold(f32::INFINITY, f32::min);
        // Star apex is at y = 30.0 (1.5 * 20.0); beveled join stops above 29.8 instead of spiking to 27.36.
        assert!(min_y > 29.5, "expected beveled miter near y=30.0, got min_y={min_y}");
    }

    #[test]
    fn ba_56_01_segment_estimate_rejects_huge_curves_and_keeps_simple_paths() {
        let mut huge = vec![PathCmd::MoveTo(pt(0.0, 0.0))];
        for i in 0..32_000 {
            let s = if i % 2 == 0 { 1.0 } else { -1.0 };
            huge.push(PathCmd::CubicTo(pt(s * 9000.0, 5000.0), pt(-s * 9000.0, -5000.0), pt(s * 100.0, 4000.0 * s)));
        }
        let res = prepare_path(&huge, None, true, 9.6, 20.0, |_, _, _, _, _| true);
        assert!(matches!(res, Err(PathSkip::Oversized)));

        let square = [
            PathCmd::MoveTo(pt(1.0, 1.0)),
            PathCmd::LineTo(pt(8.0, 1.0)),
            PathCmd::LineTo(pt(8.0, 6.0)),
            PathCmd::Close,
        ];
        let prep = prepare_path(&square, None, true, 9.6, 20.0, |_, _, _, _, _| true).unwrap();
        assert!(prep.est_segments <= 8, "{}", prep.est_segments);
        assert!(prep.vertex_budget() >= PATH_VERTEX_SLACK);

        // A big circle-ish arc (quarter, r = 5000 px) stays well under the budget.
        let arc = [PathCmd::MoveTo(pt(500.0, 0.0)), PathCmd::CubicTo(pt(500.0, 275.0), pt(275.0, 500.0), pt(0.0, 500.0))];
        let prep = prepare_path(&arc, Some(1.0), true, 10.0, 10.0, |_, _, _, _, _| true).unwrap();
        assert!(prep.est_segments < 1_000, "{}", prep.est_segments);
    }
}
