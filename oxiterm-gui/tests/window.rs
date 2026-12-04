//! Stages 5.3/5.4 gate, window layer: the real `oxiterm-gui` binary, a real winit window and a real
//! wgpu swapchain, driven by real X11 input (xdotool, XTEST) against a live local server.
//!
//! **These tests open a window.** They run only when `OXI_GUI_WINDOW_TESTS=1`, which
//! `scripts/gui-test.sh` sets under `xvfb-run` (the default and what CI does) or, on the owner's
//! machine and only with the owner's consent, on the real display with `--real-display`. Without the
//! variable every test here prints `SKIP` and passes, so a plain `cargo test` can never open a
//! window. Under Xvfb the Wayland socket is removed from the environment and winit is forced to X11.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use oxiterm_gpu::{FrameImage, GpuContext, GpuSink};
use oxiterm_gui::client::{grid_for, Client};

use common::{start_server, wait_for};

const LOGICAL: (u32, u32) = (820, 500); // 1230x750 physical at 1.5: fits the 1280x800 Xvfb screen

fn enabled() -> bool {
    if std::env::var("OXI_GUI_WINDOW_TESTS").as_deref() != Ok("1") {
        eprintln!("SKIP: window tests need OXI_GUI_WINDOW_TESTS=1 (scripts/gui-test.sh sets it under Xvfb)");
        return false;
    }
    // Xvfb (scripts/gui-test.sh) by default; the real display only when the owner allowed it for
    // the run and the caller says so explicitly (windowed, never fullscreen).
    assert!(
        std::env::var("OXI_GUI_XVFB").as_deref() == Ok("1") || std::env::var("OXI_GUI_REAL_DISPLAY").as_deref() == Ok("1"),
        "window tests run under scripts/gui-test.sh (xvfb-run); a real display needs OXI_GUI_REAL_DISPLAY=1"
    );
    assert!(std::env::var_os("DISPLAY").is_some(), "OXI_GUI_WINDOW_TESTS=1 but DISPLAY is not set");
    assert!(
        std::env::var_os("WAYLAND_DISPLAY").is_none(),
        "WAYLAND_DISPLAY must be unset: the window test drives X11 only"
    );
    true
}

fn scratch() -> PathBuf {
    let d = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from).join(format!("oxigui_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Gui {
    child: Child,
    report: PathBuf,
    wid: String,
}

impl Drop for Gui {
    fn drop(&mut self) {
        // Close the window on every exit path, including a failed assertion.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn xdo(args: &[&str]) -> String {
    let out = Command::new("xdotool").args(args).output().expect("xdotool (apt install xdotool)");
    assert!(out.status.success(), "xdotool {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn report(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn wait_report(g: &Gui, what: &str, cond: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        if let Some(r) = report(&g.report) {
            assert!(r["error"].is_null(), "{what}: gui error {}", r["error"]);
            if cond(&r) {
                return r;
            }
        }
        assert!(Instant::now() < deadline, "{what}: timed out, last report {:?}", report(&g.report));
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn has_text(r: &serde_json::Value, exact: &str) -> bool {
    r["texts"].as_array().is_some_and(|t| t.iter().any(|s| s.as_str().is_some_and(|s| s.trim() == exact)))
}

fn text_rect(r: &serde_json::Value, needle: &str) -> Option<[f64; 4]> {
    let i = r["texts"].as_array()?.iter().position(|s| s.as_str().is_some_and(|s| s.trim() == needle.trim()))?;
    let q = r["text_rects"][i].as_array()?;
    Some([q[0].as_f64()?, q[1].as_f64()?, q[2].as_f64()?, q[3].as_f64()?])
}

fn spawn_gui(url: &str, scale: f64, dir: &Path) -> Gui {
    let report = dir.join(format!("report_{scale}.json"));
    let _ = std::fs::remove_file(&report);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_oxiterm-gui"));
    cmd.args(["--connect", url, "--page", "demos/counter.thtml", "--size", &format!("{}x{}", LOGICAL.0, LOGICAL.1)])
        .args(["--report", report.to_str().unwrap()])
        .env("WINIT_X11_SCALE_FACTOR", scale.to_string())
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .stdin(Stdio::null());
    if std::env::var("OXI_GUI_REAL_DISPLAY").as_deref() != Ok("1") {
        cmd.arg("--x11");
    } else {
        cmd.arg("--x11"); // the real display is X11 here too; Wayland is not used by the tests
    }
    let mut child = cmd.spawn().expect("spawn oxiterm-gui");
    let pid = child.id().to_string();
    // wait for the window
    let deadline = Instant::now() + Duration::from_secs(30);
    let wid = loop {
        let out = Command::new("xdotool").args(["search", "--pid", &pid]).output().unwrap();
        let ids = String::from_utf8_lossy(&out.stdout);
        if let Some(id) = ids.lines().last().filter(|l| !l.trim().is_empty()) {
            break id.trim().to_string();
        }
        if let Ok(Some(st)) = child.try_wait() {
            panic!("oxiterm-gui exited early: {st}");
        }
        assert!(Instant::now() < deadline, "no window appeared");
        std::thread::sleep(Duration::from_millis(100));
    };
    Gui { child, report, wid }
}

fn real_display() -> bool {
    std::env::var("OXI_GUI_REAL_DISPLAY").as_deref() == Ok("1")
}

fn real_display_pos() -> (String, String) {
    let raw = std::env::var("OXI_GUI_REAL_DISPLAY_POS").ok();
    let Some(raw) = raw.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return ("40".into(), "40".into());
    };
    let parts: Vec<&str> = raw
        .split(|c: char| c.is_whitespace() || c == ',' || c == 'x')
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(
        parts.len(),
        2,
        "OXI_GUI_REAL_DISPLAY_POS must have two coordinates (e.g. \"40 40\"), got {raw:?}"
    );
    for p in &parts {
        p.parse::<i32>()
            .unwrap_or_else(|e| panic!("OXI_GUI_REAL_DISPLAY_POS coordinate {p:?}: {e}"));
    }
    (parts[0].to_string(), parts[1].to_string())
}

/// Window pixels of the whole page, as the compositor shows it.
fn screenshot(g: &Gui, dir: &Path, name: &str) -> FrameImage {
    if real_display() {
        // On a composited desktop `import -window` captures whatever covers the window, so move
        // it to a free spot and raise it before grabbing.
        let (x, y) = real_display_pos();
        xdo(&["windowmove", &g.wid, &x, &y]);
        xdo(&["windowraise", &g.wid]);
        std::thread::sleep(Duration::from_millis(250));
    }
    let p = dir.join(format!("{name}.png"));
    let st = Command::new("import").args(["-window", &g.wid, p.to_str().unwrap()]).status().expect("import (imagemagick)");
    assert!(st.success());
    FrameImage::load_png(&p).expect("png")
}

fn click_cells(g: &Gui, rect: [f64; 4], scale: f64) {
    let (cw, ch) = oxiterm_gpu::cell_px_for_scale(scale);
    let px = ((rect[0] + rect[2] / 2.0) * cw).round() as i64;
    let py = ((rect[1] + rect[3] / 2.0) * ch).round() as i64;
    xdo(&["mousemove", "--window", &g.wid, &px.to_string(), &py.to_string()]);
    std::thread::sleep(Duration::from_millis(120));
    xdo(&["click", "1"]);
}

fn window_flow(scale: f64) {
    if !enabled() {
        return;
    }
    let dir = scratch();
    let srv = start_server("demos/counter.thtml");
    let g = spawn_gui(&srv.url(), scale, &dir);

    let r = wait_report(&g, "first frame", |r| r["presented"].as_u64().unwrap_or(0) >= 1 && text_rect(r, "  +  ").is_some());
    eprintln!(
        "scale {scale}: adapter {} ({} / {}), format {}, window {}x{}, grid {}x{}, first frame {} ms, RSS {} kB",
        r["adapter"], r["backend"], r["device_type"], r["format"], r["width"], r["height"], r["cols"], r["rows"],
        r["first_frame_ms"], r["rss_at_first_frame_kb"]
    );
    assert_eq!(r["scale"].as_f64().unwrap(), scale, "winit did not honour WINIT_X11_SCALE_FACTOR");
    let (w, h) = (r["width"].as_u64().unwrap() as u32, r["height"].as_u64().unwrap() as u32);
    assert_eq!(
        (r["cols"].as_u64().unwrap() as u16, r["rows"].as_u64().unwrap() as u16),
        grid_for(w, h, scale)
    );

    // Pixels: the swapchain content equals a headless render of the same list (catches sRGB double
    // encoding and a red/blue swap). A second client fetches the same initial list.
    std::thread::sleep(Duration::from_millis(500));
    let shot = screenshot(&g, &dir, &format!("window_{scale}"));
    let mut probe = Client::connect(&srv.url(), Some("demos/counter.thtml"), (w, h), scale, || {}).unwrap();
    wait_for(&mut probe, "probe frame", Duration::from_secs(15), |l| oxiterm_gui::client::find_text(l, "  +  ").is_some());
    if let Some(ctx) = GpuContext::try_new_headless() {
        let mut sink = GpuSink::new(std::sync::Arc::new(ctx), scale);
        let want = sink.render(probe.list().unwrap(), w, h).unwrap();
        want.save_png(&dir.join(format!("headless_{scale}.png"))).unwrap();
        let d = shot.diff(&want, 6).expect("same size");
        eprintln!("scale {scale}: window vs headless render: {:.3}% differ, max channel diff {}", d.differing_percent, d.max_channel_diff);
        assert!(d.differing_percent < 2.0, "window pixels differ from the headless render: {d:?}");
    }
    drop(probe);

    // Real input: click `+` twice, `-` once, clear.
    let plus = text_rect(&r, "  +  ").unwrap();
    let minus = text_rect(&r, "  −  ").unwrap();
    let clear = text_rect(&r, "  x  ").unwrap();
    click_cells(&g, plus, scale);
    let r1 = wait_report(&g, "after +", |r| has_text(r, "1"));
    click_cells(&g, plus, scale);
    wait_report(&g, "after ++", |r| has_text(r, "2"));
    click_cells(&g, minus, scale);
    wait_report(&g, "after -", |r| has_text(r, "1"));
    click_cells(&g, clear, scale);
    wait_report(&g, "after clear", |r| has_text(r, "0") && !has_text(r, "1"));
    // hover over a button and leave: the session survives
    let (cw, ch) = oxiterm_gpu::cell_px_for_scale(scale);
    xdo(&["mousemove", "--window", &g.wid, &((plus[0] * cw) as i64 + 4).to_string(), &((plus[1] * ch) as i64 + 4).to_string()]);
    std::thread::sleep(Duration::from_millis(200));
    // keyboard: Tab produces a frame
    xdo(&["windowfocus", &g.wid]);
    let before = report(&g.report).unwrap()["frames_received"].as_u64().unwrap();
    xdo(&["key", "Tab"]);
    wait_report(&g, "Tab frame", |r| r["frames_received"].as_u64().unwrap() > before);
    assert!(r1["closed"].is_null());
}

#[test]
fn window_counter_at_scale_1_0() {
    window_flow(1.0);
}

#[test]
fn window_counter_at_scale_1_5() {
    window_flow(1.5);
}
