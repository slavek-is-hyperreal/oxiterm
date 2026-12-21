//! U.Chart BAD ACTOR round: the chart model, plan and painters against hostile ranges, sizes and
//! boxes (findings BA-UC-nn, `docs/stages/U.Chart/bad-actor.md`).
#![allow(clippy::pedantic)]

use oxiterm_proto::dom::{ChartSpec, NodeId};
use oxiterm_proto::style::{AnsiColor, ArchaicLevel, RenderMode, TerminalProfile};
use oxiterm_renderer::chart;
use oxiterm_renderer::layout::engine::LayoutEngine;
use oxiterm_renderer::parser::THTMLParser;
use oxiterm_renderer::render::display_list::{DisplayItem, PathCmd};
use oxiterm_renderer::render::renderer::Renderer;
use oxiterm_renderer::CellBuffer;

const FG: AnsiColor = AnsiColor::Color256(15);
const BG: AnsiColor = AnsiColor::Color256(0);

fn spec(kind: &str, attrs: &[(&str, &str)]) -> ChartSpec {
    let kv: Vec<(String, String)> = attrs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    chart::spec_from_attrs(&kv, Some(kind)).unwrap()
}

/// The bounding box of every coordinate of the GUI items; panics on a number that is not finite.
fn extent(items: &[DisplayItem]) -> (f32, f32, f32, f32) {
    let mut e = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let mut add = |x: f32, y: f32| {
        assert!(x.is_finite() && y.is_finite(), "a coordinate that is not a number");
        e = (e.0.min(x), e.1.min(y), e.2.max(x), e.3.max(y));
    };
    for i in items {
        match i {
            DisplayItem::Fill { rect, .. } => {
                assert!(rect.w >= 0.0 && rect.h >= 0.0, "{rect:?}");
                add(rect.x, rect.y);
                add(rect.x + rect.w, rect.y + rect.h);
            }
            DisplayItem::Text { clip, .. } => {
                add(clip.x, clip.y);
                add(clip.x + clip.w, clip.y + clip.h);
            }
            DisplayItem::Path { cmds, .. } => {
                for c in cmds {
                    match c {
                        PathCmd::MoveTo(p) | PathCmd::LineTo(p) => add(p.x, p.y),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    e
}

#[test]
fn a_fixed_bound_beyond_the_data_never_turns_the_scale_over() {
    for (attrs, v) in [
        (vec![("min", "100"), ("values", "3,7")], 7.0),
        (vec![("min", "5"), ("values", "4")], 4.0),
        (vec![("max", "-5"), ("values", "3,7")], -5.0),
        (vec![("max", "2"), ("values", "3,7")], 2.0),
        (vec![("min", "1e15"), ("values", "-1e15")], 0.0),
    ] {
        for kind in ["bar", "line"] {
            for orient in ["v", "h"] {
                let mut a = attrs.clone();
                a.push(("orient", orient));
                let s = spec(kind, &a);
                let items = chart::gui_items(&s, NodeId(1), 0.0, 0.0, 40.0, 12.0, FG, BG);
                extent(&items);
                let p = chart::plan(&s, 40, 12);
                if attrs[0].0 == "min" {
                    for b in &p.bars {
                        assert!(b.x1 - b.x0 <= 0.0 || b.y1 - b.y0 <= 0.0, "{kind} {orient} {attrs:?} ({v}): a value below `min` has no bar, got {b:?}");
                    }
                    for l in &p.lines {
                        assert!(l.segments.iter().flatten().all(|p| p.1 == 0.0), "{attrs:?}: below `min` is the bottom, got {l:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn nothing_is_painted_outside_the_box() {
    let vals = ["1", "1,2", "1,2,3;4,5,6", "1;2;3;4;5;6;7;8", "1,2,3;4,5,6;7,8,9", "9,-,9,-,9;1,1,-,-,1;-"];
    for v in vals {
        for kind in ["bar", "line", "spark"] {
            for orient in ["v", "h"] {
                for (labels, reference) in [(None, None), (Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa,b,c"), Some("2"))] {
                    let mut a = vec![("values", v), ("orient", orient), ("unit", "parsecs!")];
                    if let Some(l) = labels {
                        a.push(("labels", l));
                    }
                    if let Some(r) = reference {
                        a.push(("ref", r));
                    }
                    let s = spec(kind, &a);
                    for (w, h) in [(1u16, 1u16), (12, 4), (12, 5), (13, 6), (20, 7), (40, 5), (40, 12), (2, 30), (30, 2)] {
                        let items = chart::gui_items(&s, NodeId(1), 0.0, 0.0, f32::from(w), f32::from(h), FG, BG);
                        if !items.is_empty() {
                            let e = extent(&items);
                            assert!(e.0 >= 0.0 && e.1 >= 0.0 && e.2 <= f32::from(w) + 0.01 && e.3 <= f32::from(h) + 0.01, "{kind} {orient} {v} at {w}x{h}: {e:?}");
                        }
                        for level in [ArchaicLevel::A0, ArchaicLevel::A2, ArchaicLevel::A3, ArchaicLevel::A5] {
                            let mut buf = CellBuffer::new(w + 20, h + 20);
                            let before = buf.cells.clone();
                            chart::paint_cells(&s, Some("t"), 10, 10, w, h, &mut buf, level);
                            for (i, (a, b)) in before.iter().zip(&buf.cells).enumerate() {
                                let (x, y) = (i % (w as usize + 20), i / (w as usize + 20));
                                let inside = (10..10 + w as usize).contains(&x) && (10..10 + h as usize).contains(&y);
                                assert!(inside || a == b, "{kind} {orient} {v} at {w}x{h} {level:?} painted {:?} at ({x},{y})", b.ch);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_chart_partly_above_or_left_of_the_screen_does_not_panic() {
    for v in ["1,2,3,4,5,6,7,8,9;9,8,7,6,5,4,3,2,1", "1,2,3"] {
        for kind in ["bar", "line", "spark"] {
            for orient in ["v", "h"] {
                let s = spec(kind, &[("values", v), ("orient", orient)]);
                for (x, y) in [(-5, -5), (0, -8), (-1_000_000, -1_000_000), (1_000_000, 1_000_000), (15, 5)] {
                    let mut buf = CellBuffer::new(20, 10);
                    chart::paint_cells(&s, None, x, y, 20, 10, &mut buf, ArchaicLevel::A0);
                }
            }
        }
    }
}

#[test]
fn huge_boxes_and_numbers_stay_in_the_wire_limits() {
    let many: String = (0..2000).map(|i| if i % 3 == 2 { "-,".into() } else { format!("{}e{},", i % 9, i % 15) }).collect();
    let eight = vec![many.as_str(); 8].join(";");
    for kind in ["bar", "line"] {
        let s = spec(kind, &[("values", &eight), ("ref", "-1e15"), ("labels", &"x,".repeat(2000))]);
        for (w, h) in [(65535.0, 65535.0), (512.0, 256.0), (f32::INFINITY, 1e30), (80.5, 12.7)] {
            let t = std::time::Instant::now();
            let items = chart::gui_items(&s, NodeId(1), 0.0, 0.0, w, h, FG, BG);
            let cmds: usize = items.iter().map(|i| if let DisplayItem::Path { cmds, .. } = i { cmds.len() } else { 0 }).sum();
            let glyphs: usize = items.iter().map(|i| if let DisplayItem::Text { glyphs, .. } = i { glyphs.len() } else { 0 }).sum();
            println!("{kind} {w}x{h}: {} items, {cmds} path commands, {glyphs} glyphs, {:?}", items.len(), t.elapsed());
            extent(&items);
        }
        let t = std::time::Instant::now();
        for _ in 0..20 {
            std::hint::black_box(chart::text_summary(&s, None));
        }
        println!("{kind} text_summary of 8 x 2000: {:?}", t.elapsed() / 20);
    }
}

#[test]
fn chart_boxes_of_every_size_lay_out() {
    for (w, h) in [("0", "0"), ("1", "1"), ("65535", "65535"), ("100%", "3"), ("1e30", "1e30"), ("-5", "-5")] {
        for mode in [RenderMode::Tui, RenderMode::Gui] {
            for kind in ["bar", "line", "spark"] {
                let src = format!(r#"<screen><box style="width: 40; height: 10; overflow-y: scroll;"><chart type="{kind}" values="1,2,3;3,2,1" style="width: {w}; height: {h};"/></box></screen>"#);
                let mut doc = THTMLParser::parse_with_mode(&src, mode).unwrap();
                let mut engine = LayoutEngine::with_mode(mode);
                engine.set_viewport_rows(20);
                let layout = engine.compute(&mut doc, 40, 0, None).unwrap();
                let mut buf = CellBuffer::new(40, 20);
                Renderer::render_frame_mode(&doc, &layout, &mut buf, &TerminalProfile::default(), None, None, 0, mode);
            }
        }
    }
}
