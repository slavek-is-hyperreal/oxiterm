//! Linux framebuffer (`/dev/fb0`): query the mode with `FBIOGET_VSCREENINFO` /
//! `FBIOGET_FSCREENINFO`, convert the RGBA surface to the device's pixel format
//! ([`crate::pixel`]) and `pwrite` it row by row (no mmap, so no unsafe memory access to the
//! scan-out buffer). The console keeps drawing on the same buffer unless the VT is in graphics
//! mode; run from a spare VT. Not executed by tests.

use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::Path;

use crate::pixel::{self, BitField, PixelFormat};
use crate::Surface;

const FBIOGET_VSCREENINFO: libc::c_ulong = 0x4600;
const FBIOGET_FSCREENINFO: libc::c_ulong = 0x4602;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FbBitfield {
    offset: u32,
    length: u32,
    msb_right: u32,
}

/// `struct fb_var_screeninfo` (160 bytes).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VarScreenInfo {
    xres: u32,
    yres: u32,
    xres_virtual: u32,
    yres_virtual: u32,
    xoffset: u32,
    yoffset: u32,
    bits_per_pixel: u32,
    grayscale: u32,
    red: FbBitfield,
    green: FbBitfield,
    blue: FbBitfield,
    transp: FbBitfield,
    nonstd: u32,
    activate: u32,
    height: u32,
    width: u32,
    accel_flags: u32,
    pixclock: u32,
    left_margin: u32,
    right_margin: u32,
    upper_margin: u32,
    lower_margin: u32,
    hsync_len: u32,
    vsync_len: u32,
    sync: u32,
    vmode: u32,
    rotate: u32,
    colorspace: u32,
    reserved: [u32; 4],
}

/// `struct fb_fix_screeninfo` (80 bytes on LP64).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FixScreenInfo {
    id: [u8; 16],
    smem_start: libc::c_ulong,
    smem_len: u32,
    type_: u32,
    type_aux: u32,
    visual: u32,
    xpanstep: u16,
    ypanstep: u16,
    ywrapstep: u16,
    line_length: u32,
    mmio_start: libc::c_ulong,
    mmio_len: u32,
    accel: u32,
    capabilities: u16,
    reserved: [u16; 2],
}

/// What [`present`] needs to know about the device, extracted from the two screeninfo structs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    /// Byte offset of the visible window (`yoffset * stride`).
    pub base: u64,
    pub format: PixelFormat,
}

impl Mode {
    pub fn from_info(v: &VarScreenInfo, f: &FixScreenInfo) -> Result<Mode, String> {
        let bf = |b: FbBitfield| BitField { offset: b.offset, length: b.length };
        let format = PixelFormat {
            bpp: v.bits_per_pixel,
            red: bf(v.red),
            green: bf(v.green),
            blue: bf(v.blue),
            transp: bf(v.transp),
        };
        if !format.is_supported() || v.nonstd != 0 || v.grayscale != 0 {
            return Err(format!("unsupported fbdev pixel format: {} bpp, nonstd {}, grayscale {}", v.bits_per_pixel, v.nonstd, v.grayscale));
        }
        let bpp = format.bytes_per_pixel() as u64;
        if v.xres == 0 || v.yres == 0 || u64::from(f.line_length) < u64::from(v.xres) * bpp {
            return Err(format!("unusable fbdev mode: {}x{} with a line length of {} bytes", v.xres, v.yres, f.line_length));
        }
        Ok(Mode {
            width: v.xres as usize,
            height: v.yres as usize,
            stride: f.line_length as usize,
            // The visible window of a panned virtual screen starts at (xoffset, yoffset).
            base: u64::from(v.yoffset) * u64::from(f.line_length) + u64::from(v.xoffset) * bpp,
            format,
        })
    }
}

/// Opens `path` (e.g. `/dev/fb0`), reads its mode and writes `surface` into the top-left corner
/// (cropped to the screen). Needs the [`super::DeviceOptIn`] token that only [`super::require_opt_in`] hands out.
pub fn present(path: &Path, surface: &Surface, _opt_in: &super::DeviceOptIn) -> Result<(), String> {
    let file = OpenOptions::new().read(true).write(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut var = VarScreenInfo::default();
    let mut fix = FixScreenInfo::default();
    // SAFETY: both structs are repr(C) with the sizes of the kernel's `fb_var_screeninfo` /
    // `fb_fix_screeninfo`; the kernel fills them for these read-only queries.
    unsafe {
        if libc::ioctl(file.as_raw_fd(), FBIOGET_VSCREENINFO as libc::Ioctl, &raw mut var) != 0 {
            return Err(format!("FBIOGET_VSCREENINFO: {}", std::io::Error::last_os_error()));
        }
        if libc::ioctl(file.as_raw_fd(), FBIOGET_FSCREENINFO as libc::Ioctl, &raw mut fix) != 0 {
            return Err(format!("FBIOGET_FSCREENINFO: {}", std::io::Error::last_os_error()));
        }
    }
    let mode = Mode::from_info(&var, &fix)?;
    let bpp = mode.format.bytes_per_pixel();
    let (w, h) = (surface.width() as usize, surface.height() as usize);
    let (cw, ch) = (w.min(mode.width), h.min(mode.height));
    let mut row = vec![0u8; cw * bpp];
    for y in 0..ch {
        pixel::convert_row(&mode.format, &surface.rgba()[y * w * 4..(y * w + cw) * 4], &mut row);
        file.write_all_at(&row, mode.base + y as u64 * mode.stride as u64).map_err(|e| format!("write row {y}: {e}"))?;
    }
    Ok(())
}

/// A long-lived `/dev/fb0` writer for the runner: the mode is read once, rectangles are
/// converted and `pwrite`n (no mmap).
pub struct FbPresenter {
    file: std::fs::File,
    mode: Mode,
    row: Vec<u8>,
}

impl FbPresenter {
    pub fn open(path: &Path, _opt_in: &super::DeviceOptIn) -> Result<Self, String> {
        let file = OpenOptions::new().read(true).write(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (var, fix) = query(&file)?;
        let mode = Mode::from_info(&var, &fix)?;
        Ok(Self { file, mode, row: Vec::new() })
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }
}

impl crate::runner::Presenter for FbPresenter {
    fn screen_size(&self) -> (u32, u32) {
        (self.mode.width as u32, self.mode.height as u32)
    }

    fn present(&mut self, rgba: &[u8], width: u32, r: crate::runner::Rect) -> Result<(), String> {
        let bpp = self.mode.format.bytes_per_pixel();
        let w = width as usize;
        let Some((x0, x1, y0, y1)) = clip(r, self.mode.width.min(w), self.mode.height) else { return Ok(()) };
        self.row.resize((x1 - x0) * bpp, 0);
        for y in y0..y1 {
            let src = rgba.get((y * w + x0) * 4..(y * w + x1) * 4).ok_or("present: rectangle outside the picture")?;
            pixel::convert_row(&self.mode.format, src, &mut self.row);
            let off = row_offset(&self.mode, x0, y).ok_or_else(|| format!("write row {y}: offset overflows"))?;
            self.file.write_all_at(&self.row, off).map_err(|e| format!("write row {y}: {e}"))?;
        }
        Ok(())
    }
}

/// `rect` cut to a `w` x `h` screen as `(x0, x1, y0, y1)`; `None` when nothing is left. u64 sums:
/// `x + w` of a hostile rectangle may not fit u32.
fn clip(r: crate::runner::Rect, w: usize, h: usize) -> Option<(usize, usize, usize, usize)> {
    let end = |a: u32, b: u32, max: usize| usize::try_from((u64::from(a) + u64::from(b)).min(max as u64)).unwrap_or(max);
    let (x0, y0) = (r.x as usize, r.y as usize);
    let (x1, y1) = (end(r.x, r.w, w), end(r.y, r.h, h));
    (x0 < x1 && y0 < y1).then_some((x0, x1, y0, y1))
}

/// Byte offset of pixel (`x`, `y`) in the device, `None` on overflow.
fn row_offset(m: &Mode, x: usize, y: usize) -> Option<u64> {
    let bpp = m.format.bytes_per_pixel() as u64;
    (y as u64).checked_mul(m.stride as u64)?.checked_add(m.base)?.checked_add((x as u64).checked_mul(bpp)?)
}

fn query(file: &std::fs::File) -> Result<(VarScreenInfo, FixScreenInfo), String> {
    let mut var = VarScreenInfo::default();
    let mut fix = FixScreenInfo::default();
    // SAFETY: both structs are repr(C) with the sizes of the kernel's `fb_var_screeninfo` /
    // `fb_fix_screeninfo`; the kernel fills them for these read-only queries.
    unsafe {
        if libc::ioctl(file.as_raw_fd(), FBIOGET_VSCREENINFO as libc::Ioctl, &raw mut var) != 0 {
            return Err(format!("FBIOGET_VSCREENINFO: {}", std::io::Error::last_os_error()));
        }
        if libc::ioctl(file.as_raw_fd(), FBIOGET_FSCREENINFO as libc::Ioctl, &raw mut fix) != 0 {
            return Err(format!("FBIOGET_FSCREENINFO: {}", std::io::Error::last_os_error()));
        }
    }
    Ok((var, fix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struct_sizes_match_the_kernel_header() {
        assert_eq!(std::mem::size_of::<VarScreenInfo>(), 160);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<FixScreenInfo>(), 80);
        // i386 `fb_fix_screeninfo`: 4-byte longs, `line_length` at 44 after 2 bytes of padding.
        #[cfg(target_pointer_width = "32")]
        assert_eq!(std::mem::size_of::<FixScreenInfo>(), 68);
    }

    #[test]
    fn ba_rectangles_are_clipped_and_offsets_checked() {
        use crate::runner::Rect;
        assert_eq!(clip(Rect { x: 0, y: 0, w: 10, h: 10 }, 800, 480), Some((0, 10, 0, 10)));
        assert_eq!(clip(Rect { x: 795, y: 475, w: 12, h: 18 }, 800, 480), Some((795, 800, 475, 480)), "cursor at the corner");
        assert_eq!(clip(Rect { x: 800, y: 0, w: 1, h: 1 }, 800, 480), None);
        assert_eq!(clip(Rect { x: u32::MAX, y: u32::MAX, w: u32::MAX, h: u32::MAX }, 800, 480), None, "no u32 overflow");
        assert_eq!(clip(Rect { x: 0, y: 0, w: u32::MAX, h: u32::MAX }, 800, 480), Some((0, 800, 0, 480)));
        let m = Mode { width: 800, height: 480, stride: 1600, base: u64::MAX - 10, format: PixelFormat::XRGB8888 };
        assert_eq!(row_offset(&m, 0, 0), Some(u64::MAX - 10));
        assert_eq!(row_offset(&m, 0, 1), None, "overflow is an error, not a wrap to offset 0");
    }

    #[test]
    fn ba_odd_modes_are_refused_and_panning_is_honoured() {
        let v = VarScreenInfo {
            xres: 800,
            yres: 480,
            bits_per_pixel: 16,
            red: FbBitfield { offset: 11, length: 5, msb_right: 0 },
            green: FbBitfield { offset: 5, length: 6, msb_right: 0 },
            blue: FbBitfield { offset: 0, length: 5, msb_right: 0 },
            ..Default::default()
        };
        let f = FixScreenInfo { line_length: 1600, ..Default::default() };
        assert!(Mode::from_info(&v, &f).is_ok(), "RGB565 is converted, not refused");
        assert!(Mode::from_info(&v, &FixScreenInfo { line_length: 1599, ..f }).is_err(), "stride below width * bpp");
        assert!(Mode::from_info(&v, &FixScreenInfo { line_length: 0, ..f }).is_err());
        assert!(Mode::from_info(&VarScreenInfo { xres: 0, ..v }, &f).is_err());
        assert!(Mode::from_info(&VarScreenInfo { bits_per_pixel: 15, ..v }, &f).is_err());
        assert!(Mode::from_info(&VarScreenInfo { bits_per_pixel: 8, ..v }, &f).is_err());
        let m = Mode::from_info(&VarScreenInfo { xoffset: 10, yoffset: 480, xres_virtual: 1600, ..v }, &FixScreenInfo { line_length: 3200, ..f }).unwrap();
        assert_eq!(m.base, 480 * 3200 + 20);
        // Extreme values stay in u64.
        let m = Mode::from_info(&VarScreenInfo { xres: u32::MAX / 2, yoffset: u32::MAX, xoffset: u32::MAX, ..v }, &FixScreenInfo { line_length: u32::MAX, ..f }).unwrap();
        assert_eq!(m.base, u64::from(u32::MAX) * u64::from(u32::MAX) + u64::from(u32::MAX) * 2);
    }

    #[test]
    fn mode_from_a_typical_xrgb_screen() {
        let v = VarScreenInfo {
            xres: 1920,
            yres: 1080,
            bits_per_pixel: 32,
            yoffset: 2,
            red: FbBitfield { offset: 16, length: 8, msb_right: 0 },
            green: FbBitfield { offset: 8, length: 8, msb_right: 0 },
            blue: FbBitfield { offset: 0, length: 8, msb_right: 0 },
            ..Default::default()
        };
        let f = FixScreenInfo { line_length: 7680, ..Default::default() };
        let m = Mode::from_info(&v, &f).unwrap();
        assert_eq!((m.width, m.height, m.stride, m.base), (1920, 1080, 7680, 15360));
        assert_eq!(m.format.pack(1, 2, 3), PixelFormat::XRGB8888.pack(1, 2, 3));
        let bad = VarScreenInfo { bits_per_pixel: 8, ..v };
        assert!(Mode::from_info(&bad, &f).is_err());
    }
}
