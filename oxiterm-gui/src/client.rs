//! The thin client without a window or a GPU: connection, grid size from the window size and DPI
//! scale, input mapping and the latest display list. The winit app drives it with primitives; the
//! tests drive it directly against a live server.

use std::time::Instant;

use oxiterm_proto::dom::NodeId;
use oxiterm_renderer::render::display_list::{DisplayItem, DisplayList, RectF};

use crate::input::{Button, InputMapper, Key, Mods};
use crate::net::{self, Connection, NetEvent};
use crate::proto;

/// A page narrower than this many logical pixels is "mobile" (same rule as the browser client).
pub const MOBILE_MAX_LOGICAL_WIDTH: f64 = 800.0;

/// Grid size in cells of a window of `phys_w` x `phys_h` physical pixels at `scale`.
pub fn grid_for(phys_w: u32, phys_h: u32, scale: f64) -> (u16, u16) {
    let (cw, ch) = oxiterm_gpu::cell_px_for_scale(scale);
    let cols = ((f64::from(phys_w) / cw).floor() as u32).clamp(1, u32::from(u16::MAX));
    let rows = ((f64::from(phys_h) / ch).floor() as u32).clamp(1, u32::from(u16::MAX));
    (cols as u16, rows as u16)
}

/// Why the session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed(pub String);

pub struct Client {
    conn: Connection,
    input: InputMapper,
    started: Instant,
    scale: f64,
    phys: (u32, u32),
    grid: (u16, u16),
    mobile: bool,
    list: Option<DisplayList>,
    frames: u64,
    closed: Option<Closed>,
    /// Origin the connection was made to (tokens issued by `0x35` are stored under it).
    origin: Option<String>,
}

impl Client {
    /// Connects and performs the handshake in the browser's order: `0x12`, `0x10`, `0x11`, the app
    /// token (`OXITERM_APP_TOKEN`) and `0x31` for a page.
    pub fn connect(
        url: &str,
        page: Option<&str>,
        phys: (u32, u32),
        scale: f64,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let endpoint = net::endpoint(url, page)?;
        let grid = grid_for(phys.0, phys.1, scale);
        let mobile = f64::from(phys.0) / scale < MOBILE_MAX_LOGICAL_WIDTH;
        let mut hello = vec![proto::caps(), proto::resize(grid.0, grid.1), proto::viewport(mobile)];
        let parsed = url::Url::parse(&endpoint).map_err(|e| format!("bad --connect URL: {e}"))?;
        // Decided here, synchronously: the token is bound to the origin and never goes out over
        // cleartext to a non-loopback host.
        if let Some(tok) = crate::token::token_for(&parsed) {
            hello.push(proto::app_token(&tok));
        }
        if let Some(p) = page {
            hello.push(proto::navigate(p));
        }
        let conn = Connection::connect(&endpoint, hello, wake)?;
        let (cw, ch) = oxiterm_gpu::cell_px_for_scale(scale);
        Ok(Self {
            conn,
            input: InputMapper::new(cw, ch),
            started: Instant::now(),
            scale,
            phys,
            grid,
            mobile,
            list: None,
            frames: 0,
            closed: None,
            origin: crate::token::origin_of(&parsed),
        })
    }

    pub fn grid(&self) -> (u16, u16) {
        self.grid
    }
    pub fn scale(&self) -> f64 {
        self.scale
    }
    pub fn frames(&self) -> u64 {
        self.frames
    }
    pub fn list(&self) -> Option<&DisplayList> {
        self.list.as_ref()
    }
    pub fn closed(&self) -> Option<&Closed> {
        self.closed.as_ref()
    }
    pub fn input(&self) -> &InputMapper {
        &self.input
    }

    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn send_all(&self, msgs: Vec<Vec<u8>>) {
        for m in msgs {
            self.conn.send(m);
        }
    }

    /// Window size and/or scale changed. Sends `0x10` only when the grid changed and `0x11` only
    /// when the mobile flag flipped. Returns true when the pixel-to-cell mapping changed.
    pub fn resize(&mut self, phys: (u32, u32), scale: f64) -> bool {
        let scale_changed = (scale - self.scale).abs() > f64::EPSILON;
        self.phys = phys;
        self.scale = scale;
        if scale_changed {
            let (cw, ch) = oxiterm_gpu::cell_px_for_scale(scale);
            self.input.set_cell_px(cw, ch);
        }
        let grid = grid_for(phys.0, phys.1, scale);
        let mobile = f64::from(phys.0) / scale < MOBILE_MAX_LOGICAL_WIDTH;
        if mobile != self.mobile {
            self.mobile = mobile;
            self.conn.send(proto::viewport(mobile));
        }
        if grid != self.grid {
            self.grid = grid;
            self.conn.send(proto::resize(grid.0, grid.1));
        }
        scale_changed
    }

    /// Drains the network. Returns true when a new list arrived.
    pub fn pump(&mut self) -> bool {
        let mut fresh = false;
        if let (Some(t), Some(o)) = (self.conn.take_token(), &self.origin) {
            crate::token::save(o, &t);
        }
        for ev in self.conn.poll() {
            match ev {
                NetEvent::Frame(l) => {
                    self.list = Some(*l);
                    self.frames += 1;
                    fresh = true;
                }
                NetEvent::Closed(why) => self.closed = Some(Closed(why)),
            }
        }
        fresh
    }

    pub fn cursor_moved(&mut self, px: f64, py: f64, mods: Mods) {
        let m = self.input.cursor_moved(px, py, mods, self.now_ms());
        self.send_all(m);
    }
    pub fn cursor_left(&mut self) {
        let m = self.input.cursor_left();
        self.send_all(m);
    }
    pub fn button(&mut self, button: Button, pressed: bool, mods: Mods) {
        let m = self.input.button(button, pressed, mods);
        self.send_all(m);
    }
    /// The window lost focus: a held button is released and the modifier state is dropped.
    pub fn focus_lost(&mut self) {
        let m = self.input.focus_lost();
        self.send_all(m);
    }
    pub fn wheel(&mut self, delta_y: f64, mods: Mods) {
        let m = self.input.wheel(delta_y, mods, self.now_ms());
        self.send_all(m);
    }
    pub fn key(&mut self, key: Key, mods: Mods) {
        self.conn.send(InputMapper::key(key, mods));
    }
    pub fn text_commit(&mut self, text: &str) {
        if !text.is_empty() {
            self.conn.send(proto::text_commit(text));
        }
    }

    /// Convenience for tests: a full click (move, press, release) at physical pixel `(px, py)`.
    pub fn click_at(&mut self, px: f64, py: f64) {
        self.cursor_moved(px, py, Mods::default());
        self.button(Button::Left, true, Mods::default());
        self.button(Button::Left, false, Mods::default());
    }

    /// Physical-pixel centre of a layout rect given in reference cells (the display list's unit).
    pub fn rect_centre_px(&self, r: RectF) -> (f64, f64) {
        let (cw, ch) = self.input.cell_px();
        ((f64::from(r.x) + f64::from(r.w) / 2.0) * cw, (f64::from(r.y) + f64::from(r.h) / 2.0) * ch)
    }
}

/// All text of a list, one string per `Text` item (glyph characters in order).
pub fn texts(list: &DisplayList) -> Vec<String> {
    list.items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Text { glyphs, .. } => Some(glyphs.iter().map(|g| g.ch).collect::<String>()),
            _ => None,
        })
        .collect()
}

/// All characters of the list: `Text` items and `CellGrid` rows (inputs and overlays are cell grids),
/// separated by newlines. For tests that look for typed text.
pub fn all_text(list: &DisplayList) -> String {
    let mut out = String::new();
    for i in &list.items {
        match i {
            DisplayItem::Text { glyphs, .. } => {
                out.extend(glyphs.iter().map(|g| g.ch));
                out.push('\n');
            }
            DisplayItem::CellGrid { rect, cells } => {
                let w = (rect.w as usize).max(1);
                for row in cells.chunks(w) {
                    out.extend(row.iter().map(|c| c.ch));
                    out.push('\n');
                }
            }
            _ => {}
        }
    }
    out
}

/// Every `Text` item as `(text, node, rect)`; the rect `(x, y, w, h)` is in reference cells: the
/// origin plus the glyph extent, one line high.
pub fn text_items(list: &DisplayList) -> Vec<(String, NodeId, RectF)> {
    list.items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Text { node, origin, glyphs, .. } if !glyphs.is_empty() => {
                let s: String = glyphs.iter().map(|g| g.ch).collect();
                let x0 = glyphs.iter().map(|g| g.x).fold(f32::MAX, f32::min);
                let x1 = glyphs.iter().map(|g| g.x + g.advance).fold(f32::MIN, f32::max);
                let y0 = glyphs.iter().map(|g| g.y).fold(f32::MAX, f32::min);
                Some((s, *node, RectF { x: origin.x + x0, y: origin.y + y0, w: x1 - x0, h: 1.0 }))
            }
            _ => None,
        })
        .collect()
}

/// The first `Text` item whose trimmed text equals the trimmed `needle` (button labels).
pub fn find_text(list: &DisplayList, needle: &str) -> Option<(NodeId, RectF)> {
    text_items(list).into_iter().find(|(s, _, _)| s.trim() == needle.trim()).map(|(_, n, r)| (n, r))
}

/// The first `Text` item whose text contains `needle`.
pub fn find_text_containing(list: &DisplayList, needle: &str) -> Option<(NodeId, RectF)> {
    text_items(list).into_iter().find(|(s, _, _)| s.contains(needle)).map(|(_, n, r)| (n, r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_follows_scale() {
        assert_eq!(grid_for(960, 480, 1.0), (100, 24));
        // 1.5: cell 14.4 x 30 px
        assert_eq!(grid_for(1440, 720, 1.5), (100, 24));
        assert_eq!(grid_for(1, 1, 1.0), (1, 1));
    }
}
