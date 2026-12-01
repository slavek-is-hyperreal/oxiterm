//! Stage U.Archaic: golden cell snapshots for `A1`..`A4`, wire-format invariants,
//! and `A0` byte-identity verification against the existing TUI baselines.
#![allow(clippy::pedantic)]

use std::fmt::Write as _;
use std::path::Path;

use oxiterm_proto::style::{AnsiColor, ArchaicLevel, TerminalProfile};
use oxiterm_renderer::layout::engine::LayoutEngine;
use oxiterm_renderer::parser::THTMLParser;
use oxiterm_renderer::render::archaic::downgrade_buffer;
use oxiterm_renderer::render::buffer::Cell;
use oxiterm_renderer::render::renderer::Renderer;
use oxiterm_renderer::{CellBuffer, DiffEngine};

const ARCHAIC_LEVELS: &[ArchaicLevel] = &[
    ArchaicLevel::A1,
    ArchaicLevel::A2,
    ArchaicLevel::A3,
    ArchaicLevel::A4,
];

const PAGES: &[(&str, &str)] = &[
    ("index.thtml", "index"),
    ("features.thtml", "features"),
    ("demos/showcase.thtml", "demos__showcase"),
    ("demos/diagram.thtml", "demos__diagram"),
    ("demos/rive.thtml", "demos__rive"),
];

fn color(c: AnsiColor) -> String {
    match c {
        AnsiColor::TrueColor(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        AnsiColor::Color256(i) => format!("c{i}"),
        AnsiColor::Reset => "reset".to_string(),
    }
}

fn style_key(cell: &Cell) -> String {
    let mut s = format!("fg={} bg={}", color(cell.fg), color(cell.bg));
    if cell.bold {
        s.push_str(" bold");
    }
    if cell.underline {
        s.push_str(" underline");
    }
    if cell.italic {
        s.push_str(" italic");
    }
    if cell.reverse {
        s.push_str(" reverse");
    }
    if cell.blink {
        s.push_str(" blink");
    }
    s
}

fn snapshot(buf: &CellBuffer) -> String {
    let mut out = String::new();
    let w = buf.width as usize;
    writeln!(out, "size {}x{}", buf.width, buf.height).unwrap();
    writeln!(out, "== glyphs").unwrap();
    for y in 0..buf.height as usize {
        let row = &buf.cells[y * w..(y + 1) * w];
        let line: String = row.iter().filter(|c| !c.skip).map(|c| c.ch).collect();
        writeln!(out, "|{}|", line.trim_end()).unwrap();
    }
    writeln!(out, "== skip").unwrap();
    for y in 0..buf.height as usize {
        let row = &buf.cells[y * w..(y + 1) * w];
        let skips: Vec<String> = row
            .iter()
            .enumerate()
            .filter(|(_, c)| c.skip)
            .map(|(x, _)| x.to_string())
            .collect();
        if !skips.is_empty() {
            writeln!(out, "{y}: {}", skips.join(",")).unwrap();
        }
    }
    writeln!(out, "== styles").unwrap();
    for y in 0..buf.height as usize {
        let row = &buf.cells[y * w..(y + 1) * w];
        let mut runs = Vec::new();
        let mut start = 0;
        while start < w {
            let key = style_key(&row[start]);
            let mut end = start + 1;
            while end < w && style_key(&row[end]) == key {
                end += 1;
            }
            runs.push(format!("{start}-{} {key}", end - 1));
            start = end;
        }
        writeln!(out, "{y}: {}", runs.join(" | ")).unwrap();
    }
    writeln!(out, "== graphics {}", buf.graphics.len()).unwrap();
    out
}

fn render_buffer(page_rel: &str, profile: &TerminalProfile, width: u16, height: u16) -> CellBuffer {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let examples = root.join("../examples").canonicalize().unwrap();
    let path = examples.join(page_rel);
    let content = std::fs::read_to_string(&path).unwrap();
    let mut doc = THTMLParser::parse(&content).unwrap();
    let mut engine = LayoutEngine::new();
    engine.set_viewport_rows(height);
    engine.set_static_draggable(!profile.archaic_level.allows_mouse());
    let layout = engine.compute(&mut doc, width, 0, None).unwrap();
    let mut buf = CellBuffer::new(width, height);
    Renderer::render_node(&doc, &layout, &mut buf, profile, path.parent(), Some(&examples), 0);
    downgrade_buffer(&buf, profile.archaic_level)
}

#[test]
fn a0_output_is_byte_identical_to_existing_baseline() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let golden_dir = root.join("tests/golden");

    for &(page_rel, stem) in PAGES {
        let profile = TerminalProfile {
            is_web: true,
            ..Default::default()
        };
        assert_eq!(profile.archaic_level, ArchaicLevel::A0);
        let buf = render_buffer(page_rel, &profile, 80, 24);
        let actual = snapshot(&buf);
        let expected_path = golden_dir.join(format!("{stem}@80x24.txt"));
        let expected = std::fs::read_to_string(&expected_path).unwrap();
        assert_eq!(
            actual, expected,
            "A0 snapshot for {page_rel} diverged from existing baseline"
        );

        let mut dirty = CellBuffer::new(80, 24);
        dirty.force_dirty();
        let a0_bytes = DiffEngine::encode_frame_for(&dirty, &buf, ArchaicLevel::A0);
        let legacy_bytes = DiffEngine::encode_ansi(&DiffEngine::diff(&dirty, &buf));
        assert_eq!(
            a0_bytes, legacy_bytes,
            "A0 wire bytes for {page_rel} diverged from legacy DiffEngine output"
        );
    }
}

#[test]
fn archaic_golden_renders_match_a1_through_a4() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let archaic_dir = root.join("tests/golden_archaic");
    let mut failures = Vec::new();

    for &(page_rel, stem) in PAGES {
        for &level in ARCHAIC_LEVELS {
            let mut profile = TerminalProfile::default();
            profile.apply_archaic_level(level);
            let buf = render_buffer(page_rel, &profile, 80, 24);
            let actual = snapshot(&buf);
            let name = format!("{stem}@{}.txt", level.as_str());
            let path = archaic_dir.join(&name);

            if std::env::var_os("OXI_BLESS").is_some() {
                std::fs::write(&path, &actual).unwrap();
                continue;
            }
            match std::fs::read_to_string(&path) {
                Ok(expected) if expected == actual => {}
                Ok(expected) => {
                    let line = expected
                        .lines()
                        .zip(actual.lines())
                        .position(|(a, b)| a != b)
                        .map(|i| i + 1)
                        .unwrap_or_else(|| expected.lines().count().min(actual.lines().count()) + 1);
                    failures.push(format!("{name}: differs at line {line}"));
                }
                Err(_) => failures.push(format!("{name}: missing file at {}", path.display())),
            }
        }
    }

    assert!(
        failures.is_empty(),
        "{} archaic golden check(s) failed:\n  {}",
        failures.len(),
        failures.join("\n  ")
    );
}

fn has_sgr(bytes: &[u8]) -> bool {
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == 0x1b && bytes[i + 1] == b'[' {
            let mut j = i + 2;
            while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b';') {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'm' {
                return true;
            }
        }
        i += 1;
    }
    false
}

#[test]
fn archaic_wire_invariants_across_levels() {
    for &(page_rel, _) in PAGES {
        let mut dirty = CellBuffer::new(80, 24);
        dirty.force_dirty();

        for &level in ARCHAIC_LEVELS {
            let mut profile = TerminalProfile::default();
            profile.apply_archaic_level(level);
            let buf = render_buffer(page_rel, &profile, 80, 24);
            assert!(buf.graphics.is_empty(), "{page_rel}@{level}: graphics must be empty");

            let bytes = DiffEngine::encode_frame_for(&dirty, &buf, level);
            let s = String::from_utf8_lossy(&bytes);

            match level {
                ArchaicLevel::A1 => {
                    assert!(!s.contains("38;2;") && !s.contains("48;2;"), "{page_rel}@A1 emitted TrueColor");
                }
                ArchaicLevel::A2 => {
                    assert!(!s.contains("38;2;") && !s.contains("48;2;"), "{page_rel}@A2 emitted TrueColor");
                    assert!(!s.contains("38;5;") && !s.contains("48;5;"), "{page_rel}@A2 emitted 256-color");
                    assert!(!s.contains("\x1b[3m"), "{page_rel}@A2 emitted italic");
                }
                ArchaicLevel::A3 => {
                    assert!(!s.contains("38;") && !s.contains("48;"), "{page_rel}@A3 emitted color SGR");
                    assert!(bytes.iter().all(|&b| b == 0x1b || (0x20..=0x7e).contains(&b)), "{page_rel}@A3 emitted non-7bit byte");
                    assert_eq!(s.matches("\x1b(0").count(), s.matches("\x1b(B").count(), "{page_rel}@A3 unbalanced ESC(0/ESC(B");
                }
                ArchaicLevel::A4 | ArchaicLevel::A5 => {
                    assert!(!has_sgr(&bytes), "{page_rel}@A4 emitted SGR attribute: {s:?}");
                    assert!(!s.contains("\x1b(0"), "{page_rel}@A4 emitted DEC graphics");
                    assert!(bytes.iter().all(|&b| b == 0x1b || (0x20..=0x7e).contains(&b)), "{page_rel}@A4 emitted non-7bit byte");
                }
                ArchaicLevel::A0 => {}
            }
        }
    }
}

#[cfg(feature = "native-media")]
#[test]
fn archaic_images_quantize_and_use_luminance_ramp() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let examples = root.join("../examples").canonicalize().unwrap();
    let page = r#"<screen style="width: 24; height: 12; flex-direction: column;"><img src="assets/logo.jpg" alt="logo" style="width: 20; height: 10;" /></screen>"#;
    let mut doc = THTMLParser::parse(page).unwrap();
    let mut engine = LayoutEngine::new();
    engine.set_viewport_rows(12);
    let layout = engine.compute(&mut doc, 24, 0, None).unwrap();

    for level in ARCHAIC_LEVELS {
        let mut profile = TerminalProfile::default();
        profile.apply_archaic_level(*level);
        let mut buf = CellBuffer::new(24, 12);
        Renderer::render_node(&doc, &layout, &mut buf, &profile, Some(&examples), Some(&examples), 0);
        let buf = downgrade_buffer(&buf, *level);
        assert!(buf.graphics.is_empty());

        match level {
            ArchaicLevel::A1 => {
                assert!(buf.cells.iter().any(|c| matches!(c.ch, '▀' | '▄' | '█')));
                assert!(buf.cells.iter().all(|c| !matches!(c.fg, AnsiColor::TrueColor(..)) && !matches!(c.bg, AnsiColor::TrueColor(..))));
            }
            ArchaicLevel::A2 => {
                assert!(buf.cells.iter().any(|c| matches!(c.ch, '▀' | '▄' | '█')));
                assert!(buf.cells.iter().all(|c| matches!(c.fg, AnsiColor::Reset | AnsiColor::Color256(0..=15))));
            }
            ArchaicLevel::A3 | ArchaicLevel::A4 | ArchaicLevel::A5 => {
                assert!(!buf.cells.iter().any(|c| matches!(c.ch, '▀' | '▄' | '█')));
                assert!(buf.cells.iter().any(|c| b".:-=+*#%@".contains(&(c.ch as u8))));
            }
            ArchaicLevel::A0 => {}
        }
    }
}
