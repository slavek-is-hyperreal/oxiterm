//! 8.Draw: the example programs (turtle, bouncing ball, self-playing Pong) compile, run through the
//! same runtime as the browser worker and `oxi run`, and produce byte-identical pixel buffers. The
//! goldens are FNV-1a hashes of the 320 x 200 buffer (`tests/golden_draw/goldens.txt`) plus a
//! viewable 160 x 100 box-filtered PNG per entry (`tests/golden_draw/`).
//!
//! Re-bless after an intended change: `OXI_BLESS=1 cargo test -p oxiscript-playground --test draw_examples`.

use oxiscript_playground::run::{compile, run_wasm_canvas, DEFAULT_CANVAS, DEFAULT_FUEL, PLAYGROUND_TARGET};
use std::fmt::Write as _;
use std::path::PathBuf;

const CASES: &[(&str, u32)] = &[("turtle", 0), ("ball", 0), ("ball", 40), ("pong", 0), ("pong", 400)];

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../sites/oxiscript/examples")
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden_draw")
}

fn draw(name: &str, frames: u32, fuel: u64) -> (u64, oxiscript_canvas::Canvas) {
    let src = std::fs::read_to_string(dir().join(format!("{name}.oxs"))).unwrap();
    let wasm = compile(&src).unwrap_or_else(|e| panic!("{name}: {e}"));
    let (report, canvas) = run_wasm_canvas(&wasm, fuel, PLAYGROUND_TARGET, frames, DEFAULT_CANVAS);
    assert_eq!(report.stop, None, "{name}: stopped {:?}", report.stop);
    let snap = canvas.snapshot();
    (snap.hash(), snap)
}

fn thumb(c: &oxiscript_canvas::Canvas) -> Vec<u8> {
    let px = c.downsample(c.width() / 2, c.height() / 2);
    let mut rgba = Vec::new();
    for p in &px {
        rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
    }
    oxiscript_canvas::encode_png(c.width() / 2, c.height() / 2, &rgba)
}

#[test]
fn goldens_match() {
    let bless = std::env::var("OXI_BLESS").is_ok();
    let mut text = String::from("# name frames fnv1a64 of the 320x200 RGBA buffer (+size). Regenerate: OXI_BLESS=1 cargo test -p oxiscript-playground --test draw_examples\n");
    for (name, frames) in CASES {
        let (h, canvas) = draw(name, *frames, DEFAULT_FUEL);
        let _ = writeln!(text, "{name} {frames} {h:016x}");
        let png = golden_dir().join(format!("{name}-{frames}.png"));
        if bless {
            std::fs::create_dir_all(png.parent().unwrap()).unwrap();
            std::fs::write(&png, thumb(&canvas)).unwrap();
        } else {
            assert_eq!(std::fs::read(&png).unwrap(), thumb(&canvas), "{name}@{frames}: thumbnail differs from {png:?}");
        }
    }
    let file = golden_dir().join("goldens.txt");
    if bless {
        std::fs::write(&file, &text).unwrap();
    } else {
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "pixel hashes changed (OXI_BLESS=1 to accept)");
    }
}

#[test]
fn same_program_same_pixels_whatever_the_fuel() {
    for (name, frames) in CASES {
        let a = draw(name, *frames, DEFAULT_FUEL).0;
        let b = draw(name, *frames, DEFAULT_FUEL * 7).0;
        let c = draw(name, *frames, DEFAULT_FUEL).0;
        assert_eq!(a, b, "{name}@{frames}: fuel changed the picture");
        assert_eq!(a, c, "{name}@{frames}: two runs differ");
    }
}

#[test]
fn frames_advance_the_animation() {
    let a = draw("ball", 0, DEFAULT_FUEL).0;
    let b = draw("ball", 40, DEFAULT_FUEL).0;
    let c = draw("ball", 41, DEFAULT_FUEL).0;
    assert_ne!(a, b);
    assert_ne!(b, c);
}

/// The canvas session goes through the 8.Lim policy like every other run: a program that asks for
/// unlimited fuel is refused in the playground and nothing is drawn.
#[test]
fn canvas_session_obeys_the_limits_policy() {
    let src = std::fs::read_to_string(dir().join("turtle.oxs")).unwrap();
    let src = src.replacen("export function main", "@limits(fuel: \"unlimited\")\nexport function main", 1);
    let wasm = compile(&src).unwrap_or_else(|e| panic!("{e}"));
    let (report, canvas) = run_wasm_canvas(&wasm, DEFAULT_FUEL, PLAYGROUND_TARGET, 0, DEFAULT_CANVAS);
    let stop = report.stop.expect("an unlimited request must be refused");
    assert_eq!(stop.reason, "limits_refused", "{stop:?}");
    let blank = oxiscript_canvas::Canvas::new(DEFAULT_CANVAS.0, DEFAULT_CANVAS.1).unwrap().hash();
    assert_eq!(canvas.snapshot().hash(), blank, "nothing may be drawn after a refusal");
}
