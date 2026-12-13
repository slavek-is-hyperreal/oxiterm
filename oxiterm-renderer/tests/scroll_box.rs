//! Stage U.Scroll: `overflow-y: scroll` boxes, `scroll-anchor: end`, clipping and the display
//! list, in whole-cell (TUI) and fractional (GUI) mode.
//!
//! The cell snapshots of a scroll box at the top, in the middle and at the bottom are goldens in
//! `tests/golden_scroll/`. To accept an intentional change:
//!
//! ```text
//! OXI_BLESS=1 cargo test -p oxiterm-renderer --test scroll_box
//! git diff oxiterm-renderer/tests/golden_scroll/
//! ```
#![allow(clippy::pedantic)]

use std::path::Path;

use oxiterm_proto::dom::NodeId;
use oxiterm_proto::style::{RenderMode, TerminalProfile};
use oxiterm_renderer::layout::engine::LayoutEngine;
use oxiterm_renderer::parser::THTMLParser;
use oxiterm_renderer::render::cell_sink::CellSink;
use oxiterm_renderer::render::display_list::DisplayItem;
use oxiterm_renderer::render::renderer::Renderer;
use oxiterm_renderer::{CellBuffer, LayoutResult, THTMLDocument};

const W: u16 = 40;
const H: u16 = 14;

fn page(lines: usize, extra_box_style: &str) -> String {
    let mut msgs = String::new();
    for i in 1..=lines {
        msgs.push_str(&format!("<text style=\"fg: #e2e8f0;\">msg {i:02}</text>\n"));
    }
    format!(
        r#"<box style="width: {W}; height: {H}; flex-direction: column; bg: #101820;">
<text style="fg: #4ade80;">Header</text>
<box style="height: 8; border-style: single; overflow-y: scroll; flex-direction: column; {extra_box_style}">
{msgs}</box>
<text style="fg: #38bdf8;">Footer</text>
</box>"#
    )
}

struct Fixture {
    doc: THTMLDocument,
    engine: LayoutEngine,
    sb: NodeId,
    mode: RenderMode,
}

impl Fixture {
    fn new(lines: usize, extra: &str, mode: RenderMode) -> Self {
        let mut doc = match mode {
            RenderMode::Tui => THTMLParser::parse(&page(lines, extra)).unwrap(),
            RenderMode::Gui => THTMLParser::parse_with_mode(&page(lines, extra), mode).unwrap(),
        };
        let mut engine = LayoutEngine::with_mode(mode);
        engine.set_viewport_rows(H);
        engine.compute(&mut doc, W, 0, None).unwrap();
        let sb = doc
            .arena
            .iter()
            .find(|(_, n)| n.style.overflow_y.clips())
            .map(|(id, _)| id)
            .expect("a scroll box");
        Fixture { doc, engine, sb, mode }
    }

    fn layout(&mut self) -> LayoutResult {
        self.engine.compute(&mut self.doc, W, 0, None).unwrap()
    }

    fn text_id(&self, text: &str) -> Option<NodeId> {
        self.doc.arena.iter().find(|(_, n)| n.text.as_deref() == Some(text)).map(|(id, _)| id)
    }

    fn render(&mut self) -> CellBuffer {
        let layout = self.layout();
        let mut buf = CellBuffer::new(W, H);
        let profile = TerminalProfile { is_web: true, ..Default::default() };
        Renderer::render_frame_mode(&self.doc, &layout, &mut buf, &profile, None, None, 0, self.mode);
        buf
    }
}

fn rows(buf: &CellBuffer) -> Vec<String> {
    (0..buf.height as usize)
        .map(|y| buf.cells[y * buf.width as usize..(y + 1) * buf.width as usize].iter().filter(|c| !c.skip).map(|c| c.ch).collect::<String>().trim_end().to_string())
        .collect()
}

fn snapshot(buf: &CellBuffer) -> String {
    let mut s = String::new();
    for r in rows(buf) {
        s.push('|');
        s.push_str(&r);
        s.push_str("|\n");
    }
    // The scrollbar column (inside the right border): T = track, H = thumb, . = other.
    s.push_str("bar: ");
    for y in 0..buf.height as usize {
        let c = &buf.cells[y * buf.width as usize + usize::from(W) - 2];
        s.push(match c.bg {
            oxiterm_proto::style::AnsiColor::Color256(236) => 'T',
            oxiterm_proto::style::AnsiColor::Color256(245) => 'H',
            _ => '.',
        });
    }
    s.push('\n');
    s
}

fn check_golden(name: &str, actual: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden_scroll");
    let path = dir.join(name);
    if std::env::var_os("OXI_BLESS").is_some() {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing golden {name}; run with OXI_BLESS=1"));
    assert_eq!(expected, actual, "golden {name} differs");
}

#[test]
fn layout_keeps_the_box_height_and_the_natural_content_height() {
    let mut f = Fixture::new(30, "", RenderMode::Tui);
    let layout = f.layout();
    let r = layout.nodes[&f.sb];
    assert_eq!(r.height, 8.0, "the box keeps its own height");
    let info = layout.scroll_boxes.iter().find(|b| b.node == f.sb).unwrap();
    assert_eq!(info.content_h, 30.0, "30 one-row messages");
    assert_eq!(info.viewport.height, 6.0, "inside the border");
    assert_eq!(info.viewport.width, 37.0, "the scrollbar takes the last column inside the border");
    assert_eq!(info.max, 24);
    assert!(info.bar_visible);
    // The page does not grow with the hidden content.
    assert_eq!(layout.total_height, f32::from(H));
}

#[test]
fn goldens_top_middle_bottom() {
    let mut f = Fixture::new(30, "scroll-anchor: end;", RenderMode::Tui);
    // scroll-anchor: end starts at the bottom.
    let bottom = f.render();
    assert!(rows(&bottom).iter().any(|r| r.contains("msg 30")));
    check_golden("tui_bottom.txt", &snapshot(&bottom));
    f.engine.scroll_box_to(f.sb, 0);
    check_golden("tui_top.txt", &snapshot(&f.render()));
    f.engine.scroll_box_to(f.sb, 10);
    check_golden("tui_middle.txt", &snapshot(&f.render()));
}

#[test]
fn clipped_content_is_not_painted_or_hit() {
    let mut f = Fixture::new(30, "", RenderMode::Tui);
    let buf = f.render();
    let r = rows(&buf);
    assert!(r[0].starts_with("Header"));
    assert!(r[2].contains("msg 01") && r[7].contains("msg 06"), "{r:?}");
    assert!(!r.iter().any(|l| l.contains("msg 07")), "content below the box edge must not paint");
    assert!(r[9].starts_with("Footer"), "the footer is below the box, not overwritten: {r:?}");
    let layout = f.layout();
    // msg 07 is wholly clipped: no rect, so nothing to hit.
    assert!(f.text_id("msg 07").is_some_and(|id| !layout.nodes.contains_key(&id)));
    // Hit-test inside the box finds a message, on the box border finds the box.
    let hit = f.engine.hit_test_point(3.5, 2.5).unwrap();
    assert_eq!(f.doc.arena.get(hit).unwrap().text.as_deref(), Some("msg 01"));
    // Below the box edge the footer is hit, never a hidden message.
    let below = f.engine.hit_test_point(3.5, 9.5).unwrap();
    assert_eq!(f.doc.arena.get(below).unwrap().text.as_deref(), Some("Footer"));
}

#[test]
fn anchor_end_follows_growth_only_while_at_the_bottom() {
    let mut f = Fixture::new(30, "scroll-anchor: end;", RenderMode::Tui);
    let l = f.layout();
    assert_eq!(l.scroll_boxes[0].offset, l.scroll_boxes[0].max, "starts at the bottom");

    // Content grows while at the bottom: stays at the bottom.
    let extra = f.doc.arena.alloc({
        let mut n = oxiterm_proto::dom::Node::new(oxiterm_proto::dom::NodeTag::Text);
        n.text = Some("msg 31".into());
        n
    });
    f.doc.append_child(f.sb, extra).unwrap();
    let l = f.layout();
    let b = &l.scroll_boxes[0];
    assert_eq!(b.max, 25);
    assert_eq!(b.offset, 25);
    assert!(l.nodes.contains_key(&extra));

    // The user scrolls up: new content does not move the view.
    assert!(f.engine.scroll_box_by(f.sb, -6));
    let l = f.layout();
    assert_eq!(l.scroll_boxes[0].offset, 19);
    let first_visible = l.nodes.iter().filter(|(id, _)| f.doc.arena.get(**id).is_some_and(|n| n.text.as_deref().is_some_and(|t| t.starts_with("msg ")))).map(|(id, r)| (r.y as i32, *id)).min().unwrap();
    for i in 32..=40 {
        let id = f.doc.arena.alloc({
            let mut n = oxiterm_proto::dom::Node::new(oxiterm_proto::dom::NodeTag::Text);
            n.text = Some(format!("msg {i}"));
            n
        });
        f.doc.append_child(f.sb, id).unwrap();
        let l = f.layout();
        assert_eq!(l.scroll_boxes[0].offset, 19, "a scrolled-up view stays put while content arrives");
    }
    let l = f.layout();
    let again = l.nodes.iter().filter(|(id, _)| f.doc.arena.get(**id).is_some_and(|n| n.text.as_deref().is_some_and(|t| t.starts_with("msg ")))).map(|(id, r)| (r.y as i32, *id)).min().unwrap();
    assert_eq!(first_visible, again, "the first visible row is unchanged");

    // Scrolling back to the bottom re-anchors.
    let max = l.scroll_boxes[0].max;
    f.engine.scroll_box_to(f.sb, i64::from(max));
    let _ = f.layout();
    let id = f.doc.arena.alloc({
        let mut n = oxiterm_proto::dom::Node::new(oxiterm_proto::dom::NodeTag::Text);
        n.text = Some("msg 41".into());
        n
    });
    f.doc.append_child(f.sb, id).unwrap();
    let l = f.layout();
    assert_eq!(l.scroll_boxes[0].offset, l.scroll_boxes[0].max);
}

#[test]
fn offsets_are_clamped_whatever_is_asked() {
    let mut f = Fixture::new(30, "", RenderMode::Tui);
    let _ = f.layout();
    assert!(f.engine.scroll_box_by(f.sb, i32::MAX));
    assert_eq!(f.layout().scroll_boxes[0].offset, 24);
    assert!(f.engine.scroll_box_by(f.sb, i32::MIN));
    assert_eq!(f.layout().scroll_boxes[0].offset, 0);
    assert!(!f.engine.scroll_box_by(f.sb, i32::MIN), "already at the top");
    f.engine.scroll_box_to(f.sb, i64::MAX);
    assert_eq!(f.layout().scroll_boxes[0].offset, 24);
    f.engine.scroll_box_to(f.sb, i64::MIN);
    assert_eq!(f.layout().scroll_boxes[0].offset, 0);
    // Content shrinking below the offset clamps it.
    f.engine.scroll_box_to(f.sb, 24);
    let _ = f.layout();
    let kids = f.doc.arena.get(f.sb).unwrap().children.clone();
    f.doc.arena.get_mut(f.sb).unwrap().children = kids[..10].to_vec();
    let l = f.layout();
    assert_eq!(l.scroll_boxes[0].max, 4);
    assert_eq!(l.scroll_boxes[0].offset, 4);
}

#[test]
fn short_content_has_no_scrollbar_and_no_offset() {
    let mut f = Fixture::new(3, "scroll-anchor: end;", RenderMode::Tui);
    let l = f.layout();
    let b = &l.scroll_boxes[0];
    assert_eq!((b.max, b.offset, b.bar_visible), (0, 0, false));
    assert!(!f.engine.scroll_box_by(f.sb, 5));
}

#[test]
fn display_list_clips_and_cell_sink_agrees_in_both_modes() {
    for mode in [RenderMode::Tui, RenderMode::Gui] {
        let mut f = Fixture::new(30, "", mode);
        f.engine.scroll_box_to(f.sb, 7);
        let layout = f.layout();
        let mut buf = CellBuffer::new(W, H);
        let profile = TerminalProfile { is_web: true, ..Default::default() };
        let list = Renderer::render_frame_mode(&f.doc, &layout, &mut buf, &profile, None, None, 0, mode);
        let pushes = list.items.iter().filter(|i| matches!(i, DisplayItem::PushClip { .. })).count();
        let pops = list.items.iter().filter(|i| matches!(i, DisplayItem::PopClip)).count();
        assert!(pushes >= 1 && pushes == pops, "{mode:?}: balanced clips, got {pushes}/{pops}");
        // Painting the list reproduces the buffer.
        let mut again = CellBuffer::new(W, H);
        CellSink::paint(&list, &mut again, |_, _, _| {});
        assert_eq!(rows(&again), rows(&buf), "{mode:?}");
        let r = rows(&buf);
        assert!(r[2].contains("msg 08") && r[7].contains("msg 13"), "{mode:?} {r:?}");
        // Glyphs on the wire stay bounded by what shows (30 messages exist, 6 rows show).
        let glyph_rows: usize = list
            .items
            .iter()
            .filter_map(|i| match i {
                DisplayItem::Text { glyphs, .. } => Some(glyphs.len()),
                _ => None,
            })
            .sum();
        assert!(glyph_rows < 120, "{mode:?}: {glyph_rows} glyphs");
    }
}

#[test]
fn a_scroll_only_frame_is_a_quiet_incremental_solve() {
    let mut f = Fixture::new(30, "", RenderMode::Tui);
    let _ = f.layout();
    let before = f.engine.stats();
    f.engine.scroll_box_by(f.sb, 3);
    let _ = f.layout();
    let after = f.engine.stats();
    assert_eq!(after.full, before.full, "no rebuild");
    assert_eq!(after.quiet, before.quiet + 1, "the solve is served from the cache");
}

#[test]
fn nested_boxes_scroll_independently_and_the_chain_orders_inner_first() {
    let mut s = String::from(r#"<box style="width: 40; height: 14; flex-direction: column;"><box id="outer" style="height: 10; overflow-y: scroll; flex-direction: column;">"#);
    s.push_str(r#"<text>top</text><box id="inner" style="height: 4; overflow-y: scroll; flex-direction: column;">"#);
    for i in 0..20 {
        s.push_str(&format!("<text>in {i}</text>"));
    }
    s.push_str("</box>");
    for i in 0..20 {
        s.push_str(&format!("<text>out {i}</text>"));
    }
    s.push_str("</box></box>");
    let mut doc = THTMLParser::parse(&s).unwrap();
    let mut engine = LayoutEngine::new();
    engine.set_viewport_rows(14);
    let l = engine.compute(&mut doc, 40, 0, None).unwrap();
    assert_eq!(l.scroll_boxes.len(), 2);
    let (outer, inner) = (l.scroll_boxes[0].node, l.scroll_boxes[1].node);
    let in0 = doc.arena.iter().find(|(_, n)| n.text.as_deref() == Some("in 0")).map(|(i, _)| i).unwrap();
    assert_eq!(engine.scroll_chain(&doc, Some(in0)), vec![inner, outer]);
    // The inner box moves without the outer one.
    assert!(engine.scroll_box_by(inner, 5));
    let l = engine.compute(&mut doc, 40, 0, None).unwrap();
    assert_eq!(l.scroll_boxes.iter().find(|b| b.node == inner).unwrap().offset, 5);
    assert_eq!(l.scroll_boxes.iter().find(|b| b.node == outer).unwrap().offset, 0);
    // The outer box's scroll shifts the inner box (and its viewport) with it.
    let before = l.scroll_boxes.iter().find(|b| b.node == inner).unwrap().viewport.y;
    assert!(engine.scroll_box_by(outer, 2));
    let l = engine.compute(&mut doc, 40, 0, None).unwrap();
    let after = l.scroll_boxes.iter().find(|b| b.node == inner).unwrap().viewport.y;
    assert_eq!(before - after, 2.0);
}

#[test]
fn reveal_scrolls_the_box_to_a_node() {
    let mut f = Fixture::new(30, "", RenderMode::Tui);
    let _ = f.layout();
    let target = f.text_id("msg 20").unwrap();
    assert!(f.engine.reveal_in_boxes(&f.doc, target));
    let l = f.layout();
    assert!(l.nodes.contains_key(&target), "msg 20 shows after the reveal");
    let b = &l.scroll_boxes[0];
    assert_eq!(b.offset, 14, "just enough: msg 20 (row 19) is the last visible row of 6");
}

#[test]
fn one_tall_text_scrolls_to_its_last_line() {
    let text: String = (1..=30).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    let src = format!(
        r#"<box style="width: 40; height: 14; flex-direction: column;"><box style="height: 6; overflow-y: scroll; scroll-anchor: end; flex-direction: column;"><text style="wrap: word;">{text}</text></box></box>"#
    );
    let mut doc = THTMLParser::parse(&src).unwrap();
    let mut engine = LayoutEngine::new();
    engine.set_viewport_rows(14);
    let layout = engine.compute(&mut doc, 40, 0, None).unwrap();
    let mut buf = CellBuffer::new(40, 14);
    let profile = TerminalProfile { is_web: true, ..Default::default() };
    Renderer::render_frame_mode(&doc, &layout, &mut buf, &profile, None, None, 0, RenderMode::Tui);
    let r = rows(&buf);
    assert_eq!(r[5].trim(), "line 30", "{r:?}");
    assert_eq!(r[0].trim(), "line 25", "{r:?}");
}
