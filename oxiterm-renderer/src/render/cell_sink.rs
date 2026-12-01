//! Cell sink: rasterizes a [`DisplayList`] into a [`CellBuffer`].
//!
//! Semantics are defined by the module documentation of [`crate::render::display_list`].
//! All coordinates are integer-valued in phase 1, so `f32 -> i32` conversion with `as` is
//! exact. Every write is clamped to the buffer bounds.

use crate::render::buffer::{Cell, CellBuffer};
use crate::render::display_list::{DisplayItem, DisplayList, Glyph, GridCell, Modifiers, RectF};
use oxiterm_proto::dom::NodeId;
use oxiterm_proto::style::{AnsiColor, BorderChars};

/// Rasterizer painting display lists into character cells.
pub struct CellSink;

/// The cells a write may touch: `[x0, x1) x [y0, y1)`. The whole plane unless a
/// [`DisplayItem::PushClip`] is active.
#[derive(Clone, Copy)]
struct Clip {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl Clip {
    const ALL: Clip = Clip { x0: i32::MIN, y0: i32::MIN, x1: i32::MAX, y1: i32::MAX };

    /// A pushed rectangle, in cells: the cells whose centre lies inside it.
    fn of(rect: RectF) -> Clip {
        // Cell c spans [c, c+1); it is inside when its centre c + 0.5 is in [x, x + w).
        let lo = |v: f32| (v - 0.5).ceil().clamp(-1.0e9, 1.0e9) as i32;
        let (x0, y0) = (lo(rect.x), lo(rect.y));
        let (x1, y1) = (lo(rect.x + rect.w), lo(rect.y + rect.h));
        Clip { x0, y0, x1: x1.max(x0), y1: y1.max(y0) }
    }

    fn and(self, o: Clip) -> Clip {
        Clip { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }

    #[inline]
    fn has(self, x: i32, y: i32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
}

impl CellSink {
    /// Paints `list` into `buffer` in list order. `legacy` is invoked for every
    /// [`DisplayItem::Legacy`] item at its position in the list.
    pub fn paint(
        list: &DisplayList,
        buffer: &mut CellBuffer,
        mut legacy: impl FnMut(NodeId, RectF, &mut CellBuffer),
    ) {
        // Clips nest by intersection; the innermost is `clip`.
        let mut stack: Vec<Clip> = Vec::new();
        let mut clip = Clip::ALL;
        for item in &list.items {
            match item {
                DisplayItem::Fill { rect, fg, bg, .. } => Self::fill(buffer, clip, *rect, *fg, *bg),
                DisplayItem::Border { rect, chars, fg, bg, .. } => {
                    Self::border(buffer, clip, *rect, chars, *fg, *bg)
                }
                DisplayItem::Text { origin, clip: text_clip, glyphs, fg, bg, mods, shaped: None, .. } => {
                    Self::text(buffer, clip, origin.x as i32, origin.y as i32, *text_clip, glyphs, *fg, *bg, *mods)
                }
                DisplayItem::Text { origin, glyphs, fg, bg, mods, shaped: Some(_), .. } => {
                    Self::shaped_text(buffer, clip, *origin, glyphs, *fg, *bg, *mods)
                }
                DisplayItem::Legacy { node, content } => {
                    if clip.x0 == i32::MIN {
                        legacy(*node, *content, buffer)
                    } else {
                        // The legacy painter writes anywhere in its content rect: keep what
                        // lies outside the clip as it was.
                        let saved = Self::save_rect(buffer, *content);
                        legacy(*node, *content, buffer);
                        Self::restore_outside(buffer, &saved, clip);
                    }
                }
                DisplayItem::CellGrid { rect, cells } => Self::grid(buffer, clip, *rect, cells),
                DisplayItem::PushClip { rect } => {
                    stack.push(clip);
                    clip = clip.and(Clip::of(*rect));
                }
                DisplayItem::PopClip => {
                    if let Some(prev) = stack.pop() {
                        clip = prev;
                    }
                }
                // Vector paths are GUI-only; a terminal cannot draw them.
                DisplayItem::Path { .. } => {}
            }
        }
    }

    /// The cells of `rect` (clamped to the buffer), row-major, with their origin.
    fn save_rect(buffer: &CellBuffer, rect: RectF) -> (i32, i32, i32, Vec<Cell>) {
        let x0 = (rect.x as i32).clamp(0, i32::from(buffer.width));
        let y0 = (rect.y as i32).clamp(0, i32::from(buffer.height));
        let x1 = (rect.x as i32).saturating_add(rect.w as i32).clamp(x0, i32::from(buffer.width));
        let y1 = (rect.y as i32).saturating_add(rect.h as i32).clamp(y0, i32::from(buffer.height));
        let mut cells = Vec::with_capacity(((x1 - x0) * (y1 - y0)).max(0) as usize);
        for y in y0..y1 {
            for x in x0..x1 {
                cells.push(buffer.cells[y as usize * buffer.width as usize + x as usize]);
            }
        }
        (x0, y0, x1 - x0, cells)
    }

    /// Puts back the saved cells that lie outside `clip`.
    fn restore_outside(buffer: &mut CellBuffer, saved: &(i32, i32, i32, Vec<Cell>), clip: Clip) {
        let (x0, y0, w, cells) = saved;
        if *w <= 0 {
            return;
        }
        for (i, c) in cells.iter().enumerate() {
            let (x, y) = (x0 + (i as i32 % w), y0 + (i as i32 / w));
            if !clip.has(x, y) {
                buffer.set(x as u16, y as u16, *c);
            }
        }
    }

    /// Returns one `CellGrid` per horizontal run of cells that differ between `base` and
    /// `fin` (compared in full, including `skip`). Painting the result over a buffer equal to
    /// `base` yields `fin`. Both buffers must have the same dimensions, otherwise the result
    /// is empty.
    pub fn diff_grids(base: &CellBuffer, fin: &CellBuffer) -> Vec<DisplayItem> {
        let mut out = Vec::new();
        if base.width != fin.width || base.height != fin.height {
            return out;
        }
        let w = fin.width as usize;
        for y in 0..fin.height as usize {
            Self::diff_row(&base.cells[y * w..(y + 1) * w], &fin.cells[y * w..(y + 1) * w], y, &mut out);
        }
        out
    }

    /// Same result as [`Self::diff_grids`], restricted to the rows in `saved`, where each entry
    /// holds the full original content (`fin.width` cells) of one row of `base`. Every row not
    /// listed must be equal in `base` and `fin` (then the output is identical to the full
    /// diff). Rows must be strictly ascending; out-of-range or ill-sized entries are skipped.
    pub fn diff_grids_rows(saved: &[(u16, Vec<Cell>)], fin: &CellBuffer) -> Vec<DisplayItem> {
        let mut out = Vec::new();
        let w = fin.width as usize;
        for (y, base_row) in saved {
            let y = *y as usize;
            if y >= fin.height as usize || base_row.len() != w {
                continue;
            }
            Self::diff_row(base_row, &fin.cells[y * w..(y + 1) * w], y, &mut out);
        }
        out
    }

    fn diff_row(base: &[Cell], fin: &[Cell], y: usize, out: &mut Vec<DisplayItem>) {
        let w = fin.len();
        let mut x = 0;
        while x < w {
            if base[x] == fin[x] {
                x += 1;
                continue;
            }
            let start = x;
            while x < w && base[x] != fin[x] {
                x += 1;
            }
            out.push(DisplayItem::CellGrid {
                rect: RectF::new(start as f32, y as f32, (x - start) as f32, 1.0),
                cells: fin[start..x].iter().map(|c| GridCell::from(*c)).collect(),
            });
        }
    }

    #[inline]
    fn set(buffer: &mut CellBuffer, clip: Clip, x: i32, y: i32, cell: Cell) {
        if clip.has(x, y) && x >= 0 && x < buffer.width as i32 && y >= 0 && y < buffer.height as i32 {
            buffer.set(x as u16, y as u16, cell);
        }
    }

    fn grid(buffer: &mut CellBuffer, clip: Clip, rect: RectF, cells: &[GridCell]) {
        let (x0, y0, w, h) = (rect.x as i32, rect.y as i32, rect.w as i32, rect.h as i32);
        if w <= 0 || h <= 0 {
            return;
        }
        for y in 0..h {
            for x in 0..w {
                let Some(c) = cells.get((y as usize) * (w as usize) + x as usize) else {
                    return;
                };
                Self::set(
                    buffer,
                    clip,
                    x0.saturating_add(x),
                    y0.saturating_add(y),
                    Cell {
                        ch: c.ch,
                        fg: c.fg,
                        bg: c.bg,
                        bold: c.mods.bold,
                        underline: c.mods.underline,
                        italic: c.mods.italic,
                        reverse: false,
                        blink: false,
                        skip: c.skip,
                    },
                );
            }
        }
    }

    fn fill(buffer: &mut CellBuffer, clip: Clip, rect: RectF, fg: AnsiColor, bg: AnsiColor) {
        let (x0, y0, w, h) = (rect.x as i32, rect.y as i32, rect.w as i32, rect.h as i32);
        if w <= 0 || h <= 0 {
            return;
        }
        let x_start = if x0 < 0 { 0i32.saturating_sub(x0) } else { 0 };
        let y_start = if y0 < 0 { 0i32.saturating_sub(y0) } else { 0 };
        let x_end = w.min(i32::from(buffer.width).saturating_sub(x0));
        let y_end = h.min(i32::from(buffer.height).saturating_sub(y0));
        for y in y_start..y_end {
            for x in x_start..x_end {
                Self::set(
                    buffer,
                    clip,
                    x0.saturating_add(x),
                    y0.saturating_add(y),
                    Cell { ch: ' ', fg, bg, ..Default::default() },
                );
            }
        }
    }

    fn border(buffer: &mut CellBuffer, clip: Clip, rect: RectF, c: &BorderChars, fg: AnsiColor, bg: AnsiColor) {
        let (x0, y0, w, h) = (rect.x as i32, rect.y as i32, rect.w as i32, rect.h as i32);
        if w <= 0 || h <= 0 {
            return;
        }
        let (bw, bh) = (i32::from(buffer.width), i32::from(buffer.height));
        let mut put = |x: i32, y: i32, ch: char| {
            Self::set(buffer, clip, x, y, Cell { ch, fg, bg, ..Default::default() });
        };

        let right = x0.saturating_add(w - 1);
        let bottom = y0.saturating_add(h - 1);

        // Corners
        put(x0, y0, c.top_left);
        if w > 1 {
            put(right, y0, c.top_right);
        }
        if h > 1 {
            put(x0, bottom, c.bot_left);
        }
        if w > 1 && h > 1 {
            put(right, bottom, c.bot_right);
        }

        // Horizontal edges (clipped to visible buffer x range)
        let x_start = 1.max(if x0 < 0 { 0i32.saturating_sub(x0) } else { 0 });
        let x_end = (w - 1).min(bw.saturating_sub(x0));
        for x in x_start..x_end {
            let px = x0.saturating_add(x);
            put(px, y0, c.top);
            if h > 1 {
                put(px, bottom, c.bot);
            }
        }

        // Vertical edges (clipped to visible buffer y range)
        let y_start = 1.max(if y0 < 0 { 0i32.saturating_sub(y0) } else { 0 });
        let y_end = (h - 1).min(bh.saturating_sub(y0));
        for y in y_start..y_end {
            let py = y0.saturating_add(y);
            put(x0, py, c.left);
            if w > 1 {
                put(right, py, c.right);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    /// Shaped (proportional) run: each glyph's first char in the one cell
    /// `(floor(origin.x + g.x), floor(origin.y + g.y))`; no continuation cells, no cluster tail.
    fn shaped_text(buffer: &mut CellBuffer, clip: Clip, origin: crate::render::display_list::PointF, glyphs: &[Glyph], fg: AnsiColor, bg: AnsiColor, mods: Modifiers) {
        for g in glyphs {
            let x = (origin.x + g.x).floor() as i32;
            let y = (origin.y + g.y).floor() as i32;
            let cell = Cell { ch: g.ch, fg, bg, bold: mods.bold, underline: mods.underline, italic: mods.italic, reverse: false, blink: false, skip: false };
            Self::set(buffer, clip, x, y, cell);
        }
    }

    fn text(
        buffer: &mut CellBuffer,
        clip: Clip,
        ox: i32,
        oy: i32,
        text_clip: RectF,
        glyphs: &[Glyph],
        fg: AnsiColor,
        bg: AnsiColor,
        mods: Modifiers,
    ) {
        let clip_right = (text_clip.x + text_clip.w) as i32;
        let style = |ch: char| Cell {
            ch,
            fg,
            bg,
            bold: mods.bold,
            underline: mods.underline,
            italic: mods.italic,
            reverse: false,
            blink: false,
            skip: false,
        };
        for g in glyphs {
            let x = ox.saturating_add(g.x as i32);
            let y = oy.saturating_add(g.y as i32);
            Self::set(buffer, clip, x, y, style(g.ch));
            // Continuation cells of wide glyphs: styled spaces, clipped on the right edge.
            for i in 1..(g.advance as i32) {
                if x.saturating_add(i) < clip_right {
                    Self::set(buffer, clip, x.saturating_add(i), y, style(' '));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::display_list::PointF;

    #[test]
    fn diff_grids_reproduces_final_buffer() {
        let base = CellBuffer::new(10, 3);
        let mut fin = CellBuffer::new(10, 3);
        for (x, y, ch, skip) in [(1u16, 0u16, 'a', false), (2, 0, 'b', false), (5, 0, 'c', true), (9, 2, 'z', false)] {
            fin.set(x, y, Cell { ch, bold: true, skip, ..Default::default() });
        }
        let grids = CellSink::diff_grids(&base, &fin);
        assert_eq!(grids.len(), 3);
        let mut out = CellBuffer::new(10, 3);
        CellSink::paint(&DisplayList { items: grids }, &mut out, |_, _, _| {});
        assert_eq!(out.cells, fin.cells);
        assert!(CellSink::diff_grids(&fin, &fin).is_empty());
    }

    #[test]
    fn diff_grids_rows_equals_full_diff_when_only_saved_rows_changed() {
        let mut fin = CellBuffer::new(10, 5);
        for (x, y, ch) in [(1u16, 0u16, 'a'), (2, 0, 'b'), (5, 0, 'c'), (9, 3, 'z'), (0, 3, 'y')] {
            fin.set(x, y, Cell { ch, bold: true, ..Default::default() });
        }
        let base = CellBuffer::new(10, 5);
        let w = 10usize;
        let saved: Vec<(u16, Vec<Cell>)> = [0u16, 3, 4, 40].iter().map(|&y| (y, base.cells[(y as usize % 5) * w..(y as usize % 5 + 1) * w].to_vec())).collect();
        // row 40 is out of range and skipped; row 4 is unchanged and emits nothing.
        assert_eq!(CellSink::diff_grids_rows(&saved, &fin), CellSink::diff_grids(&base, &fin));
        assert!(CellSink::diff_grids_rows(&[], &fin).is_empty());
    }

    #[test]
    fn cell_grid_is_clamped_and_tolerates_bad_sizes() {
        let c = GridCell { ch: 'x', fg: AnsiColor::Reset, bg: AnsiColor::Reset, mods: Modifiers::default(), skip: false };
        let mut buf = CellBuffer::new(4, 2);
        let mut l = DisplayList::new();
        l.push(DisplayItem::CellGrid { rect: RectF::new(-1.0, -1.0, 3.0, 3.0), cells: vec![c; 9] });
        l.push(DisplayItem::CellGrid { rect: RectF::new(3.0, 1.0, 5.0, 5.0), cells: vec![c; 2] });
        l.push(DisplayItem::CellGrid { rect: RectF::new(0.0, 0.0, 0.0, 3.0), cells: vec![] });
        CellSink::paint(&l, &mut buf, |_, _, _| {});
        assert_eq!(buf.cells[0].ch, 'x');
        assert_eq!(buf.cells[3 + 4].ch, 'x');
    }

    fn nid() -> NodeId {
        NodeId(0)
    }

    fn chars() -> BorderChars {
        BorderChars::single()
    }

    fn border_list(rect: RectF) -> DisplayList {
        let mut l = DisplayList::new();
        l.push(DisplayItem::Border {
            node: nid(),
            rect,
            radius: 0.0,
            chars: chars(),
            fg: AnsiColor::Color256(1),
            bg: AnsiColor::Color256(2),
        });
        l
    }

    fn row(b: &CellBuffer, y: u16) -> String {
        (0..b.width).map(|x| b.cells[y as usize * b.width as usize + x as usize].ch).collect()
    }

    #[test]
    fn border_1x1_draws_only_top_left() {
        let mut b = CellBuffer::new(3, 3);
        CellSink::paint(&border_list(RectF::new(1.0, 1.0, 1.0, 1.0)), &mut b, |_, _, _| {});
        assert_eq!(row(&b, 0), "   ");
        assert_eq!(row(&b, 1), " ┌ ");
        assert_eq!(row(&b, 2), "   ");
    }

    #[test]
    fn border_2x1_draws_both_top_corners() {
        let mut b = CellBuffer::new(4, 2);
        CellSink::paint(&border_list(RectF::new(1.0, 0.0, 2.0, 1.0)), &mut b, |_, _, _| {});
        assert_eq!(row(&b, 0), " ┌┐ ");
        assert_eq!(row(&b, 1), "    ");
    }

    #[test]
    fn border_1x3_draws_left_corners_and_edge() {
        let mut b = CellBuffer::new(2, 4);
        CellSink::paint(&border_list(RectF::new(0.0, 0.0, 1.0, 3.0)), &mut b, |_, _, _| {});
        assert_eq!(row(&b, 0), "┌ ");
        assert_eq!(row(&b, 1), "│ ");
        assert_eq!(row(&b, 2), "└ ");
        assert_eq!(row(&b, 3), "  ");
    }

    #[test]
    fn border_is_clamped_to_buffer() {
        let mut b = CellBuffer::new(2, 2);
        CellSink::paint(&border_list(RectF::new(-1.0, -1.0, 5.0, 5.0)), &mut b, |_, _, _| {});
        assert_eq!(row(&b, 0), "  ");
    }

    #[test]
    fn wide_glyph_continuation_is_clipped() {
        let mut b = CellBuffer::new(6, 1);
        let mut l = DisplayList::new();
        l.push(DisplayItem::Text {
            node: nid(),
            origin: PointF { x: 1.0, y: 0.0 },
            clip: RectF::new(1.0, 0.0, 3.0, 1.0),
            glyphs: vec![
                Glyph { x: 0.0, y: 0.0, ch: 'a', advance: 1.0 },
                // Origin cell at x=3 is the last clip cell; continuation at x=4 is outside.
                Glyph { x: 2.0, y: 0.0, ch: '世', advance: 2.0 },
            ],
            fg: AnsiColor::Color256(3),
            bg: AnsiColor::Color256(4),
            mods: Modifiers::default(),
            shaped: None,
        });
        // Pre-mark the cell right of the clip to prove it is not touched.
        b.set(4, 0, Cell { ch: '#', ..Default::default() });
        CellSink::paint(&l, &mut b, |_, _, _| {});
        assert_eq!(row(&b, 0), " a 世# ");
        assert_eq!(b.cells[3].fg, AnsiColor::Color256(3));
    }

    #[test]
    fn wide_glyph_continuation_inside_clip_is_styled_space() {
        let mut b = CellBuffer::new(4, 1);
        let mut l = DisplayList::new();
        l.push(DisplayItem::Text {
            node: nid(),
            origin: PointF { x: 0.0, y: 0.0 },
            clip: RectF::new(0.0, 0.0, 4.0, 1.0),
            glyphs: vec![Glyph { x: 0.0, y: 0.0, ch: '世', advance: 2.0 }],
            fg: AnsiColor::Color256(3),
            bg: AnsiColor::Color256(4),
            mods: Modifiers::default(),
            shaped: None,
        });
        b.set(1, 0, Cell { ch: '#', ..Default::default() });
        CellSink::paint(&l, &mut b, |_, _, _| {});
        assert_eq!(row(&b, 0), "世   ");
        assert_eq!(b.cells[1].bg, AnsiColor::Color256(4));
    }

    #[test]
    fn shaped_run_writes_each_first_char_at_floor_of_its_position() {
        use crate::render::display_list::ShapedRun;
        let mut b = CellBuffer::new(8, 3);
        let mut l = DisplayList::new();
        l.push(DisplayItem::Text {
            node: nid(),
            origin: PointF { x: 1.5, y: 0.25 },
            clip: RectF::new(1.5, 0.25, 6.0, 3.0),
            glyphs: vec![
                Glyph { x: 0.0, y: 0.0, ch: 'a', advance: 1.4 },
                Glyph { x: 1.4, y: 0.0, ch: 'f', advance: 1.2 }, // cluster "fi": only 'f' is written
                Glyph { x: 2.6, y: 0.0, ch: 'b', advance: 3.0 }, // wide advance: no continuation cells
                Glyph { x: 0.0, y: 1.5, ch: 'c', advance: 1.0 },
                Glyph { x: 40.0, y: 0.0, ch: 'z', advance: 1.0 }, // off the surface: clamped
                Glyph { x: -9.0, y: 0.0, ch: 'y', advance: 1.0 },
            ],
            fg: AnsiColor::Color256(3),
            bg: AnsiColor::Color256(4),
            mods: Modifiers::default(),
            shaped: Some(Box::new(ShapedRun {
                face: 1,
                size_px: 16.0,
                line_height: 1.0,
                baseline: 0.8,
                glyph_faces: vec![],
                clusters: vec![(1, "fi".into())],
            })),
        });
        CellSink::paint(&l, &mut b, |_, _, _| {});
        assert_eq!(row(&b, 0), " af b   ");
        assert_eq!(row(&b, 1), " c      ");
        assert_eq!(b.cells[1].fg, AnsiColor::Color256(3));
        assert_eq!(b.cells[3].ch, ' ', "no continuation cell for the wide advance");
    }

    #[test]
    fn legacy_invokes_callback_in_order() {
        let mut b = CellBuffer::new(2, 1);
        let mut l = DisplayList::new();
        l.push(DisplayItem::Fill {
            node: nid(),
            rect: RectF::new(0.0, 0.0, 2.0, 1.0),
            radius: 0.0,
            fg: AnsiColor::Reset,
            bg: AnsiColor::Reset,
        });
        l.push(DisplayItem::Legacy { node: nid(), content: RectF::new(0.0, 0.0, 1.0, 1.0) });
        let mut seen = None;
        CellSink::paint(&l, &mut b, |_, r, buf| {
            seen = Some(r);
            buf.set(0, 0, Cell { ch: 'X', ..Default::default() });
        });
        assert_eq!(seen, Some(RectF::new(0.0, 0.0, 1.0, 1.0)));
        assert_eq!(row(&b, 0), "X ");
    }
}
