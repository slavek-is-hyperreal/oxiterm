//! The deterministic software rasteriser behind `host:canvas@1` (OxiScript stage 8.Draw, D-43).
//!
//! One implementation serves every host that draws pixels (the playground worker, `oxi run`, the
//! OxiUI core on the server and in the browser's local mode), so the same program gives the same
//! pixel buffer everywhere:
//!
//! * **Integer only.** Coordinates arrive as `f64` from the guest and are rounded once to whole
//!   pixels (`floor(v + 0.5)`, exact in IEEE 754); everything after that is integer arithmetic
//!   (Bresenham lines, row-span circles with an integer square root, scaled bitmap glyphs).
//!   No anti-aliasing, no float rounding in the rasteriser, no host fonts.
//! * **Opaque colours** `0xRRGGBB` (the top byte of the `u32` is ignored); the buffer is RGBA8 with
//!   alpha 255 so hosts can hand it to a browser `ImageData` as it is.
//! * **Bounded.** Canvas size, draw operations per frame, pixels charged per frame and text length
//!   are capped. A call over a budget is dropped (and counted), never partly drawn; NaN
//!   coordinates drop the call; huge coordinates are clamped to +-[`COORD_LIMIT`].
//! * **The bundled font only**: an 8x16 bitmap atlas baked from `NotoSansMono-Regular.ttf` (see
//!   `tools/gen_font.py`), Latin plus Latin-1 and Latin Extended-A (the Polish letters included).
//!
//! The cost of a frame is reported through [`Surface::take_cost`] so the capability can charge fuel
//! for it: a flood of full-canvas rectangles is slow in fuel as well as capped in pixels.
#![forbid(unsafe_code)]
#![allow(
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_arguments,
    clippy::doc_markdown,
    clippy::unreadable_literal,
    clippy::chunks_exact_to_as_chunks,
    clippy::trivially_copy_pass_by_ref
)]

mod atlas;
mod font;
mod png;

pub use png::encode_png;

/// Largest side of a canvas, in pixels.
pub const MAX_DIM: u32 = 640;
/// Largest canvas area, in pixels.
pub const MAX_PIXELS: u32 = 307_200;
/// Size used when a host gives none.
pub const DEFAULT_SIZE: (u32, u32) = (320, 200);
/// Draw operations one frame (one guest entry) may issue; later ones are dropped.
pub const MAX_OPS_PER_FRAME: u32 = 4096;
/// A frame may touch (and be charged for) at most this many times the canvas area.
pub const PIXEL_BUDGET_FACTOR: u64 = 16;
/// Coordinates are clamped to `-COORD_LIMIT ..= COORD_LIMIT`.
pub const COORD_LIMIT: i32 = 65_536;
/// Characters of one `text` call that are drawn (the rest is cut).
pub const MAX_TEXT_CHARS: usize = 256;
/// Largest text scale factor (a font pixel becomes `scale x scale` canvas pixels).
pub const MAX_TEXT_SCALE: i32 = 8;
/// Glyph cell of the bundled font.
pub const GLYPH_W: i32 = 8;
pub const GLYPH_H: i32 = 16;
/// One unit of guest fuel per this many pixels charged ([`Surface::take_cost`]).
pub const PIXELS_PER_FUEL: u64 = 4;

/// Why a canvas size was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeError {
    /// A side is zero.
    Empty,
    /// A side is over [`MAX_DIM`] or the area over [`MAX_PIXELS`].
    TooLarge,
}

/// Brings a requested size into the allowed range: each side to `1..=MAX_DIM`, then the area to at
/// most [`MAX_PIXELS`] by shrinking the height. Hosts use it for sizes that come from a page.
pub fn clamp_size(w: u32, h: u32) -> (u32, u32) {
    let w = w.clamp(1, MAX_DIM);
    let mut h = h.clamp(1, MAX_DIM);
    if w * h > MAX_PIXELS {
        h = (MAX_PIXELS / w).max(1);
    }
    (w, h)
}

/// An RGBA8 pixel buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canvas {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

impl Canvas {
    /// A black, opaque canvas.
    pub fn new(w: u32, h: u32) -> Result<Canvas, SizeError> {
        if w == 0 || h == 0 {
            return Err(SizeError::Empty);
        }
        if w > MAX_DIM || h > MAX_DIM || w * h > MAX_PIXELS {
            return Err(SizeError::TooLarge);
        }
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Ok(Canvas { w, h, rgba })
    }

    /// A canvas over an existing RGBA buffer (`w * h * 4` bytes; alpha is not checked).
    pub fn from_rgba(w: u32, h: u32, rgba: Vec<u8>) -> Result<Canvas, SizeError> {
        let c = Canvas::new(w, h)?;
        if rgba.len() != c.rgba.len() {
            return Err(SizeError::Empty);
        }
        Ok(Canvas { w, h, rgba })
    }

    pub fn width(&self) -> u32 {
        self.w
    }

    pub fn height(&self) -> u32 {
        self.h
    }

    /// `width * height * 4` bytes, row-major, `R G B A`.
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// The buffer, moved out (no copy).
    pub fn into_rgba(self) -> Vec<u8> {
        self.rgba
    }

    /// The colour at `(x, y)` as `0xRRGGBB`; `None` outside the canvas.
    pub fn get(&self, x: i32, y: i32) -> Option<u32> {
        if x < 0 || y < 0 || x as u32 >= self.w || y as u32 >= self.h {
            return None;
        }
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        Some(u32::from(self.rgba[i]) << 16 | u32::from(self.rgba[i + 1]) << 8 | u32::from(self.rgba[i + 2]))
    }

    fn put(&mut self, x: i32, y: i32, c: u32) {
        if x < 0 || y < 0 || x as u32 >= self.w || y as u32 >= self.h {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        self.rgba[i] = (c >> 16) as u8;
        self.rgba[i + 1] = (c >> 8) as u8;
        self.rgba[i + 2] = c as u8;
    }

    /// A horizontal run `[x0, x1]` on row `y`, clipped to the canvas.
    fn span(&mut self, y: i32, x0: i32, x1: i32, c: u32) {
        if y < 0 || y as u32 >= self.h || x1 < x0 || x1 < 0 || x0 as i64 >= i64::from(self.w) {
            return;
        }
        let a = x0.max(0) as u32;
        let b = (x1 as u32).min(self.w - 1);
        for x in a..=b {
            let i = ((y as u32 * self.w + x) * 4) as usize;
            self.rgba[i] = (c >> 16) as u8;
            self.rgba[i + 1] = (c >> 8) as u8;
            self.rgba[i + 2] = c as u8;
        }
    }

    /// FNV-1a (64 bit) over the size and the pixels: the value goldens and parity tests compare.
    pub fn hash(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |b: u8| {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        for b in self.w.to_le_bytes() {
            eat(b);
        }
        for b in self.h.to_le_bytes() {
            eat(b);
        }
        for &b in &self.rgba {
            eat(b);
        }
        h
    }

    /// The buffer as a PNG (RGB, stored deflate: no compression library, byte-identical everywhere).
    pub fn to_png(&self) -> Vec<u8> {
        encode_png(self.w, self.h, &self.rgba)
    }

    /// Integer box-filter downsample (or nearest-neighbour upsample) to `out_w x out_h` RGB pixels,
    /// row-major. This is the documented terminal rule: each output pixel is the rounded mean of the
    /// source rectangle `[floor(i*w/out_w), max(.., floor((i+1)*w/out_w)))` (same on y). The
    /// terminal half-block path asks for `cols x 2*rows` pixels.
    pub fn downsample(&self, out_w: u32, out_h: u32) -> Vec<[u8; 3]> {
        downsample_rgba(&self.rgba, self.w, self.h, out_w, out_h)
    }
}

/// [`Canvas::downsample`] on a raw RGBA buffer of `w x h` (a buffer shorter than that is read as
/// black where it is missing).
pub fn downsample_rgba(rgba: &[u8], w: u32, h: u32, out_w: u32, out_h: u32) -> Vec<[u8; 3]> {
    let mut out = Vec::with_capacity((out_w as usize).saturating_mul(out_h as usize));
    if w == 0 || h == 0 {
        out.resize((out_w as usize).saturating_mul(out_h as usize), [0, 0, 0]);
        return out;
    }
    let (w64, h64) = (u64::from(w), u64::from(h));
    for j in 0..out_h {
        let y0 = u64::from(j) * h64 / u64::from(out_h);
        let y1 = ((u64::from(j) + 1) * h64 / u64::from(out_h)).max(y0 + 1).min(h64);
        for i in 0..out_w {
            let x0 = u64::from(i) * w64 / u64::from(out_w);
            let x1 = ((u64::from(i) + 1) * w64 / u64::from(out_w)).max(x0 + 1).min(w64);
            let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
            for y in y0..y1 {
                for x in x0..x1 {
                    let k = ((y * w64 + x) * 4) as usize;
                    if let Some(p) = rgba.get(k..k + 3) {
                        r += u64::from(p[0]);
                        g += u64::from(p[1]);
                        b += u64::from(p[2]);
                    }
                    n += 1;
                }
            }
            out.push([((r + n / 2) / n) as u8, ((g + n / 2) / n) as u8, ((b + n / 2) / n) as u8]);
        }
    }
    out
}

/// Rounds a guest coordinate to a whole pixel: `None` for NaN, otherwise clamped to
/// `-COORD_LIMIT ..= COORD_LIMIT`, then `floor(v + 0.5)`.
pub fn coord(v: f64) -> Option<i32> {
    if v.is_nan() {
        return None;
    }
    let lim = f64::from(COORD_LIMIT);
    let c = if v > lim {
        lim
    } else if v < -lim {
        -lim
    } else {
        v
    };
    Some((c + 0.5).floor() as i32)
}

/// Integer square root: the largest `r` with `r * r <= n`.
fn isqrt(n: i64) -> i64 {
    if n <= 0 {
        return 0;
    }
    let mut r = (n as f64).sqrt() as i64;
    while r * r > n {
        r -= 1;
    }
    while (r + 1) * (r + 1) <= n {
        r += 1;
    }
    r
}

/// Counters of a [`Surface`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Calls dropped since the surface was created (over budget, NaN, bad size).
    pub dropped_total: u64,
    /// Calls dropped in the current frame.
    pub dropped_frame: u32,
    /// Operations issued in the current frame (dropped ones included).
    pub ops_frame: u32,
    /// Pixels charged in the current frame.
    pub cost_frame: u64,
}

/// A canvas plus the budgets and the draw API (`f64` coordinates as the guest passes them).
#[derive(Clone, Debug)]
pub struct Surface {
    canvas: Canvas,
    stats: Stats,
    /// Pixels charged and not yet reported through `take_cost`.
    unreported: u64,
    dirty: bool,
}

impl Surface {
    pub fn new(w: u32, h: u32) -> Result<Surface, SizeError> {
        Ok(Surface { canvas: Canvas::new(w, h)?, stats: Stats::default(), unreported: 0, dirty: true })
    }

    /// A surface of the default size.
    pub fn default_size() -> Surface {
        Surface::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1).expect("default size is valid")
    }

    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// True when something was drawn since the last [`Surface::take_dirty`].
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// A new frame (a new guest entry): the per-frame budgets start again.
    pub fn begin_frame(&mut self) {
        self.stats.ops_frame = 0;
        self.stats.cost_frame = 0;
        self.stats.dropped_frame = 0;
    }

    /// Pixels charged since the last call, as guest fuel ([`PIXELS_PER_FUEL`] pixels per unit).
    pub fn take_cost(&mut self) -> u64 {
        let f = self.unreported / PIXELS_PER_FUEL;
        self.unreported -= f * PIXELS_PER_FUEL;
        f
    }

    fn budget(&self) -> u64 {
        u64::from(self.canvas.w) * u64::from(self.canvas.h) * PIXEL_BUDGET_FACTOR
    }

    /// Counts the op and reserves `cost` pixels; `false` (and the call is dropped) over a budget.
    fn admit(&mut self, cost: u64) -> bool {
        self.stats.ops_frame = self.stats.ops_frame.saturating_add(1);
        if self.stats.ops_frame > MAX_OPS_PER_FRAME || self.stats.cost_frame.saturating_add(cost) > self.budget() {
            return self.drop_call();
        }
        self.stats.cost_frame += cost;
        self.unreported = self.unreported.saturating_add(cost);
        self.dirty = true;
        true
    }

    fn drop_call(&mut self) -> bool {
        self.stats.dropped_total = self.stats.dropped_total.saturating_add(1);
        self.stats.dropped_frame = self.stats.dropped_frame.saturating_add(1);
        false
    }

    /// Fills the whole canvas.
    pub fn clear(&mut self, color: u32) {
        let area = u64::from(self.canvas.w) * u64::from(self.canvas.h);
        if !self.admit(area) {
            return;
        }
        let (r, g, b) = ((color >> 16) as u8, (color >> 8) as u8, color as u8);
        for px in self.canvas.rgba.chunks_exact_mut(4) {
            px[0] = r;
            px[1] = g;
            px[2] = b;
        }
    }

    pub fn pixel(&mut self, x: f64, y: f64, color: u32) {
        let (Some(x), Some(y)) = (coord(x), coord(y)) else {
            self.stats.ops_frame = self.stats.ops_frame.saturating_add(1);
            self.drop_call();
            return;
        };
        if self.admit(1) {
            self.canvas.put(x, y, color);
        }
    }

    /// A 1 px line from `(x0, y0)` to `(x1, y1)`, both ends included.
    pub fn line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, color: u32) {
        let (Some(x0), Some(y0), Some(x1), Some(y1)) = (coord(x0), coord(y0), coord(x1), coord(y1)) else {
            self.stats.ops_frame = self.stats.ops_frame.saturating_add(1);
            self.drop_call();
            return;
        };
        let (dx, dy) = ((x1 - x0).abs(), (y1 - y0).abs());
        if !self.admit(u64::from(dx.max(dy) as u32) + 1) {
            return;
        }
        self.bresenham(x0, y0, x1, y1, color);
    }

    fn bresenham(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: u32) {
        let (mut x, mut y) = (i64::from(x0), i64::from(y0));
        let (x1, y1) = (i64::from(x1), i64::from(y1));
        let dx = (x1 - x).abs();
        let dy = -(y1 - y).abs();
        let sx = if x < x1 { 1 } else { -1 };
        let sy = if y < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            self.canvas.put(x as i32, y as i32, c);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// A rectangle with corner `(x, y)` and size `w x h` (a negative size extends the other way);
    /// `fill` false draws a 1 px outline inside it.
    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, color: u32, fill: bool) {
        let (Some(xa), Some(ya), Some(xb), Some(yb)) = (coord(x), coord(y), coord(x + w), coord(y + h)) else {
            self.stats.ops_frame = self.stats.ops_frame.saturating_add(1);
            self.drop_call();
            return;
        };
        let (x0, x1) = (xa.min(xb), xa.max(xb) - 1);
        let (y0, y1) = (ya.min(yb), ya.max(yb) - 1);
        if x1 < x0 || y1 < y0 {
            // an empty rectangle still counts as an operation
            self.admit(0);
            return;
        }
        // Charge the visible part only (the clipped area), plus one per row touched.
        let vx0 = x0.max(0);
        let vx1 = x1.min(self.canvas.w as i32 - 1);
        let vy0 = y0.max(0);
        let vy1 = y1.min(self.canvas.h as i32 - 1);
        let (vw, vh) = (i64::from((vx1 - vx0 + 1).max(0)), i64::from((vy1 - vy0 + 1).max(0)));
        let cost = if fill { (vw * vh) as u64 } else { (2 * vw + 2 * vh) as u64 } + 1;
        if !self.admit(cost) {
            return;
        }
        if fill {
            for yy in vy0..=vy1 {
                self.canvas.span(yy, vx0, vx1, color);
            }
        } else {
            self.canvas.span(y0, x0, x1, color);
            self.canvas.span(y1, x0, x1, color);
            // The side columns walk the visible rows only (the charge covers the visible part:
            // walking the unclipped height was host work without fuel, BAD ACTOR 8.Draw D-01).
            let wi = self.canvas.w as i32;
            let (left, right) = ((0..wi).contains(&x0), (0..wi).contains(&x1));
            if left || right {
                for yy in (y0 + 1).max(vy0)..=(y1 - 1).min(vy1) {
                    if left {
                        self.canvas.put(x0, yy, color);
                    }
                    if right {
                        self.canvas.put(x1, yy, color);
                    }
                }
            }
        }
    }

    /// A circle (centre, radius in pixels; a negative radius is 0); `fill` false draws a 1 px ring.
    /// Pixel `(x, y)` is inside when `dx*dx + dy*dy <= r*r`.
    pub fn circle(&mut self, cx: f64, cy: f64, r: f64, color: u32, fill: bool) {
        let (Some(cx), Some(cy), Some(r)) = (coord(cx), coord(cy), coord(r)) else {
            self.stats.ops_frame = self.stats.ops_frame.saturating_add(1);
            self.drop_call();
            return;
        };
        let r = i64::from(r.max(0));
        let (cx, cy) = (i64::from(cx), i64::from(cy));
        // Rows that can be on the canvas.
        let y_lo = (cy - r).max(0);
        let y_hi = (cy + r).min(i64::from(self.canvas.h) - 1);
        let rows = (y_hi - y_lo + 1).max(0);
        // A row costs its clipped span (at most the canvas width) plus one.
        let cost = (rows as u64) * (u64::from(self.canvas.w.min((2 * r + 1) as u32)) + 1) + 1;
        let cost = if fill { cost } else { (rows as u64) * 3 + 1 };
        if !self.admit(cost) {
            return;
        }
        for y in y_lo..=y_hi {
            let dy = y - cy;
            let ox = isqrt(r * r - dy * dy);
            if fill {
                self.canvas.span(y as i32, (cx - ox) as i32, (cx + ox) as i32, color);
            } else {
                // 1 px ring = disc(r) minus disc(r - 1)
                let inner = if r >= 1 && dy.abs() < r { Some(isqrt((r - 1) * (r - 1) - dy * dy)) } else { None };
                match inner {
                    None => self.canvas.span(y as i32, (cx - ox) as i32, (cx + ox) as i32, color),
                    Some(ix) => {
                        self.canvas.span(y as i32, (cx - ox) as i32, (cx - ix - 1) as i32, color);
                        self.canvas.span(y as i32, (cx + ix + 1) as i32, (cx + ox) as i32, color);
                    }
                }
            }
        }
    }

    /// Draws `s` with the bundled font, top-left of the first glyph at `(x, y)`, `scale` 1..=8
    /// (clamped). Only the ink is drawn (the background stays). `\n` starts a new line; every other
    /// control character and every code point the font lacks draws one fixed replacement box. At
    /// most [`MAX_TEXT_CHARS`] characters are drawn; nothing is drawn beyond the canvas edge.
    pub fn text(&mut self, x: f64, y: f64, s: &str, color: u32, scale: i32) {
        let (Some(x0), Some(y0)) = (coord(x), coord(y)) else {
            self.stats.ops_frame = self.stats.ops_frame.saturating_add(1);
            self.drop_call();
            return;
        };
        let scale = scale.clamp(1, MAX_TEXT_SCALE);
        let step = GLYPH_W * scale;
        let line_h = GLYPH_H * scale;
        // Glyph boxes that start on the canvas, bounded by the char cap.
        let mut chars: Vec<(i32, i32, char)> = Vec::new();
        let (mut px, mut py) = (x0, y0);
        for ch in s.chars().take(MAX_TEXT_CHARS) {
            if ch == '\n' {
                px = x0;
                py = py.saturating_add(line_h);
                continue;
            }
            if px >= self.canvas.w as i32 || py >= self.canvas.h as i32 {
                if py >= self.canvas.h as i32 {
                    break;
                }
                px = px.saturating_add(step);
                continue;
            }
            if px.saturating_add(step) > 0 && py.saturating_add(line_h) > 0 {
                chars.push((px, py, ch));
            }
            px = px.saturating_add(step);
        }
        let cost = chars.len() as u64 * (GLYPH_W * GLYPH_H * scale * scale) as u64 + 1;
        if !self.admit(cost) {
            return;
        }
        for (gx, gy, ch) in chars {
            let rows = font::glyph(ch);
            for (ry, bits) in rows.iter().enumerate() {
                if *bits == 0 {
                    continue;
                }
                for cx in 0..GLYPH_W {
                    if bits & (0x80 >> cx) != 0 {
                        let (bx, by) = (gx + cx * scale, gy + ry as i32 * scale);
                        for sy in 0..scale {
                            self.canvas.span(by + sy, bx, bx + scale - 1, color);
                        }
                    }
                }
            }
        }
    }
}

/// `0xRRGGBB` from three channels.
pub fn rgb(r: u8, g: u8, b: u8) -> u32 {
    u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
}

#[cfg(test)]
mod tests;
