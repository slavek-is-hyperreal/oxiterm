//! Tolerance-based PNG golden tests for [`oxiterm_gpu::GpuSink`].
//!
//! Goldens live in `oxiterm-gpu/tests/golden/<name>.png`.
//! - When `OXI_BLESS_GPU=1` is set, the test writes the golden PNGs (and cleans up `.new.png`).
//! - When a golden is missing, the test writes `<name>.new.png` next to the expected path and
//!   fails with a clear message so the lead can inspect and bless it.
//! - When a golden exists, decoded RGBA pixels are compared with per-channel tolerance
//!   (`CHANNEL_TOLERANCE`) and percentage-of-differing-pixels tolerance (`MAX_DIFF_PERCENT`).
//! - When no `wgpu` adapter is available, or the adapter is not the llvmpipe build the goldens were
//!   blessed on, tests skip with a printed note. With `OXI_GPU_REQUIRED=1` (CI) a missing adapter
//!   or a non-llvmpipe adapter is a hard failure; a different llvmpipe version still skips (see
//!   `docs/stages/5.2/ci.md`).

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use oxiterm_gpu::{
    page, ComputeTier, FrameImage, GpuContext, GpuContextOptions, GpuSink, GpuTextureRegistry,
    NodeTexture,
};
use oxiterm_proto::dom::NodeId;
use oxiterm_proto::style::{AnsiColor, BorderChars};
use oxiterm_renderer::render::display_list::{
    DisplayItem, DisplayList, Glyph, Modifiers, PathCmd, PointF, RectF,
};

/// Allowed absolute per-channel difference (out of 255) before a pixel counts as differing.
const CHANNEL_TOLERANCE: u8 = 2;
/// Allowed percentage of pixels exceeding `CHANNEL_TOLERANCE` across drivers/lavapipe versions.
const MAX_DIFF_PERCENT: f64 = 0.25;

/// Blessed driver identity: the goldens were produced on Mesa llvmpipe (lavapipe) with this
/// LLVM major and Mesa major.minor. SRU patch bumps (25.2.8 -> 25.2.9) do not change the gate.
const BLESSED_LLVM_MAJOR: u32 = 20;
const BLESSED_MESA: (u32, u32) = (25, 2);
/// llvmpipe builds on which the blessed goldens were shown to match within the tolerance:
/// the owner's machine (LLVM 20 / Mesa 25.2) and GitHub's ubuntu-latest (LLVM 21 / Mesa 26.0,
/// CI run 45781692407, advisory step: 6/6 goldens within tolerance). Add a pair only after such
/// evidence; any other build skips loudly and the advisory CI step compares anyway.
const VERIFIED_LLVMPIPE: [(u32, (u32, u32)); 2] = [(BLESSED_LLVM_MAJOR, BLESSED_MESA), (21, (26, 0))];

#[derive(Debug, PartialEq, Eq)]
enum Gate {
    Run,
    Skip(String),
    Fail(String),
}

/// First integer that follows `marker` in `s` (`"LLVM 20.1.2"` with `"LLVM "` gives 20).
fn number_after(s: &str, marker: &str) -> Option<u32> {
    let rest = &s[s.find(marker)? + marker.len()..];
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// `"Mesa 25.2.8-0ubuntu0.24.04.5"` gives `(25, 2)`.
fn mesa_major_minor(driver_info: &str) -> Option<(u32, u32)> {
    let major = number_after(driver_info, "Mesa ")?;
    let tail = &driver_info[driver_info.find("Mesa ")? + 5..];
    let minor = number_after(tail, &format!("{major}."))?;
    Some((major, minor))
}

/// Decide whether the PNG comparison may run on this adapter. Pure, so it is unit-tested below.
/// `any_version` is the `OXI_GPU_GOLDEN_ANY_LLVM=1` override (force the comparison on a
/// different llvmpipe build, for inspection).
fn golden_gate(name: &str, driver_info: &str, required: bool, any_version: bool) -> Gate {
    if !name.to_ascii_lowercase().contains("llvmpipe") {
        let why = format!(
            "goldens are blessed on llvmpipe, this adapter is {name:?} (driver {driver_info:?})"
        );
        return if required { Gate::Fail(why) } else { Gate::Skip(why) };
    }
    let llvm = number_after(name, "LLVM ");
    let mesa = mesa_major_minor(driver_info);
    if any_version || VERIFIED_LLVMPIPE.iter().any(|&(l, m)| llvm == Some(l) && mesa == Some(m)) {
        return Gate::Run;
    }
    Gate::Skip(format!(
        "goldens are verified on llvmpipe {VERIFIED_LLVMPIPE:?} (LLVM major, Mesa major.minor); this is \
         {name:?} (driver {driver_info:?}). Set OXI_GPU_GOLDEN_ANY_LLVM=1 to compare anyway. The \
         CPU-vs-GPU differential tests still ran."
    ))
}

/// Which constructor a golden run uses (Stage 8.3c: the goldens must not depend on the tier).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// `GpuContext::new_headless()`, the 5.2 baseline; the only mode allowed to bless.
    Plain,
    /// `new_negotiated` capped at `GraphicsOnly`.
    ForcedGraphicsOnly,
    /// `new_negotiated` taking whatever the adapter offers (`Compute` on lavapipe).
    Negotiated,
}

fn shared_ctx_for(mode: Mode) -> Option<Arc<GpuContext>> {
    static PLAIN: OnceLock<Option<Arc<GpuContext>>> = OnceLock::new();
    static FORCED: OnceLock<Option<Arc<GpuContext>>> = OnceLock::new();
    static NEGOTIATED: OnceLock<Option<Arc<GpuContext>>> = OnceLock::new();
    let cell = match mode {
        Mode::Plain => &PLAIN,
        Mode::ForcedGraphicsOnly => &FORCED,
        Mode::Negotiated => &NEGOTIATED,
    };
    cell.get_or_init(|| {
        let created = match mode {
            Mode::Plain => GpuContext::new_headless(),
            Mode::ForcedGraphicsOnly => GpuContext::new_negotiated(&GpuContextOptions {
                max_tier: Some(ComputeTier::GraphicsOnly),
                ..GpuContextOptions::default()
            }),
            Mode::Negotiated => GpuContext::new_negotiated(&GpuContextOptions::default()),
        };
        let ctx = common::ctx_or_skip("golden tests", created)?;
        match mode {
            Mode::ForcedGraphicsOnly => assert_eq!(ctx.tier(), ComputeTier::GraphicsOnly),
            Mode::Negotiated => eprintln!("golden negotiated tier: {:?}", ctx.tier()),
            Mode::Plain => {}
        }
        let info = ctx.adapter_info();
        eprintln!(
            "golden tests adapter: name={:?} driver={:?} driver_info={:?} backend={:?}",
            info.name, info.driver, info.driver_info, info.backend
        );
        let any = std::env::var("OXI_GPU_GOLDEN_ANY_LLVM").as_deref() == Ok("1");
        let gate = golden_gate(
            &info.name,
            &format!("{} {}", info.driver, info.driver_info),
            common::gpu_required(),
            any,
        );
        match gate {
            Gate::Run => Some(Arc::new(ctx)),
            Gate::Skip(why) => {
                eprintln!("SKIP golden tests: {why}");
                if let Ok(path) = std::env::var("GITHUB_STEP_SUMMARY") {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(path) {
                        let _ = writeln!(f, "**oxiterm-gpu goldens SKIPPED:** {why}\n");
                    }
                }
                None
            }
            Gate::Fail(why) => panic!("golden tests: {why}; OXI_GPU_REQUIRED is set"),
        }
    })
    .clone()
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn should_bless() -> bool {
    std::env::var("OXI_BLESS_GPU").as_deref() == Ok("1")
}

fn check_golden_page(name: &str, rel_page: &str) {
    check_golden_page_on(name, rel_page, Mode::Plain);
}

fn check_golden_page_on(name: &str, rel_page: &str, mode: Mode) {
    let Some(ctx) = shared_ctx_for(mode) else {
        eprintln!("SKIP golden {name}: see the earlier note (no adapter, or goldens gated off)");
        return;
    };

    let root = repo_root();
    let examples = root.join("examples").canonicalize().unwrap();
    let list = page::display_list_of_file(&root.join(rel_page), Some(&examples), 80, 24).unwrap();

    let mut sink = GpuSink::new(ctx, 1.0);
    let got = sink.render_cells(&list, 80, 24).unwrap();
    compare_or_bless_golden(name, &got, mode);
}

fn compare_or_bless_golden(name: &str, got: &FrameImage, mode: Mode) {
    let dir = golden_dir();
    let golden_path = dir.join(format!("{name}.png"));
    let new_path = dir.join(format!("{name}.new.png"));

    if should_bless() && mode == Mode::Plain {
        std::fs::create_dir_all(&dir).unwrap();
        got.save_png(&golden_path).unwrap();
        let _ = std::fs::remove_file(&new_path);
        return;
    }

    if !golden_path.exists() {
        std::fs::create_dir_all(&dir).unwrap();
        got.save_png(&new_path).unwrap();
        panic!(
            "missing golden {}; wrote candidate output to {}. Inspect it and bless with: OXI_BLESS_GPU=1 cargo test -p oxiterm-gpu --test golden",
            golden_path.display(),
            new_path.display()
        );
    }

    let want = FrameImage::load_png(&golden_path).unwrap_or_else(|e| {
        panic!("failed to load golden {}: {e}", golden_path.display());
    });
    let Some(diff) = got.diff(&want, CHANNEL_TOLERANCE) else {
        got.save_png(&new_path).unwrap();
        panic!(
            "{name}: dimensions {}x{} differ from golden {}x{}; wrote actual to {}",
            got.width(),
            got.height(),
            want.width(),
            want.height(),
            new_path.display()
        );
    };

    if diff.differing_percent > MAX_DIFF_PERCENT {
        got.save_png(&new_path).unwrap();
        panic!(
            "{name}: {}/{} pixels ({:.4}%) differed by > {CHANNEL_TOLERANCE} (max_ch_diff={}, limit {MAX_DIFF_PERCENT}%) vs {}; wrote actual to {}; re-bless with OXI_BLESS_GPU=1",
            diff.differing_pixels,
            diff.total_pixels,
            diff.differing_percent,
            diff.max_channel_diff,
            golden_path.display(),
            new_path.display()
        );
    }
}

#[test]
fn golden_index() {
    check_golden_page("index", "examples/index.thtml");
}

#[test]
fn golden_features() {
    check_golden_page("features", "examples/features.thtml");
}

#[test]
fn golden_counter() {
    check_golden_page("counter", "examples/demos/counter.thtml");
}

#[test]
fn golden_showcase() {
    check_golden_page("showcase", "examples/demos/showcase.thtml");
}

#[test]
fn golden_styles() {
    check_golden_page("styles", "examples/demos/styles.thtml");
}

#[test]
fn golden_input() {
    check_golden_page("input", "examples/demos/input.thtml");
}

const ALL_PAGES: [(&str, &str); 6] = [
    ("index", "examples/index.thtml"),
    ("features", "examples/features.thtml"),
    ("counter", "examples/demos/counter.thtml"),
    ("showcase", "examples/demos/showcase.thtml"),
    ("styles", "examples/demos/styles.thtml"),
    ("input", "examples/demos/input.thtml"),
];

/// 8.3c gate: a context forced to `GraphicsOnly` through `new_negotiated` reproduces the 5.2
/// goldens (same limits as `new_headless`, so nothing may change).
#[test]
fn golden_forced_graphics_only_reproduces_the_5_2_goldens() {
    for (name, page) in ALL_PAGES {
        check_golden_page_on(name, page, Mode::ForcedGraphicsOnly);
    }
}

/// The compute-tier context (downlevel limits, compute enabled) draws the same pixels.
#[test]
fn golden_negotiated_tier_reproduces_the_5_2_goldens() {
    for (name, page) in ALL_PAGES {
        check_golden_page_on(name, page, Mode::Negotiated);
    }
}

/// Stage 5.6 golden candidate: vector paths (`FillRule::NonZero`, holes, Quad/Cubic curves,
/// Butt/Miter strokes, nested `PushClip`/`PopClip`, and Fill/Text z-order occlusion).
#[test]
#[allow(clippy::too_many_lines)]
fn golden_paths_56() {
    use PathCmd::*;
    let Some(ctx) = shared_ctx_for(Mode::Plain) else {
        eprintln!("SKIP golden paths_56: no blessed llvmpipe adapter");
        return;
    };
    let p = |x, y| PointF { x, y };
    let list = DisplayList {
        items: vec![
            DisplayItem::Fill {
                node: NodeId(1),
                rect: RectF::new(1.0, 1.0, 78.0, 22.0),
                radius: 0.5,
                fg: AnsiColor::Reset,
                bg: AnsiColor::TrueColor(20, 30, 52),
            },
            DisplayItem::Path {
                node: NodeId(2),
                cmds: vec![MoveTo(p(3.0, 2.5)), LineTo(p(14.0, 2.5)), LineTo(p(14.0, 8.5)), Close],
                fill: Some(AnsiColor::TrueColor(239, 68, 68)),
                stroke: Some((AnsiColor::TrueColor(250, 204, 21), 0.25)),
            },
            DisplayItem::Path {
                node: NodeId(3),
                cmds: vec![
                    MoveTo(p(18.0, 8.5)),
                    QuadTo(p(24.0, 1.5), p(30.0, 8.5)),
                    LineTo(p(27.5, 8.5)),
                    QuadTo(p(24.0, 4.0), p(20.5, 8.5)),
                    Close,
                ],
                fill: Some(AnsiColor::TrueColor(56, 189, 248)),
                stroke: Some((AnsiColor::TrueColor(241, 245, 249), 0.15)),
            },
            DisplayItem::Path {
                node: NodeId(4),
                cmds: vec![
                    MoveTo(p(34.0, 5.5)),
                    CubicTo(p(38.0, 1.5), p(43.0, 9.5), p(47.0, 4.0)),
                    LineTo(p(47.0, 8.0)),
                    CubicTo(p(43.0, 11.0), p(38.0, 4.5), p(34.0, 8.0)),
                    Close,
                ],
                fill: Some(AnsiColor::TrueColor(16, 185, 129)),
                stroke: Some((AnsiColor::TrueColor(167, 243, 208), 0.14)),
            },
            DisplayItem::Path {
                node: NodeId(5),
                cmds: vec![
                    MoveTo(p(56.0, 2.0)),
                    LineTo(p(58.8, 8.0)),
                    LineTo(p(51.8, 4.4)),
                    LineTo(p(60.2, 4.4)),
                    LineTo(p(53.2, 8.0)),
                    Close,
                ],
                fill: Some(AnsiColor::TrueColor(192, 132, 252)),
                stroke: Some((AnsiColor::TrueColor(248, 250, 252), 0.15)),
            },
            DisplayItem::Path {
                node: NodeId(6),
                cmds: vec![
                    MoveTo(p(3.0, 11.5)),
                    LineTo(p(16.0, 11.5)),
                    LineTo(p(16.0, 17.5)),
                    LineTo(p(3.0, 17.5)),
                    Close,
                    MoveTo(p(6.5, 13.0)),
                    LineTo(p(6.5, 16.0)),
                    LineTo(p(12.5, 16.0)),
                    LineTo(p(12.5, 13.0)),
                    Close,
                ],
                fill: Some(AnsiColor::TrueColor(249, 115, 22)),
                stroke: None,
            },
            DisplayItem::Path {
                node: NodeId(7),
                cmds: vec![
                    MoveTo(p(20.0, 17.0)),
                    LineTo(p(24.5, 12.0)),
                    LineTo(p(29.0, 17.0)),
                    LineTo(p(33.5, 12.0)),
                ],
                fill: None,
                stroke: Some((AnsiColor::TrueColor(74, 222, 128), 0.4)),
            },
            DisplayItem::PushClip { rect: RectF::new(40.25, 11.5, 16.5, 6.0) },
            DisplayItem::Path {
                node: NodeId(8),
                cmds: vec![
                    MoveTo(p(38.0, 10.5)),
                    LineTo(p(60.0, 14.5)),
                    LineTo(p(38.0, 18.5)),
                    Close,
                ],
                fill: Some(AnsiColor::TrueColor(244, 63, 94)),
                stroke: Some((AnsiColor::TrueColor(255, 255, 255), 0.15)),
            },
            DisplayItem::PopClip,
            DisplayItem::Fill {
                node: NodeId(9),
                rect: RectF::new(59.0, 12.0, 17.0, 5.0),
                radius: 0.35,
                fg: AnsiColor::Reset,
                bg: AnsiColor::TrueColor(30, 64, 175),
            },
            DisplayItem::Text {
                node: NodeId(10),
                origin: PointF { x: 61.0, y: 13.5 },
                clip: RectF::new(61.0, 13.5, 14.0, 2.0),
                glyphs: "Over Path!"
                    .chars()
                    .enumerate()
                    .map(|(i, ch)| Glyph { x: i as f32, y: 0.0, ch, advance: 1.0 })
                    .collect(),
                fg: AnsiColor::TrueColor(255, 255, 255),
                bg: AnsiColor::Reset,
                mods: Modifiers::default(),
                shaped: None,
            },
            DisplayItem::Path {
                node: NodeId(11),
                cmds: vec![
                    MoveTo(p(4.0, 19.5)),
                    CubicTo(p(18.0, 18.5), p(38.0, 22.0), p(54.0, 20.0)),
                ],
                fill: None,
                stroke: Some((AnsiColor::TrueColor(34, 211, 238), 0.22)),
            },
        ],
    };
    let mut sink = GpuSink::new(ctx, 1.0);
    let got = sink.render_cells(&list, 80, 24).unwrap();
    compare_or_bless_golden("paths_56", &got, Mode::Plain);
}

/// Stage 5.6 golden candidate: `DisplayItem::Legacy` node textures (image + simulated video frame)
/// drawn in true `DisplayList` z-order with `PushClip`/`PopClip`, vector `Path` badge overlay,
/// and a higher `z-index` floating window occluding the media element.
#[test]
#[allow(clippy::too_many_lines)]
fn golden_media_zorder_56() {
    use PathCmd::*;
    let Some(ctx) = shared_ctx_for(Mode::Plain) else {
        eprintln!("SKIP golden media_zorder_56: no blessed llvmpipe adapter");
        return;
    };
    let reg = GpuTextureRegistry::new(ctx.clone());
    // Gradient test image (64x48)
    let (iw, ih) = (64u32, 48u32);
    let mut img_rgba = Vec::with_capacity((iw * ih * 4) as usize);
    for y in 0..ih {
        for x in 0..iw {
            let checker = ((x / 8 + y / 8) & 1) == 0;
            let r = if checker { (x * 4) as u8 } else { 30 };
            let g = if checker { (y * 5) as u8 } else { 140 };
            let b = if checker { 210 } else { (255 - x * 3) as u8 };
            img_rgba.extend_from_slice(&[r, g, b, 255]);
        }
    }
    let img_tex = reg.upload_rgba8(iw, ih, &img_rgba).unwrap();

    // Simulated video texture (32x24) updated via write_image
    let (vw, vh) = (32u32, 24u32);
    let mut vid_rgba = vec![0u8; (vw * vh * 4) as usize];
    for y in 0..vh {
        for x in 0..vw {
            let idx = ((y * vw + x) * 4) as usize;
            let bar = if y < vh / 3 {
                [239, 68, 68, 255]
            } else if y < 2 * vh / 3 {
                [16, 185, 129, 255]
            } else {
                [59, 130, 246, 255]
            };
            vid_rgba[idx..idx + 4].copy_from_slice(&bar);
        }
    }
    let vid_tex = reg.upload_rgba8(vw, vh, &vec![0u8; (vw * vh * 4) as usize]).unwrap();
    reg.write_image(vid_tex, &FrameImage::from_rgba(vw, vh, vid_rgba).unwrap()).unwrap();

    let p = |x, y| PointF { x, y };
    let list = DisplayList {
        items: vec![
            DisplayItem::Fill {
                node: NodeId(1),
                rect: RectF::new(1.0, 1.0, 78.0, 22.0),
                radius: 0.5,
                fg: AnsiColor::Reset,
                bg: AnsiColor::TrueColor(17, 24, 39),
            },
            // Image card under clip (right edge clipped intentionally)
            DisplayItem::PushClip { rect: RectF::new(3.0, 2.0, 32.0, 14.0) },
            DisplayItem::Legacy { node: NodeId(10), content: RectF::new(3.0, 2.0, 36.0, 14.0) },
            DisplayItem::PopClip,
            // Vector Play badge over the image texture
            DisplayItem::Path {
                node: NodeId(11),
                cmds: vec![
                    MoveTo(p(16.0, 7.0)),
                    LineTo(p(22.0, 9.0)),
                    LineTo(p(16.0, 11.0)),
                    Close,
                ],
                fill: Some(AnsiColor::TrueColor(250, 204, 21)),
                stroke: Some((AnsiColor::TrueColor(15, 23, 42), 0.18)),
            },
            // Video frame card on the right
            DisplayItem::Legacy { node: NodeId(20), content: RectF::new(40.0, 3.0, 34.0, 12.0) },
            // Higher z-index floating window overlapping BOTH media elements
            DisplayItem::Fill {
                node: NodeId(30),
                rect: RectF::new(26.0, 10.0, 28.0, 10.0),
                radius: 0.4,
                fg: AnsiColor::Reset,
                bg: AnsiColor::TrueColor(30, 58, 138),
            },
            DisplayItem::Border {
                node: NodeId(31),
                rect: RectF::new(26.0, 10.0, 28.0, 10.0),
                radius: 0.4,
                chars: BorderChars::rounded(),
                fg: AnsiColor::TrueColor(147, 197, 253),
                bg: AnsiColor::Reset,
            },
            DisplayItem::Text {
                node: NodeId(32),
                origin: PointF { x: 29.0, y: 14.0 },
                clip: RectF::new(28.0, 12.0, 24.0, 4.0),
                glyphs: "Window Over Media"
                    .chars()
                    .enumerate()
                    .map(|(i, ch)| Glyph { x: i as f32, y: 0.0, ch, advance: 1.0 })
                    .collect(),
                fg: AnsiColor::TrueColor(255, 255, 255),
                bg: AnsiColor::Reset,
                mods: Modifiers::default(),
                shaped: None,
            },
        ],
    };

    let bindings = [
        NodeTexture { node: NodeId(10), id: img_tex },
        NodeTexture { node: NodeId(20), id: vid_tex },
    ];
    let mut sink = GpuSink::new(ctx, 1.0);
    let got = sink.render_cells_with_node_textures(&list, &reg, &bindings, 80, 24).unwrap();
    compare_or_bless_golden("media_zorder_56", &got, Mode::Plain);
}

#[cfg(test)]
mod gate_tests {
    use super::*;

    const LP: &str = "llvmpipe (LLVM 20.1.2, 256 bits)";
    const MESA: &str = "Mesa 25.2.8-0ubuntu0.24.04.5 (LLVM 20.1.2)";

    #[test]
    fn blessed_llvmpipe_runs_and_patch_bumps_do_not_change_it() {
        assert_eq!(golden_gate(LP, MESA, true, false), Gate::Run);
        assert_eq!(golden_gate("llvmpipe (LLVM 20.1.8, 256 bits)", "Mesa 25.2.9-1", true, false), Gate::Run);
        // GitHub ubuntu-latest, verified in CI run 45781692407.
        assert_eq!(
            golden_gate("llvmpipe (LLVM 21.1.8, 256 bits)", "llvmpipe Mesa 26.0.8-1ubuntu0.3 (LLVM 21.1.8)", true, false),
            Gate::Run
        );
        // An unverified pairing (LLVM 21 with Mesa 25.2) still skips.
        assert!(matches!(golden_gate("llvmpipe (LLVM 21.1.8, 256 bits)", "Mesa 25.2.8", true, false), Gate::Skip(_)));
    }

    #[test]
    fn other_llvmpipe_version_skips_even_when_required() {
        assert!(matches!(golden_gate("llvmpipe (LLVM 19.1.1, 256 bits)", MESA, true, false), Gate::Skip(_)));
        assert!(matches!(golden_gate(LP, "Mesa 25.0.7-0ubuntu0.24.04.2", true, false), Gate::Skip(_)));
        assert!(matches!(golden_gate(LP, "unparsable", false, false), Gate::Skip(_)));
    }

    #[test]
    fn any_version_override_forces_the_comparison() {
        assert_eq!(golden_gate("llvmpipe (LLVM 19.1.1, 256 bits)", "Mesa 25.0.7", true, true), Gate::Run);
    }

    #[test]
    fn non_llvmpipe_adapter_skips_by_default_and_fails_when_required() {
        let name = "AMD Radeon RX 7900 XTX (RADV NAVI31)";
        assert!(matches!(golden_gate(name, "Mesa 25.2.8", false, false), Gate::Skip(_)));
        assert!(matches!(golden_gate(name, "Mesa 25.2.8", true, false), Gate::Fail(_)));
        assert!(matches!(golden_gate(name, "Mesa 25.2.8", true, true), Gate::Fail(_)));
    }

    #[test]
    fn required_switch_parsing() {
        assert!(common::required_from(Some("1")));
        assert!(common::required_from(Some("TRUE")));
        assert!(!common::required_from(Some("0")));
        assert!(!common::required_from(Some("")));
        assert!(!common::required_from(None));
    }
}
