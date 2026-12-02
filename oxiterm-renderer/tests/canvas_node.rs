//! 8.Draw: the `<canvas>` element. The session's pixel buffer (published by the page script's
//! `host:canvas@1`) is drawn as half blocks through the documented integer box-filter downsample;
//! archaic levels A3-A5 get one luminance character per cell.
use oxiterm_proto::dom::NodeTag;
use oxiterm_proto::style::{AnsiColor, ArchaicLevel, RenderMode, TerminalProfile};
use oxiterm_renderer::layout::engine::LayoutEngine;
use oxiterm_renderer::parser::THTMLParser;
use oxiterm_renderer::render::canvas::{CanvasFrame, CanvasFrames};
use oxiterm_renderer::render::renderer::Renderer;
use oxiterm_renderer::CellBuffer;

fn render(page: &str, profile: &TerminalProfile, cols: u16, rows: u16) -> CellBuffer {
    let mut doc = THTMLParser::parse_with_mode(page, RenderMode::Tui).unwrap();
    let mut engine = LayoutEngine::new();
    engine.set_viewport_rows(rows);
    let layout = engine.compute(&mut doc, cols, 0, None).unwrap();
    let mut buf = CellBuffer::new(cols, rows);
    Renderer::render_node(&doc, &layout, &mut buf, profile, None, None, 0);
    buf
}

/// Left half red, right half blue; top half bright, bottom dark: 8 x 8 pixels.
fn frame() -> CanvasFrame {
    let mut rgba = Vec::new();
    for y in 0..8u32 {
        for x in 0..8u32 {
            let base: [u8; 3] = if x < 4 { [255, 0, 0] } else { [0, 0, 255] };
            let k = if y < 4 { 1 } else { 0 };
            rgba.extend_from_slice(&[base[0] * k, base[1] * k, base[2] * k, 255]);
        }
    }
    CanvasFrame { w: 8, h: 8, rgba }
}

const PAGE: &str = r#"<screen style="width: 12; height: 6; flex-direction: column;"><canvas width="8" height="8" alt="x" style="width: 4; height: 2;" /></screen>"#;

fn at(buf: &CellBuffer, x: u16, y: u16) -> oxiterm_renderer::render::buffer::Cell {
    buf.cells[buf.flat_idx(x, y).unwrap()]
}

#[test]
fn canvas_is_an_img_with_the_reserved_src_and_defaults() {
    let doc = THTMLParser::parse(r#"<screen><canvas width="160" height="100" /><text>t</text></screen>"#).unwrap();
    let n = doc.arena.iter().map(|(_, n)| n).find(|n| n.tag == NodeTag::Img).unwrap();
    assert_eq!(n.attrs.src.as_deref(), Some("canvas:"));
    assert_eq!((n.attrs.px_width, n.attrs.px_height), (Some(160), Some(100)));
    // no TCSS size: one column per 4 px, rows at half that aspect
    assert_eq!((n.style.width, n.style.height), (Some(40.0), Some(13.0)));
    // an explicit closing tag works too
    assert!(THTMLParser::parse(r#"<screen><canvas width="8" height="8"></canvas></screen>"#).is_ok());
    // hostile sizes are clamped, never refused or huge
    let doc = THTMLParser::parse(r#"<screen><canvas width="99999999" height="0" /></screen>"#).unwrap();
    let n = doc.arena.iter().map(|(_, n)| n).find(|n| n.tag == NodeTag::Img).unwrap();
    assert!(n.style.width.unwrap() <= 64.0 && n.style.height.unwrap() >= 1.0);
}

#[test]
fn one_canvas_per_page_and_img_cannot_borrow_the_canvas() {
    let two = THTMLParser::parse(r#"<screen><canvas width="8" height="8" /><canvas width="8" height="8" /></screen>"#);
    assert!(two.is_err(), "two canvases: the page script has one");
    // `<img src="canvas:">` is refused like any img without a usable src (needs its own size)
    let doc = THTMLParser::parse(r#"<screen><img src="canvas:" alt="x" style="width: 4; height: 2;" /></screen>"#);
    // rejected instead of showing the session's canvas, and the message names the reserved scheme
    let err = format!("{:#}", doc.err().expect("refused"));
    assert!(err.contains("reserved src scheme"), "{err}");
    for other in [r#"<screen><video src="CANVAS:" style="width: 4; height: 2;" /></screen>"#, r#"<screen><text src="canvas:">x</text></screen>"#] {
        let err = format!("{:#}", THTMLParser::parse(other).err().expect("refused"));
        assert!(err.contains("reserved src scheme"), "{other}: {err}");
    }
}

#[test]
fn half_blocks_are_the_box_filtered_pixels() {
    CanvasFrames::get().set(7_101, frame());
    let p = TerminalProfile { playback_scope: 7_101, ..Default::default() };
    let buf = render(PAGE, &p, 12, 6);
    // 8x8 -> 4 cols x 4 rows of pixels: every pixel is a 2x2 block; the top cell row is the bright half
    let c = at(&buf, 0, 0);
    assert_eq!((c.ch, c.fg, c.bg), ('█', AnsiColor::TrueColor(255, 0, 0), AnsiColor::Reset));
    let c = at(&buf, 3, 0);
    assert_eq!((c.ch, c.fg), ('█', AnsiColor::TrueColor(0, 0, 255)));
    // second cell row covers pixel rows 4..8: the dark half, both halves black
    let c = at(&buf, 0, 1);
    assert_eq!((c.ch, c.fg), ('█', AnsiColor::TrueColor(0, 0, 0)));
}

#[test]
fn other_sessions_do_not_see_the_canvas_and_an_empty_scope_is_black() {
    CanvasFrames::get().set(7_102, frame());
    let p = TerminalProfile { playback_scope: 7_103, ..Default::default() };
    let buf = render(PAGE, &p, 12, 6);
    let c = at(&buf, 0, 0);
    assert_eq!(c.fg, AnsiColor::TrueColor(0, 0, 0), "scope 7103 published nothing: black, not scope 7102's picture");
    CanvasFrames::get().drop_scope(7_102);
}

#[test]
fn archaic_levels_show_the_text_fallback_not_a_picture() {
    CanvasFrames::get().set(7_104, frame());
    for level in [ArchaicLevel::A1, ArchaicLevel::A2, ArchaicLevel::A3, ArchaicLevel::A4, ArchaicLevel::A5] {
        let p = TerminalProfile { playback_scope: 7_104, archaic_level: level, ..Default::default() };
        let buf = render(PAGE, &p, 12, 6);
        let row: String = (0..4u16).map(|x| at(&buf, x, 0).ch).collect();
        assert_eq!(row, "[can", "{level:?}: the label, cut to the 4-cell box");
        assert!(buf.cells.iter().all(|c| !matches!(c.ch, '▀' | '▄' | '█')), "{level:?}: no picture");
    }
    // hostile alt text: only printable ASCII reaches the cells
    let hostile = format!(r#"<screen style="width: 40; height: 4;"><canvas width="8" height="8" alt="{}" style="width: 30; height: 2;" /></screen>"#, "\u{1b}[2J\u{202e}z");
    let p = TerminalProfile { playback_scope: 7_104, archaic_level: ArchaicLevel::A2, ..Default::default() };
    let buf = render(&hostile, &p, 40, 4);
    assert!(buf.cells.iter().all(|c| c.ch == ' ' || c.ch.is_ascii_graphic()), "only printable ASCII");
    CanvasFrames::get().drop_scope(7_104);
}
