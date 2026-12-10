//! `OxiScript` runtime plus linked Rust libraries (stage 8.N): generated via `oxi-bindgen`.
//!
//! Every `rust:<crate>` binding module uses `#[oxi_bindgen::module]` and `#[oxi_bindgen::export]`
//! so both the Rust Wasm glue (`oxb_<crate>_*`) and the `OxiScript` `.oxs` shims stay generated from
//! one Rust source of truth. Feature `std-bridge` also exposes [`glue`] for 8.N part 3a user crates
//! and inline `rust` blocks sharing `oxi_bindgen`'s allocator and `oxb_take` pending buffer.

#![cfg_attr(all(target_arch = "wasm32", not(any(feature = "std", feature = "std-bridge"))), no_std)]
#![allow(
    clippy::missing_safety_doc,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

extern crate alloc;
// Keep the runtime linked: its `#[no_mangle]` exports are the ABI of the module.
#[allow(unused_extern_crates)]
extern crate oxiscript_rc;

// Single global allocator forwarding to `oxiscript-rc`'s `oxi_alloc_bytes` / `oxi_free_bytes`.
oxi_bindgen::install_wasm_allocator!();

// Retain shared bridge symbols (`oxb_take`, and `oxi_ensure_panic_hook` under `std`).
#[cfg(target_arch = "wasm32")]
pub use oxi_bindgen::rt::oxb_take;
#[cfg(all(target_arch = "wasm32", feature = "std"))]
pub use oxi_bindgen::alloc_glue::oxi_ensure_panic_hook;

#[cfg(feature = "json")]
pub mod json;
#[cfg(feature = "miniz")]
pub mod miniz;
#[cfg(feature = "regex")]
pub mod rx;

#[cfg(feature = "serde_json_ext")]
pub mod serde_json_mod;
#[cfg(feature = "jiff")]
pub mod jiff_mod;
#[cfg(feature = "image")]
pub mod image_mod;
#[cfg(feature = "glam")]
pub mod glam_mod;
#[cfg(feature = "unicode_segmentation")]
pub mod unicode_seg_mod;
#[cfg(feature = "semver")]
pub mod semver_mod;
#[cfg(feature = "base64")]
pub mod base64_mod;
#[cfg(feature = "hex")]
pub mod hex_mod;
#[cfg(feature = "sha2")]
pub mod sha2_mod;
#[cfg(feature = "crc32fast")]
pub mod crc32_mod;
#[cfg(feature = "url")]
pub mod url_mod;
#[cfg(feature = "oxi_algo")]
pub mod oxi_algo_mod;

#[cfg(feature = "std-bridge")]
pub mod glue;

#[cfg(feature = "selftest")]
pub mod selftest;

/// Result code for "no value".
pub const NONE: i32 = oxi_bindgen::rt::NONE;
