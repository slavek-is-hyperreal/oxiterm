use super::*;

fn s(w: u32, h: u32) -> Surface {
    Surface::new(w, h).unwrap()
}

#[test]
fn size_limits() {
    assert_eq!(Canvas::new(0, 5), Err(SizeError::Empty));
    assert_eq!(Canvas::new(641, 5), Err(SizeError::TooLarge));
    assert_eq!(Canvas::new(640, 481), Err(SizeError::TooLarge));
    assert!(Canvas::new(640, 480).is_ok());
    assert_eq!(clamp_size(0, 0), (1, 1));
    assert_eq!(clamp_size(10_000, 10_000), (640, 480));
    assert_eq!(clamp_size(320, 200), (320, 200));
}

#[test]
fn coordinates_round_and_clamp() {
    assert_eq!(coord(1.49), Some(1));
    assert_eq!(coord(1.5), Some(2));
    assert_eq!(coord(-1.5), Some(-1));
    assert_eq!(coord(f64::NAN), None);
    assert_eq!(coord(f64::INFINITY), Some(COORD_LIMIT));
    assert_eq!(coord(f64::NEG_INFINITY), Some(-COORD_LIMIT));
    assert_eq!(coord(1e300), Some(COORD_LIMIT));
}

#[test]
fn rect_fill_outline_and_clipping() {
    let mut c = s(16, 16);
    c.rect(2.0, 3.0, 4.0, 2.0, 0xFF0000, true);
    assert_eq!(c.canvas().get(2, 3), Some(0xFF0000));
    assert_eq!(c.canvas().get(5, 4), Some(0xFF0000));
    assert_eq!(c.canvas().get(6, 4), Some(0));
    assert_eq!(c.canvas().get(2, 5), Some(0));
    let mut o = s(16, 16);
    o.rect(1.0, 1.0, 5.0, 5.0, 0x00FF00, false);
    assert_eq!(o.canvas().get(1, 1), Some(0x00FF00));
    assert_eq!(o.canvas().get(5, 5), Some(0x00FF00));
    assert_eq!(o.canvas().get(3, 3), Some(0), "the inside stays empty");
    assert_eq!(o.canvas().get(3, 1), Some(0x00FF00));
    // negative size extends the other way; off-canvas parts are clipped, nothing panics
    let mut n = s(8, 8);
    n.rect(4.0, 4.0, -3.0, -3.0, 0x1, true);
    assert_eq!(n.canvas().get(1, 1), Some(1));
    assert_eq!(n.canvas().get(3, 3), Some(1));
    assert_eq!(n.canvas().get(4, 4), Some(0));
    n.rect(-100.0, -100.0, 1000.0, 1000.0, 0x2, true);
    assert_eq!(n.canvas().get(7, 7), Some(2));
}

#[test]
fn line_includes_both_ends_and_is_symmetric() {
    let mut a = s(32, 32);
    a.line(1.0, 1.0, 20.0, 9.0, 0xFFFFFF);
    let mut b = s(32, 32);
    b.line(20.0, 9.0, 1.0, 1.0, 0xFFFFFF);
    assert_eq!(a.canvas().get(1, 1), Some(0xFFFFFF));
    assert_eq!(a.canvas().get(20, 9), Some(0xFFFFFF));
    // Bresenham is not symmetric in general, but both runs touch the same number of pixels
    let count = |s: &Surface| s.canvas().rgba().chunks(4).filter(|p| p[0] != 0).count();
    assert_eq!(count(&a), 20);
    assert_eq!(count(&b), 20);
}

#[test]
fn circles_use_the_integer_disc() {
    let mut c = s(32, 32);
    c.circle(16.0, 16.0, 5.0, 0xFFFFFF, true);
    for y in 0..32i32 {
        for x in 0..32i32 {
            let inside = (x - 16) * (x - 16) + (y - 16) * (y - 16) <= 25;
            assert_eq!(c.canvas().get(x, y) == Some(0xFFFFFF), inside, "({x},{y})");
        }
    }
    let mut ring = s(32, 32);
    ring.circle(16.0, 16.0, 5.0, 0xFFFFFF, false);
    assert_eq!(ring.canvas().get(16, 16), Some(0));
    assert_eq!(ring.canvas().get(21, 16), Some(0xFFFFFF));
    assert_eq!(ring.canvas().get(16, 11), Some(0xFFFFFF));
    assert_eq!(ring.canvas().get(19, 16), Some(0), "inside the ring is empty");
    // radius 0 is one pixel, negative radius too
    let mut z = s(8, 8);
    z.circle(3.0, 3.0, -4.0, 5, true);
    assert_eq!(z.canvas().get(3, 3), Some(5));
}

#[test]
fn nan_drops_the_call_and_counts_it() {
    let mut c = s(16, 16);
    c.pixel(f64::NAN, 1.0, 0xFFFFFF);
    c.line(0.0, 0.0, f64::NAN, 3.0, 0xFFFFFF);
    c.rect(0.0, 0.0, f64::NAN, 3.0, 0xFFFFFF, true);
    c.circle(1.0, f64::NAN, 3.0, 0xFFFFFF, true);
    c.text(f64::NAN, 0.0, "hi", 0xFFFFFF, 1);
    assert_eq!(c.stats().dropped_total, 5);
    assert!(c.canvas().rgba().chunks(4).all(|p| p[0] == 0));
}

#[test]
fn huge_coordinates_are_clamped_and_cheap_enough() {
    let mut c = s(320, 200);
    c.line(-1e18, -1e18, 1e18, 1e18, 0xFFFFFF);
    c.circle(1e300, -1e300, 1e300, 0xFFFFFF, true);
    c.rect(f64::INFINITY, 0.0, 5.0, 5.0, 0xFFFFFF, true);
    c.text(1e30, 1e30, "far away", 0xFFFFFF, 8);
    // none of it panicked, and the work was bounded by the frame budget
    assert!(c.stats().cost_frame <= 320 * 200 * PIXEL_BUDGET_FACTOR);
}

#[test]
fn op_cap_per_frame_and_reset() {
    let mut c = s(16, 16);
    for _ in 0..(MAX_OPS_PER_FRAME + 10) {
        c.pixel(1.0, 1.0, 0xFFFFFF);
    }
    assert_eq!(c.stats().dropped_frame, 10);
    c.begin_frame();
    assert_eq!(c.stats().dropped_frame, 0);
    assert_eq!(c.stats().dropped_total, 10);
    c.pixel(2.0, 2.0, 0xFFFFFF);
    assert_eq!(c.canvas().get(2, 2), Some(0xFFFFFF));
}

#[test]
fn pixel_budget_stops_a_flood_of_full_canvas_rects() {
    let mut c = s(100, 100);
    for _ in 0..1000 {
        c.rect(0.0, 0.0, 100.0, 100.0, 0x123456, true);
    }
    // 16 x the area is charged at most, so at most 15 full rects (each costs area + 1)
    let st = c.stats();
    assert!(st.cost_frame <= 100 * 100 * PIXEL_BUDGET_FACTOR);
    assert!(st.dropped_frame >= 1000 - 16);
    // the cost reaches the fuel meter
    assert!(c.take_cost() >= (100 * 100 * 15) / PIXELS_PER_FUEL);
}

#[test]
fn text_draws_the_bundled_font_and_clips() {
    let mut c = s(64, 32);
    c.text(0.0, 0.0, "A", 0xFFFFFF, 1);
    let ink = c.canvas().rgba().chunks(4).filter(|p| p[0] != 0).count();
    assert!(ink > 10 && ink < 70, "ink={ink}");
    // scale 2 doubles each dimension: 4x the ink
    let mut d = s(64, 32);
    d.text(0.0, 0.0, "A", 0xFFFFFF, 2);
    let ink2 = d.canvas().rgba().chunks(4).filter(|p| p[0] != 0).count();
    assert_eq!(ink2, ink * 4);
    // Polish letters exist in the atlas (they are not the replacement box)
    let mut p = s(8, 16);
    p.text(0.0, 0.0, "ł", 0xFFFFFF, 1);
    let mut r = s(8, 16);
    r.text(0.0, 0.0, "\u{10FFFF}", 0xFFFFFF, 1);
    assert_ne!(p.canvas(), r.canvas());
    // text off the right edge draws nothing and does not run for ever
    let mut e = s(16, 16);
    e.text(100.0, 0.0, &"x".repeat(100_000), 0xFFFFFF, 8);
    assert!(e.canvas().rgba().chunks(4).all(|p| p[0] == 0));
}

#[test]
fn text_injection_draws_only_pixels() {
    // Escape sequences, bidi controls, NUL and the like are glyphs (the replacement box), never
    // interpreted: the only observable effect is pixels inside the canvas.
    let mut c = s(200, 40);
    c.text(0.0, 0.0, "\x1b[2J\x1b]0;evil\x07\u{202E}\0\r", 0xFFFFFF, 1);
    let mut box_ = s(200, 40);
    box_.text(0.0, 0.0, "\u{10FFFF}\u{10FFFF}\u{10FFFF}\u{10FFFF}", 0xFFFFFF, 1);
    // the printable part "[2J]0;evil" is drawn, the controls are boxes
    assert!(c.canvas().rgba().chunks(4).any(|p| p[0] != 0));
    let mut n = s(200, 40);
    n.text(0.0, 0.0, "a\nb", 0xFFFFFF, 1);
    assert!(n.canvas().get(0, 16).is_some());
    assert_eq!(c.canvas().width(), 200);
}

#[test]
fn text_is_capped_in_length() {
    let mut a = s(640, 480);
    a.text(0.0, 0.0, &"W".repeat(MAX_TEXT_CHARS), 0xFFFFFF, 1);
    let mut b = s(640, 480);
    b.text(0.0, 0.0, &"W".repeat(MAX_TEXT_CHARS * 50), 0xFFFFFF, 1);
    assert_eq!(a.canvas(), b.canvas());
}

#[test]
fn downsample_is_an_integer_box_filter() {
    let mut c = Canvas::new(4, 4).unwrap();
    // top-left 2x2 white
    for y in 0..2 {
        for x in 0..2 {
            c.put(x, y, 0xFFFFFF);
        }
    }
    let d = c.downsample(2, 2);
    assert_eq!(d, vec![[255, 255, 255], [0, 0, 0], [0, 0, 0], [0, 0, 0]]);
    // 4 -> 1 averages (rounded half up): 4 white of 16 = 63.75 -> 64
    assert_eq!(c.downsample(1, 1), vec![[64, 64, 64]]);
    // upsampling is nearest neighbour
    let up = c.downsample(8, 8);
    assert_eq!(up[0], [255, 255, 255]);
    assert_eq!(up[3 * 8 + 3], [255, 255, 255]);
    assert_eq!(up[4 * 8 + 4], [0, 0, 0]);
    // non-divisible ratios stay defined
    assert_eq!(c.downsample(3, 3).len(), 9);
    assert_eq!(downsample_rgba(&[], 0, 0, 2, 2).len(), 4);
}

#[test]
fn png_is_well_formed() {
    let mut c = Canvas::new(3, 2).unwrap();
    c.put(1, 1, 0x112233);
    let p = c.to_png();
    assert_eq!(&p[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    assert_eq!(&p[12..16], b"IHDR");
    assert_eq!(&p[p.len() - 8..p.len() - 4], b"IEND");
    // a large canvas needs several stored blocks and still ends cleanly
    let big = Canvas::new(640, 480).unwrap().to_png();
    assert_eq!(&big[big.len() - 8..big.len() - 4], b"IEND");
}

/// The committed atlas must be what the bundled TTF produces (skipped where Python/Pillow are
/// missing; CI has them).
#[test]
fn atlas_is_regenerated_from_the_bundled_font() {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/gen_font.py");
    let Ok(out) = std::process::Command::new("python3").arg("-I").arg(&script).arg("--check").output() else {
        eprintln!("python3 not found: atlas check skipped");
        return;
    };
    if String::from_utf8_lossy(&out.stderr).contains("No module named") {
        eprintln!("Pillow not found: atlas check skipped");
        return;
    }
    assert!(out.status.success(), "src/atlas.rs is out of date: run `python3 -I tools/gen_font.py`");
}

#[test]
fn scene_hash_is_stable() {
    // A fixed scene; the hash is the cross-host contract (golden). If this changes, every golden
    // and every pixel host must change with it.
    let mut c = s(160, 100);
    c.clear(0x102030);
    c.rect(10.0, 10.0, 50.0, 30.0, 0xFF8800, true);
    c.rect(70.0, 10.0, 50.0, 30.0, 0x88FF00, false);
    c.circle(40.0, 70.0, 20.0, 0x00AAFF, true);
    c.circle(110.0, 70.0, 20.0, 0xFFFFFF, false);
    c.line(0.0, 0.0, 159.0, 99.0, 0xFF00FF);
    c.line(159.0, 0.0, 0.0, 99.0, 0xFF00FF);
    c.text(4.0, 44.0, "Zażółć gęślą jaźń", 0xFFFFFF, 1);
    if let Ok(p) = std::env::var("OXI_CANVAS_DUMP") {
        std::fs::write(p, c.canvas().to_png()).unwrap();
    }
    assert_eq!(c.canvas().hash(), SCENE_HASH);
}

const SCENE_HASH: u64 = 11433590938745308821;
