//! `sha2` (MIT OR Apache-2.0): SHA-256 and SHA-512 cryptographic hashes (`no_std`).

#[oxi_bindgen::module(name = "sha2")]
pub mod bindings {
    use alloc::fmt::Write;
    use alloc::string::String;
    use alloc::vec::Vec;
    use sha2::{Digest, Sha256, Sha512};

    fn to_hex(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            let _ = write!(s, "{b:02x}");
        }
        s
    }

    #[oxi::export]
    pub fn sha256(data: &[u8]) -> Vec<u8> {
        Sha256::digest(data).to_vec()
    }

    #[oxi::export]
    pub fn sha256_hex(data: &[u8]) -> String {
        to_hex(&Sha256::digest(data))
    }

    #[oxi::export]
    pub fn sha512(data: &[u8]) -> Vec<u8> {
        Sha512::digest(data).to_vec()
    }

    #[oxi::export]
    pub fn sha512_hex(data: &[u8]) -> String {
        to_hex(&Sha512::digest(data))
    }
}

pub use bindings::*;
