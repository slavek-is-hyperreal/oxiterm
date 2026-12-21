//! DOM + layout to [`DisplayList`] builder.
//!
//! Walks the document in historical paint order (`layout.paint_order` when present, otherwise
//! a pre-order walk from the root) and emits, per node, a [`DisplayItem::Fill`], an optional
//! [`DisplayItem::Border`], then a [`DisplayItem::Text`] for Text/Button/Input content or a
//! [`DisplayItem::Legacy`] for Img/Video/Diagram.
//!
//! `RenderMode::Tui` snaps every rect and padding to whole cells (the historical output,
//! guarded by the golden tests). `RenderMode::Gui` keeps the layout's fractional rects and
//! origins; text still wraps against `floor(inner width)` columns and glyph offsets stay in
//! whole cells relative to the (possibly fractional) origin.
//!
//! **Shaped text (Phase 6.4).** A Text/Button node in GUI mode that has a stored layout in
//! `LayoutResult::shaped` (its font is not the root default, see `LayoutEngine::shaped_text`) is
//! emitted from that layout: one `Text` item per node with `shaped: Some(..)`, never re-shaped or
//! re-wrapped. Glyph `x` = `px / 9.6`, glyph `y` = the top of its line box (`line.top px / 20`;
//! the baseline is `y + ShapedRun::baseline`), `advance` = `px / 9.6`. Only glyphs whose origin
//! lies inside the item's `clip` are kept (the same rule as the cell path, on the exact
//! fractional rect instead of whole columns). Inputs never have a shaped layout (they stay on the
//! cell path, so password masking is untouched).

use crate::document::THTMLDocument;
use crate::font::ResolvedFonts;
use crate::text::layout::TextLayout;
use crate::layout::types::{to_cells, LayoutResult};
use crate::render::display_list::{DisplayItem, DisplayList, Glyph, Modifiers, PointF, RectF};
use crate::render::unicode::UnicodeWidthCache;
use oxiterm_proto::dom::{Node, NodeId, NodeTag};
use oxiterm_proto::style::{AnsiColor, Position, RenderMode, WrapMode};
use std::collections::HashMap;

/// Resolved `(fg, bg)` colours per node after inheritance.
pub(crate) type ResolvedColors = HashMap<NodeId, (AnsiColor, AnsiColor)>;

/// Resolves inherited foreground/background colours for every node reachable from the root.
pub(crate) fn precompute_inherited_colors(doc: &THTMLDocument) -> ResolvedColors {
    let mut map = HashMap::new();
    resolve_colors_recursive(doc, doc.root, AnsiColor::Color256(15), AnsiColor::Color256(0), &mut map);
    map
}

fn resolve_colors_recursive(
    doc: &THTMLDocument,
    node_id: NodeId,
    inherited_fg: AnsiColor,
    inherited_bg: AnsiColor,
    map: &mut ResolvedColors,
) {
    if let Some(node) = doc.arena.get(node_id) {
        let fg = match node.style.fg {
            AnsiColor::Reset => inherited_fg,
            c => c,
        };
        let bg = match node.style.bg {
            AnsiColor::Reset => inherited_bg,
            c => c,
        };
        map.insert(node_id, (fg, bg));
        for &child_id in &node.children {
            resolve_colors_recursive(doc, child_id, fg, bg, map);
        }
    }
}

/// Builds the display list for one frame.
///
/// `(start_x, start_y)` is the origin for normally positioned nodes (centering and scroll
/// applied); `(offset_x, offset_y)` is the origin for `Position::Fixed` nodes.
pub(crate) fn build_display_list(
    doc: &THTMLDocument,
    layout: &LayoutResult,
    colors: &ResolvedColors,
    fonts: &ResolvedFonts,
    start: (f32, f32),
    offset: (u16, u16),
    mode: RenderMode,
    static_draggable: bool,
) -> DisplayList {
    let mut list = DisplayList::new();
    let mut clip = ClipState::default();
    if !layout.paint_order.is_empty() {
        let bars = scrollbars_after(doc, layout);
        for (i, &node_id) in layout.paint_order.iter().enumerate() {
            if let Some(&(fg, bg)) = colors.get(&node_id) {
                clip.switch(&mut list, layout.clips.get(&node_id).map(|c| abs_clip(c, start, mode)));
                let from = list.items.len();
                emit_node(&mut list, doc, layout, fonts, node_id, start, offset, mode, static_draggable, fg, bg);
                if let Some(c) = layout.clips.get(&node_id) {
                    trim_text_rows(&mut list.items[from..], &abs_clip(c, start, mode));
                }
            }
            if let Some(boxes) = bars.get(&i) {
                for b in boxes {
                    clip.switch(&mut list, b.outer_clip.as_ref().map(|c| abs_clip(c, start, mode)));
                    emit_scrollbar(&mut list, b, start, mode);
                }
            }
        }
        clip.switch(&mut list, None);
    } else {
        walk(&mut list, doc, layout, colors, fonts, doc.root, start, offset, mode, static_draggable);
    }
    list
}

/// The clip a node is painted under, in screen units (the same origin as the node's own rect).
fn abs_clip(c: &crate::layout::types::Rect, start: (f32, f32), mode: RenderMode) -> RectF {
    let (x, y) = (start.0 + c.x, start.1 + c.y);
    match mode {
        RenderMode::Tui => RectF::new(x.round(), y.round(), c.width.round().max(0.0), c.height.round().max(0.0)),
        RenderMode::Gui => RectF::new(x, y, c.width.max(0.0), c.height.max(0.0)),
    }
}

/// Emits `PushClip` / `PopClip` as the clip of consecutive items changes (never nested: a
/// node's clip already is the intersection of all its boxes' clips).
#[derive(Default)]
struct ClipState {
    cur: Option<RectF>,
}

impl ClipState {
    fn switch(&mut self, list: &mut DisplayList, want: Option<RectF>) {
        if self.cur == want {
            return;
        }
        if self.cur.is_some() {
            list.push(DisplayItem::PopClip);
        }
        if let Some(r) = want {
            list.push(DisplayItem::PushClip { rect: r });
        }
        self.cur = want;
    }
}

/// Drops the glyphs of cell-path text whose row lies outside `clip`, so the wire carries only
/// what shows. Proportional runs keep their glyphs (their face/cluster tables index them).
fn trim_text_rows(items: &mut [DisplayItem], clip: &RectF) {
    for item in items {
        if let DisplayItem::Text { origin, glyphs, shaped: None, .. } = item {
            glyphs.retain(|g| {
                let y = origin.y + g.y;
                y + 1.0 > clip.y && y < clip.y + clip.h
            });
        }
    }
}

/// For every visible scrollbar: the index in `paint_order` of the last node inside its box (the
/// bar is painted after it, over the content), grouped by that index.
fn scrollbars_after<'a>(doc: &THTMLDocument, layout: &'a LayoutResult) -> HashMap<usize, Vec<&'a crate::layout::types::ScrollBoxInfo>> {
    let mut out: HashMap<usize, Vec<&crate::layout::types::ScrollBoxInfo>> = HashMap::new();
    for b in layout.scroll_boxes.iter().filter(|b| b.bar_visible && b.bar.width > 0.0) {
        let Some(first) = layout.paint_order.iter().position(|&id| id == b.node) else { continue };
        let last = first + retained_subtree_len(doc, layout, b.node).saturating_sub(1);
        out.entry(last).or_default().push(b);
    }
    out
}

/// Number of nodes of the subtree of `id` that the layout kept (they are consecutive in the
/// paint order).
fn retained_subtree_len(doc: &THTMLDocument, layout: &LayoutResult, id: NodeId) -> usize {
    if !layout.nodes.contains_key(&id) {
        return 0;
    }
    let Some(node) = doc.arena.get(id) else { return 0 };
    1 + node.children.iter().map(|&c| retained_subtree_len(doc, layout, c)).sum::<usize>()
}

/// Scrollbar colours: a dim track and a lighter thumb (256-colour greys, visible on any theme).
const BAR_TRACK: AnsiColor = AnsiColor::Color256(236);
const BAR_THUMB: AnsiColor = AnsiColor::Color256(245);

/// The track and the thumb of one box's scrollbar, in its gutter column.
fn emit_scrollbar(list: &mut DisplayList, b: &crate::layout::types::ScrollBoxInfo, start: (f32, f32), mode: RenderMode) {
    let track = abs_clip(&b.bar, start, mode);
    if track.w <= 0.0 || track.h <= 0.0 {
        return;
    }
    let content_h = b.content_h.max(track.h);
    let mut thumb_h = (track.h * track.h / content_h).clamp(1.0, track.h);
    let mut travel = track.h - thumb_h;
    let frac = if b.max == 0 { 0.0 } else { f32::from(b.offset.min(b.max)) / f32::from(b.max) };
    let mut thumb_y = track.y + travel * frac;
    if mode == RenderMode::Tui {
        thumb_h = thumb_h.round().max(1.0);
        travel = track.h - thumb_h;
        thumb_y = (track.y + travel * frac).round();
    }
    let radius = if mode == RenderMode::Gui { 0.25 } else { 0.0 };
    list.push(DisplayItem::Fill { node: b.node, rect: track, radius: 0.0, fg: BAR_THUMB, bg: BAR_TRACK });
    list.push(DisplayItem::Fill { node: b.node, rect: RectF::new(track.x, thumb_y, track.w, thumb_h), radius, fg: BAR_TRACK, bg: BAR_THUMB });
}

fn walk(
    list: &mut DisplayList,
    doc: &THTMLDocument,
    layout: &LayoutResult,
    colors: &ResolvedColors,
    fonts: &ResolvedFonts,
    node_id: NodeId,
    start: (f32, f32),
    offset: (u16, u16),
    mode: RenderMode,
    static_draggable: bool,
) {
    let Some(node) = doc.arena.get(node_id) else { return };
    if let Some(&(fg, bg)) = colors.get(&node_id) {
        emit_node(list, doc, layout, fonts, node_id, start, offset, mode, static_draggable, fg, bg);
    }
    for &child_id in &node.children {
        walk(list, doc, layout, colors, fonts, child_id, start, offset, mode, static_draggable);
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_node(
    list: &mut DisplayList,
    doc: &THTMLDocument,
    layout: &LayoutResult,
    fonts: &ResolvedFonts,
    node_id: NodeId,
    start: (f32, f32),
    offset: (u16, u16),
    mode: RenderMode,
    static_draggable: bool,
    fg: AnsiColor,
    bg: AnsiColor,
) {
    let Some(node) = doc.arena.get(node_id) else { return };
    let rect = layout.nodes.get(&node_id).copied().unwrap_or_default();
    let fixed = node.style.position == Position::Fixed && !(static_draggable && node.attrs.draggable.unwrap_or(false));
    let (origin_x, origin_y) = if fixed { (f32::from(offset.0), f32::from(offset.1)) } else { start };
    // TUI: layout rects snap to whole cells with the shared rule. GUI: fractional as laid out.
    let (abs_x, abs_y, rw, rh) = match mode {
        // The position is signed: content scrolled up inside a box lies above its origin.
        RenderMode::Tui => (
            (origin_x.round().clamp(-1.0e6, 1.0e6) as i32 + rect.x.round().clamp(-1.0e6, 1.0e6) as i32) as f32,
            (origin_y.round().clamp(-1.0e6, 1.0e6) as i32 + rect.y.round().clamp(-1.0e6, 1.0e6) as i32) as f32,
            to_cells(rect.width) as f32,
            to_cells(rect.height) as f32,
        ),
        RenderMode::Gui => (
            origin_x + rect.x,
            origin_y + rect.y,
            rect.width.max(0.0),
            rect.height.max(0.0),
        ),
    };
    let radius = node.style.border_radius.unwrap_or(0.0);

    let border_box = RectF::new(abs_x, abs_y, rw, rh);
    list.push(DisplayItem::Fill { node: node_id, rect: border_box, radius, fg, bg });

    let has_border = node.style.border.is_some();
    if let Some(border) = &node.style.border {
        let border_fg = match border.fg {
            AnsiColor::Reset => fg,
            c => c,
        };
        list.push(DisplayItem::Border {
            node: node_id,
            rect: border_box,
            radius,
            chars: border.chars.clone(),
            fg: border_fg,
            bg,
        });
    }

    let (cx, cy) = if has_border { (abs_x + 1.0, abs_y + 1.0) } else { (abs_x, abs_y) };
    let (cw, ch) = if has_border { ((rw - 2.0).max(0.0), (rh - 2.0).max(0.0)) } else { (rw, rh) };
    if let Some(spec) = node.attrs.chart.as_deref() {
        // U.Chart: vectors in GUI mode, the legacy cell painter (with the archaic level) otherwise.
        match mode {
            RenderMode::Gui => list.items.extend(crate::chart::gui_items(spec, node_id, cx, cy, cw, ch, fg, bg)),
            RenderMode::Tui => list.push(DisplayItem::Legacy { node: node_id, content: RectF::new(cx, cy, cw, ch) }),
        }
        return;
    }
    match node.tag {
        NodeTag::Text | NodeTag::Button => {
            let font = fonts.get(node_id);
            let mods = Modifiers { bold: font.bold, underline: false, italic: font.italic };
            let shaped = if mode == RenderMode::Gui { layout.shaped.get(&node_id) } else { None };
            let item = match shaped {
                Some(l) => shaped_text_item(node, node_id, l, cx, cy, cw, ch, mode, fg, bg, mods),
                None => text_item(node, node_id, cx, cy, cw, ch, mode, fg, bg, mods),
            };
            if let Some(item) = item {
                list.push(item);
            }
        }
        NodeTag::Input => list.push(input_item(node, node_id, cx, cy, cw, fg, bg)),
        NodeTag::Img | NodeTag::Video | NodeTag::Diagram => {
            list.push(DisplayItem::Legacy { node: node_id, content: RectF::new(cx, cy, cw, ch) });
        }
        _ => {}
    }
}

/// Lays out Text/Button content (padding, optional word wrap, wide-glyph wrapping) into one
/// positioned-glyph run. Returns `None` when the node has no text.
#[allow(clippy::too_many_arguments)]
fn text_item(
    node: &Node,
    node_id: NodeId,
    content_x: f32,
    content_y: f32,
    content_w: f32,
    content_h: f32,
    mode: RenderMode,
    fg: AnsiColor,
    bg: AnsiColor,
    mods: Modifiers,
) -> Option<DisplayItem> {
    let text = node.text.as_ref()?;
    // Padding: whole cells in TUI, as styled in GUI. (Integer-valued f32 maths is exact.)
    let pad = |v: f32| match mode {
        RenderMode::Tui => to_cells(v) as f32,
        RenderMode::Gui => v.max(0.0),
    };
    // Text and buttons alike: the layout already reserves the padding (Taffy adds it around
    // measured text, and the auto size of wrap:none nodes includes it).
    let (pad_x, pad_y) = (pad(node.style.padding.left), pad(node.style.padding.top));
    let draw_x = content_x + pad_x;
    let draw_y = content_y + pad_y;
    let inner_wf = (content_w - pad_x).max(0.0);
    let inner_hf = (content_h - pad_y).max(0.0);
    // Wrapping and the glyph loop work on whole columns/rows.
    let inner_w = inner_wf.floor().min(f32::from(u16::MAX)) as u16;
    let inner_h = inner_hf.floor().min(f32::from(u16::MAX)) as u16;

    let lines_to_draw: Vec<String> = if node.style.wrap == WrapMode::Word && inner_w > 0 {
        let mut result = Vec::new();
        for line in text.lines() {
            if line.is_empty() {
                result.push(String::new());
                continue;
            }
            let mut current_line = String::new();
            let mut current_line_width = 0;
            let mut line_has_words = false;

            let words = line.split_whitespace();
            for word in words {
                let word_w = UnicodeWidthCache::get().str_width(word);

                if !line_has_words {
                    current_line = word.to_string();
                    current_line_width = word_w;
                    line_has_words = true;
                } else {
                    let joined = u32::from(current_line_width) + 1 + u32::from(word_w);
                    if joined <= u32::from(inner_w) {
                        current_line.push(' ');
                        current_line.push_str(word);
                        current_line_width = joined as u16; // <= the u16 width, checked above
                    } else {
                        result.push(current_line);
                        current_line = word.to_string();
                        current_line_width = word_w;
                    }
                }
            }
            if line_has_words {
                result.push(current_line);
            } else {
                result.push(String::new());
            }
        }
        result
    } else {
        text.lines().map(|s| s.to_string()).collect()
    };

    let mut glyphs = Vec::new();
    // Positions in u32: a line wider than 65,535 columns or a text of more lines must not wrap a
    // u16 back into the box and paint its tail over its head (REL08-02).
    let (inner_w32, inner_h32) = (u32::from(inner_w), u32::from(inner_h));
    let mut cy: u32 = 0;
    for line in lines_to_draw {
        let mut cx: u32 = 0;
        for ch in line.chars() {
            let char_w = u32::from(UnicodeWidthCache::get().width(ch));
            if char_w > 0 {
                if char_w > 1 && cx + char_w > inner_w32 && char_w <= inner_w32 {
                    cx = 0;
                    cy += 1;
                }
                if cx < inner_w32 && cy < inner_h32 {
                    glyphs.push(Glyph { x: cx as f32, y: cy as f32, ch, advance: char_w as f32 });
                }
                cx += char_w;
            }
        }
        cy += 1;
    }

    Some(DisplayItem::Text {
        node: node_id,
        origin: PointF { x: draw_x, y: draw_y },
        clip: RectF::new(draw_x, draw_y, inner_wf, inner_hf),
        glyphs,
        fg,
        bg,
        mods,
        shaped: None,
    })
}

/// Without `text-shaping` no layout is ever stored, so this is never reached.
#[cfg(not(feature = "text-shaping"))]
#[allow(clippy::too_many_arguments)]
fn shaped_text_item(
    _: &Node,
    _: NodeId,
    _: &TextLayout,
    _: f32,
    _: f32,
    _: f32,
    _: f32,
    _: RenderMode,
    _: AnsiColor,
    _: AnsiColor,
    _: Modifiers,
) -> Option<DisplayItem> {
    None
}

/// Emits a Text/Button node from its stored shaped layout (see the module docs). The padding and
/// the content box are computed exactly as `text_item` does, so the origin and clip agree.
#[cfg(feature = "text-shaping")]
#[allow(clippy::too_many_arguments)]
fn shaped_text_item(
    node: &Node,
    node_id: NodeId,
    layout: &TextLayout,
    content_x: f32,
    content_y: f32,
    content_w: f32,
    content_h: f32,
    mode: RenderMode,
    fg: AnsiColor,
    bg: AnsiColor,
    mods: Modifiers,
) -> Option<DisplayItem> {
    use crate::font::{CELL_H_PX, CELL_W_PX};
    use crate::render::display_list::{ShapedRun, FACE_MONO, FACE_SANS};
    use oxiterm_proto::style::FontFace;
    node.text.as_ref()?;
    let pad = |v: f32| match mode {
        RenderMode::Tui => to_cells(v) as f32,
        RenderMode::Gui => v.max(0.0),
    };
    // Text and buttons alike: the layout already reserves the padding (Taffy adds it around
    // measured text, and the auto size of wrap:none nodes includes it).
    let (pad_x, pad_y) = (pad(node.style.padding.left), pad(node.style.padding.top));
    let (draw_x, draw_y) = (content_x + pad_x, content_y + pad_y);
    let (inner_wf, inner_hf) = ((content_w - pad_x).max(0.0), (content_h - pad_y).max(0.0));

    let face_id = |f: FontFace| match f {
        FontFace::Mono => FACE_MONO,
        FontFace::Sans => FACE_SANS,
    };
    let mut glyphs = Vec::new();
    let mut glyph_faces = Vec::new();
    let mut clusters: Vec<(u32, Box<str>)> = Vec::new();
    for line in &layout.lines {
        let y = line.top / CELL_H_PX;
        for g in &line.glyphs {
            let x = g.x / CELL_W_PX;
            // Same rule as the cell path: the glyph origin must lie inside the clip.
            if x >= inner_wf || y >= inner_hf {
                continue;
            }
            let text = layout.cluster_text(g);
            let idx = glyphs.len() as u32;
            glyphs.push(Glyph { x, y, ch: text.chars().next().unwrap_or(' '), advance: g.advance / CELL_W_PX });
            if text.chars().nth(1).is_some() {
                clusters.push((idx, text.into()));
            }
            if g.face != layout.font.face {
                glyph_faces.push((idx, face_id(g.face)));
            }
        }
    }
    let baseline = layout.lines.first().map_or(0.0, |l| (l.baseline - l.top) / CELL_H_PX);
    Some(DisplayItem::Text {
        node: node_id,
        origin: PointF { x: draw_x, y: draw_y },
        clip: RectF::new(draw_x, draw_y, inner_wf, inner_hf),
        glyphs,
        fg,
        bg,
        mods,
        shaped: Some(Box::new(ShapedRun {
            face: face_id(layout.font.face),
            size_px: layout.font.size_px,
            line_height: layout.font.line_height_px / CELL_H_PX,
            baseline,
            glyph_faces,
            clusters,
        })),
    })
}

/// Lays out a single-row input field: text (masked for passwords) padded with `_`.
/// Every char occupies exactly one cell, even wide ones.
fn input_item(
    node: &Node,
    node_id: NodeId,
    content_x: f32,
    content_y: f32,
    content_w: f32,
    fg: AnsiColor,
    bg: AnsiColor,
) -> DisplayItem {
    let text_str = node.text.as_deref().unwrap_or("");
    let is_password = node.attrs.input_type.as_deref().map(|t| t == "password").unwrap_or(false);
    let mut chars = text_str.chars();
    // One glyph per whole column (content_w is integral in TUI, possibly fractional in GUI).
    let cols = content_w.floor().clamp(0.0, f32::from(u16::MAX)) as u16;
    let glyphs = (0..cols)
        .map(|x| {
            let ch = match chars.next() {
                Some(c) => if is_password { '*' } else { c },
                None => '_',
            };
            Glyph { x: x as f32, y: 0.0, ch, advance: 1.0 }
        })
        .collect();
    DisplayItem::Text {
        node: node_id,
        origin: PointF { x: content_x, y: content_y },
        clip: RectF::new(content_x, content_y, content_w, 1.0),
        glyphs,
        fg,
        bg,
        mods: Modifiers::default(),
        shaped: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyph_str(item: &DisplayItem) -> Vec<(i32, i32, char)> {
        match item {
            DisplayItem::Text { glyphs, .. } => {
                glyphs.iter().map(|g| (g.x as i32, g.y as i32, g.ch)).collect()
            }
            other => panic!("expected Text, got {other:?}"),
        }
    }

    fn text_node(tag: NodeTag, text: &str) -> Node {
        let mut n = Node::new(tag);
        n.text = Some(text.to_string());
        n
    }

    #[test]
    fn word_wrap_produces_glyph_rows() {
        let mut n = text_node(NodeTag::Text, "ab cd ef");
        n.style.wrap = WrapMode::Word;
        let item = text_item(&n, NodeId(0), 0.0, 0.0, 5.0, 3.0, RenderMode::Tui, AnsiColor::Reset, AnsiColor::Reset, Modifiers::default()).unwrap();
        let g = glyph_str(&item);
        assert_eq!(
            g,
            vec![(0, 0, 'a'), (1, 0, 'b'), (2, 0, ' '), (3, 0, 'c'), (4, 0, 'd'), (0, 1, 'e'), (1, 1, 'f')]
        );
    }

    #[test]
    fn wide_glyph_wraps_at_edge() {
        let n = text_node(NodeTag::Text, "a\u{4e16}");
        let item = text_item(&n, NodeId(0), 2.0, 1.0, 2.0, 2.0, RenderMode::Tui, AnsiColor::Reset, AnsiColor::Reset, Modifiers::default()).unwrap();
        let DisplayItem::Text { glyphs, origin, .. } = &item else { unreachable!() };
        assert_eq!((origin.x, origin.y), (2.0, 1.0));
        assert_eq!(glyphs.len(), 2);
        assert_eq!((glyphs[1].x, glyphs[1].y, glyphs[1].advance), (0.0, 1.0, 2.0));
    }

    #[test]
    fn password_input_is_masked_and_padded() {
        let mut n = text_node(NodeTag::Input, "abc");
        n.attrs.input_type = Some("password".to_string());
        let item = input_item(&n, NodeId(0), 1.0, 2.0, 5.0, AnsiColor::Reset, AnsiColor::Reset);
        let s: String = glyph_str(&item).iter().map(|g| g.2).collect();
        assert_eq!(s, "***__");
    }

    #[test]
    fn button_padding_offsets_origin_and_clip() {
        let mut n = text_node(NodeTag::Button, "ok");
        n.style.padding.left = 2.0;
        n.style.padding.top = 1.0;
        let item = text_item(&n, NodeId(0), 3.0, 4.0, 10.0, 5.0, RenderMode::Tui, AnsiColor::Reset, AnsiColor::Reset, Modifiers::default()).unwrap();
        let DisplayItem::Text { origin, clip, .. } = &item else { unreachable!() };
        assert_eq!((origin.x, origin.y), (5.0, 5.0));
        assert_eq!(*clip, RectF::new(5.0, 5.0, 8.0, 4.0));
    }

    fn fill_rects(list: &DisplayList) -> Vec<(f32, f32)> {
        list.items
            .iter()
            .filter_map(|i| match i {
                DisplayItem::Fill { rect, .. } => Some((rect.x, rect.w)),
                _ => None,
            })
            .collect()
    }

    fn build_doc(src: &str, mode: RenderMode) -> DisplayList {
        use crate::layout::engine::LayoutEngine;
        let mut doc = crate::parser::thtml::THTMLParser::parse_with_mode(src, mode).unwrap();
        let layout = LayoutEngine::with_mode(mode).compute(&mut doc, 21, 0, None).unwrap();
        let colors = precompute_inherited_colors(&doc);
        let fonts = crate::font::resolve_fonts(&doc, mode);
        build_display_list(&doc, &layout, &colors, &fonts, (0.0, 0.0), (0, 0), mode, false)
    }

    #[test]
    fn gui_mode_keeps_fractional_geometry_tui_stays_integral() {
        let src = r#"<screen style="width: 21; height: 3; flex-direction: row;"><box style="flex: 1; border-radius: 4.8px;"><text>a</text></box><box style="flex: 1;"><text>b</text></box></screen>"#;
        let gui = build_doc(src, RenderMode::Gui);
        let xs = fill_rects(&gui);
        assert!(xs.iter().any(|&(x, w)| x == 10.5 && w == 10.5), "gui: {xs:?}");
        assert!(xs.iter().any(|&(x, w)| x == 0.0 && w == 10.5), "gui: {xs:?}");
        let tui = build_doc(src, RenderMode::Tui);
        for (x, w) in fill_rects(&tui) {
            assert_eq!((x.fract(), w.fract()), (0.0, 0.0), "tui must stay integral");
        }
        // border-radius reaches Fill (0.5 cell = 4.8px / 9.6px) and is square elsewhere.
        let radii: Vec<f32> = gui
            .items
            .iter()
            .filter_map(|i| if let DisplayItem::Fill { radius, .. } = i { Some(*radius) } else { None })
            .collect();
        assert!(radii.iter().any(|r| (r - 0.5).abs() < 1e-5) && radii.contains(&0.0), "{radii:?}");
    }

    #[test]
    fn border_radius_lands_in_border_item() {
        let src = r#"<screen style="width: 21; height: 3;"><box style="border-style: single; border-radius: 2;">x</box></screen>"#;
        let l = build_doc(src, RenderMode::Gui);
        assert!(l.items.iter().any(|i| matches!(i, DisplayItem::Border { radius, .. } if *radius == 2.0)));
    }

    #[test]
    fn gui_text_wraps_on_floor_of_fractional_width() {
        let mut n = text_node(NodeTag::Text, "abcdef");
        n.style.wrap = WrapMode::Word;
        let item = text_item(&n, NodeId(0), 0.5, 0.0, 3.7, 3.0, RenderMode::Gui, AnsiColor::Reset, AnsiColor::Reset, Modifiers::default()).unwrap();
        let DisplayItem::Text { origin, glyphs, .. } = &item else { unreachable!() };
        assert_eq!(origin.x, 0.5);
        assert_eq!(glyphs.len(), 3, "floor(3.7) = 3 columns");
    }
}
