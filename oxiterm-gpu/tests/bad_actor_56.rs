//! BAD ACTOR round on Stage 5.6 (docs/stages/5.6/bad-actor.md). Every test is the regression
//! test of one finding (id in the test name).

mod common;

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use oxiterm_gpu::{FrameImage, GpuContext, GpuSink, GpuTextureRegistry, NodeTexture};
use oxiterm_renderer::render::display_list::RectF;
use oxiterm_proto::dom::NodeId;
use oxiterm_proto::style::AnsiColor;
use oxiterm_renderer::render::display_list::{DisplayItem, DisplayList, PathCmd, PointF};

const RED: AnsiColor = AnsiColor::TrueColor(255, 0, 0);
const GREEN: AnsiColor = AnsiColor::TrueColor(0, 255, 0);
const WHITE: AnsiColor = AnsiColor::TrueColor(255, 255, 255);
const GREEN_RGB: [u8; 3] = [0, 255, 0];

fn shared_ctx() -> Option<Arc<GpuContext>> {
    static CTX: OnceLock<Option<Arc<GpuContext>>> = OnceLock::new();
    CTX.get_or_init(|| common::ctx_or_skip("bad_actor_56", GpuContext::new_headless()).map(Arc::new))
        .clone()
}

fn p(x: f32, y: f32) -> PointF {
    PointF { x, y }
}

fn path(node: u32, cmds: Vec<PathCmd>, fill: Option<AnsiColor>, stroke: Option<(AnsiColor, f32)>) -> DisplayItem {
    DisplayItem::Path { node: NodeId(node), cmds, fill, stroke }
}

/// A valid green square that must still render after any hostile item.
fn green_square() -> DisplayItem {
    use PathCmd::*;
    path(
        999,
        vec![MoveTo(p(2.0, 2.0)), LineTo(p(8.0, 2.0)), LineTo(p(8.0, 6.0)), LineTo(p(2.0, 6.0)), Close],
        Some(GREEN),
        None,
    )
}

fn render(sink: &mut GpuSink, items: Vec<DisplayItem>) -> (FrameImage, Duration) {
    let t0 = Instant::now();
    let img = sink.render_cells(&DisplayList { items }, 20, 10).expect("hostile frame must render");
    (img, t0.elapsed())
}

/// `n`-pointed star polygon `{n/k}`: every edge crosses ~n/2 others (quadratic intersections).
fn star(n: usize) -> Vec<PathCmd> {
    let k = (n / 2 - 1) as f32;
    let mut c = Vec::with_capacity(n + 1);
    for i in 0..n {
        let a = i as f32 * std::f32::consts::TAU * k / n as f32;
        let pt = p(10.0 + 8.0 * a.cos(), 5.0 + 4.0 * a.sin());
        c.push(if i == 0 { PathCmd::MoveTo(pt) } else { PathCmd::LineTo(pt) });
    }
    c.push(PathCmd::Close);
    c
}

/// BA-56-01 (P1): a path of huge cubics flattened at 0.025 px by `lyon` allocated ~200 KiB of
/// internal event storage per cubic before the first vertex was emitted (the output caps never
/// saw it): 4096 such cubics took 8 s / 0.9 GiB, 32 000 aborted the process (2 GiB allocation).
#[test]
fn ba_56_01_huge_cubics_are_rejected_before_lyon_allocates() {
    let Some(ctx) = shared_ctx() else { return };
    let mut sink = GpuSink::new(ctx, 1.0);
    let mut cmds = vec![PathCmd::MoveTo(p(0.0, 0.0))];
    for i in 0..32_000 {
        let s = if i % 2 == 0 { 1.0 } else { -1.0 };
        cmds.push(PathCmd::CubicTo(p(s * 9000.0, 5000.0), p(-s * 9000.0, -5000.0), p(s * 100.0, 4000.0 * s)));
    }
    let (img, dt) = render(&mut sink, vec![path(1, cmds, Some(RED), Some((WHITE, 0.2))), green_square()]);
    assert!(dt < Duration::from_secs(2), "huge cubics stalled the frame: {dt:?}");
    assert!(sink.last_stats().dropped_oversized_paths >= 1, "{:?}", sink.last_stats());
    assert_eq!(img.pixel(40, 70), GREEN_RGB, "later valid item must still render");
}

/// BA-56-02 (P1): self-intersection-heavy fills cost O(edges x intersections) inside `lyon`
/// and the output caps do not bound that: a 1000-point star took 1.9 s, 32 000 points 48 s.
#[test]
fn ba_56_02_self_intersecting_fill_cannot_stall_the_frame() {
    let Some(ctx) = shared_ctx() else { return };
    let mut sink = GpuSink::new(ctx, 1.0);
    for n in [1_000usize, 8_000, 30_000] {
        let (img, dt) = render(&mut sink, vec![path(1, star(n), Some(RED), None), green_square()]);
        eprintln!("star n={n}: frame {dt:?}");
        assert!(dt < Duration::from_secs(2), "star n={n} stalled the frame: {dt:?}");
        assert_eq!(img.pixel(40, 70), GREEN_RGB, "later valid item must still render (n={n})");
    }
}

/// BA-56-02 (frame budget): many items that each stay below the per-item budget must not add up
/// to a stalled frame.
#[test]
fn ba_56_02_many_hostile_items_share_a_frame_budget() {
    let Some(ctx) = shared_ctx() else { return };
    let mut sink = GpuSink::new(ctx, 1.0);
    let mut items: Vec<DisplayItem> = (0..400).map(|i| path(i, star(1_000), Some(RED), None)).collect();
    items.push(green_square());
    let (img, dt) = render(&mut sink, items);
    assert!(dt < Duration::from_secs(2), "400 hostile items stalled the frame: {dt:?}");
    assert_eq!(img.pixel(40, 70), GREEN_RGB);
}

fn rect_path(x0: f32, y0: f32, x1: f32, y1: f32, c: AnsiColor) -> DisplayItem {
    use PathCmd::*;
    path(
        2,
        vec![MoveTo(p(x0, y0)), LineTo(p(x1, y0)), LineTo(p(x1, y1)), LineTo(p(x0, y1)), Close],
        Some(c),
        None,
    )
}

type Case = (&'static str, Vec<PathCmd>, Option<(AnsiColor, f32)>);

/// Hostile but individually legal command lists. None may panic, hang or break later items.
#[test]
fn ba_56_03_hostile_path_zoo_never_breaks_later_items() {
    use PathCmd::*;
    let Some(ctx) = shared_ctx() else { return };
    let mut sink = GpuSink::new(ctx, 1.0);
    let m = f32::MAX;
    let zoo: Vec<Case> = vec![
        ("f32::MAX coords", vec![MoveTo(p(-m, -m)), LineTo(p(m, -m)), LineTo(p(m, m)), Close], Some((WHITE, m))),
        ("inf stroke", vec![MoveTo(p(1.0, 1.0)), LineTo(p(5.0, 5.0))], Some((WHITE, f32::INFINITY))),
        ("neg stroke", vec![MoveTo(p(1.0, 1.0)), LineTo(p(5.0, 5.0))], Some((WHITE, -3.0))),
        ("huge stroke 1e4px+", vec![MoveTo(p(1.0, 1.0)), LineTo(p(5.0, 5.0)), LineTo(p(1.0, 5.0))], Some((WHITE, 1e6))),
        ("empty", vec![], Some((WHITE, 1.0))),
        ("only close", vec![Close, Close, Close], Some((WHITE, 1.0))),
        ("repeated close", {
            let mut v = vec![MoveTo(p(1.0, 1.0)), LineTo(p(4.0, 1.0)), LineTo(p(4.0, 4.0))];
            v.extend(std::iter::repeat_n(Close, 30_000));
            v
        }, Some((WHITE, 0.5))),
        ("repeated moveto", std::iter::repeat_n(MoveTo(p(3.0, 3.0)), 32_000).collect(), Some((WHITE, 0.5))),
        ("zero-length cubic", vec![MoveTo(p(3.0, 3.0)), CubicTo(p(3.0, 3.0), p(3.0, 3.0), p(3.0, 3.0)), Close], Some((WHITE, 2.0))),
        ("cusp cubic", vec![MoveTo(p(1.0, 1.0)), CubicTo(p(9.0, 9.0), p(1.0, 9.0), p(9.0, 1.0)), Close], Some((WHITE, 0.3))),
        ("collinear quad", vec![MoveTo(p(1.0, 1.0)), QuadTo(p(9.0, 1.0), p(3.0, 1.0)), Close], Some((WHITE, 0.3))),
        ("denormal coords", vec![MoveTo(p(1e-45, 1e-45)), LineTo(p(2e-45, 0.0)), LineTo(p(0.0, 3e-45)), Close], Some((WHITE, 1e-45))),
        ("sliver", vec![MoveTo(p(1.0, 1.0)), LineTo(p(9.0, 1.000_000_1)), LineTo(p(1.0, 1.000_000_2)), Close], Some((WHITE, 0.0))),
    ];
    for (name, cmds, stroke) in zoo {
        let (img, dt) = render(&mut sink, vec![path(1, cmds, Some(RED), stroke), green_square()]);
        assert!(dt < Duration::from_secs(3), "{name}: {dt:?}");
        assert_eq!(img.pixel(40, 70), GREEN_RGB, "{name}: later item lost");
    }
}

/// Z-order and clip interleaving across Fill / Path / Legacy image / Path, in the SSAA path.
#[test]
fn ba_56_04_image_between_path_runs_keeps_z_order_and_clip() {
    let Some(ctx) = shared_ctx() else { return };
    let reg = GpuTextureRegistry::new(ctx.clone());
    let mut sink = GpuSink::new(ctx, 1.0);
    let id = reg.upload_rgba8(2, 2, &[0, 220, 255, 255].repeat(4)).unwrap();
    let list = DisplayList {
        items: vec![
            rect_path(1.0, 1.0, 15.0, 8.0, RED),
            DisplayItem::PushClip { rect: RectF::new(0.0, 0.0, 10.0, 10.0) },
            DisplayItem::Legacy { node: NodeId(5), content: RectF::new(4.0, 2.0, 12.0, 6.0) },
            DisplayItem::PopClip,
            rect_path(8.0, 4.0, 18.0, 9.0, GREEN),
        ],
    };
    let img = sink
        .render_cells_with_node_textures(&list, &reg, &[NodeTexture { node: NodeId(5), id }], 20, 10)
        .unwrap();
    // cell 2,2 -> red only (path under nothing); cell 6,3 -> image over red; cell 9.5,4.5 -> green over image
    assert_eq!(img.pixel(24, 50), [255, 0, 0]);
    assert_eq!(img.pixel(58, 70), [0, 220, 255]);
    assert_eq!(img.pixel(96, 100), GREEN_RGB);
    // cell 12,3: inside the image rect but clipped (x>=10): must still be the red path
    assert_eq!(img.pixel(115, 70), [255, 0, 0]);
}

/// Same scene when more than `MAX_SSAA_TILES_PER_FRAME` tiles are touched (1x direct fallback).
#[test]
fn ba_56_04_z_order_survives_the_1x_fallback_above_64_tiles() {
    let Some(ctx) = shared_ctx() else { return };
    let reg = GpuTextureRegistry::new(ctx.clone());
    let mut sink = GpuSink::new(ctx, 1.0);
    let id = reg.upload_rgba8(2, 2, &[0, 220, 255, 255].repeat(4)).unwrap();
    let mut items = vec![];
    // 9 x 9 tiny squares 256+ px apart: >64 distinct 256-px SSAA tiles.
    for gy in 0..9 {
        for gx in 0..9 {
            let (cx, cy) = (gx as f32 * 28.0 + 1.0, gy as f32 * 14.0 + 1.0);
            items.push(rect_path(cx, cy, cx + 1.0, cy + 1.0, WHITE));
        }
    }
    items.push(rect_path(1.0, 1.0, 15.0, 8.0, RED));
    items.push(DisplayItem::PushClip { rect: RectF::new(0.0, 0.0, 10.0, 10.0) });
    items.push(DisplayItem::Legacy { node: NodeId(5), content: RectF::new(4.0, 2.0, 12.0, 6.0) });
    items.push(DisplayItem::PopClip);
    items.push(rect_path(8.0, 4.0, 18.0, 9.0, GREEN));
    let list = DisplayList { items };
    let img = sink
        .render_cells_with_node_textures(&list, &reg, &[NodeTexture { node: NodeId(5), id }], 260, 130)
        .unwrap();
    assert_eq!(img.pixel(24, 50), [255, 0, 0]);
    assert_eq!(img.pixel(58, 70), [0, 220, 255]);
    assert_eq!(img.pixel(96, 100), GREEN_RGB);
    assert_eq!(img.pixel(115, 70), [255, 0, 0]);
}

/// Extreme image sizes: 0, 1x1, over the texture limit, overflowing byte counts.
#[test]
fn ba_56_05_extreme_texture_sizes_are_errors_not_panics() {
    let Some(ctx) = shared_ctx() else { return };
    let reg = GpuTextureRegistry::new(ctx.clone());
    assert!(reg.upload_rgba8(0, 4, &[]).is_err());
    assert!(reg.upload_rgba8(4, 0, &[]).is_err());
    assert!(reg.upload_rgba8(0, 0, &[]).is_err());
    let one = reg.upload_rgba8(1, 1, &[1, 2, 3, 255]).expect("1x1 is valid");
    let lim = ctx.limits().max_texture_dimension_2d;
    assert!(reg.upload_rgba8(lim + 1, 1, &[0; 4]).is_err());
    assert!(reg.upload_rgba8(u32::MAX, u32::MAX, &[0; 4]).is_err());
    assert!(reg.upload_rgba8(65_536, 65_536, &[0; 4]).is_err());
    // A 1x1 texture stretched over a huge, partly off-screen rect must render, not panic.
    let mut sink = GpuSink::new(ctx, 1.0);
    let list = DisplayList {
        items: vec![
            DisplayItem::Legacy { node: NodeId(1), content: RectF::new(-1e9, -1e9, 2e9, 2e9) },
            DisplayItem::Legacy { node: NodeId(1), content: RectF::new(f32::NAN, 0.0, 4.0, 4.0) },
            DisplayItem::Legacy { node: NodeId(1), content: RectF::new(0.0, 0.0, 0.0, 4.0) },
            DisplayItem::Legacy { node: NodeId(1), content: RectF::new(1.0, 1.0, f32::INFINITY, 4.0) },
            DisplayItem::Legacy { node: NodeId(2), content: RectF::new(0.0, 0.0, 4.0, 4.0) }, // unbound
        ],
    };
    let img = sink
        .render_cells_with_node_textures(&list, &reg, &[NodeTexture { node: NodeId(1), id: one }], 20, 10)
        .expect("hostile Legacy rects");
    assert_eq!(img.pixel(100, 100), [1, 2, 3]);
}


/// BA-56-02b: items that count as "cheap" (<= 256 estimated segments) must not bypass the frame
/// budget: 400 intersection-heavy 250-point stars at 25 ms each would take ~10 s.
#[test]
fn ba_56_02b_cheap_hostile_items_cannot_bypass_the_frame_budget() {
    let Some(ctx) = shared_ctx() else { return };
    let mut sink = GpuSink::new(ctx, 1.0);
    let mut items: Vec<DisplayItem> = (0..400).map(|i| path(i, star(250), Some(RED), None)).collect();
    items.push(green_square());
    let (img, dt) = render(&mut sink, items);
    assert!(dt < Duration::from_secs(2), "400 cheap hostile items stalled the frame: {dt:?}");
    assert_eq!(img.pixel(40, 70), GREEN_RGB);
}

/// BA-56-02c: a hostile item that follows a valid one must be dropped, not flushed and retried on
/// an empty pass (that retry is for pass-capacity overflow only): 200 alternations.
#[test]
fn ba_56_02c_hostile_items_between_valid_ones_do_not_flush_and_retry() {
    let Some(ctx) = shared_ctx() else { return };
    let mut sink = GpuSink::new(ctx, 1.0);
    let mut items = Vec::new();
    for i in 0..200 {
        items.push(green_square());
        items.push(path(i, star(1_000), Some(RED), None));
    }
    items.push(green_square());
    let (img, dt) = render(&mut sink, items);
    assert!(dt < Duration::from_secs(2), "interleaved hostile items stalled the frame: {dt:?}");
    assert_eq!(img.pixel(40, 70), GREEN_RGB);
    assert!(sink.last_stats().dropped_oversized_paths >= 1, "{:?}", sink.last_stats());
}
