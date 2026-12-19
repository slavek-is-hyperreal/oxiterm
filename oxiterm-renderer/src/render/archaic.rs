//! Archaic terminal degradation (`A0`..`A5`): colour quantization, glyph fallback tables,
//! VT100 DEC Special Graphics / monochrome attributes, VT52-class plain ASCII emission,
//! and ASCII luminance ramp rendering.

use crate::render::buffer::{Cell, CellBuffer};
use crate::render::diff::DiffEngine;
use crate::render::unicode::{is_ambiguous_width, UnicodeWidthCache};
use oxiterm_proto::style::{AnsiColor, ArchaicLevel};
use std::sync::OnceLock;

/// 10-character perceptual luminance ramp for `A3`/`A4` image rendering (darkest to brightest).
pub const ASCII_LUMINANCE_RAMP: &[u8; 10] = b" .:-=+*#%@";

/// Fixed 16-colour standard ANSI/VGA palette used at `A2` (indices `0..=15`).
pub const PALETTE_16: [(u8, u8, u8); 16] = [
    (0, 0, 0),       // 0: Black
    (128, 0, 0),     // 1: Red
    (0, 128, 0),     // 2: Green
    (128, 128, 0),   // 3: Yellow
    (0, 0, 128),     // 4: Blue
    (128, 0, 128),   // 5: Magenta
    (0, 128, 128),   // 6: Cyan
    (192, 192, 192), // 7: White (Silver)
    (128, 128, 128), // 8: Bright Black (Gray)
    (255, 0, 0),     // 9: Bright Red
    (0, 255, 0),     // 10: Bright Green
    (255, 255, 0),   // 11: Bright Yellow
    (0, 0, 255),     // 12: Bright Blue
    (255, 0, 255),   // 13: Bright Magenta
    (0, 255, 255),   // 14: Bright Cyan
    (255, 255, 255), // 15: Bright White
];

const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// Returns the canonical sRGB `(r, g, b)` triple for an xterm-256 palette index.
pub const fn palette_256_rgb(idx: u8) -> (u8, u8, u8) {
    if idx < 16 {
        PALETTE_16[idx as usize]
    } else if idx < 232 {
        let c = idx - 16;
        let r = CUBE_LEVELS[(c / 36) as usize];
        let g = CUBE_LEVELS[((c % 36) / 6) as usize];
        let b = CUBE_LEVELS[(c % 6) as usize];
        (r, g, b)
    } else {
        let v = 8 + 10 * (idx - 232);
        (v, v, v)
    }
}

#[inline]
fn srgb_channel_to_linear(c: u8) -> f32 {
    let s = f32::from(c) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts sRGB `(r, g, b)` into perceptual OKLab `[L, a, b]`.
#[inline]
fn srgb_to_oklab(r: u8, g: u8, b: u8) -> [f32; 3] {
    let lr = srgb_channel_to_linear(r);
    let lg = srgb_channel_to_linear(g);
    let lb = srgb_channel_to_linear(b);

    let l = (0.412_221_46 * lr + 0.536_332_55 * lg + 0.051_445_995 * lb).cbrt();
    let m = (0.211_903_5 * lr + 0.680_699_5 * lg + 0.107_396_96 * lb).cbrt();
    let s = (0.088_302_46 * lr + 0.281_718_85 * lg + 0.629_978_7 * lb).cbrt();

    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn palette_256_oklab() -> &'static [[f32; 3]; 256] {
    static TABLE: OnceLock<[[f32; 3]; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut arr = [[0.0f32; 3]; 256];
        for (i, slot) in arr.iter_mut().enumerate() {
            let (r, g, b) = palette_256_rgb(i as u8);
            *slot = srgb_to_oklab(r, g, b);
        }
        arr
    })
}

#[inline]
fn oklab_dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dl = a[0] - b[0];
    let da = a[1] - b[1];
    let db = a[2] - b[2];
    dl * dl + da * da + db * db
}

#[inline]
fn oklab_dist_sq_chroma(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dl = a[0] - b[0];
    let da = a[1] - b[1];
    let db = a[2] - b[2];
    dl * dl + 6.0 * (da * da + db * db)
}

/// Deterministic nearest-colour quantization into the fixed xterm-256 cube + grayscale (`16..=255`).
pub fn quantize_256(r: u8, g: u8, b: u8) -> u8 {
    let target = srgb_to_oklab(r, g, b);
    let table = palette_256_oklab();
    let mut best_idx = 16u8;
    let mut best_dist = f32::INFINITY;
    for idx in 16u8..=255u8 {
        let d = oklab_dist_sq(target, table[idx as usize]);
        if d < best_dist {
            best_dist = d;
            best_idx = idx;
        }
    }
    best_idx
}

/// Deterministic nearest-colour quantization into [`PALETTE_16`] (`0..=15`).
pub fn quantize_16(r: u8, g: u8, b: u8) -> u8 {
    let target = srgb_to_oklab(r, g, b);
    let table = palette_256_oklab();
    let mut best_idx = 0u8;
    let mut best_dist = f32::INFINITY;
    for idx in 0u8..16u8 {
        let d = oklab_dist_sq_chroma(target, table[idx as usize]);
        if d < best_dist {
            best_dist = d;
            best_idx = idx;
        }
    }
    best_idx
}

/// Returns the sRGB triple of `c`, or `None` for [`AnsiColor::Reset`].
pub const fn color_rgb(c: AnsiColor) -> Option<(u8, u8, u8)> {
    match c {
        AnsiColor::TrueColor(r, g, b) => Some((r, g, b)),
        AnsiColor::Color256(idx) => Some(palette_256_rgb(idx)),
        AnsiColor::Reset => None,
    }
}

/// Perceptual Rec.601 luminance in `0..=255`.
#[inline]
pub const fn luminance(r: u8, g: u8, b: u8) -> u8 {
    ((299u32 * r as u32 + 587u32 * g as u32 + 114u32 * b as u32) / 1000) as u8
}

/// Maps an RGBA-opaque pixel to the 10-step ASCII luminance ramp ` .:-=+*#%@`.
#[inline]
pub const fn luminance_char(r: u8, g: u8, b: u8) -> char {
    let lum = luminance(r, g, b) as usize;
    let idx = (lum * 9 + 127) / 255;
    ASCII_LUMINANCE_RAMP[idx] as char
}

/// Downgrades a single [`AnsiColor`] to the palette allowed by `level`.
pub fn downgrade_color(c: AnsiColor, level: ArchaicLevel) -> AnsiColor {
    match level {
        ArchaicLevel::A0 => c,
        ArchaicLevel::A1 => match c {
            AnsiColor::TrueColor(r, g, b) => AnsiColor::Color256(quantize_256(r, g, b)),
            AnsiColor::Color256(_) | AnsiColor::Reset => c,
        },
        ArchaicLevel::A2 => match c {
            AnsiColor::TrueColor(r, g, b) => AnsiColor::Color256(quantize_16(r, g, b)),
            AnsiColor::Color256(n) if n < 16 => AnsiColor::Color256(n),
            AnsiColor::Color256(n) => {
                let (r, g, b) = palette_256_rgb(n);
                AnsiColor::Color256(quantize_16(r, g, b))
            }
            AnsiColor::Reset => AnsiColor::Reset,
        },
        ArchaicLevel::A3 | ArchaicLevel::A4 | ArchaicLevel::A5 => AnsiColor::Reset,
    }
}

fn ensure_a2_contrast(ch: char, orig_fg: AnsiColor, orig_bg: AnsiColor, q_fg: AnsiColor, q_bg: AnsiColor) -> AnsiColor {
    if ch == ' ' || orig_fg == orig_bg || q_fg != q_bg {
        return q_fg;
    }
    match q_bg {
        AnsiColor::Color256(0) => AnsiColor::Color256(8),
        AnsiColor::Color256(8) => AnsiColor::Color256(7),
        AnsiColor::Color256(15) => AnsiColor::Color256(0),
        AnsiColor::Color256(_) => AnsiColor::Color256(15),
        _ => q_fg,
    }
}

fn apply_a3_style(cell: &mut Cell) {
    let orig_fg = cell.fg;
    let orig_bg = cell.bg;

    let fg_rgb = color_rgb(orig_fg);
    let bg_rgb = color_rgb(orig_bg);

    if let Some((r, g, b)) = fg_rgb {
        let lum = luminance(r, g, b);
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let chroma = max_c - min_c;
        if lum >= 245 || (chroma >= 64 && max_c >= 160) || (r >= 200 && g <= 100 && b <= 100) {
            cell.bold = true;
        }
        // Pure critical red (e.g. missing-media placeholder) maps to blink + bold on VT100.
        if orig_fg == AnsiColor::TrueColor(255, 0, 0) {
            cell.blink = true;
        }
    }

    if let Some((r, g, b)) = bg_rgb {
        let bg_lum = luminance(r, g, b);
        let bg_max = r.max(g).max(b);
        if bg_lum >= 80 || bg_max >= 96 {
            cell.reverse = true;
        } else if cell.ch != ' ' {
            if let Some((fr, fg_g, fb)) = fg_rgb {
                if bg_lum > luminance(fr, fg_g, fb).saturating_add(40) {
                    cell.reverse = true;
                }
            }
        }
    }

    cell.italic = false;
    cell.fg = AnsiColor::Reset;
    cell.bg = AnsiColor::Reset;
}

/// Maps a single-line box-drawing or symbol character to its VT100 DEC Special Graphics byte (`ESC ( 0`).
pub const fn dec_special_graphics_byte(ch: char) -> Option<u8> {
    match ch {
        '◆' => Some(b'`'),
        '▒' => Some(b'a'),
        '°' => Some(b'f'),
        '±' => Some(b'g'),
        '┘' => Some(b'j'),
        '┐' => Some(b'k'),
        '┌' => Some(b'l'),
        '└' => Some(b'm'),
        '┼' => Some(b'n'),
        '─' => Some(b'q'),
        '├' => Some(b't'),
        '┤' => Some(b'u'),
        '┴' => Some(b'v'),
        '┬' => Some(b'w'),
        '│' => Some(b'x'),
        '≤' => Some(b'y'),
        '≥' => Some(b'z'),
        'π' => Some(b'{'),
        '≠' => Some(b'|'),
        '£' => Some(b'}'),
        '·' => Some(b'~'),
        _ => None,
    }
}

const fn is_cp437_box_or_block(ch: char) -> bool {
    matches!(
        ch,
        '─' | '│'
            | '┌'
            | '┐'
            | '└'
            | '┘'
            | '├'
            | '┤'
            | '┬'
            | '┴'
            | '┼'
            | '═'
            | '║'
            | '╒'
            | '╓'
            | '╔'
            | '╕'
            | '╖'
            | '╗'
            | '╘'
            | '╙'
            | '╚'
            | '╛'
            | '╜'
            | '╝'
            | '╞'
            | '╟'
            | '╠'
            | '╡'
            | '╢'
            | '╣'
            | '╤'
            | '╥'
            | '╦'
            | '╧'
            | '╨'
            | '╩'
            | '╪'
            | '╫'
            | '╬'
            | '▀'
            | '▄'
            | '█'
            | '▌'
            | '▐'
            | '░'
            | '▒'
            | '▓'
            | '■'
            | '↑'
            | '↓'
            | '→'
            | '←'
            | '↔'
            | '↕'
            | '▲'
            | '▼'
            | '◄'
            | '►'
            | '•'
            | '°'
            | '±'
            | '≥'
            | '≤'
            | 'π'
            | '£'
            | '·'
            | '÷'
            | '≈'
            | '√'
            | '∞'
            | '♦'
            | '♥'
            | '♣'
            | '♠'
            | '○'
    )
}

const fn fold_latin_to_ascii(ch: char) -> Option<char> {
    match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ą' | 'ā' | 'ă' => Some('a'),
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ą' | 'Ā' | 'Ă' => Some('A'),
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => Some('c'),
        'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => Some('C'),
        'ď' | 'đ' => Some('d'),
        'Ď' | 'Đ' => Some('D'),
        'è' | 'é' | 'ê' | 'ë' | 'ę' | 'ē' | 'ĕ' | 'ė' | 'ě' => Some('e'),
        'È' | 'É' | 'Ê' | 'Ë' | 'Ę' | 'Ē' | 'Ĕ' | 'Ė' | 'Ě' => Some('E'),
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' => Some('i'),
        'Ì' | 'Í' | 'Î' | 'Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' => Some('I'),
        'ł' | 'ĺ' | 'ļ' | 'ľ' => Some('l'),
        'Ł' | 'Ĺ' | 'Ļ' | 'Ľ' => Some('L'),
        'ñ' | 'ń' | 'ņ' | 'ň' => Some('n'),
        'Ñ' | 'Ń' | 'Ņ' | 'Ň' => Some('N'),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => Some('o'),
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'Ō' | 'Ŏ' | 'Ő' => Some('O'),
        'ŕ' | 'ŗ' | 'ř' => Some('r'),
        'Ŕ' | 'Ŗ' | 'Ř' => Some('R'),
        'ś' | 'ŝ' | 'ş' | 'š' | 'ß' => Some('s'),
        'Ś' | 'Ŝ' | 'Ş' | 'Š' => Some('S'),
        'ţ' | 'ť' | 'ŧ' => Some('t'),
        'Ţ' | 'Ť' | 'Ŧ' => Some('T'),
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => Some('u'),
        'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => Some('U'),
        'ý' | 'ÿ' | 'ŷ' => Some('y'),
        'Ý' | 'Ÿ' | 'Ŷ' => Some('Y'),
        'ź' | 'ż' | 'ž' => Some('z'),
        'Ź' | 'Ż' | 'Ž' => Some('Z'),
        '\u{00A0}' => Some(' '),
        '×' => Some('x'),
        '÷' => Some('/'),
        '©' => Some('c'),
        '®' => Some('R'),
        '§' => Some('S'),
        '«' | '»' => Some('"'),
        _ => None,
    }
}

const fn box_to_single_or_ascii(ch: char, ascii_only: bool) -> Option<char> {
    if ascii_only {
        return match ch {
            '─' | '━' | '═' | '┄' | '┅' | '┈' | '┉' | '╼' | '╾' | '╴' | '╶' | '╸' | '╺' => {
                Some('-')
            }
            '│' | '┃' | '║' | '┆' | '┇' | '┊' | '┋' | '╽' | '╿' | '╵' | '╷' | '╹' | '╻' => {
                Some('|')
            }
            '┌' | '┐' | '└' | '┘' | '╭' | '╮' | '╰' | '╯' | '╔' | '╗' | '╚' | '╝' | '┏'
            | '┓' | '┗' | '┛' | '├' | '┤' | '┬' | '┴' | '┼' | '╠' | '╣' | '╦' | '╩' | '╬'
            | '┣' | '┫' | '┳' | '┻' | '╋' | '╒' | '╓' | '╕' | '╖' | '╘' | '╙' | '╛' | '╜'
            | '╞' | '╟' | '╡' | '╢' | '╤' | '╥' | '╧' | '╨' | '╪' | '╫' | '┍' | '┎' | '┑'
            | '┒' | '┕' | '┖' | '┙' | '┚' | '┝' | '┠' | '┡' | '┢' | '┥' | '┨' | '┩' | '┪'
            | '┭' | '┮' | '┯' | '┰' | '┱' | '┲' | '┵' | '┶' | '┷' | '┸' | '┹' | '┺' | '┽'
            | '┾' | '┿' | '╀' | '╁' | '╂' | '╃' | '╄' | '╅' | '╆' | '╇' | '╈' | '╉' | '╊' => {
                Some('+')
            }
            '╱' => Some('/'),
            '╲' => Some('\\'),
            '╳' => Some('X'),
            _ => None,
        };
    }
    match ch {
        '─' | '━' | '═' | '┄' | '┅' | '┈' | '┉' | '╼' | '╾' | '╴' | '╶' | '╸' | '╺' => {
            Some('─')
        }
        '│' | '┃' | '║' | '┆' | '┇' | '┊' | '┋' | '╽' | '╿' | '╵' | '╷' | '╹' | '╻' => {
            Some('│')
        }
        '┌' | '╭' | '╔' | '┏' | '╒' | '╓' | '┍' | '┎' => Some('┌'),
        '┐' | '╮' | '╗' | '┓' | '╕' | '╖' | '┑' | '┒' => Some('┐'),
        '└' | '╰' | '╚' | '┗' | '╘' | '╙' | '┕' | '┖' => Some('└'),
        '┘' | '╯' | '╝' | '┛' | '╛' | '╜' | '┙' | '┚' => Some('┘'),
        '├' | '╠' | '┣' | '╞' | '╟' | '┝' | '┠' | '┡' | '┢' => Some('├'),
        '┤' | '╣' | '┫' | '╡' | '╢' | '┥' | '┨' | '┩' | '┪' => Some('┤'),
        '┬' | '╦' | '┳' | '╤' | '╥' | '┭' | '┮' | '┯' | '┰' | '┱' | '┲' => Some('┬'),
        '┴' | '╩' | '┻' | '╧' | '╨' | '┵' | '┶' | '┷' | '┸' | '┹' | '┺' => Some('┴'),
        '┼' | '╬' | '╋' | '╪' | '╫' | '┽' | '┾' | '┿' | '╀' | '╁' | '╂' | '╃' | '╄'
        | '╅' | '╆' | '╇' | '╈' | '╉' | '╊' => Some('┼'),
        '╱' => Some('/'),
        '╲' => Some('\\'),
        '╳' => Some('X'),
        _ => None,
    }
}

/// Maps a 1-column glyph into the character set supported at `level`.
pub fn fallback_glyph_1col(ch: char, level: ArchaicLevel) -> char {
    if ch == '\0' || matches!(level, ArchaicLevel::A0 | ArchaicLevel::A1) {
        return ch;
    }
    if ch.is_ascii() {
        return if ch.is_ascii_control() { ' ' } else { ch };
    }

    match level {
        ArchaicLevel::A0 | ArchaicLevel::A1 => ch,
        ArchaicLevel::A2 => {
            if is_cp437_box_or_block(ch) {
                return ch;
            }
            // Latin-1 printable range (0xA0..=0xFF) except NBSP.
            if ('\u{00A1}'..='\u{00FF}').contains(&ch) {
                return ch;
            }
            if ch == '\u{00A0}' {
                return ' ';
            }
            match ch {
                // Rounded / heavy / dashed box drawing -> CP437 single-line box drawing
                '╭' | '┏' | '┍' | '┎' => '┌',
                '╮' | '┓' | '┑' | '┒' => '┐',
                '╰' | '┗' | '┕' | '┖' => '└',
                '╯' | '┛' | '┙' | '┚' => '┘',
                '━' | '┄' | '┅' | '┈' | '┉' | '╼' | '╾' => '─',
                '┃' | '┆' | '┇' | '┊' | '┋' | '╽' | '╿' => '│',
                '┣' | '┝' | '┠' | '┡' | '┢' => '├',
                '┫' | '┥' | '┨' | '┩' | '┪' => '┤',
                '┳' | '┭' | '┮' | '┯' | '┰' | '┱' | '┲' => '┬',
                '┻' | '┵' | '┶' | '┷' | '┸' | '┹' | '┺' => '┴',
                '╋' | '┽' | '┾' | '┿' | '╀' | '╁' | '╂' | '╃' | '╄' | '╅' | '╆' | '╇'
                | '╈' | '╉' | '╊' => '┼',
                '╱' => '/',
                '╲' => '\\',
                '╳' => 'X',
                '╴' | '╶' | '╸' | '╺' => '-',
                '╵' | '╷' | '╹' | '╻' => '|',
                // Blocks
                '▉' | '▊' | '▋' | '▇' | '▆' | '▅' => '█',
                '▍' | '▎' | '▏' => '▌',
                '▄' | '▃' | '▂' | '▁' => '▄',
                '▔' => '▀',
                '▕' => '▐',
                // Arrows & triangles
                '▶' | '▸' | '▷' | '⇒' | '⟶' => '►',
                '◀' | '◂' | '◁' | '⇐' | '⟵' => '◄',
                '△' | '▴' | '⇑' => '▲',
                '▽' | '▾' | '⇓' => '▼',
                '⇔' => '↔',
                '↗' | '↙' => '/',
                '↖' | '↘' => '\\',
                // Punctuation & symbols
                '●' => '•',
                '◦' | '○' => '°',
                '∙' => '·',
                '◆' | '◇' | '◈' => '♦',
                '⬡' => '#',
                '✦' | '★' | '☆' => '*',
                '✓' | '✔' => 'v',
                '✕' | '✖' | '✗' => 'x',
                '—' | '–' | '−' => '-',
                '…' => '.',
                '‘' | '’' => '\'',
                '“' | '”' => '"',
                '≠' => '!',
                'ℹ' => 'i',
                '⌨' => '#',
                other => fold_latin_to_ascii(other).unwrap_or('?'),
            }
        }
        ArchaicLevel::A3 => {
            if let Some(b) = box_to_single_or_ascii(ch, false) {
                return b;
            }
            if dec_special_graphics_byte(ch).is_some() {
                return ch;
            }
            match ch {
                '░' => '.',
                '▓' => '▒',
                '█' | '▉' | '▊' | '▋' | '▇' | '▆' | '▅' => '#',
                '▀' | '▔' => '^',
                '▄' | '▃' | '▂' | '▁' => '_',
                '▌' | '▍' | '▎' | '▏' => '[',
                '▐' | '▕' => ']',
                '←' | '⇐' | '⟵' | '◄' | '◀' | '◂' | '◁' => '<',
                '→' | '⇒' | '⟶' | '►' | '▶' | '▸' | '▷' => '>',
                '↑' | '⇑' | '▲' | '△' | '▴' => '^',
                '↓' | '⇓' | '▼' | '▽' | '▾' => 'v',
                '↔' | '⇔' => '-',
                '↕' => '|',
                '↗' | '↙' => '/',
                '↖' | '↘' => '\\',
                '●' | '•' | '✦' | '★' | '☆' => '*',
                '◦' | '○' => 'o',
                '∙' => '·',
                '◇' | '◈' | '♦' => '◆',
                '⬡' => '#',
                '✓' | '✔' => 'v',
                '✕' | '✖' | '✗' => 'x',
                '—' | '–' | '−' => '-',
                '…' => '.',
                '‘' | '’' => '\'',
                '“' | '”' => '"',
                'ℹ' => 'i',
                '⌨' => '#',
                other => fold_latin_to_ascii(other).unwrap_or('?'),
            }
        }
        ArchaicLevel::A4 | ArchaicLevel::A5 => {
            if let Some(a) = box_to_single_or_ascii(ch, true) {
                return a;
            }
            match ch {
                '█' | '▉' | '▊' | '▋' | '▇' | '▆' | '▅' => '#',
                '▓' => '%',
                '▒' => '=',
                '░' => '.',
                '▀' | '▔' => '^',
                '▄' | '▃' | '▂' | '▁' => '_',
                '▌' | '▍' | '▎' | '▏' | '▐' | '▕' => '|',
                '←' | '⇐' | '⟵' | '◄' | '◀' | '◂' | '◁' => '<',
                '→' | '⇒' | '⟶' | '►' | '▶' | '▸' | '▷' => '>',
                '↑' | '⇑' | '▲' | '△' | '▴' => '^',
                '↓' | '⇓' | '▼' | '▽' | '▾' => 'v',
                '↔' | '⇔' => '-',
                '↕' => '|',
                '↗' | '↙' => '/',
                '↖' | '↘' => '\\',
                '●' | '•' | '✦' | '★' | '☆' | '◆' | '◇' | '◈' | '♦' => '*',
                '◦' | '○' => 'o',
                '∙' | '·' | '…' => '.',
                '⬡' => '#',
                '✓' | '✔' => 'v',
                '✕' | '✖' | '✗' => 'x',
                '—' | '–' | '−' => '-',
                '‘' | '’' => '\'',
                '“' | '”' => '"',
                '°' => 'o',
                '±' => '+',
                '≤' => '<',
                '≥' => '>',
                'π' => 'p',
                '≠' => '!',
                '£' => '#',
                'ℹ' => 'i',
                '⌨' => '#',
                other => fold_latin_to_ascii(other).unwrap_or('?'),
            }
        }
    }
}

/// Maps a 2-column wide glyph (emoji, CJK, wide symbols) to a 2-character ASCII replacement
/// so the terminal column grid stays aligned at `A2`..`A4`.
pub const fn fallback_wide_glyph_2col(ch: char) -> [char; 2] {
    match ch {
        '🚀' => ['>', '>'],
        '⚡' => ['!', '!'],
        '🧪' => ['*', '*'],
        '📄' => ['[', ']'],
        '🎨' => ['#', '#'],
        '🖼' => ['[', ']'],
        '🪟' => ['[', ']'],
        '🔢' => ['#', '#'],
        '📑' => ['[', ']'],
        '🔗' => ['<', '>'],
        '🔊' => ['(', ')'],
        '✅' | '☑' => ['v', '!'],
        '❌' | '❎' => ['x', '!'],
        '⚠' => ['/', '\\'],
        '✨' => ['*', '*'],
        '🎵' | '🎶' => ['~', '#'],
        _ if (ch as u32) >= 0x1F000 => ['[', ']'],
        _ => ['?', '?'],
    }
}

/// Returns a downgraded copy of `buf` for `level`.
///
/// At `A0` this clones `buf` unchanged (including `graphics`). At `A1..A4`, `graphics` are
/// cleared and cells are quantized/mapped deterministically while preserving `'\0'` dirty sentinels.
pub fn downgrade_buffer(buf: &CellBuffer, level: ArchaicLevel) -> CellBuffer {
    if level == ArchaicLevel::A0 {
        return CellBuffer {
            cells: buf.cells.clone(),
            width: buf.width,
            height: buf.height,
            graphics: buf.graphics.clone(),
        };
    }

    let mut out = CellBuffer::new(buf.width, buf.height);
    let w = buf.width as usize;
    let width_cache = UnicodeWidthCache::get();

    for y in 0..buf.height as usize {
        let mut x = 0usize;
        while x < w {
            let idx = y * w + x;
            let src = buf.cells[idx];

            if src.skip {
                out.cells[idx] = downgrade_single_cell(src, level);
                x += 1;
                continue;
            }

            if level >= ArchaicLevel::A2 && src.ch != '\0' {
                let cw = width_cache.width(src.ch);
                if cw >= 2 {
                    let [c1, c2] = fallback_wide_glyph_2col(src.ch);
                    let mut left = downgrade_single_cell(src, level);
                    left.ch = c1;
                    out.cells[idx] = left;

                    if x + 1 < w {
                        let next_src = buf.cells[idx + 1];
                        if next_src.skip || (next_src.ch == ' ' && next_src.bg == src.bg) {
                            let mut right = downgrade_single_cell(next_src, level);
                            right.ch = c2;
                            right.fg = left.fg;
                            right.bg = left.bg;
                            right.bold = left.bold;
                            right.underline = left.underline;
                            right.italic = left.italic;
                            right.reverse = left.reverse;
                            right.blink = left.blink;
                            right.skip = false;
                            out.cells[idx + 1] = right;
                            x += 2;
                            continue;
                        }
                    }
                    x += 1;
                    continue;
                }
            }

            let mut dst = downgrade_single_cell(src, level);
            if level >= ArchaicLevel::A2 && dst.ch != '\0' {
                dst.ch = fallback_glyph_1col(dst.ch, level);
            }
            out.cells[idx] = dst;
            x += 1;
        }
    }

    out
}

fn downgrade_single_cell(mut cell: Cell, level: ArchaicLevel) -> Cell {
    let orig_fg = cell.fg;
    let orig_bg = cell.bg;
    match level {
        ArchaicLevel::A0 => cell,
        ArchaicLevel::A1 => {
            cell.fg = downgrade_color(orig_fg, ArchaicLevel::A1);
            cell.bg = downgrade_color(orig_bg, ArchaicLevel::A1);
            cell
        }
        ArchaicLevel::A2 => {
            let q_fg = downgrade_color(orig_fg, ArchaicLevel::A2);
            let q_bg = downgrade_color(orig_bg, ArchaicLevel::A2);
            cell.fg = ensure_a2_contrast(cell.ch, orig_fg, orig_bg, q_fg, q_bg);
            cell.bg = q_bg;
            cell.italic = false;
            cell
        }
        ArchaicLevel::A3 => {
            apply_a3_style(&mut cell);
            cell
        }
        ArchaicLevel::A4 | ArchaicLevel::A5 => {
            cell.fg = AnsiColor::Reset;
            cell.bg = AnsiColor::Reset;
            cell.bold = false;
            cell.underline = false;
            cell.italic = false;
            cell.reverse = false;
            cell.blink = false;
            cell
        }
    }
}

/// Computes the diff between `prev` and `next` and encodes terminal escape bytes for `level`.
///
/// For `A0`, delegates directly to [`DiffEngine::diff`] and [`DiffEngine::encode_ansi`] so
/// modern output stays byte-identical.
pub fn diff_and_encode(prev: &CellBuffer, next: &CellBuffer, level: ArchaicLevel) -> Vec<u8> {
    if level == ArchaicLevel::A0 {
        let commands = DiffEngine::diff(prev, next);
        return DiffEngine::encode_ansi(&commands);
    }

    let d_prev = downgrade_buffer(prev, level);
    let d_next = downgrade_buffer(next, level);
    encode_downgraded_diff(&d_prev, &d_next, level)
}

fn encode_downgraded_diff(prev: &CellBuffer, next: &CellBuffer, level: ArchaicLevel) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut cur_fg = AnsiColor::Reset;
    let mut cur_bg = AnsiColor::Reset;
    let mut cur_bold = false;
    let mut cur_underline = false;
    let mut cur_italic = false;
    let mut cur_reverse = false;
    let mut cur_blink = false;
    let mut cur_x: Option<u16> = None;
    let mut cur_y: Option<u16> = None;
    let mut in_dec_graphics = false;
    let mut forced: Vec<bool> = Vec::new();
    let width_cache = UnicodeWidthCache::get();

    for y in 0..next.height {
        forced.clear();
        forced.resize(next.width as usize, false);
        if level == ArchaicLevel::A1 && prev.width == next.width && prev.height == next.height {
            let mut px = 0u16;
            while px < next.width {
                let pidx = y as usize * next.width as usize + px as usize;
                let pw = width_cache.width(prev.cells[pidx].ch) as u16;
                if pw > 1 && !prev.cells[pidx].skip && next.cells[pidx] != prev.cells[pidx] {
                    for k in 1..pw {
                        if let Some(f) = forced.get_mut((px + k) as usize) {
                            *f = true;
                        }
                    }
                }
                px += 1;
            }
        }

        let mut x = 0u16;
        while x < next.width {
            let idx = y as usize * next.width as usize + x as usize;
            let next_cell = &next.cells[idx];
            let char_w = if level >= ArchaicLevel::A2 {
                1
            } else {
                (width_cache.width(next_cell.ch) as u16).max(1)
            };

            if next_cell.skip {
                cur_x = None;
                cur_y = None;
                x += char_w;
                continue;
            }

            let prev_cell = prev.cells.get(idx);
            if Some(next_cell) != prev_cell || forced[x as usize] {
                if cur_x != Some(x) || cur_y != Some(y) {
                    if in_dec_graphics {
                        buf.extend_from_slice(b"\x1b(B");
                        in_dec_graphics = false;
                    }
                    buf.extend_from_slice(format!("\x1b[{};{}H", y + 1, x + 1).as_bytes());
                }

                if !matches!(level, ArchaicLevel::A4 | ArchaicLevel::A5) {
                    let mod_changed = next_cell.bold != cur_bold
                        || next_cell.underline != cur_underline
                        || next_cell.italic != cur_italic
                        || next_cell.reverse != cur_reverse
                        || next_cell.blink != cur_blink;

                    if mod_changed {
                        if in_dec_graphics {
                            buf.extend_from_slice(b"\x1b(B");
                            in_dec_graphics = false;
                        }
                        buf.extend_from_slice(b"\x1b[0m");
                        cur_fg = AnsiColor::Reset;
                        cur_bg = AnsiColor::Reset;
                        if next_cell.bold {
                            buf.extend_from_slice(b"\x1b[1m");
                        }
                        if next_cell.italic && level == ArchaicLevel::A1 {
                            buf.extend_from_slice(b"\x1b[3m");
                        }
                        if next_cell.underline {
                            buf.extend_from_slice(b"\x1b[4m");
                        }
                        if next_cell.blink && level == ArchaicLevel::A3 {
                            buf.extend_from_slice(b"\x1b[5m");
                        }
                        if next_cell.reverse && level == ArchaicLevel::A3 {
                            buf.extend_from_slice(b"\x1b[7m");
                        }
                        cur_bold = next_cell.bold;
                        cur_underline = next_cell.underline;
                        cur_italic = next_cell.italic;
                        cur_reverse = next_cell.reverse;
                        cur_blink = next_cell.blink;
                    }

                    if level != ArchaicLevel::A3 {
                        if next_cell.fg != cur_fg {
                            encode_level_color(&mut buf, next_cell.fg, true, level);
                            cur_fg = next_cell.fg;
                        }
                        if next_cell.bg != cur_bg {
                            encode_level_color(&mut buf, next_cell.bg, false, level);
                            cur_bg = next_cell.bg;
                        }
                    }
                }

                if level == ArchaicLevel::A3 {
                    if let Some(gbyte) = dec_special_graphics_byte(next_cell.ch) {
                        if !in_dec_graphics {
                            buf.extend_from_slice(b"\x1b(0");
                            in_dec_graphics = true;
                        }
                        buf.push(gbyte);
                    } else {
                        if in_dec_graphics {
                            buf.extend_from_slice(b"\x1b(B");
                            in_dec_graphics = false;
                        }
                        let mut b = [0u8; 4];
                        buf.extend_from_slice(crate::render::diff::terminal_safe_char(next_cell.ch).encode_utf8(&mut b).as_bytes());
                    }
                } else {
                    let mut b = [0u8; 4];
                    buf.extend_from_slice(crate::render::diff::terminal_safe_char(next_cell.ch).encode_utf8(&mut b).as_bytes());
                }

                cur_x = Some(x + char_w);
                cur_y = Some(y);
                if level == ArchaicLevel::A1 && is_ambiguous_width(next_cell.ch) {
                    cur_x = None;
                    cur_y = None;
                } else if cur_x.unwrap() >= next.width {
                    cur_x = None;
                    cur_y = None;
                }
            }

            x += char_w;
        }
    }

    if in_dec_graphics {
        buf.extend_from_slice(b"\x1b(B");
    }
    if !buf.is_empty() && level == ArchaicLevel::A3 {
        buf.extend_from_slice(b"\x1b[0m");
    }

    buf
}

fn encode_level_color(buf: &mut Vec<u8>, color: AnsiColor, is_fg: bool, level: ArchaicLevel) {
    match level {
        ArchaicLevel::A1 => {
            let prefix = if is_fg { "38" } else { "48" };
            match color {
                AnsiColor::Color256(n) => {
                    buf.extend_from_slice(format!("\x1b[{prefix};5;{n}m").as_bytes());
                }
                AnsiColor::TrueColor(r, g, b) => {
                    let n = quantize_256(r, g, b);
                    buf.extend_from_slice(format!("\x1b[{prefix};5;{n}m").as_bytes());
                }
                AnsiColor::Reset => {
                    buf.extend_from_slice(if is_fg { b"\x1b[39m" } else { b"\x1b[49m" });
                }
            }
        }
        ArchaicLevel::A2 => match color {
            AnsiColor::Color256(n) if n < 8 => {
                let code = if is_fg { 30 + n } else { 40 + n };
                buf.extend_from_slice(format!("\x1b[{code}m").as_bytes());
            }
            AnsiColor::Color256(n) if n < 16 => {
                let code = if is_fg { 90 + (n - 8) } else { 100 + (n - 8) };
                buf.extend_from_slice(format!("\x1b[{code}m").as_bytes());
            }
            AnsiColor::Color256(n) => {
                let (r, g, b) = palette_256_rgb(n);
                let idx = quantize_16(r, g, b);
                let code = if idx < 8 {
                    if is_fg { 30 + idx } else { 40 + idx }
                } else if is_fg {
                    90 + (idx - 8)
                } else {
                    100 + (idx - 8)
                };
                buf.extend_from_slice(format!("\x1b[{code}m").as_bytes());
            }
            AnsiColor::TrueColor(r, g, b) => {
                let idx = quantize_16(r, g, b);
                let code = if idx < 8 {
                    if is_fg { 30 + idx } else { 40 + idx }
                } else if is_fg {
                    90 + (idx - 8)
                } else {
                    100 + (idx - 8)
                };
                buf.extend_from_slice(format!("\x1b[{code}m").as_bytes());
            }
            AnsiColor::Reset => {
                buf.extend_from_slice(if is_fg { b"\x1b[39m" } else { b"\x1b[49m" });
            }
        },
        ArchaicLevel::A0 | ArchaicLevel::A3 | ArchaicLevel::A4 | ArchaicLevel::A5 => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Security review 2026-12-04 (NEON-05): the downgraded encoders (A1..A4) also write
    /// control characters from cells as spaces.
    #[test]
    fn downgraded_diff_never_emits_control_characters_from_cells() {
        for level in [ArchaicLevel::A1, ArchaicLevel::A2, ArchaicLevel::A3, ArchaicLevel::A4] {
            let prev = CellBuffer::new(30, 1);
            let mut next = CellBuffer::new(30, 1);
            for (i, ch) in "\x1b]52;c;QQ==\x07\u{9b}2J\u{9d}x".chars().enumerate() {
                next.cells[i].ch = ch;
            }
            let out = encode_downgraded_diff(&prev, &next, level);
            assert!(!out.contains(&0x07), "{level:?}: BEL");
            assert!(!out.windows(2).any(|w| w == [0x1b, b']']), "{level:?}: OSC");
            assert!(!out.windows(2).any(|w| w[0] == 0xC2 && (0x80..=0x9F).contains(&w[1])), "{level:?}: C1");
        }
    }

    #[test]
    fn test_quantize_256_deterministic_and_exact_cube_hits() {
        assert_eq!(quantize_256(0, 0, 0), 16);
        assert_eq!(quantize_256(255, 255, 255), 231);
        assert_eq!(quantize_256(95, 135, 175), 16 + 36 + 6 * 2 + 3);
        assert_eq!(quantize_256(128, 128, 128), 244);
        // Repeated calls yield identical index.
        assert_eq!(quantize_256(56, 189, 248), quantize_256(56, 189, 248));
    }

    #[test]
    fn test_quantize_16_preserves_hue_for_ui_accents() {
        // Dark backgrounds -> Black (0)
        assert_eq!(quantize_16(8, 15, 26), 0);
        // Slate gray #94a3b8 stays neutral Silver (7)
        assert_eq!(quantize_16(148, 163, 184), 7);
        // Bright cyan #38bdf8 -> Cyan (6 or 14, not gray)
        assert!(matches!(quantize_16(56, 189, 248), 6 | 14));
        // Bright green #4ade80 -> Green (2 or 10)
        assert!(matches!(quantize_16(74, 222, 128), 2 | 10));
        // Purple #c084fc -> Magenta (5 or 13)
        assert!(matches!(quantize_16(192, 132, 252), 5 | 13));
        // Red #f87171 -> Red (1 or 9)
        assert!(matches!(quantize_16(248, 113, 113), 1 | 9));
        // Amber #fbbf24 -> Yellow (3 or 11)
        assert!(matches!(quantize_16(251, 191, 36), 3 | 11));
    }

    #[test]
    fn test_glyph_fallback_tables_and_wide_stability() {
        // Rounded box -> CP437 sharp (A2), DEC single (A3), ASCII + (A4)
        assert_eq!(fallback_glyph_1col('╭', ArchaicLevel::A2), '┌');
        assert_eq!(fallback_glyph_1col('╭', ArchaicLevel::A3), '┌');
        assert_eq!(fallback_glyph_1col('╭', ArchaicLevel::A4), '+');
        assert_eq!(fallback_glyph_1col('═', ArchaicLevel::A2), '═');
        assert_eq!(fallback_glyph_1col('═', ArchaicLevel::A3), '─');
        assert_eq!(fallback_glyph_1col('═', ArchaicLevel::A4), '-');
        assert_eq!(fallback_glyph_1col('║', ArchaicLevel::A3), '│');
        assert_eq!(fallback_glyph_1col('║', ArchaicLevel::A4), '|');

        // Wide glyphs keep 2-column width in buffer downgrade
        let mut buf = CellBuffer::new(6, 1);
        buf.set(0, 0, Cell { ch: '🚀', fg: AnsiColor::TrueColor(56, 189, 248), ..Default::default() });
        buf.set(1, 0, Cell { ch: ' ', fg: AnsiColor::TrueColor(56, 189, 248), ..Default::default() });
        buf.set(2, 0, Cell { ch: 'A', ..Default::default() });
        for lvl in [ArchaicLevel::A2, ArchaicLevel::A3, ArchaicLevel::A4] {
            let d = downgrade_buffer(&buf, lvl);
            assert_eq!(d.cells[0].ch, '>');
            assert_eq!(d.cells[1].ch, '>');
            assert_eq!(d.cells[2].ch, 'A');
        }
    }

    #[test]
    fn test_luminance_ramp_monotonic() {
        assert_eq!(luminance_char(0, 0, 0), ' ');
        assert_eq!(luminance_char(255, 255, 255), '@');
        let mid = luminance_char(128, 128, 128);
        assert!(mid != ' ' && mid != '@');
    }

    #[test]
    fn test_a3_dec_special_graphics_and_attributes() {
        let mut prev = CellBuffer::new(4, 1);
        prev.force_dirty();
        let mut next = CellBuffer::new(4, 1);
        next.set(0, 0, Cell { ch: '╭', fg: AnsiColor::TrueColor(56, 189, 248), ..Default::default() });
        next.set(1, 0, Cell { ch: '─', fg: AnsiColor::TrueColor(56, 189, 248), ..Default::default() });
        next.set(2, 0, Cell { ch: ' ', bg: AnsiColor::TrueColor(168, 85, 247), ..Default::default() });
        next.set(3, 0, Cell { ch: 'A', ..Default::default() });

        let bytes = diff_and_encode(&prev, &next, ArchaicLevel::A3);
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("\x1b(0lq\x1b(B"), "expected DEC Special Graphics lq, got {s:?}");
        assert!(s.contains("\x1b[1m"), "expected bold for bright accent");
        assert!(s.contains("\x1b[7m"), "expected reverse for bright bg");
        assert!(!s.contains("38;"), "A3 must not emit color SGR: {s:?}");
    }

    #[test]
    fn test_a4_has_no_sgr_and_only_ascii() {
        let mut prev = CellBuffer::new(4, 1);
        prev.force_dirty();
        let mut next = CellBuffer::new(4, 1);
        next.set(0, 0, Cell { ch: '╔', fg: AnsiColor::TrueColor(56, 189, 248), bold: true, ..Default::default() });
        next.set(1, 0, Cell { ch: '═', fg: AnsiColor::TrueColor(56, 189, 248), ..Default::default() });
        next.set(2, 0, Cell { ch: '🚀', ..Default::default() });
        next.set(3, 0, Cell { ch: ' ', ..Default::default() });

        let bytes = diff_and_encode(&prev, &next, ArchaicLevel::A4);
        let s = String::from_utf8_lossy(&bytes);
        assert!(!s.contains("\x1b[0m") && !s.contains("\x1b[1m"), "A4 must emit no SGR sequences: {s:?}");
        assert!(s.contains("+->>"), "got {s:?}");
        assert!(bytes.iter().all(|&b| b == 0x1b || (0x20..=0x7e).contains(&b)));
    }
}
