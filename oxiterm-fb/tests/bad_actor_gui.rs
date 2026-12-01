//! BAD ACTOR 2026-11-30 (gui-fixes): rounded-frame fill clipped to the stroke, attacked with
//! hostile geometry, and CPU vs Canvas2D agreement.

use oxiterm_fb::Rasterizer;
use oxiterm_proto::dom::NodeId;
use oxiterm_proto::style::{AnsiColor, BorderChars};
use oxiterm_renderer::render::display_list::{DisplayItem, DisplayList, RectF};
use oxiterm_web::paint::{plan, Metrics, PaintOp, Seg};

const BG: AnsiColor = AnsiColor::TrueColor(200, 10, 10);

fn framed(rect: RectF, radius: f32, chars: BorderChars) -> DisplayList {
    DisplayList {
        items: vec![
            DisplayItem::Fill { node: NodeId(1), rect, radius, fg: AnsiColor::Reset, bg: BG },
            DisplayItem::Border { node: NodeId(1), rect, radius, chars, fg: AnsiColor::TrueColor(0, 255, 0), bg: BG },
        ],
    }
}

fn metrics() -> Metrics {
    Metrics { cw: 9.6, ch: 20.0, dpr: 1.0, base_font: "16px monospace".into() }
}

/// Held: NaN / inf / huge / negative rects and radii through the new fill path never panic or
/// hang in the CPU rasterizer or the Canvas2D planner.
#[test]
fn bad_actor_gui_rounded_fill_hostile_geometry_no_panic() {
    let vals = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30, -5.0, 0.0, 1.0, 2.0, 3.5, 1e9];
    let start = std::time::Instant::now();
    for &x in &vals {
        for &w in &vals {
            for &r in &[f32::NAN, f32::INFINITY, -1.0, 0.0, 1.0, 1e30] {
                for chars in [BorderChars::rounded(), BorderChars::single()] {
                    let list = framed(RectF::new(x, 1.0, w, w), r, chars);
                    let mut ras = Rasterizer::new(1.0);
                    let mut s = ras.surface_for(8, 6).unwrap();
                    ras.render(&list, &mut s);
                    let _ = plan(&list, &metrics());
                }
            }
        }
    }
    assert!(start.elapsed().as_secs() < 60, "hostile geometry took {:?}", start.elapsed());
}

/// G-03: Canvas2D `rounded_frame` does not clamp the radius to half of the *snapped* side
/// (the CPU and GPU versions do: `rad.min((sx1 - sx0) / 2.0)`). A 2-cell-wide rounded frame
/// with a large radius gives a fill/stroke path whose straight top edge runs backwards
/// (`x0 + r > x1 - r`): a self-intersecting outline, and a shape that differs from CPU/GPU.
#[test]
fn bad_actor_gui_canvas_radius_exceeds_snapped_half_side() {
    for w in [2.0_f32, 3.0] {
        let list = framed(RectF::new(0.0, 0.0, w, 4.0), 9.0, BorderChars::single());
        let ops = plan(&list, &metrics());
        let fill = ops
            .iter()
            .find_map(|o| if let PaintOp::FillPath { path, .. } = o { Some(path.clone()) } else { None })
            .expect("a rounded-frame fill path");
        let (mut xs, mut r) = (Vec::new(), 0.0);
        for seg in &fill {
            match seg {
                Seg::MoveTo(x, _) | Seg::LineTo(x, _) => xs.push(*x),
                Seg::ArcTo(_, _, x, _, rr) => {
                    xs.push(*x);
                    r = *rr;
                }
                _ => {}
            }
        }
        let (min, max) = xs.iter().fold((f64::MAX, f64::MIN), |(a, b), &x| (a.min(x), b.max(x)));
        assert!(r <= (max - min) / 2.0 + 1e-9, "w={w}: radius {r} > half of the snapped width {} ({fill:?})", (max - min) / 2.0);
    }
}
