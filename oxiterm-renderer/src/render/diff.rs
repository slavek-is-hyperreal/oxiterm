//! ANSI frame difference generator.
//!
//! Generates minimal screen diff commands by comparing a previous frame buffer with
//! a next frame buffer, optimizing bandwidth and cursor movement overheads.

use crate::render::buffer::CellBuffer;
use oxiterm_proto::style::AnsiColor;

/// Action commands outputted to draw screen updates.
#[derive(Debug, PartialEq, Clone)]
pub enum AnsiCommand {
    /// Moves the terminal cursor to coordinates (col, row).
    MoveCursor(u16, u16),
    /// Configures the terminal foreground and background colors.
    SetColor {
        /// Foreground text color.
        fg: AnsiColor,
        /// Background cell color.
        bg: AnsiColor,
    },
    /// Writes a single character to the screen at the current cursor position.
    WriteChar(char),
    /// Configures font modifiers (bold, underline, italic).
    SetModifiers {
        /// Enables bold weight font.
        bold: bool,
        /// Enables text underlining.
        underline: bool,
        /// Enables italic weight font.
        italic: bool,
    },
    /// Resets all color and font modifiers to terminal default states.
    Reset,
}

/// The one gate between cell text and the terminal: a C0 or C1 control character (`ESC`, `BEL`,
/// `CSI` U+009B, `OSC` U+009D, ... and `DEL`) inside a cell would start an escape sequence in the
/// user's terminal (clipboard writes, title or hyperlink spoofing), so it is written as a space.
/// Cell text can come from App Server patches, scripts and file names; every encoder that writes
/// a cell's character (here and in `archaic`) goes through this function.
#[inline]
pub fn terminal_safe_char(ch: char) -> char {
    if ch.is_control() {
        ' '
    } else {
        ch
    }
}

/// Computes differences between two cell buffers to produce drawing commands.
pub struct DiffEngine;

impl DiffEngine {
    /// Compares two cell buffers, generating a list of [`AnsiCommand`] instructions.
    ///
    /// Optimizes output commands by avoiding cursor moves when writing contiguous cells.
    pub fn diff(prev: &CellBuffer, next: &CellBuffer) -> Vec<AnsiCommand> {
        let mut commands = Vec::new();
        
        let mut cur_fg = AnsiColor::Reset;
        let mut cur_bg = AnsiColor::Reset;
        let mut cur_bold = false;
        let mut cur_underline = false;
        let mut cur_italic = false;
        let mut cur_x: Option<u16> = None;
        let mut cur_y: Option<u16> = None;
        let mut forced: Vec<bool> = Vec::new();

        for y in 0..next.height {
            // Columns a wide glyph of the previous frame covered with its right half. A client that
            // paints a glyph as one image (the web canvas) keeps that half until the cell is painted
            // again, so when the glyph's own cell changes, its continuation cells are rewritten even
            // if the new cell there equals the old one (a styled space either way).
            forced.clear();
            forced.resize(next.width as usize, false);
            if prev.width == next.width && prev.height == next.height {
                let mut px = 0u16;
                while px < next.width {
                    let pidx = y as usize * next.width as usize + px as usize;
                    let pw = crate::render::unicode::UnicodeWidthCache::get().width(prev.cells[pidx].ch) as u16;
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
            let mut x = 0;
            while x < next.width {
                let idx = y as usize * next.width as usize + x as usize;
                let next_cell = &next.cells[idx];
                
                let char_w = crate::render::unicode::UnicodeWidthCache::get().width(next_cell.ch) as u16;
                let char_w = if char_w == 0 { 1 } else { char_w };

                if next_cell.skip {
                    cur_x = None;
                    cur_y = None;
                    x += char_w;
                    continue;
                }

                let prev_cell = prev.cells.get(idx);
                if Some(next_cell) != prev_cell || forced[x as usize] {
                    if cur_x != Some(x) || cur_y != Some(y) {
                        commands.push(AnsiCommand::MoveCursor(x, y));
                        cur_y = Some(y);
                    }

                    if next_cell.fg != cur_fg || next_cell.bg != cur_bg {
                        commands.push(AnsiCommand::SetColor { fg: next_cell.fg, bg: next_cell.bg });
                        cur_fg = next_cell.fg;
                        cur_bg = next_cell.bg;
                    }

                    if next_cell.bold != cur_bold || next_cell.underline != cur_underline || next_cell.italic != cur_italic {
                        commands.push(AnsiCommand::SetModifiers {
                            bold: next_cell.bold,
                            underline: next_cell.underline,
                            italic: next_cell.italic,
                        });
                        cur_bold = next_cell.bold;
                        cur_underline = next_cell.underline;
                        cur_italic = next_cell.italic;
                    }

                    commands.push(AnsiCommand::WriteChar(next_cell.ch));

                    cur_x = Some(x + char_w);
                    // East-Asian *Ambiguous*-width glyphs (e.g. — ← → ×) advance 1 column
                    // in our model but may render 2 on the client terminal. Force the next
                    // cell to emit an absolute cursor move so that desync cannot accumulate
                    // and shift the rest of the row — which would push a right-aligned
                    // clickable label (e.g. "< Back") off its hit box. The next cell then
                    // overwrites any overflow from the wide glyph, keeping the grid aligned.
                    if crate::render::unicode::is_ambiguous_width(next_cell.ch) {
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
        
        commands
    }

    /// Serializes drawing commands into standard ANSI escape code bytes.
    pub fn encode_ansi(commands: &[AnsiCommand]) -> Vec<u8> {
        let mut buf = Vec::new();
        let mut last_fg = AnsiColor::Reset;
        let mut last_bg = AnsiColor::Reset;

        for cmd in commands {
            match cmd {
                AnsiCommand::MoveCursor(x, y) => {
                    buf.extend_from_slice(format!("\x1b[{};{}H", y + 1, x + 1).as_bytes());
                }
                AnsiCommand::SetColor { fg, bg } => {
                    if *fg != last_fg {
                        buf.extend_from_slice(Self::encode_color(*fg, true).as_bytes());
                        last_fg = *fg;
                    }
                    if *bg != last_bg {
                        buf.extend_from_slice(Self::encode_color(*bg, false).as_bytes());
                        last_bg = *bg;
                    }
                }
                AnsiCommand::WriteChar(ch) => {
                    let mut b = [0; 4];
                    buf.extend_from_slice(terminal_safe_char(*ch).encode_utf8(&mut b).as_bytes());
                }
                AnsiCommand::SetModifiers { bold, underline, italic } => {
                    buf.extend_from_slice(b"\x1b[0m");
                    buf.extend_from_slice(Self::encode_color(last_fg, true).as_bytes());
                    buf.extend_from_slice(Self::encode_color(last_bg, false).as_bytes());
                    
                    if *bold { buf.extend_from_slice(b"\x1b[1m"); }
                    if *underline { buf.extend_from_slice(b"\x1b[4m"); }
                    if *italic { buf.extend_from_slice(b"\x1b[3m"); }
                }
                AnsiCommand::Reset => {
                    buf.extend_from_slice(b"\x1b[0m");
                    last_fg = AnsiColor::Reset;
                    last_bg = AnsiColor::Reset;
                }
            }
        }
        
        buf
    }

    /// Diffs `prev` and `next` and encodes terminal bytes tailored to `level` (`A0`..`A5`).
    ///
    /// At [`oxiterm_proto::style::ArchaicLevel::A0`], this produces bytes identical to
    /// `Self::encode_ansi(&Self::diff(prev, next))`.
    pub fn encode_frame_for(
        prev: &CellBuffer,
        next: &CellBuffer,
        level: oxiterm_proto::style::ArchaicLevel,
    ) -> Vec<u8> {
        crate::render::archaic::diff_and_encode(prev, next, level)
    }

    fn encode_color(color: AnsiColor, is_fg: bool) -> String {
        let prefix = if is_fg { "38" } else { "48" };
        match color {
            AnsiColor::TrueColor(r, g, b) => format!("\x1b[{prefix};2;{r};{g};{b}m"),
            AnsiColor::Color256(n) => format!("\x1b[{prefix};5;{n}m"),
            AnsiColor::Reset => if is_fg { "\x1b[39m".to_string() } else { "\x1b[49m".to_string() },
        }
    }

    /// Serializes drawing commands into a custom compact binary protocol stream.
    pub fn encode_binary(commands: &[AnsiCommand]) -> Vec<u8> {
        let mut buf = Vec::new();
        for cmd in commands {
            match cmd {
                AnsiCommand::MoveCursor(x, y) => {
                    buf.push(0x01);
                    buf.extend_from_slice(&x.to_le_bytes());
                    buf.extend_from_slice(&y.to_le_bytes());
                }
                AnsiCommand::SetColor { fg, bg } => {
                    buf.push(0x02);
                    match fg {
                        AnsiColor::Reset => {
                            buf.push(0);
                        }
                        AnsiColor::TrueColor(r, g, b) => {
                            buf.push(1);
                            buf.push(*r);
                            buf.push(*g);
                            buf.push(*b);
                        }
                        AnsiColor::Color256(idx) => {
                            buf.push(2);
                            buf.push(*idx);
                        }
                    }
                    match bg {
                        AnsiColor::Reset => {
                            buf.push(0);
                        }
                        AnsiColor::TrueColor(r, g, b) => {
                            buf.push(1);
                            buf.push(*r);
                            buf.push(*g);
                            buf.push(*b);
                        }
                        AnsiColor::Color256(idx) => {
                            buf.push(2);
                            buf.push(*idx);
                        }
                    }
                }
                AnsiCommand::WriteChar(ch) => {
                    buf.push(0x03);
                    buf.extend_from_slice(&(*ch as u32).to_le_bytes());
                    let width = crate::render::unicode::UnicodeWidthCache::get().width(*ch);
                    buf.push(if width == 0 { 1 } else { width });
                }
                AnsiCommand::SetModifiers { bold, underline, italic } => {
                    buf.push(0x04);
                    let mut flags = 0u8;
                    if *bold { flags |= 1; }
                    if *underline { flags |= 2; }
                    if *italic { flags |= 4; }
                    buf.push(flags);
                }
                AnsiCommand::Reset => {
                    buf.push(0x05);
                }
            }
        }
        buf
    }

    /// Deserializes a custom binary protocol stream back into [`AnsiCommand`] instructions.
    ///
    /// # Errors
    ///
    /// Returns a descriptive error message string if the binary stream is malformed or truncated.
    pub fn decode_binary(bytes: &[u8]) -> Result<Vec<AnsiCommand>, &'static str> {
        let mut commands = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            let tag = bytes[i];
            i += 1;
            match tag {
                0x01 => {
                    if i + 4 > bytes.len() { return Err("Truncated MoveCursor"); }
                    let x = u16::from_le_bytes([bytes[i], bytes[i+1]]);
                    let y = u16::from_le_bytes([bytes[i+2], bytes[i+3]]);
                    i += 4;
                    commands.push(AnsiCommand::MoveCursor(x, y));
                }
                0x02 => {
                    if i >= bytes.len() { return Err("Truncated SetColor fg type"); }
                    let fg_type = bytes[i];
                    i += 1;
                    let fg = match fg_type {
                        0 => AnsiColor::Reset,
                        1 => {
                            if i + 3 > bytes.len() { return Err("Truncated TrueColor fg"); }
                            let r = bytes[i];
                            let g = bytes[i+1];
                            let b = bytes[i+2];
                            i += 3;
                            AnsiColor::TrueColor(r, g, b)
                        }
                        2 => {
                            if i >= bytes.len() { return Err("Truncated Color256 fg"); }
                            let idx = bytes[i];
                            i += 1;
                            AnsiColor::Color256(idx)
                        }
                        _ => return Err("Invalid fg type"),
                    };

                    if i >= bytes.len() { return Err("Truncated SetColor bg type"); }
                    let bg_type = bytes[i];
                    i += 1;
                    let bg = match bg_type {
                        0 => AnsiColor::Reset,
                        1 => {
                            if i + 3 > bytes.len() { return Err("Truncated TrueColor bg"); }
                            let r = bytes[i];
                            let g = bytes[i+1];
                            let b = bytes[i+2];
                            i += 3;
                            AnsiColor::TrueColor(r, g, b)
                        }
                        2 => {
                            if i >= bytes.len() { return Err("Truncated Color256 bg"); }
                            let idx = bytes[i];
                            i += 1;
                            AnsiColor::Color256(idx)
                        }
                        _ => return Err("Invalid bg type"),
                    };

                    commands.push(AnsiCommand::SetColor { fg, bg });
                }
                0x03 => {
                    if i + 5 > bytes.len() { return Err("Truncated WriteChar"); }
                    let val = u32::from_le_bytes([bytes[i], bytes[i+1], bytes[i+2], bytes[i+3]]);
                    i += 4;
                    let _width = bytes[i];
                    i += 1;
                    let ch = char::from_u32(val).ok_or("Invalid char value")?;
                    commands.push(AnsiCommand::WriteChar(ch));
                }
                0x04 => {
                    if i >= bytes.len() { return Err("Truncated SetModifiers"); }
                    let flags = bytes[i];
                    i += 1;
                    let bold = (flags & 1) != 0;
                    let underline = (flags & 2) != 0;
                    let italic = (flags & 4) != 0;
                    commands.push(AnsiCommand::SetModifiers { bold, underline, italic });
                }
                0x05 => {
                    commands.push(AnsiCommand::Reset);
                }
                _ => return Err("Invalid tag"),
            }
        }
        Ok(commands)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::buffer::CellBuffer;
    use oxiterm_proto::style::AnsiColor;

    fn assert_no_escape_from_cells(out: &[u8]) {
        // The only ESC bytes allowed are the encoder's own cursor and SGR sequences (`ESC [`
        // followed by digits/`;` and a final `H` or `m`).
        let mut i = 0;
        while i < out.len() {
            if out[i] == 0x1b {
                assert_eq!(out.get(i + 1), Some(&b'['), "non-CSI escape at {i}: {out:?}");
                let mut j = i + 2;
                while j < out.len() && (out[j].is_ascii_digit() || out[j] == b';') {
                    j += 1;
                }
                assert!(matches!(out.get(j), Some(b'H') | Some(b'm')), "foreign CSI at {i}: {out:?}");
                i = j;
            }
            assert_ne!(out[i], 0x07, "BEL reached the terminal");
            i += 1;
        }
        assert!(!out.windows(2).any(|w| w[0] == 0xC2 && (0x80..=0x9F).contains(&w[1])), "C1 control reached the terminal");
    }

    /// Security review 2026-12-04 (NEON-05): control characters in cells (from App Server
    /// patches, scripts or file names) never reach the terminal as escape sequences.
    #[test]
    fn encode_ansi_never_emits_control_characters_from_cells() {
        let prev = CellBuffer::new(40, 1);
        let mut next = CellBuffer::new(40, 1);
        let evil = "\x1b]52;c;SGVsbG8=\x07\u{9b}2J\u{9d}0;t\u{9c}\x1bP\x7f\0";
        for (i, ch) in evil.chars().enumerate() {
            next.cells[i].ch = ch;
        }
        let out = DiffEngine::encode_ansi(&DiffEngine::diff(&prev, &next));
        assert_no_escape_from_cells(&out);
        assert!(String::from_utf8_lossy(&out).contains("]52;c;SGVsbG8="), "printable text is kept");
        assert_eq!(terminal_safe_char('\u{1b}'), ' ');
        assert_eq!(terminal_safe_char('\u{9b}'), ' ');
        assert_eq!(terminal_safe_char('é'), 'é');
        assert_eq!(terminal_safe_char('🚀'), '🚀');
    }

    #[test]
    fn test_diff_empty() {
        let prev = CellBuffer::new(10, 10);
        let next = CellBuffer::new(10, 10);
        let cmds = DiffEngine::diff(&prev, &next);
        assert!(cmds.is_empty());
    }

    #[test]
    fn test_diff_simple_write() {
        let prev = CellBuffer::new(10, 1);
        let mut next = CellBuffer::new(10, 1);
        next.cells[0].ch = 'H';
        let cmds = DiffEngine::diff(&prev, &next);
        assert_eq!(cmds.len(), 2);
        assert!(matches!(cmds[0], AnsiCommand::MoveCursor(0, 0)));
        assert!(matches!(cmds[1], AnsiCommand::WriteChar('H')));
    }

    #[test]
    fn test_diff_style_change() {
        let prev = CellBuffer::new(10, 1);
        let mut next = CellBuffer::new(10, 1);
        next.cells[0].ch = 'X';
        next.cells[0].fg = AnsiColor::Color256(1);
        let cmds = DiffEngine::diff(&prev, &next);
        assert_eq!(cmds.len(), 3);
        assert!(matches!(cmds[1], AnsiCommand::SetColor { .. }));
    }

    #[test]
    fn test_diff_wide_character() {
        let prev = CellBuffer::new(10, 1);
        let mut next = CellBuffer::new(10, 1);
        next.cells[0].ch = '🚀';
        next.cells[2].ch = 'A';
        
        let cmds = DiffEngine::diff(&prev, &next);
        
        assert_eq!(cmds.len(), 3);
        assert!(matches!(cmds[0], AnsiCommand::MoveCursor(0, 0)));
        assert!(matches!(cmds[1], AnsiCommand::WriteChar('🚀')));
        assert!(matches!(cmds[2], AnsiCommand::WriteChar('A')));
    }

    #[test]
    fn test_diff_reanchors_after_ambiguous_width() {
        // An ambiguous-width glyph (— may render 1 or 2 cells) must force an absolute
        // cursor move before the next cell, so terminal-side desync can't shift the row.
        let prev = CellBuffer::new(10, 1);
        let mut next = CellBuffer::new(10, 1);
        next.cells[0].ch = '—'; // U+2014, East-Asian Ambiguous
        next.cells[1].ch = 'B';
        let cmds = DiffEngine::diff(&prev, &next);
        assert!(matches!(cmds[0], AnsiCommand::MoveCursor(0, 0)));
        assert!(matches!(cmds[1], AnsiCommand::WriteChar('—')));
        assert!(
            matches!(cmds[2], AnsiCommand::MoveCursor(1, 0)),
            "must re-anchor after ambiguous glyph, got {:?}",
            cmds[2]
        );
        assert!(matches!(cmds[3], AnsiCommand::WriteChar('B')));
    }

    #[test]
    fn test_binary_serialization() {
        let original = vec![
            AnsiCommand::MoveCursor(10, 20),
            AnsiCommand::SetColor {
                fg: AnsiColor::TrueColor(1, 2, 3),
                bg: AnsiColor::Color256(42),
            },
            AnsiCommand::WriteChar('X'),
            AnsiCommand::SetModifiers {
                bold: true,
                underline: false,
                italic: true,
            },
            AnsiCommand::Reset,
        ];

        let encoded = DiffEngine::encode_binary(&original);
        let decoded = DiffEngine::decode_binary(&encoded).expect("Decoding failed");
        assert_eq!(original, decoded);
    }

    /// Bug 5 (phone fixes): a box with a wide glyph moved 1-3 cells per frame leaves no stale half
    /// glyph behind. The model paints like the web canvas: a wide glyph is one image over two cells,
    /// a narrow write replaces only its own cell.
    #[test]
    fn test_wide_glyph_moves_leave_no_stale_cells() {
        use crate::render::buffer::Cell;
        use std::collections::HashMap;
        type Model = HashMap<(u16, u16), (char, u8)>;
        fn paint(model: &mut Model, cmds: &[AnsiCommand]) {
            let (mut cx, mut cy) = (0u16, 0u16);
            for c in cmds {
                match c {
                    AnsiCommand::MoveCursor(x, y) => { cx = *x; cy = *y; }
                    AnsiCommand::WriteChar(ch) => {
                        let w = crate::render::unicode::UnicodeWidthCache::get().width(*ch).max(1) as u16;
                        if w == 1 { model.insert((cx, cy), (*ch, 0)); }
                        else { for k in 0..w { model.insert((cx + k, cy), (*ch, 1 + k as u8)); } }
                        cx += w;
                    }
                    _ => {}
                }
            }
        }
        let frame = |x0: u16, w: u16, h: u16| {
            let mut b = CellBuffer::new(w, h);
            let blue = AnsiColor::Color256(18);
            for x in x0..x0 + 8 { b.set(x, 1, Cell { bg: blue, ..Default::default() }); }
            b.set(x0 + 1, 1, Cell { ch: '\u{1FA9F}', bg: blue, ..Default::default() });
            b.set(x0 + 2, 1, Cell { ch: ' ', bg: blue, ..Default::default() });
            b.set(x0 + 3, 1, Cell { ch: 'O', bg: blue, ..Default::default() });
            b
        };
        let (w, h) = (24u16, 3u16);
        let mut dirty = CellBuffer::new(w, h);
        dirty.force_dirty();
        let (mut x0, mut seed) = (6u16, 12345u32);
        let mut prev = frame(x0, w, h);
        let mut model = Model::new();
        paint(&mut model, &DiffEngine::diff(&dirty, &prev));
        for step in 0..200 {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            let d = 1 + (seed >> 16) % 3;
            let left = (seed >> 20) % 2 == 0;
            x0 = if left { x0.saturating_sub(d as u16).max(1) } else { (x0 + d as u16).min(w - 10) };
            let next = frame(x0, w, h);
            paint(&mut model, &DiffEngine::diff(&prev, &next));
            let mut ideal = Model::new();
            paint(&mut ideal, &DiffEngine::diff(&dirty, &next));
            assert_eq!(model, ideal, "step {step}: stale cells after moving the box to x={x0}");
            prev = next;
        }
    }
}
