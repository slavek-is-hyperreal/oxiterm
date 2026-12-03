//! Read-back RGBA8 image buffer, PNG encoding/decoding, and tolerance-based comparison.

use std::io::Cursor;
use std::path::Path;

use crate::color::Rgb;
use crate::context::GpuError;

/// Maximum pixels accepted when allocating or decoding an image (64 Mpx = 256 MiB RGBA8).
pub const MAX_PIXELS: u64 = 64 << 20;
/// Maximum side length accepted for a surface or PNG (matches `oxiterm-fb`).
pub const MAX_DIM: u32 = 32_768;

/// Returns `true` when `width` x `height` is non-empty and within [`MAX_DIM`] / [`MAX_PIXELS`].
pub fn size_ok(width: u32, height: u32) -> bool {
    width > 0
        && height > 0
        && width <= MAX_DIM
        && height <= MAX_DIM
        && u64::from(width) * u64::from(height) <= MAX_PIXELS
}

/// Tightly packed RGBA8 image read back from the GPU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// Summary of comparing two [`FrameImage`]s under a per-channel tolerance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageDiff {
    /// Total number of pixels in the image.
    pub total_pixels: u64,
    /// Pixels where any RGBA channel differed by more than `channel_tolerance`.
    pub differing_pixels: u64,
    /// Percentage of differing pixels (`0.0..=100.0`).
    pub differing_percent: f64,
    /// Maximum absolute per-channel difference across the entire image.
    pub max_channel_diff: u8,
}

/// Images at least this large are unpadded on several threads (see [`unpad_rows`]).
const PARALLEL_UNPAD_MIN_BYTES: usize = 8 << 20;
/// Upper bound on the copy threads: page faults stop scaling well before a many-core machine's
/// core count, and every thread costs a spawn (BAD ACTOR R-03).
const PARALLEL_UNPAD_MAX_THREADS: usize = 8;
/// Smallest band worth its own thread.
const PARALLEL_UNPAD_MIN_BAND_BYTES: usize = 1 << 20;

/// Copies `height` rows of `unpadded` bytes out of a mapped readback buffer whose rows are
/// `padded` bytes apart into one tightly packed `Vec`.
///
/// Measured on the R7 260X (4096x4096, 64 MiB): reading the mapped memory runs at about 7 GB/s, so
/// the time was in the destination, a freshly allocated `Vec` whose 16k pages are first touched
/// by the copy (about 1.7 us per fault, 27 ms single-threaded). Page faults of different pages
/// proceed in parallel, so large images are split into bands of rows over the available cores.
///
/// Threads are a speed-up, never a requirement: a thread the OS refuses (a container's pids
/// limit, `RLIMIT_NPROC`, a target without threads) leaves its bands to the threads that did
/// start, the calling thread included, so the result is always the same bytes (BAD ACTOR R-01).
pub(crate) fn unpad_rows(mapped: &[u8], unpadded: usize, padded: usize, height: usize) -> Vec<u8> {
    let total = unpadded.saturating_mul(height);
    let threads = if total >= PARALLEL_UNPAD_MIN_BYTES {
        std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .min(PARALLEL_UNPAD_MAX_THREADS)
            .min(total / PARALLEL_UNPAD_MIN_BAND_BYTES)
    } else {
        1
    };
    unpad_rows_with(mapped, unpadded, padded, height, threads, None)
}

/// [`unpad_rows`] with an explicit thread count. `stack_size` is a test seam: an impossible
/// stack makes every spawn fail the way a refused thread does.
fn unpad_rows_with(
    mapped: &[u8],
    unpadded: usize,
    padded: usize,
    height: usize,
    threads: usize,
    stack_size: Option<usize>,
) -> Vec<u8> {
    let mut out = vec![0u8; unpadded * height];
    if out.is_empty() {
        return out;
    }
    // Checked here, on the calling thread, so a short buffer is a clear panic and never one
    // re-raised from a band thread.
    assert!(
        padded >= unpadded && mapped.len() >= (height - 1) * padded + unpadded,
        "unpad_rows: {} mapped bytes cannot hold {height} rows of {unpadded} bytes {padded} apart",
        mapped.len()
    );
    let copy_band = |first_row: usize, band: &mut [u8]| {
        for (r, dst) in band.chunks_exact_mut(unpadded).enumerate() {
            let src = (first_row + r) * padded;
            dst.copy_from_slice(&mapped[src..src + unpadded]);
        }
    };
    let threads = threads.clamp(1, height);
    if threads == 1 {
        copy_band(0, &mut out);
        return out;
    }
    let rows_per = height.div_ceil(threads);
    {
        // Bands are handed out one at a time, so a band never belongs to a thread that failed
        // to start.
        let bands = std::sync::Mutex::new(out.chunks_mut(rows_per * unpadded).enumerate());
        let work = || loop {
            let next = bands.lock().unwrap_or_else(std::sync::PoisonError::into_inner).next();
            let Some((i, band)) = next else { break };
            copy_band(i * rows_per, band);
        };
        std::thread::scope(|scope| {
            for _ in 1..threads {
                let mut builder = std::thread::Builder::new().name("oxiterm-gpu-unpad".into());
                if let Some(bytes) = stack_size {
                    builder = builder.stack_size(bytes);
                }
                if builder.spawn_scoped(scope, work).is_err() {
                    break;
                }
            }
            work();
        });
    }
    out
}

impl FrameImage {
    /// Wraps a tightly packed RGBA8 buffer (`rgba.len() == width * height * 4`).
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, GpuError> {
        if !size_ok(width, height) {
            return Err(GpuError::InvalidSurfaceSize { width, height, max_dim: MAX_DIM });
        }
        let expected = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        if rgba.len() != expected {
            return Err(GpuError::Readback(format!(
                "RGBA buffer size {} does not match {width}x{height} ({expected} bytes)",
                rgba.len()
            )));
        }
        Ok(Self { width, height, rgba })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Tightly packed RGBA8 rows (`width * 4` bytes each).
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// RGB value of pixel `(x, y)`.
    pub fn pixel(&self, x: u32, y: u32) -> Rgb {
        let i = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2]]
    }

    /// Encodes the image as an RGBA8 PNG byte vector.
    pub fn to_png(&self) -> Result<Vec<u8>, GpuError> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().map_err(|e| GpuError::Png(e.to_string()))?;
            writer
                .write_image_data(&self.rgba)
                .map_err(|e| GpuError::Png(e.to_string()))?;
        }
        Ok(out)
    }

    /// Writes the image to `path` as a PNG file.
    pub fn save_png(&self, path: &Path) -> Result<(), GpuError> {
        let bytes = self.to_png()?;
        std::fs::write(path, bytes).map_err(|e| GpuError::Io(format!("{}: {e}", path.display())))
    }

    /// Decodes a PNG byte slice into an RGBA8 [`FrameImage`].
    pub fn from_png(bytes: &[u8]) -> Result<Self, GpuError> {
        // Validate IHDR dimensions before decoding to bound memory usage.
        if bytes.len() >= 24 {
            let be = |i: usize| u32::from_be_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
            let w = be(16);
            let h = be(20);
            if !size_ok(w, h) {
                return Err(GpuError::Png(format!("PNG dimensions {w}x{h} outside limits")));
            }
        }
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(|e| GpuError::Png(e.to_string()))?;
        let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
        let info = reader.next_frame(&mut buf).map_err(|e| GpuError::Png(e.to_string()))?;
        if !size_ok(info.width, info.height) {
            return Err(GpuError::Png(format!(
                "decoded PNG dimensions {}x{} outside limits",
                info.width, info.height
            )));
        }
        let src = &buf[..info.buffer_size()];
        let rgba = match info.color_type {
            png::ColorType::Rgba => src.to_vec(),
            png::ColorType::Rgb => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for px in src.as_chunks::<3>().0 {
                    out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
                out
            }
            png::ColorType::GrayscaleAlpha => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for px in src.as_chunks::<2>().0 {
                    out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
                out
            }
            png::ColorType::Grayscale => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for &g in src {
                    out.extend_from_slice(&[g, g, g, 255]);
                }
                out
            }
            other @ png::ColorType::Indexed => {
                return Err(GpuError::Png(format!("unsupported PNG color type {other:?}")));
            }
        };
        Self::from_rgba(info.width, info.height, rgba)
    }

    /// Loads a PNG file from disk into a [`FrameImage`].
    pub fn load_png(path: &Path) -> Result<Self, GpuError> {
        let bytes = std::fs::read(path).map_err(|e| GpuError::Io(format!("{}: {e}", path.display())))?;
        Self::from_png(&bytes)
    }

    /// Compares two same-sized images with a per-channel tolerance.
    ///
    /// Returns `None` if dimensions differ.
    pub fn diff(&self, other: &Self, channel_tolerance: u8) -> Option<ImageDiff> {
        if self.width != other.width || self.height != other.height {
            return None;
        }
        Some(diff_rgba(&self.rgba, &other.rgba, channel_tolerance))
    }
}

/// Compares two equal-length tightly packed RGBA8 slices under `channel_tolerance`.
pub fn diff_rgba(a: &[u8], b: &[u8], channel_tolerance: u8) -> ImageDiff {
    let total_pixels = (a.len().min(b.len()) / 4) as u64;
    let mut differing_pixels = 0u64;
    let mut max_channel_diff = 0u8;

    for (pa, pb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        let mut px_diff = 0u8;
        for k in 0..4 {
            let d = pa[k].abs_diff(pb[k]);
            if d > px_diff {
                px_diff = d;
            }
        }
        if px_diff > max_channel_diff {
            max_channel_diff = px_diff;
        }
        if px_diff > channel_tolerance {
            differing_pixels += 1;
        }
    }

    let differing_percent = if total_pixels == 0 {
        0.0
    } else {
        (differing_pixels as f64) * 100.0 / (total_pixels as f64)
    };

    ImageDiff { total_pixels, differing_pixels, differing_percent, max_channel_diff }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_encode_decode_round_trip() {
        let img = FrameImage::from_rgba(
            2,
            2,
            vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 15, 23, 42, 255,
            ],
        )
        .unwrap();
        let bytes = img.to_png().unwrap();
        let decoded = FrameImage::from_png(&bytes).unwrap();
        assert_eq!(decoded, img);
    }

    #[test]
    fn diff_rgba_counts_per_channel_tolerance() {
        let a = vec![10, 20, 30, 255, 100, 100, 100, 255];
        let b = vec![12, 19, 30, 255, 110, 100, 100, 255];
        let d = diff_rgba(&a, &b, 2);
        assert_eq!(d.total_pixels, 2);
        assert_eq!(d.differing_pixels, 1);
        assert_eq!(d.max_channel_diff, 10);
        assert!((d.differing_percent - 50.0).abs() < 1e-6);
    }

    /// The naive row copy the readback used before the parallel version.
    fn naive(mapped: &[u8], unpadded: usize, padded: usize, height: usize) -> Vec<u8> {
        let mut out = vec![0u8; unpadded * height];
        for row in 0..height {
            out[row * unpadded..(row + 1) * unpadded]
                .copy_from_slice(&mapped[row * padded..row * padded + unpadded]);
        }
        out
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i.wrapping_mul(31) % 251) as u8).collect()
    }

    /// R-01/R-03: every thread count, including more threads than rows and counts that do not
    /// divide the height, gives exactly the naive copy; padded rows and 1xN / Nx1 shapes too.
    #[test]
    fn r01_unpad_bands_equal_the_naive_copy() {
        for (unpadded, padded, height) in
            [(4, 256, 1), (4, 256, 37), (12, 256, 9), (256, 256, 13), (1024, 1280, 7), (4, 4, 101)]
        {
            let mapped = pattern((height - 1) * padded + unpadded);
            let want = naive(&mapped, unpadded, padded, height);
            for threads in 0..=height + 3 {
                assert_eq!(
                    unpad_rows_with(&mapped, unpadded, padded, height, threads, None),
                    want,
                    "{unpadded}/{padded}x{height} on {threads} threads"
                );
            }
        }
    }

    /// R-01: at and around the parallel threshold, for a wide single row, a 1-pixel column and a
    /// padded image (stride != width * 4), the public entry equals the naive copy.
    #[test]
    fn r01_unpad_threshold_shapes() {
        let at = PARALLEL_UNPAD_MIN_BYTES;
        for (unpadded, padded, height) in [
            (at, at, 1),
            (4, 8, at / 4),
            (4, 8, at / 4 - 1),
            (2048 * 4, 2048 * 4 + 256, 1024),
            (2048 * 4, 2048 * 4 + 256, 1023),
            (1000 * 4, 4096, 2099),
        ] {
            let mapped = pattern((height - 1) * padded + unpadded);
            assert_eq!(
                unpad_rows(&mapped, unpadded, padded, height),
                naive(&mapped, unpadded, padded, height),
                "{unpadded}/{padded}x{height}"
            );
        }
    }

    /// R-01: a thread the OS refuses must not panic the readback (it did: `scope.spawn` panics
    /// with "failed to spawn thread", reproduced under `prlimit --nproc=1`). An impossible stack
    /// size makes every spawn fail the same way; the calling thread copies every band.
    // The seam relies on a 4 EiB stack failing to map (64-bit Linux); elsewhere it may spawn.
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn r01_unpad_survives_refused_threads() {
        let (unpadded, padded, height) = (2048 * 4, 2048 * 4 + 256, 1024);
        let mapped = pattern((height - 1) * padded + unpadded);
        let refused = std::thread::Builder::new()
            .stack_size(usize::MAX >> 2)
            .spawn(|| ())
            .is_err();
        assert!(refused, "the test seam must make a spawn fail");
        assert_eq!(
            unpad_rows_with(&mapped, unpadded, padded, height, 8, Some(usize::MAX >> 2)),
            naive(&mapped, unpadded, padded, height)
        );
    }

    /// A mapped buffer too short for the rows is a clear panic on the calling thread.
    #[test]
    #[should_panic(expected = "unpad_rows")]
    fn unpad_short_buffer_panics_clearly() {
        let _ = unpad_rows_with(&[0u8; 100], 4, 256, 4, 4, None);
    }
}
