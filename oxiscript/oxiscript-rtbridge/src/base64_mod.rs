//! `base64` (MIT OR Apache-2.0): standard and URL-safe Base64 encoding/decoding (`no_std`).

#[oxi_bindgen::module(name = "base64")]
pub mod bindings {
    use alloc::format;
    use alloc::string::String;
    use alloc::vec::Vec;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
    use base64::Engine;

    #[oxi::export]
    pub fn encode_standard(data: &[u8]) -> String {
        STANDARD.encode(data)
    }

    #[oxi::export]
    pub fn decode_standard(text: &str) -> Result<Vec<u8>, String> {
        STANDARD
            .decode(text)
            .map_err(|e| format!("invalid base64: {e}"))
    }

    #[oxi::export]
    pub fn encode_url_safe(data: &[u8]) -> String {
        URL_SAFE_NO_PAD.encode(data)
    }

    #[oxi::export]
    pub fn decode_url_safe(text: &str) -> Result<Vec<u8>, String> {
        URL_SAFE_NO_PAD
            .decode(text)
            .map_err(|e| format!("invalid base64url: {e}"))
    }
}

pub use bindings::*;
