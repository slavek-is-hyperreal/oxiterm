//! `unicode-segmentation` (MIT OR Apache-2.0): UAX #29 graphemes, words, and sentences (`no_std`).

#[oxi_bindgen::module(name = "unicode_segmentation")]
pub mod bindings {
    use alloc::string::{String, ToString};
    use alloc::vec::Vec;
    use unicode_segmentation::UnicodeSegmentation;

    /// Extended grapheme clusters in `text`.
    #[oxi::export]
    pub fn graphemes(text: &str) -> Vec<String> {
        text.graphemes(true).map(ToString::to_string).collect()
    }

    /// Number of extended grapheme clusters in `text`.
    #[oxi::export]
    pub fn grapheme_count(text: &str) -> i32 {
        text.graphemes(true).count() as i32
    }

    /// Unicode words (UAX #29 word boundaries).
    #[oxi::export]
    pub fn words(text: &str) -> Vec<String> {
        text.unicode_words().map(ToString::to_string).collect()
    }

    /// Unicode sentence segments (UAX #29).
    #[oxi::export]
    pub fn sentences(text: &str) -> Vec<String> {
        text.unicode_sentences().map(ToString::to_string).collect()
    }
}

pub use bindings::*;
