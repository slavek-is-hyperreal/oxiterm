//! `miniz_oxide` (MIT OR Zlib OR Apache-2.0): deflate / inflate over bytes.
//! Exposed in `OxiScript` as both `rust:miniz` and `rust:miniz_oxide`.

#[oxi_bindgen::module(name = "miniz", alias = "miniz_oxide")]
pub mod bindings {
    use alloc::format;
    use alloc::string::String;
    use alloc::vec::Vec;
    use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};
    use miniz_oxide::inflate::{decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};

    /// Levels above this are clamped (miniz's best, `10`).
    pub const MAX_LEVEL: i32 = 10;

    fn level(lvl: i32) -> u8 {
        lvl.clamp(0, MAX_LEVEL) as u8
    }

    fn limit(max_out: i32) -> usize {
        usize::try_from(max_out).unwrap_or(0)
    }

    /// Raw deflate stream; `level` 0..10 (clamped).
    #[oxi::export]
    pub fn deflate(data: &[u8], level_arg: i32) -> Vec<u8> {
        compress_to_vec(data, level(level_arg))
    }

    /// zlib stream (header, deflate, Adler-32); `level` 0..10 (clamped).
    #[oxi::export]
    pub fn zlib_compress(data: &[u8], level_arg: i32) -> Vec<u8> {
        compress_to_vec_zlib(data, level(level_arg))
    }

    /// Inflates a raw deflate stream; output larger than `maxOut` bytes is an `Err`.
    #[oxi::export]
    pub fn inflate(data: &[u8], max_out: i32) -> Result<Vec<u8>, String> {
        decompress_to_vec_with_limit(data, limit(max_out))
            .map_err(|e| format!("inflate failed: {:?}", e.status))
    }

    /// Inflates a zlib stream; output larger than `maxOut` bytes is an `Err`.
    #[oxi::export]
    pub fn zlib_decompress(data: &[u8], max_out: i32) -> Result<Vec<u8>, String> {
        decompress_to_vec_zlib_with_limit(data, limit(max_out))
            .map_err(|e| format!("zlib decompress failed: {:?}", e.status))
    }
}

pub use bindings::*;
