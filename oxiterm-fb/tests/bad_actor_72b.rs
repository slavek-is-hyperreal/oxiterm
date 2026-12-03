//! BAD ACTOR round for stage 7.2b (the OxiDE runner): regressions for the findings in
//! `docs/stages/7.2b/bad-actor-oxide-runner.md`. Headless only; nothing here opens a device.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;

use oxiterm_fb::evdev::{DeviceKind, RawEvent, EV_REL, REL_X, REL_Y};
use oxiterm_fb::runner::{load_pages, poll_timeout, EventFeed, FeedEvent, MemPresenter, RunConfig, Runner};
use oxiterm_fb::script::ScriptFeed;

/// A feed that replays batches and records the timeout of every `wait`.
struct Recording {
    batches: VecDeque<Vec<FeedEvent>>,
    now: f64,
    timeouts: Vec<Option<f64>>,
}

impl EventFeed for Recording {
    fn now_ms(&mut self) -> f64 {
        self.now
    }
    fn wait(&mut self, t: Option<f64>) -> Result<Vec<FeedEvent>, String> {
        self.timeouts.push(t);
        // Time passes as the runner asked (a real poll would sleep that long).
        self.now += t.unwrap_or(1000.0).max(1.0);
        Ok(self.batches.pop_front().unwrap_or_else(|| vec![FeedEvent::Quit]))
    }
}

fn scratch_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("oxide-ba72b-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn counter_runner() -> Runner<MemPresenter> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/demos/counter.thtml");
    let (pages, scripts, start) = load_pages(&path).unwrap();
    Runner::new(pages, scripts, &start, MemPresenter::new(1024, 600), RunConfig::default()).unwrap()
}

#[test]
fn idle_runner_blocks_without_a_timeout() {
    // CPU: after the picture is up and a hover has been flushed, an idle page asks the feed to
    // block with no timeout (DeviceFeed turns that into poll(-1)): no periodic wake-ups.
    let mut r = counter_runner();
    r.start(1000.0).unwrap();
    let rel = |dx, dy| {
        vec![
            FeedEvent::Input(DeviceKind::Relative, RawEvent::new(EV_REL, REL_X, dx)),
            FeedEvent::Input(DeviceKind::Relative, RawEvent::new(EV_REL, REL_Y, dy)),
            FeedEvent::Input(DeviceKind::Relative, RawEvent::syn()),
        ]
    };
    let mut batches: VecDeque<_> = [rel(-300, -200), rel(3, 1), rel(3, 1)].into_iter().collect();
    batches.extend((0..6).map(|_| vec![]));
    let mut feed = Recording { batches, now: 1000.0, timeouts: vec![] };
    for _ in 0..9 {
        assert!(!r.step(&mut feed).unwrap());
    }
    let tail = &feed.timeouts[feed.timeouts.len() - 4..];
    assert!(tail.iter().all(Option::is_none), "idle waits must block: {:?}", feed.timeouts);
}

#[test]
fn poll_timeout_never_spins() {
    assert_eq!(poll_timeout(None), -1);
    assert_eq!(poll_timeout(Some(f64::NAN)), 3_600_000, "NaN must not become poll(0)");
    assert_eq!(poll_timeout(Some(0.2)), 1);
    assert_eq!(poll_timeout(Some(-5.0)), 0);
    assert_eq!(poll_timeout(Some(f64::INFINITY)), 3_600_000);
    assert_eq!(poll_timeout(Some(1e300)), 3_600_000);
}

fn texts(r: &Runner<MemPresenter>) -> String {
    use oxiterm_renderer::render::display_list::DisplayItem;
    r.last_list()
        .map(|l| {
            l.items
                .iter()
                .filter_map(|i| match i {
                    DisplayItem::Text { glyphs, .. } => Some(glyphs.iter().map(|g| g.ch).collect::<String>()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("|")
        })
        .unwrap_or_default()
}

#[test]
fn links_do_not_leave_the_page_directory() {
    let root = scratch_dir("links");
    let app = root.join("app");
    std::fs::create_dir_all(&app).unwrap();
    let outside = root.join("outside.thtml");
    std::fs::write(&outside, r#"<box style="width: 40; height: 5;"><text>OUTSIDE PAGE</text></box>"#).unwrap();
    std::os::unix::fs::symlink("../outside.thtml", app.join("link.thtml")).unwrap();
    std::fs::write(app.join("sib.thtml"), r#"<box style="width: 40; height: 5;"><text>SIBLING PAGE</text></box>"#).unwrap();
    let abs = outside.display().to_string();
    let page = format!(
        r#"<box style="flex-direction: column; width: 40; height: 12;">
<text event-htmx="../outside.thtml">GOUP</text>
<text event-htmx="{abs}">GOABS</text>
<text event-htmx="link.thtml">GOLINK</text>
<text event-htmx="./../outside.thtml">GODOT</text>
<text event-htmx="sib.thtml">GOSIB</text>
</box>"#
    );
    std::fs::write(app.join("index.thtml"), page).unwrap();
    let (pages, scripts, start) = load_pages(&app.join("index.thtml")).unwrap();
    assert!(!pages.iter().any(|(n, _)| n == "link.thtml"), "a symlink is not loaded");
    assert!(pages.iter().all(|(_, t)| !t.contains("OUTSIDE")), "nothing from outside is in the index");
    for label in ["GOUP", "GOABS", "GOLINK", "GODOT"] {
        let mut r = Runner::new(pages.clone(), scripts.clone(), &start, MemPresenter::new(800, 480), RunConfig::default()).unwrap();
        r.start(1000.0).unwrap();
        let mut feed = Recording { batches: [vec![FeedEvent::ClickOn(label.into())], vec![], vec![]].into_iter().collect(), now: 1000.0, timeouts: vec![] };
        for _ in 0..3 {
            r.step(&mut feed).unwrap();
        }
        let t = texts(&r);
        assert!(!t.contains("OUTSIDE"), "{label} navigated outside: {t}");
        assert!(t.contains("GOSIB"), "{label}: still on the start page: {t}");
    }
    // Control: a sibling link does navigate.
    let mut r = Runner::new(pages, scripts, &start, MemPresenter::new(800, 480), RunConfig::default()).unwrap();
    r.start(1000.0).unwrap();
    let mut feed = Recording { batches: [vec![FeedEvent::ClickOn("GOSIB".into())], vec![], vec![]].into_iter().collect(), now: 1000.0, timeouts: vec![] };
    for _ in 0..3 {
        r.step(&mut feed).unwrap();
    }
    assert!(texts(&r).contains("SIBLING PAGE"), "the sibling link works: {}", texts(&r));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_page_is_found_in_a_crowded_directory() {
    let d = scratch_dir("crowded");
    for i in 0..300 {
        std::fs::write(d.join(format!("a{i:03}.txt")), "x").unwrap();
    }
    std::fs::write(d.join("zz.thtml"), r#"<box style="width: 10; height: 2;"><text>hi</text></box>"#).unwrap();
    let (pages, _, start) = load_pages(&d.join("zz.thtml")).expect("other files must not hide the page");
    assert_eq!(start, "zz.thtml");
    assert_eq!(pages.len(), 1);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn png_output_goes_to_regular_files_only() {
    let s = oxiterm_fb::Surface::new(4, 4).unwrap();
    assert!(s.save_png(Path::new("/dev/null")).is_err(), "a character device (stand-in for /dev/fb0)");
    let d = scratch_dir("png");
    let link = d.join("fb.png");
    std::os::unix::fs::symlink("/dev/null", &link).unwrap();
    assert!(s.save_png(&link).is_err(), "a symlink to a device");
    let fifo = d.join("pipe.png");
    let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    extern "C" {
        fn mkfifo(path: *const std::ffi::c_char, mode: u32) -> i32;
    }
    // SAFETY: mkfifo with a valid NUL-terminated path.
    assert_eq!(unsafe { mkfifo(c.as_ptr(), 0o600) }, 0);
    assert!(s.save_png(&fifo).is_err(), "a FIFO is refused at once, not blocked on");
    let ok = d.join("out.png");
    std::fs::write(&ok, vec![7u8; 100_000]).unwrap();
    s.save_png(&ok).unwrap();
    let bytes = std::fs::read(&ok).unwrap();
    assert!(bytes.starts_with(b"\x89PNG") && bytes.len() < 100_000, "an existing file is replaced, not appended to");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn absurd_screens_are_refused_before_allocating() {
    let page = vec![("p.thtml".to_string(), r#"<box style="width: 4; height: 2;"><text>x</text></box>"#.to_string())];
    for (w, h) in [(0u32, 0u32), (1, 0), (100_000, 100_000), (u32::MAX, 2)] {
        // MemPresenter itself must not overflow building its buffer.
        struct Fake(u32, u32);
        impl oxiterm_fb::runner::Presenter for Fake {
            fn screen_size(&self) -> (u32, u32) {
                (self.0, self.1)
            }
            fn present(&mut self, _: &[u8], _: u32, _: oxiterm_fb::runner::Rect) -> Result<(), String> {
                Ok(())
            }
        }
        assert!(Runner::new(page.clone(), vec![], "p.thtml", Fake(w, h), RunConfig::default()).is_err(), "{w}x{h}");
    }
    // A tiny screen still works (one cell), and the cursor at the edges stays in bounds.
    let mut r = Runner::new(page, vec![], "p.thtml", MemPresenter::new(10, 21), RunConfig::default()).unwrap();
    let mut feed = ScriptFeed::new("move 9 20\nrel 5000 5000\nrel -5000 -5000\nclick 9 20\nclick -5 -5\nclick 99999 99999\n", (10, 21), false).unwrap();
    r.run(&mut feed).unwrap();
}

#[test]
fn hostile_scripts_are_errors_not_panics() {
    let ok = |s: &str| ScriptFeed::new(s, (1024, 600), false).is_ok();
    assert!(!ok("move 99999999999 1"), "out of i32");
    assert!(!ok("rel 1"));
    assert!(ok("move 2147483647 -2147483648\nrel -2147483648 2147483647"));
    assert!(ok("wait nan\nwait -5\nwait inf\nwait 1e308"));
    assert!(!ok("type ząb"), "a character the US keyboard cannot type is an error");
    assert!(!ok("key ctrl+alt+shift+meta+a"));
    assert!(ok("key +"), "the plus key itself");
    assert!(ok(&format!("type {}", "a".repeat(100_000))), "a very long line");
    assert!(!ok(&format!("{}\n", "x".repeat(1_000_000))));
    // clickon with text that is not on the page: an error, the runner does not panic.
    let mut r = counter_runner();
    let mut feed = ScriptFeed::new("clickon no such text here\n", (1024, 600), false).unwrap();
    assert!(r.run(&mut feed).is_err());
    let mut r = counter_runner();
    assert!(!ok("clickon    "), "clickon needs a text");
    let mut feed = ScriptFeed::new("clickon \u{1F522}\n", (1024, 600), false).unwrap();
    let _ = r.run(&mut feed);
}

fn oxide() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_oxide"));
    c.env_remove("OXIDE_ALLOW_DEVICE");
    c
}

#[test]
fn cli_refuses_nan_deadlines_absurd_sizes_and_device_png() {
    let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/demos/counter.thtml");
    let d = scratch_dir("cli");
    let script = d.join("s.txt");
    std::fs::write(&script, "quit\n").unwrap();
    let run = |args: &[&str]| oxide().arg("run").arg(&page).args(args).output().unwrap();
    for bad in [&["--max-secs", "nan"][..], &["--max-secs", "-1"], &["--hold-secs", "inf"], &["--headless", "0x0"], &["--headless", "100000x100000"]] {
        let o = run(&[bad, &["--headless", "64x64", "--script", script.to_str().unwrap()][..]].concat());
        assert!(!o.status.success(), "{bad:?} accepted");
    }
    let o = run(&["--headless", "64x64", "--script", script.to_str().unwrap(), "--png", "/dev/null"]);
    assert!(!o.status.success(), "PNG to a device node");
    let png = d.join("o.png");
    let o = run(&["--headless", "320x200", "--script", script.to_str().unwrap(), "--png", png.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // No device without both opt-ins (also without the `device` feature).
    let o = run(&["--device", "/dev/null"]);
    assert!(!o.status.success());
    let o = run(&["--device", "/dev/null", "--really-write-device"]);
    assert!(!o.status.success());
    let _ = std::fs::remove_dir_all(&d);
}
