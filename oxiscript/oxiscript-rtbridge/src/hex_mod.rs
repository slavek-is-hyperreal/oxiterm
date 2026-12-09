//! `hex` (MIT OR Apache-2.0): lowercase/uppercase hexadecimal codec (`no_std`).

#[oxi_bindgen::module(name = "hex")]
pub mod bindings {
    use alloc::format;
    use alloc::string::String;
    use alloc::vec::Vec;

    #[oxi::export]
    pub fn encode(data: &[u8]) -> String {
        hex::encode(data)
    }

    #[oxi::export]
    pub fn encode_upper(data: &[u8]) -> String {
        hex::encode_upper(data)
    }

    #[oxi::export]
    pub fn decode(text: &str) -> Result<Vec<u8>, String> {
        hex::decode(text).map_err(|e| format!("invalid hex: {e}"))
    }
}

pub use bindings::*;
