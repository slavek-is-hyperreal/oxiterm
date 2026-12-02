//! Glyph lookup in the generated atlas.

use crate::atlas::{ATLAS, REPLACEMENT};

/// The 16 rows of `ch`; the fixed replacement box for control characters and code points the atlas
/// lacks. A space is an empty glyph.
pub(crate) fn glyph(ch: char) -> &'static [u8; 16] {
    let cp = ch as u32;
    if cp < 0x20 || (0x7F..0xA0).contains(&cp) {
        return &REPLACEMENT;
    }
    match ATLAS.binary_search_by_key(&cp, |e| e.0) {
        Ok(i) => &ATLAS[i].1,
        Err(_) => &REPLACEMENT,
    }
}
