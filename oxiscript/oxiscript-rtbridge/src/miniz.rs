//! `miniz_oxide` (MIT OR Zlib OR Apache-2.0): deflate / inflate over bytes.
//!
//! Output is deterministic (no timestamps, no randomness), so the native result of the
//! same call is byte-identical to the one computed inside Wasm.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};
use miniz_oxide::inflate::{decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};

/// Levels above this are clamped (miniz's best, `10`).
pub const MAX_LEVEL: i32 = 10;

fn level(l: i32) -> u8 {
    l.clamp(0, MAX_LEVEL) as u8
}

fn limit(max_out: i32) -> usize {
    usize::try_from(max_out).unwrap_or(0)
}

/// Raw deflate stream.
pub fn deflate(data: &[u8], lvl: i32) -> Vec<u8> {
    compress_to_vec(data, level(lvl))
}

/// zlib stream (header + deflate + Adler-32).
pub fn zlib_compress(data: &[u8], lvl: i32) -> Vec<u8> {
    compress_to_vec_zlib(data, level(lvl))
}

/// Inflate a raw deflate stream; `max_out` bounds the output (a zip bomb is an `Err`).
pub fn inflate(data: &[u8], max_out: i32) -> Result<Vec<u8>, String> {
    decompress_to_vec_with_limit(data, limit(max_out))
        .map_err(|e| format!("inflate failed: {:?}", e.status))
}

/// Inflate a zlib stream; `max_out` bounds the output.
pub fn zlib_decompress(data: &[u8], max_out: i32) -> Result<Vec<u8>, String> {
    decompress_to_vec_zlib_with_limit(data, limit(max_out))
        .map_err(|e| format!("zlib decompress failed: {:?}", e.status))
}

#[cfg(target_arch = "wasm32")]
mod exports {
    use super::*;
    use crate::glue::{bytes, ret_bytes};

    /// # Safety
    /// `(data, len)` is a live byte range of the caller.
    #[no_mangle]
    pub unsafe extern "C" fn oxb_miniz_deflate(data: u32, len: u32, lvl: i32) -> i32 {
        ret_bytes(Ok(deflate(bytes(data, len), lvl)))
    }
    /// # Safety
    /// As above.
    #[no_mangle]
    pub unsafe extern "C" fn oxb_miniz_zlib_compress(data: u32, len: u32, lvl: i32) -> i32 {
        ret_bytes(Ok(zlib_compress(bytes(data, len), lvl)))
    }
    /// # Safety
    /// As above.
    #[no_mangle]
    pub unsafe extern "C" fn oxb_miniz_inflate(data: u32, len: u32, max_out: i32) -> i32 {
        ret_bytes(inflate(bytes(data, len), max_out))
    }
    /// # Safety
    /// As above.
    #[no_mangle]
    pub unsafe extern "C" fn oxb_miniz_zlib_decompress(data: u32, len: u32, max_out: i32) -> i32 {
        ret_bytes(zlib_decompress(bytes(data, len), max_out))
    }
}
