//! Helper types for spatial layout metrics and mouse interaction tests.
//!
//! Exposes structures representing bounding boxes, collected document layouts,
//! and hit-testers checking interaction boundaries.

use std::collections::HashMap;
use oxiterm_proto::dom::NodeId;
use serde::{Deserialize, Serialize};

/// Converts a style length or layout coordinate in cell units to whole cells.
///
/// The single TUI rounding rule for consumers that work in cells: `round()` then clamp
/// at zero. (A bare `as u16` would truncate, disagreeing with layout's rounding.)
pub fn to_cells(v: f32) -> u16 {
    v.round().max(0.0) as u16
}

/// Bounding rectangle of an element on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Rect {
    /// The X coordinate of the top-left corner.
    pub x: f32,
    /// The Y coordinate of the top-left corner.
    pub y: f32,
    /// The width of the rectangle.
    pub width: f32,
    /// The height of the rectangle.
    pub height: f32,
}

/// A [`Rect`] snapped to whole terminal cells (see [`to_cells`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CellRect {
    /// Left column.
    pub x: u16,
    /// Top row.
    pub y: u16,
    /// Width in columns.
    pub width: u16,
    /// Height in rows.
    pub height: u16,
}

impl Rect {
    /// Snaps this rectangle to whole cells for cell-based consumers (cursor, scroll, etc.).
    pub fn cells(&self) -> CellRect {
        CellRect {
            x: to_cells(self.x),
            y: to_cells(self.y),
            width: to_cells(self.width),
            height: to_cells(self.height),
        }
    }

    /// Checks if a given (x, y) point (cell units; a cell centre is `col + 0.5`) is within
    /// the boundaries of the rectangle.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.width &&
        y >= self.y && y < self.y + self.height
    }

    /// The overlap of two rectangles (zero-sized when they do not touch).
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = (self.x + self.width).min(o.x + o.width);
        let y1 = (self.y + self.height).min(o.y + o.height);
        Rect { x: x0, y: y0, width: (x1 - x0).max(0.0), height: (y1 - y0).max(0.0) }
    }

    /// Whether this rectangle shows anything inside `clip`: a positive overlap, or, for a
    /// zero-sized rectangle, its position lying inside the clip.
    pub fn shows_in(&self, clip: &Rect) -> bool {
        if self.width <= 0.0 || self.height <= 0.0 {
            return clip.contains(self.x, self.y);
        }
        let o = self.intersect(clip);
        o.width > 0.0 && o.height > 0.0
    }
}

/// A box that clips its content (`overflow-y`), with its scroll state of this frame. All
/// rectangles are in layout space (the same space as [`LayoutResult::nodes`]: page scroll and
/// centering not applied, outer boxes' scroll already applied).
#[derive(Debug, Clone, PartialEq)]
pub struct ScrollBoxInfo {
    /// The clipping box.
    pub node: NodeId,
    /// The area content is clipped to (inside the border, without the scrollbar column).
    pub viewport: Rect,
    /// The scrollbar column (inside the border, right edge); zero-width for `hidden`.
    pub bar: Rect,
    /// The rectangle the box's own clip is applied to (its ancestors' clip), if any.
    pub outer_clip: Option<Rect>,
    /// Whether the user can scroll it (`overflow-y: scroll | auto`; `hidden` only clips).
    pub scrollable: bool,
    /// Whether a scrollbar is drawn (scrollable and the content overflows).
    pub bar_visible: bool,
    /// Natural height of the content, in cells (unrounded).
    pub content_h: f32,
    /// Current offset in whole cells (already clamped).
    pub offset: u16,
    /// Largest offset (`ceil(content_h - viewport height)`, at least 0).
    pub max: u16,
    /// Top of the box's inner area in unscrolled layout space (used to reveal a node).
    pub natural_inner_y: f32,
}

/// The aggregated layout results of a THTML document.
#[derive(Debug, Clone, Default)]
pub struct LayoutResult {
    /// Map of active node IDs to their computed bounding rectangles.
    pub nodes: HashMap<NodeId, Rect>,
    /// Sorted list of node IDs determining drawing and hit-testing order (bottom-most to top-most).
    pub paint_order: Vec<NodeId>,
    /// The total height of the scrollable content, in cells (fractional in GUI mode; whole cells in TUI mode).
    pub total_height: f32,
    /// Shaped layouts of the text leaves and buttons whose font is not the root default (GUI
    /// mode only; empty otherwise, and for every mono page). The display-list builder paints
    /// these nodes from the stored layout and never shapes again (Phase 6.4).
    pub shaped: HashMap<NodeId, std::sync::Arc<crate::text::layout::TextLayout>>,
    /// Clip rectangle of every node that lies inside a clipping box (`overflow-y`): painting and
    /// hit-testing stop at it. Absent for nodes outside any such box.
    pub clips: HashMap<NodeId, Rect>,
    /// The clipping boxes, outer boxes before the boxes inside them.
    pub scroll_boxes: Vec<ScrollBoxInfo>,
}

impl LayoutResult {
    /// Computes offset values needed to center the content of the root node on the screen.
    ///
    /// Horizontal centering tracks the first child's width. Vertical centering tracks the
    /// *total content extent* ([`Self::total_height`]) — NOT the first child's height — so
    /// that overflowing content (taller than the viewport) gets `oy = 0`. Centering on the
    /// first child's height would shift a tall document downward and steal exactly that many
    /// rows from the scroll range, hiding the bottom of the document from the scroll clamp.
    pub fn get_centering_offset(&self, doc: &crate::document::THTMLDocument, view_w: u16, view_h: u16) -> (u16, u16) {
        let target_node_id = if let Some(root_node) = doc.get_node(doc.root) {
            root_node.children.first().copied().unwrap_or(doc.root)
        } else {
            doc.root
        };

        let ox = if let Some(rect) = self.nodes.get(&target_node_id) {
            if f32::from(view_w) > rect.width { ((f32::from(view_w) - rect.width) / 2.0) as u16 } else { 0 }
        } else {
            0
        };
        let oy = if self.total_height.is_finite() && f32::from(view_h) > self.total_height {
            ((f32::from(view_h) - self.total_height.max(0.0)) / 2.0) as u16
        } else {
            0
        };
        (ox, oy)
    }
}

/// Hit tester for mapping cursor coordinates onto layout nodes.
pub struct HitTester<'a> {
    /// Reference to the active layout result.
    pub result: &'a LayoutResult,
}

impl<'a> HitTester<'a> {
    /// Creates a new hit tester referencing the given layout result.
    pub fn new(result: &'a LayoutResult) -> Self {
        Self { result }
    }

    /// Finds the top-most visible child node covering the specified point (cell units).
    pub fn find_node(&self, col: f32, row: f32) -> Option<NodeId> {
        if !self.result.paint_order.is_empty() {
            for &id in self.result.paint_order.iter().rev() {
                if let Some(rect) = self.result.nodes.get(&id) {
                    if rect.contains(col, row) && self.in_clip(id, col, row) {
                        return Some(id);
                    }
                }
            }
            return None;
        }

        let mut best_node = None;
        let mut best_area = f32::MAX;

        for (id, rect) in &self.result.nodes {
            if rect.contains(col, row) && self.in_clip(*id, col, row) {
                let area = rect.width * rect.height;
                if area <= best_area {
                    best_area = area;
                    best_node = Some(*id);
                }
            }
        }

        best_node
    }

    /// Whether the point is inside the node's clip (always true for an unclipped node).
    fn in_clip(&self, id: NodeId, col: f32, row: f32) -> bool {
        self.result.clips.get(&id).is_none_or(|c| c.contains(col, row))
    }

    /// Determines if a node responds to user input (e.g. is a Button, Input, or has an HTMX event).
    pub fn is_interactive(&self, id: NodeId, doc: &crate::document::THTMLDocument) -> bool {
        if let Some(node) = doc.arena.get(id) {
            matches!(node.tag, oxiterm_proto::dom::NodeTag::Button | oxiterm_proto::dom::NodeTag::Input) || node.attrs.event_htmx.is_some()
        } else {
            false
        }
    }
}
