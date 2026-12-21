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
