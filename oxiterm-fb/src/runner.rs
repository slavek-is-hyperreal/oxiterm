//! The OxiDE runner loop (Stage 7.2b): an interactive OxiUI page on a bare display.
//!
//! The pieces, all pure so the loop runs headless in CI:
//! - the core in local mode ([`oxiterm_web::local::LocalSession`], the same glue the browser's
//!   `?local=1` uses: step API, built-in state actions handled in the core, no App Server);
//! - the 7.2 software sink ([`Rasterizer`]);
//! - input from an [`EventFeed`] (evdev records on a device, a script in tests), mapped by
//!   [`InputMapper`] to the web protocol's messages;
//! - output to a [`Presenter`] (`/dev/fb0` with the `device` feature, memory in tests).
//!
//! Redraw policy: the page is re-rasterized only when the core hands over a new display list (the
//! local sink already drops identical ones, so hover that changes nothing costs nothing). The
//! pointer is drawn by the runner on top of the cached picture; moving it rewrites only the old
//! and the new cursor rectangle. A new page picture is presented as the band of rows that differ
//! from what is on the screen. With nothing to do the loop blocks in the feed (`wait(None)`).

use std::path::{Path, PathBuf};
use std::time::Instant;

use oxiterm_renderer::render::display_list::{DisplayItem, DisplayList};
use oxiterm_web::local::{LocalConfig, LocalSession};

use crate::evdev::{DeviceKind, Geometry, InputMapper, Keymap, Out, RawEvent};
use crate::{Rasterizer, Surface};

/// A pixel rectangle on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Where finished pixels go. `rgba` is the whole screen (`width` x `height`, tightly packed
/// RGBA8); only `rect` changed since the last call.
pub trait Presenter {
    fn screen_size(&self) -> (u32, u32);
    fn present(&mut self, rgba: &[u8], width: u32, rect: Rect) -> Result<(), String>;
}

/// One thing the outside world tells the loop.
#[derive(Debug, Clone, PartialEq)]
pub enum FeedEvent {
    Input(DeviceKind, RawEvent),
    /// Script only: click the centre of the (trimmed) text `0`, as a pointing device would.
    ClickOn(String),
    /// Script only: write the screen as PNG.
    Snapshot(PathBuf),
    Quit,
}

/// Source of events and of time.
pub trait EventFeed {
    /// Host milliseconds, monotonic.
    fn now_ms(&mut self) -> f64;
    /// Blocks for the next batch of events, at most `timeout_ms` (`None` = until something
    /// happens: this is how an idle runner uses no CPU). An empty batch means the time passed.
    fn wait(&mut self, timeout_ms: Option<f64>) -> Result<Vec<FeedEvent>, String>;
}

/// What the loop did (tests, `--stats`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Stats {
    /// Page pictures rasterized.
    pub renders: u32,
    /// Calls to [`Presenter::present`].
    pub presents: u32,
    /// Of those, cursor-only updates.
    pub cursor_presents: u32,
    pub render_ms: f64,
    pub present_ms: f64,
    pub pixels_presented: u64,
}

#[derive(Debug, Clone)]
pub struct RunConfig {
    pub scale: f64,
    pub keymap: Keymap,
    pub cursor: bool,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self { scale: 1.0, keymap: Keymap::Us, cursor: true }
    }
}

const CURSOR: [&str; 18] = [
    "B           ",
    "BB          ",
    "BXB         ",
    "BXXB        ",
    "BXXXB       ",
    "BXXXXB      ",
    "BXXXXXB     ",
    "BXXXXXXB    ",
    "BXXXXXXXB   ",
    "BXXXXXXXXB  ",
    "BXXXXXXXXXB ",
    "BXXXXXBBBBBB",
    "BXXBXXB     ",
    "BXB BXXB    ",
    "BB  BXXB    ",
    "B    BXXB   ",
    "     BXXB   ",
    "      BB    ",
];
const CURSOR_W: u32 = 12;
const CURSOR_H: u32 = 18;

fn cursor_rect(x: i32, y: i32, sw: u32, sh: u32) -> Option<Rect> {
    let (x0, y0) = (x.max(0) as u32, y.max(0) as u32);
    (x0 < sw && y0 < sh).then(|| Rect { x: x0, y: y0, w: CURSOR_W.min(sw - x0), h: CURSOR_H.min(sh - y0) })
}

fn draw_cursor(buf: &mut [u8], sw: u32, sh: u32, x: i32, y: i32) {
    for (j, row) in CURSOR.iter().enumerate() {
        for (i, c) in row.bytes().enumerate() {
            let (px, py) = (x + i as i32, y + j as i32);
            if px < 0 || py < 0 || px as u32 >= sw || py as u32 >= sh {
                continue;
            }
            let rgb: [u8; 3] = match c {
                b'X' => [255, 255, 255],
                b'B' => [0, 0, 0],
                _ => continue,
            };
            let o = ((py as u32 * sw + px as u32) * 4) as usize;
            buf[o..o + 3].copy_from_slice(&rgb);
            buf[o + 3] = 255;
        }
    }
}

/// The runner: owns the core session, the rasterizer and the picture buffers.
pub struct Runner<P: Presenter> {
    session: LocalSession,
    raster: Rasterizer,
    presenter: P,
    mapper: InputMapper,
    cfg: RunConfig,
    page: Surface,
    sw: u32,
    sh: u32,
    ox: u32,
    oy: u32,
    /// Screen-sized picture without the cursor.
    base: Vec<u8>,
    /// What is on the screen (base + cursor).
    view: Vec<u8>,
    cursor: (i32, i32),
    first: bool,
    last_list: Option<DisplayList>,
    pub stats: Stats,
}

impl<P: Presenter> Runner<P> {
    /// `pages` is the page index (`name -> THTML`), `start` the first page. The viewport is as many
    /// whole cells as fit on the screen; the page is centred.
    pub fn new(
        pages: Vec<(String, String)>,
        scripts: Vec<(String, String)>,
        start: &str,
        presenter: P,
        cfg: RunConfig,
    ) -> Result<Self, String> {
        let (sw, sh) = presenter.screen_size();
        if !crate::surface::size_ok(sw, sh) {
            return Err(format!("screen {sw}x{sh} is empty or larger than the surface caps"));
        }
        let raster = Rasterizer::new(cfg.scale);
        let (cw, ch) = raster.cell_px();
        let (max_c, max_r) = (oxiterm_proto::input::wire::MAX_COLS, oxiterm_proto::input::wire::MAX_ROWS);
        let cols = ((f64::from(sw) / cw).floor() as u32).clamp(1, u32::from(max_c)) as u16;
        let rows = ((f64::from(sh) / ch).floor() as u32).clamp(1, u32::from(max_r)) as u16;
        let page = raster.surface_for(u32::from(cols), u32::from(rows)).ok_or("screen too small or too large")?;
        if page.width() > sw || page.height() > sh {
            return Err("page does not fit the screen".into());
        }
        let (ox, oy) = ((sw - page.width()) / 2, (sh - page.height()) / 2);
        let lc = LocalConfig { start_page: start.to_string(), cols, rows, mobile: false, actions: false, app_token: String::new() };
        let session = LocalSession::new_with_assets(&lc, pages, Vec::new(), scripts, 0.0)?;
        let geo = Geometry {
            screen_w: sw,
            screen_h: sh,
            origin_x: ox,
            origin_y: oy,
            page_w: page.width(),
            page_h: page.height(),
            cell_w: cw,
            cell_h: ch,
        };
        let n = (sw as usize) * (sh as usize) * 4;
        let mut black = vec![0u8; n];
        black.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        let mapper = InputMapper::new(geo, cfg.keymap);
        let cursor = mapper.pointer();
        Ok(Self {
            session,
            raster,
            presenter,
            mapper,
            cfg,
            page,
            sw,
            sh,
            ox,
            oy,
            base: black.clone(),
            view: black,
            cursor,
            first: true,
            last_list: None,
            stats: Stats::default(),
        })
    }

    pub fn session(&self) -> &LocalSession {
        &self.session
    }

    pub fn presenter(&self) -> &P {
        &self.presenter
    }

    pub fn into_presenter(self) -> P {
        self.presenter
    }

    /// The screen as the user sees it (RGBA, screen size).
    pub fn view(&self) -> &[u8] {
        &self.view
    }

    /// The last display list the core produced.
    pub fn last_list(&self) -> Option<&DisplayList> {
        self.last_list.as_ref()
    }

    pub fn screen(&self) -> (u32, u32) {
        (self.sw, self.sh)
    }

    /// Runs until Quit (Esc, Ctrl+Q, the feed's end or an interrupt reported as an error-free
    /// `Quit`). Errors are presenter or feed failures.
    pub fn run(&mut self, feed: &mut dyn EventFeed) -> Result<(), String> {
        self.start(feed.now_ms())?;
        while !self.step(feed)? {}
        Ok(())
    }

    /// First pump and the first picture.
    pub fn start(&mut self, now_ms: f64) -> Result<(), String> {
        self.session.pump(now_ms);
        self.after_pump()
    }

    /// One turn of the loop: wait for the feed, map and deliver its input, pump the core, redraw
    /// what changed. `true` = quit requested.
    pub fn step(&mut self, feed: &mut dyn EventFeed) -> Result<bool, String> {
        let now = feed.now_ms();
        let timeout = match (self.session.next_delay_ms(now), self.mapper.next_flush_ms(now)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let events = feed.wait(timeout)?;
        let now = feed.now_ms();
        let mut quit = false;
        let mut outs: Vec<Out> = Vec::new();
        let mut snaps = Vec::new();
        for ev in events {
            match ev {
                FeedEvent::Input(kind, raw) => outs.extend(self.mapper.feed(kind, raw, now)),
                FeedEvent::ClickOn(text) => {
                    let (x, y) = self.centre_of(&text).ok_or_else(|| format!("clickon: no text {text:?} on the page"))?;
                    for raw in crate::script::click_events(x, y, self.sw, self.sh) {
                        outs.extend(self.mapper.feed(crate::script::virtual_touch(self.sw, self.sh), raw, now));
                    }
                }
                FeedEvent::Snapshot(p) => snaps.push(p),
                FeedEvent::Quit => quit = true,
            }
        }
        outs.extend(self.mapper.flush(now));
        for o in outs {
            match o {
                Out::Wire(w) => self.session.input(&w, now),
                Out::Quit => quit = true,
            }
        }
        self.session.pump(now);
        self.after_pump()?;
        for p in snaps {
            self.snapshot(&p)?;
        }
        Ok(quit)
    }

    /// Screen px of the centre of the text `want` in the last list (as the rasterizer places it).
    fn centre_of(&self, want: &str) -> Option<(u32, u32)> {
        let (cw, ch) = self.raster.cell_px();
        let list = self.last_list.as_ref()?;
        for item in &list.items {
            let DisplayItem::Text { origin, glyphs, shaped, .. } = item else { continue };
            let s: String = glyphs.iter().map(|g| g.ch).collect();
            if s.trim() != want {
                continue;
            }
            let g: Vec<_> = glyphs.iter().filter(|g| g.ch != ' ').collect();
            let m = g.get(g.len() / 2)?;
            let lh = shaped.as_ref().map_or(1.0, |r| r.line_height);
            let (x, y) = (origin.x + m.x + m.advance / 2.0, origin.y + m.y + lh / 2.0);
            return Some((self.ox + (f64::from(x) * cw) as u32, self.oy + (f64::from(y) * ch) as u32));
        }
        None
    }

    fn after_pump(&mut self) -> Result<(), String> {
        let _ = self.session.take_messages();
        let _ = self.session.take_actions();
        let frames = self.session.take_frames();
        let new_list = frames.into_iter().last();
        let cur = self.mapper.pointer();
        if let Some(list) = new_list {
            let t = Instant::now();
            self.raster.render(&list, &mut self.page);
            self.stats.renders += 1;
            self.stats.render_ms += t.elapsed().as_secs_f64() * 1e3;
            self.last_list = Some(list);
            self.blit_page();
            self.cursor = cur;
            return self.present_page();
        }
        if self.first {
            // No frame at all yet (empty page): still put the black screen up once.
            return self.present_page();
        }
        if self.cfg.cursor && cur != self.cursor {
            let old = cursor_rect(self.cursor.0, self.cursor.1, self.sw, self.sh);
            let new = cursor_rect(cur.0, cur.1, self.sw, self.sh);
            self.cursor = cur;
            // Two small rectangles when the pointer jumped, one when they touch.
            let rects: Vec<Rect> = match (old, new) {
                (Some(a), Some(b)) if overlaps(a, b) => vec![union(a, b)],
                (Some(a), Some(b)) => vec![a, b],
                (Some(a), None) | (None, Some(a)) => vec![a],
                (None, None) => vec![],
            };
            for r in &rects {
                self.compose(*r);
            }
            if self.cfg.cursor {
                draw_cursor(&mut self.view, self.sw, self.sh, self.cursor.0, self.cursor.1);
            }
            for r in rects {
                self.stats.cursor_presents += 1;
                self.send(r)?;
            }
        }
        Ok(())
    }

    fn blit_page(&mut self) {
        let (pw, ph) = (self.page.width() as usize, self.page.height() as usize);
        let src = self.page.rgba();
        for y in 0..ph {
            let d = ((self.oy as usize + y) * self.sw as usize + self.ox as usize) * 4;
            self.base[d..d + pw * 4].copy_from_slice(&src[y * pw * 4..(y + 1) * pw * 4]);
        }
    }

    /// `view[rect] = base[rect]` (the cursor is drawn by the caller afterwards).
    fn compose(&mut self, r: Rect) {
        let sw = self.sw as usize;
        for y in r.y..r.y + r.h {
            let a = (y as usize * sw + r.x as usize) * 4;
            let n = r.w as usize * 4;
            self.view[a..a + n].copy_from_slice(&self.base[a..a + n]);
        }
    }

    /// New page picture: present the band of rows that differ from the screen (all of it the
    /// first time).
    fn present_page(&mut self) -> Result<(), String> {
        let old = std::mem::take(&mut self.view);
        self.view = self.base.clone();
        if self.cfg.cursor {
            draw_cursor(&mut self.view, self.sw, self.sh, self.cursor.0, self.cursor.1);
        }
        let stride = self.sw as usize * 4;
        let band = if self.first {
            Some((0usize, self.sh as usize))
        } else {
            let differs = |y: usize| old[y * stride..(y + 1) * stride] != self.view[y * stride..(y + 1) * stride];
            let h = self.sh as usize;
            (0..h).find(|&y| differs(y)).map(|top| {
                let bottom = (top..h).rev().find(|&y| differs(y)).unwrap_or(top);
                (top, bottom + 1)
            })
        };
        self.first = false;
        match band {
            Some((a, b)) => self.send(Rect { x: 0, y: a as u32, w: self.sw, h: (b - a) as u32 }),
            None => Ok(()),
        }
    }

    fn send(&mut self, r: Rect) -> Result<(), String> {
        let t = Instant::now();
        self.presenter.present(&self.view, self.sw, r)?;
        self.stats.presents += 1;
        self.stats.pixels_presented += u64::from(r.w) * u64::from(r.h);
        self.stats.present_ms += t.elapsed().as_secs_f64() * 1e3;
        Ok(())
    }

    fn snapshot(&self, path: &Path) -> Result<(), String> {
        let mut s = Surface::new(self.sw, self.sh).ok_or("snapshot size")?;
        s.rgba_mut().copy_from_slice(&self.view);
        s.save_png(path)
    }
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
    let (x1, y1) = ((a.x + a.w).max(b.x + b.w), (a.y + a.h).max(b.y + b.h));
    Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

/// A presenter that only remembers (headless tests, `--png` runs).
pub struct MemPresenter {
    pub w: u32,
    pub h: u32,
    pub log: Vec<Rect>,
    pub screen: Vec<u8>,
}

impl MemPresenter {
    pub fn new(w: u32, h: u32) -> Self {
        // usize arithmetic: `w * h * 4` in u32 wraps for big sizes (and on 32-bit usize only the
        // surface caps checked by `Runner::new` keep it small).
        Self { w, h, log: Vec::new(), screen: vec![0; (w as usize).saturating_mul(h as usize).saturating_mul(4).min(4 * crate::surface::MAX_PIXELS as usize)] }
    }
}

impl Presenter for MemPresenter {
    fn screen_size(&self) -> (u32, u32) {
        (self.w, self.h)
    }
    fn present(&mut self, rgba: &[u8], width: u32, r: Rect) -> Result<(), String> {
        assert_eq!(width, self.w);
        for y in r.y..r.y + r.h {
            let a = ((y * width + r.x) * 4) as usize;
            let n = (r.w * 4) as usize;
            self.screen[a..a + n].copy_from_slice(&rgba[a..a + n]);
        }
        self.log.push(r);
        Ok(())
    }
}

/// A feed timeout in ms as `poll(2)` takes it: `None` = block (`-1`), otherwise rounded up and
/// bounded to an hour. A NaN never becomes `0` (that would be a busy loop): it waits the hour.
pub fn poll_timeout(timeout_ms: Option<f64>) -> i32 {
    match timeout_ms {
        None => -1,
        Some(ms) if ms.is_nan() => 3_600_000,
        Some(ms) => ms.ceil().clamp(0.0, 3.6e6) as i32,
    }
}

/// Real-time clock for feeds.
pub struct WallClock(Instant);

impl WallClock {
    pub fn new() -> Self {
        Self(Instant::now())
    }
    pub fn now_ms(&self) -> f64 {
        self.0.elapsed().as_secs_f64() * 1e3
    }
}

impl Default for WallClock {
    fn default() -> Self {
        Self::new()
    }
}

/// Loads `path` and its siblings (`*.thtml` pages and `*.oxs` scripts of the same directory, so
/// links inside the directory work) as the page index of a local session.
#[allow(clippy::type_complexity)]
pub fn load_pages(path: &Path) -> Result<(Vec<(String, String)>, Vec<(String, String)>, String), String> {
    const MAX_FILES: usize = 256;
    const MAX_BYTES: u64 = 4 << 20;
    /// All pages and scripts together (the target machines have 1 GB of RAM).
    const MAX_TOTAL: u64 = 32 << 20;
    let name = path.file_name().and_then(|n| n.to_str()).ok_or("bad page path")?.to_string();
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let mut pages = Vec::new();
    let mut scripts = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    // Filter by extension first, then cap: other files in the directory must not push the page
    // out of the first MAX_FILES entries.
    let wanted = |e: &std::fs::DirEntry| e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| matches!(x, "thtml" | "oxs"));
    let mut total = 0u64;
    for e in entries.into_iter().filter(wanted).take(MAX_FILES) {
        let p = e.path();
        let (Some(n), Some(ext)) = (p.file_name().and_then(|n| n.to_str()), p.extension().and_then(|x| x.to_str())) else { continue };
        // `DirEntry::metadata` does not follow symlinks: a link to a file outside is skipped.
        let Ok(m) = e.metadata() else { continue };
        if !m.is_file() || m.len() > MAX_BYTES || total + m.len() > MAX_TOTAL {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        total += text.len() as u64;
        if ext == "thtml" { pages.push((n.to_string(), text)) } else { scripts.push((n.to_string(), text)) }
    }
    if !pages.iter().any(|(n, _)| *n == name) {
        return Err(format!("{}: not a readable .thtml page", path.display()));
    }
    Ok((pages, scripts, name))
}
