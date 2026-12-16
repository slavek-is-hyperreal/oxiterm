//! The bundled fonts and the GUI reference cell (Phase 6, Stage 6.1).
//!
//! One unit, set by the server: the GUI cell is defined by the bundled mono face, not by
//! whatever monospace font a client happens to have. Display-list clients fetch
//! [`FontBundle::metrics`] (as JSON) before their first `0x10` dims message and use it for
//! cols/rows, painting and pointer mapping.

use std::sync::OnceLock;

use serde::Serialize;

use super::shaping::{Shaper, LINE_HEIGHT_FACTOR};

/// Face id (and CSS family name the client registers) of the monospace face.
pub const MONO_ID: &str = "oxi-mono";
/// Face id (and CSS family name the client registers) of the proportional face.
pub const SANS_ID: &str = "oxi-sans";
/// Default GUI font size in px.
pub const DEFAULT_FONT_SIZE_PX: f32 = 16.0;

pub static MONO_TTF: &[u8] = include_bytes!("../../assets/fonts/NotoSansMono-Regular.ttf");
pub static SANS_TTF: &[u8] = include_bytes!("../../assets/fonts/NotoSans-Regular.ttf");
/// OFL 1.1 texts; they must be shipped with the fonts.
pub static MONO_LICENSE: &[u8] = include_bytes!("../../assets/fonts/NotoSansMono-OFL.txt");
pub static SANS_LICENSE: &[u8] = include_bytes!("../../assets/fonts/NotoSans-OFL.txt");

/// Real bold and italic files of the two families (U.Text item 1). Every slot is `None` until
/// the OFL files named in `assets/fonts/README.txt` are added: then replace the `None` with
/// `Some(include_bytes!(..))` (and the licence is already covered by the family OFL text).
/// Until then clients keep painting synthetic bold and italic from the Regular face.
/// Order: Regular is not listed here; entries are (face id, bold, italic, bytes).
pub static STYLED_FACES: &[(&str, bool, bool, Option<&'static [u8]>)] = &[
    (MONO_ID, true, false, Some(include_bytes!("../../assets/fonts/NotoSansMono-Bold.ttf"))),
    // Noto Sans Mono has no italic upstream: mono italic stays synthetic.
    (MONO_ID, false, true, None),
    (MONO_ID, true, true, None),
    (SANS_ID, true, false, Some(include_bytes!("../../assets/fonts/NotoSans-Bold.ttf"))),
    (SANS_ID, false, true, Some(include_bytes!("../../assets/fonts/NotoSans-Italic.ttf"))),
    (SANS_ID, true, true, Some(include_bytes!("../../assets/fonts/NotoSans-BoldItalic.ttf"))),
];

/// Id a styled face is served under, e.g. `oxi-sans-bold-italic`.
pub fn styled_id(base: &str, bold: bool, italic: bool) -> String {
    let mut id = base.to_string();
    if bold {
        id.push_str("-bold");
    }
    if italic {
        id.push_str("-italic");
    }
    id
}

/// One face as the client sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FaceInfo {
    /// Stable id; also the CSS family name the client registers the face under.
    pub id: &'static str,
    /// The font's own family name (informational).
    pub family_name: &'static str,
    /// Server path of the font file.
    pub url_path: String,
    /// Server path of the licence text.
    pub license_path: String,
}

/// Metrics document served as `/oxiui/fonts.json`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FontMetrics {
    /// GUI reference cell width in CSS px: advance of the mono face at `font_size_px`.
    pub cell_w_px: f32,
    /// GUI reference cell height in CSS px: `font_size_px * 1.25` (the line height used by the
    /// shaper and by the pre-6.1 client, 20 px at 16 px).
    pub cell_h_px: f32,
    pub font_size_px: f32,
    pub faces: Vec<FaceInfo>,
}

/// One embedded font face in the bundle (index `0` = `oxi-mono`, `1` = `oxi-sans`, `2..` = styled).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BundledFace {
    pub id: &'static str,
    pub base: &'static str,
    pub bold: bool,
    pub italic: bool,
    pub bytes: &'static [u8],
}

/// Face selected for a `(base, bold, italic)` request and which style axes still need synthesis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedBundledFace {
    /// Index in [`FontBundle::bundled_faces`] (and in a [`Shaper`] built from [`FontBundle::shaper_bytes`]).
    pub index: usize,
    pub id: &'static str,
    pub base: &'static str,
    pub bytes: &'static [u8],
    /// `true` when `bold` was requested and the selected face is not a real bold weight.
    pub synth_bold: bool,
    /// `true` when `italic` was requested and the selected face is not a real italic style.
    pub synth_italic: bool,
}

pub struct FontBundle;

impl FontBundle {
    /// All bundled faces in canonical order (`0` = mono regular, `1` = sans regular, then every
    /// populated slot from [`STYLED_FACES`]).
    pub fn bundled_faces() -> &'static [BundledFace] {
        static FACES: OnceLock<Vec<BundledFace>> = OnceLock::new();
        FACES.get_or_init(|| {
            let mut out = vec![
                BundledFace { id: MONO_ID, base: MONO_ID, bold: false, italic: false, bytes: MONO_TTF },
                BundledFace { id: SANS_ID, base: SANS_ID, bold: false, italic: false, bytes: SANS_TTF },
            ];
            for &(base, bold, italic, bytes) in STYLED_FACES {
                if let Some(bytes) = bytes {
                    let id: &'static str = Box::leak(styled_id(base, bold, italic).into_boxed_str());
                    out.push(BundledFace { id, base, bold, italic, bytes });
                }
            }
            out
        })
    }

    /// Embedded TTF slices in [`FontBundle::bundled_faces`] order, for [`Shaper::new`].
    pub fn shaper_bytes() -> &'static [&'static [u8]] {
        static BYTES: OnceLock<Vec<&'static [u8]>> = OnceLock::new();
        BYTES.get_or_init(|| Self::bundled_faces().iter().map(|f| f.bytes).collect())
    }

    /// Resolves `(base, bold, italic)` to the closest bundled face. When the exact `(bold, italic)`
    /// slot is absent (e.g. mono italic), picks a partial match on the bold/italic axis if
    /// available (e.g. mono bold + synthetic italic for mono bold-italic) or falls back to Regular
    /// with synthesis flags set for every uncovered axis.
    pub fn resolve_face(base: &str, bold: bool, italic: bool) -> ResolvedBundledFace {
        let faces = Self::bundled_faces();
        let base = if base == SANS_ID { SANS_ID } else { MONO_ID };
        let find = |bo: bool, it: bool| {
            faces.iter().enumerate().find(|(_, f)| f.base == base && f.bold == bo && f.italic == it)
        };
        let (index, face) = find(bold, italic)
            .or_else(|| (bold && italic).then(|| find(true, false)).flatten())
            .or_else(|| (bold && italic).then(|| find(false, true)).flatten())
            .unwrap_or_else(|| find(false, false).expect("regular face is bundled"));
        ResolvedBundledFace {
            index,
            id: face.id,
            base,
            bytes: face.bytes,
            synth_bold: bold && !face.bold,
            synth_italic: italic && !face.italic,
        }
    }

    /// Bytes of the file served for `id`, or `None` for an unknown id.
    pub fn font_bytes(id: &str) -> Option<&'static [u8]> {
        if let Some(&(_, _, _, bytes)) = STYLED_FACES.iter().find(|(b, bo, it, _)| styled_id(b, *bo, *it) == id) {
            return bytes;
        }
        match id {
            MONO_ID => Some(MONO_TTF),
            SANS_ID => Some(SANS_TTF),
            _ => None,
        }
    }

    /// Bytes of the OFL text for `id`.
    pub fn license_bytes(id: &str) -> Option<&'static [u8]> {
        if let Some(&(base, _, _, bytes)) = STYLED_FACES.iter().find(|(b, bo, it, _)| styled_id(b, *bo, *it) == id) {
            return bytes.and(Self::license_bytes(base));
        }
        match id {
            MONO_ID => Some(MONO_LICENSE),
            SANS_ID => Some(SANS_LICENSE),
            _ => None,
        }
    }

    /// The reference cell and the faces. The width is read from the mono face (shaped "M" at the
    /// default size), computed once.
    pub fn metrics() -> &'static FontMetrics {
        static M: OnceLock<FontMetrics> = OnceLock::new();
        M.get_or_init(|| {
            let size = DEFAULT_FONT_SIZE_PX;
            let mut shaper = Shaper::new(&[MONO_TTF]).expect("bundled mono face parses");
            let cell_w_px = shaper
                .shape("M", size, None, false)
                .first()
                .and_then(|l| l.glyphs.first())
                .map(|g| g.advance)
                .expect("bundled mono face shapes M");
            let face = |id: &'static str, family_name: &'static str| FaceInfo {
                id,
                family_name,
                url_path: format!("/oxiui/fonts/{id}.ttf"),
                license_path: format!("/oxiui/fonts/LICENSE-{id}.txt"),
            };
            let faces = Self::bundled_faces()
                .iter()
                .map(|f| {
                    let fam = if f.base == MONO_ID { "Noto Sans Mono" } else { "Noto Sans" };
                    face(f.id, fam)
                })
                .collect();
            FontMetrics {
                cell_w_px,
                cell_h_px: size * LINE_HEIGHT_FACTOR,
                font_size_px: size,
                faces,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_is_mono_advance_at_default_size() {
        let m = FontBundle::metrics();
        assert_eq!(m.font_size_px, 16.0);
        // Noto Sans Mono: 600 / 1000 em, so 9.6 px at 16 px.
        assert!((m.cell_w_px - 9.6).abs() < 1e-4, "{}", m.cell_w_px);
        assert_eq!(m.cell_h_px, 20.0);
    }

    #[test]
    fn every_mono_glyph_has_the_cell_advance() {
        let mut s = Shaper::new(&[MONO_TTF]).unwrap();
        let w = FontBundle::metrics().cell_w_px;
        for ch in ["i", "W", "m", ".", "0"] {
            let g = &s.shape(ch, 16.0, None, false)[0].glyphs[0];
            assert!((g.advance - w).abs() < 1e-4, "{ch}");
        }
    }

    #[test]
    fn faces_load_in_the_shaper_and_have_distinct_ids() {
        for id in [MONO_ID, SANS_ID] {
            let bytes = FontBundle::font_bytes(id).unwrap();
            let mut s = Shaper::new(&[bytes]).expect("face parses");
            assert_eq!(s.shape("Hi", 16.0, None, false)[0].glyphs.len(), 2);
            assert!(FontBundle::license_bytes(id).unwrap().starts_with(b"Copyright"));
        }
        assert!(FontBundle::font_bytes("nope").is_none());
        let m = FontBundle::metrics();
        let styled = STYLED_FACES.iter().filter(|f| f.3.is_some()).count();
        assert_eq!(m.faces.len(), 2 + styled);
        let mut ids: Vec<&str> = m.faces.iter().map(|f| f.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), m.faces.len(), "face ids are distinct");
        for &(base, bold, italic, bytes) in STYLED_FACES {
            if let Some(bytes) = bytes {
                let mut s = Shaper::new(&[bytes]).expect("styled face parses");
                assert_eq!(s.shape("Hi", 16.0, None, false)[0].glyphs.len(), 2, "{}", styled_id(base, bold, italic));
            }
        }
    }

    #[test]
    fn styled_faces_are_absent_until_bundled_and_resolve_by_id() {
        assert_eq!(styled_id(SANS_ID, true, true), "oxi-sans-bold-italic");
        assert_eq!(styled_id(MONO_ID, false, false), MONO_ID);
        for &(base, bold, italic, bytes) in STYLED_FACES {
            let id = styled_id(base, bold, italic);
            assert_eq!(FontBundle::font_bytes(&id), bytes, "{id}");
            if bytes.is_some() {
                assert!(FontBundle::license_bytes(&id).is_some(), "{id} needs the family OFL text");
            }
        }
        // With no styled file bundled the metrics list exactly the two Regular faces.
        let styled = STYLED_FACES.iter().filter(|f| f.3.is_some()).count();
        assert_eq!(FontBundle::metrics().faces.len(), 2 + styled);
    }

    #[test]
    fn resolve_face_picks_styled_or_marks_synthetic_axes() {
        let m_reg = FontBundle::resolve_face(MONO_ID, false, false);
        assert_eq!((m_reg.index, m_reg.id, m_reg.synth_bold, m_reg.synth_italic), (0, MONO_ID, false, false));

        let m_bold = FontBundle::resolve_face(MONO_ID, true, false);
        assert_eq!((m_bold.id, m_bold.synth_bold, m_bold.synth_italic), ("oxi-mono-bold", false, false));

        let m_ital = FontBundle::resolve_face(MONO_ID, false, true);
        assert_eq!((m_ital.id, m_ital.synth_bold, m_ital.synth_italic), (MONO_ID, false, true));

        let m_bi = FontBundle::resolve_face(MONO_ID, true, true);
        assert_eq!((m_bi.id, m_bi.synth_bold, m_bi.synth_italic), ("oxi-mono-bold", false, true));

        for (bold, italic, want_id) in [
            (false, false, SANS_ID),
            (true, false, "oxi-sans-bold"),
            (false, true, "oxi-sans-italic"),
            (true, true, "oxi-sans-bold-italic"),
        ] {
            let r = FontBundle::resolve_face(SANS_ID, bold, italic);
            assert_eq!((r.id, r.synth_bold, r.synth_italic), (want_id, false, false));
        }
    }

    #[test]
    fn mono_bold_has_identical_cell_advance() {
        let bytes = FontBundle::font_bytes("oxi-mono-bold").unwrap();
        let mut s = Shaper::new(&[bytes]).unwrap();
        let w = FontBundle::metrics().cell_w_px;
        for ch in ["i", "W", "m", ".", "0", "M"] {
            let g = &s.shape(ch, 16.0, None, true)[0].glyphs[0];
            assert!((g.advance - w).abs() < 1e-4, "mono bold {ch}: {} vs {w}", g.advance);
        }
    }
}
