//! BAD ACTOR round of stage 8.Draw (rasteriser part). Every test here failed before its fix; see
//! `docs/stages/8.Draw/bad-actor.md`.

#![allow(clippy::unreadable_literal, clippy::chunks_exact_to_as_chunks, clippy::doc_markdown)]

use oxiscript_canvas::{Surface, MAX_OPS_PER_FRAME};
use std::time::{Duration, Instant};

/// D-01: an outline rectangle whose vertical edges run far outside the canvas was charged for its
/// visible part only (about one pixel) while the side loop walked every row of the unclipped height
/// (up to 131072). 4096 such calls per frame were about 537 million host iterations for about 1000
/// fuel, and a page script on the server has no wall clock. Now the loop walks visible rows only:
/// the work is bounded by the charge.
#[test]
fn d01_offscreen_outline_rect_does_no_uncharged_work() {
    let mut s = Surface::new(160, 100).unwrap();
    s.begin_frame();
    let t0 = Instant::now();
    for i in 0..MAX_OPS_PER_FRAME {
        // above and left of the canvas, 65000 rows tall: nothing on the canvas, one pixel charged
        s.rect(-65_536.0 + f64::from(i % 7), -65_536.0, 6.0, 65_000.0, 0xFFFFFF, false);
    }
    let took = t0.elapsed();
    assert_eq!(s.stats().dropped_frame, 0, "each call is cheap by the charge, so none is dropped");
    assert!(s.take_cost() <= 4_096, "the charge stays small");
    assert!(took < Duration::from_millis(1_000), "4096 off-canvas outlines took {took:?}: host work is not bounded by the charge");
    // nothing is drawn
    assert!(s.canvas().rgba().chunks_exact(4).all(|p| p[..3] == [0, 0, 0]));
}

/// D-01 (same fix): an outline that crosses the canvas with one edge visible and the rows far out
/// of range on both ends still draws exactly the visible part of its edges.
#[test]
fn d01_clipped_outline_draws_the_same_pixels() {
    let mut s = Surface::new(16, 16).unwrap();
    s.rect(3.0, -1_000.0, 5.0, 3_000.0, 0x00FF00, false);
    for y in 0..16 {
        for x in 0..16 {
            let want = if x == 3 || x == 7 { Some(0x00FF00) } else { Some(0) };
            assert_eq!(s.canvas().get(x, y), want, "({x}, {y})");
        }
    }
}

/// Probe that held: lines charge their full unclipped length and circles walk clipped rows only, so
/// a frame of the worst lines, rings and discs at the coordinate limit stays fast and in budget.
#[test]
fn probe_lines_and_circles_at_the_limits_stay_bounded() {
    let mut s = Surface::new(640, 480).unwrap();
    s.begin_frame();
    let t0 = Instant::now();
    for i in 0..MAX_OPS_PER_FRAME {
        match i % 3 {
            0 => s.line(-1e300, -1e300, 1e300, 1e300, 0xFF),
            1 => s.circle(320.0, -65_536.0 + 300.0, 1e300, 0xFF00, false),
            _ => s.circle(f64::from(i), 240.0, 65_536.0, 0xFF0000, true),
        }
    }
    let took = t0.elapsed();
    assert!(s.stats().cost_frame <= 640 * 480 * oxiscript_canvas::PIXEL_BUDGET_FACTOR);
    assert!(took < Duration::from_millis(1_000), "{took:?}");
}
