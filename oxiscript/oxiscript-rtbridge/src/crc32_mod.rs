//! `crc32fast` (MIT OR Apache-2.0): IEEE CRC-32 checksums (`no_std`).

#[oxi_bindgen::module(name = "crc32fast")]
pub mod bindings {
    #[oxi::export]
    pub fn hash(data: &[u8]) -> u32 {
        crc32fast::hash(data)
    }

    #[oxi::export]
    pub fn hash_with_seed(initial: u32, data: &[u8]) -> u32 {
        let mut h = crc32fast::Hasher::new_with_initial(initial);
        h.update(data);
        h.finalize()
    }
}

pub use bindings::*;
