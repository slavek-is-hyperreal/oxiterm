//! `image` (MIT OR Apache-2.0): PNG / JPEG / GIF / BMP decode, encode, resize, blur, crop (`rust:image`).

#[oxi_bindgen::module(name = "image")]
pub mod bindings {
    use alloc::format;
    use alloc::string::String;
    use alloc::vec::Vec;
    use image::codecs::jpeg::JpegEncoder;
    use image::imageops::FilterType;
    use image::{DynamicImage, ImageFormat, RgbaImage};
    use std::io::Cursor;

    /// Metadata summary decoded from image header/pixels.
    #[oxi::export(eq)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct ImageInfo {
        pub width: u32,
        pub height: u32,
        pub rgba_len: u32,
    }

    /// Decoded RGBA raster image kept in Rust heap; call `.deinit()` when done.
    #[oxi::export(class)]
    pub struct DynImage {
        inner: DynamicImage,
    }

    #[oxi::export]
    impl DynImage {
        /// Auto-detect format (PNG/JPEG/GIF/BMP) and decode from bytes.
        #[oxi::export]
        pub fn decode(bytes: &[u8]) -> Result<Self, String> {
            let inner =
                image::load_from_memory(bytes).map_err(|e| format!("image decode failed: {e}"))?;
            Ok(Self { inner })
        }

        /// Decode explicitly as PNG.
        #[oxi::export]
        pub fn from_png(bytes: &[u8]) -> Result<Self, String> {
            let inner = image::load_from_memory_with_format(bytes, ImageFormat::Png)
                .map_err(|e| format!("png decode failed: {e}"))?;
            Ok(Self { inner })
        }

        /// Decode explicitly as JPEG.
        #[oxi::export]
        pub fn from_jpeg(bytes: &[u8]) -> Result<Self, String> {
            let inner = image::load_from_memory_with_format(bytes, ImageFormat::Jpeg)
                .map_err(|e| format!("jpeg decode failed: {e}"))?;
            Ok(Self { inner })
        }

        /// Decode explicitly as GIF.
        #[oxi::export]
        pub fn from_gif(bytes: &[u8]) -> Result<Self, String> {
            let inner = image::load_from_memory_with_format(bytes, ImageFormat::Gif)
                .map_err(|e| format!("gif decode failed: {e}"))?;
            Ok(Self { inner })
        }

        /// Decode explicitly as BMP.
        #[oxi::export]
        pub fn from_bmp(bytes: &[u8]) -> Result<Self, String> {
            let inner = image::load_from_memory_with_format(bytes, ImageFormat::Bmp)
                .map_err(|e| format!("bmp decode failed: {e}"))?;
            Ok(Self { inner })
        }

        /// Build a `DynImage` from tightly packed RGBA8 pixels (`4 * width * height` bytes).
        #[oxi::export]
        pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Self, String> {
            let buf = RgbaImage::from_raw(width, height, rgba.to_vec())
                .ok_or_else(|| String::from("rgba buffer length does not match width * height * 4"))?;
            Ok(Self { inner: DynamicImage::ImageRgba8(buf) })
        }

        #[oxi::export]
        pub fn width(&self) -> u32 {
            self.inner.width()
        }

        #[oxi::export]
        pub fn height(&self) -> u32 {
            self.inner.height()
        }

        /// Tightly packed RGBA8 pixel bytes (`4 * width * height`).
        #[oxi::export]
        pub fn to_rgba(&self) -> Vec<u8> {
            self.inner.to_rgba8().into_raw()
        }

        /// Deterministic resize using triangle (bilinear) filter.
        #[must_use]
        #[oxi::export]
        pub fn resize_exact(&self, width: u32, height: u32) -> Self {
            Self {
                inner: self.inner.resize_exact(width, height, FilterType::Triangle),
            }
        }

        /// Gaussian blur with standard deviation `sigma`.
        #[must_use]
        #[oxi::export]
        pub fn blur(&self, sigma: f32) -> Self {
            Self { inner: self.inner.blur(sigma) }
        }

        /// Crop rectangular region `(x, y, width, height)`.
        #[must_use]
        #[oxi::export]
        pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Self {
            Self {
                inner: self.inner.crop_imm(x, y, width, height),
            }
        }

        /// Convert to luminance grayscale.
        #[must_use]
        #[oxi::export]
        pub fn grayscale(&self) -> Self {
            Self {
                inner: self.inner.grayscale(),
            }
        }

        /// Encode as PNG bytes.
        #[oxi::export]
        pub fn to_png(&self) -> Result<Vec<u8>, String> {
            let mut out = Vec::new();
            self.inner
                .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
                .map_err(|e| format!("png encode failed: {e}"))?;
            Ok(out)
        }

        /// Encode as JPEG bytes (`quality` 1..=100 clamped).
        #[oxi::export]
        pub fn to_jpeg(&self, quality: u8) -> Result<Vec<u8>, String> {
            let rgb = self.inner.to_rgb8();
            let mut out = Vec::new();
            let q = quality.clamp(1, 100);
            let enc = JpegEncoder::new_with_quality(&mut out, q);
            rgb.write_with_encoder(enc)
                .map_err(|e| format!("jpeg encode failed: {e}"))?;
            Ok(out)
        }

        /// Encode as GIF bytes.
        #[oxi::export]
        pub fn to_gif(&self) -> Result<Vec<u8>, String> {
            let mut out = Vec::new();
            self.inner
                .write_to(&mut Cursor::new(&mut out), ImageFormat::Gif)
                .map_err(|e| format!("gif encode failed: {e}"))?;
            Ok(out)
        }

        /// Encode as BMP bytes.
        #[oxi::export]
        pub fn to_bmp(&self) -> Result<Vec<u8>, String> {
            let mut out = Vec::new();
            self.inner
                .write_to(&mut Cursor::new(&mut out), ImageFormat::Bmp)
                .map_err(|e| format!("bmp encode failed: {e}"))?;
            Ok(out)
        }
    }

    /// Decode and return basic dimensions + RGBA byte size without creating a persistent handle.
    #[oxi::export]
    pub fn decode_info(bytes: &[u8]) -> Result<ImageInfo, String> {
        let img =
            image::load_from_memory(bytes).map_err(|e| format!("image decode failed: {e}"))?;
        let rgba_len = img.width().saturating_mul(img.height()).saturating_mul(4);
        Ok(ImageInfo {
            width: img.width(),
            height: img.height(),
            rgba_len,
        })
    }
}

pub use bindings::*;
